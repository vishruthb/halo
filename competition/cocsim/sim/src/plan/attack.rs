//! Search over the whole attack: what to bring (the camp troops, heroes, their equipment and pets, the Grand Warden's
//! mode, spells, a siege machine, Clan Castle troops and spells) and how to use it (troop drops, hero deploys and
//! ability timing, spell casts, the siege and Clan Castle deploys).
//!
//! A [`Space`] lists the choices for one base. Choices are categorical variables and timings and places are real
//! genes; a [`Candidate`] holds one value for each. [`Space::decode`] turns a candidate into a [`Plan`] (army plus
//! actions) and records which variables the plan used. The cross-entropy search ([`search_attack`]) samples
//! candidates from a [`Dist`], scores them, keeps the elites and refits: categorical probabilities toward the elites'
//! picks, mixed with a uniform floor so no option dies out, and Gaussians toward the elites' values. A variable an
//! elite did not use (a hero it left home, an empty spell slot) is left out of that variable's refit.
//!
//! The camp troops are searched ([`Troops::Open`]) unless a fixed army is given ([`Troops::Fixed`], the old mode, kept
//! for comparisons): CAMP_TROOP_KINDS kind slots, each a categorical over the camp troops of the menu
//! ([`super::menu`]; every slot but the first may stay empty), and a share gene per slot; the shares split the camp
//! housing and every kind fills its part ([`Space::decode`]). Everything else is open as well: the hero set (as many
//! heroes as the Hero Hall allows), each hero's equipment (a set of its legal pieces as large as its slots), pet (one,
//! never one another hero has; none only when the unlocked pets are fewer than the heroes) and mode, the spell slots
//! filling the spell housing (the first always holds a spell), the siege machine (none only when none is unlocked)
//! and the Clan Castle (its first troop kind and spell slot always filled). Every candidate decodes to an army that is
//! legal by construction under the export's rules: housing caps, super troop licences, one siege machine, hero slots,
//! equipment slots, one pet per hero; and complete wherever the export allows it.
//! Units come at the highest level the export keeps for its Town Hall (the plan names no level).
//!
//! The first populations hold templates ([`Space::templates`]): candidates completed from their own troops, with no
//! unit named anywhere. What can hit the troops decides the rest: strike spells on the buildings that threaten them
//! (air-only defenses for a flying army, multi-target and splash defenses for a ground one), heroes, pets and a siege
//! machine that move as the army does, ordered by their table strength. With open troops they screen every camp troop
//! of the menu as a one-kind army, on every side of the map.
//!
//! Spells are aimed at a scouted building (a categorical over the visible non-wall buildings) plus a small offset in
//! tiles; troops, heroes, the siege machine and the Clan Castle troops come down at an edge point relative to an
//! anchor gene they share, so a whole attack moves together when the anchor moves. Every point a decoded plan holds is
//! the centre of a half-tile deploy cell ([`super::cell_centre`]), where an SFT answer writes it, and its actions are
//! in time order, as an answer lists them, so the plan the search scores is the answer as written.

use super::menu::{self, TroopOption};
use super::{cell_centre, evaluate_on, split_counts, Army, DeployZone, Rng, MAX_DROP_TICK};
use crate::ability::EquipmentSpec;
use crate::army::{Action, ArmyCaps, HeroLoadout, HeroMode, Loadout, SpellSource, When};
use crate::battle::{Battle, Deploy, Plan};
use crate::data::{GameData, Section};
use crate::layout::{Layout, GRID};
use crate::rules::{ms_to_ticks, MS_PER_SECOND, TICK_MS, TILE};
use crate::spec::SpellSpec;
use serde::Serialize;
use std::collections::BTreeMap;

/// Ticks per second (62.5, exact in f64), for gene arithmetic.
const SEC: f64 = MS_PER_SECOND as f64 / TICK_MS as f64;
/// Latest hero deploy, siege deploy and Clan Castle deploy, ticks.
pub const MAX_HERO_TICK: f64 = 90.0 * SEC;
/// Latest spell cast, ticks.
pub const MAX_CAST_TICK: f64 = 160.0 * SEC;
/// Longest wait from a hero's deploy to its ability press (the "after deploy" trigger), ticks.
pub const MAX_ABILITY_DELAY: f64 = 120.0 * SEC;
/// An open-siege delay past this (ticks after the siege deploy) means "never open": the cargo comes out when the
/// machine is destroyed or reaches its target.
pub const OPEN_NEVER_AFTER: f64 = 60.0 * SEC;
/// How far (tiles) a spell may land from the centre of the building it is aimed at.
pub const MAX_SPELL_OFFSET: f64 = 4.0;
/// Most spell slots a space opens for camp or Clan Castle spells (an export without an army block is unlimited).
pub const MAX_SPELL_SLOTS: usize = 16;
/// Clan Castle troops are chosen as up to this many kinds: each fills what room it can, in order.
pub const CC_TROOP_KINDS: usize = 2;
/// Open camp troops are chosen as up to this many kinds (the first always holds one), splitting the camp housing by
/// their share genes.
pub const CAMP_TROOP_KINDS: usize = 4;
/// Weight of the templates' picks in the first categorical probabilities (the rest is uniform).
pub const TEMPLATE_PRIOR: f64 = 0.5;
/// Length of the walk round the map edge that DeployZone::point takes (one unit per side): the anchor's period.
pub const EDGE_PERIOD: f64 = 4.0;
/// Share of every population after the first made of mutants of the best candidate so far (local search around the
/// incumbent, which the cross-entropy samples alone rarely beat once a template leads).
pub const MUTANT_SHARE: f64 = 0.25;
/// A mutant moves each real variable by this many of its Gaussian's current sd (times a standard normal draw).
pub const MUTANT_STEP: f64 = 0.5;
/// A mutant redraws each categorical variable from its current distribution with this probability.
pub const MUTANT_REDRAW: f64 = 0.15;

/// How a hero's ability button is pressed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Trigger {
    /// A fixed delay after the hero's deploy.
    AfterDeploy,
    /// Once the hero's hit points fall below a percent.
    HpBelow,
    /// Once destruction reaches a percent.
    PercentAtLeast,
    /// Once the attacking units on the field fall below a percent of their summed hit points.
    ArmyHpBelow,
}

pub const TRIGGERS: [Trigger; 4] = [Trigger::AfterDeploy, Trigger::HpBelow, Trigger::PercentAtLeast, Trigger::ArmyHpBelow];

/// A categorical distribution over `p.len()` options.
#[derive(Clone, Debug, Serialize)]
pub struct Categorical {
    pub p: Vec<f64>,
}

impl Categorical {
    pub fn uniform(n: usize) -> Self {
        Categorical { p: vec![1.0 / n.max(1) as f64; n.max(1)] }
    }

    pub fn sample(&self, rng: &mut Rng) -> usize {
        let mut u = rng.uniform();
        for (k, &p) in self.p.iter().enumerate() {
            if u < p {
                return k;
            }
            u -= p;
        }
        self.p.len() - 1
    }

    /// Move toward the frequencies of `picks`: p = keep * p + (1 - keep) * freq, then mix with the uniform
    /// distribution, p = (1 - floor) * p + floor / n, so every option keeps at least floor / n. Without picks the
    /// distribution stays as it is.
    pub fn refit(&mut self, picks: &[usize], keep: f64, floor: f64) {
        if picks.is_empty() {
            return;
        }
        let n = self.p.len() as f64;
        let mut freq = vec![0.0; self.p.len()];
        for &k in picks {
            freq[k] += 1.0 / picks.len() as f64;
        }
        for (p, f) in self.p.iter_mut().zip(freq) {
            *p = (1.0 - floor) * (keep * *p + (1.0 - keep) * f) + floor / n;
        }
    }

    /// The most likely option (the lowest index on a tie).
    pub fn mode(&self) -> usize {
        (0..self.p.len()).fold(0, |best, k| if self.p[k] > self.p[best] { k } else { best })
    }
}

/// A real gene's search distribution, sampled within [lo, hi].
#[derive(Clone, Debug, Serialize)]
pub struct Gaussian {
    pub name: String,
    pub mean: f64,
    pub sd: f64,
    pub min_sd: f64,
    pub lo: f64,
    pub hi: f64,
    /// 0 for a gene on a line; otherwise the gene lives on a circle this long (the anchor, EDGE_PERIOD), and refits
    /// average round the circle.
    pub period: f64,
}

impl Gaussian {
    fn new(name: impl Into<String>, mean: f64, sd: f64, min_sd: f64, lo: f64, hi: f64) -> Self {
        Gaussian { name: name.into(), mean, sd, min_sd, lo, hi, period: 0.0 }
    }

    pub fn sample(&self, rng: &mut Rng) -> f64 {
        (self.mean + self.sd * rng.normal()).clamp(self.lo, self.hi)
    }

    /// `v` moved by whole periods to lie nearest `centre` (unchanged on a line).
    fn nearest(&self, v: f64, centre: f64) -> f64 {
        if self.period > 0.0 {
            v - self.period * ((v - centre) / self.period).round()
        } else {
            v
        }
    }

    /// mean = keep * mean + (1 - keep) * the values' mean; sd likewise toward their spread, at least min_sd.
    /// On a circle the values are first moved by whole periods to lie nearest their circular mean (the old mean when
    /// they have none, being spread evenly round), and the old mean to lie nearest theirs, so that elites either side
    /// of the point where the circle wraps average to that point and not to the far side. Without values the gene
    /// stays as it is.
    pub fn refit(&mut self, values: &[f64], keep: f64) {
        if values.is_empty() {
            return;
        }
        let n = values.len() as f64;
        let centre = if self.period > 0.0 {
            let turn = std::f64::consts::TAU / self.period;
            let (sin, cos) = values.iter().fold((0.0, 0.0), |(s, c), v| (s + (v * turn).sin(), c + (v * turn).cos()));
            if sin.hypot(cos) > 1e-9 * n {
                sin.atan2(cos) / turn
            } else {
                self.mean
            }
        } else {
            0.0
        };
        let m = values.iter().map(|&x| self.nearest(x, centre)).sum::<f64>() / n;
        let v = values.iter().map(|&x| (self.nearest(x, centre) - m).powi(2)).sum::<f64>() / n;
        self.mean = keep * self.nearest(self.mean, m) + (1.0 - keep) * m;
        self.sd = (keep * self.sd + (1.0 - keep) * v.sqrt()).max(self.min_sd);
    }
}

/// One value per categorical variable and per real gene of a space.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Candidate {
    pub cats: Vec<usize>,
    pub reals: Vec<f64>,
}

/// A decoded candidate: its plan, and the variables the plan used (None: not used). A categorical value may differ
/// from the candidate's when the pick could not be honoured (a spell that no longer fits, a pet already taken): it is
/// what the plan did, and that is what the refit learns from.
#[derive(Clone, Debug, Serialize)]
pub struct Decoded {
    pub plan: Plan,
    pub cats: Vec<Option<usize>>,
    pub reals: Vec<Option<f64>>,
}

/// The search distribution over a space.
#[derive(Clone, Debug, Serialize)]
pub struct Dist {
    pub cats: Vec<Categorical>,
    pub reals: Vec<Gaussian>,
}

impl Dist {
    pub fn sample(&self, rng: &mut Rng) -> Candidate {
        let cats = self.cats.iter().map(|c| c.sample(rng)).collect();
        let reals = self.reals.iter().map(|g| g.sample(rng)).collect();
        Candidate { cats, reals }
    }

    /// A candidate near `c`: each real moved by MUTANT_STEP of its sd (kept in range), each categorical redrawn with
    /// probability MUTANT_REDRAW.
    pub fn mutate(&self, c: &Candidate, rng: &mut Rng) -> Candidate {
        let cats = self.cats.iter().zip(&c.cats).map(|(d, &v)| if rng.uniform() < MUTANT_REDRAW { d.sample(rng) } else { v }).collect();
        let reals = self.reals.iter().zip(&c.reals).map(|(g, &v)| (v + MUTANT_STEP * g.sd * rng.normal()).clamp(g.lo, g.hi)).collect();
        Candidate { cats, reals }
    }

    /// Refit every variable on the elites that used it.
    pub fn refit(&mut self, elites: &[&Decoded], keep: f64, floor: f64) {
        for (k, c) in self.cats.iter_mut().enumerate() {
            let picks: Vec<usize> = elites.iter().filter_map(|d| d.cats[k]).collect();
            c.refit(&picks, keep, floor);
        }
        for (k, g) in self.reals.iter_mut().enumerate() {
            let values: Vec<f64> = elites.iter().filter_map(|d| d.reals[k]).collect();
            g.refit(&values, keep);
        }
    }

    /// Start the categorical probabilities from the templates' picks: TEMPLATE_PRIOR of their frequencies, the rest
    /// uniform, then the floor.
    pub fn prior(&mut self, templates: &[&Decoded], floor: f64) {
        for (k, c) in self.cats.iter_mut().enumerate() {
            let picks: Vec<usize> = templates.iter().filter_map(|d| d.cats[k]).collect();
            if !picks.is_empty() {
                *c = Categorical::uniform(c.p.len());
                c.refit(&picks, 1.0 - TEMPLATE_PRIOR, floor);
            }
        }
    }

    /// The candidate made of every variable's most likely value: categorical modes and Gaussian means.
    pub fn mode(&self) -> Candidate {
        Candidate { cats: self.cats.iter().map(Categorical::mode).collect(), reals: self.reals.iter().map(|g| g.mean).collect() }
    }
}

/// A hero the search may bring, with what it may carry.
#[derive(Clone, Debug, Serialize)]
pub struct HeroOptions {
    pub name: String,
    /// Equipment sets it may carry: every combination of its ItemSlotCount legal pieces (fewer if it has fewer).
    pub equipment: Vec<Vec<String>>,
    pub pets: Vec<Option<String>>,
    pub modes: Vec<Option<HeroMode>>,
    /// Flies (IsFlying), or has an air mode (HasAltMode with AltModeFlying).
    pub flies: bool,
    /// Walks (not IsFlying), or has another mode (HasAltMode).
    pub walks: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct SpellOption {
    pub name: String,
    pub housing: i64,
    #[serde(skip)]
    pub spec: SpellSpec,
}

/// A scouted building a spell may be aimed at.
#[derive(Clone, Debug, Serialize)]
pub struct Target {
    pub name: String,
    /// Centre, tiles.
    pub x: f64,
    pub y: f64,
    /// Hit points, hundredths.
    pub hp: i64,
    /// Its weapon reaches flying units, ground units; damage per second (hundredths) of its weapon.
    pub air: bool,
    pub ground: bool,
    pub dps: i64,
    /// Its weapon hits several units at once: more than one target, or splash damage.
    pub multi: bool,
}

impl Target {
    /// Hits only flying units with a damaging weapon (an Air Defense).
    pub fn anti_air(&self) -> bool {
        self.air && !self.ground && self.dps > 0
    }
}

/// Where an army moves, which decides what can hit it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Medium {
    Air,
    Ground,
}

impl Medium {
    fn label(self) -> &'static str {
        match self {
            Medium::Air => "air",
            Medium::Ground => "ground",
        }
    }
}

/// The camp troops of a space.
#[derive(Clone, Debug, PartialEq)]
pub enum Troops {
    /// Searched: CAMP_TROOP_KINDS kind slots over the menu's camp troops, filling the camp housing by share genes.
    Open,
    /// This army, as given: only where and when its troops come down is searched (the old mode, for comparisons).
    Fixed(Army),
}

impl From<Army> for Troops {
    fn from(army: Army) -> Self {
        Troops::Fixed(army)
    }
}

/// Which loadout the search works with.
#[derive(Clone, Debug)]
pub enum LoadoutChoice {
    /// Search the loadout: heroes, equipment, pets, modes, spells, siege, Clan Castle troops and spells.
    Search,
    /// Use this loadout; only how it is used is searched.
    Fixed(Loadout),
}

#[derive(Clone, Debug, Default)]
struct HeroVars {
    equipment: usize,
    pet: usize,
    mode: usize,
    trigger: usize,
    edge: usize,
    tick: usize,
    delay: usize,
    hp: usize,
    percent: usize,
    army_hp: usize,
}

#[derive(Clone, Debug, Default)]
struct SpellVars {
    kind: usize,
    target: usize,
    tick: usize,
    dx: usize,
    dy: usize,
}

/// Indices of a space's variables in a candidate.
#[derive(Clone, Debug, Default)]
struct Vars {
    hero_set: usize,
    heroes: Vec<HeroVars>,
    spells: Vec<SpellVars>,
    cc_spells: Vec<SpellVars>,
    siege: usize,
    siege_edge: usize,
    siege_tick: usize,
    siege_open: usize,
    cc_troops: Vec<usize>,
    cc_edge: usize,
    cc_tick: usize,
    anchor: usize,
    /// Per (troop j, group g) at j * groups + g: edge offset, tick, share. A troop j is a fixed army's j-th type, or
    /// with open troops the j-th kind slot.
    troops: Vec<[usize; 3]>,
    /// With open troops, per kind slot: its kind (categorical) and its share of the camp housing (gene).
    troop_kinds: Vec<usize>,
    troop_shares: Vec<usize>,
}

/// Everything the search may choose for one base.
pub struct Space {
    /// A fixed army's troops (empty with open troops).
    pub troops: Army,
    /// The camp troops open troops choose from (empty with a fixed army).
    pub troop_menu: Vec<TroopOption>,
    /// Per camp troop kind slot, its options: indices into `troop_menu` (None: leave the slot empty; the first slot
    /// always holds a kind).
    pub troop_slots: Vec<Vec<Option<usize>>>,
    pub camp_housing: i64,
    /// Super troop types an army may hold (MAX_ACTIVE_SUPER_LICENCES).
    pub super_troops: usize,
    pub groups: usize,
    pub heroes: Vec<HeroOptions>,
    /// Options of the hero-set variable: indices into `heroes`.
    pub hero_sets: Vec<Vec<usize>>,
    pub spells: Vec<SpellOption>,
    /// Per camp spell slot, its options (None: leave the slot empty).
    pub spell_slots: Vec<Vec<Option<usize>>>,
    pub spell_housing: i64,
    pub cc_spell_slots: Vec<Vec<Option<usize>>>,
    pub cc_spell_housing: i64,
    pub sieges: Vec<Option<String>>,
    /// Per Clan Castle troop kind, its options (name, housing); unused when `cc_fixed` is set.
    pub cc_troop_slots: Vec<Vec<Option<(String, i64)>>>,
    pub cc_fixed: Option<BTreeMap<String, usize>>,
    pub cc_troop_housing: i64,
    pub targets: Vec<Target>,
    pub zone: DeployZone,
    /// Centre of the Town Hall in tiles (the map centre without one).
    pub town_hall: (f64, f64),
    /// Problems with a fixed loadout, as Loadout::check reports them.
    pub problems: Vec<String>,
    vars: Vars,
    cat_sizes: Vec<usize>,
    cat_names: Vec<String>,
    genes: Vec<Gaussian>,
}

/// Index of the first `None` option, if the list has one.
fn none_index<T>(options: &[Option<T>]) -> Option<usize> {
    options.iter().position(Option::is_none)
}

/// Every k-combination of 0..n in lexicographic order.
pub fn combinations(n: usize, k: usize) -> Vec<Vec<usize>> {
    let mut out = Vec::new();
    let mut pick: Vec<usize> = (0..k).collect();
    if k > n {
        return out;
    }
    loop {
        out.push(pick.clone());
        let Some(i) = (0..k).rev().find(|&i| pick[i] != i + n - k) else { return out };
        pick[i] += 1;
        for j in i + 1..k {
            pick[j] = pick[j - 1] + 1;
        }
    }
}

fn troop_row_flies(data: &GameData, name: &str) -> bool {
    data.unit(name, None).is_some_and(|r| r.flag("IsFlying"))
}

impl Space {
    /// The choices for attacking `scout` (the base as scouted) with `troops` (open, or a fixed army) split in
    /// `groups` drops per type or kind slot. A fixed loadout that lists troops fixes them whatever `troops` says.
    pub fn new(data: &GameData, scout: &Layout, troops: impl Into<Troops>, groups: usize, loadout: &LoadoutChoice) -> Result<Space, String> {
        let troops = troops.into();
        let caps = ArmyCaps::from_data(data);
        let battle = Battle::new(data, scout)?;
        let mut targets: Vec<Target> = battle
            .buildings
            .iter()
            .filter(|b| !b.spec.is_wall())
            .map(|b| {
                let (air, ground, dps, multi) = b.spec.weapon.as_ref().map_or((false, false, 0, false), |w| {
                    let dps = w.damage * w.burst.max(1) * w.targets.max(1) as i64 * MS_PER_SECOND / (w.interval.max(1) * TICK_MS);
                    (w.air, w.ground, dps, w.targets > 1 || w.splash > 0)
                });
                let (x, y) = (b.center.x as f64 / TILE as f64, b.center.y as f64 / TILE as f64);
                Target { name: b.spec.name.clone(), x, y, hp: b.hp, air, ground, dps, multi }
            })
            .collect();
        let mid = GRID as f64 / 2.0;
        if targets.is_empty() {
            targets.push(Target { name: "map centre".into(), x: mid, y: mid, hp: 0, air: false, ground: false, dps: 0, multi: false });
        }
        let town_hall = battle
            .buildings
            .iter()
            .find(|b| b.spec.class == "Town Hall")
            .map_or((mid, mid), |b| (b.center.x as f64 / TILE as f64, b.center.y as f64 / TILE as f64));
        let attack_spells: Vec<SpellOption> = menu::attack_spells(data)
            .into_iter()
            .filter_map(|name| {
                let row = data.attack_spell_row(&name)?;
                let mut spec = SpellSpec::from_row(row);
                spec.name = name.clone();
                Some(SpellOption { housing: row.int("HousingSpace").max(1), name, spec })
            })
            .collect();
        let mut space = Space {
            troops: match &troops {
                Troops::Fixed(army) => army.clone(),
                Troops::Open => Vec::new(),
            },
            troop_menu: Vec::new(),
            troop_slots: Vec::new(),
            camp_housing: caps.camp_housing,
            super_troops: caps.super_troops,
            groups: groups.max(1),
            heroes: Vec::new(),
            hero_sets: Vec::new(),
            spells: attack_spells,
            spell_slots: Vec::new(),
            spell_housing: caps.spell_housing,
            cc_spell_slots: Vec::new(),
            cc_spell_housing: caps.cc_spell_housing,
            sieges: vec![None],
            cc_troop_slots: Vec::new(),
            cc_fixed: None,
            cc_troop_housing: caps.cc_troop_housing,
            targets,
            zone: DeployZone::new(data, scout).centred(),
            town_hall,
            problems: Vec::new(),
            vars: Vars::default(),
            cat_sizes: Vec::new(),
            cat_names: Vec::new(),
            genes: Vec::new(),
        };
        match loadout {
            LoadoutChoice::Search => space.open_search(data, &caps),
            LoadoutChoice::Fixed(l) => space.open_fixed(data, l)?,
        }
        // A fixed loadout's own troops win; otherwise open troops get their kind slots.
        if troops == Troops::Open && space.troops.is_empty() {
            space.open_troops(data, &caps)?;
        }
        space.build_vars();
        Ok(space)
    }

    /// Kind slots over the menu's camp troops. Kinds fill the camp housing, so they need the export to state it.
    fn open_troops(&mut self, data: &GameData, caps: &ArmyCaps) -> Result<(), String> {
        if data.army(&["camp_housing"]).is_none() {
            return Err("open troops need the export's camp_housing (its army block); give a fixed army instead".into());
        }
        self.troop_menu = menu::camp_troops(data, caps);
        if self.troop_menu.is_empty() {
            return Err("the export trains no camp troop at this Town Hall".into());
        }
        let kinds: Vec<Option<usize>> = (0..self.troop_menu.len()).map(Some).collect();
        let optional: Vec<Option<usize>> = std::iter::once(None).chain(kinds.iter().copied()).collect();
        self.troop_slots = (0..CAMP_TROOP_KINDS).map(|k| if k == 0 { kinds.clone() } else { optional.clone() }).collect();
        Ok(())
    }

    /// The troops are searched (kind slots), not given.
    pub fn open_troops_searched(&self) -> bool {
        !self.troop_slots.is_empty()
    }

    fn hero_flies(data: &GameData, name: &str) -> bool {
        data.row(Section::Heroes, name, None).is_ok_and(|r| r.flag("IsFlying") || (r.flag("HasAltMode") && r.flag("AltModeFlying")))
    }

    fn hero_walks(data: &GameData, name: &str) -> bool {
        data.row(Section::Heroes, name, None).is_ok_and(|r| !r.flag("IsFlying") || r.flag("HasAltMode"))
    }

    /// The open loadout. It comes out complete wherever the export allows: a full hero set, each hero with a full
    /// equipment set and its own pet (no "none" option while the unlocked pets cover the set), a siege machine (no
    /// "none" while one is unlocked), at least one Clan Castle troop kind and one spell in the first camp and Clan
    /// Castle spell slots.
    fn open_search(&mut self, data: &GameData, caps: &ArmyCaps) {
        let pets: Vec<Option<String>> = data
            .names(Section::Pets)
            .into_iter()
            .filter(|p| menu::unlocked(data, Section::Pets, p, "LaboratoryLevel", "Pet House"))
            .filter(|p| !data.pet(p, None).is_some_and(|r| r.flag("IsSecondaryTroop")))
            .map(Some)
            .collect();
        let equipment = data.names(Section::Equipment);
        for name in data.names(Section::Heroes) {
            if !menu::unlocked(data, Section::Heroes, &name, "RequiredHeroTavernLevel", "Hero Hall") {
                continue;
            }
            let row = data.row(Section::Heroes, &name, None).ok();
            let slots = row.map(|r| r.int("ItemSlotCount")).filter(|&n| n > 0).map_or(crate::rules::DEFAULT_EQUIPMENT_SLOTS, |n| n as usize);
            let legal: Vec<String> = equipment
                .iter()
                .filter(|e| menu::unlocked(data, Section::Equipment, e, "RequiredBlacksmithLevel", "Blacksmith"))
                .filter(|e| {
                    data.equipment(e, None).is_some_and(|r| {
                        let spec = EquipmentSpec::from_row(e, r);
                        spec.allows(&name) && !spec.deprecated
                    })
                })
                .cloned()
                .collect();
            let sets: Vec<Vec<String>> =
                combinations(legal.len(), slots.min(legal.len())).into_iter().map(|c| c.into_iter().map(|k| legal[k].clone()).collect()).collect();
            let modes = if row.is_some_and(|r| r.flag("HasAltMode")) { vec![Some(HeroMode::Ground), Some(HeroMode::Air)] } else { vec![None] };
            let (flies, walks) = (Self::hero_flies(data, &name), Self::hero_walks(data, &name));
            self.heroes.push(HeroOptions { flies, walks, name, equipment: sets, pets: pets.clone(), modes });
        }
        let set_size = caps.hero_slots.min(self.heroes.len());
        self.hero_sets = combinations(self.heroes.len(), set_size);
        // Too few pets for a full set: a hero may go without.
        if pets.len() < set_size {
            for h in &mut self.heroes {
                h.pets.insert(0, None);
            }
        }
        // The first slot always holds a spell (every spell offered fits the empty housing); the others may stay empty.
        let slots = |housing: i64, spells: &[SpellOption]| -> Vec<Vec<Option<usize>>> {
            let fits: Vec<Option<usize>> = (0..spells.len()).filter(|&s| spells[s].housing <= housing).map(Some).collect();
            let Some(least) = fits.iter().flatten().map(|&s| spells[s].housing).min() else { return Vec::new() };
            let n = ((housing / least.max(1)) as usize).min(MAX_SPELL_SLOTS);
            (0..n).map(|j| if j == 0 { fits.clone() } else { std::iter::once(None).chain(fits.iter().copied()).collect() }).collect()
        };
        self.spell_slots = slots(caps.spell_housing, &self.spells);
        self.cc_spell_slots = slots(caps.cc_spell_housing, &self.spells);
        let machines = menu::siege_machines(data);
        if !machines.is_empty() {
            self.sieges = machines.into_iter().map(Some).collect();
        }
        let cc: Vec<Option<(String, i64)>> = menu::castle_troops(data, caps.cc_troop_housing).into_iter().map(Some).collect();
        // Kinds fill what room the Clan Castle has, so they are offered only when the export states that room (an
        // export without an army block reads as unlimited housing: every kind would fill it with ~10^17 units). The
        // first kind slot always holds a kind.
        if !cc.is_empty() && data.army(&["clan_castle", "troops"]).is_some() {
            let optional: Vec<Option<(String, i64)>> = std::iter::once(None).chain(cc.iter().cloned()).collect();
            self.cc_troop_slots = (0..CC_TROOP_KINDS).map(|k| if k == 0 { cc.clone() } else { optional.clone() }).collect();
        }
    }

    fn open_fixed(&mut self, data: &GameData, loadout: &Loadout) -> Result<(), String> {
        let (legal, problems) = loadout.check(data);
        self.problems = problems;
        for h in &legal.heroes {
            self.heroes.push(HeroOptions {
                name: h.name.clone(),
                equipment: vec![h.equipment.clone()],
                pets: vec![h.pet.clone()],
                modes: vec![h.mode],
                flies: Self::hero_flies(data, &h.name),
                walks: Self::hero_walks(data, &h.name),
            });
        }
        self.hero_sets = vec![(0..self.heroes.len()).collect()];
        let expand = |spells: &BTreeMap<String, usize>, options: &[SpellOption]| -> Result<Vec<Vec<Option<usize>>>, String> {
            let mut slots = Vec::new();
            for (name, &n) in spells {
                let s = options.iter().position(|o| &o.name == name).ok_or(format!("spell {name} is not an attack spell of the export"))?;
                slots.extend(std::iter::repeat_n(vec![Some(s)], n));
            }
            Ok(slots)
        };
        self.spell_slots = expand(&legal.spells, &self.spells)?;
        self.cc_spell_slots = expand(&legal.cc_spells, &self.spells)?;
        self.spell_housing = self.spell_slots.iter().map(|o| self.spells[o[0].unwrap()].housing).sum();
        self.cc_spell_housing = self.cc_spell_slots.iter().map(|o| self.spells[o[0].unwrap()].housing).sum();
        self.sieges = vec![legal.siege.clone()];
        self.cc_fixed = Some(legal.cc_troops.clone());
        if !legal.troops.is_empty() {
            self.troops = legal.troops.iter().map(|(n, c)| (n.clone(), *c)).collect();
        }
        Ok(())
    }

    fn cat(&mut self, name: String, n: usize) -> usize {
        self.cat_sizes.push(n.max(1));
        self.cat_names.push(name);
        self.cat_sizes.len() - 1
    }

    fn real(&mut self, g: Gaussian) -> usize {
        self.genes.push(g);
        self.genes.len() - 1
    }

    fn build_vars(&mut self) {
        let anchor = Gaussian { period: EDGE_PERIOD, ..Gaussian::new("anchor edge", 2.0, 2.0, 0.02, f64::NEG_INFINITY, f64::INFINITY) };
        let mut v = Vars { anchor: self.real(anchor), ..Vars::default() };
        let units: Vec<String> = if self.open_troops_searched() {
            (0..self.troop_slots.len()).map(|k| format!("troop slot {k}")).collect()
        } else {
            self.troops.iter().map(|(t, _)| t.clone()).collect()
        };
        for troop in units {
            for g in 0..self.groups {
                let spread = (g as f64 - (self.groups - 1) as f64 / 2.0) * 0.15;
                v.troops.push([
                    self.real(Gaussian::new(format!("{troop} group {g} edge offset"), spread, 0.3, 0.02, -2.0, 2.0)),
                    self.real(Gaussian::new(format!("{troop} group {g} tick"), 0.0, MAX_DROP_TICK / 4.0, 10.0, 0.0, MAX_DROP_TICK)),
                    self.real(Gaussian::new(format!("{troop} group {g} share"), 0.0, 1.0, 0.02, -20.0, 20.0)),
                ]);
            }
        }
        v.hero_set = self.cat("hero set".into(), self.hero_sets.len());
        for h in self.heroes.clone() {
            let n = &h.name;
            v.heroes.push(HeroVars {
                equipment: self.cat(format!("{n} equipment"), h.equipment.len()),
                pet: self.cat(format!("{n} pet"), h.pets.len()),
                mode: self.cat(format!("{n} mode"), h.modes.len()),
                trigger: self.cat(format!("{n} ability trigger"), TRIGGERS.len()),
                edge: self.real(Gaussian::new(format!("{n} edge offset"), 0.0, 0.3, 0.02, -2.0, 2.0)),
                tick: self.real(Gaussian::new(format!("{n} deploy tick"), 5.0 * SEC, 5.0 * SEC, 10.0, 0.0, MAX_HERO_TICK)),
                delay: self.real(Gaussian::new(format!("{n} ability delay"), 15.0 * SEC, 10.0 * SEC, 10.0, 0.0, MAX_ABILITY_DELAY)),
                hp: self.real(Gaussian::new(format!("{n} ability at hp below %"), 50.0, 20.0, 2.0, 5.0, 95.0)),
                percent: self.real(Gaussian::new(format!("{n} ability at destruction %"), 40.0, 20.0, 2.0, 1.0, 99.0)),
                army_hp: self.real(Gaussian::new(format!("{n} ability at army hp below %"), 75.0, 12.0, 2.0, 10.0, 99.0)),
            });
        }
        let spell_vars = |space: &mut Space, slots: usize, what: &str| -> Vec<SpellVars> {
            (0..slots)
                .map(|j| {
                    let n = if what == "spell" { space.spell_slots[j].len() } else { space.cc_spell_slots[j].len() };
                    let targets = space.targets.len();
                    SpellVars {
                        kind: space.cat(format!("{what} slot {j}"), n),
                        target: space.cat(format!("{what} slot {j} target"), targets),
                        tick: space.real(Gaussian::new(format!("{what} slot {j} tick"), 20.0 * SEC, 15.0 * SEC, 10.0, 0.0, MAX_CAST_TICK)),
                        dx: space.real(Gaussian::new(format!("{what} slot {j} dx"), 0.0, 1.0, 0.1, -MAX_SPELL_OFFSET, MAX_SPELL_OFFSET)),
                        dy: space.real(Gaussian::new(format!("{what} slot {j} dy"), 0.0, 1.0, 0.1, -MAX_SPELL_OFFSET, MAX_SPELL_OFFSET)),
                    }
                })
                .collect()
        };
        v.spells = spell_vars(self, self.spell_slots.len(), "spell");
        v.cc_spells = spell_vars(self, self.cc_spell_slots.len(), "clan castle spell");
        v.siege = self.cat("siege".into(), self.sieges.len());
        v.siege_edge = self.real(Gaussian::new("siege edge offset", 0.0, 0.3, 0.02, -2.0, 2.0));
        v.siege_tick = self.real(Gaussian::new("siege tick", 10.0 * SEC, 8.0 * SEC, 10.0, 0.0, MAX_HERO_TICK));
        v.siege_open = self.real(Gaussian::new("siege open delay", 20.0 * SEC, 15.0 * SEC, 10.0, 0.0, OPEN_NEVER_AFTER + 30.0 * SEC));
        v.cc_troops = (0..self.cc_troop_slots.len()).map(|k| self.cat(format!("clan castle troop kind {k}"), self.cc_troop_slots[k].len())).collect();
        v.cc_edge = self.real(Gaussian::new("clan castle edge offset", 0.0, 0.3, 0.02, -2.0, 2.0));
        v.cc_tick = self.real(Gaussian::new("clan castle tick", 15.0 * SEC, 10.0 * SEC, 10.0, 0.0, MAX_HERO_TICK));
        // Last, so a fixed army's variables keep the places they had before troops could be searched.
        for k in 0..self.troop_slots.len() {
            v.troop_kinds.push(self.cat(format!("troop slot {k} kind"), self.troop_slots[k].len()));
            v.troop_shares.push(self.real(Gaussian::new(format!("troop slot {k} share"), 0.0, 1.0, 0.02, -20.0, 20.0)));
        }
        self.vars = v;
    }

    /// The initial search distribution: uniform categoricals, the genes' starting means and spreads.
    pub fn dist(&self) -> Dist {
        Dist { cats: self.cat_sizes.iter().map(|&n| Categorical::uniform(n)).collect(), reals: self.genes.clone() }
    }

    /// Names of the categorical variables, in candidate order.
    pub fn cat_names(&self) -> &[String] {
        &self.cat_names
    }

    /// A human label for option `k` of categorical variable `var`.
    pub fn option_label(&self, var: usize, k: usize) -> String {
        let v = &self.vars;
        let show = |o: &Option<String>| o.clone().unwrap_or_else(|| "none".into());
        if var == v.hero_set {
            return self.hero_sets[k].iter().map(|&h| self.heroes[h].name.clone()).collect::<Vec<_>>().join(" + ");
        }
        for (h, hv) in v.heroes.iter().enumerate() {
            let o = &self.heroes[h];
            if var == hv.equipment {
                return o.equipment[k].join(" + ");
            } else if var == hv.pet {
                return show(&o.pets[k]);
            } else if var == hv.mode {
                return o.modes[k].map_or("default".into(), |m| format!("{m:?}").to_lowercase());
            } else if var == hv.trigger {
                return format!("{:?}", TRIGGERS[k]);
            }
        }
        for (slots, vars) in [(&self.spell_slots, &v.spells), (&self.cc_spell_slots, &v.cc_spells)] {
            for (j, sv) in vars.iter().enumerate() {
                if var == sv.kind {
                    return slots[j][k].map_or("none".into(), |s| self.spells[s].name.clone());
                } else if var == sv.target {
                    let t = &self.targets[k];
                    return format!("{} at ({:.1}, {:.1})", t.name, t.x, t.y);
                }
            }
        }
        if var == v.siege {
            return show(&self.sieges[k]);
        }
        if let Some(slot) = v.cc_troops.iter().position(|&c| c == var) {
            return self.cc_troop_slots[slot][k].as_ref().map_or("none".into(), |(n, _)| n.clone());
        }
        if let Some(slot) = v.troop_kinds.iter().position(|&c| c == var) {
            return self.troop_slots[slot][k].map_or("none".into(), |t| self.troop_menu[t].name.clone());
        }
        k.to_string()
    }

    /// The plan a candidate stands for, and the variables it used.
    pub fn decode(&self, c: &Candidate) -> Decoded {
        let mut d = Use { c, cats: vec![None; c.cats.len()], reals: vec![None; c.reals.len()] };
        let v = &self.vars;
        let mut actions = Vec::new();
        let anchor = d.real(v.anchor);
        // (troop, count, gene row): a fixed army's types, or what the kind slots make of the camp housing.
        let units: Vec<(String, usize, usize)> = if self.open_troops_searched() {
            self.compose(&mut d)
        } else {
            self.troops.iter().enumerate().map(|(j, (t, n))| (t.clone(), *n, j)).collect()
        };
        for (troop, total, j) in units.iter().map(|(t, n, j)| (t, *n, *j)) {
            let genes = &v.troops[j * self.groups..(j + 1) * self.groups];
            let counts = split_counts(total, &genes.iter().map(|g| d.real(g[2])).collect::<Vec<_>>());
            for (g, &count) in counts.iter().enumerate() {
                if count == 0 {
                    continue;
                }
                let (x, y) = self.zone.point(anchor + d.real(genes[g][0]));
                let tick = d.real(genes[g][1]).round() as i64;
                actions.push(Action::Deploy(Deploy { tick, troop: troop.clone(), level: None, count, x, y }));
            }
        }
        let mut heroes = Vec::new();
        let mut pets_taken: Vec<String> = Vec::new();
        for &h in &self.hero_sets[d.cat(v.hero_set)] {
            let (o, hv) = (&self.heroes[h], &v.heroes[h]);
            let equipment = o.equipment.get(d.cat(hv.equipment)).cloned().unwrap_or_default();
            // A pet another hero has already taken gives way to the next free one in the hero's options (round the
            // list), or to none when none is free.
            let picked = d.cat(hv.pet);
            let k = match &o.pets[picked] {
                None => Some(picked),
                Some(_) => (0..o.pets.len())
                    .map(|i| (picked + i) % o.pets.len())
                    .find(|&k| o.pets[k].as_ref().is_some_and(|p| !pets_taken.contains(p)))
                    .or_else(|| none_index(&o.pets)),
            };
            if k != Some(picked) {
                d.set_cat(hv.pet, k);
            }
            let pet = k.and_then(|k| o.pets[k].clone());
            if let Some(p) = &pet {
                pets_taken.push(p.clone());
            }
            let mode = o.modes[d.cat(hv.mode)];
            heroes.push(HeroLoadout { name: o.name.clone(), level: None, equipment, pet, mode, ..HeroLoadout::default() });
            let (x, y) = self.zone.point(anchor + d.real(hv.edge));
            let tick = d.real(hv.tick).round() as i64;
            actions.push(Action::DeployHero { tick, hero: o.name.clone(), x, y });
            let hero = o.name.clone();
            actions.push(match TRIGGERS[d.cat(hv.trigger)] {
                Trigger::AfterDeploy => Action::Ability { hero, tick: Some(tick + d.real(hv.delay).round() as i64), when: None },
                Trigger::HpBelow => Action::Ability { hero, tick: Some(tick), when: Some(When::HpBelowPct(d.real(hv.hp).round() as i64)) },
                Trigger::PercentAtLeast => {
                    Action::Ability { hero, tick: Some(tick), when: Some(When::PercentAtLeast(d.real(hv.percent).round() as u32)) }
                }
                Trigger::ArmyHpBelow => {
                    Action::Ability { hero, tick: Some(tick), when: Some(When::ArmyHpBelowPct(d.real(hv.army_hp).round() as i64)) }
                }
            });
        }
        let spells = self.cast(&mut d, &self.spell_slots, &v.spells, self.spell_housing, SpellSource::Camp, &mut actions);
        let cc_spells = self.cast(&mut d, &self.cc_spell_slots, &v.cc_spells, self.cc_spell_housing, SpellSource::Cc, &mut actions);
        let siege = self.sieges[d.cat(v.siege)].clone();
        if siege.is_some() {
            let (x, y) = self.zone.point(anchor + d.real(v.siege_edge));
            let tick = d.real(v.siege_tick).round() as i64;
            actions.push(Action::DeploySiege { tick, x, y });
            let open = d.real(v.siege_open);
            if open <= OPEN_NEVER_AFTER {
                actions.push(Action::OpenSiege { tick: tick + open.round() as i64 });
            }
        }
        let cc_troops = match &self.cc_fixed {
            Some(fixed) => fixed.clone(),
            None => {
                let mut room = self.cc_troop_housing;
                let mut troops = BTreeMap::new();
                for (k, &var) in v.cc_troops.iter().enumerate() {
                    let options = &self.cc_troop_slots[k];
                    let Some((name, housing)) = options[d.cat(var)].clone() else { continue };
                    let n = room / housing;
                    if n == 0 {
                        d.set_cat(var, none_index(options));
                        continue;
                    }
                    room -= n * housing;
                    *troops.entry(name).or_insert(0) += n as usize;
                }
                troops
            }
        };
        if !cc_troops.is_empty() && siege.is_none() {
            let (x, y) = self.zone.point(anchor + d.real(v.cc_edge));
            actions.push(Action::DeployCc { tick: d.real(v.cc_tick).round() as i64, x, y });
        }
        // In time order (stable), as an SFT answer lists its actions: abilities waiting on a condition are checked
        // in list order, which decides who presses first when two conditions hold on the same tick, so the plan
        // scored is ordered as the answer is.
        actions.sort_by_key(Action::tick);
        let army = Loadout {
            heroes,
            spells,
            siege,
            cc_troops,
            cc_spells,
            troops: units.iter().fold(BTreeMap::new(), |mut m, (t, n, _)| {
                *m.entry(t.clone()).or_insert(0) += n;
                m
            }),
        };
        Decoded {
            plan: Plan { deploys: Vec::new(), army: Some(army), actions, seed: None, auto_abilities_on_ko: None },
            cats: d.cats,
            reals: d.reals,
        }
    }

    /// The camp troops open kind slots make: (troop, count, slot) for every slot that gets units, in slot order.
    ///
    /// Slots are read in order. An empty slot is skipped; a super troop that would need a licence beyond the
    /// export's (MAX_ACTIVE_SUPER_LICENCES distinct super types) is left out and its slot counts as empty, as a pet
    /// another hero took does. The kept slots split the camp housing by the softmax of their share genes (a lone slot
    /// takes it all); each takes as many of its troop as its part holds, then the housing left goes one troop at a
    /// time to the slot furthest below its part that still fits, until none fits. So the camps hold at most
    /// camp_housing, and no troop of a kept slot would still fit. A slot left with no troop counts as empty.
    fn compose(&self, d: &mut Use) -> Vec<(String, usize, usize)> {
        let v = &self.vars;
        let mut kept: Vec<(usize, usize)> = Vec::new();
        let mut supers: Vec<usize> = Vec::new();
        for (k, &var) in v.troop_kinds.iter().enumerate() {
            let Some(t) = self.troop_slots[k][d.cat(var)] else { continue };
            if self.troop_menu[t].super_troop && !supers.contains(&t) {
                if supers.len() >= self.super_troops {
                    d.set_cat(var, none_index(&self.troop_slots[k]));
                    continue;
                }
                supers.push(t);
            }
            kept.push((k, t));
        }
        let room = self.camp_housing;
        let weights: Vec<f64> = if kept.len() > 1 {
            kept.iter().map(|&(k, _)| d.real(v.troop_shares[k]).clamp(-20.0, 20.0).exp()).collect()
        } else {
            vec![1.0; kept.len()]
        };
        let sum: f64 = weights.iter().sum();
        let part: Vec<f64> = weights.iter().map(|w| w / sum * room as f64).collect();
        let housing = |i: usize| self.troop_menu[kept[i].1].housing;
        let mut counts: Vec<i64> = (0..kept.len()).map(|i| (part[i] / housing(i) as f64).floor() as i64).collect();
        let mut used: i64 = (0..kept.len()).map(|i| counts[i] * housing(i)).sum();
        loop {
            let short = |i: usize| part[i] - (counts[i] * housing(i)) as f64;
            let next = (0..kept.len()).filter(|&i| used + housing(i) <= room).max_by(|&a, &b| short(a).total_cmp(&short(b)).then(b.cmp(&a)));
            let Some(i) = next else { break };
            counts[i] += 1;
            used += housing(i);
        }
        let mut units = Vec::new();
        for (i, &(k, t)) in kept.iter().enumerate() {
            if counts[i] == 0 {
                d.set_cat(v.troop_kinds[k], none_index(&self.troop_slots[k]));
                continue;
            }
            units.push((self.troop_menu[t].name.clone(), counts[i] as usize, k));
        }
        units
    }

    /// Fill spell slots in order (a spell that no longer fits leaves its slot empty) and aim each cast; returns the
    /// spell counts for the loadout.
    fn cast(
        &self,
        d: &mut Use,
        slots: &[Vec<Option<usize>>],
        vars: &[SpellVars],
        housing: i64,
        source: SpellSource,
        actions: &mut Vec<Action>,
    ) -> BTreeMap<String, usize> {
        let mut room = housing;
        let mut counts = BTreeMap::new();
        for (j, sv) in vars.iter().enumerate() {
            let Some(s) = slots[j][d.cat(sv.kind)] else { continue };
            let spell = &self.spells[s];
            if spell.housing > room {
                d.set_cat(sv.kind, none_index(&slots[j]));
                continue;
            }
            room -= spell.housing;
            *counts.entry(spell.name.clone()).or_insert(0) += 1;
            let t = &self.targets[d.cat(sv.target)];
            let (x, y) = (cell_centre(t.x + d.real(sv.dx)), cell_centre(t.y + d.real(sv.dy)));
            actions.push(Action::Cast { tick: d.real(sv.tick).round() as i64, spell: spell.name.clone(), level: None, x, y, source });
        }
        counts
    }
}

/// Reads a candidate during decoding and records which variables the plan used.
struct Use<'a> {
    c: &'a Candidate,
    cats: Vec<Option<usize>>,
    reals: Vec<Option<f64>>,
}

impl Use<'_> {
    fn cat(&mut self, k: usize) -> usize {
        self.cats[k] = Some(self.c.cats[k]);
        self.c.cats[k]
    }

    /// Record what the plan did instead of the candidate's pick (None: the variable counts as unused).
    fn set_cat(&mut self, k: usize, value: Option<usize>) {
        self.cats[k] = value;
    }

    fn real(&mut self, k: usize) -> f64 {
        self.reals[k] = Some(self.c.reals[k]);
        self.c.reals[k]
    }
}

// ---- templates ----

/// The sides a template attack comes from: the middle of the left, top, right and bottom map edges (anchor values of
/// DeployZone::point's edge walk).
pub const TEMPLATE_SIDES: [f64; 4] = [3.5, 0.5, 1.5, 2.5];

/// What a spell does in a template, read from its columns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Role {
    /// One strike of direct damage.
    Zap,
    /// A share of buildings' hit points.
    Quake,
    /// Damage boost for the attackers.
    Rage,
    /// Freezes what it lands on for a second or more, with no shield, invisibility or ability.
    Freeze,
    /// Speed only.
    Haste,
    Other,
}

fn role(s: &SpellSpec) -> Role {
    if s.building_permil > 0 {
        Role::Quake
    } else if s.damage > 0 && s.hits <= 1 {
        Role::Zap
    } else if s.damage_boost_pct > 0 {
        Role::Rage
    } else if s.freeze >= ms_to_ticks(1000) && s.shield_pct == 0 && s.invisibility == 0 && s.give_ability.is_none() {
        Role::Freeze
    } else if s.speed_pct > 0 {
        Role::Haste
    } else {
        Role::Other
    }
}

/// Damage (hundredths) one zap or quake deals to a target of `hp` hundredths (rules::planned_spell_damage); other
/// spells count for nothing here.
fn spell_damage(s: &SpellSpec, hp: i64) -> i64 {
    match role(s) {
        Role::Zap | Role::Quake => crate::rules::planned_spell_damage(s, hp),
        _ => 0,
    }
}

/// A template's camp spells: a label, and the spell kinds (indices into Space::spells) in cast order.
type Package = (String, Vec<usize>);

/// The camp troops a template brings: a fixed army's, or with open troops one kind of the menu filling the camps.
struct Composition {
    units: Vec<(String, usize)>,
    medium: Medium,
    /// The troop with the most housing, which the Clan Castle template brings too.
    main: Option<String>,
    /// With open troops, the menu index of the template's one kind.
    kind: Option<usize>,
}

impl Space {
    fn first_with(&self, r: Role) -> Option<usize> {
        (0..self.spells.len()).find(|&s| role(&self.spells[s].spec) == r)
    }

    /// Housing a template package may fill: `housing`, but no more than the slots hold when their count was capped
    /// at MAX_SPELL_SLOTS (an export without an army block reads as unlimited housing).
    fn room(&self, housing: i64, slots: &[Vec<Option<usize>>]) -> i64 {
        let least = slots.iter().flatten().flatten().map(|&s| self.spells[s].housing).min().unwrap_or(1);
        housing.min(MAX_SPELL_SLOTS as i64 * least)
    }

    /// Where troops move: in the air when the flying ones hold more than half the housing, else on the ground.
    fn medium(data: &GameData, units: &[(String, usize)]) -> Medium {
        let housing = |t: &str| data.row(Section::Troops, t, None).map_or(0, |r| r.int("HousingSpace").max(1));
        let total: i64 = units.iter().map(|(t, n)| housing(t) * *n as i64).sum();
        let air: i64 = units.iter().filter(|(t, _)| troop_row_flies(data, t)).map(|(t, n)| housing(t) * *n as i64).sum();
        if total > 0 && 2 * air > total {
            Medium::Air
        } else {
            Medium::Ground
        }
    }

    /// What threatens an army that moves in `medium`, as two lists of targets. First the buildings that threaten it
    /// most: for a flying army those that hit only flying units (nearest the deploy point first), for a ground army
    /// those that hit several ground units at once (most damage first). Then every other building that can hit it,
    /// most damage first. Only buildings with a damaging weapon count.
    fn threats(&self, medium: Medium, from: (f64, f64)) -> (Vec<usize>, Vec<usize>) {
        let dist = |k: usize| (self.targets[k].x - from.0).hypot(self.targets[k].y - from.1);
        let hits = |t: &Target| t.dps > 0 && if medium == Medium::Air { t.air } else { t.ground };
        let first = |t: &Target| if medium == Medium::Air { !t.ground } else { t.multi };
        let by_damage = |a: &usize, b: &usize| self.targets[*b].dps.cmp(&self.targets[*a].dps).then(dist(*a).total_cmp(&dist(*b))).then(a.cmp(b));
        let mut top: Vec<usize> = (0..self.targets.len()).filter(|&k| hits(&self.targets[k]) && first(&self.targets[k])).collect();
        if medium == Medium::Air {
            top.sort_by(|&a, &b| dist(a).total_cmp(&dist(b)).then(a.cmp(&b)));
        } else {
            top.sort_by(by_damage);
        }
        let mut rest: Vec<usize> = (0..self.targets.len()).filter(|&k| hits(&self.targets[k]) && !first(&self.targets[k])).collect();
        rest.sort_by(by_damage);
        (top, rest)
    }

    /// Spell kinds for one package, within `housing`, against the threats to an army in `medium` (`threat_hp`: the
    /// most hit points of the first threats, see `threats`): a label, and the kinds in cast order. Packages whose
    /// spells the export lacks are left out.
    fn packages(&self, housing: i64, threat_hp: i64, medium: Medium) -> Vec<Package> {
        let (zap, quake, rage, freeze) =
            (self.first_with(Role::Zap), self.first_with(Role::Quake), self.first_with(Role::Rage), self.first_with(Role::Freeze));
        let m = medium.label();
        let h = |s: usize| self.spells[s].housing;
        let fill = |mut kinds: Vec<usize>, extras: &[Option<usize>]| -> Vec<usize> {
            let mut used: i64 = kinds.iter().map(|&s| h(s)).sum();
            for &e in extras.iter().flatten().cycle().take(64) {
                if used + h(e) <= housing {
                    used += h(e);
                    kinds.push(e);
                }
            }
            kinds
        };
        let mut out = Vec::new();
        if let Some(z) = zap {
            let strike = spell_damage(&self.spells[z].spec, threat_hp).max(1);
            let per = ((threat_hp + strike - 1) / strike).max(1) as usize;
            let keep = rage.map_or(0, h);
            let n = ((housing - keep).max(0) / (per as i64 * h(z))) as usize;
            if n > 0 {
                out.push((format!("zaps on the {m} threats"), fill(vec![z; n * per], &[rage, freeze, zap])));
            }
            if let Some(q) = quake {
                let left = (threat_hp - spell_damage(&self.spells[q].spec, threat_hp)).max(0);
                let zaps = ((left + strike - 1) / strike) as usize;
                let cost = h(q) + zaps as i64 * h(z);
                let n = ((housing - keep).max(0) / cost.max(1)) as usize;
                if n > 0 {
                    let one: Vec<usize> = std::iter::once(q).chain(std::iter::repeat_n(z, zaps)).collect();
                    out.push((format!("quake and zaps on the {m} threats"), fill(one.repeat(n), &[rage, freeze, zap])));
                }
            }
            let two = (2 * per) as i64 * h(z);
            if two <= housing && (rage.is_some() || freeze.is_some()) {
                out.push((format!("two {m} threats down, rage and freeze"), fill(vec![z; 2 * per], &[rage, freeze])));
            }
        }
        if let Some(r) = rage.filter(|&r| h(r) <= housing) {
            let rages = vec![r; ((housing / 2) / h(r)).max(1) as usize];
            out.push(("rage and freeze on the path".to_string(), fill(rages, &[freeze, Some(r)])));
        }
        out
    }

    /// The target nearest a point, and the offset from its centre to the point (within MAX_SPELL_OFFSET).
    fn aim(&self, p: (f64, f64)) -> (usize, f64, f64) {
        let k = (0..self.targets.len())
            .min_by(|&a, &b| {
                let da = (self.targets[a].x - p.0).hypot(self.targets[a].y - p.1);
                let db = (self.targets[b].x - p.0).hypot(self.targets[b].y - p.1);
                da.total_cmp(&db).then(a.cmp(&b))
            })
            .unwrap_or(0);
        let t = &self.targets[k];
        (k, (p.0 - t.x).clamp(-MAX_SPELL_OFFSET, MAX_SPELL_OFFSET), (p.1 - t.y).clamp(-MAX_SPELL_OFFSET, MAX_SPELL_OFFSET))
    }

    /// Aim every filled spell slot of a candidate by its spell's role, for an army in `medium` coming from `from`:
    /// zaps and quakes take down its threats in turn (see `threats`; a quake first, then zaps until the sums pass the
    /// target's hit points), rages and hastes go along the line from the deploy point to the Town Hall, freezes on
    /// the strongest of the other threats, the rest on the middle of that line.
    fn aim_spells(&self, c: &mut Candidate, from: (f64, f64), medium: Medium) {
        let v = &self.vars;
        let (top, rest) = self.threats(medium, from);
        let mut slots: Vec<(usize, &SpellVars)> = Vec::new();
        for (j, sv) in v.spells.iter().enumerate() {
            if let Some(s) = self.spell_slots[j][c.cats[sv.kind]] {
                slots.push((s, sv));
            }
        }
        for (j, sv) in v.cc_spells.iter().enumerate() {
            if let Some(s) = self.cc_spell_slots[j][c.cats[sv.kind]] {
                slots.push((s, sv));
            }
        }
        let path = |f: f64| (from.0 + f * (self.town_hall.0 - from.0), from.1 + f * (self.town_hall.1 - from.1));
        let set = |c: &mut Candidate, sv: &SpellVars, (k, dx, dy): (usize, f64, f64), tick: f64| {
            c.cats[sv.target] = k;
            c.reals[sv.tick] = tick;
            c.reals[sv.dx] = dx;
            c.reals[sv.dy] = dy;
        };
        let by = |r: Role| -> Vec<&(usize, &SpellVars)> { slots.iter().filter(|(s, _)| role(&self.spells[*s].spec) == r).collect() };
        let (zaps, quakes) = (by(Role::Zap), by(Role::Quake));
        let (mut zi, mut qi, mut cast) = (0, 0, 0.0);
        let mut strike_targets = top.iter().chain(rest.iter());
        while zi < zaps.len() || qi < quakes.len() {
            let Some(&k) = strike_targets.next() else { break };
            let mut left = self.targets[k].hp;
            if qi < quakes.len() {
                left -= spell_damage(&self.spells[quakes[qi].0].spec, self.targets[k].hp);
                set(c, quakes[qi].1, (k, 0.0, 0.0), 0.5 * SEC + cast);
                (qi, cast) = (qi + 1, cast + 15.0);
            }
            while left > 0 && zi < zaps.len() {
                left -= spell_damage(&self.spells[zaps[zi].0].spec, self.targets[k].hp).max(1);
                set(c, zaps[zi].1, (k, 0.0, 0.0), 0.5 * SEC + cast);
                (zi, cast) = (zi + 1, cast + 15.0);
            }
        }
        let boosts: Vec<_> = slots.iter().filter(|(s, _)| matches!(role(&self.spells[*s].spec), Role::Rage | Role::Haste)).collect();
        for (i, (_, sv)) in boosts.iter().enumerate() {
            let f = 0.3 + 0.55 * i as f64 / boosts.len().max(2) as f64;
            set(c, sv, self.aim(path(f)), (8.0 + 9.0 * i as f64) * SEC);
        }
        let freezes = by(Role::Freeze);
        for (i, (_, sv)) in freezes.iter().enumerate() {
            let aim = rest.get(i).map_or_else(|| self.aim(path(0.6)), |&k| (k, 0.0, 0.0));
            set(c, sv, aim, (22.0 + 6.0 * i as f64) * SEC);
        }
        for (_, sv) in by(Role::Other) {
            set(c, sv, self.aim(path(0.5)), 30.0 * SEC);
        }
    }

    /// Whether a hero can fight in `medium` (with its other mode, if it has one).
    fn hero_fits(&self, h: usize, medium: Medium) -> bool {
        if medium == Medium::Air {
            self.heroes[h].flies
        } else {
            self.heroes[h].walks
        }
    }

    /// A hero set for an army in `medium`: the heroes that can fight there first, then the others, each by table
    /// strength (menu::strength, the strongest first; export order on ties), as many as the slots hold. Variant 1
    /// swaps the last hero taken for the next one in that order.
    fn hero_set_for(&self, data: &GameData, medium: Medium, variant: usize) -> Option<usize> {
        let slots = self.hero_sets.iter().map(Vec::len).max().unwrap_or(0);
        let mut ranked: Vec<usize> = (0..self.heroes.len()).collect();
        ranked.sort_by_key(|&h| (!self.hero_fits(h, medium), -menu::strength(data, Section::Heroes, &self.heroes[h].name), h));
        let mut want: Vec<usize> = ranked.iter().take(slots).copied().collect();
        if variant > 0 && slots > 0 && ranked.len() > slots {
            want[slots - 1] = ranked[slots];
        }
        want.sort_unstable();
        self.hero_sets.iter().position(|s| *s == want)
    }

    /// Templates: candidates completed from their own camp troops (see the module header), each on one side of the
    /// map. With a fixed army: for each hero variant and spell package of its medium, one template per side (the
    /// second hero variant with the first package only). With open troops: every camp troop of the menu as a one-kind
    /// army with the first package and hero variant of its medium, in four rounds over the menu, each kind on another
    /// side each round, so any prefix of the list as long as the menu tries every kind.
    pub fn templates(&self, data: &GameData) -> Vec<(String, Candidate)> {
        let base = self.dist().mode();
        let compositions: Vec<Composition> = if self.open_troops_searched() {
            self.troop_menu
                .iter()
                .enumerate()
                .map(|(t, o)| Composition {
                    units: vec![(o.name.clone(), (self.camp_housing / o.housing) as usize)],
                    medium: if o.flies { Medium::Air } else { Medium::Ground },
                    main: Some(o.name.clone()),
                    kind: Some(t),
                })
                .collect()
        } else {
            let housing = |t: &str| data.row(Section::Troops, t, None).map_or(0, |r| r.int("HousingSpace"));
            let main = self.troops.iter().max_by_key(|(t, n)| (housing(t) * *n as i64, std::cmp::Reverse(t.clone()))).map(|(t, _)| t.clone());
            vec![Composition { units: self.troops.clone(), medium: Self::medium(data, &self.troops), main, kind: None }]
        };
        let packages = |medium: Medium| -> Vec<Package> {
            let mut packages = if self.spell_slots.iter().any(|o| o.len() > 1) {
                let first = self.threats(medium, (0.0, 0.0)).0;
                let threat_hp = first.iter().map(|&k| self.targets[k].hp).max().unwrap_or(0);
                self.packages(self.room(self.spell_housing, &self.spell_slots), threat_hp, medium)
            } else {
                vec![("loadout spells".to_string(), Vec::new())]
            };
            // No package applies without a strike spell or a Rage that fits; the heroes, siege machine and Clan
            // Castle still make templates, with the spell slots left empty.
            if packages.is_empty() {
                packages.push(("no spells".to_string(), Vec::new()));
            }
            packages
        };
        let variants = |medium: Medium| -> Vec<usize> {
            let mut sets: Vec<usize> = (0..2).filter_map(|variant| self.hero_set_for(data, medium, variant)).collect();
            sets.dedup();
            sets
        };
        let mut cc_package = Vec::new();
        let cc_room = self.room(self.cc_spell_housing, &self.cc_spell_slots);
        let cc_pick =
            [Role::Freeze, Role::Rage, Role::Zap].into_iter().find_map(|r| self.first_with(r).filter(|&s| self.spells[s].housing <= cc_room));
        if let (Some(s), true) = (cc_pick, self.cc_spell_slots.iter().any(|o| o.len() > 1)) {
            cc_package = vec![s; (cc_room / self.spells[s].housing) as usize];
        }
        let heroes = |set: usize| self.hero_sets[set].iter().map(|&h| self.heroes[h].name.as_str()).collect::<Vec<_>>().join(", ");
        let mut out = Vec::new();
        if self.open_troops_searched() {
            let by_medium: Vec<(Medium, Vec<Package>, Vec<usize>)> =
                [Medium::Air, Medium::Ground].into_iter().map(|m| (m, packages(m), variants(m))).collect();
            for round in 0..TEMPLATE_SIDES.len() {
                for (t, comp) in compositions.iter().enumerate() {
                    let (_, packs, sets) = by_medium.iter().find(|(m, _, _)| *m == comp.medium).unwrap();
                    let (Some((pname, kinds)), Some(&set)) = (packs.first(), sets.first()) else { continue };
                    let side = TEMPLATE_SIDES[(t + round) % TEMPLATE_SIDES.len()];
                    let c = self.template(data, &base, comp, set, kinds, &cc_package, side);
                    let (name, n) = &comp.units[0];
                    out.push((format!("{n} {name}; {pname}; {}; side {side}", heroes(set)), c));
                }
            }
        } else {
            let comp = &compositions[0];
            let packs = packages(comp.medium);
            for (vi, &set) in variants(comp.medium).iter().enumerate() {
                for (pi, (pname, kinds)) in packs.iter().enumerate() {
                    if vi > 0 && pi > 0 {
                        continue;
                    }
                    for side in TEMPLATE_SIDES {
                        let c = self.template(data, &base, comp, set, kinds, &cc_package, side);
                        out.push((format!("{pname}; {}; side {side}", heroes(set)), c));
                    }
                }
            }
        }
        out
    }

    /// One template: `base` with the composition's troops coming down together from `side`, hero set `set`, camp
    /// spells `kinds` and Clan Castle spells `cc_package` aimed for the composition's medium, its heroes, siege machine
    /// and Clan Castle troops.
    #[allow(clippy::too_many_arguments)]
    fn template(
        &self,
        data: &GameData,
        base: &Candidate,
        comp: &Composition,
        set: usize,
        kinds: &[usize],
        cc_package: &[usize],
        side: f64,
    ) -> Candidate {
        let v = &self.vars;
        let mut c = base.clone();
        c.reals[v.anchor] = side;
        for (k, g) in v.troops.iter().enumerate() {
            let g_in = k % self.groups;
            c.reals[g[0]] = (g_in as f64 - (self.groups - 1) as f64 / 2.0) * 0.12;
            c.reals[g[1]] = 0.0;
            c.reals[g[2]] = 0.0;
        }
        if let Some(t) = comp.kind {
            for (k, &var) in v.troop_kinds.iter().enumerate() {
                let want = if k == 0 { Some(t) } else { None };
                c.cats[var] = self.troop_slots[k].iter().position(|o| *o == want).unwrap_or(0);
                c.reals[v.troop_shares[k]] = 0.0;
            }
        }
        c.cats[v.hero_set] = set;
        self.template_heroes(data, &mut c, set, comp.medium);
        for (j, sv) in v.spells.iter().enumerate() {
            if self.spell_slots[j].len() > 1 {
                let want = kinds.get(j).copied();
                c.cats[sv.kind] = self.spell_slots[j].iter().position(|o| *o == want).unwrap_or(0);
            }
        }
        for (j, sv) in v.cc_spells.iter().enumerate() {
            if self.cc_spell_slots[j].len() > 1 {
                let want = cc_package.get(j).copied();
                c.cats[sv.kind] = self.cc_spell_slots[j].iter().position(|o| *o == want).unwrap_or(0);
            }
        }
        let from = self.zone.point(side);
        self.aim_spells(&mut c, from, comp.medium);
        self.template_siege_and_cc(data, &mut c, comp);
        c
    }

    /// Every hero of the set in the mode of the army's medium when it has one, with the equipment set that scores
    /// best on the table (a piece whose ability aura shields 100% first, then EPIC pieces, then the hit points and
    /// damage the pieces add), and the strongest pet not yet taken (pets that move as the hero does first). A hero
    /// carrying a shielding piece presses its ability when the army's hit points fall below 75%, the others at half
    /// their own hit points.
    fn template_heroes(&self, data: &GameData, c: &mut Candidate, set: usize, medium: Medium) {
        let v = &self.vars;
        let mut taken: Vec<String> = Vec::new();
        for &h in &self.hero_sets[set] {
            let (o, hv) = (&self.heroes[h], &v.heroes[h]);
            let wanted = Some(if medium == Medium::Air { HeroMode::Air } else { HeroMode::Ground });
            c.cats[hv.mode] = o.modes.iter().position(|m| *m == wanted).unwrap_or(0);
            let in_air = match o.modes[c.cats[hv.mode]] {
                Some(m) => m == HeroMode::Air,
                None => !o.walks,
            };
            let score = |set: &Vec<String>| -> (bool, usize, i64) {
                let specs: Vec<EquipmentSpec> = set.iter().filter_map(|e| data.equipment(e, None).map(|r| EquipmentSpec::from_row(e, r))).collect();
                let epic = specs.iter().filter(|s| s.rarity.as_deref() == Some("EPIC")).count();
                (set.iter().any(|e| shield_aura(data, e)), epic, specs.iter().map(|s| s.hp + s.dps).sum())
            };
            c.cats[hv.equipment] =
                (0..o.equipment.len()).max_by(|&a, &b| score(&o.equipment[a]).cmp(&score(&o.equipment[b])).then(b.cmp(&a))).unwrap_or(0);
            let pet = (0..o.pets.len())
                .filter(|&k| o.pets[k].as_ref().is_some_and(|p| !taken.contains(p)))
                .min_by_key(|&k| {
                    let p = o.pets[k].as_deref().unwrap();
                    let flies = data.pet(p, None).is_some_and(|r| r.flag("IsFlying"));
                    (flies != in_air, -menu::strength(data, Section::Pets, p), k)
                })
                .or_else(|| none_index(&o.pets))
                .unwrap_or(0);
            if let Some(p) = &o.pets[pet] {
                taken.push(p.clone());
            }
            c.cats[hv.pet] = pet;
            let shields = o.equipment.get(c.cats[hv.equipment]).is_some_and(|set| set.iter().any(|e| shield_aura(data, e)));
            c.reals[hv.edge] = 0.0;
            c.reals[hv.tick] = if in_air { 3.0 * SEC } else { 2.0 * SEC };
            if shields {
                c.cats[hv.trigger] = TRIGGERS.iter().position(|t| *t == Trigger::ArmyHpBelow).unwrap();
                c.reals[hv.army_hp] = 75.0;
            } else {
                c.cats[hv.trigger] = TRIGGERS.iter().position(|t| *t == Trigger::HpBelow).unwrap();
                c.reals[hv.hp] = 50.0;
            }
        }
    }

    /// The strongest siege machine that moves as the army does (else the strongest of any, as a loadout is complete),
    /// carrying the Clan Castle troops: the army's main troop, then the troop of its medium that best fills what is
    /// left.
    fn template_siege_and_cc(&self, data: &GameData, c: &mut Candidate, comp: &Composition) {
        let v = &self.vars;
        let flies = |n: &str| troop_row_flies(data, n);
        let air = comp.medium == Medium::Air;
        let strongest = |same_medium: bool| {
            (0..self.sieges.len())
                .filter(|&k| self.sieges[k].as_deref().is_some_and(|n| !same_medium || flies(n) == air))
                .min_by_key(|&k| (-menu::strength(data, Section::Troops, self.sieges[k].as_deref().unwrap()), k))
        };
        if self.sieges.len() > 1 {
            c.cats[v.siege] = strongest(true).or_else(|| strongest(false)).unwrap_or(0);
        }
        c.reals[v.siege_edge] = 0.0;
        c.reals[v.siege_tick] = 2.0 * SEC;
        c.reals[v.siege_open] = OPEN_NEVER_AFTER + 10.0 * SEC;
        if self.cc_troop_slots.len() >= 2 {
            let options = &self.cc_troop_slots[0];
            let main = comp.main.as_ref().and_then(|t| options.iter().position(|o| o.as_ref().is_some_and(|(n, _)| n == t)));
            if let Some(m) = main {
                c.cats[v.cc_troops[0]] = m;
                let (_, housing) = options[m].clone().unwrap();
                let left = self.cc_troop_housing % housing;
                let rest = (0..options.len())
                    .filter(|&k| options[k].as_ref().is_some_and(|(n, h)| *h <= left && flies(n) == air))
                    .min_by_key(|&k| {
                        let h = options[k].as_ref().unwrap().1;
                        (left % h, -h, k)
                    })
                    .unwrap_or(0);
                c.cats[v.cc_troops[1]] = rest;
            }
        }
        c.reals[v.cc_edge] = 0.0;
        c.reals[v.cc_tick] = 4.0 * SEC;
    }
}

/// Whether an equipment piece's main ability carries an aura that shields 100%, read from its ability's AuraSpell and
/// that spell's ShieldProtectionPercent.
fn shield_aura(data: &GameData, equipment: &str) -> bool {
    let Some(row) = data.equipment(equipment, None) else { return false };
    EquipmentSpec::from_row(equipment, row).main.iter().any(|(name, level)| {
        data.special_ability(name, Some(*level)).is_some_and(|a| {
            a.text("AuraSpell")
                .is_some_and(|s| data.spell(s, a.int("AuraSpellLevel").max(1) as usize).is_some_and(|r| r.int("ShieldProtectionPercent") >= 100))
        })
    })
}

// ---- search ----

#[derive(Clone, Debug, Serialize)]
pub struct AttackConfig {
    pub population: usize,
    pub elite: usize,
    pub iterations: usize,
    pub seed: u64,
    pub threads: usize,
    /// Weight of the old distribution in a refit (0.3: 70% from the elites).
    pub keep: f64,
    /// Share of every categorical's probability spread uniformly after a refit.
    pub floor: f64,
    /// Seed the first populations with the templates (Space::templates).
    pub templates: bool,
}

impl Default for AttackConfig {
    fn default() -> Self {
        AttackConfig { population: 48, elite: 8, iterations: 10, seed: 1, threads: 1, keep: 0.3, floor: 0.05, templates: true }
    }
}

/// A plan the search scored, with where it came from.
#[derive(Clone, Debug, Serialize)]
pub struct Scored {
    pub source: String,
    pub score: f64,
    pub candidate: Candidate,
    pub plan: Plan,
}

#[derive(Clone, Debug, Serialize)]
pub struct AttackSearch {
    pub best: Scored,
    /// The best template the search scored, if templates were used.
    pub best_template: Option<Scored>,
    /// Per iteration: best score and mean elite score.
    pub history: Vec<(f64, f64)>,
    pub dist: Dist,
    pub battles: usize,
}

/// Cross-entropy search over a space, scored on `bases` (prepared guesses at the full base, see plan::prepare), with
/// elitism: the best `elite` candidates found so far take part in every refit, and after the first population a
/// MUTANT_SHARE of each is mutants of the best so far, so the search improves on its incumbent (often a template)
/// instead of having to beat it with fresh samples. Scores are deterministic, so kept candidates are not rerun.
///
/// Templates fill the first population; those left over (open troops screen every kind of the menu on every side)
/// take up to half of what each later population leaves after its mutants, until none is left. The templates' picks
/// start the categorical probabilities (Dist::prior), except the open troop kinds: a screen of one-kind armies says
/// nothing about which kind to bring, so those start uniform.
pub fn search_attack(data: &GameData, bases: &[Result<Battle, String>], space: &Space, cfg: &AttackConfig) -> AttackSearch {
    let mut dist = space.dist();
    let templates = if cfg.templates { space.templates(data) } else { Vec::new() };
    let mut decoded: Vec<Decoded> = templates.iter().map(|(_, c)| space.decode(c)).collect();
    for d in &mut decoded {
        for &k in &space.vars.troop_kinds {
            d.cats[k] = None;
        }
    }
    dist.prior(&decoded.iter().collect::<Vec<_>>(), cfg.floor);
    let mut rng = Rng::new(cfg.seed);
    let (mut best_template, mut history, mut battles) = (None::<Scored>, Vec::new(), 0);
    // The best candidates so far, best first: (scored, decoded).
    let mut kept: Vec<(Scored, Decoded)> = Vec::new();
    let population = cfg.population.max(1);
    let elite_n = cfg.elite.clamp(1, population);
    let mut waiting = templates.iter();
    for it in 0..cfg.iterations.max(1) {
        let mut pop: Vec<(String, Candidate)> = Vec::new();
        if let Some((top, _)) = kept.first() {
            let mutants = (population as f64 * MUTANT_SHARE).round() as usize;
            // A mutant's source names the template or iteration its line started from.
            let root = top.source.rsplit(", mutant of ").next().unwrap_or(&top.source).to_string();
            for _ in 0..mutants.min(population) {
                pop.push((format!("iteration {it}, mutant of {root}"), dist.mutate(&top.candidate, &mut rng)));
            }
        }
        let room = if it == 0 { population } else { (population - pop.len()) / 2 };
        let first_template = pop.len();
        pop.extend(waiting.by_ref().take(room).cloned());
        let seeded = first_template..pop.len();
        while pop.len() < population {
            pop.push((format!("iteration {it}"), dist.sample(&mut rng)));
        }
        let decoded: Vec<Decoded> = pop.iter().map(|(_, c)| space.decode(c)).collect();
        let plans: Vec<Plan> = decoded.iter().map(|d| d.plan.clone()).collect();
        let scores = evaluate_on(data, bases, &plans, cfg.threads);
        battles += plans.len() * bases.len();
        let mut order: Vec<usize> = (0..pop.len()).collect();
        order.sort_by(|&a, &b| scores[b].total_cmp(&scores[a]).then(a.cmp(&b)));
        let scored = |k: usize| Scored { source: pop[k].0.clone(), score: scores[k], candidate: pop[k].1.clone(), plan: plans[k].clone() };
        // The best template so far; an earlier one wins a tie.
        if let Some(&t) = order.iter().find(|&&k| seeded.contains(&k)) {
            if best_template.as_ref().is_none_or(|b| scores[t] > b.score) {
                best_template = Some(scored(t));
            }
        }
        let mean = order.iter().take(elite_n).map(|&k| scores[k]).sum::<f64>() / elite_n.min(pop.len()) as f64;
        history.push((scores[order[0]], mean));
        // Merge this population's best into the kept ones; an older candidate wins a tie.
        kept.extend(order.iter().take(elite_n).map(|&k| (scored(k), decoded[k].clone())));
        kept.sort_by(|a, b| b.0.score.total_cmp(&a.0.score));
        kept.truncate(elite_n);
        let elite: Vec<&Decoded> = kept.iter().map(|(_, d)| d).collect();
        dist.refit(&elite, cfg.keep, cfg.floor);
    }
    let best = kept.into_iter().next().expect("at least one candidate").0;
    AttackSearch { best, best_template, history, dist, battles }
}
