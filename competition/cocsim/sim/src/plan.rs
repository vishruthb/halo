//! Attack planning by search in the simulator. The planner sees what an attacker sees while scouting (no traps, no
//! hidden buildings), may only deploy outside the red zone, and searches where, when and how many troops to place.
//! Plans are then scored on the full base.

use crate::battle::{Battle, Deploy, Outcome, Plan};
use crate::data::{GameData, Section};
use crate::layout::{Layout, Placement, GRID};
use crate::rules;
use serde::Serialize;
use std::sync::atomic::{AtomicUsize, Ordering};

pub use crate::rng::Rng;

pub mod attack;
pub mod menu;
pub use attack::{search_attack, AttackConfig, AttackSearch, Candidate, Categorical, Decoded, Dist, Gaussian, LoadoutChoice, Medium, Space, Troops};
pub mod refine;
pub use refine::{refine, RefineConfig, Refined};

/// The base as scouted: buildings and defending heroes (on their banners) the attacker can see. Traps and hidden
/// buildings are removed.
pub fn scouted(data: &GameData, layout: &Layout) -> Layout {
    let visible = |id: &str| match data.resolve(id) {
        Some((Section::Buildings, name)) => data.row(Section::Buildings, &name, None).is_ok_and(|r| !r.flag("Hidden")),
        _ => id == crate::layout::HERO_BANNER,
    };
    Layout { name: layout.name.clone(), buildings: layout.buildings.iter().filter(|p| visible(&p.id)).cloned().collect() }
}

/// Objects an attacker cannot see while scouting: traps and hidden buildings.
pub fn hidden(data: &GameData, layout: &Layout) -> Vec<Placement> {
    let seen: std::collections::HashSet<(String, i64, i64)> = scouted(data, layout).buildings.into_iter().map(|p| (p.id, p.x, p.y)).collect();
    layout.buildings.iter().filter(|p| data.resolve(&p.id).is_some() && !seen.contains(&(p.id.clone(), p.x, p.y))).cloned().collect()
}

/// Top-left tile of the Town Hall, if the layout has one.
pub fn town_hall(data: &GameData, layout: &Layout) -> Option<(i64, i64)> {
    layout.buildings.iter().find(|p| data.resolve(&p.id).is_some_and(|(s, n)| s == Section::Buildings && n == "Town Hall")).map(|p| (p.x, p.y))
}

/// Another base's hidden objects, kept with its Town Hall so they can be placed relative to this base's.
#[derive(Clone)]
pub struct Donor {
    pub town_hall: Option<(i64, i64)>,
    pub hidden: Vec<Placement>,
}

impl Donor {
    pub fn new(data: &GameData, layout: &Layout) -> Self {
        Donor { town_hall: town_hall(data, layout), hidden: hidden(data, layout) }
    }
}

fn footprint(data: &GameData, p: &Placement) -> Option<i64> {
    let (section, name) = data.resolve(&p.id)?;
    Some(data.row(section, &name, None).ok()?.int("Width").max(1))
}

/// How far (in tiles) a borrowed object may move to find free ground. Without moving, under half of a donor's
/// traps fit on a different base and the planner underestimates the defence.
const MAX_SHIFT: i64 = 6;

/// Guesses at the full base: the scouted base plus the hidden objects of one donor base each. The donor's objects
/// are shifted so its Town Hall lands on this one (bases guard the Town Hall with Teslas and traps), then each is
/// moved to the nearest free spot within MAX_SHIFT tiles. Donors are other bases, so the guess never uses this
/// base's secrets.
pub fn imagine(data: &GameData, scout: &Layout, donors: &[Donor], count: usize, rng: &mut Rng) -> Vec<Layout> {
    let n = GRID as usize;
    let mut taken = vec![false; n * n];
    let fill = |taken: &mut Vec<bool>, p: &Placement, size: i64, check: bool| -> bool {
        let tiles: Vec<usize> = (p.y..p.y + size)
            .flat_map(|y| (p.x..p.x + size).map(move |x| (x, y)))
            .filter(|&(x, y)| x >= 0 && y >= 0 && x < GRID && y < GRID)
            .map(|(x, y)| y as usize * n + x as usize)
            .collect();
        if check && (tiles.len() as i64 != size * size || tiles.iter().any(|&t| taken[t])) {
            return false;
        }
        tiles.iter().for_each(|&t| taken[t] = true);
        true
    };
    for p in &scout.buildings {
        if let Some(size) = footprint(data, p) {
            fill(&mut taken, p, size, false);
        }
    }
    let here = town_hall(data, scout);
    (0..count.min(donors.len()))
        .map(|_| {
            let donor = &donors[(rng.next_u64() % donors.len() as u64) as usize];
            let (sx, sy) = match (here, donor.town_hall) {
                (Some((hx, hy)), Some((dx, dy))) => (hx - dx, hy - dy),
                _ => (0, 0),
            };
            let mut grid = taken.clone();
            let mut layout = scout.clone();
            for p in &donor.hidden {
                let Some(size) = footprint(data, p) else { continue };
                let (x, y) = ((p.x + sx).clamp(0, GRID - size), (p.y + sy).clamp(0, GRID - size));
                // Rings of growing radius around the shifted spot; the first free one wins.
                let spot = (0..=MAX_SHIFT)
                    .flat_map(|r| (-r..=r).flat_map(move |dy| (-r..=r).map(move |dx| (dx, dy))).filter(move |&(dx, dy)| dx.abs().max(dy.abs()) == r))
                    .map(|(dx, dy)| Placement { x: x + dx, y: y + dy, ..p.clone() })
                    .find(|q| fill(&mut grid, q, size, true));
                if let Some(q) = spot {
                    layout.buildings.push(q);
                }
            }
            layout
        })
        .collect()
}

/// Where troops may be placed: inside the map, outside one tile around every visible building's footprint.
pub struct DeployZone {
    legal: Vec<bool>,
    /// `point` gives the centre of the cell it stops in (see [`DeployZone::centred`]).
    centred: bool,
}

const ZONE_STEP: f64 = 0.5;
const ZONE_SIDE: usize = ((GRID + 2 * rules::MAP_BORDER_TILES) as f64 / ZONE_STEP) as usize;
const ZONE_ORIGIN: f64 = -(rules::MAP_BORDER_TILES as f64);

/// The centre of the half-tile deploy cell holding tile coordinate `x`, or of the nearest cell when `x` is off the
/// deployable square (the map and its border). An Inkling SFT answer writes every drop and cast at the centre of its
/// cell (competition/cocsim/sft.py, answer_plan), so cocplan proposes and scores only these points: the answer is
/// then exactly the plan its report scored.
pub fn cell_centre(x: f64) -> f64 {
    let cell = ((x - ZONE_ORIGIN) / ZONE_STEP).floor().clamp(0.0, (ZONE_SIDE - 1) as f64);
    ZONE_ORIGIN + (cell + 0.5) * ZONE_STEP
}

impl DeployZone {
    pub fn new(data: &GameData, scouted: &Layout) -> Self {
        let rects: Vec<(f64, f64, f64, f64)> = scouted
            .buildings
            .iter()
            .filter_map(|p| {
                let (section, name) = data.resolve(&p.id)?;
                let size = data.row(section, &name, None).ok()?.int("Width").max(1) as f64;
                let r = rules::RED_ZONE_TILES;
                Some((p.x as f64 - r, p.y as f64 - r, p.x as f64 + size + r, p.y as f64 + size + r))
            })
            .collect();
        let legal = (0..ZONE_SIDE * ZONE_SIDE)
            .map(|c| {
                let (x, y) = Self::center(c);
                !rects.iter().any(|&(x0, y0, x1, y1)| x > x0 && x < x1 && y > y0 && y < y1)
            })
            .collect();
        DeployZone { legal, centred: false }
    }

    /// This zone with [`point`](Self::point) moved to the centre of the cell it stops in ([`cell_centre`]): the same
    /// legal cell (legality is decided per cell), at a point an SFT answer writes as it is. cocplan plans on centred
    /// zones.
    pub fn centred(mut self) -> Self {
        self.centred = true;
        self
    }

    fn center(c: usize) -> (f64, f64) {
        let (i, j) = (c % ZONE_SIDE, c / ZONE_SIDE);
        (ZONE_ORIGIN + (i as f64 + 0.5) * ZONE_STEP, ZONE_ORIGIN + (j as f64 + 0.5) * ZONE_STEP)
    }

    pub fn is_legal(&self, x: f64, y: f64) -> bool {
        let i = ((x - ZONE_ORIGIN) / ZONE_STEP).floor();
        let j = ((y - ZONE_ORIGIN) / ZONE_STEP).floor();
        let n = ZONE_SIDE as f64;
        i >= 0.0 && j >= 0.0 && i < n && j < n && self.legal[j as usize * ZONE_SIDE + i as usize]
    }

    /// `s` in [0, 4) walks the map edge clockwise from the top-left corner (one unit per side). From that edge
    /// point, go straight inward and stop at the last legal spot before the red zone (on a centred zone, the centre of
    /// that spot's cell).
    pub fn point(&self, s: f64) -> (f64, f64) {
        let s = s.rem_euclid(4.0);
        let (side, u) = (s.floor() as u8, s.fract());
        let span = (GRID + 2 * rules::MAP_BORDER_TILES) as f64;
        let (lo, hi) = (ZONE_ORIGIN + ZONE_STEP / 2.0, ZONE_ORIGIN + span - ZONE_STEP / 2.0);
        let forward = (ZONE_ORIGIN + u * span).clamp(lo, hi);
        let backward = (ZONE_ORIGIN + span - u * span).clamp(lo, hi);
        let (mut x, mut y, dx, dy) = match side {
            0 => (forward, lo, 0.0, ZONE_STEP),
            1 => (hi, forward, -ZONE_STEP, 0.0),
            2 => (backward, hi, 0.0, -ZONE_STEP),
            _ => (lo, backward, ZONE_STEP, 0.0),
        };
        while self.is_legal(x + dx, y + dy) {
            x += dx;
            y += dy;
        }
        if self.centred {
            (cell_centre(x), cell_centre(y))
        } else {
            (x, y)
        }
    }
}

/// Troops to bring: (troop, count) pairs, as parse_army reads "Name:count,Name:count".
pub type Army = Vec<(String, usize)>;

pub fn parse_army(text: &str) -> Result<Army, String> {
    text.split(',')
        .map(|part| {
            let (name, count) = part.rsplit_once(':').ok_or(format!("'{part}' should be Name:count"))?;
            Ok((name.trim().to_string(), count.trim().parse().map_err(|_| format!("bad count in '{part}'"))?))
        })
        .collect()
}

/// A plan as numbers the search can move: per troop type, `groups` drops of (edge position, start time, share).
#[derive(Clone, Debug)]
pub struct Genome(pub Vec<f64>);

pub const GENES_PER_GROUP: usize = 3;
/// Latest drop, in ticks after the battle starts (30 s).
pub const MAX_DROP_TICK: f64 = rules::secs_to_ticks(30) as f64;

/// Split `total` units over groups by softmax shares of `genes` (clamped to +-20), rounding by largest remainder (ties
/// to the lower group) so the counts add up to `total`.
pub fn split_counts(total: usize, genes: &[f64]) -> Vec<usize> {
    let weights: Vec<f64> = genes.iter().map(|g| g.clamp(-20.0, 20.0).exp()).collect();
    let sum: f64 = weights.iter().sum();
    let exact: Vec<f64> = weights.iter().map(|w| w / sum * total as f64).collect();
    let mut counts: Vec<usize> = exact.iter().map(|e| e.floor() as usize).collect();
    let mut order: Vec<usize> = (0..genes.len()).collect();
    order.sort_by(|&a, &b| (exact[b] - exact[b].floor()).total_cmp(&(exact[a] - exact[a].floor())).then(a.cmp(&b)));
    let missing = total - counts.iter().sum::<usize>();
    for &g in order.iter().take(missing) {
        counts[g] += 1;
    }
    counts
}

pub fn decode(genome: &Genome, army: &Army, groups: usize, zone: &DeployZone) -> Plan {
    let mut deploys = Vec::new();
    for (j, (troop, total)) in army.iter().enumerate() {
        let genes = |g: usize, k: usize| genome.0[(j * groups + g) * GENES_PER_GROUP + k];
        let counts = split_counts(*total, &(0..groups).map(|g| genes(g, 2)).collect::<Vec<_>>());
        for (g, &count) in counts.iter().enumerate() {
            if count == 0 {
                continue;
            }
            let (x, y) = zone.point(genes(g, 0));
            let tick = genes(g, 1).clamp(0.0, MAX_DROP_TICK).round() as i64;
            deploys.push(Deploy { tick, troop: troop.clone(), level: None, count, x, y });
        }
    }
    Plan { deploys, ..Default::default() }
}

/// Stars first, then destruction, then speed.
pub fn score(o: &Outcome) -> f64 {
    o.stars as f64 * 100.0 + o.percent as f64 - o.ticks as f64 * 1e-6
}

pub fn simulate(data: &GameData, layout: &Layout, plan: &Plan) -> Result<Outcome, String> {
    let mut battle = Battle::new(data, layout)?;
    battle.schedule(data, plan)?;
    Ok(battle.run())
}

/// A battle set up on each base, ready to clone. Building a battle from a TH18 layout takes about 10 ms and cloning
/// one tens of microseconds, and a clone plays exactly as a fresh battle, so plans are scored on clones.
pub fn prepare(data: &GameData, layouts: &[Layout]) -> Vec<Result<Battle, String>> {
    layouts.iter().map(|l| Battle::new(data, l)).collect()
}

/// One battle of `plan` on a clone of a prepared base.
pub fn simulate_on(data: &GameData, base: &Result<Battle, String>, plan: &Plan) -> Result<Outcome, String> {
    let mut battle = base.clone()?;
    battle.schedule(data, plan)?;
    Ok(battle.run())
}

/// The battle of `plan` on a clone of a prepared base, run to the end, with its warnings.
pub fn replay_on(data: &GameData, base: &Result<Battle, String>, plan: &Plan) -> Result<(Outcome, Vec<String>), String> {
    let mut battle = base.clone()?;
    battle.schedule(data, plan)?;
    while !battle.finished() {
        battle.step();
    }
    Ok((battle.outcome(), battle.warnings))
}

/// Mean score of each plan over the given bases, on all cores.
pub fn evaluate(data: &GameData, layouts: &[Layout], plans: &[Plan], threads: usize) -> Vec<f64> {
    evaluate_on(data, &prepare(data, layouts), plans, threads)
}

/// Mean score of each plan over prepared bases (see [`prepare`]), on `threads` threads taking battles in turn. A plan
/// that cannot be scheduled, or a base that could not be built, scores f64::MIN there.
pub fn evaluate_on(data: &GameData, bases: &[Result<Battle, String>], plans: &[Plan], threads: usize) -> Vec<f64> {
    let jobs = plans.len() * bases.len();
    let next = AtomicUsize::new(0);
    let scored: Vec<(usize, f64)> = std::thread::scope(|s| {
        let handles: Vec<_> = (0..threads.clamp(1, jobs.max(1)))
            .map(|_| {
                s.spawn(|| {
                    let mut out = Vec::new();
                    loop {
                        let job = next.fetch_add(1, Ordering::Relaxed);
                        if job >= jobs {
                            break out;
                        }
                        let (p, b) = (job / bases.len(), job % bases.len());
                        out.push((job, simulate_on(data, &bases[b], &plans[p]).map_or(f64::MIN, |o| score(&o))));
                    }
                })
            })
            .collect();
        handles.into_iter().flat_map(|h| h.join().unwrap()).collect()
    });
    let mut by_job = vec![0.0; jobs];
    for (job, v) in scored {
        by_job[job] = v;
    }
    let mut sums = vec![0.0; plans.len()];
    for (job, v) in by_job.into_iter().enumerate() {
        sums[job / bases.len().max(1)] += v;
    }
    sums.into_iter().map(|v| v / bases.len().max(1) as f64).collect()
}

#[derive(Clone, Debug, Serialize)]
pub struct SearchConfig {
    pub groups: usize,
    pub population: usize,
    pub elite: usize,
    pub iterations: usize,
    pub seed: u64,
    pub threads: usize,
}

/// Cross-entropy search: sample plans around a mean, keep the best, refit, repeat. Returns the best plan found
/// and its mean score over `layouts` (the bases the planner believes it may be facing).
pub fn search(data: &GameData, layouts: &[Layout], zone: &DeployZone, army: &Army, cfg: &SearchConfig) -> (Plan, f64) {
    let n = army.len() * cfg.groups * GENES_PER_GROUP;
    let mut mean = vec![0.0; n];
    let mut sd = vec![0.0; n];
    for j in 0..army.len() {
        for g in 0..cfg.groups {
            let base = (j * cfg.groups + g) * GENES_PER_GROUP;
            mean[base] = (g as f64 + 0.5) * 4.0 / cfg.groups as f64;
            sd[base] = 1.0;
            sd[base + 1] = MAX_DROP_TICK / 4.0;
            sd[base + 2] = 1.0;
        }
    }
    let mut rng = Rng::new(cfg.seed);
    let mut best: Option<(Plan, f64)> = None;
    let bases = prepare(data, layouts);
    for _ in 0..cfg.iterations {
        let genomes: Vec<Genome> = (0..cfg.population).map(|_| Genome((0..n).map(|k| mean[k] + sd[k] * rng.normal()).collect())).collect();
        let plans: Vec<Plan> = genomes.iter().map(|g| decode(g, army, cfg.groups, zone)).collect();
        let scores = evaluate_on(data, &bases, &plans, cfg.threads);
        let mut order: Vec<usize> = (0..genomes.len()).collect();
        order.sort_by(|&a, &b| scores[b].total_cmp(&scores[a]));
        if best.as_ref().is_none_or(|b| scores[order[0]] > b.1) {
            best = Some((plans[order[0]].clone(), scores[order[0]]));
        }
        let elite = &order[..cfg.elite.min(order.len())];
        for k in 0..n {
            let m = elite.iter().map(|&e| genomes[e].0[k]).sum::<f64>() / elite.len() as f64;
            let v = elite.iter().map(|&e| (genomes[e].0[k] - m).powi(2)).sum::<f64>() / elite.len() as f64;
            mean[k] = 0.3 * mean[k] + 0.7 * m;
            let floor = if k % GENES_PER_GROUP == 1 { 10.0 } else { 0.02 };
            sd[k] = (0.3 * sd[k] + 0.7 * v.sqrt()).max(floor);
        }
    }
    best.expect("at least one iteration")
}
