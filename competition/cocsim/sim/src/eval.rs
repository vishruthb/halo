//! Attack evaluation: the grid's eight symmetries, versioned eval suites with leakage checks, the scoring protocol
//! and cluster-bootstrap statistics.
//!
//! Protocol: a policy sees the observed base ([`observe`]: no traps, no hidden buildings, no Clan Castle troops) and
//! its own loadout: the run's troops, or, when the run gives none, whatever army its plan brings within the export's
//! caps (heroes, equipment, pets, spells, siege machine, Clan Castle troops and spells). It may guess what is hidden
//! only from the suite's training pool. Its plan is played on the full base once per battle seed. A plan that does
//! not parse or breaks the rules ([`check_plan`]) scores 0 stars and 0% and is flagged invalid.
//! Statistics weight every base equally: rows (symmetries, seeds) are averaged inside a base first, and confidence
//! intervals come from resampling bases, or whole near-copy groups of bases.
//!
//! Training and eval files stay apart. A training-pool folder ([`write_trainpool`], `coceval trainpool`) holds copies
//! of the training layouts and an index, and nothing that names or hashes an eval base. It is the only view of the
//! layouts a planner or a trainer gets: `cmd:` planners and `coceval cases` files are pointed at one, and the PPO env
//! and any other trainer must load bases only from one, never from the layouts root (which also holds the dev,
//! heldout, shift and real bases and their traps). Eval runs (`coceval run`, `cases`, `symcheck`) are the only place
//! eval files are read. See [`Runner::case_input`] for what a planner is given. Folders a planner is pointed at keep
//! out of the layouts root and out of any folder holding it ([`check_planner_folder`]), since a planner can list the
//! folder around what it is given. This is a convention the harness keeps, not a sandbox: a planner running as the
//! same user can still read any file it can name.

use crate::army::Action;
use crate::battle::{Battle, Outcome, Plan};
use crate::data::GameData;
use crate::layout::{Layout, GRID};
use crate::plan::{self, Army, DeployZone, Donor, Rng, SearchConfig};
use crate::rules;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

// ---------------------------------------------------------------------------------------------------------------
// Symmetries

/// One of the eight symmetries of the square grid, as x' = a x + b y and y' = c x + d y, shifted by GRID where a row
/// has a minus sign so the grid maps onto itself. x runs right and y down.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Sym(u8);

const MATRICES: [[i64; 4]; 8] = [
    [1, 0, 0, 1],   // identity
    [0, -1, 1, 0],  // quarter turn clockwise on screen
    [-1, 0, 0, -1], // half turn
    [0, 1, -1, 0],  // quarter turn anticlockwise
    [-1, 0, 0, 1],  // mirror left-right
    [1, 0, 0, -1],  // mirror top-bottom
    [0, 1, 1, 0],   // mirror on the main diagonal (x and y swap)
    [0, -1, -1, 0], // mirror on the other diagonal
];
const SYM_NAMES: [&str; 8] = ["id", "r90", "r180", "r270", "flip-x", "flip-y", "diag", "anti-diag"];

impl Sym {
    pub const IDENTITY: Sym = Sym(0);

    pub fn new(k: u8) -> Result<Sym, String> {
        if k < 8 {
            Ok(Sym(k))
        } else {
            Err(format!("symmetry {k} is not in 0..8"))
        }
    }

    pub fn all() -> impl Iterator<Item = Sym> {
        (0..8).map(Sym)
    }

    pub fn index(self) -> u8 {
        self.0
    }

    pub fn name(self) -> &'static str {
        SYM_NAMES[self.0 as usize]
    }

    fn m(self) -> [i64; 4] {
        MATRICES[self.0 as usize]
    }

    /// A grid point (tile units; corners of tiles are integers).
    pub fn grid_point(self, x: i64, y: i64) -> (i64, i64) {
        let [a, b, c, d] = self.m();
        let shift = |p: i64, q: i64| if p + q < 0 { GRID } else { 0 };
        (a * x + b * y + shift(a, b), c * x + d * y + shift(c, d))
    }

    /// A point in tile units, such as a drop spot (which may lie outside 0..GRID).
    pub fn point(self, x: f64, y: f64) -> (f64, f64) {
        let [a, b, c, d] = self.m().map(|v| v as f64);
        let g = GRID as f64;
        let shift = |p: f64, q: f64| if p + q < 0.0 { g } else { 0.0 };
        (a * x + b * y + shift(a, b), c * x + d * y + shift(c, d))
    }

    /// Top-left tile of a `w`-wide square footprint whose top-left tile was (x, y): the corner of the moved square.
    pub fn tile(self, x: i64, y: i64, w: i64) -> (i64, i64) {
        let (x0, y0) = self.grid_point(x, y);
        let (x1, y1) = self.grid_point(x + w, y + w);
        (x0.min(x1), y0.min(y1))
    }

    /// A layout facing turned with the grid. The facing's direction comes from [`rules::facing_vector`] and the
    /// result is the whole degree whose direction matches the turned one, so this follows that hypothesis's convention.
    pub fn facing(self, degrees: i64) -> i64 {
        let (vx, vy) = rules::facing_vector(degrees);
        let [a, b, c, d] = self.m().map(|v| v as f64);
        let (wx, wy) = (a * vx + b * vy, c * vx + d * vy);
        let miss = |g: i64| {
            let (gx, gy) = rules::facing_vector(g);
            (gx - wx).powi(2) + (gy - wy).powi(2)
        };
        (0..360).min_by(|&p, &q| miss(p).total_cmp(&miss(q))).expect("360 candidates")
    }

    /// `self` applied after `first`.
    pub fn compose(self, first: Sym) -> Sym {
        let ([a, b, c, d], [e, f, g, h]) = (self.m(), first.m());
        let m = [a * e + b * g, a * f + b * h, c * e + d * g, c * f + d * h];
        Sym(MATRICES.iter().position(|x| *x == m).expect("the eight matrices form a group") as u8)
    }

    pub fn inverse(self) -> Sym {
        Sym::all().find(|s| s.compose(self) == Sym::IDENTITY).expect("every symmetry has an inverse")
    }

    /// The plan with every position moved by the symmetry: troop drops (`deploys` and deploy actions), hero, siege,
    /// Clan Castle and recalled-troop drops, and spell targets. Abilities and siege openings carry no position and
    /// stay as they are; so do the army, ticks and the seed.
    pub fn plan(self, plan: &Plan) -> Plan {
        let mut out = plan.clone();
        for d in &mut out.deploys {
            (d.x, d.y) = self.point(d.x, d.y);
        }
        for a in &mut out.actions {
            match a {
                Action::Deploy(d) => (d.x, d.y) = self.point(d.x, d.y),
                Action::DeployHero { x, y, .. }
                | Action::Cast { x, y, .. }
                | Action::DeploySiege { x, y, .. }
                | Action::DeployCc { x, y, .. }
                | Action::DeployRecalled { x, y, .. } => (*x, *y) = self.point(*x, *y),
                Action::Ability { .. } | Action::OpenSiege { .. } => {}
            }
        }
        out
    }
}

/// A placement's square footprint in tiles: the export's Width, a hero banner's square, 1 for ids the export lacks.
pub fn footprint(data: &GameData, id: &str) -> i64 {
    if id == "hero-banner" {
        return rules::HERO_BANNER_TILES;
    }
    data.resolve(id).and_then(|(s, n)| data.row(s, &n, None).ok().map(|r| r.int("Width").max(1))).unwrap_or(1)
}

// ---------------------------------------------------------------------------------------------------------------
// Checksums (SHA-256, FIPS 180-4), so suites can pin layout files without a new dependency.

const SHA_K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3,
    0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13,
    0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208,
    0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

/// Lowercase hex SHA-256 of `bytes`.
pub fn sha256(bytes: &[u8]) -> String {
    let mut h: [u32; 8] = [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];
    let mut tail = bytes[bytes.len() / 64 * 64..].to_vec();
    tail.push(0x80);
    while tail.len() % 64 != 56 {
        tail.push(0);
    }
    tail.extend_from_slice(&(bytes.len() as u64).wrapping_mul(8).to_be_bytes());
    for block in bytes[..bytes.len() / 64 * 64].chunks(64).chain(tail.chunks(64)) {
        let mut w = [0u32; 64];
        for (i, word) in block.chunks(4).enumerate() {
            w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let mut v = h;
        for (k, wi) in SHA_K.iter().zip(w.iter()) {
            let [a, b, c, d, e, f, g, hh] = v;
            let t1 = hh
                .wrapping_add(e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25))
                .wrapping_add((e & f) ^ (!e & g))
                .wrapping_add(*k)
                .wrapping_add(*wi);
            let t2 = (a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22)).wrapping_add((a & b) ^ (a & c) ^ (b & c));
            v = [t1.wrapping_add(t2), a, b, c, d.wrapping_add(t1), e, f, g];
        }
        for (x, y) in h.iter_mut().zip(v) {
            *x = x.wrapping_add(y);
        }
    }
    h.iter().map(|x| format!("{x:08x}")).collect()
}

pub fn sha256_file(path: &Path) -> Result<String, String> {
    std::fs::read(path).map(|b| sha256(&b)).map_err(|e| format!("{}: {e}", path.display()))
}

// ---------------------------------------------------------------------------------------------------------------
// Near-copies

/// The fetcher's near-copy threshold: placement Jaccard of (defId, x, y) at or above this is the same design.
pub const NEAR_COPY: f64 = 0.6;
/// A second near-copy test for designs moved by a tile or two (a TH17 base reused at TH18, say), which exact positions
/// miss: at least this share of each base's non-wall buildings has one of the same type within NEAR_TILES tiles.
/// Unrelated public bases stay near 0.15 and below 0.3.
pub const NEAR_OVERLAP: f64 = 0.5;
pub const NEAR_TILES: i64 = 2;

/// Every placement's (defId, x, y) as a sorted set of numbers; `ids` numbers the defIds consistently across layouts.
pub fn cells(layout: &Layout, ids: &mut HashMap<String, u64>) -> Vec<u64> {
    let mut out: Vec<u64> = layout
        .buildings
        .iter()
        .map(|p| {
            let next = ids.len() as u64;
            let id = *ids.entry(p.id.clone()).or_insert(next);
            (id << 32) | (((p.x + 0x8000) as u64 & 0xffff) << 16) | ((p.y + 0x8000) as u64 & 0xffff)
        })
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// |a & b| / |a | b| of two sorted sets; two empty sets count as identical.
pub fn jaccard(a: &[u64], b: &[u64]) -> f64 {
    jaccard_shifted(a, b, 0, 0)
}

/// [`jaccard`] with every cell of `a` moved by (dx, dy) tiles. Adding one offset keeps `a` sorted: the fields of a
/// cell sit near 0x8000, far from carrying into each other.
fn jaccard_shifted(a: &[u64], b: &[u64], dx: i64, dy: i64) -> f64 {
    let off = (dx << 16) + dy;
    let (mut i, mut j, mut both) = (0, 0, 0usize);
    while i < a.len() && j < b.len() {
        match ((a[i] as i64 + off) as u64).cmp(&b[j]) {
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
            std::cmp::Ordering::Equal => {
                both += 1;
                i += 1;
                j += 1;
            }
        }
    }
    let union = a.len() + b.len() - both;
    if union == 0 {
        1.0
    } else {
        both as f64 / union as f64
    }
}

/// What near-copy checks compare: the cells, the non-wall buildings' centres (type, then doubled coordinates so they
/// stay integers; sorted) and the Town Hall's tile.
pub struct Shape {
    cells: Vec<u64>,
    centres: Vec<(u64, i64, i64)>,
    town_hall: Option<(i64, i64)>,
}

pub fn shape(data: &GameData, layout: &Layout, ids: &mut HashMap<String, u64>) -> Shape {
    let cells = cells(layout, ids);
    let mut centres: Vec<(u64, i64, i64)> = layout
        .buildings
        .iter()
        .filter(|p| p.id != "wall")
        .map(|p| {
            let w = footprint(data, &p.id);
            (ids[&p.id], 2 * p.x + w, 2 * p.y + w)
        })
        .collect();
    centres.sort_unstable();
    Shape { cells, centres, town_hall: plan::town_hall(data, layout) }
}

/// The smaller of two shares: of `a`'s buildings (moved by dx, dy tiles) with a same-type building of `b` within
/// NEAR_TILES tiles on both axes, and of `b`'s with one of `a`'s.
fn overlap(a: &[(u64, i64, i64)], b: &[(u64, i64, i64)], dx: i64, dy: i64) -> f64 {
    let r = 2 * NEAR_TILES;
    let (mut near_a, mut near_b) = (vec![false; a.len()], vec![false; b.len()]);
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        match a[i].0.cmp(&b[j].0) {
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
            std::cmp::Ordering::Equal => {
                let id = a[i].0;
                let a_end = i + a[i..].iter().take_while(|c| c.0 == id).count();
                let b_end = j + b[j..].iter().take_while(|c| c.0 == id).count();
                for p in i..a_end {
                    for q in j..b_end {
                        if (a[p].1 + 2 * dx - b[q].1).abs() <= r && (a[p].2 + 2 * dy - b[q].2).abs() <= r {
                            (near_a[p], near_b[q]) = (true, true);
                        }
                    }
                }
                (i, j) = (a_end, b_end);
            }
        }
    }
    let share = |near: &[bool]| if near.is_empty() { 0.0 } else { near.iter().filter(|n| **n).count() as f64 / near.len() as f64 };
    share(&near_a).min(share(&near_b))
}

/// A base in a suite: its layouts folder (relative to the layouts root), slug and near-copy group.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct BaseRef {
    pub source: String,
    pub slug: String,
    pub group: String,
}

impl BaseRef {
    pub fn path(&self) -> String {
        format!("{}/{}.json", self.source, self.slug)
    }

    pub fn key(&self) -> String {
        format!("{}/{}", self.source, self.slug)
    }
}

/// A base that matched another: `sym` applied to `base`, then a move by `shift` tiles (zero, or what puts the Town
/// Halls on each other), gives placement Jaccard `jaccard` and building overlap `overlap` with `other`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct NearCopy {
    pub base: BaseRef,
    pub other: BaseRef,
    pub other_set: String,
    pub sym: u8,
    pub shift: [i64; 2],
    pub jaccard: f64,
    pub overlap: f64,
}

impl NearCopy {
    /// How far past the thresholds the match is: 1 or more is a near-copy.
    pub fn strength(&self) -> f64 {
        (self.jaccard / NEAR_COPY).max(self.overlap / NEAR_OVERLAP)
    }
}

fn round4(v: f64) -> f64 {
    (v * 1e4).round() / 1e4
}

/// For each of `bases`, its closest near-copy among `targets` (see [`NEAR_COPY`] and [`NEAR_OVERLAP`]) under any
/// symmetry, as placed or moved so the Town Halls coincide. `skip(base, set, target)` excludes pairs (the same base,
/// the same set). Targets are labelled with their set. Measures are rounded to 4 decimals so suites reproduce exactly.
pub fn near_copies(
    data: &GameData,
    bases: &[(BaseRef, &Layout)],
    targets: &[(String, BaseRef, &Layout)],
    skip: impl Fn(&BaseRef, &str, &BaseRef) -> bool,
) -> Vec<NearCopy> {
    let mut ids = HashMap::new();
    let target_shapes: Vec<Shape> = targets.iter().map(|(_, _, l)| shape(data, l, &mut ids)).collect();
    let mut out = Vec::new();
    for (base, layout) in bases {
        let turned: Vec<Shape> = Sym::all().map(|s| shape(data, &layout.transformed(data, s), &mut ids)).collect();
        let mut best: Option<NearCopy> = None;
        for ((set, target, _), ts) in targets.iter().zip(&target_shapes) {
            if skip(base, set, target) {
                continue;
            }
            for (s, bs) in turned.iter().enumerate() {
                let aligned = match (bs.town_hall, ts.town_hall) {
                    (Some(a), Some(b)) if a != b => Some((b.0 - a.0, b.1 - a.1)),
                    _ => None,
                };
                for (dx, dy) in std::iter::once((0, 0)).chain(aligned) {
                    let found = NearCopy {
                        base: base.clone(),
                        other: target.clone(),
                        other_set: set.clone(),
                        sym: s as u8,
                        shift: [dx, dy],
                        jaccard: round4(jaccard_shifted(&bs.cells, &ts.cells, dx, dy)),
                        overlap: round4(overlap(&bs.centres, &ts.centres, dx, dy)),
                    };
                    if found.strength() >= 1.0 && best.as_ref().is_none_or(|b| found.strength() > b.strength()) {
                        best = Some(found);
                    }
                }
            }
        }
        out.extend(best);
    }
    out
}

/// Dev groups: whole near-copy groups in an order fixed by a hash of the group name, until `size` bases are in.
pub fn choose_dev(train: &[BaseRef], size: usize, skip_groups: &HashSet<String>) -> Vec<BaseRef> {
    let mut groups: Vec<&str> = train.iter().map(|b| b.group.as_str()).filter(|g| !skip_groups.contains(*g)).collect();
    groups.sort_by_key(|g| (sha256(format!("dev:{g}").as_bytes()), g.to_string()));
    groups.dedup();
    let mut dev: Vec<BaseRef> = Vec::new();
    for g in groups {
        if dev.len() >= size {
            break;
        }
        dev.extend(train.iter().filter(|b| b.group == g).cloned());
    }
    dev.sort();
    dev
}

// ---------------------------------------------------------------------------------------------------------------
// Suites

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EvalSet {
    pub description: String,
    pub symmetries: Vec<u8>,
    pub bases: Vec<BaseRef>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TrainPool {
    pub description: String,
    pub symmetries: Vec<u8>,
    /// Bases considered before near-copies of eval bases were dropped.
    pub candidates: usize,
    pub bases: Vec<BaseRef>,
    /// Candidates dropped as near-copies of an eval base, with the closest match.
    pub dropped: Vec<NearCopy>,
    /// Candidates dropped because a base of their near-copy group was.
    #[serde(default)]
    pub dropped_group_mates: Vec<BaseRef>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Suite {
    pub name: String,
    pub version: u32,
    pub grid: i64,
    pub near_copy_jaccard: f64,
    /// The building-overlap near-copy test: share of buildings and the distance in tiles (see [`NEAR_OVERLAP`]).
    pub near_copy_overlap: f64,
    pub near_copy_tiles: i64,
    /// Battle seeds every plan is played with (Battle::seed).
    pub seeds: Vec<u64>,
    pub protocol: Vec<String>,
    pub sets: BTreeMap<String, EvalSet>,
    pub train: TrainPool,
    /// Train-split groups not used for dev because they are near-copies of a heldout, shift or real base.
    pub dev_skipped_groups: Vec<String>,
    /// Eval bases that are near-copies of a base in another eval set (reported, not removed).
    pub eval_overlaps: Vec<NearCopy>,
    /// SHA-256 of the export the suite was built with (footprints for the symmetry checks).
    pub data_sha256: String,
    /// SHA-256 of every layout and index file the suite uses, by path relative to the layouts root.
    pub files: BTreeMap<String, String>,
    /// SHA-256 of the suite's canonical JSON (keys sorted, no whitespace) with this field empty.
    pub checksum: String,
}

pub const PROTOCOL: [&str; 7] = [
    "observation: the policy gets eval::observe(full base) (plan::scouted's buildings, so no traps or hidden buildings; hero banners kept; Clan Castle troops removed) and its loadout, nothing else of the eval base",
    "donors: guesses at hidden objects and Clan Castle troops borrow only from train.bases, under any of train.symmetries; never from eval sets",
    "leakage: a training candidate is dropped, with its near-copy group, when under any symmetry, as placed or moved so the Town Halls coincide, its (defId, x, y) Jaccard with an eval base reaches near_copy_jaccard or near_copy_overlap of each base's non-wall buildings have a same-type building within near_copy_tiles tiles in the other",
    "scoring: every plan is played on the full base once per seed in seeds (Battle::seed); rows are (base, symmetry, seed)",
    "invalid: a plan that fails to parse or has fields the battle does not read, brings troops or counts beyond the loadout, drops outside the deploy zone of the observed base, or drops outside the battle scores 0 stars and 0% and is flagged invalid",
    "symmetry: a set's symmetries transform the full base (Layout::transformed) before scouting; the policy is not told which",
    "statistics: rows are averaged within a base, bases weigh equally; 95% CIs are percentile intervals of a bootstrap over bases",
];

fn canonical_checksum(suite: &Suite) -> Result<String, String> {
    let mut v = serde_json::to_value(suite).map_err(|e| e.to_string())?;
    v["checksum"] = json!("");
    Ok(sha256(serde_json::to_string(&v).map_err(|e| e.to_string())?.as_bytes()))
}

impl Suite {
    pub fn seal(&mut self) -> Result<(), String> {
        self.checksum = String::new();
        self.checksum = canonical_checksum(self)?;
        Ok(())
    }

    /// Reads a suite and checks its checksum.
    pub fn load(path: &Path) -> Result<Suite, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let suite: Suite = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        let want = canonical_checksum(&suite)?;
        if suite.checksum != want {
            return Err(format!("{}: checksum {} does not match its contents ({want}); rebuild the suite", path.display(), suite.checksum));
        }
        Ok(suite)
    }

    pub fn label(&self) -> String {
        format!("{}-v{}", self.name, self.version)
    }

    pub fn set(&self, name: &str) -> Result<&EvalSet, String> {
        self.sets
            .get(name)
            .ok_or_else(|| format!("suite {} has no set '{name}' (sets: {})", self.label(), self.sets.keys().cloned().collect::<Vec<_>>().join(", ")))
    }

    /// Loads a suite base and checks it against the recorded SHA-256.
    pub fn load_base(&self, root: &Path, base: &BaseRef) -> Result<Layout, String> {
        let rel = base.path();
        let path = root.join(&rel);
        let want = self.files.get(&rel).ok_or_else(|| format!("{rel} is not pinned by suite {}", self.label()))?;
        let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        if sha256(&bytes) != *want {
            return Err(format!("{}: SHA-256 differs from suite {}; the layout changed since the suite was built", path.display(), self.label()));
        }
        serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", path.display()))
    }

    /// The training pool as donors of hidden-object guesses, under every symmetry the pool allows.
    pub fn donors(&self, data: &GameData, root: &Path) -> Result<Vec<Donor>, String> {
        let mut out = Vec::new();
        for base in &self.train.bases {
            let layout = self.load_base(root, base)?;
            for &s in &self.train.symmetries {
                out.push(Donor::new(data, &layout.transformed(data, Sym::new(s)?)));
            }
        }
        Ok(out)
    }

    /// Clan Castle troops of each training base (None for an empty castle), to guess the hidden ones from.
    pub fn castle_troops(&self, root: &Path) -> Result<Vec<Option<String>>, String> {
        self.train.bases.iter().map(|b| Ok(self.load_base(root, b)?.buildings.iter().find_map(|p| p.troops.clone()))).collect()
    }

    /// The index.json of this suite's training-pool folder.
    pub fn pool_index(&self) -> Result<PoolIndex, String> {
        let bases = self
            .train
            .bases
            .iter()
            .map(|b| {
                let path = b.path();
                let sha256 = self.files.get(&path).cloned().ok_or_else(|| format!("{path} is not pinned by suite {}", self.label()))?;
                Ok(PoolBase { path, group: b.group.clone(), sha256 })
            })
            .collect::<Result<_, String>>()?;
        Ok(PoolIndex {
            format: TRAINPOOL_FORMAT.into(),
            suite: self.name.clone(),
            version: self.version,
            suite_checksum: self.checksum.clone(),
            symmetries: self.train.symmetries.clone(),
            bases,
        })
    }

    /// The first eval slug or eval file hash in `bytes`, described. A slug counts as a whole word (a run of letters,
    /// digits, '-' and '_'), so short slugs do not match inside longer names.
    pub fn eval_mark(&self, bytes: &[u8]) -> Option<String> {
        let text = String::from_utf8_lossy(bytes);
        let word = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
        let words: HashSet<&str> = text.split(|c: char| !word(c)).filter(|w| !w.is_empty()).collect();
        for b in self.sets.values().flat_map(|s| &s.bases) {
            if if b.slug.chars().all(word) { words.contains(b.slug.as_str()) } else { text.contains(b.slug.as_str()) } {
                return Some(format!("the slug of eval base {}", b.key()));
            }
            if self.files.get(&b.path()).is_some_and(|h| text.contains(h.as_str())) {
                return Some(format!("the SHA-256 of eval base {}", b.key()));
            }
        }
        None
    }
}

#[derive(Deserialize)]
struct IndexRow {
    slug: String,
    split: String,
    #[serde(default)]
    group: Option<String>,
}

/// Folders (under the layouts root) and sizes a suite is built from.
pub struct SuiteSpec {
    pub name: String,
    pub version: u32,
    pub main: String,
    pub shift: String,
    pub real: String,
    pub dev_size: usize,
    pub seeds: Vec<u64>,
}

/// Builds a suite: dev (whole train-split groups of `main` held back), heldout (`main`'s heldout split) and all its
/// symmetries, shift (`shift`'s heldout split) and real (every base in `real`), and the training pool (the rest of
/// `main`'s train split plus `shift`'s train split) without near-copies of any eval base under any symmetry.
pub fn build_suite(data: &GameData, data_sha256: &str, root: &Path, spec: &SuiteSpec) -> Result<Suite, String> {
    let mut files = BTreeMap::new();
    let mut layouts: HashMap<String, Layout> = HashMap::new();
    let mut read_source = |source: &str| -> Result<Vec<(BaseRef, String)>, String> {
        let index_path = root.join(source).join("index.json");
        let bytes = std::fs::read(&index_path).map_err(|e| format!("{}: {e}", index_path.display()))?;
        files.insert(format!("{source}/index.json"), sha256(&bytes));
        let rows: Vec<IndexRow> = serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", index_path.display()))?;
        let mut out = Vec::new();
        for r in rows {
            let base = BaseRef { source: source.to_string(), group: r.group.unwrap_or_else(|| r.slug.clone()), slug: r.slug };
            let bytes = std::fs::read(root.join(base.path())).map_err(|e| format!("{}: {e}", base.path()))?;
            files.insert(base.path(), sha256(&bytes));
            layouts.insert(base.key(), serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", base.path()))?);
            out.push((base, r.split));
        }
        out.sort();
        Ok(out)
    };
    let main = read_source(&spec.main)?;
    let shift = read_source(&spec.shift)?;
    let real = read_source(&spec.real)?;
    let pick = |rows: &[(BaseRef, String)], split: Option<&str>| -> Vec<BaseRef> {
        rows.iter().filter(|(_, s)| split.is_none_or(|w| s == w)).map(|(b, _)| b.clone()).collect()
    };
    let heldout = pick(&main, Some("heldout"));
    let shift_eval = pick(&shift, Some("heldout"));
    let real_eval = pick(&real, None);
    let main_train = pick(&main, Some("train"));
    let get = |b: &BaseRef| &layouts[&b.key()];
    let labelled = |sets: &[(&str, &Vec<BaseRef>)]| -> Vec<(String, BaseRef, &Layout)> {
        sets.iter().flat_map(|(name, bases)| bases.iter().map(move |b| (name.to_string(), b.clone(), get(b)))).collect()
    };

    // Dev comes from train-split groups with no near-copy among the other eval sets.
    let outside = labelled(&[("heldout", &heldout), ("shift", &shift_eval), ("real", &real_eval)]);
    let main_train_refs: Vec<(BaseRef, &Layout)> = main_train.iter().map(|b| (b.clone(), get(b))).collect();
    let skipped: HashSet<String> = near_copies(data, &main_train_refs, &outside, |_, _, _| false).into_iter().map(|n| n.base.group).collect();
    let dev = choose_dev(&main_train, spec.dev_size, &skipped);

    // Training pool: everything else in the train splits, minus near-copies of any eval base and their groups.
    let in_dev: HashSet<String> = dev.iter().map(BaseRef::key).collect();
    let candidates: Vec<BaseRef> = main_train.iter().filter(|b| !in_dev.contains(&b.key())).cloned().chain(pick(&shift, Some("train"))).collect();
    let evals = labelled(&[("dev", &dev), ("heldout", &heldout), ("shift", &shift_eval), ("real", &real_eval)]);
    let candidate_refs: Vec<(BaseRef, &Layout)> = candidates.iter().map(|b| (b.clone(), get(b))).collect();
    let dropped = near_copies(data, &candidate_refs, &evals, |_, _, _| false);
    let group_of = |b: &BaseRef| (b.source.clone(), b.group.clone());
    let gone_groups: HashSet<(String, String)> = dropped.iter().map(|n| group_of(&n.base)).collect();
    let direct: HashSet<String> = dropped.iter().map(|n| n.base.key()).collect();
    let dropped_group_mates: Vec<BaseRef> =
        candidates.iter().filter(|b| gone_groups.contains(&group_of(b)) && !direct.contains(&b.key())).cloned().collect();
    let pool: Vec<BaseRef> = candidates.iter().filter(|b| !gone_groups.contains(&group_of(b))).cloned().collect();

    // Overlaps between eval sets are reported only.
    let set_of: HashMap<String, String> = evals.iter().map(|(s, b, _)| (b.key(), s.clone())).collect();
    let eval_refs: Vec<(BaseRef, &Layout)> = evals.iter().map(|(_, b, l)| (b.clone(), *l)).collect();
    let eval_overlaps = near_copies(data, &eval_refs, &evals, |b, set, _| set_of[&b.key()] == set);

    let used: HashSet<String> = evals.iter().map(|(_, b, _)| b.path()).chain(pool.iter().map(BaseRef::path)).collect();
    files.retain(|path, _| path.ends_with("/index.json") || used.contains(path));
    let all: Vec<u8> = (0..8).collect();
    let mut sets = BTreeMap::new();
    let set = |description: String, symmetries: Vec<u8>, bases: &Vec<BaseRef>| EvalSet { description, symmetries, bases: bases.clone() };
    sets.insert("dev".into(), set(format!("{} train-split groups held back for model selection and training curves", spec.main), vec![0], &dev));
    sets.insert("heldout".into(), set(format!("{} heldout split", spec.main), vec![0], &heldout));
    sets.insert("heldout_sym".into(), set(format!("{} heldout split under all 8 symmetries", spec.main), all.clone(), &heldout));
    sets.insert("shift".into(), set(format!("{} heldout split, built at the export's (TH18) levels", spec.shift), vec![0], &shift_eval));
    sets.insert("real".into(), set(format!("every base in {}", spec.real), vec![0], &real_eval));
    let mut skipped: Vec<String> = skipped.into_iter().collect();
    skipped.sort();
    let mut suite = Suite {
        name: spec.name.clone(),
        version: spec.version,
        grid: GRID,
        near_copy_jaccard: NEAR_COPY,
        near_copy_overlap: NEAR_OVERLAP,
        near_copy_tiles: NEAR_TILES,
        seeds: spec.seeds.clone(),
        protocol: PROTOCOL.iter().map(|s| s.to_string()).collect(),
        sets,
        train: TrainPool {
            description: format!(
                "{} train split minus dev, plus {} train split, minus near-copies of eval bases (and their groups) under any symmetry",
                spec.main, spec.shift
            ),
            symmetries: all,
            candidates: candidates.len(),
            bases: pool,
            dropped,
            dropped_group_mates,
        },
        dev_skipped_groups: skipped,
        eval_overlaps,
        data_sha256: data_sha256.to_string(),
        files,
        checksum: String::new(),
    };
    suite.seal()?;
    Ok(suite)
}

// ---------------------------------------------------------------------------------------------------------------
// Training-pool folders

pub const TRAINPOOL_FORMAT: &str = "coceval-trainpool-1";

/// One base of a training-pool folder: its file (relative to the folder, as under the layouts root), near-copy group
/// and SHA-256.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PoolBase {
    pub path: String,
    pub group: String,
    pub sha256: String,
}

/// A training-pool folder's index.json: the suite it comes from, the symmetries training may apply and the bases.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PoolIndex {
    pub format: String,
    pub suite: String,
    pub version: u32,
    pub suite_checksum: String,
    pub symmetries: Vec<u8>,
    pub bases: Vec<PoolBase>,
}

/// A relative path that stays inside the folder it is joined to: no root, no '..'.
fn inside(path: &str) -> bool {
    !path.is_empty() && Path::new(path).components().all(|c| matches!(c, std::path::Component::Normal(_)))
}

/// Files (symbolic links included, not followed) and folders under `dir`, as sorted '/'-separated relative paths.
fn walk(dir: &Path) -> Result<(Vec<String>, Vec<String>), String> {
    let (mut files, mut dirs) = (Vec::new(), Vec::new());
    let mut todo = vec![String::new()];
    while let Some(rel) = todo.pop() {
        let here = if rel.is_empty() { dir.to_path_buf() } else { dir.join(&rel) };
        for entry in std::fs::read_dir(&here).map_err(|e| format!("{}: {e}", here.display()))? {
            let entry = entry.map_err(|e| format!("{}: {e}", here.display()))?;
            let name = entry.file_name().to_string_lossy().into_owned();
            let path = if rel.is_empty() { name } else { format!("{rel}/{name}") };
            if entry.file_type().map_err(|e| format!("{path}: {e}"))?.is_dir() {
                dirs.push(path.clone());
                todo.push(path);
            } else {
                files.push(path);
            }
        }
    }
    files.sort();
    dirs.sort();
    Ok((files, dirs))
}

/// Makes `dir` an empty folder: creates it, or empties an earlier training-pool folder (its index.json and the files
/// that index lists; nothing else may be there). Any other non-empty folder is refused.
fn clear_trainpool(dir: &Path) -> Result<(), String> {
    if !dir.exists() {
        return std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()));
    }
    if !dir.is_dir() {
        return Err(format!("{} is not a folder", dir.display()));
    }
    let (files, dirs) = walk(dir)?;
    if files.is_empty() && dirs.is_empty() {
        return Ok(());
    }
    let refuse = |why: &str| format!("{} is not empty and is not a training-pool folder ({why}); give a new or empty folder", dir.display());
    let old: PoolIndex = std::fs::read(dir.join("index.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<PoolIndex>(&b).ok())
        .filter(|i| i.format == TRAINPOOL_FORMAT)
        .ok_or_else(|| refuse("no training-pool index.json"))?;
    let listed: HashSet<&str> = old.bases.iter().map(|b| b.path.as_str()).chain(["index.json"]).collect();
    if let Some(f) = files.iter().find(|f| !listed.contains(f.as_str())) {
        return Err(refuse(&format!("{f} is not one of its files")));
    }
    for f in &files {
        std::fs::remove_file(dir.join(f)).map_err(|e| format!("{}/{f}: {e}", dir.display()))?;
    }
    // A folder sorts before what it holds, so in reverse order folders come out empty.
    for d in dirs.iter().rev() {
        std::fs::remove_dir(dir.join(d)).map_err(|e| format!("{}/{d}: {e}", dir.display()))?;
    }
    Ok(())
}

/// `p` as an absolute path, symbolic links resolved in the part that exists (the rest need not exist yet).
pub fn resolved(p: &Path) -> Result<PathBuf, String> {
    let abs = std::path::absolute(p).map_err(|e| format!("{}: {e}", p.display()))?;
    let mut base = abs.as_path();
    let mut rest = Vec::new();
    while !base.exists() {
        let (Some(name), Some(parent)) = (base.file_name(), base.parent()) else { break };
        rest.push(name);
        base = parent;
    }
    let mut out = base.canonicalize().unwrap_or_else(|_| base.to_path_buf());
    out.extend(rest.iter().rev());
    Ok(out)
}

/// Refuses a folder that planners are pointed at (a training pool, a `coceval cases` folder) if it lies inside the
/// layouts root or the folder holding it holds the layouts root: a planner that lists the folder around what it was
/// given must not find the eval bases there.
pub fn check_planner_folder(folder: &Path, root: &Path) -> Result<(), String> {
    let (at, root) = (resolved(folder)?, resolved(root)?);
    let holder = at.parent().unwrap_or(&at);
    if at.starts_with(&root) || root.starts_with(holder) {
        return Err(format!(
            "{} is in or beside the layouts root {}, so a planner pointed at it could reach the eval bases; use a folder \
             whose own folder does not hold the layouts (for example a subfolder of a new folder)",
            folder.display(),
            root.display()
        ));
    }
    Ok(())
}

/// Writes `out` as the suite's training-pool folder: index.json and every training layout copied from `root` under
/// its path relative to `root`, each checked against the suite's SHA-256. `out` must be missing, empty or an earlier
/// training-pool folder (which is replaced), and away from the layouts root ([`check_planner_folder`]). Refuses to
/// write anything that names an eval base or carries an eval file's hash.
pub fn write_trainpool(suite: &Suite, root: &Path, out: &Path) -> Result<PoolIndex, String> {
    check_planner_folder(out, root)?;
    let index = suite.pool_index()?;
    let text = serde_json::to_string_pretty(&index).map_err(|e| e.to_string())? + "\n";
    let mut copies: Vec<(&str, Vec<u8>)> = Vec::new();
    for b in &index.bases {
        if !inside(&b.path) {
            return Err(format!("{}: not a path inside the layouts folder", b.path));
        }
        let from = root.join(&b.path);
        let bytes = std::fs::read(&from).map_err(|e| format!("{}: {e}", from.display()))?;
        if sha256(&bytes) != b.sha256 {
            return Err(format!("{}: SHA-256 differs from suite {}; the layout changed since the suite was built", from.display(), suite.label()));
        }
        copies.push((&b.path, bytes));
    }
    for (name, bytes) in copies.iter().map(|(p, b)| (*p, b.as_slice())).chain([("index.json", text.as_bytes())]) {
        if let Some(mark) = suite.eval_mark(bytes) {
            return Err(format!("{name} would carry {mark} into the training pool"));
        }
    }
    clear_trainpool(out)?;
    // The index goes first: a folder left half-written still counts as a training-pool folder to replace.
    let write = |rel: &str, bytes: &[u8]| -> Result<(), String> {
        let path = out.join(rel);
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        std::fs::write(&path, bytes).map_err(|e| format!("{}: {e}", path.display()))
    };
    write("index.json", text.as_bytes())?;
    for (rel, bytes) in &copies {
        write(rel, bytes)?;
    }
    Ok(index)
}

/// A training-pool folder handed to planners. One built for a run ([`PoolDir::temp`]) is removed when dropped.
#[derive(Debug)]
pub struct PoolDir {
    /// Absolute, so it resolves from a planner's own working folder.
    pub path: PathBuf,
    pub index: PoolIndex,
    /// The folder to delete on drop, for a pool built for the run.
    owned: Option<PathBuf>,
}

impl PoolDir {
    /// An existing training-pool folder, checked: its index is the suite's, every file matches its SHA-256 and nothing
    /// else is in it (so a layouts root or an edited pool is refused).
    pub fn open(suite: &Suite, dir: &Path) -> Result<PoolDir, String> {
        let bad = |why: String| format!("{} is not a training-pool folder of suite {}: {why}", dir.display(), suite.label());
        let path = dir.canonicalize().map_err(|e| bad(e.to_string()))?;
        let bytes = std::fs::read(path.join("index.json")).map_err(|e| bad(format!("index.json: {e}")))?;
        let index: PoolIndex = serde_json::from_slice(&bytes).map_err(|e| bad(format!("index.json: {e}")))?;
        if index != suite.pool_index()? {
            return Err(bad("its index.json is not the suite's training pool (write one with coceval trainpool)".into()));
        }
        let (files, _) = walk(&path)?;
        let got: BTreeSet<&str> = files.iter().map(String::as_str).collect();
        let want: BTreeSet<&str> = index.bases.iter().map(|b| b.path.as_str()).chain(["index.json"]).collect();
        if let Some(extra) = got.difference(&want).next() {
            return Err(bad(format!("{extra} is not a training file")));
        }
        if let Some(missing) = want.difference(&got).next() {
            return Err(bad(format!("{missing} is missing")));
        }
        for b in &index.bases {
            if sha256_file(&path.join(&b.path))? != b.sha256 {
                return Err(bad(format!("{} differs from the suite's", b.path)));
            }
        }
        Ok(PoolDir { path, index, owned: None })
    }

    /// The suite's training pool written for this process to a new folder under the system's temporary folder, one
    /// level down, so the folder holding it holds nothing else (whatever else the temporary folder holds).
    pub fn temp(suite: &Suite, root: &Path) -> Result<PoolDir, String> {
        let holder = fresh_dir("coceval-trainpool")?;
        let path = holder.join("trainpool");
        match write_trainpool(suite, root, &path) {
            Ok(index) => Ok(PoolDir { path, index, owned: Some(holder) }),
            Err(e) => {
                let _ = std::fs::remove_dir_all(&holder);
                Err(e)
            }
        }
    }
}

impl PoolDir {
    /// The pool's bases as donors of hidden-object guesses, each under every symmetry the pool allows, with the base
    /// it came from (a planner leaves out the base it plans and its near-copy group).
    pub fn donors(&self, data: &GameData) -> Result<Vec<(PoolBase, Donor)>, String> {
        let mut out = Vec::new();
        for b in &self.index.bases {
            let path = self.path.join(&b.path);
            let layout = Layout::load(&path)?;
            for &s in &self.index.symmetries {
                out.push((b.clone(), Donor::new(data, &layout.transformed(data, Sym::new(s)?))));
            }
        }
        Ok(out)
    }
}

impl Drop for PoolDir {
    fn drop(&mut self) {
        if let Some(dir) = &self.owned {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

/// 64 hex digits from the operating system's random source (/dev/urandom); where that cannot be read, from the
/// standard library's randomly keyed hasher mixed with the clock and process id.
pub fn random_key() -> String {
    let mut bytes = [0u8; 32];
    let from_os = std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut bytes)).is_ok();
    if !from_os {
        use std::hash::{BuildHasher, Hasher};
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        for (i, chunk) in bytes.chunks_mut(8).enumerate() {
            let mut h = std::collections::hash_map::RandomState::new().build_hasher();
            h.write_u128(now);
            h.write_u32(std::process::id());
            h.write_usize(i);
            chunk.copy_from_slice(&h.finish().to_le_bytes());
        }
    }
    sha256(&bytes)
}

/// A new, empty folder with a random name under the system's temporary folder, as an absolute path.
pub fn fresh_dir(prefix: &str) -> Result<PathBuf, String> {
    let dir = std::env::temp_dir().join(format!("{prefix}-{}", &random_key()[..16]));
    std::fs::create_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    dir.canonicalize().map_err(|e| format!("{}: {e}", dir.display()))
}

// ---------------------------------------------------------------------------------------------------------------
// Protocol

/// What the attacker sees of a base: the buildings [`plan::scouted`] keeps (no traps, no hidden buildings), the
/// defending heroes on their banners (scouted drops them, as the export has no hero-banner building), and the Clan
/// Castle without its troops, which only show once they come out. Layout order is kept.
pub fn observe(data: &GameData, full: &Layout) -> Layout {
    let shown: HashSet<(String, i64, i64)> = plan::scouted(data, full).buildings.into_iter().map(|p| (p.id, p.x, p.y)).collect();
    let mut seen = full.clone();
    seen.buildings.retain(|p| p.id == crate::layout::HERO_BANNER || shown.contains(&(p.id.clone(), p.x, p.y)));
    for p in &mut seen.buildings {
        p.troops = None;
        p.castle = None;
    }
    seen
}

/// Rules a plan must keep; the first it breaks, see [`plan_problems`].
pub fn check_plan(data: &GameData, plan: &Plan, army: Option<&Army>, zone: &DeployZone) -> Result<(), String> {
    plan_problems(data, plan, army, zone).into_iter().next().map_or(Ok(()), Err)
}

/// Every rule a plan breaks, in plan order (empty for a legal plan). `army` is the run's troops (`--army`), or None
/// when plans bring their own army; `zone` is the scouted base's deploy zone. A plan is checked the way
/// `Battle::schedule` spends what the attacker holds (its `deploys`, then its `actions`), except that where the battle
/// skips or cuts an action with a warning, the plan is illegal here:
///   army: the plan's own `army`, if any, is legal as [`crate::army::Loadout::check`] sees it (known names, hero
///     slots, equipment, pets, housing of troops, spells, Clan Castle contents, super troop licences), and with a run
///     army its troops are within that army;
///   troops: deploys draw from the plan army's `troops`, or, when it has none, from the run's army (none without
///     one): no troop beyond what is held;
///   heroes: deploy_hero names a hero of the plan army, once; an ability names one and has a tick or a condition;
///   spells: a cast spends one spell held in its source (the army's spells or its Clan Castle spells);
///   siege and Clan Castle: deploy_siege needs the army's siege machine (rules::SIEGES_PER_BATTLE of them),
///     deploy_cc its Clan Castle troops, once;
///   time: every tick given lies in 0..rules::BATTLE_TICKS;
///   place: troops, heroes, the siege machine, the Clan Castle troops and recalled troops come down on legal deploy
///     spots of the scouted base; a spell lands within the export's SPELL_CAST_MAX_TILES_OUTSIDE_MAP of the map (red
///     zone included, [`crate::battle::cast_lands`]).
/// Abilities and siege openings have no place; what happens on the field (a hero pressed before it is out, a siege
/// opened that is gone) is the battle's business and only warned about there. A `seed` in the plan is not checked:
/// the eval plays every plan under its own battle seeds ([`play`]).
pub fn plan_problems(data: &GameData, plan: &Plan, army: Option<&Army>, zone: &DeployZone) -> Vec<String> {
    let mut problems = Vec::new();
    let loadout = plan.army.as_ref().map(|l| l.check(data));
    if let Some((_, found)) = &loadout {
        problems.extend(found.iter().map(|p| format!("army: {p}")));
    }
    let legal = loadout.map(|(l, _)| l).unwrap_or_default();
    let mut run: BTreeMap<&str, usize> = BTreeMap::new();
    for (t, n) in army.into_iter().flatten() {
        *run.entry(t.as_str()).or_default() += n;
    }
    if let (Some(l), Some(_)) = (&plan.army, army) {
        for (t, &n) in &l.troops {
            match run.get(t.as_str()) {
                None => problems.push(format!("army: troop {t} is not in the run's army")),
                Some(&cap) if n > cap => problems.push(format!("army: {n} {t}, the run's army has {cap}")),
                Some(_) => {}
            }
        }
    }
    let mut troops: BTreeMap<String, usize> =
        if !legal.troops.is_empty() { legal.troops.clone() } else { run.iter().map(|(t, n)| (t.to_string(), *n)).collect() };
    let mut spells = (legal.spells.clone(), legal.cc_spells.clone());
    let (mut heroes_out, mut sieges, mut cc_out) = (Vec::<&str>::new(), 0, false);
    let when = |tick: i64| {
        (0..rules::BATTLE_TICKS).contains(&tick).then_some(()).ok_or(format!("tick {tick} is outside the battle (0..{})", rules::BATTLE_TICKS))
    };
    let spot = |x: f64, y: f64| {
        (x.is_finite() && y.is_finite() && zone.is_legal(x, y)).then_some(()).ok_or(format!("({x}, {y}) is not a legal deploy spot"))
    };
    let deploy = |d: &crate::battle::Deploy, troops: &mut BTreeMap<String, usize>| -> Result<(), String> {
        let Some(have) = troops.get_mut(&d.troop) else {
            return Err(format!("{} is not in the loadout", d.troop));
        };
        if d.count > *have {
            return Err(format!("{} {} deployed, {} left in the loadout", d.count, d.troop, *have));
        }
        *have -= d.count;
        when(d.tick)?;
        spot(d.x, d.y)
    };
    for (k, d) in plan.deploys.iter().enumerate() {
        if let Err(e) = deploy(d, &mut troops) {
            problems.push(format!("deploy {k}: {e}"));
        }
    }
    for (k, a) in plan.actions.iter().enumerate() {
        let checked = match a {
            Action::Deploy(d) => deploy(d, &mut troops),
            Action::DeployHero { tick, hero, x, y } => {
                if !legal.heroes.iter().any(|h| h.name == *hero) {
                    Err(format!("{hero} is not a hero of the army"))
                } else if heroes_out.contains(&hero.as_str()) {
                    Err(format!("{hero} is already deployed"))
                } else {
                    heroes_out.push(hero);
                    when(*tick).and_then(|_| spot(*x, *y))
                }
            }
            Action::Ability { hero, tick, when: condition } => {
                if !legal.heroes.iter().any(|h| h.name == *hero) {
                    Err(format!("{hero} is not a hero of the army"))
                } else if tick.is_none() && condition.is_none() {
                    Err("an ability needs a tick or a when".into())
                } else {
                    tick.map_or(Ok(()), when)
                }
            }
            Action::Cast { tick, spell, x, y, source, .. } => {
                let (pool, from) = match source {
                    crate::army::SpellSource::Camp => (&mut spells.0, "army"),
                    crate::army::SpellSource::Cc => (&mut spells.1, "clan castle"),
                };
                match pool.get_mut(spell).filter(|n| **n > 0) {
                    None => Err(format!("no {spell} left in the {from} spells")),
                    Some(n) => {
                        *n -= 1;
                        when(*tick).and_then(|_| {
                            crate::battle::cast_lands(data, *x, *y).then_some(()).ok_or(format!("({x}, {y}) is too far outside the map for a spell"))
                        })
                    }
                }
            }
            Action::DeploySiege { tick, x, y } => {
                if legal.siege.is_none() {
                    Err("the army has no siege machine".into())
                } else if sieges >= rules::SIEGES_PER_BATTLE {
                    Err(format!("only {} siege machine(s) per battle", rules::SIEGES_PER_BATTLE))
                } else {
                    sieges += 1;
                    when(*tick).and_then(|_| spot(*x, *y))
                }
            }
            Action::OpenSiege { tick } => when(*tick),
            Action::DeployCc { tick, x, y } => {
                if legal.cc_troops.is_empty() {
                    Err("the army has no Clan Castle troops".into())
                } else if cc_out {
                    Err("the Clan Castle troops are already deployed".into())
                } else {
                    cc_out = true;
                    when(*tick).and_then(|_| spot(*x, *y))
                }
            }
            Action::DeployRecalled { tick, x, y, .. } => when(*tick).and_then(|_| spot(*x, *y)),
        };
        if let Err(e) = checked {
            problems.push(format!("action {k} ({}): {e}", a.kind_name()));
        }
    }
    problems
}

/// Reads a plan: a battle Plan object, or an object with the plan under "plan" (cocplan's per-base reports). Simulated
/// battles a planner reports go in "stats": {"battles": N} or "battles" (cocplan's reports: "search": {"battles": N}). A key the battle does not read ("cnt" for
/// "count", or "spells" before spells are simulated) is refused rather than silently ignored.
pub fn parse_plan(text: &str) -> Result<(Plan, Option<u64>), String> {
    let v: Value = serde_json::from_str(text.trim()).map_err(|e| format!("plan is not JSON: {e}"))?;
    let battles = v.pointer("/stats/battles").or_else(|| v.get("battles")).or_else(|| v.pointer("/search/battles")).and_then(Value::as_u64);
    let (body, extra): (Value, &[&str]) = match v.get("plan") {
        Some(p) if v.get("deploys").is_none() => (p.clone(), &[]),
        _ => (v, &["stats", "battles"]),
    };
    let plan: Plan = serde_json::from_value(body.clone()).map_err(|e| format!("not a plan: {e}"))?;
    let read = serde_json::to_value(&plan).map_err(|e| e.to_string())?;
    if let Some(key) = unread_key(&body, &read, extra) {
        return Err(format!("not a plan: unknown field {key}"));
    }
    Ok((plan, battles))
}

/// The first key of `given` (objects and arrays walked in step) that `read`, the plan as the battle sees it, lacks.
/// Keys holding null, [] or {} carry nothing and pass.
fn unread_key(given: &Value, read: &Value, extra: &[&str]) -> Option<String> {
    let empty = |v: &Value| v.is_null() || v.as_array().is_some_and(Vec::is_empty) || v.as_object().is_some_and(|o| o.is_empty());
    match (given, read) {
        (Value::Object(g), Value::Object(r)) => g.iter().find_map(|(k, v)| match r.get(k) {
            Some(rv) => unread_key(v, rv, &[]).map(|inner| format!("{k}.{inner}")),
            None if extra.contains(&k.as_str()) || empty(v) => None,
            None => Some(format!("'{k}'")),
        }),
        (Value::Array(g), Value::Array(r)) => {
            g.iter().zip(r).enumerate().find_map(|(i, (gv, rv))| unread_key(gv, rv, &[]).map(|inner| format!("{i}.{inner}")))
        }
        _ => None,
    }
}

/// A plan built from drops (troop, count, x, y) at tick 0, through serde so it stays valid as Plan gains fields.
pub fn drops_plan(drops: &[(String, usize, f64, f64)]) -> Plan {
    let deploys: Vec<Value> = drops.iter().map(|(t, n, x, y)| json!({ "tick": 0, "troop": t, "count": n, "x": x, "y": y })).collect();
    serde_json::from_value(json!({ "deploys": deploys })).expect("a plan of plain drops")
}

/// The whole army dropped at one spot on the deploy-zone edge (`s` as in [`DeployZone::point`]).
pub fn one_drop(army: &Army, zone: &DeployZone, s: f64) -> Plan {
    let (x, y) = zone.point(s);
    drops_plan(&army.iter().map(|(t, n)| (t.clone(), *n, x, y)).collect::<Vec<_>>())
}

/// Plays a plan on a base with a battle seed: the outcome and the battle's warning count. Errors from scheduling the
/// plan are the plan's fault; errors from reading the base are not, so they come back separately. The battle seed
/// takes the place of a `seed` the plan carries (as `cocsim --seed` does): the eval, not the plan, picks the seeds.
pub fn play(data: &GameData, layout: &Layout, plan: &Plan, seed: u64) -> Result<Result<(Outcome, usize), String>, String> {
    let mut battle = Battle::new(data, layout)?;
    battle.seed(seed);
    if let Err(e) = battle.schedule(data, &Plan { seed: Some(seed), ..plan.clone() }) {
        return Ok(Err(format!("plan rejected by the battle: {e}")));
    }
    let warnings = battle.warnings.len();
    Ok(Ok((battle.run(), warnings)))
}

/// A stable seed for a case: the run's seed mixed with the base, symmetry and (when replanning) battle seed.
pub fn case_seed(seed: u64, key: &str, sym: Sym, battle_seed: Option<u64>) -> u64 {
    let text = format!("{key}#{}#{}", sym.index(), battle_seed.map_or(String::from("-"), |s| s.to_string()));
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in text.bytes() {
        h = (h ^ b as u64).wrapping_mul(0x100_0000_01b3);
    }
    Rng::new(h ^ seed).next_u64()
}

/// The seed a planner outside the harness is given: from the run's seed and, when replanning, the battle seed only.
/// It is the same for every case of a run, so it says nothing about which base a case is.
pub fn planner_seed(seed: u64, battle_seed: Option<u64>) -> u64 {
    case_seed(seed, "planner", Sym::IDENTITY, battle_seed)
}

/// A case key from the command line: 64 hex digits, or a JSON file whose "case_key" holds them (the key file
/// `coceval cases` writes, or a results file).
pub fn read_case_key(arg: &str) -> Result<String, String> {
    let is_key = |s: &str| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit());
    if is_key(arg) {
        return Ok(arg.to_ascii_lowercase());
    }
    let text = std::fs::read_to_string(arg).map_err(|e| format!("case key {arg}: neither 64 hex digits nor a readable file ({e})"))?;
    let v: Value = serde_json::from_str(&text).map_err(|e| format!("{arg}: {e}"))?;
    v.get("case_key")
        .and_then(Value::as_str)
        .filter(|k| is_key(k))
        .map(str::to_ascii_lowercase)
        .ok_or(format!("{arg} has no case_key of 64 hex digits"))
}

/// A case's opaque id, what planners and case files see instead of the base's slug and symmetry. It mixes in the run's
/// secret case key, so nothing a planner is given (nor the suite file) leads back to the base.
pub fn case_id(case_key: &str, suite: &Suite, case: &Case) -> String {
    sha256(format!("{case_key}|{}|{}|{}", suite.checksum, case.base.key(), case.sym.index()).as_bytes())[..16].to_string()
}

/// The order a run plans its cases in, shuffled by the case key so a planner cannot tell a case by when it is asked.
pub fn visit_order(n: usize, case_key: &str) -> Vec<usize> {
    let seed = u64::from_str_radix(&sha256(format!("order|{case_key}").as_bytes())[..16], 16).expect("hex digits");
    let mut rng = Rng::new(seed);
    let mut order: Vec<usize> = (0..n).collect();
    for i in (1..n).rev() {
        order.swap(i, (rng.next_u64() % (i as u64 + 1)) as usize);
    }
    order
}

/// The scouted base as JSON for an external planner. The name is replaced by the case id.
pub fn layout_json(layout: &Layout, name: &str) -> Value {
    let buildings: Vec<Value> = layout
        .buildings
        .iter()
        .map(|p| {
            let mut o = json!({ "defId": p.id, "x": p.x, "y": p.y });
            if let Some(m) = &p.mode {
                o["mode"] = json!(m);
            }
            if let Some(f) = p.facing {
                o["facing"] = json!(f);
            }
            if let Some(t) = &p.troops {
                o["troops"] = json!(t);
            }
            o
        })
        .collect();
    json!({ "name": name, "buildings": buildings })
}

// ---------------------------------------------------------------------------------------------------------------
// Policies and runs

pub enum Policy {
    /// Precomputed plans: DIR/CASE.json (the case id, as `coceval cases` names case files), else DIR/SLUG.symK.json,
    /// or DIR/SLUG.json for the identity.
    Plans(PathBuf),
    /// The whole army at the middle of the left edge.
    Blind,
    /// The best of four single drops (middle of each edge), judged on guesses at the hidden objects.
    BestSide,
    /// plan::search on guesses at the hidden objects.
    Search,
    /// An external planner: the case as JSON on stdin, a plan as JSON on stdout.
    Cmd(String),
}

impl Policy {
    /// "plans:DIR", "blind:ARMY", "best-side:ARMY", "search:ARMY" or "cmd:COMMAND"; the army, if the spec has one.
    pub fn parse(spec: &str) -> Result<(Policy, Option<String>), String> {
        let (kind, rest) = spec.split_once(':').ok_or(format!("policy '{spec}' should be KIND:ARG"))?;
        Ok(match kind {
            "plans" => (Policy::Plans(PathBuf::from(rest)), None),
            "blind" => (Policy::Blind, Some(rest.to_string())),
            "best-side" => (Policy::BestSide, Some(rest.to_string())),
            "search" => (Policy::Search, Some(rest.to_string())),
            "cmd" => (Policy::Cmd(rest.to_string()), None),
            _ => return Err(format!("unknown policy kind '{kind}' (plans, blind, best-side, search, cmd)")),
        })
    }

    fn uses_donors(&self) -> bool {
        matches!(self, Policy::BestSide | Policy::Search)
    }
}

/// One base under one symmetry of one set.
#[derive(Clone, Debug)]
pub struct Case {
    pub set: String,
    pub base: BaseRef,
    pub sym: Sym,
}

/// The cases of a set, optionally one shard of its bases (every symmetry of a base stays in one shard).
pub fn cases(suite: &Suite, set: &str, shard: Option<(usize, usize)>, only: Option<&str>) -> Result<Vec<Case>, String> {
    let s = suite.set(set)?;
    let syms: Vec<Sym> = s.symmetries.iter().map(|&k| Sym::new(k)).collect::<Result<_, _>>()?;
    Ok(s.bases
        .iter()
        .enumerate()
        .filter(|(i, b)| shard.is_none_or(|(k, n)| i % n == k) && only.is_none_or(|o| o == b.slug))
        .flat_map(|(_, b)| syms.iter().map(|&sym| Case { set: set.to_string(), base: b.clone(), sym }))
        .collect())
}

/// One battle of an evaluation.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Row {
    pub set: String,
    pub source: String,
    pub base: String,
    pub group: String,
    pub sym: u8,
    pub seed: u64,
    pub stars: u32,
    pub percent: u32,
    pub ticks: i64,
    pub town_hall_destroyed: bool,
    pub warnings: usize,
    pub invalid: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Seconds the policy took to plan this case (shared by its seeds unless replanning).
    pub policy_seconds: Option<f64>,
    /// Battles the policy simulated while planning, if it reports them.
    pub policy_battles: Option<u64>,
}

impl Row {
    pub fn base_key(&self) -> String {
        format!("{}/{}", self.source, self.base)
    }

    pub fn score(&self) -> f64 {
        100.0 * self.stars as f64 + self.percent as f64
    }
}

/// A results file: what was run and one row per battle.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Results {
    pub suite: String,
    pub suite_checksum: String,
    pub set: String,
    pub policy: String,
    pub army: String,
    pub data_sha256: String,
    pub config: Value,
    #[serde(default)]
    pub shard: Option<String>,
    /// The run's secret case key ([`case_id`]): kept here, never shown to the planner. Give it to `coceval run
    /// --case-key` to rebuild the same case ids.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub case_key: Option<String>,
    pub rows: Vec<Row>,
}

impl Results {
    /// Reads a results file and refuses one that repeats a battle.
    pub fn load(path: &Path) -> Result<Results, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let results: Results = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        check_rows(&results.rows).map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(results)
    }
}

/// Everything a run needs besides the cases.
pub struct Runner<'a> {
    pub data: &'a GameData,
    pub suite: &'a Suite,
    pub root: PathBuf,
    pub policy: Policy,
    /// The run's troops (`--army`); None when plans bring their own army (see [`check_plan`]).
    pub army: Option<Army>,
    /// `--army` as given ("" for none).
    pub army_text: String,
    pub donors: Vec<Donor>,
    /// Clan Castle troops of the training bases, to guess an eval base's from.
    pub castle_troops: Vec<Option<String>>,
    /// Guesses at the hidden objects per plan choice (0: plan on the scouted base alone).
    pub beliefs: usize,
    pub search: SearchConfig,
    pub seed: u64,
    pub seeds: Vec<u64>,
    /// Plan once per battle seed instead of once per base and symmetry.
    pub replan: bool,
    pub cmd_timeout: f64,
    /// The training-pool folder planners are pointed at: for `cmd:` policies, one written for the run unless set.
    pub trainpool: Option<PoolDir>,
    /// The run's secret ([`case_id`], [`visit_order`]), random unless set; it goes in the results file only.
    pub case_key: String,
}

struct Proposal {
    plan: Result<Plan, String>,
    seconds: f64,
    battles: Option<u64>,
}

impl<'a> Runner<'a> {
    /// A run of `policy`. `army_text` is the run's troops ("Troop:count,..."), or "" when plans bring their own army
    /// (plans: and cmd: policies only; the built-in policies drop the run's troops).
    pub fn new(data: &'a GameData, suite: &'a Suite, root: &Path, policy: Policy, army_text: &str) -> Result<Self, String> {
        let army = if army_text.trim().is_empty() { None } else { Some(plan::parse_army(army_text)?) };
        if army.is_none() && matches!(policy, Policy::Blind | Policy::BestSide | Policy::Search) {
            return Err("the blind, best-side and search policies need an army (\"Troop:count,...\")".into());
        }
        let (donors, castle_troops) =
            if policy.uses_donors() { (suite.donors(data, root)?, suite.castle_troops(root)?) } else { (Vec::new(), Vec::new()) };
        let trainpool = if matches!(policy, Policy::Cmd(_)) { Some(PoolDir::temp(suite, root)?) } else { None };
        Ok(Runner {
            data,
            suite,
            root: root.to_path_buf(),
            policy,
            army,
            army_text: army_text.to_string(),
            donors,
            castle_troops,
            beliefs: 4,
            search: SearchConfig { groups: 3, population: 48, elite: 8, iterations: 10, seed: 1, threads: 1 },
            seed: 1,
            seeds: suite.seeds.clone(),
            replan: false,
            cmd_timeout: 600.0,
            trainpool,
            case_key: random_key(),
        })
    }

    /// The run's troops (none when plans bring their own army; Runner::new refuses that for built-in policies).
    fn troops(&self) -> &Army {
        static NONE: Army = Vec::new();
        self.army.as_ref().unwrap_or(&NONE)
    }

    /// The opaque id of a case in this run.
    pub fn case_id(&self, case: &Case) -> String {
        case_id(&self.case_key, self.suite, case)
    }

    /// Guesses at the full base: each borrows hidden objects from one training base and Clan Castle troops from
    /// another (often none, as many bases list none).
    fn guesses(&self, seen: &Layout, rng: &mut Rng) -> Vec<Layout> {
        if self.beliefs == 0 || self.donors.is_empty() {
            return vec![seen.clone()];
        }
        let mut guesses = plan::imagine(self.data, seen, &self.donors, self.beliefs, rng);
        for guess in &mut guesses {
            let troops = self.castle_troops.get((rng.next_u64() % self.castle_troops.len().max(1) as u64) as usize).cloned().flatten();
            for p in guess.buildings.iter_mut().filter(|p| p.id == "clan-castle") {
                p.troops = troops.clone();
            }
        }
        guesses
    }

    /// A plan for a case, planned once (`battle_seed` None) or for one battle seed. Built-in policies are seeded per
    /// case; outside planners get [`planner_seed`], which is the same for every case.
    fn propose(&self, case: &Case, scout: &Layout, zone: &DeployZone, battle_seed: Option<u64>, threads: usize) -> Proposal {
        let started = Instant::now();
        let seed = case_seed(self.seed, &case.base.key(), case.sym, battle_seed);
        let mut rng = Rng::new(seed);
        let (plan, battles) = match &self.policy {
            Policy::Blind => (Ok(one_drop(self.troops(), zone, 3.5)), Some(0)),
            Policy::BestSide => {
                let sides: Vec<Plan> = [0.5, 1.5, 2.5, 3.5].iter().map(|&s| one_drop(self.troops(), zone, s)).collect();
                let guesses = self.guesses(scout, &mut rng);
                let scores = plan::evaluate(self.data, &guesses, &sides, threads);
                let pick = (0..sides.len()).max_by(|&a, &b| scores[a].total_cmp(&scores[b]).then(b.cmp(&a))).expect("four sides");
                (Ok(sides[pick].clone()), Some((sides.len() * guesses.len()) as u64))
            }
            Policy::Search => {
                let guesses = self.guesses(scout, &mut rng);
                let cfg = SearchConfig { seed, threads, ..self.search.clone() };
                let (best, _) = plan::search(self.data, &guesses, zone, self.troops(), &cfg);
                (Ok(best), Some((cfg.population * cfg.iterations * guesses.len()) as u64))
            }
            Policy::Plans(dir) => {
                let by_id = dir.join(format!("{}.json", self.case_id(case)));
                let named = dir.join(format!("{}.sym{}.json", case.base.slug, case.sym.index()));
                let plain = dir.join(format!("{}.json", case.base.slug));
                let fallback = if case.sym == Sym::IDENTITY { plain } else { by_id.clone() };
                let path = [by_id, named].into_iter().find(|p| p.exists()).unwrap_or(fallback);
                match std::fs::read_to_string(&path) {
                    Ok(text) => match parse_plan(&text) {
                        Ok((p, b)) => (Ok(p), b),
                        Err(e) => (Err(format!("{}: {e}", path.display())), None),
                    },
                    Err(e) => (Err(format!("no plan: {}: {e}", path.display())), None),
                }
            }
            Policy::Cmd(command) => {
                let planned = self
                    .case_input(case, scout, planner_seed(self.seed, battle_seed))
                    .and_then(|input| run_command(command, &input.to_string(), self.cmd_timeout))
                    .and_then(|out| parse_plan(&out));
                match planned {
                    Ok((p, b)) => (Ok(p), b),
                    Err(e) => (Err(e), None),
                }
            }
        };
        Proposal { plan, seconds: started.elapsed().as_secs_f64(), battles }
    }

    /// What a planner is shown for a case, the stdin protocol "coceval-2". `cmd:` planners get it on stdin, run in a
    /// fresh empty working folder (see [`run_command`]), and print a plan; `coceval cases` writes the same object to
    /// CASE.json files for planners that run offline. Fields:
    ///   protocol "coceval-2"; suite {name, version, checksum}; set (its name); case (an opaque id, see [`case_id`]);
    ///   seed (the same for every case of a run, [`planner_seed`]); army (the run's troops, "Troop:count,...", or
    ///   null when the plan brings its own army: a battle Plan with "army" and "actions", checked by [`check_plan`]
    ///   against the export's caps); layout (the observed base, [`observe`], named by the case id); rules (grid and
    ///   deploy constants);
    ///   train {trainpool: absolute path of a training-pool folder, bases: its layout files relative to that folder,
    ///   symmetries: those training may apply}. The folder's index.json gives each base's group and SHA-256.
    /// Nothing in it names an eval base, says which symmetry was applied, or points into the layouts root: the case id
    /// mixes in the run's secret key and cases are asked in an order shuffled by it ([`visit_order`]), so neither
    /// leads back to the base even with the suite file in hand.
    /// Planners, the PPO env and any trainer must load bases only from a training-pool folder (`coceval trainpool`),
    /// never from the layouts root; eval runs are the only place eval files are read.
    pub fn case_input(&self, case: &Case, seen: &Layout, seed: u64) -> Result<Value, String> {
        let pool = self.trainpool.as_ref().ok_or("no training-pool folder to point the planner at (Runner::trainpool)")?;
        let id = self.case_id(case);
        Ok(json!({
            "protocol": "coceval-2",
            "suite": { "name": self.suite.name, "version": self.suite.version, "checksum": self.suite.checksum },
            "set": case.set,
            "case": id,
            "seed": seed,
            "army": self.army.as_ref().map(|_| self.army_text.as_str()),
            "layout": layout_json(seen, &id),
            "rules": { "grid": GRID, "map_border_tiles": rules::MAP_BORDER_TILES, "red_zone_tiles": rules::RED_ZONE_TILES,
                       "battle_ticks": rules::BATTLE_TICKS, "tick_ms": rules::TICK_MS,
                       "ticks_per_second": rules::MS_PER_SECOND as f64 / rules::TICK_MS as f64 },
            "train": { "trainpool": pool.path, "bases": pool.index.bases.iter().map(|b| b.path.as_str()).collect::<Vec<_>>(),
                       "symmetries": pool.index.symmetries },
        }))
    }

    /// The planner input for a case as `run` would build it (the observed, transformed base; planned once).
    pub fn case_input_for(&self, case: &Case, full: &Layout) -> Result<Value, String> {
        let seen = observe(self.data, &full.transformed(self.data, case.sym));
        self.case_input(case, &seen, planner_seed(self.seed, None))
    }

    /// The rows of one case: transform, observe, plan, check, then play on the full base per battle seed.
    pub fn run_case(&self, case: &Case, full: &Layout, threads: usize) -> Result<Vec<Row>, String> {
        let full = full.transformed(self.data, case.sym);
        let scout = observe(self.data, &full);
        let zone = DeployZone::new(self.data, &scout);
        let plan_once = (!self.replan).then(|| self.propose(case, &scout, &zone, None, threads));
        let mut rows = Vec::new();
        for &seed in &self.seeds {
            let fresh;
            let proposal = match &plan_once {
                Some(p) => p,
                None => {
                    fresh = self.propose(case, &scout, &zone, Some(seed), threads);
                    &fresh
                }
            };
            let checked = proposal.plan.clone().and_then(|p| check_plan(self.data, &p, self.army.as_ref(), &zone).map(|_| p));
            let played = match checked {
                Ok(p) => play(self.data, &full, &p, seed)?,
                Err(e) => Err(e),
            };
            let mut row = Row {
                set: case.set.clone(),
                source: case.base.source.clone(),
                base: case.base.slug.clone(),
                group: case.base.group.clone(),
                sym: case.sym.index(),
                seed,
                stars: 0,
                percent: 0,
                ticks: 0,
                town_hall_destroyed: false,
                warnings: 0,
                invalid: false,
                reason: None,
                policy_seconds: Some(proposal.seconds),
                policy_battles: proposal.battles,
            };
            match played {
                Ok((o, warnings)) => {
                    (row.stars, row.percent, row.ticks, row.town_hall_destroyed, row.warnings) =
                        (o.stars, o.percent, o.ticks, o.town_hall_destroyed, warnings);
                }
                Err(e) => (row.invalid, row.reason) = (true, Some(e)),
            }
            rows.push(row);
        }
        Ok(rows)
    }

    /// Runs the cases, `jobs` at a time, each policy call with `threads / jobs` threads, taking them in
    /// [`visit_order`]. Rows come back in case order. Refuses a training pool in or beside the layouts root.
    pub fn run(&self, cases: &[Case], jobs: usize, threads: usize, progress: bool) -> Result<Vec<Row>, String> {
        if let Some(pool) = &self.trainpool {
            check_planner_folder(&pool.path, &self.root)?;
        }
        let mut layouts: HashMap<String, Layout> = HashMap::new();
        for c in cases {
            if let std::collections::hash_map::Entry::Vacant(e) = layouts.entry(c.base.key()) {
                e.insert(self.suite.load_base(&self.root, &c.base)?);
            }
        }
        let jobs = jobs.clamp(1, cases.len().max(1));
        let inner = (threads / jobs).max(1);
        let order = visit_order(cases.len(), &self.case_key);
        let next = std::sync::atomic::AtomicUsize::new(0);
        let done = std::sync::Mutex::new(Vec::<(usize, Result<Vec<Row>, String>)>::new());
        std::thread::scope(|s| {
            for _ in 0..jobs {
                s.spawn(|| loop {
                    let Some(&i) = order.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) else { break };
                    let case = &cases[i];
                    let started = Instant::now();
                    let rows = self.run_case(case, &layouts[&case.base.key()], inner);
                    let mut done = done.lock().unwrap();
                    if progress {
                        let cell = match &rows {
                            Ok(r) => r
                                .iter()
                                .map(|r| if r.invalid { "invalid".into() } else { format!("{}* {}%", r.stars, r.percent) })
                                .collect::<Vec<_>>()
                                .join(", "),
                            Err(e) => format!("error: {e}"),
                        };
                        eprintln!(
                            "[{}/{}] {} {} {}: {cell} ({:.1}s)",
                            done.len() + 1,
                            cases.len(),
                            case.set,
                            case.base.key(),
                            case.sym.name(),
                            started.elapsed().as_secs_f64()
                        );
                    }
                    done.push((i, rows));
                });
            }
        });
        let mut done = done.into_inner().unwrap();
        done.sort_by_key(|(i, _)| *i);
        let mut rows = Vec::new();
        for (_, r) in done {
            rows.extend(r?);
        }
        Ok(rows)
    }
}

/// Runs `sh -c command` with `input` on stdin and returns its stdout; a non-zero exit or running past `timeout`
/// seconds is an error. The command runs in its own process group, so a timeout kills what it started too (a
/// `uv run python ...` planner is several processes). Its working folder is a fresh empty one under the system's
/// temporary folder, removed afterwards, so relative paths such as evalsets/ or ../layouts lead nowhere: give the
/// planner's own files as absolute paths. Environment variables that name the repo (OLDPWD, CARGO_MANIFEST_DIR,
/// CARGO_MANIFEST_PATH) are dropped.
pub fn run_command(command: &str, input: &str, timeout: f64) -> Result<String, String> {
    let cwd = fresh_dir("coceval-planner")?;
    let out = run_in(command, input, timeout, &cwd);
    let _ = std::fs::remove_dir_all(&cwd);
    out
}

fn run_in(command: &str, input: &str, timeout: f64, cwd: &Path) -> Result<String, String> {
    use std::process::{Command, Stdio};
    let mut sh = Command::new("sh");
    sh.arg("-c").arg(command).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit());
    sh.current_dir(cwd).env("PWD", cwd);
    for name in ["OLDPWD", "CARGO_MANIFEST_DIR", "CARGO_MANIFEST_PATH"] {
        sh.env_remove(name);
    }
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut sh, 0);
    let mut child = sh.spawn().map_err(|e| format!("cannot start '{command}': {e}"))?;
    let mut stdin = child.stdin.take().expect("piped stdin");
    let input = input.to_string();
    let writer = std::thread::spawn(move || {
        let _ = stdin.write_all(input.as_bytes());
    });
    let mut stdout = child.stdout.take().expect("piped stdout");
    let reader = std::thread::spawn(move || {
        let mut s = String::new();
        stdout.read_to_string(&mut s).map(|_| s)
    });
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed().as_secs_f64() > timeout => {
                kill_group(&mut child);
                let _ = child.wait();
                return Err(format!("planner timed out after {timeout} s"));
            }
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(2)),
            Err(e) => return Err(format!("planner: {e}")),
        }
    };
    let _ = writer.join();
    let out = reader.join().map_err(|_| "planner output reader failed".to_string())?.map_err(|e| format!("planner output: {e}"))?;
    if !status.success() {
        return Err(format!("planner exited with {status}"));
    }
    Ok(out)
}

/// SIGKILL to the child's whole process group (the child leads it; see [`run_command`]).
#[cfg(unix)]
fn kill_group(child: &mut std::process::Child) {
    extern "C" {
        fn kill(pid: i32, signal: i32) -> i32;
    }
    // SAFETY: kill(2) takes plain integers; a negative pid names the process group the child leads.
    unsafe {
        kill(-(child.id() as i32), 9);
    }
}

#[cfg(not(unix))]
fn kill_group(child: &mut std::process::Child) {
    let _ = child.kill();
}

// ---------------------------------------------------------------------------------------------------------------
// Statistics

/// A mean with a 95% percentile bootstrap interval.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub struct Estimate {
    pub mean: f64,
    pub lo: f64,
    pub hi: f64,
}

pub const RESAMPLES: usize = 10_000;
const BOOT_SEED: u64 = 0xB007;

/// Mean of `values` (one per base) with a 95% percentile interval from `resamples` resamples of the bases.
pub fn bootstrap(values: &[f64], resamples: usize, seed: u64) -> Estimate {
    bootstrap_clusters(&values.iter().map(|&v| vec![v]).collect::<Vec<_>>(), resamples, seed)
}

/// Mean of every value (one per base, so bases weigh equally) with a 95% percentile interval from resampling whole
/// clusters of bases: a resample draws as many clusters as there are, with replacement, and averages all their
/// bases. With one base per cluster this is the plain bootstrap over bases.
pub fn bootstrap_clusters(clusters: &[Vec<f64>], resamples: usize, seed: u64) -> Estimate {
    let count: usize = clusters.iter().map(Vec::len).sum();
    if count == 0 {
        return Estimate { mean: f64::NAN, lo: f64::NAN, hi: f64::NAN };
    }
    let mean = clusters.iter().flatten().sum::<f64>() / count as f64;
    let sums: Vec<(f64, usize)> = clusters.iter().map(|c| (c.iter().sum::<f64>(), c.len())).collect();
    let n = sums.len() as u64;
    let mut rng = Rng::new(seed);
    let mut means: Vec<f64> = (0..resamples.max(1))
        .map(|_| {
            let (mut total, mut k) = (0.0, 0);
            for _ in 0..n {
                let (s, c) = sums[(rng.next_u64() % n) as usize];
                total += s;
                k += c;
            }
            total / k.max(1) as f64
        })
        .collect();
    means.sort_by(f64::total_cmp);
    let at = |q: f64| means[((q * means.len() as f64).floor() as usize).min(means.len() - 1)];
    Estimate { mean, lo: at(0.025), hi: at(0.975) }
}

/// A per-row quantity that statistics are reported for.
pub type Metric = (&'static str, fn(&Row) -> f64);

pub const METRICS: [Metric; 7] = [
    ("stars", |r| r.stars as f64),
    ("three_star", |r| (r.stars == 3) as u8 as f64),
    ("two_star_plus", |r| (r.stars >= 2) as u8 as f64),
    ("zero_star", |r| (r.stars == 0) as u8 as f64),
    ("percent", |r| r.percent as f64),
    ("score", Row::score),
    ("invalid", |r| r.invalid as u8 as f64),
];

/// What rows are clustered by: the base (default) or its near-copy group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cluster {
    Base,
    Group,
}

fn cluster_key(r: &Row, by: Cluster) -> String {
    match by {
        Cluster::Base => r.base_key(),
        Cluster::Group => format!("{}/{}", r.source, r.group),
    }
}

/// Per-base means of `metric`, grouped by cluster (bases in key order inside clusters in key order).
pub fn clustered(rows: &[&Row], by: Cluster, metric: fn(&Row) -> f64) -> Vec<Vec<f64>> {
    let mut bases: BTreeMap<String, (String, f64, usize)> = BTreeMap::new();
    for r in rows {
        let e = bases.entry(r.base_key()).or_insert_with(|| (cluster_key(r, by), 0.0, 0));
        e.1 += metric(r);
        e.2 += 1;
    }
    let mut clusters: BTreeMap<String, Vec<f64>> = BTreeMap::new();
    for (cluster, sum, n) in bases.into_values() {
        clusters.entry(cluster).or_default().push(sum / n as f64);
    }
    clusters.into_values().collect()
}

/// The key a row is paired and deduplicated by: set, base, symmetry, battle seed.
fn row_key(r: &Row) -> (String, String, u8, u64) {
    (r.set.clone(), r.base_key(), r.sym, r.seed)
}

/// Refuses rows that repeat a (set, base, symmetry, seed): they would count a battle twice.
pub fn check_rows(rows: &[Row]) -> Result<(), String> {
    let mut seen = HashSet::new();
    for r in rows {
        if !seen.insert(row_key(r)) {
            return Err(format!("row {} {} sym {} seed {} appears twice", r.set, r.base_key(), r.sym, r.seed));
        }
    }
    Ok(())
}

/// Summary of one set's rows: counts and every metric with its interval.
pub fn summarize(rows: &[&Row], by: Cluster, resamples: usize) -> Value {
    let clusters = clustered(rows, by, |_| 0.0).len();
    let bases: HashSet<String> = rows.iter().map(|r| r.base_key()).collect();
    let mut metrics = serde_json::Map::new();
    for (name, f) in METRICS {
        metrics.insert(name.to_string(), json!(bootstrap_clusters(&clustered(rows, by, f), resamples, BOOT_SEED)));
    }
    let timed: Vec<f64> = rows.iter().filter_map(|r| r.policy_seconds).collect();
    let battles: Vec<f64> = rows.iter().filter_map(|r| r.policy_battles.map(|b| b as f64)).collect();
    let mean = |v: &[f64]| if v.is_empty() { Value::Null } else { json!(v.iter().sum::<f64>() / v.len() as f64) };
    json!({
        "bases": bases.len(), "clusters": clusters, "rows": rows.len(),
        "invalid_rows": rows.iter().filter(|r| r.invalid).count(),
        "mean_policy_seconds": mean(&timed), "mean_policy_battles": mean(&battles),
        "metrics": metrics,
    })
}

/// Paired comparison of B against A on the rows both have (same set, base, symmetry and seed): per-metric B - A, the
/// mean over bases of each base's mean paired difference, with a bootstrap over clusters; and per-cluster wins by mean
/// score (100 x stars + percent). Rows repeated within A or B are refused, and so is a comparison with no common row.
pub fn compare(a: &[Row], b: &[Row], by: Cluster, resamples: usize) -> Result<Value, String> {
    check_rows(a).map_err(|e| format!("A: {e}"))?;
    check_rows(b).map_err(|e| format!("B: {e}"))?;
    let in_a: HashMap<_, &Row> = a.iter().map(|r| (row_key(r), r)).collect();
    let pairs: Vec<(&Row, &Row)> = b.iter().filter_map(|rb| in_a.get(&row_key(rb)).map(|ra| (*ra, rb))).collect();
    if pairs.is_empty() {
        return Err("A and B have no (set, base, symmetry, seed) in common".into());
    }
    // Per base: its cluster and, per metric, the sums of A and B over its paired rows, and the row count.
    let mut bases: BTreeMap<String, (String, Vec<[f64; 2]>, usize)> = BTreeMap::new();
    for (ra, rb) in &pairs {
        let e = bases.entry(ra.base_key()).or_insert_with(|| (cluster_key(ra, by), vec![[0.0; 2]; METRICS.len()], 0));
        for (m, (_, f)) in METRICS.iter().enumerate() {
            e.1[m][0] += f(ra);
            e.1[m][1] += f(rb);
        }
        e.2 += 1;
    }
    let mut metrics = serde_json::Map::new();
    let score = METRICS.iter().position(|(name, _)| *name == "score").expect("a score metric");
    let mut wins: BTreeMap<&str, f64> = BTreeMap::new();
    for (m, (name, _)) in METRICS.iter().enumerate() {
        let mut diffs: BTreeMap<&str, Vec<f64>> = BTreeMap::new();
        let (mut side_a, mut side_b) = (0.0, 0.0);
        for (cluster, sums, n) in bases.values() {
            let (va, vb) = (sums[m][0] / *n as f64, sums[m][1] / *n as f64);
            (side_a, side_b) = (side_a + va, side_b + vb);
            diffs.entry(cluster.as_str()).or_default().push(vb - va);
            if m == score {
                *wins.entry(cluster.as_str()).or_default() += vb - va;
            }
        }
        let k = bases.len() as f64;
        let diffs: Vec<Vec<f64>> = diffs.into_values().collect();
        metrics.insert(name.to_string(), json!({ "a": side_a / k, "b": side_b / k, "b_minus_a": bootstrap_clusters(&diffs, resamples, BOOT_SEED) }));
    }
    let count = |pred: fn(f64) -> bool| wins.values().filter(|d| pred(**d)).count();
    Ok(json!({
        "common_rows": pairs.len(), "only_a": a.len() - pairs.len(), "only_b": b.len() - pairs.len(),
        "bases": bases.len(), "clusters": wins.len(),
        "b_better": count(|d| d > 0.0), "a_better": count(|d| d < 0.0), "tied": count(|d| d == 0.0),
        "metrics": metrics,
    }))
}
