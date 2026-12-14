//! Refining a given plan by local search from it. The army stays as it is; the search moves the plan's drops between
//! the base's numbered deploy spots, its ticks, its heroes' ability ticks and conditions, its spells' targets and the
//! split of a troop's count between its drops, and keeps a change when it raises the mean reward (100 x stars +
//! percent) over the battle seeds on the base given. Each round proposes [`RefineConfig::batch`] neighbours of the
//! plan so far (one to three moves each) and keeps the best one that beats it; ties keep the plan as it is, so a
//! refined plan differs from the given one only where a change paid.
//!
//! Spot `k` is [`DeployZone::point`] on the scouted base's centred zone at s = (k + 0.5) / [`SPOTS_PER_SIDE`]: the
//! deploy spots an Inkling answer names (competition/cocsim/spots.py). The plan comes back in the shape it came in:
//! an answer whose drops name spots names spots, a plan whose drops name points names points (a moved drop at its
//! spot's point), and every field the search does not move is kept as it was. Actions stay in time order with an
//! ability after its hero's deploy and a siege opening after its deploy, as an answer must list them.

use super::{cell_centre, scouted, DeployZone};
use crate::battle::{Battle, Plan};
use crate::data::GameData;
use crate::layout::Layout;
use crate::rng::Rng;
use crate::rules::{ms_to_ticks, BATTLE_TICKS, TICK_MS, TILE};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::sync::atomic::{AtomicUsize, Ordering};

/// Deploy spots round the base, and spots per side of the map's edge walk.
pub const SPOTS: usize = 64;
pub const SPOTS_PER_SIDE: usize = 16;
/// The action types that put units down, each at a spot or point.
pub const DROPS: [&str; 5] = ["deploy", "deploy_hero", "deploy_siege", "deploy_cc", "deploy_recalled"];
/// Highest reward: three stars and 100 percent.
pub const MAX_REWARD: f64 = 400.0;
/// Tick changes a move tries: 0.1, 0.2, 0.5, 1, 2, 4, 8 and 16 s in 16 ms ticks (6, 12, 31, 62, 125, 250, 500, 1000);
/// the sign is drawn separately.
const TICK_STEPS: [i64; 8] = [
    ms_to_ticks(100),
    ms_to_ticks(200),
    ms_to_ticks(500),
    ms_to_ticks(1000),
    ms_to_ticks(2000),
    ms_to_ticks(4000),
    ms_to_ticks(8000),
    ms_to_ticks(16000),
];
/// Changes to a percent condition, and to an after_deploy_ms condition.
const PCT_STEPS: [i64; 4] = [2, 5, 10, 20];
const MS_STEPS: [i64; 6] = [250, 500, 1000, 2000, 4000, 8000];
/// A spell moved by a shift goes up to this many half tiles each way; a retarget picks one of this many buildings
/// nearest its point.
const CAST_HALF_TILES: i64 = 4;
const NEAREST_TARGETS: usize = 8;
/// The square a spell may land in (the map and its border, at cell centres), as an answer must name it.
const CAST_LO: f64 = -2.75;
const CAST_HI: f64 = 46.75;

/// Each spot's point on a centred zone (see [`DeployZone::centred`]).
pub fn spot_points(zone: &DeployZone) -> Vec<(f64, f64)> {
    (0..SPOTS).map(|k| zone.point((k as f64 + 0.5) / SPOTS_PER_SIDE as f64)).collect()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RefineConfig {
    /// Plans scored, the given one included.
    pub budget: usize,
    /// Battle seeds each plan is played at; its reward is the mean.
    pub seeds: Vec<u64>,
    /// Neighbours proposed per round.
    pub batch: usize,
    /// Seed of the search's own choices.
    pub seed: u64,
    pub threads: usize,
}

impl Default for RefineConfig {
    fn default() -> Self {
        RefineConfig { budget: 200, seeds: vec![0, 1, 2], batch: 8, seed: 1, threads: 1 }
    }
}

/// One field of one action that the refined plan changed.
#[derive(Clone, Debug, Serialize)]
pub struct Change {
    /// Index of the action in the given plan.
    pub action: usize,
    #[serde(rename = "type")]
    pub kind: String,
    pub field: String,
    pub from: Value,
    pub to: Value,
}

#[derive(Clone, Debug, Serialize)]
pub struct Refined {
    /// The refined plan, in the given plan's shape.
    pub plan: Value,
    pub before: f64,
    pub after: f64,
    /// Reward at each seed, before and after.
    pub before_seeds: Vec<f64>,
    pub after_seeds: Vec<f64>,
    /// Plans scored (the given one included) and battles played.
    pub evaluations: usize,
    pub battles: usize,
    /// (plans scored so far, reward) for the given plan and after each kept change.
    pub history: Vec<(usize, f64)>,
    /// The moves of each kept change, in order.
    pub kept: Vec<Vec<String>>,
    /// Every field the refined plan changed, by action of the given plan.
    pub changes: Vec<Change>,
    /// Drops name spots (an answer) rather than points.
    pub spot_form: bool,
    /// Each spot's point on this base.
    pub spots: Vec<(f64, f64)>,
}

/// The plan as the search holds it: every action with its index in the given plan.
#[derive(Clone, Debug, PartialEq)]
struct Draft(Vec<(usize, Value)>);

fn kind(a: &Value) -> &str {
    a.get("type").and_then(Value::as_str).unwrap_or("")
}

fn tick(a: &Value) -> Option<i64> {
    a.get("tick").and_then(Value::as_i64)
}

fn is_drop(a: &Value) -> bool {
    DROPS.contains(&kind(a))
}

fn hero(a: &Value) -> Option<&str> {
    a.get("hero").and_then(Value::as_str)
}

fn point(a: &Value) -> Option<(f64, f64)> {
    Some((a.get("x")?.as_f64()?, a.get("y")?.as_f64()?))
}

/// A number written as JSON: whole numbers as integers, as an answer writes them.
fn num(v: f64) -> Value {
    if v.fract() == 0.0 && v.abs() < 1e15 {
        json!(v as i64)
    } else {
        json!(v)
    }
}

/// A step from `steps`, with a random sign.
fn signed(steps: &[i64], rng: &mut Rng) -> i64 {
    let s = steps[(rng.next_u64() % steps.len() as u64) as usize];
    if rng.uniform() < 0.5 {
        -s
    } else {
        s
    }
}

fn pick<T: Copy>(items: &[T], rng: &mut Rng) -> Option<T> {
    (!items.is_empty()).then(|| items[(rng.next_u64() % items.len() as u64) as usize])
}

/// Stable time order: an action by its tick; an ability with only a condition by its hero's deploy tick, so it stays
/// after that deploy (it sorts after the deploy, which held the earlier place).
fn reorder(actions: &mut [(usize, Value)]) {
    let deployed =
        |actions: &[(usize, Value)], h: &str| actions.iter().find(|(_, a)| kind(a) == "deploy_hero" && hero(a) == Some(h)).and_then(|(_, a)| tick(a));
    let mut last = 0;
    let keys: Vec<i64> = actions
        .iter()
        .map(|(_, a)| {
            let key = tick(a).or_else(|| hero(a).and_then(|h| deployed(actions, h))).unwrap_or(last);
            last = key;
            key
        })
        .collect();
    let mut order: Vec<usize> = (0..actions.len()).collect();
    order.sort_by_key(|&i| keys[i]);
    let sorted: Vec<(usize, Value)> = order.iter().map(|&i| actions[i].clone()).collect();
    actions.clone_from_slice(&sorted);
}

/// Ticks within the battle and in list order, every ability after its hero's deploy, the siege opened after its
/// deploy: the order rules of an answer (competition/cocsim/plan.py) that moves can break.
fn in_order(actions: &[(usize, Value)]) -> bool {
    let mut last = 0;
    let mut heroes: Vec<&str> = Vec::new();
    let mut siege = false;
    for (_, a) in actions {
        if let Some(t) = tick(a) {
            if t < last || t >= BATTLE_TICKS {
                return false;
            }
            last = t;
        }
        match kind(a) {
            "deploy_hero" => heroes.extend(hero(a)),
            "ability" if !hero(a).is_some_and(|h| heroes.contains(&h)) => return false,
            "deploy_siege" => siege = true,
            "open_siege" if !siege => return false,
            _ => {}
        }
    }
    true
}

/// What the search may change on one base.
struct Mover {
    spots: Vec<(f64, f64)>,
    spot_form: bool,
    /// Centres (tiles) of the scouted base's buildings other than walls: where a retargeted spell may go.
    targets: Vec<(f64, f64)>,
}

impl Mover {
    /// The spot a drop is at: the one it names, or the one whose point is nearest its point.
    fn spot_of(&self, a: &Value) -> usize {
        if let Some(k) = a.get("spot").and_then(Value::as_u64) {
            return k as usize;
        }
        let (x, y) = point(a).unwrap_or_default();
        (0..SPOTS)
            .min_by(|&i, &j| {
                let d = |k: usize| (self.spots[k].0 - x).hypot(self.spots[k].1 - y);
                d(i).total_cmp(&d(j)).then(i.cmp(&j))
            })
            .unwrap_or(0)
    }

    fn drop_point(&self, a: &Value) -> (f64, f64) {
        match a.get("spot").and_then(Value::as_u64) {
            Some(k) => self.spots[k as usize],
            None => point(a).unwrap_or_default(),
        }
    }

    fn put(&self, a: &mut Value, k: usize) {
        if self.spot_form {
            a["spot"] = json!(k);
        } else {
            a["x"] = num(self.spots[k].0);
            a["y"] = num(self.spots[k].1);
        }
    }

    /// A spot near `from` (1 to 4 along the walk, either way), sometimes any other spot.
    fn near_spot(&self, from: usize, rng: &mut Rng) -> usize {
        if rng.uniform() < 0.1 {
            return (from + 1 + (rng.next_u64() % (SPOTS as u64 - 1)) as usize) % SPOTS;
        }
        (from as i64 + signed(&[1, 2, 3, 4], rng)).rem_euclid(SPOTS as i64) as usize
    }

    /// The plan as the battle reads it: drops at their spots' points, the battle seed set.
    fn compile(&self, top: &Map<String, Value>, d: &Draft, seed: u64) -> Result<Plan, String> {
        let actions: Vec<Value> =
            d.0.iter()
                .map(|(_, a)| {
                    let mut a = a.clone();
                    if let Some(obj) = a.as_object_mut() {
                        if let Some(k) = obj.remove("spot").and_then(|k| k.as_u64()) {
                            let (x, y) = self.spots[k as usize];
                            obj.insert("x".into(), json!(x));
                            obj.insert("y".into(), json!(y));
                        }
                    }
                    a
                })
                .collect();
        let mut obj = top.clone();
        obj.insert("actions".into(), Value::Array(actions));
        let mut plan: Plan = serde_json::from_value(Value::Object(obj)).map_err(|e| format!("plan: {e}"))?;
        plan.seed = Some(seed);
        Ok(plan)
    }

    /// A neighbour of `d`: one to three moves, in time order again. None when no move applied or the result breaks
    /// the order rules.
    fn propose(&self, d: &Draft, rng: &mut Rng) -> Option<(Draft, Vec<String>)> {
        let mut next = d.clone();
        let moves = 1 + usize::from(rng.uniform() < 0.4) + usize::from(rng.uniform() < 0.1);
        let mut said = Vec::new();
        for _ in 0..moves {
            if let Some(s) = (0..20).find_map(|_| self.one_move(&mut next.0, rng)) {
                said.push(s);
            }
        }
        reorder(&mut next.0);
        (!said.is_empty() && next != *d && in_order(&next.0)).then_some((next, said))
    }

    /// One random move on `actions`, described; None when the drawn move does not apply or changes nothing.
    fn one_move(&self, actions: &mut [(usize, Value)], rng: &mut Rng) -> Option<String> {
        let of = |f: &dyn Fn(&Value) -> bool| -> Vec<usize> { (0..actions.len()).filter(|&i| f(&actions[i].1)).collect() };
        let drops = of(&|a| is_drop(a));
        let r = rng.uniform() * 100.0;
        if r < 25.0 {
            // One drop to a nearby spot.
            let i = pick(&drops, rng)?;
            let from = self.spot_of(&actions[i].1);
            let to = self.near_spot(from, rng);
            if self.spots[to] == self.drop_point(&actions[i].1) {
                return None;
            }
            self.put(&mut actions[i].1, to);
            Some(format!("action {} ({}) spot {from} -> {to}", actions[i].0, kind(&actions[i].1)))
        } else if r < 35.0 {
            // Every drop at one point (a wave) to a nearby spot.
            let i = pick(&drops, rng)?;
            let p = self.drop_point(&actions[i].1);
            let from = self.spot_of(&actions[i].1);
            let to = self.near_spot(from, rng);
            if self.spots[to] == p {
                return None;
            }
            let wave: Vec<usize> = drops.iter().copied().filter(|&j| self.drop_point(&actions[j].1) == p).collect();
            for &j in &wave {
                self.put(&mut actions[j].1, to);
            }
            Some(format!("{} drops at spot {from} -> {to}", wave.len()))
        } else if r < 38.0 {
            // The whole attack round the base by one or two spots.
            let by = signed(&[1, 2], rng);
            for &j in &drops {
                let k = (self.spot_of(&actions[j].1) as i64 + by).rem_euclid(SPOTS as i64) as usize;
                self.put(&mut actions[j].1, k);
            }
            (!drops.is_empty()).then(|| format!("every drop {by:+} spots"))
        } else if r < 58.0 {
            // One action's tick.
            let i = pick(&of(&|a| tick(a).is_some()), rng)?;
            self.retime(actions, i, signed(&TICK_STEPS, rng))
        } else if r < 65.0 {
            // Every action from one on, earlier or later.
            let timed = of(&|a| tick(a).is_some());
            let p = pick(&timed, rng)?;
            let delta = signed(&TICK_STEPS, rng);
            let floor = actions[..p].iter().filter_map(|(_, a)| tick(a)).max().unwrap_or(0);
            let mut moved = false;
            for (_, a) in actions[p..].iter_mut() {
                if let Some(t) = tick(a) {
                    let new = (t + delta).clamp(floor, BATTLE_TICKS - 1);
                    moved |= new != t;
                    a["tick"] = json!(new);
                }
            }
            moved.then(|| format!("actions from {} on {delta:+} ticks", actions[p].0))
        } else if r < 77.0 {
            // A hero's ability: its condition's value, or its tick.
            let i = pick(&of(&|a| kind(a) == "ability"), rng)?;
            let when = actions[i].1.get("when").and_then(Value::as_object).and_then(|w| w.iter().next()).map(|(k, v)| (k.clone(), v.as_i64()));
            match when {
                Some((key, Some(v))) if tick(&actions[i].1).is_none() || rng.uniform() < 0.5 => {
                    let (lo, hi, steps): (i64, i64, &[i64]) = match key.as_str() {
                        "after_deploy_ms" => (0, BATTLE_TICKS * TICK_MS - 1, &MS_STEPS),
                        "percent_at_least" => (1, 100, &PCT_STEPS),
                        _ => (1, 99, &PCT_STEPS),
                    };
                    let new = (v + signed(steps, rng)).clamp(lo, hi);
                    if new == v {
                        return None;
                    }
                    actions[i].1["when"] = json!({ key.clone(): new });
                    Some(format!("action {} ability {key} {v} -> {new}", actions[i].0))
                }
                _ if tick(&actions[i].1).is_some() => self.retime(actions, i, signed(&TICK_STEPS, rng)),
                _ => None,
            }
        } else if r < 95.0 {
            // A spell's point: a shift of a few half tiles, or onto a building near it.
            let i = pick(&of(&|a| kind(a) == "cast" && point(a).is_some()), rng)?;
            let (x, y) = point(&actions[i].1)?;
            let (nx, ny) = if rng.uniform() < 0.75 {
                let step = |rng: &mut Rng| ((rng.next_u64() % (2 * CAST_HALF_TILES as u64 + 1)) as i64 - CAST_HALF_TILES) as f64 * 0.5;
                ((x + step(rng)).clamp(CAST_LO, CAST_HI), (y + step(rng)).clamp(CAST_LO, CAST_HI))
            } else {
                let mut near: Vec<(f64, f64)> = self.targets.iter().copied().filter(|t| (t.0 - x).hypot(t.1 - y) > 0.75).collect();
                near.sort_by(|a, b| (a.0 - x).hypot(a.1 - y).total_cmp(&(b.0 - x).hypot(b.1 - y)));
                let t = pick(&near[..near.len().min(NEAREST_TARGETS)], rng)?;
                (cell_centre(t.0), cell_centre(t.1))
            };
            if (nx, ny) == (x, y) {
                return None;
            }
            actions[i].1["x"] = num(nx);
            actions[i].1["y"] = num(ny);
            Some(format!("action {} cast {} at ({x}, {y}) -> ({nx}, {ny})", actions[i].0, actions[i].1["spell"].as_str().unwrap_or("?")))
        } else {
            // Some of one drop's troops to another drop of the same troop.
            let deploys = of(&|a| kind(a) == "deploy" && a.get("count").and_then(Value::as_u64).unwrap_or(1) >= 2);
            let i = pick(&deploys, rng)?;
            let troop = actions[i].1.get("troop").cloned();
            let others = of(&|a| kind(a) == "deploy" && a.get("troop").cloned() == troop);
            let j = pick(&others.into_iter().filter(|&j| j != i).collect::<Vec<_>>(), rng)?;
            let count = |a: &Value| a.get("count").and_then(Value::as_u64).unwrap_or(1);
            let (ci, cj) = (count(&actions[i].1), count(&actions[j].1));
            let n = 1 + rng.next_u64() % (ci / 2).max(1);
            actions[i].1["count"] = json!(ci - n);
            actions[j].1["count"] = json!(cj + n);
            Some(format!("{n} {} from action {} to action {}", troop.as_ref().and_then(Value::as_str).unwrap_or("?"), actions[i].0, actions[j].0))
        }
    }

    /// Move action `i`'s tick by `delta`, within the battle. A hero's deploy takes its ability's tick along, a siege's
    /// deploy its opening; an ability stays at or after its hero's deploy, an opening after its siege's deploy.
    fn retime(&self, actions: &mut [(usize, Value)], i: usize, delta: i64) -> Option<String> {
        let t = tick(&actions[i].1)?;
        let a = &actions[i].1;
        let tick_where = |f: &dyn Fn(&Value) -> bool| actions.iter().find(|(_, b)| f(b)).and_then(|(_, b)| tick(b));
        let lo = match kind(a) {
            "ability" => {
                let h = hero(a).map(str::to_string);
                tick_where(&|b| kind(b) == "deploy_hero" && hero(b).map(str::to_string) == h).unwrap_or(0)
            }
            "open_siege" => tick_where(&|b| kind(b) == "deploy_siege").unwrap_or(0),
            _ => 0,
        };
        let new = (t + delta).clamp(lo, BATTLE_TICKS - 1);
        if new == t {
            return None;
        }
        let follower = match kind(a) {
            "deploy_hero" => {
                let h = hero(a).map(str::to_string);
                actions.iter().position(|(_, b)| kind(b) == "ability" && hero(b).map(str::to_string) == h && tick(b).is_some())
            }
            "deploy_siege" => actions.iter().position(|(_, b)| kind(b) == "open_siege"),
            _ => None,
        };
        actions[i].1["tick"] = json!(new);
        if let Some(f) = follower {
            let ft = tick(&actions[f].1).unwrap_or(t);
            actions[f].1["tick"] = json!((ft + new - t).clamp(new, BATTLE_TICKS - 1));
        }
        Some(format!("action {} ({}) tick {t} -> {new}", actions[i].0, kind(&actions[i].1)))
    }
}

/// Reward (100 x stars + percent) of each plan at each seed, on clones of the prepared base, on `threads` threads
/// taking battles in turn; a plan the battle refuses scores None.
fn play_all(data: &GameData, base: &Battle, plans: &[Vec<Plan>], threads: usize) -> Vec<Option<Vec<f64>>> {
    let seeds = plans.first().map_or(0, Vec::len);
    let jobs = plans.len() * seeds;
    let next = AtomicUsize::new(0);
    let done: Vec<(usize, Option<f64>)> = std::thread::scope(|s| {
        let handles: Vec<_> = (0..threads.clamp(1, jobs.max(1)))
            .map(|_| {
                s.spawn(|| {
                    let mut out = Vec::new();
                    loop {
                        let job = next.fetch_add(1, Ordering::Relaxed);
                        if job >= jobs {
                            break out;
                        }
                        let mut battle = base.clone();
                        let reward = battle.schedule(data, &plans[job / seeds][job % seeds]).ok().map(|_| {
                            let o = battle.run();
                            100.0 * o.stars as f64 + o.percent as f64
                        });
                        out.push((job, reward));
                    }
                })
            })
            .collect();
        handles.into_iter().flat_map(|h| h.join().unwrap()).collect()
    });
    let mut by_job = vec![None; jobs];
    for (job, r) in done {
        by_job[job] = r;
    }
    by_job.chunks(seeds.max(1)).take(plans.len()).map(|c| c.iter().copied().collect::<Option<Vec<f64>>>()).collect()
}

fn mean(v: &[f64]) -> f64 {
    v.iter().sum::<f64>() / v.len().max(1) as f64
}

/// Refine `plan` (a plan with an army and actions, its drops at spots or points) on the full base `full`.
pub fn refine(data: &GameData, full: &Layout, plan: &Value, cfg: &RefineConfig) -> Result<Refined, String> {
    let mut top = plan.as_object().cloned().ok_or("the plan must be a JSON object")?;
    if top.get("deploys").and_then(Value::as_array).is_some_and(|d| !d.is_empty()) {
        return Err("refine reads plans whose drops are actions; this one has \"deploys\"".into());
    }
    if cfg.seeds.is_empty() {
        return Err("refine needs at least one battle seed".into());
    }
    let actions = match top.remove("actions") {
        Some(Value::Array(a)) if !a.is_empty() => a,
        _ => return Err("the plan has no actions".into()),
    };
    let scout = scouted(data, full);
    let zone = DeployZone::new(data, &scout).centred();
    let spots = spot_points(&zone);
    let spot_form = actions.iter().any(|a| a.get("spot").is_some());
    for (i, a) in actions.iter().enumerate() {
        if !a.is_object() {
            return Err(format!("action {i} is not an object"));
        }
        if is_drop(a) {
            let ok = if spot_form { a.get("spot").and_then(Value::as_u64).is_some_and(|k| (k as usize) < SPOTS) } else { point(a).is_some() };
            if !ok {
                let want = if spot_form { format!("a spot in 0..{SPOTS}") } else { "a point (x, y)".to_string() };
                return Err(format!("action {i} ({}) needs {want}, as the plan's other drops have", kind(a)));
            }
        }
    }
    let targets: Vec<(f64, f64)> = Battle::new(data, &scout)?
        .buildings
        .iter()
        .filter(|b| !b.spec.is_wall())
        .map(|b| (b.center.x as f64 / TILE as f64, b.center.y as f64 / TILE as f64))
        .collect();
    let mover = Mover { spots: spots.clone(), spot_form, targets };
    let base = Battle::new(data, full)?;
    let given = Draft(actions.into_iter().enumerate().collect());
    let score = |drafts: &[&Draft]| -> Result<Vec<Option<Vec<f64>>>, String> {
        let plans: Vec<Vec<Plan>> =
            drafts.iter().map(|d| cfg.seeds.iter().map(|&s| mover.compile(&top, d, s)).collect()).collect::<Result<_, _>>()?;
        Ok(play_all(data, &base, &plans, cfg.threads))
    };
    let before_seeds = score(&[&given])?.remove(0).ok_or("the battle refuses the plan on this base")?;
    let (before, mut best_seeds) = (mean(&before_seeds), before_seeds.clone());
    let (mut best, mut best_reward) = (given.clone(), before);
    let (mut evaluations, mut history, mut kept) = (1, vec![(1, before)], Vec::new());
    let mut rng = Rng::new(cfg.seed);
    while evaluations < cfg.budget && best_reward < MAX_REWARD {
        let want = cfg.batch.max(1).min(cfg.budget - evaluations);
        let mut proposals = Vec::new();
        for _ in 0..50 * want {
            if proposals.len() == want {
                break;
            }
            proposals.extend(mover.propose(&best, &mut rng));
        }
        if proposals.is_empty() {
            break;
        }
        let rewards = score(&proposals.iter().map(|(d, _)| d).collect::<Vec<_>>())?;
        evaluations += proposals.len();
        let top_k = (0..proposals.len()).filter_map(|k| rewards[k].as_ref().map(|r| (k, mean(r)))).fold(None, |acc: Option<(usize, f64)>, (k, r)| {
            if acc.is_none_or(|(_, b)| r > b) {
                Some((k, r))
            } else {
                acc
            }
        });
        if let Some((k, r)) = top_k.filter(|&(_, r)| r > best_reward + 1e-9) {
            best_seeds = rewards[k].clone().unwrap_or_default();
            let (d, said) = proposals.swap_remove(k);
            (best, best_reward) = (d, r);
            history.push((evaluations, r));
            kept.push(said);
        }
    }
    let changes = diff(&given, &best);
    let mut out = top;
    out.insert("actions".into(), Value::Array(best.0.into_iter().map(|(_, a)| a).collect()));
    Ok(Refined {
        plan: Value::Object(out),
        before,
        after: best_reward,
        before_seeds,
        after_seeds: best_seeds,
        evaluations,
        battles: evaluations * cfg.seeds.len(),
        history,
        kept,
        changes,
        spot_form,
        spots,
    })
}

/// Every field of every action that differs between the given plan and the refined one.
fn diff(given: &Draft, refined: &Draft) -> Vec<Change> {
    let mut out = Vec::new();
    for (id, a) in &given.0 {
        let Some((_, b)) = refined.0.iter().find(|(j, _)| j == id) else { continue };
        let mut fields: Vec<&String> = a.as_object().into_iter().flat_map(|o| o.keys()).collect();
        fields.extend(b.as_object().into_iter().flat_map(|o| o.keys()).filter(|k| a.get(k.as_str()).is_none()));
        for f in fields {
            let (x, y) = (a.get(f.as_str()).cloned().unwrap_or(Value::Null), b.get(f.as_str()).cloned().unwrap_or(Value::Null));
            let same = match (x.as_f64(), y.as_f64()) {
                (Some(p), Some(q)) => p == q,
                _ => x == y,
            };
            if !same {
                out.push(Change { action: *id, kind: kind(a).to_string(), field: f.clone(), from: x, to: y });
            }
        }
    }
    out
}
