//! Special abilities (referenced.special_abilities) and hero equipment (the equipment table), read generically from
//! their columns. Units follow the rest of the crate: times in ticks, ranges and radii in position units, hit points
//! and damage in hundredths of a hit point; percentages, permils and SpeedBoost stay raw table values, since their
//! scale is a hypothesis for the track that applies them.

use crate::data::{Columns, Row};
use crate::rules::{hp, hundredths, ms_to_ticks, speed};
use crate::spec::Chain;

/// What makes an ability start. The first matching column wins, in the order of the variants.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    /// The hero's ability button (ActiveAfterPlayerInput): an `ability` action.
    PlayerInput,
    /// When the unit dies (ActiveOnDeath).
    OnDeath,
    /// Each time the unit has taken this much damage, in hundredths (ActiveAfterTakingDamage).
    AfterTakingDamage(i64),
    /// On every n-th attack of the unit (ActiveAfterNumHits).
    AfterNumHits(i64),
    /// Once attacking units of this much housing space in all have died since the unit came (ActiveAfterFriendlyHousingSpaceDied).
    AfterFriendlyHousingDied(i64),
    /// After the unit has been hit n times (ActivateAfterNumReceivedHits).
    AfterReceivedHits(i64),
    /// When the unit's master (a pet's hero) dies (ActiveOnMasterDeath).
    OnMasterDeath,
    /// When the unit is placed (ActiveAfterPlaceCommand; see rules::PLACE_COMMAND_IS_DEPLOY).
    AfterPlaceCommand,
    /// When the unit becomes targetable, e.g. a Battle Drill surfacing (ActiveOnBecomingTargetable); a track fires it.
    OnBecomingTargetable,
    /// This many ticks after the unit comes (ActiveAfterTime).
    AfterTime(i64),
    /// While no other attacking unit is within `alone_radius` (ActiveWhileAlive with ActiveWhileAloneRadius).
    WhileAlone,
    /// While alive (ActiveWhileAlive); with an ActivationCooldown it fires again every cooldown.
    WhileAlive,
    /// When the building the unit lives in falls (ActivateAfterHomeBuildingDies: the Smasher's Town Hall); only
    /// defending units have a home building, so the attacking side never starts it.
    AfterHomeBuildingDies,
    /// Started by game code only (ActivateFromGameSystem, crafted defenses); the engine never starts it.
    GameSystem,
    /// No activation column: active from the moment the unit comes.
    FromDeploy,
}

/// How long an active ability lasts (DeactivateAfterTime).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Duration {
    /// 1 ms: starts and ends on the same tick (a one-off effect).
    Instant,
    /// This many ticks.
    For(i64),
    /// -1: until another deactivation criterion is met.
    UntilCriteria,
    /// Empty or 0: no time limit.
    Unlimited,
}

/// Stat changes while the ability is active.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AbilityStats {
    /// BoostDamagePercentage, raw percent.
    pub damage_pct: i64,
    /// BoostAttackSpeedPercentage, raw percent.
    pub attack_speed_pct: i64,
    /// AttackSpeed override in ms and in ticks (0: none).
    pub attack_ms: i64,
    pub attack_interval: i64,
    /// AttackRange and MinAttackRange overrides in position units (0: none).
    pub range: i64,
    pub min_range: i64,
    /// DPS override, raw table DPS (0: none).
    pub dps: i64,
    /// HealthOverride in hundredths (0: none).
    pub health_override: i64,
    /// SpeedBoost, raw (its scale against Speed is a hypothesis for the status track).
    pub speed_boost: i64,
    /// Speed override in position units per second (a dash; 0: none).
    pub speed: i64,
    /// ShieldProtectionPercent and TrapShieldProtectionPercent.
    pub shield_pct: i64,
    pub trap_shield_pct: i64,
    /// PercentHealthIncrease.
    pub health_pct: i64,
    /// GrowthScale, raw (probably visual).
    pub growth_scale: i64,
    pub jumper: bool,
    pub invisible: bool,
    pub untargetable: bool,
    pub immune_to_friendly_spells: bool,
    pub disable_attacking: bool,
    pub disable_retargeting: bool,
    pub disable_default_equipment: bool,
    pub self_destruct: bool,
    pub force_retarget: bool,
    /// PreferedTargetBuildingClass and SecondaryTargetBuildingClass while active.
    pub preferred_class: Option<String>,
    pub secondary_class: Option<String>,
    pub prefer_heroes: bool,
    /// FightWithGroups while active, when the column is set.
    pub fight_with_groups: Option<bool>,
    /// TargetKilledCooldownTimer in ticks.
    pub target_killed_cooldown: i64,
    /// Projectile override for normal attacks.
    pub projectile: Option<String>,
    /// JumpHeightPercentage, raw (probably visual).
    pub jump_height_pct: i64,
    /// TriggersTraps while active, when the column is set (a dash that sets traps off).
    pub triggers_traps: Option<bool>,
}

/// Changes to each attack while the ability is active.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HitMods {
    /// Damage (hundredths): an activation projectile's, a penetrating dash's or a chain's base damage.
    pub damage: i64,
    /// ExtraDamageFlat in hundredths.
    pub extra_flat: i64,
    /// ExtraDamagePercentageAgainstTarget against ExtraDamageTarget (a building class; None: every target).
    pub extra_pct: i64,
    pub extra_target: Option<String>,
    /// DamagePermilHp: thousandths of the target's maximum hit points.
    pub permil_hp: i64,
    /// DamageRadius (splash) in position units.
    pub splash: i64,
    /// FrostOnHitPercent and FrostOnHitTime (ticks).
    pub frost_pct: i64,
    pub frost_time: i64,
    /// StunOnHitTime in ticks.
    pub stun_time: i64,
    /// SelfDamagePerHit in hundredths; negative heals the attacker.
    pub self_damage: i64,
    /// ChainAttack* columns.
    pub chain: Option<Chain>,
    pub chain_multiple: bool,
    pub chain_keep_first: bool,
    pub chain_frost_or_stun: bool,
    /// PoisonOnHitSpell at PoisonOnHitSpellLevel for PoisonOnHitDuration ticks.
    pub poison: Option<(String, usize, i64)>,
    /// Pushback in position units.
    pub pushback: i64,
    /// StunTargetOnActivateTime in ticks.
    pub stun_target_on_activate: i64,
    pub retarget_after_hit: bool,
}

/// A projectile fired when the ability starts (ProjectileOnActivation*).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActivationProjectile {
    pub name: String,
    pub count: i64,
    pub different_targets: bool,
    pub copy_target: bool,
    /// ProjectileOnActivationDirection, raw.
    pub direction: i64,
    pub bounces: i64,
    /// PenetratingRadius and PenetratingExtraRange in position units.
    pub penetrating_radius: i64,
    pub penetrating_extra_range: i64,
    /// PreferedTargetBuildingClass of the ability: what the projectile seeks.
    pub seeks: Option<String>,
}

/// The unit itself hits what it passes while the ability lasts (ActAsPenetrating*).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Penetrate {
    pub damage: i64,
    pub radius: i64,
    pub air: bool,
    pub ground: bool,
}

/// Spells and projectiles the ability delivers.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Delivery {
    pub projectile: Option<ActivationProjectile>,
    /// SelfSpell at SelfSpellLevel: cast once where the unit stands.
    pub self_spell: Option<(String, usize)>,
    /// AuraSpell at AuraSpellLevel: carried by the unit while the ability is active.
    pub aura_spell: Option<(String, usize)>,
    /// CastSpell at CastSpellLevel on a building of class CastSpellTarget.
    pub cast_spell: Option<(String, usize)>,
    pub cast_target: Option<String>,
    pub spells_boosted_by_parent: bool,
    pub penetrate: Option<Penetrate>,
}

/// Units the ability puts on the field (SpawnedTroop and its columns).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AbilitySummon {
    pub troop: String,
    /// TroopCount.
    pub count: i64,
    /// SpawnnedTroopsPerHit and SpawnnedTroopsPerDamage.
    pub per_hit: i64,
    pub per_damage: i64,
    /// SpawnDelayBetweenHitsMS in ticks.
    pub gap: i64,
    /// SpawnPattern (InFront, SemiCircleBehind, SemiCircleInFront).
    pub pattern: Option<String>,
    /// TroopLevel (0: empty), or the attacker's own level of that troop (CopySpawnnedTroopLevelFromAvatar).
    pub level: usize,
    pub copy_level: bool,
    pub remaining_on_death: bool,
}

/// A forced move (MovementOverride*): toward `target` ("MapCenter", "TownHall", "DirectionOfParent") for `distance`
/// (raw; its unit is unknown) at Speed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Movement {
    pub target: String,
    pub distance: i64,
    pub speed: i64,
}

/// Healing: HealOnActivation (hundredths) once, Regeneration (hundredths) every RegenerationTimeBetweenHitsMS
/// (ticks), and HealOnReflect (raw).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AbilityHeal {
    pub on_activation: i64,
    pub regen: i64,
    pub regen_every: i64,
    pub on_reflect: i64,
}

/// Reflect* columns: damage sent back at attackers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reflect {
    /// ReflectedDamage, raw.
    pub damage: i64,
    pub cooldown: i64,
    pub range: i64,
    pub behavior: Option<String>,
    pub projectile: Option<String>,
}

/// Recall* columns: troops taken off the field to be put down again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Recall {
    pub housing: i64,
    pub radius: i64,
    pub heal_pct: i64,
    /// RecallSpeedBoost raw, for RecallSpeedBoostTimeMS (ticks).
    pub speed_boost: i64,
    pub speed_boost_time: i64,
}

/// An ability handed to another unit (GivenAbility at GivenAbilityLevel).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GivenAbility {
    pub name: String,
    pub level: usize,
    pub to_master: bool,
    pub to_spawned: bool,
    pub attach_to_master: bool,
}

/// One special ability at one level.
#[derive(Debug, Clone)]
pub struct AbilitySpec {
    pub name: String,
    pub level: usize,
    pub trigger: Trigger,
    /// SimulatePlayerInputOnDeath (see rules::SIMULATE_PLAYER_INPUT_ON_DEATH).
    pub input_on_death: bool,
    /// MaxActivations; 0 when the column is empty, meaning no limit.
    pub max_activations: i64,
    /// ActivationCooldown in ticks.
    pub cooldown: i64,
    /// PreActivationDelayTime and PreDeactivationDelayTime in ticks.
    pub pre_delay: i64,
    pub post_delay: i64,
    pub duration: Duration,
    /// DeactivateAfterNumberOfHits, DeactivateAfterNumReceivedHits, DeactivateAfterHousingSpaceDeployed (0: none).
    pub end_after_hits: i64,
    pub end_after_received_hits: i64,
    pub end_after_housing_deployed: i64,
    pub end_when_master_dies: bool,
    pub end_on_death: bool,
    /// DeactivateAfterPlayerInput: the hero's ability button ends it.
    pub end_on_player_input: bool,
    pub end_when_any: bool,
    pub end_when_spawns_done: bool,
    /// ActiveWhileAloneRadius and DeactivateWhileNotAloneRadius in position units.
    pub alone_radius: i64,
    pub not_alone_radius: i64,
    pub dont_activate_when_dead: bool,
    pub priority: i64,
    /// IsPlaceholder: the behaviour lives in client code, not in the columns.
    pub placeholder: bool,
    pub stats: AbilityStats,
    pub hit: HitMods,
    pub delivery: Delivery,
    pub summon: Option<AbilitySummon>,
    pub movement: Option<Movement>,
    pub heal: AbilityHeal,
    pub reflect: Option<Reflect>,
    pub recall: Option<Recall>,
    pub given: Option<GivenAbility>,
    /// ExtraAbilities on the ability row, with levels.
    pub extra: Vec<(String, usize)>,
    pub columns: Columns,
}

/// Names and levels from a pair of ';'-separated columns ("A;B", "10;1"); a missing level is 1.
pub fn names_with_levels(names: Option<&str>, levels: Option<&str>) -> Vec<(String, usize)> {
    let levels: Vec<usize> = levels.map(|l| l.split(';').map(|v| v.trim().parse().unwrap_or(1)).collect()).unwrap_or_default();
    names
        .map(|n| {
            n.split(';')
                .map(str::trim)
                .filter(|n| !n.is_empty())
                .enumerate()
                .map(|(k, n)| (n.to_string(), levels.get(k).copied().unwrap_or(1).max(1)))
                .collect()
        })
        .unwrap_or_default()
}

/// The names and levels a row lists in a name column and a level column; the level column may hold a ';'-separated
/// string ("10;1") or a single number.
pub fn listed(row: &Row<'_>, names: &str, levels: &str) -> Vec<(String, usize)> {
    let levels = row.get(levels).and_then(|v| v.as_str().map(str::to_string).or_else(|| v.as_i64().map(|n| n.to_string())));
    names_with_levels(row.text(names), levels.as_deref())
}

/// A level column that may hold a number or a numeric string.
fn level_of(row: &Row<'_>, column: &str) -> usize {
    match row.get(column) {
        Some(v) => v.as_i64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok())).unwrap_or(1).max(1) as usize,
        None => 1,
    }
}

impl AbilitySpec {
    /// Columns it sets that the battle reads but does not model; each is warned about once when the ability starts.
    /// (GrowthScale and JumpHeightPercentage only change how a unit looks: the GROWTH_IS_VISUAL note in rules.)
    pub fn unmodelled(&self) -> Vec<&'static str> {
        let set = [
            (self.post_delay > 0, "PreDeactivationDelayTime"),
            (self.priority != 0, "Priority"),
            (self.delivery.spells_boosted_by_parent, "SpellsBoostedByParent"),
            (self.hit.chain_multiple, "ChainAttackAllowMultipleChains"),
            (self.stats.min_range > 0, "MinAttackRange"),
            (self.stats.secondary_class.is_some(), "SecondaryTargetBuildingClass"),
            (self.stats.prefer_heroes, "PreferHeroes"),
        ];
        set.into_iter().filter(|(on, _)| *on).map(|(_, c)| c).collect()
    }

    pub fn from_row(row: Row<'_>) -> Self {
        let int = |c: &str| row.int(c);
        let flag = |c: &str| row.flag(c);
        let text = |c: &str| row.text(c).map(str::to_string);
        let named = |name: &str, level: &str| row.text(name).map(|n| (n.to_string(), level_of(&row, level)));
        let trigger = if flag("ActiveAfterPlayerInput") {
            Trigger::PlayerInput
        } else if flag("ActiveOnDeath") {
            Trigger::OnDeath
        } else if int("ActiveAfterTakingDamage") > 0 {
            Trigger::AfterTakingDamage(hp(int("ActiveAfterTakingDamage")))
        } else if int("ActiveAfterNumHits") > 0 {
            Trigger::AfterNumHits(int("ActiveAfterNumHits"))
        } else if int("ActiveAfterFriendlyHousingSpaceDied") > 0 {
            Trigger::AfterFriendlyHousingDied(int("ActiveAfterFriendlyHousingSpaceDied"))
        } else if int("ActivateAfterNumReceivedHits") > 0 {
            Trigger::AfterReceivedHits(int("ActivateAfterNumReceivedHits"))
        } else if flag("ActiveOnMasterDeath") {
            Trigger::OnMasterDeath
        } else if flag("ActiveAfterPlaceCommand") {
            Trigger::AfterPlaceCommand
        } else if flag("ActiveOnBecomingTargetable") {
            Trigger::OnBecomingTargetable
        } else if int("ActiveAfterTime") > 0 {
            Trigger::AfterTime(ms_to_ticks(int("ActiveAfterTime")))
        } else if flag("ActiveWhileAlive") && int("ActiveWhileAloneRadius") > 0 {
            Trigger::WhileAlone
        } else if flag("ActiveWhileAlive") {
            Trigger::WhileAlive
        } else if flag("ActivateAfterHomeBuildingDies") {
            Trigger::AfterHomeBuildingDies
        } else if flag("ActivateFromGameSystem") {
            Trigger::GameSystem
        } else {
            Trigger::FromDeploy
        };
        let duration = match int("DeactivateAfterTime") {
            1 => Duration::Instant,
            -1 => Duration::UntilCriteria,
            ms if ms > 1 => Duration::For(ms_to_ticks(ms).max(1)),
            _ => Duration::Unlimited,
        };
        // A trigger that fires again and again with no time limit and no other end (Snake Bracelet's spawn on damage
        // taken) would stay active after its first start and never start again.
        let repeating = matches!(
            trigger,
            Trigger::AfterTakingDamage(_) | Trigger::AfterNumHits(_) | Trigger::AfterReceivedHits(_) | Trigger::AfterFriendlyHousingDied(_)
        );
        let open_ended =
            ["DeactivateAfterNumberOfHits", "DeactivateAfterNumReceivedHits", "DeactivateAfterHousingSpaceDeployed"].iter().all(|c| int(c) <= 0);
        let duration = if crate::rules::REPEATING_TRIGGER_WITHOUT_DURATION_IS_INSTANT
            && duration == Duration::Unlimited
            && repeating
            && open_ended
            && int("MaxActivations") != 1
        {
            Duration::Instant
        } else {
            duration
        };
        let chain = (int("ChainAttackDepth") > 0).then(|| Chain {
            depth: int("ChainAttackDepth"),
            factor: int("ChainAttackFactor").max(1) as usize,
            distance: hundredths(int("ChainAttackDistance")),
            reduction_pct: int("ChainAttackDamageReductionPercent"),
            delay: ms_to_ticks(int("ChainAttackDelay")),
            speed: 0,
        });
        let preferred = text("PreferedTargetBuildingClass");
        AbilitySpec {
            name: row.text("Name").unwrap_or("ability").to_string(),
            level: row.level(),
            trigger,
            input_on_death: flag("SimulatePlayerInputOnDeath"),
            max_activations: int("MaxActivations").max(0),
            cooldown: ms_to_ticks(int("ActivationCooldown")),
            pre_delay: ms_to_ticks(int("PreActivationDelayTime")),
            post_delay: ms_to_ticks(int("PreDeactivationDelayTime")),
            duration,
            end_after_hits: int("DeactivateAfterNumberOfHits"),
            end_after_received_hits: int("DeactivateAfterNumReceivedHits"),
            end_after_housing_deployed: int("DeactivateAfterHousingSpaceDeployed"),
            end_when_master_dies: flag("DeactivateAfterMasterDies"),
            end_on_death: flag("DeactivateOnDeath"),
            end_on_player_input: flag("DeactivateAfterPlayerInput"),
            end_when_any: flag("DeactivateWhenAnyCriteriaMet"),
            end_when_spawns_done: flag("DeactivateWhenAllSpawnsDone"),
            alone_radius: hundredths(int("ActiveWhileAloneRadius")),
            not_alone_radius: hundredths(int("DeactivateWhileNotAloneRadius")),
            dont_activate_when_dead: flag("DontActivateWhenDead"),
            priority: int("Priority"),
            placeholder: flag("IsPlaceholder"),
            stats: AbilityStats {
                damage_pct: int("BoostDamagePercentage"),
                attack_speed_pct: int("BoostAttackSpeedPercentage"),
                attack_ms: int("AttackSpeed"),
                attack_interval: if int("AttackSpeed") > 0 { ms_to_ticks(int("AttackSpeed")).max(1) } else { 0 },
                range: hundredths(int("AttackRange")),
                min_range: hundredths(int("MinAttackRange")),
                dps: int("DPS"),
                health_override: hp(int("HealthOverride")),
                speed_boost: int("SpeedBoost"),
                speed: speed(int("Speed")),
                shield_pct: int("ShieldProtectionPercent"),
                trap_shield_pct: int("TrapShieldProtectionPercent"),
                health_pct: int("PercentHealthIncrease"),
                growth_scale: int("GrowthScale"),
                jumper: flag("IsJumper"),
                invisible: flag("IsInvisible"),
                untargetable: flag("Untargetable"),
                immune_to_friendly_spells: flag("ImmuneToFriendlySpells"),
                disable_attacking: flag("DisableAttacking"),
                disable_retargeting: flag("DisableRetargeting"),
                disable_default_equipment: flag("DisableDefaultEquipment"),
                self_destruct: flag("SelfDestruct"),
                force_retarget: flag("ForceRetargetOnActivation"),
                preferred_class: preferred.clone(),
                secondary_class: text("SecondaryTargetBuildingClass"),
                prefer_heroes: flag("PreferHeroes"),
                fight_with_groups: row.get("FightWithGroups").and_then(|v| v.as_bool()),
                target_killed_cooldown: ms_to_ticks(int("TargetKilledCooldownTimer")),
                projectile: text("Projectile"),
                jump_height_pct: int("JumpHeightPercentage"),
                triggers_traps: row.get("TriggersTraps").and_then(|v| v.as_bool()),
            },
            hit: HitMods {
                damage: hp(int("Damage")),
                extra_flat: hp(int("ExtraDamageFlat")),
                extra_pct: int("ExtraDamagePercentageAgainstTarget"),
                extra_target: text("ExtraDamageTarget"),
                permil_hp: int("DamagePermilHp"),
                splash: hundredths(int("DamageRadius")),
                frost_pct: int("FrostOnHitPercent"),
                frost_time: ms_to_ticks(int("FrostOnHitTime")),
                stun_time: ms_to_ticks(int("StunOnHitTime")),
                self_damage: hp(int("SelfDamagePerHit")),
                chain,
                chain_multiple: flag("ChainAttackAllowMultipleChains"),
                chain_keep_first: flag("ChainAttackKeepOriginalDamageForInitialHit"),
                chain_frost_or_stun: flag("ChainAttackFrostOrStunEnabled"),
                poison: row
                    .text("PoisonOnHitSpell")
                    .map(|p| (p.to_string(), int("PoisonOnHitSpellLevel").max(1) as usize, ms_to_ticks(int("PoisonOnHitDuration")))),
                pushback: hundredths(int("Pushback")),
                stun_target_on_activate: ms_to_ticks(int("StunTargetOnActivateTime")),
                retarget_after_hit: flag("RetargetAfterHit"),
            },
            delivery: Delivery {
                projectile: row.text("ProjectileOnActivation").map(|p| ActivationProjectile {
                    name: p.to_string(),
                    count: int("ProjectileOnActivationCount").max(1),
                    different_targets: flag("ProjectileOnActivationDifferentTargets"),
                    copy_target: flag("ProjectileOnActivationCopyTarget"),
                    direction: int("ProjectileOnActivationDirection"),
                    bounces: int("ProjectileBounces"),
                    penetrating_radius: hundredths(int("PenetratingRadius")),
                    penetrating_extra_range: hundredths(int("PenetratingExtraRange")),
                    seeks: preferred.clone(),
                }),
                self_spell: named("SelfSpell", "SelfSpellLevel"),
                aura_spell: named("AuraSpell", "AuraSpellLevel"),
                cast_spell: named("CastSpell", "CastSpellLevel"),
                cast_target: text("CastSpellTarget"),
                spells_boosted_by_parent: flag("SpellsBoostedByParent"),
                penetrate: flag("ActAsPenetratingProjectile").then(|| Penetrate {
                    damage: hp(int("ActAsPenetratingDamage")),
                    radius: hundredths(int("ActAsPenetratingRadius")),
                    air: flag("ActAsPenetratingAirTargets"),
                    ground: flag("ActAsPenetratingGroundTargets"),
                }),
            },
            summon: row.text("SpawnedTroop").map(|t| AbilitySummon {
                troop: t.to_string(),
                count: int("TroopCount"),
                per_hit: int("SpawnnedTroopsPerHit"),
                per_damage: int("SpawnnedTroopsPerDamage"),
                gap: ms_to_ticks(int("SpawnDelayBetweenHitsMS")),
                pattern: text("SpawnPattern"),
                level: int("TroopLevel").max(0) as usize,
                copy_level: flag("CopySpawnnedTroopLevelFromAvatar"),
                remaining_on_death: flag("SpawnRemainingTroopsOnDeath"),
            }),
            movement: row.text("MovementOverrideTarget").map(|t| Movement {
                target: t.to_string(),
                distance: int("MovementOverrideDistance"),
                speed: speed(int("Speed")),
            }),
            heal: AbilityHeal {
                on_activation: hp(int("HealOnActivation")),
                regen: hp(int("Regeneration")),
                regen_every: ms_to_ticks(int("RegenerationTimeBetweenHitsMS")),
                on_reflect: int("HealOnReflect"),
            },
            reflect: flag("ReflectsDamage").then(|| Reflect {
                damage: int("ReflectedDamage"),
                cooldown: ms_to_ticks(int("ReflectCooldownMS")),
                range: hundredths(int("ReflectedRange")),
                behavior: text("ReflectBehavior"),
                projectile: text("ReflectProjectile"),
            }),
            recall: (int("RecallHousing") > 0).then(|| Recall {
                housing: int("RecallHousing"),
                radius: hundredths(int("RecallTroopsRadius")),
                heal_pct: int("RecallHealPercent"),
                speed_boost: int("RecallSpeedBoost"),
                speed_boost_time: ms_to_ticks(int("RecallSpeedBoostTimeMS")),
            }),
            given: row.text("GivenAbility").map(|g| GivenAbility {
                name: g.to_string(),
                level: level_of(&row, "GivenAbilityLevel"),
                to_master: flag("GiveAbilityToMaster"),
                to_spawned: flag("GiveAbilityToSpawnedTroop"),
                attach_to_master: flag("AttachToMaster"),
            }),
            extra: listed(&row, "ExtraAbilities", "ExtraAbilityLevels"),
            columns: Columns::of(&row),
        }
    }

    /// An ability that only carries a spell aura for as long as the unit lives (equipment whose MainAbilities names a
    /// spell; see rules::EQUIPMENT_SPELL_IS_PERMANENT_AURA).
    pub fn permanent_aura(spell: &str, level: usize) -> Self {
        let mut a = AbilitySpec::from_row(Row::of(&[serde_json::json!({ "Name": spell })]));
        a.delivery.aura_spell = Some((spell.to_string(), level));
        a.max_activations = 1;
        a
    }

    /// Whether the ability changes the unit's own stats or health (the status track's part).
    pub fn has_status(&self) -> bool {
        self.stats != AbilityStats::default() || self.heal != AbilityHeal::default()
    }

    /// Whether the ability changes attacks or fires something (the hits track's part).
    pub fn has_hits(&self) -> bool {
        let h = &self.hit;
        h.extra_flat != 0
            || h.extra_pct != 0
            || h.permil_hp != 0
            || h.splash != 0
            || h.frost_pct != 0
            || h.stun_time != 0
            || h.self_damage != 0
            || h.chain.is_some()
            || h.poison.is_some()
            || h.pushback != 0
            || (h.damage != 0 && self.delivery.projectile.is_none() && self.delivery.penetrate.is_none() && h.chain.is_none())
            || self.delivery.projectile.is_some()
            || self.delivery.penetrate.is_some()
            || self.movement.is_some()
            || self.reflect.is_some()
            || self.delivery.cast_spell.is_some()
    }

    /// Whether the ability acts directly on defenses (the strike track's part; spell pulses reach it separately).
    pub fn has_strike(&self) -> bool {
        self.hit.stun_target_on_activate > 0
    }

    /// Whether the ability puts units on the field or takes them off (the summons track's part).
    pub fn has_summons(&self) -> bool {
        self.summon.is_some() || self.recall.is_some() || self.given.as_ref().is_some_and(|g| g.to_spawned)
    }

    /// Whether the ability hands something to a pet's master (the pets track's part).
    pub fn has_master_effect(&self) -> bool {
        self.given.as_ref().is_some_and(|g| g.to_master || g.attach_to_master)
    }
}

/// One hero equipment piece at one level.
#[derive(Debug, Clone)]
pub struct EquipmentSpec {
    pub name: String,
    pub level: usize,
    /// Heroes that may carry it (AllowedCharacters).
    pub allowed: Vec<String>,
    pub deprecated: bool,
    pub rarity: Option<String>,
    /// Added to the hero: HitPoints in hundredths, DPS raw, AttackSpeedPercentage raw.
    pub hp: i64,
    pub dps: i64,
    pub attack_speed_pct: i64,
    /// HealOnActivation in hundredths, given when the hero's ability is used.
    pub heal_on_activation: i64,
    /// MainAbilities and ExtraAbilities with levels. A main name may be a spell (see rules::EQUIPMENT_SPELL_IS_PERMANENT_AURA).
    pub main: Vec<(String, usize)>,
    pub extra: Vec<(String, usize)>,
    pub columns: Columns,
}

impl EquipmentSpec {
    pub fn from_row(name: &str, row: Row<'_>) -> Self {
        EquipmentSpec {
            name: name.to_string(),
            level: row.level(),
            allowed: row
                .text("AllowedCharacters")
                .map(|a| a.split(';').map(str::trim).filter(|s| !s.is_empty()).map(str::to_string).collect())
                .unwrap_or_default(),
            deprecated: row.flag("Deprecated"),
            rarity: row.text("Rarity").map(str::to_string),
            hp: hp(row.int("HitPoints")),
            dps: row.int("DPS"),
            attack_speed_pct: row.int("AttackSpeedPercentage"),
            heal_on_activation: hp(row.int("HealOnActivation")),
            main: listed(&row, "MainAbilities", "MainAbilityLevels"),
            extra: listed(&row, "ExtraAbilities", "ExtraAbilityLevels"),
            columns: Columns::of(&row),
        }
    }

    pub fn allows(&self, hero: &str) -> bool {
        self.allowed.iter().any(|h| h == hero)
    }
}
