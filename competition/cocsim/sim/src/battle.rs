//! The battle loop. One call to [`Battle::step`] advances one logic tick. Within a tick: due commands (deployments,
//! casts, ability presses, timers) apply, extended units' statuses and abilities update, troops act in deployment
//! order, defending units act, traps and defenses act in layout order, then projectiles, spells and death blasts that
//! are due land. That ordering is an assumption to check against the client.
//!
//! The attacking side's heroes, pets, siege machines, Clan Castle troops, spells and abilities run through the child
//! modules: `command` (plans, the command queue, the reserve) and `abilities` (the trigger engine) belong to the
//! core; `status`, `strike`, `hits`, `summons`, `heroes`, `pets`, `siege` and `troops` (troop rows' own columns) are
//! track files whose functions the core calls at fixed points, as are `defense` for the defending side's weapons
//! (shells, wake-up, target choice) and `defending` for its units' abilities, summons and spawns.

mod abilities;
mod command;
mod defending;
mod defense;
mod heroes;
mod hits;
mod pets;
mod siege;
mod status;
mod strike;
mod summons;
mod troops;
pub mod unit;

pub use crate::army::{Action, HeroLoadout, HeroMode, Loadout, SpellSource, When};
pub use unit::{
    AbilityState, DefenderRole, Effects, HeroSlot, Missile, OnHit, Phase, Regen, Reserve, Side, Source, SpellView, Status, Target, Timed, Timer,
    Track, UnitExt, UnitKind,
};

use crate::armory::Armory;
use crate::data::{GameData, Globals, Section};
use crate::geom::{dist2, isqrt, step_toward, Pos, Rect};
use crate::layout::Layout;
use crate::path::{self, Grid, Terrain, UNREACHABLE};
use crate::rng::Rng;
use crate::rules::{self, destruction_percent, BATTLE_TICKS, TILE};
use crate::spec::{BuildingSpec, Chain, Cone, DefenderSpec, PoisonOnHit, Push, SpellSpec, TrapKind, TrapSpec, TroopSpec};
pub use command::cast_lands;
use command::{Command, Watch};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

#[derive(Clone)]
pub struct Building {
    pub spec: Arc<BuildingSpec>,
    pub tile: (i64, i64),
    pub solid: Rect,
    pub center: Pos,
    pub hp: i64,
    pub alive: bool,
    pub revealed: bool,
    /// Unit vector the building faces, when the layout gives one.
    pub facing: Option<(f64, f64)>,
    /// A defensive Rage: damage up by `boost_pct` until `boost_until`.
    boost_until: i64,
    boost_pct: i64,
    /// Untargetable by troops until this tick (Invisibility).
    invisible_until: i64,
    next_shot: i64,
    /// Shots left in the burst being fired; 0 between bursts.
    burst_left: i64,
    targets: Vec<usize>,
    on_target: i64,
    /// Tick it may first look for targets: 0, or for a WakeUpSpace building i64::MAX until enough housing has come
    /// onto the field, then that tick plus its WakeUpSpeed (defense track).
    pub awake_at: i64,
    /// Timed effects from the attacking side (freeze, stun, Overgrowth, untargetable, invulnerable).
    pub fx: Effects,
    /// Track-defined values by key (see Status::tag).
    pub tags: Vec<(&'static str, Timed)>,
}

impl Building {
    /// Its whole tiles: the Width-square it stands on, not the smaller solid base (`solid`).
    pub fn footprint(&self) -> Rect {
        let (x0, y0) = (self.tile.0 * TILE, self.tile.1 * TILE);
        Rect { x0, y0, x1: x0 + self.spec.size * TILE, y1: y0 + self.spec.size * TILE }
    }

    /// Whether troops may choose it as a target now (not hidden by Invisibility or an attack effect).
    pub fn targetable(&self, now: i64) -> bool {
        self.invisible_until <= now && self.fx.untargetable_until <= now
    }

    /// Whether troops that prefer `class` count it as one now: its classes, or the class its combat adds once it is
    /// awake (rules::ACTIVATED_COMBAT_CLASS_ON_WAKE).
    pub fn counts_as(&self, class: &str, now: i64) -> bool {
        self.spec.has_class(class) || (self.awake_at <= now && self.spec.combat_class.as_deref() == Some(class))
    }
}

#[derive(Clone)]
pub struct Troop {
    pub spec: Arc<TroopSpec>,
    pub pos: Pos,
    pub hp: i64,
    pub alive: bool,
    pub target: Option<usize>,
    /// A wall standing on the route to `target`, attacked first.
    pub wall: Option<usize>,
    /// Remaining route cells, next one last.
    path: Vec<usize>,
    in_range: bool,
    next_hit: i64,
    attacks: i64,
    carry: i64,
    /// A defending unit it is fighting instead of its building target.
    pub foe: Option<usize>,
    /// Spot (path::spot_of) its route to `foe` leads to; the route is redone when the foe leaves it.
    foe_spot: usize,
    /// Defending units it found no route to, with the terrain version and the spot they stood at then: it leaves each
    /// alone until the terrain changes or the unit moves to another spot (rules::UNREACHABLE_FOE_IS_DROPPED).
    unreachable: Vec<(usize, u64, usize)>,
    /// A poison-style slow: until this tick, speed and attack speed change by these percentages.
    slow_until: i64,
    speed_pct: i64,
    attack_speed_pct: i64,
    /// Poison from a hit: damage every tick until `poison_until`.
    poison_until: i64,
    poison_per_tick: i64,
    /// Kind, abilities and statuses of a unit that is more than a plain troop; None for plain troops.
    pub ext: Option<Box<UnitExt>>,
}

impl Troop {
    /// A unit at full health with no target, as deployed.
    pub fn new(spec: Arc<TroopSpec>, pos: Pos) -> Self {
        Troop {
            hp: spec.hp,
            spec,
            pos,
            alive: true,
            target: None,
            wall: None,
            path: Vec::new(),
            in_range: false,
            next_hit: 0,
            attacks: 0,
            carry: 0,
            foe: None,
            foe_spot: usize::MAX,
            unreachable: Vec::new(),
            slow_until: 0,
            speed_pct: 0,
            attack_speed_pct: 0,
            poison_until: 0,
            poison_per_tick: 0,
            ext: None,
        }
    }

    /// Whether defenses and defending units may target it now.
    pub fn targetable(&self, now: i64) -> bool {
        self.ext.as_ref().is_none_or(|e| e.status.targetable(now))
    }

    /// Whether it sets traps off now: the spec's TriggersTraps, or Status::triggers_traps while that is active.
    pub fn sets_off_traps(&self, now: i64) -> bool {
        match self.ext.as_ref().map(|e| e.status.triggers_traps) {
            Some(o) if o.active(now) && o.value != 0 => o.value > 0,
            _ => self.spec.triggers_traps,
        }
    }

    pub fn kind(&self) -> Option<&UnitKind> {
        self.ext.as_ref().map(|e| &e.kind)
    }

    pub fn status(&self) -> Option<&Status> {
        self.ext.as_ref().map(|e| &e.status)
    }

    fn speed(&self, now: i64) -> i64 {
        if now < self.slow_until {
            self.spec.speed * (100 + self.speed_pct) / 100
        } else {
            self.spec.speed
        }
    }

    fn interval(&self, now: i64) -> i64 {
        if now < self.slow_until {
            self.spec.interval * 100 / (100 + self.attack_speed_pct).max(1)
        } else {
            self.spec.interval
        }
    }
}

/// A unit of the defending side.
#[derive(Clone)]
pub struct Defender {
    pub spec: Arc<DefenderSpec>,
    pub pos: Pos,
    pub hp: i64,
    pub alive: bool,
    /// Tick it joins the fight; None while it waits in its Clan Castle or Town Hall for a troop to come near.
    pub appears: Option<i64>,
    home: Pos,
    /// Wakes when an attacking troop is this close to `home`, `wake_delay` ticks later and `leap` toward that troop.
    wake_radius: i64,
    wake_delay: i64,
    leap: i64,
    /// It only chases troops this close to `home` (0: anywhere) and walks back when there are none.
    leash: i64,
    /// Building it lives in and dies with (a builder's hut).
    house: Option<usize>,
    /// A troop to fight, or a building to repair.
    target: Option<usize>,
    path: Vec<usize>,
    /// Spot (path::spot_of) its route leads to; the route is redone when the goal leaves it.
    goal_spot: usize,
    in_range: bool,
    next_hit: i64,
    carry: i64,
    announced: bool,
    pub role: DefenderRole,
    /// Timed effects from the attacking side (freeze, stun, slows, poison).
    pub fx: Effects,
    /// Track-defined values by key (see Status::tag).
    pub tags: Vec<(&'static str, Timed)>,
    /// The defending track's state, for a unit whose spec needs it (DefenderSpec::extended).
    ext: Option<Box<defending::DefenderExt>>,
    /// The defending unit that put it down.
    owner: Option<usize>,
    /// Its routes ignore walls though its row has no IsJumper (ENABLE_DEFENDING_ALLIANCE_TROOP_JUMP).
    jumps: bool,
    /// Tick its WakeUpSpace hold ends; i64::MAX while too little attacking housing has come (DefenderSpec::wake_space).
    awake_at: i64,
}

impl Defender {
    fn new(spec: Arc<DefenderSpec>, home: Pos, appears: Option<i64>) -> Self {
        Defender {
            hp: spec.hp,
            leash: spec.search_radius,
            pos: home,
            alive: true,
            appears,
            home,
            wake_radius: 0,
            wake_delay: 0,
            leap: 0,
            house: None,
            target: None,
            path: Vec::new(),
            goal_spot: usize::MAX,
            in_range: false,
            next_hit: 0,
            carry: 0,
            announced: false,
            role: DefenderRole::Other,
            fx: Effects::default(),
            tags: Vec::new(),
            ext: spec.extended().then(|| Box::new(defending::DefenderExt::new(&spec))),
            owner: None,
            jumps: false,
            awake_at: if spec.wake_space > 0 { i64::MAX } else { 0 },
            spec,
        }
    }

    /// Whether its routes ignore walls: IsJumper, or a Clan Castle troop's jump (ENABLE_DEFENDING_ALLIANCE_TROOP_JUMP).
    pub fn jumps(&self) -> bool {
        self.spec.ignores_walls || self.jumps
    }

    /// The defending unit that put it down, if one did.
    pub fn owner(&self) -> Option<usize> {
        self.owner
    }

    fn with_role(mut self, role: DefenderRole) -> Self {
        self.role = role;
        self
    }

    /// Whether attacking units can target it now (in play and not made untargetable).
    pub fn targetable(&self, now: i64) -> bool {
        self.in_play(now) && self.fx.untargetable_until <= now
    }

    fn in_play(&self, now: i64) -> bool {
        self.alive && self.appears.is_some_and(|t| t <= now)
    }
}

/// `pos` moved `distance` straight away from `from`; with `from` at `pos` itself, toward +y (the grid's row order, so
/// only a push with no direction at all depends on how the base is turned).
fn push_away(pos: Pos, from: Pos, distance: i64) -> Pos {
    let d = isqrt(dist2(from, pos));
    if d == 0 {
        Pos { x: pos.x, y: pos.y + distance }
    } else {
        Pos { x: pos.x + (pos.x - from.x) * distance / d, y: pos.y + (pos.y - from.y) * distance / d }
    }
}

/// Move `speed` units a second along `path` (next cell last), then straight on to `goal`: speed x TICK_MS / 1000 units
/// this tick, `carry` keeping the remainder (thousandths of a unit) for the next.
fn advance(pos: &mut Pos, carry: &mut i64, speed: i64, path: &mut Vec<usize>, goal: Pos) {
    let total = speed * rules::TICK_MS + *carry;
    *carry = total % rules::MS_PER_SECOND;
    let mut budget = total / rules::MS_PER_SECOND;
    while budget > 0 {
        let waypoint = path.last().map_or(goal, |&c| path::center_of(c));
        let d = isqrt(dist2(*pos, waypoint));
        if d > budget {
            *pos = step_toward(*pos, waypoint, budget);
            break;
        }
        *pos = waypoint;
        budget -= d;
        if path.pop().is_none() {
            break;
        }
    }
}

/// A spell on the ground, pulsing every `spell.interval` ticks. Defense areas (Spell Tower, trap spells) act on
/// attacking troops in pulse_areas; attack areas (casts, ability spells, auras) go to the track files.
#[derive(Clone)]
struct Area {
    spell: Arc<SpellSpec>,
    center: Pos,
    next: i64,
    hits_left: i64,
    side: Side,
    /// The attacking unit that carries or cast it (an ability's spell), for DoesNotAffectOwner and auras.
    owner: Option<usize>,
    /// The (unit, ability index) it belongs to: it ends when that ability ends.
    bound: Option<(usize, usize)>,
    /// An aura: it moves with `owner` (rules::AURA_FOLLOWS_OWNER); move_auras says when it goes.
    follow: bool,
    /// Camp or Clan Castle, for a plan's cast; None for spells from abilities.
    source: Option<SpellSource>,
    /// Which attacking cast this is (1, 2, ... in casting order; 0 for defensive spells), so a track can tell two casts
    /// of one spell at one spot and tick apart (each Clone keeps its own DuplicateHousing).
    serial: u64,
}

#[derive(Clone)]
pub struct Trap {
    pub spec: Arc<TrapSpec>,
    pub center: Pos,
    pub armed: bool,
}

#[derive(Clone)]
struct Shot {
    lands: i64,
    target: usize,
    at: Pos,
    damage: i64,
    permil_hp: i64,
    splash: i64,
    ground: bool,
    air: bool,
    tracks: bool,
    chain: Option<Chain>,
    cone: Option<Cone>,
    push: Option<Push>,
    poison: Option<PoisonOnHit>,
    /// Where the shot came from, for the direction of a cone.
    origin: Pos,
    /// What fired it, for shields that cover only some damage.
    source: Source,
    /// A HitSpell cast where it lands: a shell (defense track, rules::SHELL_DAMAGE_WITH_HIT_SPELL).
    spell: Option<Arc<SpellSpec>>,
    /// Percent of its damage an attacking hero takes (HeroDamageMultiplier, rules::DEFENSE_HERO_DAMAGE_MULTIPLIER).
    hero_pct: i64,
    /// The defending unit that fired it, for its hits' hero multiplier, frost and poison (the defending track).
    by: Option<usize>,
}

impl Shot {
    /// A shot with no chain, cone or knockback.
    #[allow(clippy::too_many_arguments)]
    fn plain(lands: i64, target: usize, at: Pos, damage: i64, splash: i64, ground: bool, air: bool, tracks: bool) -> Self {
        Shot {
            lands,
            target,
            at,
            damage,
            permil_hp: 0,
            splash,
            ground,
            air,
            tracks,
            chain: None,
            cone: None,
            push: None,
            poison: None,
            origin: at,
            source: Source::Defense,
            spell: None,
            hero_pct: 100,
            by: None,
        }
    }

    fn from(mut self, source: Source) -> Self {
        self.source = source;
        self
    }
}

/// A travelling Air Sweeper shockwave.
#[derive(Clone)]
struct Wave {
    start: i64,
    origin: Pos,
    dir: (f64, f64),
    range: i64,
    sweep: crate::spec::Sweep,
    ground: bool,
    air: bool,
    pushed: Vec<usize>,
}

#[derive(Clone)]
struct Blast {
    lands: i64,
    at: Pos,
    damage: i64,
    radius: i64,
    /// The extended unit whose death blast it is (its damage passes the hits track's death_damage); None for plain troops.
    owner: Option<usize>,
    /// The unit whose death blast it is, plain or extended.
    unit: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    Deployed {
        tick: i64,
        troop: String,
        id: usize,
    },
    Destroyed {
        tick: i64,
        building: String,
        index: usize,
        percent: u32,
    },
    Revealed {
        tick: i64,
        building: String,
        index: usize,
    },
    TroopDied {
        tick: i64,
        troop: String,
        id: usize,
    },
    TrapFired {
        tick: i64,
        trap: String,
        index: usize,
    },
    DefenderAppeared {
        tick: i64,
        unit: String,
        id: usize,
    },
    DefenderDied {
        tick: i64,
        unit: String,
        id: usize,
    },
    /// A hero came onto the field (its Deployed event follows); `id` is its troop index.
    HeroDeployed {
        tick: i64,
        hero: String,
        id: usize,
    },
    /// An ability of attacking unit `id` started (`ended` false) or ended (`ended` true).
    Ability {
        tick: i64,
        unit: String,
        ability: String,
        id: usize,
        ended: bool,
    },
    /// A plan's spell landed on the field, at tile coordinates.
    SpellCast {
        tick: i64,
        spell: String,
        x: f64,
        y: f64,
        source: SpellSource,
    },
    /// A siege machine let its Clan Castle troops out.
    SiegeOpened {
        tick: i64,
        siege: String,
        id: usize,
    },
    /// Clan Castle troops came onto the field (deploy_cc or a siege machine).
    CcReleased {
        tick: i64,
        count: usize,
    },
}

/// A scripted attack: troops placed at map tiles (layout coordinates, may lie outside 0..44) on given ticks (the
/// original `deploys`), and optionally the army brought (`army`) and typed actions (`actions`) that use it.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct Plan {
    #[serde(default)]
    pub deploys: Vec<Deploy>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub army: Option<Loadout>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<Action>,
    /// Seed for the battle's random choices (Battle::seed), so a plan replays the battle it came from; None keeps the
    /// battle's own (0 unless set).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u64>,
    /// The attacker's "Automatically use Abilities on KO" setting (rules::AUTO_ABILITIES_ON_KO, its default when None):
    /// whether a hero about to be knocked out uses its unused ability. The last plan scheduled with one sets it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_abilities_on_ko: Option<bool>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Deploy {
    pub tick: i64,
    pub troop: String,
    #[serde(default)]
    pub level: Option<usize>,
    #[serde(default = "one")]
    pub count: usize,
    pub x: f64,
    pub y: f64,
}

fn one() -> usize {
    1
}

#[derive(Debug, Clone, Serialize)]
pub struct Outcome {
    pub ticks: i64,
    pub percent: u32,
    pub stars: u32,
    pub town_hall_destroyed: bool,
    pub events: Vec<Event>,
}

/// Plays one plan on a base as the `cocsim` command does: a battle `seed`, when given, is set before the plan is
/// scheduled and takes the place of the plan's own `seed` (without one the plan's seed, else 0, is used); then the
/// battle runs to its end. Returns the outcome and every warning, from reading the base, scheduling the plan and the
/// battle itself. An error is a base the battle cannot read or a plan it cannot schedule (a troop the export lacks).
pub fn play_plan(data: &GameData, layout: &Layout, plan: &Plan, seed: Option<u64>) -> Result<(Outcome, Vec<String>), String> {
    let mut battle = Battle::new(data, layout)?;
    match seed {
        Some(s) => {
            battle.seed(s);
            battle.schedule(data, &Plan { seed: Some(s), ..plan.clone() })?;
        }
        None => battle.schedule(data, plan)?,
    }
    while !battle.finished() {
        battle.step();
    }
    let outcome = battle.outcome();
    Ok((outcome, battle.warnings))
}

/// Target building, reach and wall handling: everything a cached path field depends on besides terrain.
type FieldKey = (usize, i64, path::Walls);

/// Goal spot (path::spot_of), reach and wall handling of a cached route field for a unit chasing a unit.
type ChaseKey = (usize, i64, path::Walls);

/// One battle. Clone it to reuse a set-up battle (layout read, plan scheduled) many times: a clone is independent
/// and runs exactly as the original would.
#[derive(Clone)]
pub struct Battle {
    pub tick: i64,
    pub buildings: Vec<Building>,
    pub troops: Vec<Troop>,
    pub traps: Vec<Trap>,
    pub defenders: Vec<Defender>,
    pub events: Vec<Event>,
    pub warnings: Vec<String>,
    /// Keep the battle going while nothing is left to happen (an agent will schedule more); it still ends at the
    /// time limit or at 100%.
    pub hold_open: bool,
    shots: Vec<Shot>,
    blasts: Vec<Blast>,
    waves: Vec<Wave>,
    areas: Vec<Area>,
    springs: Vec<(i64, usize)>,
    /// Commands by tick (FIFO within a tick); those before `next_command` have been applied.
    queue: Vec<(i64, Command)>,
    next_command: usize,
    /// Hero abilities waiting for a condition.
    watches: Vec<Watch>,
    /// Specs resolved from the export when plans were scheduled.
    armory: Arc<Armory>,
    /// The loadout's heroes, by slot.
    heroes: Vec<HeroSlot>,
    reserve: Reserve,
    /// Whether a plan has set the army (later armies are ignored).
    army_set: bool,
    /// The attacker's "Automatically use Abilities on KO" setting (Plan::auto_abilities_on_ko).
    auto_abilities_on_ko: bool,
    /// Attacking projectiles in flight.
    missiles: Vec<Missile>,
    /// Destroyed buildings whose rubble a summon has consumed (ConsumeDebrisOnSummon, troop-rows track).
    rubble_used: Vec<usize>,
    /// Indices of troops with an extension, in troop-index order (ensure_ext inserts in place).
    ext_units: Vec<usize>,
    /// Attacking spell areas made so far (Area::serial of the last one).
    areas_cast: u64,
    /// Housing space of attacking units that have died, and that the player has deployed.
    housing_died: i64,
    housing_deployed: i64,
    /// Housing space of attacking units come onto the field, as WakeUpSpace counts it (defense track).
    wake_housing: i64,
    /// Knockbacks from shells that land after their HitSpell's first pulse (rules::SHELL_PUSH_AFTER_SPELL_PULSE): where
    /// each landed, where it was fired from, its push and the layers it hits.
    shell_pushes: Vec<(Pos, Pos, Push, bool, bool)>,
    /// Last tick an effect on a building or defender needs per-tick work (defender poison).
    fx_until: i64,
    /// Warnings already given once (see warn_once).
    warned: BTreeSet<String>,
    /// How far outside the map spells may be cast, position units.
    cast_margin: i64,
    /// The export's globals table, for globals a track reads while the battle runs.
    globals: Globals,
    counted: usize,
    destroyed: usize,
    town_hall: Option<usize>,
    reveal_percent: u32,
    grid: Grid,
    fields: HashMap<FieldKey, (u64, Arc<Vec<u32>>)>,
    target_list: usize,
    rng: Rng,
    /// Routes for units chasing units: goal cell, reach and wall handling.
    chase_fields: HashMap<ChaseKey, (u64, Arc<Vec<u32>>)>,
    retaliation_radius: i64,
}

impl Battle {
    pub fn new(data: &GameData, layout: &Layout) -> Result<Self, String> {
        let mut specs: HashMap<(String, bool, Option<String>, usize), Arc<BuildingSpec>> = HashMap::new();
        let mut buildings = Vec::new();
        let mut traps = Vec::new();
        let mut defenders: Vec<Defender> = Vec::new();
        let cc_radius = data.global_int("CLAN_CASTLE_RADIUS").unwrap_or(rules::DEFAULT_CLAN_CASTLE_RADIUS_TILES) * TILE;
        let mut skipped: HashMap<String, usize> = HashMap::new();
        let mut warnings = Vec::new();
        // Buildings that can be supercharged (MiniLevels): the layouts carry no supercharge level (rules::SUPERCHARGES_UNKNOWN).
        let mut supercharges = 0;
        for p in &layout.buildings {
            // The placement's level when the export has that row (Placement::level, a layout's levels map), else the
            // export's highest.
            let mut level_of = |section: Section, name: &str| -> Option<usize> {
                let l = p.level?;
                if data.row(section, name, Some(l)).is_ok() {
                    return Some(l);
                }
                warnings.push(format!("{name} at ({}, {}): level {l} is not in the export, its highest level used", p.x, p.y));
                None
            };
            if p.id == crate::layout::HERO_BANNER {
                match p.mode.as_deref().and_then(|m| data.hero_named(m)) {
                    Some(hero) => {
                        let level = level_of(Section::Heroes, &hero);
                        let row = data.row(Section::Heroes, &hero, level)?;
                        let mut spec = DefenderSpec::from_row(data, &hero, row);
                        spec.gaps.retain(|g| !(rules::HERO_ROW_AURA_IS_VISUAL && g == "AuraSpell"));
                        // rules note HERO_ALERT_RADIUS_IS_DEFENSIVE: a defending hero waits at its banner.
                        if row.int("PatrolRadius") > 0 {
                            spec.gaps.push("PatrolRadius on defense (it waits at its banner)".into());
                        }
                        // rules note DEFENDING_HERO_LOADOUT: the client's defending hero is the defender's saved one, at
                        // the level the layout gives (Placement::level); the equipment it wears adds nothing on defense,
                        // so its pieces are only checked against the export.
                        for piece in p.equipment.iter().flatten() {
                            if let Some(why) = Self::unwearable(data, &hero, piece) {
                                warnings.push(format!("{hero} at ({}, {}): equipment {} {why}", p.x, p.y, piece.name));
                            }
                        }
                        match (p.level.is_some(), p.equipment.is_some()) {
                            (true, true) => {}
                            (true, false) => spec.gaps.push("equipment on defense (a layout names no equipment: none worn)".into()),
                            (false, true) => spec.gaps.push("level on defense (a layout names no hero level: top level)".into()),
                            (false, false) => {
                                spec.gaps.push("equipment on defense (a layout names no hero level or equipment: top level, none worn)".into())
                            }
                        }
                        if let Some(pet) = &p.pet {
                            spec.gaps.push(format!("pet {} on defense", pet.name));
                        }
                        let spec = Arc::new(spec);
                        let half = rules::HERO_BANNER_TILES * TILE / 2;
                        defenders
                            .push(Defender::new(spec, Pos { x: p.x * TILE + half, y: p.y * TILE + half }, Some(0)).with_role(DefenderRole::Hero));
                    }
                    None => warnings.push(format!("hero-banner at ({}, {}): no hero for mode {:?}", p.x, p.y, p.mode)),
                }
                continue;
            }
            let name = match data.resolve(&p.id) {
                Some((Section::Buildings, name)) => name,
                Some((_, name)) => {
                    let level = level_of(Section::Traps, &name);
                    let mut spec = TrapSpec::from_row(data, &name, data.row(Section::Traps, &name, level)?);
                    if spec.kind == TrapKind::Spawner {
                        let air = p.mode.as_deref() == Some(rules::SKELETON_AIR_MODE);
                        (spec.ground, spec.air) = (!air, air);
                    }
                    if let TrapKind::Unsupported(why) = spec.kind {
                        *skipped.entry(format!("{name} ({why}: not simulated yet)")).or_default() += 1;
                    } else {
                        let half = spec.size * TILE / 2;
                        traps.push(Trap { center: Pos { x: p.x * TILE + half, y: p.y * TILE + half }, armed: true, spec: Arc::new(spec) });
                    }
                    continue;
                }
                None => {
                    *skipped.entry(format!("{} (no building or trap of that name in the export)", p.id)).or_default() += 1;
                    continue;
                }
            };
            let row = data.row(Section::Buildings, &name, level_of(Section::Buildings, &name))?;
            supercharges += usize::from(row.get("MiniLevels").is_some());
            // A building whose levels unlock weapon modes (Spell Tower) takes its weapon from the weapons table.
            let first_mode = data.row(Section::Buildings, &name, Some(1))?.text("UnlockWeaponMode").map(str::to_string);
            // A Crafting Station builds the seasonal defense its mode names, from that archetype's tables.
            let seasonal = row
                .flag("SeasonalDefense")
                .then(|| {
                    let archetype = p.mode.as_deref().and_then(|m| rules::SEASONAL_MODES.iter().find(|(mode, _)| *mode == m)).map(|(_, a)| *a);
                    if archetype.is_none() {
                        warnings.push(format!("{name} at ({}, {}): crafted defense {:?} not simulated", p.x, p.y, p.mode));
                    }
                    archetype
                })
                .flatten();
            let (alt, weapon) = if let Some(first) = first_mode {
                let weapon = match p.mode.as_deref() {
                    Some(mode) => data.weapon_for_mode(&name, mode).or_else(|| {
                        warnings.push(format!("{name} at ({}, {}): mode '{mode}' has no weapon in the export, {first} used", p.x, p.y));
                        Some(first.clone())
                    }),
                    None if rules::DEFAULT_WEAPON_MODE_IS_FIRST_UNLOCKED => Some(first),
                    None => None,
                };
                (false, weapon)
            } else if seasonal.is_some() || row.flag("HousesGuardians") {
                // A Town Hall's mode picks its guardian (housed_defenders), not an attack mode.
                (false, None)
            } else {
                let alt = p.alternate_mode().unwrap_or_else(|why| {
                    warnings.push(format!("{name} at ({}, {}): {why}", p.x, p.y));
                    false
                });
                (alt, None)
            };
            let key = (name.clone(), alt, weapon.clone().or(seasonal.map(str::to_string)), row.level());
            let spec = match specs.get(&key) {
                Some(s) => s.clone(),
                None => {
                    let weapon_row = weapon.as_deref().and_then(|w| data.weapon(w, row.level()));
                    let s = match seasonal.and_then(|a| Self::crafted_row(data, row, a)) {
                        Some(merged) => {
                            let merged = [merged];
                            BuildingSpec::from_row(data, &format!("{name} ({})", seasonal.unwrap()), crate::data::Row::of(&merged), false, None)
                        }
                        None => BuildingSpec::from_row(data, &name, row, alt, weapon_row),
                    };
                    let s = Arc::new(s);
                    specs.insert(key, s.clone());
                    s
                }
            };
            if spec.weapon.as_ref().is_some_and(|w| w.cone_degrees > 0) && p.facing.is_none() {
                warnings.push(format!(
                    "{name} at ({}, {}): facing unknown, so its {}-degree firing cone is ignored",
                    p.x,
                    p.y,
                    spec.weapon.as_ref().unwrap().cone_degrees
                ));
            }
            let inset = (spec.size - spec.solid) * TILE / 2;
            let (x0, y0) = (p.x * TILE + inset, p.y * TILE + inset);
            let solid = Rect { x0, y0, x1: x0 + spec.solid * TILE, y1: y0 + spec.solid * TILE };
            buildings.push(Building {
                tile: (p.x, p.y),
                solid,
                center: Pos { x: p.x * TILE + spec.size * TILE / 2, y: p.y * TILE + spec.size * TILE / 2 },
                hp: spec.hp,
                alive: true,
                revealed: !spec.hidden,
                facing: p.facing.map(rules::facing_vector),
                boost_until: 0,
                boost_pct: 0,
                invisible_until: 0,
                next_shot: 0,
                burst_left: 0,
                targets: Vec::new(),
                on_target: 0,
                awake_at: if spec.wake_space > 0 { i64::MAX } else { 0 },
                fx: Effects::default(),
                tags: Vec::new(),
                spec,
            });
            let (index, center) = (buildings.len() - 1, buildings[buildings.len() - 1].center);
            Self::housed_defenders(data, p, &row, index, center, cc_radius, &mut defenders, &mut warnings)?;
        }
        let mut skipped: Vec<_> = skipped.into_iter().collect();
        skipped.sort();
        warnings.extend(skipped.into_iter().map(|(what, n)| format!("skipped {n}x {what}")));
        let mut gaps: Vec<(String, usize)> = Vec::new();
        for b in &buildings {
            for gap in &b.spec.gaps {
                let what = format!("{} {gap}", b.spec.name);
                match gaps.iter_mut().find(|(w, _)| *w == what) {
                    Some((_, n)) => *n += 1,
                    None => gaps.push((what, 1)),
                }
            }
        }
        gaps.sort();
        warnings.extend(gaps.into_iter().map(|(what, n)| format!("not simulated: {what} ({n}x)")));
        let mut unit_gaps: Vec<(String, usize)> = Vec::new();
        for d in &defenders {
            for gap in &d.spec.gaps {
                let what = format!("{} {gap}", d.spec.name);
                match unit_gaps.iter_mut().find(|(w, _)| *w == what) {
                    Some((_, n)) => *n += 1,
                    None => unit_gaps.push((what, 1)),
                }
            }
        }
        unit_gaps.sort();
        warnings.extend(unit_gaps.into_iter().map(|(what, n)| format!("not simulated: {what} ({n}x)")));
        if supercharges > 0 {
            warnings.push(format!("not simulated: supercharge levels (MiniLevels), which layouts do not give ({supercharges}x)"));
        }
        let counted = buildings.iter().filter(|b| !b.spec.is_wall()).count();
        let town_hall = buildings.iter().position(|b| b.spec.class == "Town Hall");
        let reveal_percent = data.global_int("HIDDEN_BUILDING_APPEAR_DESTRUCTION_PERCENTAGE").unwrap_or(50) as u32;
        let mut grid = Grid::new(data.global_int("WALL_COST_BASE").map_or(rules::DEFAULT_WALL_COST, |v| v as u32));
        for (k, b) in buildings.iter().enumerate() {
            if b.spec.is_wall() {
                grid.place(&b.solid, Terrain::Wall(k));
            } else if b.revealed {
                grid.place(&b.solid, Terrain::Blocked);
            }
        }
        Ok(Battle {
            tick: 0,
            buildings,
            troops: Vec::new(),
            traps,
            defenders,
            events: Vec::new(),
            warnings,
            hold_open: false,
            shots: Vec::new(),
            blasts: Vec::new(),
            waves: Vec::new(),
            areas: Vec::new(),
            springs: Vec::new(),
            queue: Vec::new(),
            next_command: 0,
            watches: Vec::new(),
            armory: Arc::new(Armory::default()),
            heroes: Vec::new(),
            reserve: Reserve::default(),
            army_set: false,
            auto_abilities_on_ko: rules::AUTO_ABILITIES_ON_KO,
            missiles: Vec::new(),
            rubble_used: Vec::new(),
            ext_units: Vec::new(),
            areas_cast: 0,
            housing_died: 0,
            housing_deployed: 0,
            wake_housing: 0,
            shell_pushes: Vec::new(),
            fx_until: 0,
            warned: BTreeSet::new(),
            cast_margin: command::cast_margin(data),
            globals: data.globals(),
            counted,
            destroyed: 0,
            town_hall,
            reveal_percent,
            grid,
            fields: HashMap::new(),
            target_list: data.global_int("TARGET_LIST_SIZE").map_or(rules::DEFAULT_TARGET_LIST_SIZE, |v| v as usize),
            rng: Rng::new(0),
            chase_fields: HashMap::new(),
            retaliation_radius: data.global_int("CHAR_VS_CHAR_RADIUS_FOR_ATTACKER").unwrap_or(rules::DEFAULT_RETALIATION_TILES) * TILE,
        })
    }

    /// Seed for the game's random choices (a Super Wizard Tower's RandomizeTarget); the default is 0.
    pub fn seed(&mut self, seed: u64) {
        self.rng = Rng::new(seed);
    }

    /// The reported destruction percent (rules::destruction_percent).
    pub fn percent(&self) -> u32 {
        destruction_percent(self.destroyed, self.counted)
    }

    /// The percent the battle's own thresholds compare (rules::threshold_percent), here when hidden buildings appear.
    fn threshold_percent(&self) -> u32 {
        rules::threshold_percent(self.destroyed, self.counted)
    }

    /// Stars so far (rules::stars).
    pub fn stars(&self) -> u32 {
        rules::stars(self.destroyed, self.counted, self.town_hall_destroyed())
    }

    fn town_hall_destroyed(&self) -> bool {
        self.town_hall.is_some_and(|t| !self.buildings[t].alive)
    }

    /// The export's globals table (read a global by name: `globals().int("X")`, `flag`, `pairs`, `row`).
    pub fn globals(&self) -> &Globals {
        &self.globals
    }

    /// The time limit is reached, everything is destroyed, or (unless `hold_open`) nothing is left to happen: no
    /// command waiting before the time limit, and nothing of the attacker's in flight or on the ground (its missiles,
    /// death blasts and spells) once no attacking unit that can destroy anything is alive. The defense's shots,
    /// sweeper waves, springs and spells cannot change the result then, so they do not hold the battle open (they
    /// would forever against healers that heal each other).
    pub fn finished(&self) -> bool {
        self.tick >= BATTLE_TICKS
            || (self.counted > 0 && self.destroyed == self.counted)
            || (!self.hold_open
                && self.queue[self.next_command..].iter().all(|c| c.0 >= BATTLE_TICKS)
                && self.missiles.is_empty()
                && self.blasts.is_empty()
                && self.areas.iter().all(|a| a.side != Side::Attack)
                && !self.attackers_left())
    }

    /// Whether a living attacking unit keeps the battle going: any but those that can never destroy anything
    /// (TroopSpec::harmless: healers that leave nothing behind, rules::HEALERS_ALONE_END_THE_BATTLE).
    pub fn attackers_left(&self) -> bool {
        self.troops.iter().any(|t| t.alive && !t.spec.harmless())
    }

    pub fn run(mut self) -> Outcome {
        while !self.finished() {
            self.step();
        }
        self.outcome()
    }

    pub fn outcome(&self) -> Outcome {
        Outcome {
            ticks: self.tick,
            percent: self.percent(),
            stars: self.stars(),
            town_hall_destroyed: self.town_hall_destroyed(),
            events: self.events.clone(),
        }
    }

    pub fn step(&mut self) {
        let now = self.tick;
        self.apply_due(now);
        if !self.ext_units.is_empty() {
            self.status_tick();
            self.abilities_tick();
        }
        if !self.ext_units.is_empty() || self.fx_until > now {
            self.periodic_tick();
        }
        for i in 0..self.troops.len() {
            self.troop_act(i);
        }
        self.defenders_act();
        self.traps_act();
        for b in 0..self.buildings.len() {
            self.defense_act(b);
        }
        self.land_shots();
        if !self.missiles.is_empty() {
            self.land_missiles();
        }
        self.move_waves();
        self.pulse_areas();
        if !self.shell_pushes.is_empty() {
            self.push_after_pulses();
        }
        self.land_blasts();
        if self.threshold_percent() >= self.reveal_percent {
            for b in 0..self.buildings.len() {
                if self.buildings[b].alive && !self.buildings[b].revealed {
                    self.reveal(b);
                }
            }
        }
        self.tick += 1;
    }

    /// How close a troop must get to a solid base. Never less than half a cell, so a route's last cell is in reach.
    fn reach(spec: &TroopSpec) -> i64 {
        spec.range.max(path::CELL / 2)
    }

    /// Path costs from every cell to the cells within `reach` of building `b`, cached until the terrain changes.
    fn field(&mut self, b: usize, reach: i64, walls: path::Walls) -> Arc<Vec<u32>> {
        let key = (b, reach, walls);
        if let Some((version, f)) = self.fields.get(&key) {
            if *version == self.grid.version {
                return f.clone();
            }
        }
        let solid = self.buildings[b].solid;
        let f = Arc::new(self.grid.field_with(|p| solid.dist2_to(p) <= reach * reach, walls));
        self.fields.insert(key, (self.grid.version, f.clone()));
        f
    }

    /// Choose a target. Candidates are standing, visible buildings of the troop's PreferedTargetBuilding while any
    /// remain (rules::TRAINED_PREFERRED_BUILDING_BY_NAME), else of its preferred class while any remain, otherwise any
    /// non-wall building. Flyers and underground troops take the nearest; walkers compare the
    /// TARGET_LIST_SIZE nearest by path cost, walls included in that cost. A Wall Breaker first looks for a building
    /// to break in to (rules::WALL_BREAKER_BREAKS_INTO_BUILDINGS, Battle::break_in_target).
    fn retarget(&mut self, i: usize) {
        let spec = self.troops[i].spec.clone();
        let pos = self.troops[i].pos;
        let now = self.tick;
        let (reach, walls) = (self.unit_reach(i), self.walls_of(i));
        // A status may replace the preferred class for a while (Status::prefer).
        let prefer: Option<String> = self.troops[i].ext.as_ref().and_then(|e| e.status.prefer.as_ref().filter(|p| p.1 > now).map(|p| p.0.clone()));
        if prefer.is_none() && self.breaks_in(i) && self.break_in_target(i) {
            return;
        }
        let class = prefer.as_deref().or(spec.preferred_class.as_deref());
        let pick = |want: &dyn Fn(&Building) -> bool| -> Vec<usize> {
            let mut v: Vec<usize> = (0..self.buildings.len())
                .filter(|&k| {
                    let b = &self.buildings[k];
                    b.alive && b.revealed && b.targetable(now) && want(b)
                })
                .collect();
            v.sort_by_key(|&k| (self.buildings[k].solid.dist2_to(pos), k));
            v
        };
        let named = spec.preferred_building.as_deref().filter(|_| self.keeps_to_named_building(i));
        let mut candidates = named.map(|n| pick(&|b| b.spec.name == n)).unwrap_or_default();
        if candidates.is_empty() {
            candidates = class.map(|c| pick(&|b| b.counts_as(c, now))).unwrap_or_default();
        }
        if candidates.is_empty() {
            candidates = pick(&|b| !b.spec.is_wall());
        }
        self.troops[i].in_range = false;
        self.troops[i].path.clear();
        self.troops[i].wall = None;
        if spec.flying || spec.underground {
            self.troops[i].target = candidates.first().copied();
            return;
        }
        candidates.truncate(self.target_list);
        let mut best: Option<(u32, usize, Arc<Vec<u32>>)> = None;
        for k in candidates {
            let f = self.field(k, reach, walls);
            let cost = f[path::start_cell(pos, &f, self.buildings[k].center)];
            if best.as_ref().is_none_or(|b| cost < b.0) {
                best = Some((cost, k, f));
            }
        }
        self.troops[i].target = best.as_ref().map(|b| b.1);
        if let Some((_, _, f)) = best {
            self.route(i, &f);
        }
    }

    /// Follow the field from the troop's cell. If the route crosses a wall, stop before it and attack the wall.
    fn route(&mut self, i: usize, field: &[u32]) {
        let toward = self.troops[i].target.map_or(self.troops[i].pos, |b| self.buildings[b].center);
        let start = path::start_cell(self.troops[i].pos, field, toward);
        let walls = self.walls_of(i);
        let ignore = walls.ignored();
        let mut cells =
            if field[start] == UNREACHABLE { Vec::new() } else { self.grid.descend_with(field, start, walls, self.troops[i].pos, toward) };
        let mut wall = None;
        if !ignore {
            if let Some(at) = cells.iter().position(|&c| matches!(self.grid.at(c), Terrain::Wall(_))) {
                if let Terrain::Wall(w) = self.grid.at(cells[at]) {
                    wall = Some(w);
                }
                cells.truncate(at);
                // A Wall Breaker at a wall line hits the piece that faces its building (rules::WALL_BREAKER_HITS_WALL_FACING_TARGET).
                if let (Some(w), Some(target)) = (wall, self.troops[i].target) {
                    if rules::WALL_BREAKER_HITS_WALL_FACING_TARGET && self.breaks_in(i) && !self.buildings[target].spec.is_wall() {
                        let stop = cells.last().map_or(self.troops[i].pos, |&c| path::center_of(c));
                        wall = Some(self.wall_facing(w, stop, self.unit_reach(i), self.buildings[target].center));
                    }
                }
            }
        }
        let mut cells = self.grid.smooth(self.troops[i].pos, &cells, ignore);
        cells.reverse();
        self.troops[i].path = cells;
        self.troops[i].wall = wall;
        self.troops[i].in_range = false;
    }

    fn troop_act(&mut self, i: usize) {
        if !self.troops[i].alive {
            return;
        }
        if self.tick < self.troops[i].poison_until {
            self.damage_troop(i, self.troops[i].poison_per_tick, Source::Poison);
            if !self.troops[i].alive {
                return;
            }
        }
        let special = self.troops[i].ext.is_some();
        if special && self.special_behaviour(i) {
            return;
        }
        // A healer (negative DPS) heals attacking units instead of attacking (summons track).
        if self.troops[i].spec.damage < 0 && self.healer_turn(i) {
            return;
        }
        // A unit keeping to its PreferedTargetBuilding leaves defending units alone meanwhile.
        let named = self.troops[i].spec.preferred_building.is_some() && self.keeps_to_named_building(i);
        if self.troops[i].spec.retaliates && !named && (!special || self.may_fight_defenders(i)) && self.troop_fights(i) {
            return;
        }
        let now = self.tick;
        if self.waits_out_hit(i) {
            return;
        }
        let stale = named
            && self.troops[i].target.is_some_and(|b| self.troops[i].spec.preferred_building.as_deref() != Some(self.buildings[b].spec.name.as_str()));
        if stale || !self.troops[i].target.is_some_and(|b| self.buildings[b].alive && self.buildings[b].targetable(now)) {
            self.retarget(i);
        } else if let Some(w) = self.troops[i].wall {
            // REMEMBER_ORIGINAL_TARGET: once the wall in the way falls, keep the target and route again.
            if !self.buildings[w].alive {
                self.reroute(i);
                // A Wall Breaker whose building is now open to it, with no wall left on the way, looks for another
                // (once, as its wall falls: with no wall left to break it then attacks what it chose).
                if self.troops[i].wall.is_none() && self.troops[i].target.is_some_and(|b| !self.buildings[b].spec.is_wall()) && self.breaks_in(i) {
                    self.retarget(i);
                }
            }
        }
        let Some(target) = self.troops[i].target else { return };
        let object = self.troops[i].wall.unwrap_or(target);
        let (goal, solid) = (self.buildings[object].center, self.buildings[object].solid);
        let reach = self.unit_reach(i);
        let speed = self.unit_speed(i, now);
        {
            let troop = &mut self.troops[i];
            let gap = if rules::RANGE_TO_SOLID_EDGE { solid.dist2_to(troop.pos) } else { dist2(goal, troop.pos) };
            if gap > reach * reach {
                troop.in_range = false;
                advance(&mut troop.pos, &mut troop.carry, speed, &mut troop.path, goal);
                return;
            }
            if !troop.in_range {
                troop.in_range = true;
                troop.next_hit = now + troop.spec.first_hit_delay;
            }
            if now < troop.next_hit {
                return;
            }
        }
        if special && !self.can_attack(i) {
            return;
        }
        let interval = self.unit_interval(i, now);
        let troop = &mut self.troops[i];
        troop.next_hit = now + interval;
        troop.attacks += 1;
        let spec = troop.spec.clone();
        if special {
            self.note_target(i, Target::Building(object));
        }
        let own = if special { self.own_damage(i) } else { spec.damage };
        if !(special && self.attack_override(i, Target::Building(object))) {
            let center = if spec.splash_on_self { self.troops[i].pos } else { goal };
            let hit: Vec<usize> = if spec.splash > 0 {
                (0..self.buildings.len())
                    .filter(|&k| {
                        let s = &self.buildings[k];
                        s.alive && s.revealed && s.solid.dist2_to(center) <= spec.splash * spec.splash
                    })
                    .collect()
            } else {
                vec![object]
            };
            for k in hit {
                let b = &self.buildings[k].spec;
                let mut damage = spec.damage_on(own, b);
                if spec.storage_damage_pct < 100 && b.is_storage() {
                    damage = damage * spec.storage_damage_pct / 100;
                }
                if !special {
                    self.plain_hit(i, Target::Building(k), damage);
                    continue;
                }
                let damage = self.outgoing_damage(i, damage, Target::Building(k));
                if damage >= 0 || !rules::NEGATIVE_DAMAGE_SPARES_TARGETS {
                    self.damage_building(k, damage);
                }
            }
        }
        if special {
            self.troop_row_hit(i, Target::Building(object));
            self.after_attack(i, Target::Building(object));
        }
        if spec.attack_count > 0 && self.troops[i].attacks >= spec.attack_count && self.troops[i].alive {
            // A spent Wall Breaker still sets off its death blast (rules::SPENT_WALL_BREAKER_BLASTS).
            let blast = rules::SPENT_WALL_BREAKER_BLASTS && spec.prefers_walls() && !spec.siege;
            self.kill_troop(i, blast);
        }
    }

    /// A plain troop's hit of `damage` on `t`: at once, or after its Projectile's flight (rules::TROOP_HITS_TRAVEL).
    fn plain_hit(&mut self, i: usize, t: Target, damage: i64) {
        let travel = self.troops[i].spec.travel.filter(|_| rules::TROOP_HITS_TRAVEL);
        let Some(f) = travel else {
            match t {
                Target::Building(b) => self.damage_building(b, damage),
                Target::Defender(d) => self.damage_defender(d, damage),
                Target::Troop(u) => self.damage_troop(u, damage, Source::Own),
            }
            return;
        };
        let (from, at) = (self.troops[i].pos, self.target_pos(t));
        let lands = self.tick + f.ticks(isqrt(dist2(from, at)));
        self.launch(Missile {
            lands,
            owner: Some(i),
            ability: None,
            target: t,
            at,
            origin: from,
            tracks: f.tracks,
            damage,
            splash: 0,
            bounces_left: 0,
            hit: Vec::new(),
            spell: None,
            code: 0,
        });
    }

    /// How close the unit must get to its target: the spec's reach, or the status track's for an extended unit.
    fn unit_reach(&self, i: usize) -> i64 {
        if self.troops[i].ext.is_some() {
            self.reach_of(i)
        } else {
            Self::reach(&self.troops[i].spec)
        }
    }

    /// Movement speed now, position units a second.
    fn unit_speed(&self, i: usize, now: i64) -> i64 {
        if self.troops[i].ext.is_some() {
            self.move_speed(i)
        } else {
            self.troops[i].speed(now)
        }
    }

    /// Ticks to the next attack.
    fn unit_interval(&self, i: usize, now: i64) -> i64 {
        if self.troops[i].ext.is_some() {
            self.attack_interval(i)
        } else {
            self.troops[i].interval(now)
        }
    }

    /// Whether the unit crosses walls now: by its spec, or while a jump status lasts (Status::jumper_until).
    fn walls_ignored(&self, i: usize) -> bool {
        let t = &self.troops[i];
        t.spec.ignores_walls || t.ext.as_ref().is_some_and(|e| self.tick < e.status.jumper_until)
    }

    /// How the unit's routes to buildings treat walls: crossed while walls_ignored, at its own WallMovementCost for a
    /// pet that has one (rules::PET_WALL_MOVEMENT_COST_REPLACES_WALL_COST) or a Wall Breaker
    /// (rules::WALL_BREAKER_BREAKS_INTO_BUILDINGS), else at the grid's cost.
    fn walls_of(&self, i: usize) -> path::Walls {
        if self.walls_ignored(i) {
            return path::Walls::Ignore;
        }
        let t = &self.troops[i];
        let own = (rules::PET_WALL_MOVEMENT_COST_REPLACES_WALL_COST && matches!(t.kind(), Some(UnitKind::Pet { .. }))) || self.breaks_in(i);
        if own {
            if let Some(cost) = t.spec.columns.row().get("WallMovementCost").and_then(|v| v.as_i64()).filter(|&c| c > 0) {
                return path::Walls::costing(cost as u32);
            }
        }
        path::Walls::Cost
    }

    /// Whether unit `i` chooses its walls as a Wall Breaker does (rules::WALL_BREAKER_BREAKS_INTO_BUILDINGS): a walker
    /// that is no siege machine, whose PreferedTargetBuildingClass is Wall, not crossing walls just now.
    fn breaks_in(&self, i: usize) -> bool {
        let spec = &self.troops[i].spec;
        rules::WALL_BREAKER_BREAKS_INTO_BUILDINGS
            && spec.prefers_walls()
            && !spec.siege
            && !spec.flying
            && !spec.underground
            && !self.walls_ignored(i)
    }

    /// A Wall Breaker's target (rules::WALL_BREAKER_BREAKS_INTO_BUILDINGS): of the standing, visible non-wall buildings
    /// it reaches more cheaply by breaking walls (each at its WallMovementCost) than by walking around them, or cannot
    /// reach otherwise, the TARGET_LIST_SIZE nearest, then the one cheapest to reach. It heads for that building and
    /// attacks the first wall on its route. False when there is no such building, or its route crosses no wall after
    /// all; retarget then chooses as for any troop.
    fn break_in_target(&mut self, i: usize) -> bool {
        let (pos, now) = (self.troops[i].pos, self.tick);
        let (reach, walls) = (self.unit_reach(i), self.walls_of(i));
        let from: Vec<usize> = path::cells_at(pos).filter(|&c| self.grid.at(c) == Terrain::Open).collect();
        if from.is_empty() {
            return false;
        }
        // Costs from the unit to every cell (a step costs the same either way, and a goal cell is open).
        let at_unit = |p: Pos| from.contains(&path::cell_of(p));
        let breaking = self.grid.field_with(at_unit, walls);
        let walking = self.grid.field_with(at_unit, path::Walls::Block);
        let cheapest = |f: &[u32], b: &Building| {
            path::cells_within(&b.solid, reach).filter(|&c| self.grid.at(c) == Terrain::Open).map(|c| f[c]).min().unwrap_or(UNREACHABLE)
        };
        let mut behind: Vec<(i64, usize, u32)> = (0..self.buildings.len())
            .filter_map(|k| {
                let b = &self.buildings[k];
                if !(b.alive && b.revealed && b.targetable(now)) || b.spec.is_wall() {
                    return None;
                }
                let cost = cheapest(&breaking, b);
                (cost < cheapest(&walking, b)).then(|| (b.solid.dist2_to(pos), k, cost))
            })
            .collect();
        behind.sort_unstable();
        behind.truncate(self.target_list);
        let Some(&(_, k, _)) = behind.iter().min_by_key(|&&(_, k, cost)| (cost, k)) else { return false };
        let f = self.field(k, reach, walls);
        self.troops[i].target = Some(k);
        self.route(i, &f);
        // A route that crosses no wall after all (its start cell can differ) leaves the choice to the walls.
        self.troops[i].wall.is_some()
    }

    /// Of the standing walls within `reach` and one cell (half a tile) of `stop`, where a Wall Breaker's route meets wall
    /// `w`, the one whose centre is nearest its building's centre `toward` (rules::WALL_BREAKER_HITS_WALL_FACING_TARGET);
    /// `w` on a tie. The Wall Breaker walks on from `stop` until that piece is in reach.
    fn wall_facing(&self, w: usize, stop: Pos, reach: i64, toward: Pos) -> usize {
        let key = |k: usize| (dist2(self.buildings[k].center, toward), k != w, k);
        let near = reach + path::CELL;
        (0..self.buildings.len())
            .filter(|&k| {
                let b = &self.buildings[k];
                b.alive && b.spec.is_wall() && b.solid.dist2_to(stop) <= near * near
            })
            .min_by_key(|&k| key(k))
            .map_or(w, |k| if key(k) < key(w) { k } else { w })
    }

    /// Whether Wall Breaker `i`, waiting in reach to hit a wall that has fallen meanwhile, waits out its hit before it
    /// moves on (rules::WALL_BREAKER_WAITS_OUT_ITS_HIT).
    fn waits_out_hit(&self, i: usize) -> bool {
        let t = &self.troops[i];
        rules::WALL_BREAKER_WAITS_OUT_ITS_HIT
            && t.in_range
            && self.tick < t.next_hit
            && t.wall.or(t.target).is_some_and(|w| !self.buildings[w].alive && self.buildings[w].spec.is_wall())
            && self.breaks_in(i)
    }

    /// Route the unit to its current target again (after a move, a jump status or a wall falling).
    fn reroute(&mut self, i: usize) {
        let spec = &self.troops[i].spec;
        if let (Some(target), false) = (self.troops[i].target, spec.flying || spec.underground) {
            let (reach, walls) = (self.unit_reach(i), self.walls_of(i));
            let f = self.field(target, reach, walls);
            self.route(i, &f);
        }
    }

    /// Arm-and-trigger check for every armed trap, then springs whose fuse has run out.
    fn traps_act(&mut self) {
        let now = self.tick;
        for k in 0..self.traps.len() {
            if !self.traps[k].armed {
                continue;
            }
            let first = {
                let (spec, center) = (&self.traps[k].spec, self.traps[k].center);
                let mut inside: Vec<usize> = (0..self.troops.len())
                    .filter(|&t| {
                        let tr = &self.troops[t];
                        tr.alive
                            && (tr.spec.triggers_traps || tr.ext.is_some())
                            && (if tr.spec.flying { spec.air } else { spec.ground })
                            && dist2(center, tr.pos) <= spec.trigger_radius * spec.trigger_radius
                            && tr.sets_off_traps(now)
                            && (rules::TRAPS_SEE_UNTARGETABLE || tr.targetable(now))
                    })
                    .collect();
                inside.sort_by_key(|&t| (dist2(center, self.troops[t].pos), t));
                if spec.kind == TrapKind::Seeker || !rules::AREA_TRAPS_SUM_HOUSING {
                    inside.iter().copied().find(|&t| self.troops[t].spec.housing >= spec.min_housing)
                } else {
                    let housing: i64 = inside.iter().map(|&t| self.troops[t].spec.housing).sum();
                    inside.first().copied().filter(|_| housing >= spec.min_housing)
                }
            };
            let Some(target) = first else { continue };
            let (spec, center) = (self.traps[k].spec.clone(), self.traps[k].center);
            self.traps[k].armed = false;
            self.events.push(Event::TrapFired { tick: now, trap: spec.name.clone(), index: k });
            if spec.kind == TrapKind::Spring {
                self.springs.push((now + spec.fuse, k));
                continue;
            }
            if let (TrapKind::Spawner, Some(s)) = (&spec.kind, &spec.spawn) {
                if let Some(unit) = if spec.air { &s.air } else { &s.ground } {
                    for k in 0..s.count as i64 {
                        self.defenders
                            .push(Defender::new(unit.clone(), center, Some(now + spec.fuse + s.first + k * s.gap)).with_role(DefenderRole::Trap));
                    }
                }
                continue;
            }
            if let (TrapKind::Caster, Some(spell)) = (&spec.kind, &spec.spell) {
                self.cast(spell.clone(), center, now + spec.fuse);
                continue;
            }
            let homing = spec.projectile_speed > 0;
            let travel = if homing { rules::travel_ticks(isqrt(dist2(center, self.troops[target].pos)), spec.projectile_speed) } else { 0 };
            let mut shot =
                Shot::plain(now + spec.fuse + travel, target, center, spec.damage, spec.splash, spec.ground, spec.air, homing).from(Source::Trap);
            shot.push = spec.push;
            self.shots.push(shot);
        }
        let (due, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut self.springs).into_iter().partition(|s| s.0 <= now);
        self.springs = rest;
        for (_, k) in due {
            let (spec, center) = (self.traps[k].spec.clone(), self.traps[k].center);
            let mut near: Vec<usize> = (0..self.troops.len())
                .filter(|&t| {
                    let tr = &self.troops[t];
                    tr.alive && !tr.spec.flying && dist2(center, tr.pos) <= spec.eject_radius * spec.eject_radius
                })
                .collect();
            near.sort_by_key(|&t| (std::cmp::Reverse(self.troops[t].spec.housing), t));
            let mut room = spec.eject_limit;
            for t in near {
                let housing = self.troops[t].spec.housing;
                if self.troops[t].spec.siege && rules::SPRING_TRAP_SPARES_SIEGES {
                    self.damage_troop(t, spec.damage * (100 - spec.siege_damage_cut_pct) / 100, Source::Trap);
                } else if housing <= room {
                    room -= housing;
                    self.kill_troop(t, false);
                } else if housing > spec.eject_limit || (spec.damage_unejected && rules::SPRING_DAMAGES_WHAT_IT_CANNOT_EJECT) {
                    let damage = self.spring_damage(t, &spec);
                    self.damage_troop(t, damage, Source::Trap);
                }
            }
        }
    }

    fn defense_act(&mut self, b: usize) {
        // Attack tiers by destruction (Revenge Tower): buildings destroyed or percent (rules::revenge_tier_count).
        let destruction = rules::revenge_tier_count(self.destroyed, self.counted, rules::REVENGE_TIERS_BY_PERCENT);
        let now = self.tick;
        // Walls and other buildings without a weapon leave before the spec is cloned.
        if self.buildings[b].spec.weapon_at(destruction, now).is_none() || !self.buildings[b].alive {
            return;
        }
        if now < self.buildings[b].awake_at && !self.wakes(b) {
            return;
        }
        let spec = self.buildings[b].spec.clone();
        let Some(w) = spec.weapon_at(destruction, now) else { return };
        let center = self.buildings[b].center;
        if !self.buildings[b].revealed {
            let r2 = spec.trigger_radius * spec.trigger_radius;
            if self.troops.iter().any(|t| t.alive && dist2(center, t.pos) <= r2) {
                self.reveal(b);
            } else {
                return;
            }
        }
        if self.buildings[b].fx.disabled(now) {
            if rules::FREEZE_CLEARS_TARGETS {
                let building = &mut self.buildings[b];
                building.targets.clear();
                building.burst_left = 0;
                building.on_target = 0;
            }
            return;
        }
        let cone = self.buildings[b].facing.filter(|_| w.cone_degrees > 0).map(|f| (f, (w.cone_degrees as f64 / 2.0).to_radians().cos()));
        let valid = |t: &Troop| {
            let d = dist2(center, t.pos);
            t.alive
                && ((if t.spec.flying { w.air } else { w.ground }) || summons::on_both_layers(t, now))
                && d <= w.range * w.range
                && d >= w.min_range * w.min_range
                && cone.is_none_or(|((fx, fy), cos)| {
                    let (vx, vy) = ((t.pos.x - center.x) as f64, (t.pos.y - center.y) as f64);
                    let len = vx.hypot(vy);
                    len == 0.0 || (vx * fx + vy * fy) / len >= cos
                })
                && t.targetable(now)
                // TargetingImmunityTotems (Spell Tower): the Totem Spell's Totem is never a target.
                && !(spec.ignores_totems && t.spec.columns.row().flag("IsTotem"))
        };
        let before = self.buildings[b].targets.first().copied();
        let mut targets: Vec<usize> = self.buildings[b].targets.iter().copied().filter(|&t| valid(&self.troops[t])).collect();
        // A time tier with fewer targets (rules::BATTLE_BEGIN_IS_TICK_ZERO) drops the extra ones.
        targets.truncate(w.targets);
        if w.prefer_heroes {
            self.hero_first(&mut targets, &valid);
        }
        while targets.len() < w.targets {
            let candidates = (0..self.troops.len()).filter(|&t| !targets.contains(&t) && valid(&self.troops[t]));
            let next = if w.random_target {
                let all: Vec<usize> = candidates.collect();
                (!all.is_empty()).then(|| all[(self.rng.next_u64() % all.len() as u64) as usize])
            } else if w.group_radius > 0 || w.prefer_heroes {
                self.choose_target(w, center, candidates)
            } else {
                candidates.min_by_key(|&t| (dist2(center, self.troops[t].pos), t))
            };
            match next {
                Some(t) => targets.push(t),
                None => break,
            }
        }
        let building = &mut self.buildings[b];
        if targets.first().copied() != before {
            building.on_target = 0;
            if before.is_none() {
                building.next_shot = building.next_shot.max(now + w.windup);
            }
            if !targets.is_empty() {
                building.next_shot = building.next_shot.max(now + w.retarget_delay);
            }
        } else if !targets.is_empty() {
            building.on_target += 1;
        }
        building.targets = targets.clone();
        if targets.is_empty() {
            building.burst_left = 0;
            return;
        }
        if now < building.next_shot {
            return;
        }
        if building.burst_left == 0 {
            building.burst_left = w.burst;
        }
        building.burst_left -= 1;
        // An attack slow on the building (Effects::attack_slow) stretches its reload and burst gaps.
        let slow = building.fx.attack_slow.at(now);
        building.next_shot = if building.burst_left > 0 { now + stretched(w.burst_delay.max(1), slow) } else { now + stretched(w.reload, slow) };
        let damage = match &w.ramp {
            Some(r) => {
                let stage = if building.on_target >= r.switch[1] {
                    2
                } else if building.on_target >= r.switch[0] {
                    1
                } else {
                    0
                };
                rules::damage_per_hit(r.dps[stage], w.interval_ms)
            }
            None => w.damage,
        };
        let damage = if now < building.boost_until { damage * (100 + building.boost_pct) / 100 } else { damage };
        if let (Some(spell), true) = (&w.spell, w.self_centered) {
            self.cast(spell.clone(), center, now);
            return;
        }
        let shots = if w.repeat_targets { targets.iter().copied().cycle().take(w.targets).collect() } else { targets };
        for t in shots {
            let at = self.troops[t].pos;
            if let Some(p) = w.pierce {
                self.pierce(center, at, w, p, damage, Source::Defense, None);
                continue;
            }
            if let Some(sweep) = w.sweep {
                let (dx, dy) = ((at.x - center.x) as f64, (at.y - center.y) as f64);
                let len = dx.hypot(dy).max(1.0);
                let wave = Wave {
                    start: now,
                    origin: center,
                    dir: (dx / len, dy / len),
                    range: w.range,
                    sweep,
                    ground: w.ground,
                    air: w.air,
                    pushed: Vec::new(),
                };
                self.waves.push(wave);
                continue;
            }
            let travel = if w.fixed_travel > 0 {
                w.fixed_travel
            } else if w.projectile_speed > 0 {
                rules::travel_ticks(isqrt(dist2(center, at)), w.projectile_speed)
            } else {
                0
            };
            self.shots.push(Shot {
                lands: now + travel,
                target: t,
                at,
                damage,
                permil_hp: w.permil_hp,
                splash: w.splash,
                ground: w.ground,
                air: w.air,
                tracks: w.tracks,
                chain: w.chain,
                cone: w.cone,
                push: w.push,
                poison: w.poison,
                origin: center,
                source: Source::Defense,
                // A shell carries its HitSpell to where it lands (rules::SHELL_DAMAGE_WITH_HIT_SPELL).
                spell: w.spell.clone(),
                hero_pct: if rules::DEFENSE_HERO_DAMAGE_MULTIPLIER { w.hero_pct } else { 100 },
                by: None,
            });
        }
    }

    fn land_shots(&mut self) {
        let now = self.tick;
        let (due, rest): (Vec<Shot>, Vec<Shot>) = std::mem::take(&mut self.shots).into_iter().partition(|s| s.lands <= now);
        self.shots = rest;
        for s in due {
            if let Some(spell) = s.spell.clone() {
                self.land_defense_shell(&s, spell);
                continue;
            }
            let at = if s.tracks {
                if !self.troops[s.target].alive {
                    continue;
                }
                self.troops[s.target].pos
            } else {
                s.at
            };
            self.hit_at(&s, at);
        }
    }

    /// A shot landing at `at`: its damage (on its target, or on the troops within its splash), its target's poison and
    /// chain, its cone and its knockback. A single-target shot whose target has died does nothing. A defending unit's
    /// shot (`by`) takes its row's hero multiplier and on-hit effects (the defending track).
    fn hit_at(&mut self, s: &Shot, at: Pos) {
        if s.splash == 0 {
            if !self.troops[s.target].alive {
                return;
            }
            let damage = self.hero_scaled(s.target, s.damage + self.troops[s.target].spec.hp * s.permil_hp / 1000, s.hero_pct);
            let damage = s.by.map_or(damage, |d| self.defender_hit_damage(d, s.target, damage));
            self.damage_troop(s.target, damage, s.source);
            if let Some(d) = s.by {
                self.defender_on_hit(d, s.target);
            }
            if let Some(p) = s.poison {
                let now = self.tick;
                let per_tick = self.hero_scaled(s.target, p.per_tick, p.hero_pct);
                let tr = &mut self.troops[s.target];
                tr.poison_until = now + p.duration;
                tr.poison_per_tick = per_tick;
                tr.slow_until = now + p.duration;
                tr.speed_pct = p.speed_pct.min(0);
                tr.attack_speed_pct = p.attack_speed_pct.min(0);
            }
            if let Some(c) = s.chain {
                self.chain_from(s, c, at);
            }
        } else {
            let hit = self.troops_within(at, s.splash, s.ground, s.air);
            for t in hit {
                let damage = self.hero_scaled(t, s.damage + self.troops[t].spec.hp * s.permil_hp / 1000, s.hero_pct);
                let damage = s.by.map_or(damage, |d| self.defender_hit_damage(d, t, damage));
                self.damage_troop(t, damage, s.source);
                if let Some(d) = s.by {
                    self.defender_on_hit(d, t);
                }
            }
        }
        if let Some(c) = s.cone {
            self.cone_from(s, c, at);
        }
        match s.push {
            // No radius to spread over (the Logger's log): only the troop hit moves (rules::PUSH_WITHOUT_RADIUS_MOVES_THE_TROOP_HIT).
            Some(p) if p.radius == 0 => self.push_hit(s.target, s.origin, p, s.ground, s.air),
            Some(p) => self.knock_back(at, s.origin, p, s.ground, s.air),
            None => {}
        }
    }

    /// Advance every shockwave: troops the front passes over are pushed away from the sweeper, once per wave.
    fn move_waves(&mut self) {
        let now = self.tick;
        let mut waves = std::mem::take(&mut self.waves);
        for wave in &mut waves {
            let s = wave.sweep;
            let front = rules::distance_in(s.speed, now - wave.start);
            for t in 0..self.troops.len() {
                let tr = &self.troops[t];
                if !tr.alive || wave.pushed.contains(&t) || !(if tr.spec.flying { wave.air } else { wave.ground }) {
                    continue;
                }
                let (vx, vy) = ((tr.pos.x - wave.origin.x) as f64, (tr.pos.y - wave.origin.y) as f64);
                let along = vx * wave.dir.0 + vy * wave.dir.1;
                let across = (vx * wave.dir.1 - vy * wave.dir.0).abs();
                let d = vx.hypot(vy);
                // On the arc: within half the front's thickness of its radius and half its length to either side.
                if along > 0.0 && (d - front as f64).abs() <= s.thickness as f64 / 2.0 && across <= s.arc_length as f64 / 2.0 {
                    wave.pushed.push(t);
                    let to = Pos { x: tr.pos.x + (vx / d * s.push as f64).round() as i64, y: tr.pos.y + (vy / d * s.push as f64).round() as i64 };
                    self.displace(t, to);
                }
            }
        }
        waves.retain(|w| rules::distance_in(w.sweep.speed, now - w.start) <= w.range + w.sweep.thickness);
        self.waves = waves;
    }

    /// Move a troop (knockback or push); it must close in on its target again, and walkers take a new route.
    fn displace(&mut self, t: usize, to: Pos) {
        self.troops[t].pos = to;
        self.troops[t].in_range = false;
        self.reroute(t);
    }

    /// A Crafting Station's row with its seasonal defense laid over it: the archetype's ability (range, targets,
    /// projectile) and each module's ability at its last level (hit points, attack, effect).
    fn crafted_row(data: &GameData, station: crate::data::Row<'_>, archetype: &str) -> Option<serde_json::Value> {
        let arch = data.seasonal("seasonal_defense_archetypes", archetype)?;
        let mut merged = station.columns();
        let mut overlay = |r: crate::data::Row<'_>| {
            for (key, v) in r.columns() {
                if !matches!(key.as_str(), "Name" | "Level") {
                    merged.insert(key, v);
                }
            }
        };
        overlay(data.special_ability(arch.text("SpecialAbility")?, None)?);
        for module in arch.text("Modules")?.split(';') {
            let ability = data.seasonal("seasonal_defense_modules", module.trim())?.text("SpecialAbility")?;
            overlay(data.special_ability(ability, None)?);
        }
        if let Some(h) = merged.get("HealthOverride").cloned() {
            merged.insert("Hitpoints".into(), h);
        }
        merged.insert("BuildingClass".into(), "Defense".into());
        merged.remove("SeasonalDefense");
        Some(serde_json::Value::Object(merged))
    }

    /// The guardians table entries a Town Hall that HousesGuardians holds with this layout mode: the one the mode names
    /// (GameData::guardian_named), else the isDefault one (rules::ONE_GUARDIAN_PER_TOWN_HALL); `also`, given when that
    /// switch is off (rules::ALWAYS_HOUSED_GUARDIAN), comes first beside it. The warning says when the mode names none.
    pub fn town_hall_guardians(data: &GameData, mode: Option<&str>, also: Option<&str>) -> (Vec<String>, Option<String>) {
        let named = mode.map(|m| data.guardian_named(m));
        let picked = named.clone().flatten().or_else(|| data.default_guardian());
        let warning = match (mode, named, &picked) {
            (Some(m), Some(None), Some(g)) => Some(format!("no guardian for mode {m:?}, the default {g} housed")),
            (_, _, None) => Some(format!("no guardian for mode {mode:?} and no default")),
            _ => None,
        };
        let mut housed: Vec<String> = also.filter(|g| data.guardian(g).is_some()).map(str::to_string).into_iter().collect();
        if let Some(g) = picked.filter(|g| !housed.contains(g)) {
            housed.push(g);
        }
        (housed, warning)
    }

    /// Units a building houses: a Town Hall's guardians, a hut's builders, a Clan Castle's troops.
    #[allow(clippy::too_many_arguments)]
    fn housed_defenders(
        data: &GameData,
        p: &crate::layout::Placement,
        row: &crate::data::Row<'_>,
        index: usize,
        center: Pos,
        cc_radius: i64,
        defenders: &mut Vec<Defender>,
        warnings: &mut Vec<String>,
    ) -> Result<(), String> {
        let first_int = |v: Option<&str>| v.and_then(|t| t.split(';').next()?.trim().parse::<usize>().ok());
        if row.flag("HousesGuardians") {
            let also = (!rules::ONE_GUARDIAN_PER_TOWN_HALL).then_some(rules::ALWAYS_HOUSED_GUARDIAN);
            let (housed, warning) = Self::town_hall_guardians(data, p.mode.as_deref(), also);
            if let Some(w) = warning {
                warnings.push(format!("Town Hall at ({}, {}): {w}", p.x, p.y));
            }
            for g in &housed {
                let Some(r) = data.guardian(g) else { continue };
                let Some(character) = r.text("CharacterDatas") else { continue };
                let Some(crow) = data.character(character, first_int(r.text("CharacterLevels"))) else {
                    warnings.push(format!("guardian {g}: no character {character} in the export"));
                    continue;
                };
                let spec = Arc::new(DefenderSpec::from_row(data, character, crow));
                for _ in 0..first_int(r.text("SpawnAmounts")).unwrap_or(1) {
                    let mut d = Defender::new(spec.clone(), center, None).with_role(DefenderRole::Guardian);
                    d.wake_radius = r.int("ActivationRadius") * TILE;
                    d.wake_delay = rules::ms_to_ticks(r.int("LeapTimeMS"));
                    d.leap = r.int("LeapDistance") * TILE;
                    if let Some(e) = d.ext.as_mut() {
                        e.home = Some(index);
                    }
                    defenders.push(d);
                }
            }
        }
        if let Some(character) = row.text("DefenceTroopCharacter") {
            match data.character(character, Some(row.int("DefenceTroopLevel").max(1) as usize)) {
                Some(crow) => {
                    let spec = Arc::new(DefenderSpec::from_row(data, character, crow));
                    for _ in 0..row.int("DefenceTroopCount").max(1) {
                        let mut d = Defender::new(spec.clone(), center, Some(0)).with_role(DefenderRole::Builder);
                        d.house = Some(index);
                        defenders.push(d);
                    }
                }
                None => warnings.push(format!("{character}: missing from the export")),
            }
        }
        // The castle's troops, by name at a level (None: the highest the export keeps), as the defender's record
        // gives them (Placement::castle) or else as a layout's "2x84-2x58" troops string (ids, no levels). Rules note
        // DEFENDING_CASTLE_CONTENTS: its spells are not cast, its siege machines stay in.
        let mut troops: Vec<(String, Option<usize>, usize)> = Vec::new();
        if let Some(units) = &p.castle {
            for u in units.iter().filter(|u| u.count > 0) {
                if u.is_spell() {
                    warnings.push(format!("Clan Castle at ({}, {}): spell {} ({}x) not simulated on defense", p.x, p.y, u.name, u.count));
                } else if !data.has(Section::Troops, &u.name) {
                    warnings.push(format!("Clan Castle troop {} not in the export", u.name));
                } else {
                    let level = u.level.filter(|&l| data.row(Section::Troops, &u.name, Some(l)).is_ok());
                    if let (Some(l), None) = (u.level, level) {
                        warnings.push(format!("Clan Castle troop {}: level {l} is not in the export, its highest level used", u.name));
                    }
                    troops.push((u.name.clone(), level, u.count));
                }
            }
        } else if let Some(text) = p.troops.as_deref() {
            for group in text.split('-').filter(|g| !g.is_empty()) {
                let parsed = group.split_once('x').and_then(|(n, id)| Some((n.parse::<usize>().ok()?, id.parse::<i64>().ok()?)));
                let Some((count, id)) = parsed else {
                    warnings.push(format!("Clan Castle troops '{group}' not understood"));
                    continue;
                };
                match data.troop_by_id(id) {
                    Some(name) => troops.push((name, None, count)),
                    None => warnings.push(format!("Clan Castle troop id {id} not in the export")),
                }
            }
        }
        let jump = data.global_bool("ENABLE_DEFENDING_ALLIANCE_TROOP_JUMP").unwrap_or(false);
        let mut k = 0;
        for (name, level, count) in troops {
            // Some troops defend as their own character, named by the DefensiveTroop column ("Defensive Super
            // Minion", "Furnace_DEF"), at the troop's level.
            let troop = data.row(Section::Troops, &name, level)?;
            if TroopSpec::is_siege_row(&troop) {
                continue;
            }
            let defensive = troop.text("DefensiveTroop").and_then(|n| Some((n, data.character(n, Some(troop.level()))?)));
            let spec = Arc::new(match defensive {
                Some((n, r)) => DefenderSpec::from_row(data, n, r),
                None => DefenderSpec::from_row(data, &name, troop),
            });
            for _ in 0..count {
                let mut d = Defender::new(spec.clone(), center, None).with_role(DefenderRole::ClanCastle);
                d.wake_radius = cc_radius;
                d.wake_delay = k * rules::ms_to_ticks(rules::CC_RELEASE_GAP_MS);
                d.leash = 0;
                d.jumps = jump;
                if let Some(e) = d.ext.as_mut() {
                    e.home = Some(index);
                }
                defenders.push(d);
                k += 1;
            }
        }
        Ok(())
    }

    /// Why a defending hero cannot wear `piece` as a layout gives it (None: it can): a piece the export lacks, one
    /// for another hero, or a level the export does not have.
    fn unwearable(data: &GameData, hero: &str, piece: &crate::layout::Worn) -> Option<String> {
        let Some(row) = data.equipment(&piece.name, None) else { return Some("is not in the export".into()) };
        let spec = crate::ability::EquipmentSpec::from_row(&piece.name, row);
        if !spec.allows(hero) {
            return Some(format!("belongs to {}", spec.allowed.join(", ")));
        }
        piece.level.filter(|&l| data.row(Section::Equipment, &piece.name, Some(l)).is_err()).map(|l| format!("level {l} is not in the export"))
    }

    /// A route for a unit chasing another unit: straight when the line is clear (or it flies), otherwise around
    /// buildings and walls, which it does not break. None when the goal cannot be reached.
    fn chase_route(&mut self, from: Pos, goal: Pos, reach: i64, flying: bool, ignore_walls: bool) -> Option<Vec<usize>> {
        if flying || self.grid.clear_line(from, goal, ignore_walls) {
            return Some(Vec::new());
        }
        let walls = if ignore_walls { path::Walls::Ignore } else { path::Walls::Block };
        let spot = path::spot_of(goal);
        let key = (spot, reach, walls);
        let field = match self.chase_fields.get(&key) {
            Some((version, f)) if *version == self.grid.version => f.clone(),
            _ => {
                let c = path::spot_center(spot);
                let f = Arc::new(self.grid.field_with(|p| dist2(p, c) <= reach * reach, walls));
                self.chase_fields.insert(key, (self.grid.version, f.clone()));
                f
            }
        };
        let start = self.grid.nearest_open(from, &field, goal)?;
        if field[start] == UNREACHABLE {
            return None;
        }
        let cells = self.grid.descend_with(&field, start, walls, from, goal);
        Some(self.route_from(from, start, &cells, ignore_walls))
    }

    /// Route cells, next one last, from a unit at `from` whose route starts at `start` (stepping out of a building
    /// first when it stands inside one).
    fn route_from(&self, from: Pos, start: usize, cells: &[usize], ignore_walls: bool) -> Vec<usize> {
        let mut route = self.grid.smooth(path::center_of(start), cells, ignore_walls);
        route.reverse();
        if !path::cells_at(from).any(|c| c == start) {
            route.push(start);
        }
        route
    }

    /// A troop that fights defenders takes on the nearest one it can hit within the retaliation radius, and keeps on
    /// it until it falls. Returns whether the troop spent this tick on a defender.
    fn troop_fights(&mut self, i: usize) -> bool {
        let now = self.tick;
        let (pos, spec) = (self.troops[i].pos, self.troops[i].spec.clone());
        let special = self.troops[i].ext.is_some();
        let version = self.grid.version;
        let skip = &self.troops[i].unreachable;
        let hittable = |d: &Defender| d.targetable(now) && d.spec.repair == 0 && if d.spec.flying { spec.air_targets } else { spec.ground_targets };
        let defenders = &self.defenders;
        let hittable_here =
            |k: usize| hittable(&defenders[k]) && !skip.iter().any(|&(d, v, c)| d == k && v == version && c == path::spot_of(defenders[k].pos));
        let r = self.retaliation_radius;
        let foe = self.troops[i].foe.filter(|&d| hittable_here(d)).or_else(|| {
            (0..self.defenders.len())
                .filter(|&d| hittable_here(d) && dist2(pos, self.defenders[d].pos) <= r * r)
                .min_by_key(|&d| (dist2(pos, self.defenders[d].pos), d))
        });
        if foe != self.troops[i].foe {
            let troop = &mut self.troops[i];
            if troop.foe.is_some() {
                // Back to buildings: the old route may be stale.
                troop.target = None;
            }
            troop.foe = foe;
            troop.in_range = false;
            troop.path.clear();
            troop.foe_spot = usize::MAX;
        }
        let Some(d) = foe else { return false };
        let at = self.defenders[d].pos;
        let reach = self.unit_reach(i).max(crate::rules::hundredths(rules::MELEE_REACH));
        if dist2(pos, at) > reach * reach {
            self.troops[i].in_range = false;
            if path::spot_of(at) != self.troops[i].foe_spot || self.troops[i].path.is_empty() {
                self.troops[i].foe_spot = path::spot_of(at);
                let ignore_walls = self.walls_ignored(i);
                match self.chase_route(pos, at, reach, spec.flying || spec.underground, ignore_walls) {
                    Some(route) => self.troops[i].path = route,
                    None if rules::UNREACHABLE_FOE_IS_DROPPED => {
                        // No way to it: back to buildings until the terrain changes, instead of standing still.
                        let troop = &mut self.troops[i];
                        troop.unreachable.retain(|&(e, v, _)| v == version && e != d);
                        troop.unreachable.push((d, version, path::spot_of(at)));
                        troop.foe = None;
                        troop.target = None;
                        troop.in_range = false;
                        troop.path.clear();
                        troop.foe_spot = usize::MAX;
                        return false;
                    }
                    None => return true,
                }
            }
            let speed = self.unit_speed(i, now);
            let troop = &mut self.troops[i];
            advance(&mut troop.pos, &mut troop.carry, speed, &mut troop.path, at);
            return true;
        }
        let troop = &mut self.troops[i];
        if !troop.in_range {
            troop.in_range = true;
            troop.next_hit = now + spec.first_hit_delay;
        }
        if now < troop.next_hit {
            return true;
        }
        if special && !self.can_attack(i) {
            return true;
        }
        let interval = self.unit_interval(i, now);
        let troop = &mut self.troops[i];
        troop.next_hit = now + interval;
        troop.attacks += 1;
        if special {
            self.note_target(i, Target::Defender(d));
        }
        let own = if special { self.own_damage(i) } else { spec.damage };
        if !(special && self.attack_override(i, Target::Defender(d))) {
            let center = if spec.splash_on_self { pos } else { at };
            let hit: Vec<usize> = if spec.splash > 0 {
                (0..self.defenders.len())
                    .filter(|&k| hittable(&self.defenders[k]) && dist2(center, self.defenders[k].pos) <= spec.splash * spec.splash)
                    .collect()
            } else {
                vec![d]
            };
            for k in hit {
                // HeroDamageMultiplier: a defending hero takes that percent (the Headhunter's 400).
                let base = if self.defenders[k].role == DefenderRole::Hero { own * spec.hero_damage_pct / 100 } else { own };
                if !special {
                    self.plain_hit(i, Target::Defender(k), base);
                    continue;
                }
                let damage = self.outgoing_damage(i, base, Target::Defender(k));
                if damage >= 0 || !rules::NEGATIVE_DAMAGE_SPARES_TARGETS {
                    self.damage_defender(k, damage);
                }
            }
        }
        if special {
            self.troop_row_hit(i, Target::Defender(d));
            self.after_attack(i, Target::Defender(d));
        }
        if spec.attack_count > 0 && self.troops[i].attacks >= spec.attack_count && self.troops[i].alive {
            self.kill_troop(i, false);
        }
        true
    }

    fn defenders_act(&mut self) {
        let now = self.tick;
        for d in 0..self.defenders.len() {
            if !self.defenders[d].alive {
                continue;
            }
            if self.defenders[d].house.is_some_and(|h| !self.buildings[h].alive) {
                self.defenders[d].alive = false;
                continue;
            }
            if self.defenders[d].appears.is_none() {
                let (home, r) = (self.defenders[d].home, self.defenders[d].wake_radius);
                // DoesNotOpenCC units leave the Clan Castle shut (and guardians asleep unless
                // rules::DOES_NOT_OPEN_CC_WAKES_GUARDIANS).
                let spares = match self.defenders[d].role {
                    DefenderRole::ClanCastle => true,
                    DefenderRole::Guardian => !rules::DOES_NOT_OPEN_CC_WAKES_GUARDIANS,
                    _ => false,
                };
                let near = self
                    .troops
                    .iter()
                    .filter(|t| t.alive && !(spares && t.spec.does_not_open_cc) && dist2(home, t.pos) <= r * r)
                    .min_by_key(|t| dist2(home, t.pos))
                    .map(|t| t.pos);
                if let Some(at) = near {
                    let df = &mut self.defenders[d];
                    df.appears = Some(now + df.wake_delay);
                    if df.leap > 0 {
                        df.pos = step_toward(home, at, df.leap);
                    }
                }
            }
            if self.defenders[d].appears.is_none_or(|t| t > now) {
                continue;
            }
            if !self.defenders[d].announced {
                self.defenders[d].announced = true;
                let name = self.defenders[d].spec.name.clone();
                self.events.push(Event::DefenderAppeared { tick: now, unit: name, id: d });
            }
            if self.defenders[d].ext.is_some() {
                self.defender_upkeep(d);
            }
            if self.defenders[d].fx.disabled(now) {
                continue;
            }
            // SpawnIdle: a unit just put down does nothing for a while (rules::SPAWN_IDLE_HOLDS).
            if self.defenders[d].appears.is_some_and(|t| now < t + self.defenders[d].spec.idle) {
                continue;
            }
            // WakeUpSpace (the defending Grand Warden's): it stands where it is until it wakes
            // (rules::DEFENDER_WAKE_UP_SPACE_HOLDS).
            if now < self.defenders[d].awake_at && !self.defender_wakes(d) {
                continue;
            }
            if self.defenders[d].ext.is_some() && self.defender_turn(d) {
                continue;
            }
            if !self.defenders[d].alive {
                continue;
            }
            if self.defenders[d].spec.repair > 0 {
                self.builder_act(d);
            } else {
                self.defender_fights(d);
            }
        }
    }

    /// Walk a defender toward `goal` until within `reach`, rerouting when the goal moves to another spot (path::spot_of).
    fn defender_walk(&mut self, d: usize, goal: Pos, reach: i64) {
        let df = &self.defenders[d];
        let (pos, flying, jumps) = (df.pos, df.spec.flying, df.jumps());
        if path::spot_of(goal) != df.goal_spot || df.path.is_empty() {
            self.defenders[d].goal_spot = path::spot_of(goal);
            match self.chase_route(pos, goal, reach, flying, jumps) {
                Some(route) => self.defenders[d].path = route,
                None => return,
            }
        }
        let speed = self.defender_speed(d);
        let df = &mut self.defenders[d];
        advance(&mut df.pos, &mut df.carry, speed, &mut df.path, goal);
    }

    fn defender_fights(&mut self, d: usize) {
        let now = self.tick;
        let spec = self.defenders[d].spec.clone();
        let Some(w) = spec.weapon.as_ref() else { return };
        let (pos, home, leash) = (self.defenders[d].pos, self.defenders[d].home, self.defenders[d].leash);
        let extended = self.defenders[d].ext.is_some() || !self.defenders[d].tags.is_empty();
        let boosts = if extended { self.defender_boosts(d) } else { defending::Boosts::default() };
        let range = if boosts.range > 0 { boosts.range } else { w.range };
        let ok = |t: &Troop| {
            t.alive && (if t.spec.flying { w.air } else { w.ground }) && (leash == 0 || dist2(home, t.pos) <= leash * leash) && t.targetable(now)
        };
        // PreferHeroes: attacking heroes first while one may be taken on (rules::DEFENDER_PREFERS_HEROES).
        let heroes = spec.prefer_heroes && rules::DEFENDER_PREFERS_HEROES && (0..self.troops.len()).any(|t| self.is_hero(t) && ok(&self.troops[t]));
        let fits = |t: usize| ok(&self.troops[t]) && (!heroes || self.is_hero(t));
        let target = self.defenders[d]
            .target
            .filter(|&t| fits(t))
            .or_else(|| (0..self.troops.len()).filter(|&t| fits(t)).min_by_key(|&t| (dist2(pos, self.troops[t].pos), t)));
        if target != self.defenders[d].target {
            let df = &mut self.defenders[d];
            df.target = target;
            df.in_range = false;
            df.path.clear();
            df.goal_spot = usize::MAX;
        }
        let Some(t) = target else {
            if leash > 0 && dist2(pos, home) > (TILE / 2) * (TILE / 2) {
                self.defender_walk(d, home, TILE / 2);
            }
            return;
        };
        let at = self.troops[t].pos;
        if dist2(pos, at) > range * range {
            self.defenders[d].in_range = false;
            self.defender_walk(d, at, range);
            return;
        }
        let df = &mut self.defenders[d];
        if !df.in_range {
            df.in_range = true;
            let first = if w.windup > 0 {
                w.windup
            } else if rules::TROOP_FIRST_HIT_AFTER_INTERVAL {
                w.interval
            } else {
                0
            };
            df.next_hit = df.next_hit.max(now + first);
        }
        if now < df.next_hit {
            return;
        }
        df.next_hit = now + stretched(stretched(w.interval, boosts.attack_speed_pct), df.fx.attack_slow.at(now));
        let damage = if boosts.damage_pct != 0 { w.damage * (100 + boosts.damage_pct) / 100 } else { w.damage };
        if let Some(p) = w.pierce {
            self.pierce(pos, at, w, p, damage, Source::Defender, Some(d));
        } else {
            let speed = boosts.projectile_speed.unwrap_or(w.projectile_speed);
            let travel = if speed > 0 { rules::travel_ticks(isqrt(dist2(pos, at)), speed) } else { 0 };
            // A projectile's HitSpell (a Firemite's burn) lands where the target stood, with the shot's own damage
            // (rules::SHELL_DAMAGE_WITH_HIT_SPELL).
            if let Some(spell) = &w.spell {
                self.cast(spell.clone(), at, now + travel);
            }
            if w.spell.is_none() || rules::SHELL_DAMAGE_WITH_HIT_SPELL {
                self.shots.push(Shot {
                    lands: now + travel,
                    target: t,
                    at,
                    damage,
                    permil_hp: w.permil_hp,
                    splash: w.splash,
                    ground: w.ground,
                    air: w.air,
                    tracks: w.tracks,
                    chain: w.chain,
                    cone: w.cone,
                    push: w.push,
                    poison: w.poison,
                    origin: pos,
                    source: Source::Defender,
                    // A defending unit's HitSpell is cast above and its hero multiplier comes through `by`.
                    spell: None,
                    hero_pct: 100,
                    by: Some(d),
                });
            }
        }
        if self.defenders[d].ext.is_some() {
            self.defender_attacked(d);
        }
    }

    /// A builder walks to the nearest damaged building near its hut and repairs it.
    fn builder_act(&mut self, d: usize) {
        let now = self.tick;
        let spec = self.defenders[d].spec.clone();
        let (pos, home) = (self.defenders[d].pos, self.defenders[d].home);
        let r = rules::BUILDER_REPAIR_TILES * TILE;
        let damaged = |b: &Building| b.alive && !b.spec.is_wall() && b.hp < b.spec.hp && dist2(home, b.center) <= r * r;
        let target = self.defenders[d].target.filter(|&b| damaged(&self.buildings[b])).or_else(|| {
            (0..self.buildings.len()).filter(|&b| damaged(&self.buildings[b])).min_by_key(|&b| (self.buildings[b].solid.dist2_to(pos), b))
        });
        if target != self.defenders[d].target {
            let df = &mut self.defenders[d];
            df.target = target;
            df.in_range = false;
            df.path.clear();
        }
        let Some(b) = target else { return };
        let reach = crate::rules::hundredths(rules::MELEE_REACH);
        if self.buildings[b].solid.dist2_to(pos) > reach * reach {
            self.defenders[d].in_range = false;
            if self.defenders[d].path.is_empty() {
                let f = self.field(b, reach, path::Walls::of(spec.ignores_walls));
                if let Some(start) = self.grid.nearest_open(pos, &f, self.buildings[b].center).filter(|&c| f[c] != UNREACHABLE) {
                    let cells = self.grid.descend(&f, start, spec.ignores_walls, pos, self.buildings[b].center);
                    self.defenders[d].path = self.route_from(pos, start, &cells, spec.ignores_walls);
                }
            }
            let goal = self.buildings[b].center;
            let df = &mut self.defenders[d];
            let speed = slowed(spec.speed, df.fx.slow.at(now));
            advance(&mut df.pos, &mut df.carry, speed, &mut df.path, goal);
            return;
        }
        let df = &mut self.defenders[d];
        if !df.in_range {
            df.in_range = true;
            df.next_hit = now + spec.repair_interval;
        }
        if now < df.next_hit {
            return;
        }
        df.next_hit = now + spec.repair_interval;
        let building = &mut self.buildings[b];
        building.hp = (building.hp + spec.repair).min(building.spec.hp);
    }

    fn damage_defender(&mut self, d: usize, damage: i64) {
        let now = self.tick;
        let df = &mut self.defenders[d];
        if !df.alive || now < df.fx.invulnerable_until {
            return;
        }
        df.hp -= damage;
        if df.hp > 0 {
            return;
        }
        df.alive = false;
        let (pos, name) = (df.pos, df.spec.name.clone());
        if let Some(b) = df.spec.death_blast {
            self.shots.push(Shot::plain(self.tick + b.delay, 0, pos, b.damage, b.radius, b.ground, b.air, false).from(Source::Blast));
        }
        self.events.push(Event::DefenderDied { tick: self.tick, unit: name, id: d });
        if self.defenders[d].ext.is_some() {
            self.defender_fell(d, pos);
        }
    }

    /// A defensive spell (Spell Tower, trap spells) cast at tick `at`.
    fn cast(&mut self, spell: Arc<SpellSpec>, center: Pos, at: i64) {
        self.spell_globals_warn(&spell);
        self.areas.push(Area {
            next: at + rules::attack_spell_first_hit(&spell),
            hits_left: spell.hits,
            center,
            spell,
            side: Side::Defense,
            owner: None,
            bound: None,
            follow: false,
            source: None,
            serial: 0,
        });
    }

    /// Pulse every spell due this tick: damage, slows and Tornado pull on attacking troops; Rage and Invisibility on
    /// the buildings inside.
    fn pulse_areas(&mut self) {
        let now = self.tick;
        if self.areas.iter().any(|a| a.follow) {
            self.move_auras();
        }
        let mut areas = std::mem::take(&mut self.areas);
        let mut attack: Vec<Area> = Vec::new();
        for area in areas.iter_mut().filter(|a| a.next <= now) {
            area.next += area.spell.interval;
            area.hits_left -= 1;
            if area.side == Side::Attack {
                attack.push(area.clone());
                continue;
            }
            let (s, c) = (area.spell.clone(), area.center);
            // Spell Tower Poison and the Town Hall poisons leave siege machines alone (ImmunitySiegeMachines).
            let inside: Vec<usize> = self
                .troops_within(c, s.radius, s.ground, s.air)
                .into_iter()
                .filter(|&t| !(s.immunity.siege_machines && self.troops[t].spec.siege))
                .collect();
            for &t in &inside {
                let damage = s.damage + self.troops[t].spec.hp * s.troop_permil / 1000;
                // Spell Tower Poison's HeroDamageMultiplier 20 (rules::DEFENSE_HERO_DAMAGE_MULTIPLIER).
                let damage = if s.hero_damage_pct > 0 { self.hero_scaled(t, damage, s.hero_damage_pct) } else { damage };
                if s.speed_pct < 0 || s.attack_speed_pct < 0 {
                    let tr = &mut self.troops[t];
                    tr.slow_until = now + s.linger;
                    tr.speed_pct = s.speed_pct.min(0);
                    tr.attack_speed_pct = s.attack_speed_pct.min(0);
                }
                if let Some(tornado) = &s.tornado {
                    let tr = &self.troops[t];
                    let tier = rules::tornado_tier(tr.spec.housing) - 1;
                    let force = if tr.spec.flying { tornado.air[tier] } else { tornado.ground[tier] };
                    let d = isqrt(dist2(c, tr.pos));
                    let pct = if d <= tornado.inner_radius { tornado.inner_pct } else { tornado.outer_pct };
                    let pull = rules::distance_in(rules::hundredths(force) * pct / 100, s.interval).min(d);
                    if pull > 0 {
                        let to = step_toward(tr.pos, c, pull);
                        self.displace(t, to);
                    }
                }
                if damage > 0 {
                    self.damage_troop(t, damage, Source::Spell);
                }
            }
            if s.freeze > 0 || s.damage_boost_pct > 0 || s.speed_pct > 0 || s.speed_pct2 > 0 || s.attack_speed_pct > 0 {
                let alive: Vec<usize> = inside.into_iter().filter(|&t| self.troops[t].alive).collect();
                self.area_on_units(&s, c, &alive);
            }
            if s.building_boost_pct > 0 || s.invisibility > 0 {
                for b in &mut self.buildings {
                    if !b.alive || b.spec.is_wall() || dist2(c, b.center) > s.radius * s.radius {
                        continue;
                    }
                    if s.building_boost_pct > 0 {
                        b.boost_until = now + s.linger;
                        b.boost_pct = s.building_boost_pct;
                    }
                    if s.invisibility > 0 {
                        b.invisible_until = now + s.invisibility;
                    }
                }
            }
        }
        // A troop a pulse killed may have ended abilities while `areas` was taken out, so end_ability could not
        // remove the spells bound to them: they go here, and do not pulse.
        let live = |b: &Battle, a: &Area| a.bound.is_none_or(|(u, k)| b.ability_active(u, k));
        areas.retain(|a| a.hits_left > 0 && live(self, a));
        areas.append(&mut self.areas);
        self.areas = areas;
        for area in attack {
            if live(self, &area) {
                self.pulse_attack(&area);
            }
        }
    }

    fn troops_within(&self, at: Pos, radius: i64, ground: bool, air: bool) -> Vec<usize> {
        (0..self.troops.len())
            .filter(|&t| {
                let tr = &self.troops[t];
                tr.alive && (if tr.spec.flying { air } else { ground }) && dist2(at, tr.pos) <= radius * radius
            })
            .collect()
    }

    /// A piercing shot from `from` through `aim`: the first `p.hits` troops within `p.radius` of the line, out to the
    /// weapon's range plus `p.extra_range` (every one with MaxHitObjects 0), each hit and pushed when the shot reaches it.
    /// Each hit is the weapon's other shots' hit: a building's takes its HeroDamageMultiplier (`hero_pct`), defending
    /// unit `by`'s its row's multiplier, frost and ability poison (hit_at), and both their poison and percent damage.
    #[allow(clippy::too_many_arguments)]
    fn pierce(&mut self, from: Pos, aim: Pos, w: &crate::spec::Weapon, p: crate::spec::Pierce, damage: i64, source: Source, by: Option<usize>) {
        let (dx, dy) = ((aim.x - from.x) as f64, (aim.y - from.y) as f64);
        let len = dx.hypot(dy);
        if len == 0.0 {
            return;
        }
        let (ux, uy) = (dx / len, dy / len);
        let reach = (w.range + p.extra_range) as f64;
        let mut hits: Vec<(i64, usize)> = (0..self.troops.len())
            .filter_map(|t| {
                let tr = &self.troops[t];
                if !tr.alive || !(if tr.spec.flying { w.air } else { w.ground }) {
                    return None;
                }
                let (vx, vy) = ((tr.pos.x - from.x) as f64, (tr.pos.y - from.y) as f64);
                let along = vx * ux + vy * uy;
                let off = (vx * uy - vy * ux).abs();
                (along >= 0.0 && along <= reach && off <= p.radius as f64).then_some((along as i64, t))
            })
            .collect();
        hits.sort();
        for (along, t) in hits.into_iter().take(p.hits) {
            let travel = if w.projectile_speed > 0 { rules::travel_ticks(along, w.projectile_speed) } else { 0 };
            let at = self.troops[t].pos;
            let mut shot = Shot::plain(self.tick + travel, t, at, damage, 0, w.ground, w.air, false).from(source);
            // The log's Pushback (Logger 150) moves each troop it hits away from the shooter.
            (shot.push, shot.origin) = (w.push, from);
            (shot.permil_hp, shot.poison, shot.by) = (w.permil_hp, w.poison, by);
            // A defending unit's hero multiplier comes through `by`, as for its other shots.
            if by.is_none() && rules::DEFENSE_HERO_DAMAGE_MULTIPLIER {
                shot.hero_pct = w.hero_pct;
            }
            self.shots.push(shot);
        }
    }

    /// Cone damage beyond an impact at `at`, pointing away from the shooter; the troop the shot hit is spared.
    fn cone_from(&mut self, s: &Shot, c: Cone, at: Pos) {
        let (dx, dy) = ((at.x - s.origin.x) as f64, (at.y - s.origin.y) as f64);
        let len = dx.hypot(dy);
        let hit: Vec<(usize, i64)> = self
            .troops_within(at, c.radius, s.ground, s.air)
            .into_iter()
            .filter(|&t| t != s.target)
            .filter_map(|t| {
                let (vx, vy) = ((self.troops[t].pos.x - at.x) as f64, (self.troops[t].pos.y - at.y) as f64);
                let d = vx.hypot(vy);
                if d > 0.0 && len > 0.0 && (vx * dx + vy * dy) / (d * len) < c.half_angle_cos {
                    return None;
                }
                let d = d as i64;
                let damage = if d <= c.min_radius || c.radius <= c.min_radius {
                    c.damage
                } else {
                    c.damage - (c.damage - c.min_damage) * (d - c.min_radius) / (c.radius - c.min_radius)
                };
                Some((t, damage))
            })
            .collect();
        for (t, damage) in hit {
            self.damage_troop(t, damage, s.source);
        }
    }

    /// Knock troops near an impact at `at` straight away from it; walkers then find a new route to their target. A
    /// troop at the impact point itself (the target of a shell that homes on it) goes on the way the shell came from
    /// `from` (rules KNOCKBACK_IS_INSTANT).
    fn knock_back(&mut self, at: Pos, from: Pos, p: Push, ground: bool, air: bool) {
        for t in self.troops_within(at, p.radius, ground, air) {
            if self.troops[t].spec.housing > p.housing_limit {
                continue;
            }
            let pos = self.troops[t].pos;
            let away = push_away(pos, if pos == at { from } else { at }, p.distance);
            self.displace(t, away);
        }
    }

    /// The next hop of a chain attack: the `factor` valid troops nearest `at`, within reach, besides the one just hit
    /// (untargetable ones skipped, rules::CHAIN_SKIPS_UNTARGETABLE).
    fn chain_from(&mut self, s: &Shot, c: Chain, at: Pos) {
        let now = self.tick;
        let mut near: Vec<usize> = (0..self.troops.len())
            .filter(|&t| {
                let tr = &self.troops[t];
                t != s.target
                    && tr.alive
                    && (if tr.spec.flying { s.air } else { s.ground })
                    && dist2(at, tr.pos) <= c.distance * c.distance
                    && (!rules::CHAIN_SKIPS_UNTARGETABLE || tr.targetable(now))
            })
            .collect();
        near.sort_by_key(|&t| (dist2(at, self.troops[t].pos), t));
        let damage = s.damage * (100 - c.reduction_pct) / 100;
        let next = (c.depth > 1).then_some(Chain { depth: c.depth - 1, ..c });
        for t in near.into_iter().take(c.factor) {
            let delay = if c.speed > 0 { rules::travel_ticks(isqrt(dist2(at, self.troops[t].pos)), c.speed) } else { c.delay };
            self.shots.push(Shot {
                lands: self.tick + delay,
                target: t,
                at: self.troops[t].pos,
                damage,
                permil_hp: s.permil_hp,
                splash: 0,
                ground: s.ground,
                air: s.air,
                tracks: true,
                chain: next,
                cone: None,
                push: None,
                poison: None,
                origin: at,
                source: s.source,
                spell: None,
                hero_pct: s.hero_pct,
                by: s.by,
            });
        }
    }

    fn land_blasts(&mut self) {
        let now = self.tick;
        let (due, rest): (Vec<Blast>, Vec<Blast>) = std::mem::take(&mut self.blasts).into_iter().partition(|b| b.lands <= now);
        self.blasts = rest;
        for blast in due {
            let hit: Vec<usize> = (0..self.buildings.len())
                .filter(|&k| {
                    let b = &self.buildings[k];
                    b.alive && b.revealed && b.solid.dist2_to(blast.at) <= blast.radius * blast.radius
                })
                .collect();
            for k in hit {
                // PreferedTargetDamageMod against the unit's preferred class (rules::DEATH_BLAST_TAKES_PREFERRED_DAMAGE_MOD).
                let base = if rules::DEATH_BLAST_TAKES_PREFERRED_DAMAGE_MOD {
                    self.troops[blast.unit].spec.preferred_damage_on(blast.damage, &self.buildings[k].spec)
                } else {
                    blast.damage
                };
                let damage = match blast.owner {
                    Some(i) => self.death_damage(i, base, Target::Building(k)),
                    None => base,
                };
                self.damage_building(k, damage);
            }
        }
    }

    fn reveal(&mut self, b: usize) {
        self.buildings[b].revealed = true;
        let solid = self.buildings[b].solid;
        self.grid.place(&solid, Terrain::Blocked);
        self.events.push(Event::Revealed { tick: self.tick, building: self.buildings[b].spec.name.clone(), index: b });
    }

    fn damage_building(&mut self, k: usize, damage: i64) {
        let now = self.tick;
        let b = &mut self.buildings[k];
        if !b.alive || now < b.fx.invulnerable_until {
            return;
        }
        b.hp -= damage;
        if b.hp > 0 {
            return;
        }
        b.alive = false;
        let solid = b.solid;
        if !b.spec.is_wall() {
            self.destroyed += 1;
        }
        self.grid.clear(&solid);
        let center = self.buildings[k].center;
        if let Some(b) = self.buildings[k].spec.death_blast {
            self.shots.push(Shot::plain(self.tick + b.delay, 0, center, b.damage, b.radius, b.ground, b.air, false).from(Source::Blast));
        }
        if let Some(spell) = self.buildings[k].spec.weapon.as_ref().filter(|w| w.cast_on_death).and_then(|w| w.spell.clone()) {
            self.cast(spell, center, self.tick);
        }
        self.home_fell(k);
        let percent = self.percent();
        self.events.push(Event::Destroyed { tick: self.tick, building: self.buildings[k].spec.name.clone(), index: k, percent });
    }

    /// Damage an attacking unit (a dead one is left alone). An extended unit's damage first passes the status track's
    /// incoming_damage (shields); a hit that would knock it out may first start its abilities (knocked_out); what it
    /// took feeds its abilities' damage and received-hit triggers.
    fn damage_troop(&mut self, t: usize, damage: i64, source: Source) {
        if !self.troops[t].alive {
            return;
        }
        let special = self.troops[t].ext.is_some();
        let damage = if special { self.incoming_damage(t, damage, source) } else { damage };
        let damage = if special && damage > 0 && damage >= self.troops[t].hp { self.knocked_out(t, damage) } else { damage };
        self.troops[t].hp -= damage;
        if self.troops[t].hp <= 0 && self.troops[t].alive {
            self.kill_troop(t, true);
        } else if special && self.troops[t].alive {
            self.took_damage(t, damage, source);
        }
    }

    /// `blast`: whether the troop's death damage (DieDamage) goes off (not for a spent siege machine).
    fn kill_troop(&mut self, t: usize, blast: bool) {
        let troop = &mut self.troops[t];
        troop.alive = false;
        let spec = troop.spec.clone();
        if blast && spec.die_damage > 0 {
            let owner = troop.ext.is_some().then_some(t);
            self.blasts.push(Blast {
                lands: self.tick + spec.die_delay,
                at: troop.pos,
                damage: spec.die_damage,
                radius: spec.die_radius,
                owner,
                unit: t,
            });
        }
        self.events.push(Event::TroopDied { tick: self.tick, troop: spec.name.clone(), id: t });
        if rules::FRIENDLY_HOUSING_COUNTS_ALL_ATTACKERS || matches!(self.troops[t].kind(), None | Some(UnitKind::Troop | UnitKind::Cc)) {
            self.housing_died += spec.housing;
        }
        if !self.ext_units.is_empty() {
            self.on_death(t);
        }
        if self.troops[t].ext.is_none() {
            self.plain_unit_died(t);
        }
    }
}

/// A speed changed by `pct` percent (negative slows).
fn slowed(speed: i64, pct: i64) -> i64 {
    if pct == 0 {
        speed
    } else {
        (speed * (100 + pct) / 100).max(0)
    }
}

/// An interval stretched by an attack speed change of `pct` percent (negative slows).
fn stretched(interval: i64, pct: i64) -> i64 {
    if pct == 0 {
        interval
    } else {
        interval * 100 / (100 + pct).max(1)
    }
}
