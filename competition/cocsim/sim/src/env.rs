//! A reinforcement-learning environment over the battle simulator: one [`Env`] is one attack, driven one decision at
//! a time, and [`VecEnv`] runs many of them on worker threads for a trainer (see `ffi` for the C ABI and
//! `python/cocsim_env.py` for the numpy wrapper).
//!
//! Episodes. Every (layout, loadout) pair has a template battle, built once with `Battle::new` and the loadout
//! scheduled as the army, kept open (`hold_open`) for commands. A reset clones a template chosen at random, so a
//! reset costs a copy rather than a parse. A step applies one action at the current tick (as a plan action through
//! `Battle::schedule`, so the army's limits and every warning work as for plans) and then advances `decision_ticks`
//! ticks (default 30, 480 ms). The episode ends when the battle ends: the time limit, 100%, or nothing left to
//! act with (no attacking unit alive and no unit held; held spells count only under
//! rules::HELD_SPELLS_KEEP_BATTLE_OPEN), checked every tick, in which case the battle runs out what is in flight.
//! With `skip_forced_waits`, decisions where waiting is the only legal action are skipped: the step keeps advancing
//! until another action is legal or the battle ends.
//!
//! Actions are factored into five heads: a type (wait, deploy troop k, deploy hero h, deploy siege, open siege,
//! deploy Clan Castle, cast spell s from the camp or the Clan Castle, activate hero h); a deploy slot (one of
//! [`DEPLOY_SLOTS`] points on the map edge, each walked inward to the last legal spot as `plan::DeployZone::point`
//! does, recomputed as buildings fall); a spell target (a pointer into the building list); an offset around that
//! building (a 3x3 grid, [`SPELL_OFFSET_TILES`] apart); and a count bucket for troops ([`COUNT_BUCKETS`]). The
//! types come from the loadouts: every troop, hero and spell any loadout brings gets its own type. Masks say which
//! types and targets are legal now; an illegal action is taken as a wait and counted in the episode info.
//!
//! Reward. With Φ(s) = shaping · R(s) for a battle still running, Φ = 0 once it has ended, and
//! R(s) = star_weight · stars + percent_weight · percent / 100, each step pays F = γ·Φ(s') − Φ(s), and the step that
//! ends the battle also pays R(final). This is potential-based shaping (Ng, Harada and Russell, 1999), so it keeps
//! the optimal policies of the unshaped task. Here it is exact for every trajectory: the discounted sum of F
//! telescopes to γ^T·Φ(s_T) − Φ(s_0) = 0, because the battle starts at 0% with no stars and Φ of the end is 0, so
//! the shaped discounted return equals γ^(T−1)·R(final), the unshaped one. Destruction and star events are paid
//! when they happen (an improvement in R is paid γ·Δ at once) instead of at the end. `gamma` must be the trainer's
//! discount; a step that skips forced waits counts as one step. The default is γ = 1: episodes are at most
//! BATTLE_TICKS / decision_ticks decisions, and with γ < 1 the return γ^(T−1)·R(final) would pay a battle for ending
//! sooner (0.995^374 ≈ 0.15 for one that runs its three minutes in 375 decisions), so a policy would learn to throw
//! troops away or hurry rather than to destroy more.

use crate::army::{Action, Loadout, SpellSource};
use crate::battle::{Battle, DefenderRole, Deploy, Plan, Reserve, UnitKind};
use crate::data::{GameData, Section};
use crate::eval;
use crate::layout::{Layout, GRID};
use crate::rng::Rng;
use crate::rules::{self, BATTLE_TICKS, MS_PER_SECOND, TICK_MS, TILE};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};
use std::ops::Range;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};

/// Deploy points along the map edge (the deploy-slot head).
pub const DEPLOY_SLOTS: usize = 64;
/// Troops per deploy for each count bucket; the last bucket is everything left of that troop.
pub const COUNT_BUCKETS: [usize; 5] = [1, 2, 4, 8, usize::MAX];
/// Spell offsets: a 3x3 grid around the target building's centre, this many tiles apart.
pub const SPELL_OFFSETS: usize = 9;
pub const SPELL_OFFSET_TILES: f64 = 1.5;
/// Integers per action: type, deploy slot, target building, spell offset, count bucket.
pub const ACTION_LEN: usize = 5;
/// Floats per episode summary: undiscounted return, stars, percent, ticks, decisions, illegal actions.
pub const INFO_LEN: usize = 6;
/// The coarse raster's cell side in tiles, over the deployable square (the map plus its border).
pub const RASTER_CELL_TILES: i64 = 2;
pub const RASTER_CHANNELS: usize = 3;
const RASTER_SIDE: usize = ((GRID + 2 * rules::MAP_BORDER_TILES) / RASTER_CELL_TILES) as usize;

/// Building classes with a one-hot slot each; anything else is "other".
const CLASSES: [&str; 6] = ["Town Hall", "Defense", "Resource", "Army", "Worker", "Helper"];
pub const BUILDING_FEATURES: [&str; 23] = [
    "present",
    "alive",
    "x",
    "y",
    "size",
    "hp_frac",
    "class_town_hall",
    "class_defense",
    "class_resource",
    "class_army",
    "class_worker",
    "class_helper",
    "class_other",
    "air_defense",
    "dps",
    "range",
    "targets_air",
    "targets_ground",
    "splash",
    "disabled",
    "hidden",
    "max_hp",
    "type_id",
];
pub const UNIT_FEATURES: [&str; 15] = [
    "present",
    "kind_troop",
    "kind_hero",
    "kind_pet",
    "kind_siege",
    "kind_cc",
    "kind_summon",
    "flying",
    "hp_frac",
    "x",
    "y",
    "targetable",
    "ability_active",
    "housing",
    "type_id",
];
pub const DEFENDER_FEATURES: [&str; 11] =
    ["present", "x", "y", "hp_frac", "flying", "role_hero", "role_guardian", "role_clan_castle", "role_builder", "role_trap", "role_other"];
const FB: usize = BUILDING_FEATURES.len();
const FU: usize = UNIT_FEATURES.len();
const FD: usize = DEFENDER_FEATURES.len();

/// The action type categories, as the trainer sees them.
pub const CATEGORIES: [&str; 8] = ["wait", "troop", "hero", "siege", "open_siege", "clan_castle", "spell", "ability"];

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default)]
pub struct EnvConfig {
    /// Ticks per decision.
    pub decision_ticks: i64,
    /// Building, attacking-unit and defending-unit slots in the observation.
    pub max_buildings: usize,
    pub max_units: usize,
    pub max_defenders: usize,
    /// The trainer's discount, for the shaping term (1: the return is R(final) however long the battle runs).
    pub gamma: f64,
    /// Scale of the potential Φ (0: no shaping, only the final reward).
    pub shaping: f64,
    pub star_weight: f64,
    pub percent_weight: f64,
    /// Skip decisions where waiting is the only legal action.
    pub skip_forced_waits: bool,
}

impl Default for EnvConfig {
    fn default() -> Self {
        EnvConfig {
            decision_ticks: 30,
            max_buildings: 160,
            max_units: 64,
            max_defenders: 32,
            gamma: 1.0,
            shaping: 1.0,
            star_weight: 1.0,
            percent_weight: 1.0,
            skip_forced_waits: true,
        }
    }
}

/// What the action types and unit ids refer to, from the union of the loadouts.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Vocab {
    pub troops: Vec<String>,
    pub heroes: Vec<String>,
    pub spells: Vec<String>,
    pub cc_spells: Vec<String>,
    /// Unit type ids: 0 for units outside this list (summons), i + 1 for units[i].
    pub units: Vec<String>,
    /// Building type ids: i + 1 for buildings[i] (the export's building names, sorted).
    pub buildings: Vec<String>,
}

/// One action type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Wait,
    Troop(usize),
    Hero(usize),
    Siege,
    OpenSiege,
    Cc,
    Spell(usize),
    CcSpell(usize),
    Ability(usize),
}

impl Vocab {
    pub fn types(&self) -> usize {
        1 + self.troops.len() + 2 * self.heroes.len() + 3 + self.spells.len() + self.cc_spells.len()
    }

    pub fn kind(&self, t: usize) -> Option<Kind> {
        let (nt, nh, ns, nc) = (self.troops.len(), self.heroes.len(), self.spells.len(), self.cc_spells.len());
        let mut t = t;
        if t == 0 {
            return Some(Kind::Wait);
        }
        t -= 1;
        if t < nt {
            return Some(Kind::Troop(t));
        }
        t -= nt;
        if t < nh {
            return Some(Kind::Hero(t));
        }
        t -= nh;
        match t {
            0 => return Some(Kind::Siege),
            1 => return Some(Kind::OpenSiege),
            2 => return Some(Kind::Cc),
            _ => t -= 3,
        }
        if t < ns {
            return Some(Kind::Spell(t));
        }
        t -= ns;
        if t < nc {
            return Some(Kind::CcSpell(t));
        }
        t -= nc;
        (t < nh).then_some(Kind::Ability(t))
    }

    fn category(kind: Kind) -> usize {
        match kind {
            Kind::Wait => 0,
            Kind::Troop(_) => 1,
            Kind::Hero(_) => 2,
            Kind::Siege => 3,
            Kind::OpenSiege => 4,
            Kind::Cc => 5,
            Kind::Spell(_) | Kind::CcSpell(_) => 6,
            Kind::Ability(_) => 7,
        }
    }

    fn type_name(&self, kind: Kind) -> String {
        match kind {
            Kind::Wait => "wait".into(),
            Kind::Troop(k) => format!("deploy {}", self.troops[k]),
            Kind::Hero(h) => format!("deploy_hero {}", self.heroes[h]),
            Kind::Siege => "deploy_siege".into(),
            Kind::OpenSiege => "open_siege".into(),
            Kind::Cc => "deploy_cc".into(),
            Kind::Spell(s) => format!("cast {}", self.spells[s]),
            Kind::CcSpell(s) => format!("cast {} (cc)", self.cc_spells[s]),
            Kind::Ability(h) => format!("ability {}", self.heroes[h]),
        }
    }

    fn from_loadouts(data: &GameData, loadouts: &[Loadout]) -> Self {
        let mut troops = BTreeSet::new();
        let mut spells = BTreeSet::new();
        let mut cc_spells = BTreeSet::new();
        let mut units = BTreeSet::new();
        let mut heroes: Vec<String> = Vec::new();
        for l in loadouts {
            troops.extend(l.troops.keys().cloned());
            spells.extend(l.spells.keys().cloned());
            cc_spells.extend(l.cc_spells.keys().cloned());
            units.extend(l.troops.keys().cloned());
            units.extend(l.cc_troops.keys().cloned());
            units.extend(l.siege.iter().cloned());
            for h in &l.heroes {
                if !heroes.contains(&h.name) {
                    heroes.push(h.name.clone());
                }
                units.insert(h.name.clone());
                units.extend(h.pet.iter().cloned());
            }
        }
        let mut buildings = data.names(Section::Buildings);
        buildings.sort();
        Vocab {
            troops: troops.into_iter().collect(),
            heroes,
            spells: spells.into_iter().collect(),
            cc_spells: cc_spells.into_iter().collect(),
            units: units.into_iter().collect(),
            buildings,
        }
    }
}

/// Where each part sits in the flat observation and mask buffers, for the trainer.
#[derive(Clone, Debug, Serialize)]
pub struct Layouting {
    pub obs_dim: usize,
    /// (offset, slots, features) of each entity block.
    pub buildings: (usize, usize, usize),
    pub units: (usize, usize, usize),
    pub defenders: (usize, usize, usize),
    /// (offset, channels, side, side).
    pub raster: (usize, usize, usize, usize),
    /// (offset, length).
    pub scalars: (usize, usize),
    pub mask_dim: usize,
    /// Head sizes: types, deploy slots, targets, offsets, count buckets; each head's mask follows the previous.
    pub heads: [usize; ACTION_LEN],
}

impl Layouting {
    fn new(cfg: &EnvConfig, vocab: &Vocab) -> Self {
        let b = (0, cfg.max_buildings, FB);
        let u = (b.0 + b.1 * FB, cfg.max_units, FU);
        let d = (u.0 + u.1 * FU, cfg.max_defenders, FD);
        let r = (d.0 + d.1 * FD, RASTER_CHANNELS, RASTER_SIDE, RASTER_SIDE);
        let s = (r.0 + RASTER_CHANNELS * RASTER_SIDE * RASTER_SIDE, scalar_len(vocab));
        let heads = [vocab.types(), DEPLOY_SLOTS, cfg.max_buildings, SPELL_OFFSETS, COUNT_BUCKETS.len()];
        Layouting { obs_dim: s.0 + s.1, buildings: b, units: u, defenders: d, raster: r, scalars: s, mask_dim: heads.iter().sum(), heads }
    }
}

const BASE_SCALARS: usize = 6;
const HERO_SCALARS: usize = 7;
const SIEGE_SCALARS: usize = 4;
const CC_SCALARS: usize = 2;

fn scalar_len(v: &Vocab) -> usize {
    BASE_SCALARS + 2 * (v.troops.len() + v.spells.len() + v.cc_spells.len()) + HERO_SCALARS * v.heroes.len() + SIEGE_SCALARS + CC_SCALARS
}

/// The deploy zone of `plan::DeployZone`, kept up to date as buildings fall: per half-tile cell, how many standing
/// visible buildings' red zones cover it.
#[derive(Clone, Debug)]
struct Zone {
    cover: Vec<u16>,
}

const ZONE_STEP: f64 = 0.5;
const ZONE_SIDE: usize = ((GRID + 2 * rules::MAP_BORDER_TILES) as f64 / ZONE_STEP) as usize;
const ZONE_ORIGIN: f64 = -(rules::MAP_BORDER_TILES as f64);

impl Zone {
    fn center(i: usize) -> f64 {
        ZONE_ORIGIN + (i as f64 + 0.5) * ZONE_STEP
    }

    /// Cells whose centre lies strictly inside (lo, hi) on one axis, as DeployZone tests them.
    fn span(lo: f64, hi: f64) -> Range<usize> {
        let first = (((lo - ZONE_ORIGIN) / ZONE_STEP - 1.0).floor().max(0.0)) as usize;
        let last = ((((hi - ZONE_ORIGIN) / ZONE_STEP + 1.0).ceil()) as usize).min(ZONE_SIDE);
        let inside: Vec<usize> = (first..last).filter(|&i| Self::center(i) > lo && Self::center(i) < hi).collect();
        match (inside.first(), inside.last()) {
            (Some(&a), Some(&b)) => a..b + 1,
            _ => 0..0,
        }
    }

    /// The red-zone cells of a building with top-left tile `tile` and footprint `size`.
    fn cells(tile: (i64, i64), size: i64) -> (Range<usize>, Range<usize>) {
        let r = rules::RED_ZONE_TILES;
        let (x, y, s) = (tile.0 as f64, tile.1 as f64, size as f64);
        (Self::span(x - r, x + s + r), Self::span(y - r, y + s + r))
    }

    fn add(&mut self, cells: &(Range<usize>, Range<usize>), up: bool) {
        for j in cells.1.clone() {
            for i in cells.0.clone() {
                let c = &mut self.cover[j * ZONE_SIDE + i];
                *c = if up { *c + 1 } else { c.saturating_sub(1) };
            }
        }
    }

    fn legal_cell(&self, i: usize, j: usize) -> bool {
        self.cover[j * ZONE_SIDE + i] == 0
    }

    fn is_legal(&self, x: f64, y: f64) -> bool {
        let i = ((x - ZONE_ORIGIN) / ZONE_STEP).floor();
        let j = ((y - ZONE_ORIGIN) / ZONE_STEP).floor();
        let n = ZONE_SIDE as f64;
        i >= 0.0 && j >= 0.0 && i < n && j < n && self.legal_cell(i as usize, j as usize)
    }

    /// DeployZone::point over this zone.
    fn point(&self, s: f64) -> (f64, f64) {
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
        (x, y)
    }
}

/// The edge position of deploy slot `k` (the `s` of DeployZone::point).
pub fn slot_edge(k: usize) -> f64 {
    (k as f64 + 0.5) * 4.0 / DEPLOY_SLOTS as f64
}

/// What does not change in a layout during a battle, and the zone, points and raster at the start.
struct LayoutInfo {
    name: String,
    /// Building indices of the non-wall buildings in the observation, in layout order.
    entities: Vec<usize>,
    /// FB features per entity; the dynamic ones are filled each step.
    statics: Vec<f32>,
    town_hall: Option<usize>,
    /// Red-zone cells of every building.
    cells: Vec<(Range<usize>, Range<usize>)>,
    zone: Zone,
    blocking: Vec<bool>,
}

/// Everything the environments share: the export, the templates, the action vocabulary and the buffer layout.
pub struct Shared {
    data: Arc<GameData>,
    pub cfg: EnvConfig,
    pub vocab: Vocab,
    pub layout: Layouting,
    layouts: Vec<LayoutInfo>,
    pub loadouts: Vec<Loadout>,
    /// Template battles by layout * loadouts + loadout.
    templates: Vec<Battle>,
    /// What each loadout holds at the start (the legal part, as the battle took it).
    initial: Vec<Reserve>,
    unit_ids: HashMap<String, f32>,
    pub warnings: Vec<String>,
}

impl Shared {
    /// Templates for every layout and loadout. A loadout's illegal parts are dropped by the battle with warnings,
    /// kept in `warnings` (from the first layout only, as they do not depend on it).
    pub fn new(data: Arc<GameData>, layouts: &[Layout], loadouts: Vec<Loadout>, cfg: EnvConfig) -> Result<Self, String> {
        if layouts.is_empty() || loadouts.is_empty() {
            return Err("the environment needs at least one layout and one loadout".into());
        }
        if cfg.decision_ticks < 1 {
            return Err("decision_ticks must be at least 1".into());
        }
        let vocab = Vocab::from_loadouts(&data, &loadouts);
        let layout = Layouting::new(&cfg, &vocab);
        let building_ids: HashMap<&str, f32> = vocab.buildings.iter().enumerate().map(|(i, n)| (n.as_str(), (i + 1) as f32)).collect();
        let unit_ids = vocab.units.iter().enumerate().map(|(i, n)| (n.clone(), (i + 1) as f32)).collect();
        let mut templates = Vec::new();
        let mut infos = Vec::new();
        let mut initial = Vec::new();
        let mut warnings = Vec::new();
        for (li, l) in layouts.iter().enumerate() {
            let base = Battle::new(&data, l)?;
            infos.push(Self::info(&base, l, &cfg, &building_ids, &mut warnings));
            for loadout in &loadouts {
                let mut b = base.clone();
                b.schedule(&data, &Plan { army: Some(loadout.clone()), ..Default::default() })?;
                b.hold_open = true;
                if li == 0 {
                    initial.push(b.reserve().clone());
                    warnings.extend(b.warnings.iter().filter(|w| w.starts_with("army")).map(|w| format!("loadout {}: {w}", initial.len() - 1)));
                }
                templates.push(b);
            }
        }
        Ok(Shared { data, cfg, vocab, layout, layouts: infos, loadouts, templates, initial, unit_ids, warnings })
    }

    fn info(b: &Battle, l: &Layout, cfg: &EnvConfig, ids: &HashMap<&str, f32>, warnings: &mut Vec<String>) -> LayoutInfo {
        let mut entities: Vec<usize> = (0..b.buildings.len()).filter(|&k| !b.buildings[k].spec.is_wall()).collect();
        // Hidden buildings take the last slots: an unrevealed one is all zeros like the padding after it, so the
        // observation does not tell how many there are or where they sit in the layout's order.
        entities.sort_by_key(|&k| b.buildings[k].spec.hidden);
        if entities.len() > cfg.max_buildings {
            warnings.push(format!("layout {}: {} buildings, only the first {} observed", l.name, entities.len(), cfg.max_buildings));
            entities.truncate(cfg.max_buildings);
        }
        let mut statics = vec![0.0f32; entities.len() * FB];
        for (e, &k) in entities.iter().enumerate() {
            let s = &b.buildings[k].spec;
            let f = &mut statics[e * FB..(e + 1) * FB];
            let c = b.buildings[k].center;
            f[2] = c.x as f32 / (TILE * GRID) as f32;
            f[3] = c.y as f32 / (TILE * GRID) as f32;
            f[4] = s.size as f32 / 4.0;
            let class = CLASSES.iter().position(|&n| n == s.class || (n == "Worker" && s.class.starts_with("Worker"))).unwrap_or(CLASSES.len());
            f[6 + class] = 1.0;
            f[13] = s.has_class("Air Defense") as u8 as f32;
            if let Some(w) = &s.weapon {
                let per_hit = w.ramp.as_ref().map_or(w.damage, |r| rules::damage_per_hit(r.dps[0], w.interval_ms));
                // One attack as the battle fires it: the burst's shots, BurstDelay ticks apart, then the reload.
                let cycle = (w.reload + (w.burst - 1).max(0) * w.burst_delay).max(1);
                let hundredths_per_second = (per_hit * w.burst.max(1) * w.targets.max(1) as i64 * MS_PER_SECOND) as f32 / (cycle * TICK_MS) as f32;
                f[14] = hundredths_per_second / 100.0 / 1000.0;
                f[15] = w.range as f32 / (12 * TILE) as f32;
                f[16] = w.air as u8 as f32;
                f[17] = w.ground as u8 as f32;
                f[18] = (w.splash > 0) as u8 as f32;
            }
            f[20] = s.hidden as u8 as f32;
            f[21] = s.hp as f32 / 1_000_000.0;
            f[22] = ids.get(s.name.as_str()).copied().unwrap_or(0.0);
        }
        let cells: Vec<_> = b.buildings.iter().map(|x| Zone::cells(x.tile, x.spec.size)).collect();
        let mut zone = Zone { cover: vec![0; ZONE_SIDE * ZONE_SIDE] };
        let blocking: Vec<bool> = b.buildings.iter().map(|x| x.alive && x.revealed).collect();
        for (k, c) in cells.iter().enumerate() {
            if blocking[k] {
                zone.add(c, true);
            }
        }
        let town_hall = b.buildings.iter().position(|x| x.spec.class == "Town Hall");
        LayoutInfo { name: l.name.clone(), entities, statics, town_hall, cells, zone, blocking }
    }

    pub fn layout_names(&self) -> Vec<String> {
        self.layouts.iter().map(|l| l.name.clone()).collect()
    }

    /// The buffer layout and vocabulary as JSON, for the trainer.
    pub fn spec_json(&self) -> serde_json::Value {
        let types = self.vocab.types();
        let kinds: Vec<Kind> = (0..types).filter_map(|t| self.vocab.kind(t)).collect();
        let id_column = |names: &[&str]| names.iter().position(|&n| n == "type_id");
        serde_json::json!({
            "layout": self.layout,
            "vocab": self.vocab,
            "type_names": kinds.iter().map(|&k| self.vocab.type_name(k)).collect::<Vec<_>>(),
            "categories": kinds.iter().map(|&k| Vocab::category(k)).collect::<Vec<_>>(),
            "category_names": CATEGORIES,
            "building_features": BUILDING_FEATURES,
            "unit_features": UNIT_FEATURES,
            "defender_features": DEFENDER_FEATURES,
            "id_columns": { "buildings": id_column(&BUILDING_FEATURES), "units": id_column(&UNIT_FEATURES) },
            "count_buckets": COUNT_BUCKETS.iter().map(|&c| if c == usize::MAX { -1 } else { c as i64 }).collect::<Vec<_>>(),
            "deploy_slots": DEPLOY_SLOTS,
            "spell_offsets": SPELL_OFFSETS,
            "info": ["return", "stars", "percent", "ticks", "decisions", "illegal"],
            "config": self.cfg,
            "layouts": self.layout_names(),
            "loadouts": self.loadouts,
            "warnings": self.warnings,
        })
    }
}

/// One attack, one decision at a time.
pub struct Env {
    shared: Arc<Shared>,
    rng: Rng,
    battle: Battle,
    layout: usize,
    loadout: usize,
    zone: Zone,
    blocking: Vec<bool>,
    points: Vec<(f64, f64)>,
    raster: Vec<f32>,
    /// The zone or the buildings changed since points and raster were made.
    dirty: bool,
    phi: f64,
    ep_return: f64,
    decisions: u32,
    illegal: u32,
    /// The seed of this episode's battle (reset_to), written into plan() for replay.
    seed: u64,
    done: bool,
    /// The actions taken this episode, as plan actions (for replay with cocsim).
    pub record: bool,
    actions: Vec<Action>,
}

/// What a step returns.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StepOut {
    pub reward: f64,
    pub done: bool,
    /// The episode summary when `done` (see INFO_LEN).
    pub info: [f32; INFO_LEN],
}

impl Env {
    /// An environment on the shared templates, at a random layout and loadout from `seed`.
    pub fn new(shared: Arc<Shared>, seed: u64) -> Self {
        let battle = shared.templates[0].clone();
        let info = &shared.layouts[0];
        let mut env = Env {
            rng: Rng::new(seed),
            battle,
            layout: 0,
            loadout: 0,
            zone: info.zone.clone(),
            blocking: info.blocking.clone(),
            points: Vec::new(),
            raster: vec![0.0; RASTER_CHANNELS * RASTER_SIDE * RASTER_SIDE],
            dirty: true,
            phi: 0.0,
            ep_return: 0.0,
            decisions: 0,
            illegal: 0,
            seed: 0,
            done: false,
            record: false,
            actions: Vec::new(),
            shared,
        };
        env.reset();
        env
    }

    /// Start a new episode on a random layout and loadout.
    pub fn reset(&mut self) {
        let (nl, no) = (self.shared.layouts.len() as u64, self.shared.loadouts.len() as u64);
        let l = (self.rng.next_u64() % nl) as usize;
        let o = (self.rng.next_u64() % no) as usize;
        let seed = self.rng.next_u64();
        self.reset_to(l, o, seed);
    }

    /// Start a new episode on layout `l` with loadout `o`; `seed` seeds the battle's own random choices.
    pub fn reset_to(&mut self, l: usize, o: usize, seed: u64) {
        let shared = self.shared.clone();
        let info = &shared.layouts[l];
        self.battle = shared.templates[l * shared.loadouts.len() + o].clone();
        self.battle.seed(seed);
        self.seed = seed;
        self.layout = l;
        self.loadout = o;
        self.zone.cover.clone_from(&info.zone.cover);
        self.blocking.clone_from(&info.blocking);
        self.dirty = true;
        self.phi = self.potential();
        self.ep_return = 0.0;
        self.decisions = 0;
        self.illegal = 0;
        self.done = false;
        self.actions.clear();
        self.refresh();
    }

    pub fn battle(&self) -> &Battle {
        &self.battle
    }

    /// The battle, for tests and tools that set up a state by hand.
    pub fn battle_mut(&mut self) -> &mut Battle {
        &mut self.battle
    }

    pub fn shared(&self) -> &Arc<Shared> {
        &self.shared
    }

    /// The deploy slots' points now, in tiles.
    pub fn deploy_points(&mut self) -> &[(f64, f64)] {
        self.refresh();
        &self.points
    }

    pub fn layout_index(&self) -> (usize, usize) {
        (self.layout, self.loadout)
    }

    pub fn done(&self) -> bool {
        self.done
    }

    /// This episode's actions as a plan (with the loadout as its army and the battle's seed), for cocsim.
    pub fn plan(&self) -> Plan {
        Plan { army: Some(self.shared.loadouts[self.loadout].clone()), actions: self.actions.clone(), seed: Some(self.seed), ..Default::default() }
    }

    /// The reported percent and the stars, as the battle's outcome gives them (rules::destruction_percent, rules::stars).
    fn stars(&self) -> (u32, u32) {
        (self.battle.percent(), self.battle.stars())
    }

    /// R(s): the reward the battle would pay if it ended now.
    fn value(&self) -> f64 {
        let (percent, stars) = self.stars();
        let cfg = &self.shared.cfg;
        cfg.star_weight * stars as f64 + cfg.percent_weight * percent as f64 / 100.0
    }

    /// Φ(s) for a battle still running.
    fn potential(&self) -> f64 {
        self.shared.cfg.shaping * self.value()
    }

    /// Bring the zone, deploy points and raster up to date with the buildings.
    fn refresh(&mut self) {
        let shared = self.shared.clone();
        let info = &shared.layouts[self.layout];
        for (k, b) in self.battle.buildings.iter().enumerate() {
            let now = b.alive && b.revealed;
            if now != self.blocking[k] {
                self.blocking[k] = now;
                if rules::RED_ZONE_FOLLOWS_STANDING_BUILDINGS {
                    self.zone.add(&info.cells[k], now);
                }
                self.dirty = true;
            }
        }
        if !self.dirty {
            return;
        }
        self.dirty = false;
        self.points = (0..DEPLOY_SLOTS).map(|k| self.zone.point(slot_edge(k))).collect();
        let side = RASTER_SIDE;
        let plane = side * side;
        self.raster.iter_mut().for_each(|v| *v = 0.0);
        let per = (RASTER_CELL_TILES as f64 / ZONE_STEP) as usize;
        let sub = 1.0 / (per * per) as f32;
        for cy in 0..side {
            for cx in 0..side {
                let mut n = 0;
                for j in cy * per..(cy + 1) * per {
                    for i in cx * per..(cx + 1) * per {
                        n += self.zone.legal_cell(i, j) as usize;
                    }
                }
                self.raster[cy * side + cx] = n as f32 * sub;
            }
        }
        let tile_share = 1.0 / (RASTER_CELL_TILES * RASTER_CELL_TILES) as f32;
        for b in self.battle.buildings.iter().filter(|b| b.alive && b.revealed) {
            let channel = if b.spec.is_wall() { 1 } else { 2 };
            for ty in b.tile.1..b.tile.1 + b.spec.size {
                for tx in b.tile.0..b.tile.0 + b.spec.size {
                    let (cx, cy) = ((tx + rules::MAP_BORDER_TILES) / RASTER_CELL_TILES, (ty + rules::MAP_BORDER_TILES) / RASTER_CELL_TILES);
                    if (0..side as i64).contains(&cx) && (0..side as i64).contains(&cy) {
                        self.raster[channel * plane + cy as usize * side + cx as usize] += tile_share;
                    }
                }
            }
        }
    }

    /// Whether action type `kind` can be taken now.
    fn legal(&self, kind: Kind) -> bool {
        let b = &self.battle;
        let r = b.reserve();
        let v = &self.shared.vocab;
        let held = |m: &std::collections::BTreeMap<String, usize>, name: &str| m.get(name).copied().unwrap_or(0) > 0;
        match kind {
            Kind::Wait => true,
            Kind::Troop(k) => r.troops.as_ref().is_some_and(|t| held(t, &v.troops[k])),
            Kind::Hero(h) => self.slot(h).is_some_and(|s| r.heroes.get(s).copied().unwrap_or(false)),
            Kind::Siege => r.siege.is_some() && r.sieges_used < rules::SIEGES_PER_BATTLE,
            Kind::OpenSiege => {
                b.ext_units().iter().any(|&i| b.troops[i].alive && matches!(b.troops[i].kind(), Some(UnitKind::Siege { opened: false, .. })))
            }
            Kind::Cc => r.cc && r.cc_troops.values().any(|&n| n > 0),
            Kind::Spell(s) => held(&r.spells, &v.spells[s]) && self.any_target(),
            Kind::CcSpell(s) => held(&r.cc_spells, &v.cc_spells[s]) && self.any_target(),
            Kind::Ability(h) => self.slot(h).is_some_and(|s| self.ability_ready(s)),
        }
    }

    /// The battle's hero slot for vocabulary hero `h`.
    fn slot(&self, h: usize) -> Option<usize> {
        let name = &self.shared.vocab.heroes[h];
        self.battle.heroes().iter().position(|s| &s.name == name)
    }

    /// Whether pressing the hero's ability button now would start something.
    fn ability_ready(&self, slot: usize) -> bool {
        let b = &self.battle;
        let hs = &b.heroes()[slot];
        let Some(i) = hs.unit.filter(|&i| b.troops[i].alive) else { return false };
        if rules::HERO_ABILITY_ONCE && hs.presses > 0 {
            return false;
        }
        let now = b.tick;
        b.troops[i].ext.as_ref().is_some_and(|e| {
            e.abilities.iter().any(|a| {
                a.spec.trigger == crate::ability::Trigger::PlayerInput && !a.active && a.starts_at.is_none() && a.has_charges() && now >= a.ready_at
            })
        })
    }

    fn target_ok(&self, e: usize) -> bool {
        let info = &self.shared.layouts[self.layout];
        info.entities.get(e).is_some_and(|&k| self.battle.buildings[k].alive && self.battle.buildings[k].revealed)
    }

    fn any_target(&self) -> bool {
        (0..self.shared.layouts[self.layout].entities.len()).any(|e| self.target_ok(e))
    }

    fn only_wait(&self) -> bool {
        (1..self.shared.vocab.types()).all(|t| self.shared.vocab.kind(t).is_none_or(|k| !self.legal(k)))
    }

    /// The masks of the five heads, concatenated (Layouting::heads).
    pub fn mask(&self, out: &mut [u8]) {
        let l = &self.shared.layout;
        let (types, rest) = out.split_at_mut(l.heads[0]);
        for (t, m) in types.iter_mut().enumerate() {
            *m = self.shared.vocab.kind(t).is_some_and(|k| self.legal(k)) as u8;
        }
        let (slots, rest) = rest.split_at_mut(l.heads[1]);
        slots.fill(1);
        let (targets, rest) = rest.split_at_mut(l.heads[2]);
        for (e, m) in targets.iter_mut().enumerate() {
            *m = self.target_ok(e) as u8;
        }
        rest.fill(1);
    }

    /// Apply one action (type, slot, target, offset, count bucket), then advance one decision.
    pub fn step(&mut self, action: &[i32]) -> StepOut {
        if self.done {
            return StepOut { reward: 0.0, done: true, info: self.summary() };
        }
        self.refresh();
        let kind = self.shared.vocab.kind(action[0].max(0) as usize).filter(|&k| self.legal(k));
        let target_needed = matches!(kind, Some(Kind::Spell(_) | Kind::CcSpell(_)));
        let kind = match kind {
            Some(_) if target_needed && !self.target_ok(action[2].max(0) as usize) => None,
            k => k,
        };
        match kind {
            Some(k) => self.apply(k, action),
            None => self.illegal += 1,
        }
        self.decisions += 1;
        self.advance();
        if self.shared.cfg.skip_forced_waits {
            while !self.battle.finished() && self.only_wait() {
                self.advance();
            }
        }
        self.done = self.battle.finished();
        let phi = if self.done { 0.0 } else { self.potential() };
        let mut reward = self.shared.cfg.gamma * phi - self.phi;
        if self.done {
            reward += self.value();
        }
        self.phi = phi;
        self.ep_return += reward;
        StepOut { reward, done: self.done, info: if self.done { self.summary() } else { [0.0; INFO_LEN] } }
    }

    /// The episode so far: undiscounted return, stars, percent, ticks, decisions, illegal actions (INFO_LEN).
    pub fn summary(&self) -> [f32; INFO_LEN] {
        let (percent, stars) = self.stars();
        [self.ep_return as f32, stars as f32, percent as f32, self.battle.tick as f32, self.decisions as f32, self.illegal as f32]
    }

    /// Whether the attacker can still act: an attacking unit is alive, or a unit is held to deploy (spells held
    /// count only under rules::HELD_SPELLS_KEEP_BATTLE_OPEN).
    fn can_act(&self) -> bool {
        let r = self.battle.reserve();
        let held = |m: &std::collections::BTreeMap<String, usize>| m.values().any(|&n| n > 0);
        r.troops.as_ref().is_some_and(held)
            || r.heroes.iter().any(|&h| h)
            || r.siege.is_some()
            || (r.cc && held(&r.cc_troops))
            || (rules::HELD_SPELLS_KEEP_BATTLE_OPEN && (held(&r.spells) || held(&r.cc_spells)))
            || self.battle.attackers_left()
    }

    /// Run `decision_ticks` ticks. The tick the attacker can no longer act, the battle is run out: what is in
    /// flight lands and the battle ends.
    fn advance(&mut self) {
        for _ in 0..self.shared.cfg.decision_ticks {
            if self.battle.finished() {
                break;
            }
            self.battle.step();
            if !self.can_act() {
                self.battle.hold_open = false;
                while !self.battle.finished() {
                    self.battle.step();
                }
                break;
            }
        }
        self.refresh();
    }

    fn apply(&mut self, kind: Kind, action: &[i32]) {
        let shared = self.shared.clone();
        let v = &shared.vocab;
        let tick = self.battle.tick;
        let (x, y) = self.points[(action[1].max(0) as usize).min(DEPLOY_SLOTS - 1)];
        let a = match kind {
            Kind::Wait => return,
            Kind::Troop(k) => {
                let left = self.battle.reserve().troops.as_ref().and_then(|t| t.get(&v.troops[k]).copied()).unwrap_or(0);
                let bucket = COUNT_BUCKETS[(action[4].max(0) as usize).min(COUNT_BUCKETS.len() - 1)];
                Action::Deploy(Deploy { tick, troop: v.troops[k].clone(), level: None, count: bucket.min(left), x, y })
            }
            Kind::Hero(h) => Action::DeployHero { tick, hero: v.heroes[h].clone(), x, y },
            Kind::Siege => Action::DeploySiege { tick, x, y },
            Kind::OpenSiege => Action::OpenSiege { tick },
            Kind::Cc => Action::DeployCc { tick, x, y },
            Kind::Spell(s) | Kind::CcSpell(s) => {
                let (spell, source) = match kind {
                    Kind::Spell(_) => (v.spells[s].clone(), SpellSource::Camp),
                    _ => (v.cc_spells[s].clone(), SpellSource::Cc),
                };
                let (x, y) = self.spell_point(action[2].max(0) as usize, action[3].max(0) as usize);
                Action::Cast { tick, spell, level: None, x, y, source }
            }
            Kind::Ability(h) => Action::Ability { hero: v.heroes[h].clone(), tick: Some(tick), when: None },
        };
        let plan = Plan { actions: vec![a], ..Default::default() };
        if self.battle.schedule(&shared.data, &plan).is_err() {
            self.illegal += 1;
            return;
        }
        if self.record {
            self.actions.extend(plan.actions);
        }
    }

    /// Where a spell aimed at entity `e` with offset `o` lands, in tiles.
    pub fn spell_point(&self, e: usize, o: usize) -> (f64, f64) {
        let info = &self.shared.layouts[self.layout];
        let c = self.battle.buildings[info.entities[e.min(info.entities.len() - 1)]].center;
        let o = o.min(SPELL_OFFSETS - 1);
        let (dx, dy) = ((o % 3) as f64 - 1.0, (o / 3) as f64 - 1.0);
        (c.x as f64 / TILE as f64 + dx * SPELL_OFFSET_TILES, c.y as f64 / TILE as f64 + dy * SPELL_OFFSET_TILES)
    }

    /// Write the observation (Layouting) into `out`.
    pub fn observe(&self, out: &mut [f32]) {
        let shared = &*self.shared;
        let l = &shared.layout;
        out[..l.obs_dim].fill(0.0);
        let b = &self.battle;
        let now = b.tick;
        let info = &shared.layouts[self.layout];
        let map = (TILE * GRID) as f32;
        for (e, &k) in info.entities.iter().enumerate() {
            let bd = &b.buildings[k];
            if !bd.revealed {
                continue;
            }
            let f = &mut out[l.buildings.0 + e * FB..l.buildings.0 + (e + 1) * FB];
            f.copy_from_slice(&info.statics[e * FB..(e + 1) * FB]);
            f[0] = 1.0;
            f[1] = bd.alive as u8 as f32;
            f[5] = if bd.alive { bd.hp as f32 / bd.spec.hp.max(1) as f32 } else { 0.0 };
            f[19] = bd.fx.disabled(now) as u8 as f32;
        }
        for (slot, (u, t)) in b.troops.iter().enumerate().filter(|(_, t)| t.alive).take(l.units.1).enumerate() {
            let f = &mut out[l.units.0 + slot * FU..l.units.0 + (slot + 1) * FU];
            f[0] = 1.0;
            let kind = match t.kind() {
                None | Some(UnitKind::Troop) => 0,
                Some(UnitKind::Hero { .. }) => 1,
                Some(UnitKind::Pet { .. }) => 2,
                Some(UnitKind::Siege { .. }) => 3,
                Some(UnitKind::Cc) => 4,
                Some(UnitKind::Summon { .. }) => 5,
            };
            f[1 + kind] = 1.0;
            f[7] = t.spec.flying as u8 as f32;
            f[8] = t.hp as f32 / b.troop_max_hp(u).max(1) as f32;
            f[9] = t.pos.x as f32 / map;
            f[10] = t.pos.y as f32 / map;
            f[11] = t.targetable(now) as u8 as f32;
            f[12] = t.ext.as_ref().is_some_and(|e| e.abilities.iter().any(|a| a.active)) as u8 as f32;
            f[13] = t.spec.housing as f32 / 30.0;
            f[14] = shared.unit_ids.get(&t.spec.name).copied().unwrap_or(0.0);
        }
        let in_play = b.defenders.iter().filter(|d| d.alive && d.appears.is_some_and(|a| a <= now));
        for (slot, d) in in_play.take(l.defenders.1).enumerate() {
            let f = &mut out[l.defenders.0 + slot * FD..l.defenders.0 + (slot + 1) * FD];
            f[0] = 1.0;
            f[1] = d.pos.x as f32 / map;
            f[2] = d.pos.y as f32 / map;
            f[3] = d.hp as f32 / d.spec.hp.max(1) as f32;
            f[4] = d.spec.flying as u8 as f32;
            let role = match d.role {
                DefenderRole::Hero => 0,
                DefenderRole::Guardian => 1,
                DefenderRole::ClanCastle => 2,
                DefenderRole::Builder => 3,
                DefenderRole::Trap => 4,
                DefenderRole::Other => 5,
            };
            f[5 + role] = 1.0;
        }
        let r = l.raster.0;
        out[r..r + self.raster.len()].copy_from_slice(&self.raster);
        self.scalars(&mut out[l.scalars.0..l.scalars.0 + l.scalars.1]);
    }

    fn scalars(&self, s: &mut [f32]) {
        let b = &self.battle;
        let v = &self.shared.vocab;
        let r = b.reserve();
        let start = &self.shared.initial[self.loadout];
        let (percent, stars) = self.stars();
        let alive = b.troops.iter().filter(|t| t.alive).count();
        s[0] = b.tick as f32 / BATTLE_TICKS as f32;
        s[1] = percent as f32 / 100.0;
        s[2] = stars as f32 / 3.0;
        s[3] = self.shared.layouts[self.layout].town_hall.is_some_and(|t| !b.buildings[t].alive) as u8 as f32;
        s[4] = alive as f32 / self.shared.cfg.max_units as f32;
        s[5] = (BATTLE_TICKS - b.tick) as f32 / rules::secs_to_ticks(60) as f32;
        let mut at = BASE_SCALARS;
        let mut share = |s: &mut [f32], have: usize, had: usize| {
            s[at] = if had > 0 { have as f32 / had as f32 } else { 0.0 };
            s[at + 1] = (had > 0) as u8 as f32;
            at += 2;
        };
        let count = |m: Option<&std::collections::BTreeMap<String, usize>>, n: &str| m.and_then(|m| m.get(n).copied()).unwrap_or(0);
        for n in &v.troops {
            share(s, count(r.troops.as_ref(), n), count(start.troops.as_ref(), n));
        }
        for n in &v.spells {
            share(s, count(Some(&r.spells), n), count(Some(&start.spells), n));
        }
        for n in &v.cc_spells {
            share(s, count(Some(&r.cc_spells), n), count(Some(&start.cc_spells), n));
        }
        for h in 0..v.heroes.len() {
            let f = &mut s[at..at + HERO_SCALARS];
            at += HERO_SCALARS;
            let Some(slot) = self.slot(h) else { continue };
            let hs = &b.heroes()[slot];
            f[0] = 1.0;
            f[1] = r.heroes.get(slot).copied().unwrap_or(false) as u8 as f32;
            let unit = hs.unit.map(|i| &b.troops[i]);
            f[2] = unit.is_some_and(|t| t.alive) as u8 as f32;
            f[3] = unit.is_some_and(|t| !t.alive) as u8 as f32;
            f[4] = self.ability_ready(slot) as u8 as f32;
            f[5] = hs.unit.filter(|&i| b.troops[i].alive).map_or(0.0, |i| b.troops[i].hp as f32 / b.troop_max_hp(i).max(1) as f32);
            f[6] = hs.pet_unit.is_some_and(|p| b.troops[p].alive) as u8 as f32;
        }
        let sieges: Vec<&crate::battle::Troop> =
            b.ext_units().iter().map(|&i| &b.troops[i]).filter(|t| matches!(t.kind(), Some(UnitKind::Siege { .. }))).collect();
        s[at] = start.siege.is_some() as u8 as f32;
        s[at + 1] = r.siege.is_some() as u8 as f32;
        s[at + 2] = sieges.iter().any(|t| t.alive) as u8 as f32;
        s[at + 3] = sieges.iter().any(|t| matches!(t.kind(), Some(UnitKind::Siege { opened: true, .. }))) as u8 as f32;
        at += SIEGE_SCALARS;
        let had: usize = start.cc_troops.values().sum();
        s[at] = r.cc as u8 as f32;
        s[at + 1] = if had > 0 { r.cc_troops.values().sum::<usize>() as f32 / had as f32 } else { 0.0 };
    }
}

/// Settings for a VecEnv read from JSON (the C ABI's config).
#[derive(Clone, Debug, Deserialize)]
pub struct VecConfig {
    /// The export and a training-pool folder (see [`load_layouts`]).
    pub data: String,
    pub layouts: String,
    /// "train" or "all": a training pool holds training bases only.
    #[serde(default = "all")]
    pub split: String,
    /// Only these slugs, when given.
    #[serde(default)]
    pub slugs: Vec<String>,
    pub loadouts: Vec<Loadout>,
    #[serde(default = "one")]
    pub envs: usize,
    #[serde(default = "one")]
    pub threads: usize,
    #[serde(default)]
    pub seed: u64,
    #[serde(default)]
    pub env: EnvConfig,
}

fn all() -> String {
    "all".into()
}

fn one() -> usize {
    1
}

/// The bases of a training-pool folder (`coceval trainpool`, eval::write_trainpool), the only bases a trainer may load:
/// every base its index.json lists, each checked against its SHA-256. `split` must be "train" or "all" (a pool holds
/// training bases only); `slugs`, when given, keeps the files with those names. A layouts folder is refused: its train
/// split holds the eval suite's dev bases and near-copies of eval bases.
pub fn load_layouts(dir: &Path, split: &str, slugs: &[String]) -> Result<Vec<Layout>, String> {
    let index_path = dir.join("index.json");
    let bytes = std::fs::read(&index_path).map_err(|e| format!("{}: {e}", index_path.display()))?;
    let index: eval::PoolIndex = serde_json::from_slice(&bytes).ok().filter(|i: &eval::PoolIndex| i.format == eval::TRAINPOOL_FORMAT).ok_or_else(|| {
        format!("{} is not a training-pool folder: the env loads bases only from one (write it with coceval trainpool --suite SUITE.json --layouts ROOT --out DIR)", dir.display())
    })?;
    if split != "train" && split != "all" {
        return Err(format!("split '{split}': a training pool holds training bases only (\"train\" or \"all\")"));
    }
    let mut out = Vec::new();
    for b in &index.bases {
        let slug = Path::new(&b.path).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        if !slugs.is_empty() && !slugs.contains(&slug) {
            continue;
        }
        let path = dir.join(&b.path);
        let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        if eval::sha256(&bytes) != b.sha256 {
            return Err(format!("{}: SHA-256 differs from the pool's index", path.display()));
        }
        let mut l: Layout = serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", path.display()))?;
        if l.name.is_empty() {
            l.name = slug;
        }
        out.push(l);
    }
    if out.is_empty() {
        return Err(format!(
            "no bases in {}{}",
            dir.display(),
            if slugs.is_empty() { String::new() } else { format!(" named {}", slugs.join(", ")) }
        ));
    }
    Ok(out)
}

impl VecConfig {
    pub fn shared(&self) -> Result<Shared, String> {
        let data = Arc::new(GameData::load(Path::new(&self.data))?);
        let layouts = load_layouts(Path::new(&self.layouts), &self.split, &self.slugs)?;
        Shared::new(data, &layouts, self.loadouts.clone(), self.env.clone())
    }
}

#[derive(Clone)]
enum Job {
    Reset,
    Step(Arc<Vec<i32>>),
    Quit,
}

/// One environment and its results of the last job, read by the main thread after every worker reports back.
struct Slot {
    env: Env,
    obs: Vec<f32>,
    mask: Vec<u8>,
    reward: f32,
    done: u8,
    info: [f32; INFO_LEN],
}

/// The environments every worker draws from: each job hands them out one at a time through `next`, so a thread
/// whose environments step fast takes more of them instead of waiting on the slowest contiguous shard.
struct Pool {
    slots: Vec<Mutex<Slot>>,
    next: AtomicUsize,
}

struct Worker {
    jobs: Sender<Job>,
    ready: Receiver<Result<(), String>>,
    handle: Option<std::thread::JoinHandle<()>>,
}

/// Many environments stepped by worker threads that share them out (work stealing within each step). A finished
/// episode resets at once: its `done` is 1, its info holds the episode summary, and the observation returned is the
/// new episode's first. Results do not depend on the thread count: each environment steps on its own state.
pub struct VecEnv {
    shared: Arc<Shared>,
    pool: Arc<Pool>,
    workers: Vec<Worker>,
    pub envs: usize,
}

impl VecEnv {
    pub fn new(shared: Arc<Shared>, envs: usize, threads: usize, seed: u64) -> Self {
        let threads = threads.clamp(1, envs.max(1));
        let mut seeds = Rng::new(seed);
        let slots = (0..envs)
            .map(|_| {
                let env = Env::new(shared.clone(), seeds.next_u64());
                Mutex::new(Slot { env, obs: Vec::new(), mask: Vec::new(), reward: 0.0, done: 0, info: [0.0; INFO_LEN] })
            })
            .collect();
        let pool = Arc::new(Pool { slots, next: AtomicUsize::new(0) });
        let workers = (0..threads.min(envs))
            .map(|_| {
                let (jobs, job_rx) = channel::<Job>();
                let (ready_tx, ready) = channel();
                let pool = pool.clone();
                let handle = std::thread::spawn(move || worker_loop(pool, job_rx, ready_tx));
                Worker { jobs, ready, handle: Some(handle) }
            })
            .collect();
        VecEnv { shared, pool, workers, envs }
    }

    pub fn from_config(cfg: &VecConfig) -> Result<Self, String> {
        Ok(Self::new(Arc::new(cfg.shared()?), cfg.envs.max(1), cfg.threads, cfg.seed))
    }

    pub fn shared(&self) -> &Arc<Shared> {
        &self.shared
    }

    fn run(&mut self, job: Job) -> Result<(), String> {
        // The channel send orders this store before every worker's first fetch_add of the job.
        self.pool.next.store(0, Ordering::Relaxed);
        for w in &self.workers {
            w.jobs.send(job.clone()).map_err(|_| "worker thread is gone".to_string())?;
        }
        let mut result = Ok(());
        for w in &self.workers {
            let r = w.ready.recv().map_err(|_| "worker thread is gone".to_string()).and_then(|r| r);
            result = result.and(r);
        }
        result
    }

    /// Reset every environment (new random episodes) and write observations and masks.
    pub fn reset(&mut self, obs: &mut [f32], mask: &mut [u8]) -> Result<(), String> {
        self.run(Job::Reset)?;
        self.gather(obs, mask, None)
    }

    /// One step of every environment. `actions` holds ACTION_LEN integers per environment.
    #[allow(clippy::too_many_arguments)]
    pub fn step(
        &mut self,
        actions: &[i32],
        obs: &mut [f32],
        mask: &mut [u8],
        reward: &mut [f32],
        done: &mut [u8],
        info: &mut [f32],
    ) -> Result<(), String> {
        if actions.len() < self.envs * ACTION_LEN {
            return Err(format!("{} action integers for {} environments", actions.len(), self.envs));
        }
        self.run(Job::Step(Arc::new(actions[..self.envs * ACTION_LEN].to_vec())))?;
        self.gather(obs, mask, Some((reward, done, info)))
    }

    fn gather(&self, obs: &mut [f32], mask: &mut [u8], rest: Option<(&mut [f32], &mut [u8], &mut [f32])>) -> Result<(), String> {
        let (od, md) = (self.shared.layout.obs_dim, self.shared.layout.mask_dim);
        if obs.len() < self.envs * od || mask.len() < self.envs * md {
            return Err("observation or mask buffer too small".into());
        }
        let mut rest = rest;
        if let Some((r, d, i)) = &rest {
            if r.len() < self.envs || d.len() < self.envs || i.len() < self.envs * INFO_LEN {
                return Err("reward, done or info buffer too small".into());
            }
        }
        for (k, slot) in self.pool.slots.iter().enumerate() {
            let s = slot.lock().map_err(|_| "worker panicked".to_string())?;
            obs[k * od..(k + 1) * od].copy_from_slice(&s.obs);
            mask[k * md..(k + 1) * md].copy_from_slice(&s.mask);
            if let Some((r, d, i)) = rest.as_mut() {
                r[k] = s.reward;
                d[k] = s.done;
                i[k * INFO_LEN..(k + 1) * INFO_LEN].copy_from_slice(&s.info);
            }
        }
        Ok(())
    }
}

impl Drop for VecEnv {
    fn drop(&mut self) {
        for w in &self.workers {
            let _ = w.jobs.send(Job::Quit);
        }
        for w in &mut self.workers {
            if let Some(h) = w.handle.take() {
                let _ = h.join();
            }
        }
    }
}

/// A worker: for each job, take environments from the pool until none is left, then report.
fn worker_loop(pool: Arc<Pool>, jobs: Receiver<Job>, ready: Sender<Result<(), String>>) {
    while let Ok(job) = jobs.recv() {
        if matches!(job, Job::Quit) {
            return;
        }
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| loop {
            let k = pool.next.fetch_add(1, Ordering::Relaxed);
            let Some(slot) = pool.slots.get(k) else { break };
            let mut slot = slot.lock().unwrap_or_else(|p| p.into_inner());
            let s = &mut *slot;
            match &job {
                Job::Reset => s.env.reset(),
                Job::Step(actions) => {
                    let out = s.env.step(&actions[k * ACTION_LEN..(k + 1) * ACTION_LEN]);
                    s.reward = out.reward as f32;
                    s.done = out.done as u8;
                    s.info = out.info;
                    if out.done {
                        s.env.reset();
                    }
                }
                Job::Quit => {}
            }
            let layout = &s.env.shared.layout;
            s.obs.resize(layout.obs_dim, 0.0);
            s.mask.resize(layout.mask_dim, 0);
            s.env.observe(&mut s.obs);
            s.env.mask(&mut s.mask);
        }));
        let sent = match result {
            Ok(()) => ready.send(Ok(())),
            Err(_) => ready.send(Err("an environment panicked".into())),
        };
        if sent.is_err() {
            return;
        }
    }
}
