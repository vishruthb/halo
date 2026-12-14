//! Core-owned state for the attacking side's extended units and the timed effects on every object. Track files read
//! and write these fields; they do not add fields here (use the `tags` escape hatches instead) so that tracks do not
//! collide in this file.
//!
//! Units: ticks for times and expiries (an expiry is the first tick the effect is gone), position units for ranges,
//! hundredths of a hit point for health and damage, raw table numbers for percentages.

use crate::ability::{AbilitySpec, EquipmentSpec};
use crate::armory::UnitEntry;
use crate::army::HeroMode;
use crate::geom::Pos;
use crate::spec::{Chain, SpellSpec, TroopSpec};
use serde::Serialize;
use std::collections::BTreeMap;
use std::sync::Arc;

/// A value that holds until a tick: `at(now)` is `value` while `now < until`, else 0.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Timed {
    pub value: i64,
    pub until: i64,
}

impl Timed {
    pub const NONE: Timed = Timed { value: 0, until: 0 };

    pub fn new(value: i64, until: i64) -> Self {
        Timed { value, until }
    }

    pub fn active(&self, now: i64) -> bool {
        now < self.until
    }

    pub fn at(&self, now: i64) -> i64 {
        if now < self.until {
            self.value
        } else {
            0
        }
    }

    /// Replace it.
    pub fn set(&mut self, value: i64, until: i64) {
        *self = Timed { value, until };
    }

    /// Keep the stronger value; on a tie, the later expiry. An expired value always gives way.
    pub fn raise(&mut self, value: i64, until: i64, now: i64) {
        if !self.active(now) || value > self.value || (value == self.value && until > self.until) {
            *self = Timed { value, until };
        }
    }

    /// End it now.
    pub fn clear(&mut self) {
        *self = Timed::NONE;
    }
}

/// Health given back every `every` ticks (Regeneration), from `next` until `until`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Regen {
    pub amount: i64,
    pub every: i64,
    pub next: i64,
    pub until: i64,
}

/// A change to the unit's next attacks, installed by an ability or a spell and consumed by the hits track.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OnHit {
    /// Index into the unit's abilities of the ability that installed it, so it can be removed when that ability ends.
    pub ability: Option<usize>,
    /// First tick it no longer applies (i64::MAX: no time limit).
    pub until: i64,
    /// Attacks it still applies to; negative: no limit.
    pub hits_left: i64,
    /// Added damage per hit, hundredths.
    pub extra_flat: i64,
    /// Added percent against targets of a building class (None: every target).
    pub extra_pct: i64,
    pub extra_vs: Option<String>,
    /// Added thousandths of the target's maximum hit points.
    pub permil_hp: i64,
    /// Splash radius override, position units (0: the unit's own).
    pub splash: i64,
    /// Frost on hit: slow percent and ticks.
    pub frost_pct: i64,
    pub frost_time: i64,
    /// Stun on hit, ticks.
    pub stun_time: i64,
    /// Hundredths given back to the attacker per hit (lifesteal; SelfDamagePerHit negated).
    pub lifesteal: i64,
    pub chain: Option<Chain>,
}

/// Timed modifiers on an attacking unit. The status track decides how sources stack; core reads only the
/// targetable and attack/retarget/frozen gates, `prefer` for target choice, `jumper_until` for walls and
/// `triggers_traps` for traps. The status track applies movement, interval, range, shields and health through its
/// hooks; the hits track applies the damage fields (spell_damage_pct, ability_damage_pct, dps) and `on_hit` in
/// outgoing_damage and on_hit.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    /// Damage boost from spells (Rage, Rage Gem aura: DamageBoostPercent), percent after any hero multiplier.
    pub spell_damage_pct: Timed,
    /// Damage boost from abilities (BoostDamagePercentage), percent.
    pub ability_damage_pct: Timed,
    /// Attack speed change, percent (positive faster).
    pub attack_speed_pct: Timed,
    /// Movement boost from spells: SpeedBoost (SpeedBoost2 or the hero share for heroes), raw table value;
    /// rules::spell_speed_boost turns it into table Speed.
    pub speed_pct: Timed,
    /// Movement change from abilities (SpeedBoost), raw table units.
    pub speed_boost: Timed,
    /// Attack interval override, ticks (value 0: none).
    pub interval: Timed,
    /// Attack range override, position units (value 0: none).
    pub range: Timed,
    /// Damage taken is reduced by this percent (ShieldProtectionPercent).
    pub shield_pct: Timed,
    /// Trap damage taken is reduced by this percent (TrapShieldProtectionPercent).
    pub trap_shield_pct: Timed,
    /// Extra maximum health, hundredths (Life Gem).
    pub extra_hp: Timed,
    /// Maximum health increase, percent (PercentHealthIncrease).
    pub health_pct: Timed,
    pub regen: Regen,
    /// Slow from frost, percent (positive slows movement and attacks).
    pub frost: Timed,
    /// Movement speed override, position units per second (a dash; value 0: none).
    pub speed_override: Timed,
    /// DPS override, raw table DPS (an ability's DPS column; value 0: none). The status track sets it; the hits
    /// track's outgoing_damage turns it into damage per hit.
    pub dps: Timed,
    /// Whether the unit sets traps off, replacing the spec's TriggersTraps while active (an ability's TriggersTraps
    /// column): value 1 sets them off, -1 does not. Read by core in traps_act.
    pub triggers_traps: Timed,
    /// Hidden from defenses and defenders until this tick (IsInvisible, Invisibility spell).
    pub invisible_until: i64,
    /// Not a target until this tick (Untargetable).
    pub untargetable_until: i64,
    /// Friendly spells leave it alone until this tick (ImmuneToFriendlySpells).
    pub immune_until: i64,
    /// Does not attack until this tick (DisableAttacking); it still moves.
    pub no_attack_until: i64,
    /// Keeps its target until this tick (DisableRetargeting): it does not turn to defending units.
    pub no_retarget_until: i64,
    /// Does nothing at all until this tick.
    pub frozen_until: i64,
    /// Crosses walls until this tick (Jump spell, IsJumper abilities).
    pub jumper_until: i64,
    /// Preferred building class and its expiry, replacing the spec's while active.
    pub prefer: Option<(String, i64)>,
    pub on_hit: Vec<OnHit>,
    /// Track-defined values, by key; see Status::tag and Status::set_tag.
    pub tags: Vec<(&'static str, Timed)>,
}

impl Status {
    pub fn targetable(&self, now: i64) -> bool {
        now >= self.invisible_until && now >= self.untargetable_until
    }

    pub fn tag(&self, key: &str, now: i64) -> i64 {
        self.tags.iter().find(|(k, _)| *k == key).map_or(0, |(_, t)| t.at(now))
    }

    pub fn set_tag(&mut self, key: &'static str, value: Timed) {
        match self.tags.iter_mut().find(|(k, _)| *k == key) {
            Some((_, t)) => *t = value,
            None => self.tags.push((key, value)),
        }
    }
}

/// What an extended attacking unit is.
#[derive(Clone, Debug)]
pub enum UnitKind {
    /// A trained troop that has abilities or has been given a status (a buffed Dragon).
    Troop,
    /// A hero; `slot` indexes Battle::heroes.
    Hero { name: String, slot: usize, mode: HeroMode },
    /// A hero's pet; `master` is the hero's troop index.
    Pet { master: usize },
    /// A siege machine and the Clan Castle troops it carries.
    Siege { cargo: Vec<Arc<TroopSpec>>, opened: bool },
    /// A Clan Castle troop.
    Cc,
    /// A unit an ability or spell brought; `owner` is the troop index that brought it, `expires` the tick it goes.
    Summon { owner: Option<usize>, expires: Option<i64> },
}

/// One ability on one unit.
#[derive(Clone, Debug)]
pub struct AbilityState {
    pub spec: Arc<AbilitySpec>,
    pub active: bool,
    /// Times it has started.
    pub activations: i64,
    /// Tick of the last start, and the first tick it is over by time (i64::MAX: not by time).
    pub since: i64,
    pub ends_at: i64,
    /// A start waiting out PreActivationDelayTime.
    pub starts_at: Option<i64>,
    /// First tick it may start again (ActivationCooldown).
    pub ready_at: i64,
    /// Attacks since it started (DeactivateAfterNumberOfHits) and in all (ActiveAfterNumHits).
    pub hits: i64,
    pub total_hits: i64,
    /// Hits received since it started and in all.
    pub received: i64,
    pub total_received: i64,
    /// Damage taken toward the next AfterTakingDamage start, hundredths.
    pub damage_taken: i64,
    /// Battle::housing_died when the unit came (moved on by each AfterFriendlyHousingDied start).
    pub housing_died_base: i64,
    /// Battle::housing_deployed when the ability last started, for DeactivateAfterHousingSpaceDeployed.
    pub deployed_base: i64,
    /// Track-defined counter (spawns done, bounces left...).
    pub counter: i64,
    /// The (unit, ability index) this ability handed to its master at its start (pets track), ended with it. Kept
    /// here because the pet's master can change while it lasts (SwitchHero, a revived hero is a new unit).
    pub given: Option<(usize, usize)>,
}

impl AbilityState {
    pub fn new(spec: Arc<AbilitySpec>) -> Self {
        AbilityState {
            spec,
            active: false,
            activations: 0,
            since: 0,
            ends_at: i64::MAX,
            starts_at: None,
            ready_at: 0,
            hits: 0,
            total_hits: 0,
            received: 0,
            total_received: 0,
            damage_taken: 0,
            housing_died_base: 0,
            deployed_base: 0,
            counter: 0,
            given: None,
        }
    }

    /// Whether another start is allowed by MaxActivations.
    pub fn has_charges(&self) -> bool {
        self.spec.max_activations == 0 || self.activations < self.spec.max_activations
    }
}

/// Everything an attacking unit has beyond a plain troop. Plain troops have none (Troop::ext is None).
#[derive(Clone, Debug)]
pub struct UnitExt {
    pub kind: UnitKind,
    pub abilities: Vec<AbilityState>,
    pub status: Status,
    /// Tick the unit came onto the field.
    pub deployed: i64,
}

impl UnitExt {
    pub fn new(kind: UnitKind, deployed: i64) -> Self {
        UnitExt { kind, abilities: Vec::new(), status: Status::default(), deployed }
    }

    /// The troop index of the unit's master or owner (a pet's hero, a summon's summoner).
    pub fn master(&self) -> Option<usize> {
        match self.kind {
            UnitKind::Pet { master } => Some(master),
            UnitKind::Summon { owner, .. } => owner,
            _ => None,
        }
    }
}

/// Timed effects on a building or a defending unit, set by attack spells and abilities (the strike track) and read
/// by core: frozen, stunned and inert objects do nothing; untargetable ones are not chosen by troops; invulnerable
/// ones take no damage; `attack_slow` stretches defenses' and defenders' attacks; `slow` stretches defenders' moves;
/// `poison` hurts defenders every tick (set it with poison_defender). Buildings ignore `slow` and `poison`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Effects {
    pub frozen_until: i64,
    pub stunned_until: i64,
    /// Overgrowth: does nothing until this tick.
    pub inert_until: i64,
    pub untargetable_until: i64,
    pub invulnerable_until: i64,
    /// Movement change percent (negative slows).
    pub slow: Timed,
    /// Attack speed change percent (negative slows).
    pub attack_slow: Timed,
    /// Damage per tick, hundredths (defenders only).
    pub poison: Timed,
}

impl Effects {
    /// Frozen, stunned or inert at this tick.
    pub fn disabled(&self, now: i64) -> bool {
        now < self.frozen_until || now < self.stunned_until || now < self.inert_until
    }
}

/// What an attack, effect or projectile is aimed at.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Target {
    Building(usize),
    Defender(usize),
    Troop(usize),
}

/// Where damage to an attacking unit comes from (for shields that only cover some of it).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Source {
    #[default]
    Defense,
    Trap,
    Defender,
    /// A spell area (defensive spells, or an attack spell's TroopDamagePermil on friends).
    Spell,
    /// Poison ticking on the unit.
    Poison,
    /// A building's or defender's death blast.
    Blast,
    /// Damage the unit does to itself (self-destruct, HP loss over time).
    Own,
}

/// The side a spell area belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Attack,
    Defense,
}

/// When an ability effect is dispatched: at a trigger with a PreActivationDelayTime still to wait, at its start,
/// at its end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Windup,
    Start,
    End,
}

/// The track a timer belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Track {
    Status,
    Strike,
    Hits,
    Summons,
    Heroes,
    Pets,
    Siege,
    Troops,
}

/// A wake-up a track schedules with Battle::after; delivered to that track's `*_timer` function on its tick.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timer {
    pub track: Track,
    pub unit: Option<usize>,
    pub ability: Option<usize>,
    /// Track-defined meaning.
    pub code: u32,
    pub value: i64,
}

/// A projectile from the attacking side, landing at `lands` through the hits track's land_missile.
#[derive(Clone, Debug)]
pub struct Missile {
    pub lands: i64,
    /// The attacking unit that fired it and, for an ability's projectile, the ability index.
    pub owner: Option<usize>,
    pub ability: Option<usize>,
    pub target: Target,
    /// Where it lands when it does not track its target.
    pub at: Pos,
    pub origin: Pos,
    pub tracks: bool,
    /// Hundredths.
    pub damage: i64,
    /// Splash radius, position units (0: the target only).
    pub splash: i64,
    pub bounces_left: i64,
    /// Buildings or defenders already hit (bounce and pierce bookkeeping).
    pub hit: Vec<Target>,
    /// An area spell it casts where it lands.
    pub spell: Option<Arc<SpellSpec>>,
    /// Track-defined meaning.
    pub code: u32,
}

/// What the attacker still holds. Spent when actions are scheduled (Clan Castle troops when they are released).
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Reserve {
    /// Troops by name; None when the loadout lists no troops (deploys are then unlimited).
    pub troops: Option<BTreeMap<String, usize>>,
    pub spells: BTreeMap<String, usize>,
    pub cc_spells: BTreeMap<String, usize>,
    /// Clan Castle troops not yet on the field (deploy_cc or a siege machine takes them).
    pub cc_troops: BTreeMap<String, usize>,
    /// Hero slots not yet deployed (true: still held).
    pub heroes: Vec<bool>,
    /// The loadout's siege machine while it is still held.
    pub siege: Option<String>,
    /// Siege machines deployed so far.
    pub sieges_used: usize,
    /// Whether the Clan Castle can still be deployed (deploy_cc), true while any of its troops are held.
    pub cc: bool,
}

impl Reserve {
    /// Whether anything is left to deploy or cast.
    pub fn any(&self) -> bool {
        self.troops.as_ref().is_some_and(|t| t.values().any(|&n| n > 0))
            || self.spells.values().any(|&n| n > 0)
            || self.cc_spells.values().any(|&n| n > 0)
            || self.heroes.iter().any(|&h| h)
            || self.siege.is_some()
            || (self.cc && self.cc_troops.values().any(|&n| n > 0))
    }
}

/// A hero of the loadout, built when the plan was scheduled.
#[derive(Clone, Debug)]
pub struct HeroSlot {
    pub name: String,
    pub mode: HeroMode,
    pub spec: Arc<TroopSpec>,
    /// Its own SpecialAbilities, then each equipment piece's main and extra abilities.
    pub abilities: Vec<Arc<AbilitySpec>>,
    /// The pieces it carries, at their Blacksmith-capped levels (name, columns, stats).
    pub equipment: Vec<EquipmentSpec>,
    /// Sum of the equipment's HealOnActivation, hundredths.
    pub heal_on_activation: i64,
    pub pet: Option<UnitEntry>,
    /// Troop indices once on the field.
    pub unit: Option<usize>,
    pub pet_unit: Option<usize>,
    pub deployed_at: Option<i64>,
    /// Ability actions that fired something.
    pub presses: i64,
}

/// A spell area as seen from outside (tests, observations).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SpellView {
    pub name: String,
    pub side: Side,
    pub center: Pos,
    /// Tick of the next pulse and pulses left.
    pub next: i64,
    pub hits_left: i64,
    pub owner: Option<usize>,
    /// Camp or Clan Castle for a plan's cast; None for spells from abilities and defenses.
    pub source: Option<crate::army::SpellSource>,
}

/// The role of a defending unit, for effects that treat heroes and guardians differently.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DefenderRole {
    Hero,
    Guardian,
    ClanCastle,
    Builder,
    /// Spawned by a trap (Skeleton Trap).
    Trap,
    Other,
}
