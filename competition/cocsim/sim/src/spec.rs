//! Combat stats built from table rows, already converted to simulator units.

use crate::ability::AbilitySpec;
use crate::data::{Columns, GameData, Row};
use crate::rules::{damage_per_hit, hp, hundredths, ms_to_ticks, speed};
use std::sync::Arc;

#[derive(Debug, Clone)]
pub struct Ramp {
    /// DPS for each stage of an Inferno-style beam.
    pub dps: [i64; 3],
    /// Ticks on one target before stages 2 and 3.
    pub switch: [i64; 2],
}

/// Chain lightning: after a hit, `factor` more troops within `distance` of the one hit take the damage reduced by
/// `reduction_pct` per hop, `delay` ticks later, for `depth` hops (ChainAttack* columns).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Chain {
    pub depth: i64,
    pub factor: usize,
    pub distance: i64,
    pub reduction_pct: i64,
    pub delay: i64,
    /// When positive, each hop travels at this speed (position units per second) instead of taking `delay`.
    pub speed: i64,
}

/// A shot that flies on past its target in a straight line and hits up to `hits` troops within `radius` of that line,
/// out to the weapon's range plus `extra_range` (PenetratingProjectile, the projectile's MaxHitObjects).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pierce {
    pub hits: usize,
    pub radius: i64,
    pub extra_range: i64,
}

/// Damage spread in a cone beyond the impact, away from the shooter (a projectile's HitSpell with a ConeAngle, the
/// Scattershot's): `damage` out to `min_radius`, falling linearly to `min_damage` at `radius`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cone {
    pub half_angle_cos: f64,
    pub radius: i64,
    pub min_radius: i64,
    pub damage: i64,
    pub min_damage: i64,
}

/// Troops of at most `housing_limit` housing within `radius` of an impact are knocked `distance` away from it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Push {
    pub distance: i64,
    pub housing_limit: i64,
    pub radius: i64,
}

/// An Air Sweeper's shockwave: a front `arc_length` wide and `thickness` deep travelling out at `speed` (position units
/// per second) to the weapon's range, pushing each troop it passes `push` further from the sweeper, once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sweep {
    pub push: i64,
    pub arc_length: i64,
    pub thickness: i64,
    pub speed: i64,
}

/// A lingering poison from a hit: damage per tick and a slow, for `duration` ticks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PoisonOnHit {
    pub per_tick: i64,
    pub speed_pct: i64,
    pub attack_speed_pct: i64,
    pub duration: i64,
    /// Percent of `per_tick` an attacking hero takes: the poison spell's HeroDamageMultiplier, 100 when empty
    /// (rules::DEFENSE_HERO_DAMAGE_MULTIPLIER).
    pub hero_pct: i64,
}

/// Pull of a Tornado spell, in hundredths of a tile per second, by force tier (see rules::tornado_tier).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tornado {
    pub ground: [i64; 5],
    pub air: [i64; 5],
    pub inner_radius: i64,
    pub inner_pct: i64,
    pub outer_pct: i64,
}

/// Which targets a spell leaves alone (the Immunity* columns).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Immunity {
    pub heroes: bool,
    pub guardians: bool,
    pub other_characters: bool,
    pub siege_machines: bool,
    pub storages: bool,
    pub town_hall_cc: bool,
    pub totems: bool,
    pub walls: bool,
    pub other_buildings: bool,
}

/// One kind of unit a spell puts on the field (SummonTroop): `units` in all, `first_group` of them at once, the rest
/// spread over `duration` ticks, at `level` (SpawnUpgradeLevel; 0 when the column is empty). A spell that summons
/// several kinds lists them ';'-separated, with the count columns in the same order (a Troop Launcher's spell).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpellSummon {
    pub troop: String,
    pub level: usize,
    pub units: i64,
    pub first_group: i64,
    pub duration: i64,
}

/// An area spell: `hits` pulses `interval` ticks apart over a circle, the first `first_hit` ticks after it is cast.
/// Defensive spells (Spell Tower, traps) damage and slow attacking troops and boost or hide buildings. Attacking spells
/// (the attacker's, and those abilities deliver) carry the other columns; the track files give them meaning.
/// Units: ticks for times, position units for radii, hundredths of a hit point for damage and health, raw table values
/// for percentages and permils.
#[derive(Debug, Clone)]
pub struct SpellSpec {
    pub name: String,
    pub level: usize,
    pub radius: i64,
    pub hits: i64,
    pub interval: i64,
    /// HitTimeMS in ticks: after the deploy time, the delay before the first pulse (rules::attack_spell_first_hit).
    pub first_hit: i64,
    /// Per pulse, hundredths of a hit point: Damage plus PoisonDPS over the interval. Negative heals (Healing).
    pub damage: i64,
    /// Per pulse, thousandths of the troop's maximum hit points (TroopDamagePermil).
    pub troop_permil: i64,
    /// Movement and attack speed change for troops inside, in percent (negative slows). SpeedBoost, AttackSpeedBoost.
    pub speed_pct: i64,
    pub attack_speed_pct: i64,
    /// Damage boost for buildings inside, in percent (a defensive Rage).
    pub building_boost_pct: i64,
    /// Ticks a slow or boost lasts after the pulse that gave it (BoostTimeMS, at least one interval).
    pub linger: i64,
    /// Ticks buildings inside stay untargetable after a pulse (InvisibilityTime).
    pub invisibility: i64,
    pub ground: bool,
    pub air: bool,
    pub tornado: Option<Tornado>,
    /// Spell housing space (HousingSpace), for the army's spell capacity.
    pub housing: i64,
    /// DeployTimeMS and ChargingTimeMS in ticks (see rules::attack_spell_first_hit).
    pub deploy_time: i64,
    pub charging_time: i64,
    /// Damage boost for attacking units inside, raw DamageBoostPercent.
    pub damage_boost_pct: i64,
    /// SpeedBoost2, raw (a second speed boost; which units it applies to is a hypothesis for the status track).
    pub speed_pct2: i64,
    /// Per pulse, thousandths of a building's maximum hit points (BuildingDamagePermil).
    pub building_permil: i64,
    /// FreezeTimeMS, FreezeOuterTimeMS in ticks; FreezePercent raw.
    pub freeze: i64,
    pub freeze_outer: i64,
    pub freeze_pct: i64,
    /// StunTimeMS in ticks.
    pub stun: i64,
    /// HeroDamageMultiplier, GuardianDamageMultiplier: percent of the effect heroes and guardians take (0: column empty).
    pub hero_damage_pct: i64,
    pub guardian_damage_pct: i64,
    /// PreferredTarget (a building class or name) and PreferredTargetDamageMod (a multiplier, at least 1).
    pub preferred_target: Option<String>,
    pub preferred_damage_mod: i64,
    pub immunity: Immunity,
    /// JumpBoostMS in ticks.
    pub jump: i64,
    /// Clone: housing space copied (DuplicateHousing) and the copies' life in ticks (DuplicateLifetime).
    pub duplicate_housing: i64,
    pub duplicate_lifetime: i64,
    /// Recall: housing space taken back (RecallHousing).
    pub recall_housing: i64,
    /// Revive: hit points a revived hero comes back with, percent (ResurrectHitpointPercentage).
    pub resurrect_hp_pct: i64,
    /// ShieldProtectionPercent and ShieldTime (ticks).
    pub shield_pct: i64,
    pub shield_time: i64,
    /// ExtraHealthPermil, ExtraHealthMin, ExtraHealthMax, raw (Life Gem).
    pub extra_health_permil: i64,
    pub extra_health_min: i64,
    pub extra_health_max: i64,
    /// ExecuteHealthPermil, raw.
    pub execute_health_permil: i64,
    /// ConeAngle in degrees (0: a circle), MinRadius (position units) and MinDamage (hundredths) of a falloff.
    pub cone_degrees: i64,
    pub min_radius: i64,
    pub min_damage: i64,
    pub destroy_walls: bool,
    /// DoesNotAffectOwner: an aura leaves the unit that carries it alone.
    pub not_owner: bool,
    /// GiveSpecialAbility at GivenSpecialAbilityLevel.
    pub give_ability: Option<(String, usize)>,
    /// SummonTroop, one entry per kind listed (empty: summons nothing).
    pub summon: Vec<SpellSummon>,
    /// RandomRadius in position units, and whether it only moves the graphics (RandomRadiusAffectsOnlyGfx).
    pub random_radius: i64,
    pub random_radius_gfx_only: bool,
    /// BoostDefenders: the effect also reaches defending units.
    pub boost_defenders: bool,
    /// PoisonIncreaseSlowly.
    pub poison_ramp: bool,
    /// Revive's TargetingRadius (position units) and TargetedProjectile.
    pub targeting_radius: i64,
    pub targeted_projectile: Option<String>,
    /// ChainSpell at ChainSpellLevel (Totem's summon).
    pub chain_spell: Option<(String, usize)>,
    /// Overgrowth: the Overgrowth flag, NumTombStones and TombStone.
    pub overgrowth: bool,
    pub tombstones: i64,
    pub tombstone: Option<String>,
    /// ImmortalTime in ticks.
    pub immortal_time: i64,
    /// Every column of the row, for anything without a typed field.
    pub columns: Columns,
}

impl SpellSpec {
    pub fn from_row(row: Row<'_>) -> Self {
        let interval_ms = row.int("TimeBetweenHitsMS").max(super::rules::TICK_MS);
        let interval = ms_to_ticks(interval_ms).max(1);
        let force = |prefix: &str| -> [i64; 5] { std::array::from_fn(|k| row.int(&format!("{prefix}{}", k + 1))) };
        let poison = row.int("PoisonDPS");
        let text = |c: &str| row.text(c).map(str::to_string);
        let named = |name: &str, level: &str| row.text(name).map(|n| (n.to_string(), row.int(level).max(1) as usize));
        SpellSpec {
            name: row.text("Name").unwrap_or("spell").to_string(),
            level: row.level(),
            radius: hundredths(row.int("Radius")),
            hits: row.int("NumberOfHits").max(1),
            interval,
            first_hit: ms_to_ticks(row.int("HitTimeMS")),
            damage: hp(row.int("Damage")) + damage_per_hit(poison, interval_ms),
            troop_permil: row.int("TroopDamagePermil"),
            speed_pct: row.int("SpeedBoost"),
            attack_speed_pct: row.int("AttackSpeedBoost"),
            building_boost_pct: row.int("BuildingDamageBoostPercent"),
            linger: ms_to_ticks(row.int("BoostTimeMS")).max(interval),
            invisibility: ms_to_ticks(row.int("InvisibilityTime")),
            ground: true,
            // Poison reaches flyers only with PoisonAffectAir; an Earthquake is "TARGET_TYPE_GROUND" only.
            air: if poison > 0 { row.flag("PoisonAffectAir") } else { !row.text("TargetInfoString").is_some_and(|t| t.ends_with("_GROUND")) },
            tornado: (row.int("TornadoForce1") > 0).then(|| Tornado {
                ground: force("TornadoForce"),
                air: force("TornadoForceAir"),
                inner_radius: hundredths(row.int("TornadoInnerRadius")),
                inner_pct: row.int("TornadoInnerForcePercent"),
                outer_pct: row.int("TornadoOuterForcePercent"),
            }),
            housing: row.int("HousingSpace"),
            deploy_time: ms_to_ticks(row.int("DeployTimeMS")),
            charging_time: ms_to_ticks(row.int("ChargingTimeMS")),
            damage_boost_pct: row.int("DamageBoostPercent"),
            speed_pct2: row.int("SpeedBoost2"),
            building_permil: row.int("BuildingDamagePermil"),
            freeze: ms_to_ticks(row.int("FreezeTimeMS")),
            freeze_outer: ms_to_ticks(row.int("FreezeOuterTimeMS")),
            freeze_pct: row.int("FreezePercent"),
            stun: ms_to_ticks(row.int("StunTimeMS")),
            hero_damage_pct: row.int("HeroDamageMultiplier"),
            guardian_damage_pct: row.int("GuardianDamageMultiplier"),
            preferred_target: text("PreferredTarget"),
            preferred_damage_mod: row.int("PreferredTargetDamageMod").max(1),
            immunity: Immunity {
                heroes: row.flag("ImmunityHeroes"),
                guardians: row.flag("ImmunityGuardians"),
                other_characters: row.flag("ImmunityOtherCharacters"),
                siege_machines: row.flag("ImmunitySiegeMachines"),
                storages: row.flag("ImmunityStorages"),
                town_hall_cc: row.flag("ImmunityTH_CC"),
                totems: row.flag("ImmunityTotems"),
                walls: row.flag("ImmunityWalls"),
                other_buildings: row.flag("ImmunityOtherBuildings"),
            },
            jump: ms_to_ticks(row.int("JumpBoostMS")),
            duplicate_housing: row.int("DuplicateHousing"),
            duplicate_lifetime: ms_to_ticks(row.int("DuplicateLifetime")),
            recall_housing: row.int("RecallHousing"),
            resurrect_hp_pct: row.int("ResurrectHitpointPercentage"),
            shield_pct: row.int("ShieldProtectionPercent"),
            shield_time: ms_to_ticks(row.int("ShieldTime")),
            extra_health_permil: row.int("ExtraHealthPermil"),
            extra_health_min: row.int("ExtraHealthMin"),
            extra_health_max: row.int("ExtraHealthMax"),
            execute_health_permil: row.int("ExecuteHealthPermil"),
            cone_degrees: row.int("ConeAngle"),
            min_radius: hundredths(row.int("MinRadius")),
            min_damage: hp(row.int("MinDamage")),
            destroy_walls: row.flag("DestroyWalls"),
            not_owner: row.flag("DoesNotAffectOwner"),
            give_ability: named("GiveSpecialAbility", "GivenSpecialAbilityLevel"),
            summon: {
                let at = |column: &str, k: usize| int_list(&row, column).get(k).copied().unwrap_or(0);
                let troops = row.text("SummonTroop").into_iter().flat_map(|t| t.split(';')).map(str::trim).filter(|t| !t.is_empty());
                troops
                    .enumerate()
                    .map(|(k, t)| SpellSummon {
                        troop: t.to_string(),
                        level: at("SpawnUpgradeLevel", k).max(0) as usize,
                        units: at("UnitsToSpawn", k),
                        first_group: at("SpawnFirstGroupSize", k),
                        duration: ms_to_ticks(at("SpawnDuration", k)),
                    })
                    .collect()
            },
            random_radius: hundredths(row.int("RandomRadius")),
            random_radius_gfx_only: row.flag("RandomRadiusAffectsOnlyGfx"),
            boost_defenders: row.flag("BoostDefenders"),
            poison_ramp: row.flag("PoisonIncreaseSlowly"),
            targeting_radius: hundredths(row.int("TargetingRadius")),
            targeted_projectile: text("TargetedProjectile"),
            chain_spell: named("ChainSpell", "ChainSpellLevel"),
            overgrowth: row.flag("Overgrowth"),
            tombstones: row.int("NumTombStones"),
            tombstone: text("TombStone"),
            immortal_time: ms_to_ticks(row.int("ImmortalTime")),
            columns: Columns::of(&row),
        }
    }

    /// Whether a pulse can touch buildings or walls: damage (Damage, BuildingDamagePermil), freeze, stun, Overgrowth.
    pub fn hits_buildings(&self) -> bool {
        self.damage > 0 || self.building_permil > 0 || self.freeze > 0 || self.stun > 0 || self.overgrowth || self.destroy_walls
    }

    /// Whether a pulse can touch defending units: damage, poison, freeze, stun, a troop permil.
    pub fn hits_defenders(&self) -> bool {
        self.damage > 0 || self.troop_permil > 0 || self.freeze > 0 || self.stun > 0 || self.speed_pct < 0 || self.attack_speed_pct < 0
    }

    /// Whether a pulse changes attacking units: boosts, heals, shields, invisibility, jumping, extra health.
    pub fn helps_attackers(&self) -> bool {
        self.damage < 0
            || self.damage_boost_pct > 0
            || self.speed_pct > 0
            || self.speed_pct2 > 0
            || self.attack_speed_pct > 0
            || self.shield_pct > 0
            || self.invisibility > 0
            || self.jump > 0
            || self.extra_health_permil > 0
            || self.execute_health_permil != 0
            || self.give_ability.is_some()
    }

    /// Whether a pulse puts units on the field or takes them off: summons, Clone, Recall, Revive, chained spells.
    pub fn moves_units(&self) -> bool {
        !self.summon.is_empty() || self.duplicate_housing > 0 || self.recall_housing > 0 || self.resurrect_hp_pct > 0 || self.chain_spell.is_some()
    }

    /// Whether everything it does is something a defensive area does (Battle::pulse_areas): damage, slows, Tornado
    /// pull, freeze, Rage on defenses and defending units, invisibility of defenses. Healing, shields, jumping,
    /// summons and given abilities are not.
    pub fn defending_side_casts(&self) -> bool {
        !self.moves_units()
            && self.damage >= 0
            && self.shield_pct == 0
            && self.jump == 0
            && self.give_ability.is_none()
            && self.extra_health_permil == 0
    }
}

/// A column that holds a number or a ';'-separated list of numbers ("1;2;4"), as a list (empty when missing).
pub fn int_list(row: &Row<'_>, column: &str) -> Vec<i64> {
    match row.get(column) {
        Some(v) if v.is_i64() => vec![v.as_i64().unwrap_or(0)],
        Some(v) => v.as_str().map(|s| s.split(';').map(|x| x.trim().parse().unwrap_or(0)).collect()).unwrap_or_default(),
        None => Vec::new(),
    }
}

/// Damage dealt around a building `delay` ticks after it is destroyed (DieDamage*, the Bomb Tower's).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeathBlast {
    pub damage: i64,
    pub delay: i64,
    pub radius: i64,
    pub ground: bool,
    pub air: bool,
}

#[derive(Debug, Clone)]
pub struct Weapon {
    pub range: i64,
    pub min_range: i64,
    pub interval_ms: i64,
    pub interval: i64,
    /// Shots per attack (BurstCount, at least 1), BurstDelay ticks apart; `damage` is per shot.
    pub burst: i64,
    pub burst_delay: i64,
    /// Ticks from an attack's last shot to the next attack's first.
    pub reload: i64,
    pub damage: i64,
    pub splash: i64,
    pub ground: bool,
    pub air: bool,
    /// Projectile speed in position units per second; 0 means the hit lands on the firing tick.
    pub projectile_speed: i64,
    pub fixed_travel: i64,
    /// Homing shots hit their target wherever it is; others land where the target stood when fired.
    pub tracks: bool,
    pub targets: usize,
    /// Picks a random troop in range instead of the nearest (RandomizeTarget).
    pub random_target: bool,
    /// Ticks from acquiring a target while idle to the first shot (see rules::windup).
    pub windup: i64,
    /// Ticks the next shot waits after any change of target (NewTargetAttackDelay, AlternatePickNewTargetDelay).
    pub retarget_delay: i64,
    pub pierce: Option<Pierce>,
    pub cone: Option<Cone>,
    pub sweep: Option<Sweep>,
    /// Poison left on the troop each shot hits.
    pub poison: Option<PoisonOnHit>,
    /// An area spell the projectile casts where it lands (a Spell Tower's), or at the building with `self_centered`.
    pub spell: Option<Arc<SpellSpec>>,
    pub self_centered: bool,
    /// Casts its spell at the building when the building is destroyed (AttackCenterOnDeath).
    pub cast_on_death: bool,
    /// Targets only troops within this many degrees of the building's facing (TargetingConeAngle); 0 for all round.
    pub cone_degrees: i64,
    pub push: Option<Push>,
    /// With fewer troops in range than `targets`, the spare shots go to the same troops again (MultiHitsTarget).
    pub repeat_targets: bool,
    /// Extra damage per hit, in thousandths of the target's maximum hit points (DamagePermilHp).
    pub permil_hp: i64,
    pub chain: Option<Chain>,
    pub ramp: Option<Ramp>,
    /// TargetGroups: picks the troop with the most EnemyGroupWeight around it within this distance (TargetGroupsRadius,
    /// position units; 0 without TargetGroups). See rules::TARGET_GROUPS_BY_ENEMY_GROUP_WEIGHT.
    pub group_radius: i64,
    /// PreferHeroes: an attacking hero in range is taken before any other troop (rules::PREFER_HEROES_SWITCHES_TARGET).
    pub prefer_heroes: bool,
    /// Percent of its damage an attacking hero takes (HeroDamageMultiplier; 100 when empty).
    pub hero_pct: i64,
}

impl Weapon {
    /// The attack a row describes (a building's, or a weapons-table entry's); None if it has no attack.
    pub fn from_row(data: &GameData, row: Row<'_>, alt: bool) -> Option<Self> {
        Self::build(data, row, alt, 0)
    }

    /// A character's attack on other characters, reaching at least rules::MELEE_REACH. Like a troop's, it hits
    /// ground units when the row names neither GroundTargets nor AirTargets.
    pub fn for_character(data: &GameData, row: Row<'_>) -> Option<Self> {
        Self::build(data, row, false, super::rules::MELEE_REACH).map(|w| Weapon { ground: w.ground || !w.air, ..w })
    }

    fn build(data: &GameData, row: Row<'_>, alt: bool, min_range: i64) -> Option<Self> {
        // In the alternate mode an Alt* column, when the building has one, replaces the base column.
        let pick = |c: &str| -> String {
            let a = format!("Alt{c}");
            if alt && row.get(&a).is_some() {
                a
            } else {
                c.to_string()
            }
        };
        let col = |c: &str| row.int(&pick(c));
        let flag = |c: &str| row.flag(&pick(c));
        let dps = col("DPS");
        // Some defenses (Multi Archer Tower, Revenge Tower) give damage per hit instead of DPS.
        let per_hit = col("Damage");
        let range = col("AttackRange").max(min_range);
        let push_strength = col("ShockwavePushStrength");
        ((dps > 0 || per_hit > 0 || push_strength > 0) && range > 0).then(|| {
            let interval_ms = col("AttackSpeed").max(super::rules::TICK_MS);
            // Some list a variant per target type ("Card;BigCard"); the first is the usual one.
            let projectile = row.text(&pick("Projectile")).and_then(|p| p.split(';').next());
            let proj = projectile.and_then(|p| data.projectile(p));
            let ramp = (!alt && row.flag("IncreasingDamage")).then(|| Ramp {
                dps: [dps, row.int("DPSLv2"), row.int("DPSLv3")],
                switch: [ms_to_ticks(row.int("Lv2SwitchTime")), ms_to_ticks(row.int("Lv3SwitchTime"))],
            });
            let multi = flag("MultiTargets");
            let interval = ms_to_ticks(interval_ms).max(1);
            let burst = col("BurstCount").max(1);
            let burst_delay = ms_to_ticks(col("BurstDelay"));
            let proj_int = |c: &str| proj.map_or(0, |p| p.int(c));
            let bounces = row.int("ProjectileBounces");
            let splash = hundredths(col("DamageRadius"));
            let spell_level = match row.int("HitSpellLevelOverride") {
                0 => proj.map_or(1, |p| p.int("HitSpellLevel")),
                l => l,
            };
            let hit_spell = proj.and_then(|p| data.spell(p.text("HitSpell")?, spell_level.max(1) as usize));
            let spell = hit_spell.filter(|s| s.int("ConeAngle") == 0).map(|s| Arc::new(SpellSpec::from_row(s)));
            let cone = hit_spell.and_then(|s| {
                (s.int("ConeAngle") > 0).then(|| Cone {
                    half_angle_cos: (s.int("ConeAngle") as f64 / 2.0).to_radians().cos(),
                    radius: hundredths(s.int("Radius")),
                    min_radius: hundredths(s.int("MinRadius")),
                    damage: hp(s.int("Damage")),
                    min_damage: hp(s.int("MinDamage")),
                })
            });
            Weapon {
                range: hundredths(range),
                min_range: hundredths(col("MinAttackRange")),
                interval_ms,
                interval,
                burst,
                burst_delay,
                reload: if super::rules::BURST_RELOAD_AFTER_LAST_SHOT { interval } else { (interval - (burst - 1) * burst_delay).max(1) },
                // A weapon whose projectile delivers an area spell with the placeholder DPS 1 (a Spell Tower's) does
                // its work through it; one with a Damage of its own (the Eagle Artillery's DPS 0, Damage 50) deals
                // that too where the shell lands (rules::SHELL_DAMAGE_WITH_HIT_SPELL).
                damage: if spell.is_some() && dps == 1 {
                    0
                } else if dps > 0 {
                    damage_per_hit(dps, interval_ms) / burst
                } else {
                    hp(per_hit)
                },
                splash,
                ground: flag("GroundTargets"),
                air: flag("AirTargets"),
                projectile_speed: proj.map_or(0, |p| speed(p.int("Speed"))),
                fixed_travel: proj.map_or(0, |p| ms_to_ticks(p.int("FixedTravelTime"))),
                tracks: proj.is_none_or(|p| !p.flag("DontTrackTarget")),
                targets: if multi { col("NumMultiTargets").max(1) as usize } else { 1 },
                random_target: row.flag("RandomizeTarget"),
                windup: super::rules::windup(col("AttackSpeed"), col("CoolDownOverride"), interval),
                retarget_delay: ms_to_ticks(col("NewTargetAttackDelay").max(if alt { row.int("AlternatePickNewTargetDelay") } else { 0 })),
                pierce: flag("PenetratingProjectile").then(|| Pierce {
                    // A projectile row's MaxHitObjects 0 (the Logger's log, the Super Archer's arrow) sets no limit.
                    hits: match proj.map(|p| p.int("MaxHitObjects")) {
                        Some(0) if super::rules::PIERCE_MAX_HIT_OBJECTS_ZERO_IS_UNLIMITED => usize::MAX,
                        n => n.unwrap_or(0).max(1) as usize,
                    },
                    radius: hundredths(row.int("PenetratingRadius")),
                    extra_range: hundredths(row.int("PenetratingExtraRange")),
                }),
                cone,
                sweep: (push_strength > 0).then(|| Sweep {
                    push: hundredths(push_strength),
                    arc_length: hundredths(col("ShockwaveArcLength")),
                    thickness: hundredths(col("ShockwaveExpandRadius")),
                    speed: speed(proj_int("Speed")),
                }),
                cone_degrees: col("TargetingConeAngle"),
                poison: row.text("PoisonOnHitSpell").and_then(|n| data.spell(n, row.int("PoisonOnHitSpellLevel").max(1) as usize)).map(|p| {
                    PoisonOnHit {
                        per_tick: damage_per_hit(p.int("PoisonDPS"), super::rules::TICK_MS),
                        speed_pct: p.int("SpeedBoost"),
                        attack_speed_pct: p.int("AttackSpeedBoost"),
                        duration: ms_to_ticks(row.int("PoisonOnHitDuration")),
                        hero_pct: match p.int("HeroDamageMultiplier") {
                            0 => 100,
                            v => v,
                        },
                    }
                }),
                spell,
                self_centered: row.flag("SelfAsAoeCenter"),
                cast_on_death: row.flag("AttackCenterOnDeath"),
                push: (col("Pushback") > 0).then(|| Push {
                    distance: hundredths(col("Pushback")),
                    housing_limit: match col("PushbackHousingLimit") {
                        0 if super::rules::PUSHBACK_WITHOUT_LIMIT_PUSHES_ALL => i64::MAX,
                        n => n,
                    },
                    radius: splash,
                }),
                repeat_targets: flag("MultiHitsTarget"),
                permil_hp: col("DamagePermilHp"),
                chain: (row.int("ChainAttackDepth") > 0)
                    .then(|| Chain {
                        depth: row.int("ChainAttackDepth"),
                        factor: row.int("ChainAttackFactor").max(1) as usize,
                        distance: hundredths(row.int("ChainAttackDistance")),
                        reduction_pct: row.int("ChainAttackDamageReductionPercent"),
                        delay: ms_to_ticks(row.int("ChainAttackDelay")),
                        speed: 0,
                    })
                    .or_else(|| {
                        (bounces > 0).then(|| Chain {
                            depth: bounces,
                            factor: 1,
                            distance: hundredths(proj_int("MaxBounceDistance")),
                            reduction_pct: proj_int("BounceDamageReductionPercent"),
                            delay: 0,
                            speed: speed(proj_int("Speed")),
                        })
                    }),
                ramp,
                group_radius: if row.flag("TargetGroups") { hundredths(row.int("TargetGroupsRadius")) } else { 0 },
                prefer_heroes: row.flag("PreferHeroes"),
                hero_pct: match row.int("HeroDamageMultiplier") {
                    0 => 100,
                    v => v,
                },
            }
        })
    }
}

#[derive(Debug, Clone)]
pub struct BuildingSpec {
    pub name: String,
    pub level: usize,
    pub class: String,
    pub secondary_class: Option<String>,
    /// Ancestors of `class` and `secondary_class` through building_classes ParentClass.
    pub parent_classes: Vec<String>,
    /// Footprint side in tiles.
    pub size: i64,
    /// Side of the solid base inside the footprint, in tiles.
    pub solid: i64,
    pub hp: i64,
    pub hidden: bool,
    pub trigger_radius: i64,
    pub weapon: Option<Weapon>,
    /// Attacks that change with destruction (Revenge Tower): from this much (rules::revenge_tier_count) on, this weapon
    /// (None: holds fire).
    pub tiers: Vec<(u32, Option<Weapon>)>,
    /// Attacks that change with battle time (an ExtraAbility with ActiveAfterBattleBegin: the Inferno Candle's fewer
    /// targets): from this tick on, this weapon. They win over `weapon` and `tiers` once due.
    pub time_tiers: Vec<(i64, Weapon)>,
    /// WakeUpSpace: it does nothing until this much housing of attacking units has come onto the field
    /// (rules::WAKE_UP_SPACE_BY_HOUSING_COST), then WakeUpSpeed (`wake_delay`, ticks) more. 0: always awake.
    pub wake_space: i64,
    pub wake_delay: i64,
    /// TargetingImmunityTotems: never targets a Totem (IsTotem).
    pub ignores_totems: bool,
    /// ActivatedCombatAddBuildingClass of a building whose combat this model activates (one with a weapon and a
    /// WakeUpSpace: the Builder's Hut): troops count it as that class too once it is awake
    /// (rules::ACTIVATED_COMBAT_CLASS_ON_WAKE).
    pub combat_class: Option<String>,
    pub death_blast: Option<DeathBlast>,
    /// Behaviour the table gives this building that the simulator leaves out, for the battle's warnings.
    pub gaps: Vec<&'static str>,
    /// Holds resources: MaxStoredGold, MaxStoredElixir or MaxStoredDarkElixir above 0 (storages, the Town Hall).
    pub stores_resources: bool,
    /// The Bunker column (the Clan Castle).
    pub bunker: bool,
}

/// The BuildingClass of wall pieces.
pub const WALL_CLASS: &str = "Wall";

impl BuildingSpec {
    pub fn is_wall(&self) -> bool {
        self.class == WALL_CLASS
    }

    /// Whether a troop's DamageReductionToStorages applies to it (rules::STORAGE_REDUCTION_SPARES_TOWN_HALL).
    pub fn is_storage(&self) -> bool {
        self.stores_resources && !(super::rules::STORAGE_REDUCTION_SPARES_TOWN_HALL && (self.class == "Town Hall" || self.bunker))
    }

    /// Whether it counts as `class`: its BuildingClass, its SecondaryTargetingClass, or a ParentClass of either.
    pub fn has_class(&self, class: &str) -> bool {
        self.class == class || self.secondary_class.as_deref() == Some(class) || self.parent_classes.iter().any(|c| c == class)
    }

    /// The attack in use at a destruction (rules::revenge_tier_count) and battle tick.
    pub fn weapon_at(&self, destruction: u32, tick: i64) -> Option<&Weapon> {
        if let Some((_, w)) = self.time_tiers.iter().rev().find(|(from, _)| *from <= tick) {
            return Some(w);
        }
        match self.tiers.iter().rev().find(|(from, _)| *from <= destruction) {
            Some((_, w)) => w.as_ref(),
            None if self.tiers.is_empty() => self.weapon.as_ref(),
            None => None,
        }
    }

    /// `alt` selects the building's alternate attack mode (Alt* columns), e.g. a multi-target Inferno Tower.
    /// `weapon_row`, when given, is the building's weapon from the weapons table (a Spell Tower's, by its mode).
    pub fn from_row(data: &GameData, name: &str, row: Row<'_>, alt: bool, weapon_row: Option<Row<'_>>) -> Self {
        let size = row.int("Width").max(1);
        let range = row.int("AttackRange");
        let weapon = match weapon_row {
            Some(w) => Weapon::from_row(data, w, false),
            None => Weapon::from_row(data, row, alt),
        };
        let class = row.text("BuildingClass").unwrap_or("Other");
        let mut gaps = Vec::new();
        // Abilities that switch the attack by destruction (ActiveAfterNumBuildingsDestroyed) become tiers.
        let mut tiers = Vec::new();
        let names: Vec<&str> = row.text("SpecialAbilities").map(|t| t.split(';').collect()).unwrap_or_default();
        let levels: Vec<usize> =
            row.text("SpecialAbilitiesLevel").map(|t| t.split(';').filter_map(|l| l.trim().parse().ok()).collect()).unwrap_or_default();
        let mut all_tiers = !names.is_empty();
        for (k, ability) in names.iter().enumerate() {
            let Some(a) = data.special_ability(ability.trim(), levels.get(k).copied()) else {
                all_tiers = false;
                continue;
            };
            if !(a.flag("DisableAttacking")
                || a.get("ActiveAfterNumBuildingsDestroyed").is_some()
                || a.get("DeactivateAfterNumBuildingsDestroyed").is_some())
            {
                all_tiers = false;
                continue;
            }
            let from = a.int("ActiveAfterNumBuildingsDestroyed") as u32;
            let tier = if a.flag("DisableAttacking") {
                None
            } else {
                let mut merged = row.columns();
                for (key, v) in a.columns() {
                    if !matches!(key.as_str(), "Name" | "Level") {
                        merged.insert(key, v);
                    }
                }
                let merged = [serde_json::Value::Object(merged)];
                Weapon::from_row(data, Row::of(&merged), false)
            };
            tiers.push((from, tier));
        }
        tiers.sort_by_key(|t| t.0);
        // ExtraAbilities that each start ActiveAfterBattleBegin ms into the battle (the Inferno Candle's effect module:
        // 6 targets, then 4 after 78 s, then 3 after 132 s) become time tiers, each the row with its columns laid over.
        let extra: Vec<&str> =
            row.text("ExtraAbilities").map(|t| t.split(';').map(str::trim).filter(|n| !n.is_empty()).collect()).unwrap_or_default();
        let extra_levels: Vec<usize> =
            row.text("ExtraAbilityLevels").map(|t| t.split(';').filter_map(|l| l.trim().parse().ok()).collect()).unwrap_or_default();
        let mut time_tiers = Vec::new();
        for (k, ability) in extra.iter().enumerate() {
            let Some(a) = data.special_ability(ability, extra_levels.get(k).copied()).filter(|a| a.int("ActiveAfterBattleBegin") > 0) else { break };
            let mut merged = row.columns();
            for (key, v) in a.columns() {
                if !matches!(key.as_str(), "Name" | "Level") {
                    merged.insert(key, v);
                }
            }
            let merged = [serde_json::Value::Object(merged)];
            match Weapon::from_row(data, Row::of(&merged), alt) {
                Some(w) => time_tiers.push((ms_to_ticks(a.int("ActiveAfterBattleBegin")), w)),
                None => break,
            }
        }
        let timed = !extra.is_empty() && time_tiers.len() == extra.len();
        if !timed {
            time_tiers.clear();
        }
        time_tiers.sort_by_key(|t| t.0);
        if class == "Defense" && range > 0 && weapon.is_none() {
            gaps.push("attack");
        }
        if !names.is_empty() && !all_tiers {
            gaps.push("special abilities");
        }
        for (column, gap) in [("Weapon", "weapon"), ("SeasonalDefense", "crafted defenses"), ("ExtraAbilities", "extra abilities")] {
            if column == "ExtraAbilities" && timed {
                continue;
            }
            if row.get(column).is_some_and(|v| v.as_bool() != Some(false) && v.as_i64() != Some(0)) {
                gaps.push(gap);
            }
        }
        let secondary_class = row.text("SecondaryTargetingClass").map(str::to_string);
        let mut parent_classes: Vec<String> = Vec::new();
        for start in std::iter::once(class).chain(secondary_class.as_deref()) {
            let mut c = start;
            // A bounded walk, in case the table ever loops.
            for _ in 0..8 {
                let Some(p) = data.class_parent(c) else { break };
                if p != class && secondary_class.as_deref() != Some(p) && !parent_classes.iter().any(|x| x == p) {
                    parent_classes.push(p.to_string());
                }
                c = p;
            }
        }
        BuildingSpec {
            name: name.to_string(),
            level: row.level(),
            class: class.to_string(),
            secondary_class,
            parent_classes,
            size,
            solid: match row.int("BuildingW") {
                0 => size,
                w => w.min(size),
            },
            hp: hp(row.int("Hitpoints")),
            hidden: row.flag("Hidden"),
            trigger_radius: hundredths(row.int("TriggerRadius")),
            death_blast: (row.int("DieDamage") > 0).then(|| DeathBlast {
                damage: hp(row.int("DieDamage")),
                delay: ms_to_ticks(row.int("DieDamageDelay")),
                radius: hundredths(row.int("DieDamageRadius")),
                ground: weapon.as_ref().is_none_or(|w| w.ground),
                air: weapon.as_ref().is_some_and(|w| w.air),
            }),
            time_tiers,
            wake_space: if weapon.is_some() { row.int("WakeUpSpace") } else { 0 },
            wake_delay: ms_to_ticks(row.int("WakeUpSpeed")),
            ignores_totems: row.flag("TargetingImmunityTotems"),
            combat_class: row
                .text("ActivatedCombatAddBuildingClass")
                .filter(|_| weapon.is_some() && row.int("WakeUpSpace") > 0 && super::rules::ACTIVATED_COMBAT_CLASS_ON_WAKE)
                .map(str::to_string),
            weapon,
            tiers,
            gaps,
            stores_resources: ["MaxStoredGold", "MaxStoredElixir", "MaxStoredDarkElixir"].iter().any(|c| row.int(c) > 0),
            bunker: row.flag("Bunker"),
        }
    }
}

/// Columns of an attacking unit's row that change what it does but that the battle does not model: a Meteormite
/// merging back into a Meteor Golem (MergeToCharacter) and the Inferno Dragon's pause after a kill
/// (TargetKilledCooldownTimer on a troop row). RecallWithMaster is modelled (rules::RECALL_TAKES_HEROES_AND_PETS), as
/// are EvolveToCharacter (rules::EVOLVE_AFTER_EVOLVE_TIME) and a troop row's AuraSpell (a hero row's is only its range
/// ring, rules::HERO_ROW_AURA_IS_VISUAL).
pub const UNMODELLED_TROOP_COLUMNS: [&str; 2] = ["MergeToCharacter", "TargetKilledCooldownTimer"];

/// How a unit's own Projectile travels (TroopSpec::travel): at `speed` position units a second, or in `fixed` ticks
/// (FixedTravelTime); `tracks` unless DontTrackTarget.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Travel {
    pub speed: i64,
    pub fixed: i64,
    pub tracks: bool,
}

impl Travel {
    /// From a projectile row; None when it neither has a Speed nor a FixedTravelTime.
    pub fn of(row: &Row<'_>) -> Option<Self> {
        let t = Travel { speed: speed(row.int("Speed")), fixed: ms_to_ticks(row.int("FixedTravelTime")), tracks: !row.flag("DontTrackTarget") };
        (t.speed > 0 || t.fixed > 0).then_some(t)
    }

    /// Ticks to cover `distance` position units.
    pub fn ticks(&self, distance: i64) -> i64 {
        if self.fixed > 0 {
            self.fixed
        } else {
            super::rules::travel_ticks(distance, self.speed.max(1))
        }
    }
}

/// A troop's damage ramp (IncreasingDamage: the Inferno Dragon, the Super Miner): the damage of one hit (hundredths)
/// in each stage, DPS, DPSLv2 and DPSLv3 over AttackSpeed, and the ticks on one target (Lv2SwitchTime,
/// Lv3SwitchTime) before stages 2 and 3.
#[derive(Debug, Clone)]
pub struct HitRamp {
    pub damage: [i64; 3],
    pub switch: [i64; 2],
}

#[derive(Debug, Clone)]
pub struct TroopSpec {
    pub name: String,
    pub level: usize,
    pub hp: i64,
    pub housing: i64,
    /// Position units per second.
    pub speed: i64,
    pub range: i64,
    pub interval: i64,
    pub first_hit_delay: i64,
    pub damage: i64,
    pub splash: i64,
    pub splash_on_self: bool,
    pub flying: bool,
    /// Jumps walls (IsJumper): walls neither block nor slow it.
    pub ignores_walls: bool,
    /// Travels underground (IsUnderground): moves straight to its target.
    pub underground: bool,
    pub triggers_traps: bool,
    pub preferred_class: Option<String>,
    pub preferred_damage_mod: i64,
    /// DamageMultiplierTarget (a building class) and DamageMultiplierPercent: hits on that class deal that percent
    /// (rules::UNIT_DAMAGE_MULTIPLIER_VS_CLASS).
    pub class_damage: Option<(String, i64)>,
    /// Which defending units it can hit (a troop with neither flag hits ground).
    pub air_targets: bool,
    pub ground_targets: bool,
    /// Fights defending units near it: troops without a favourite target, and heroes (ForceRetaliation).
    pub retaliates: bool,
    /// Attacks before the troop is spent (Wall Breaker: 1); 0 means unlimited.
    pub attack_count: i64,
    pub die_damage: i64,
    pub die_radius: i64,
    pub die_delay: i64,
    /// Built in the Siege Workshop (ProductionBuilding).
    pub siege: bool,
    /// Needs a super troop licence (EnabledBySuperLicence).
    pub super_troop: bool,
    /// DoesNotOpenCC: coming near the defending Clan Castle does not let its troops out (rules::DOES_NOT_OPEN_CC_WAKES_GUARDIANS).
    pub does_not_open_cc: bool,
    /// Percent of its damage that reaches a storage (BuildingSpec::is_storage): 100 - DamageReductionToStorages.
    pub storage_damage_pct: i64,
    /// Puts BunkerTroops down over time (Siege Barracks, the Furnace), whatever kind of unit it is.
    pub bunker: bool,
    /// Leaves units behind when it dies or over time (SecondaryTroop, BunkerTroops), or becomes another
    /// (EvolveToCharacter), so it is never harmless.
    pub leaves_units: bool,
    /// PreferedTargetBuilding: the building (by name) it goes for while any stands (the Lava Hound's Air Defense).
    pub preferred_building: Option<String>,
    /// IncreasingDamage: the damage ramp on one target.
    pub ramp: Option<HitRamp>,
    /// BurstCount shots per attack, BurstDelay ticks apart (the Super Dragon); `damage` is per shot then.
    pub burst: Option<(i64, i64)>,
    /// The row asks for something the troop-rows track does (battle/troops.rs), so its units are extended.
    pub row_track: bool,
    /// Its own Projectile's flight (set by the armory, which has the projectile rows; rules::TROOP_HITS_TRAVEL).
    pub travel: Option<Travel>,
    /// HeroDamageMultiplier: percent of its damage (or healing) a hero takes (the Headhunter's 400; 100 without it).
    pub hero_damage_pct: i64,
    /// Columns its row sets that the battle does not model for an attacking unit; each is warned about once when a
    /// unit of it comes onto the field (see UNMODELLED_TROOP_COLUMNS).
    pub unmodelled: Vec<&'static str>,
    /// Every column of the row (merged rows included), for anything without a typed field.
    pub columns: Columns,
}

impl TroopSpec {
    pub fn from_row(name: &str, row: Row<'_>) -> Self {
        let interval_ms = row.int("AttackSpeed").max(super::rules::TICK_MS);
        let interval = ms_to_ticks(interval_ms).max(1);
        let new_target = row.int("NewTargetAttackDelay");
        let siege = Self::is_siege_row(&row);
        // A siege machine's CoolDownOverride is the siege track's (rules::SIEGE_COOLDOWN_OVERRIDE_IS_WINDUP).
        let cooldown = if siege { 0 } else { row.int("CoolDownOverride") };
        let burst = row.int("BurstCount");
        let burst = (burst > 1 && !siege).then(|| (burst, ms_to_ticks(row.int("BurstDelay")).max(1)));
        let ramp = (row.flag("IncreasingDamage") && !siege).then(|| HitRamp {
            damage: [row.int("DPS"), row.int("DPSLv2"), row.int("DPSLv3")].map(|dps| damage_per_hit(dps, interval_ms)),
            switch: [ms_to_ticks(row.int("Lv2SwitchTime")), ms_to_ticks(row.int("Lv3SwitchTime"))],
        });
        let set = |c: &str| row.get(c).is_some_and(|v| !matches!(v, serde_json::Value::Null | serde_json::Value::Bool(false)));
        let row_track = !siege
            && (ramp.is_some()
                || burst.is_some()
                || ["AuraSpell", "SummonTroop", "PreferHeroes", "PenetratingProjectile", "EvolveToCharacter", "FightWithGroups"]
                    .iter()
                    .any(|c| set(c))
                || row.int("FrostOnHitPercent") > 0
                || row.int("StunOnHitTime") > 0
                || row.int("ProjectileBounces") > 0
                || row.flag("IsUnderground"));
        TroopSpec {
            name: name.to_string(),
            level: row.level(),
            hp: hp(row.int("Hitpoints")),
            housing: row.int("HousingSpace"),
            speed: speed(row.int("Speed")),
            range: hundredths(row.int("AttackRange")),
            interval,
            first_hit_delay: if new_target > 0 {
                ms_to_ticks(new_target)
            } else if cooldown > 0 && super::rules::TROOP_COOLDOWN_OVERRIDE_IS_WINDUP {
                super::rules::windup(row.int("AttackSpeed"), cooldown, interval)
            } else if super::rules::TROOP_FIRST_HIT_AFTER_INTERVAL {
                interval
            } else {
                0
            },
            damage: damage_per_hit(row.int("DPS"), interval_ms) / burst.map_or(1, |b| b.0),
            splash: hundredths(row.int("DamageRadius")),
            splash_on_self: row.flag("SelfAsAoeCenter"),
            flying: row.flag("IsFlying"),
            ignores_walls: row.flag("IsJumper"),
            underground: row.flag("IsUnderground"),
            triggers_traps: row.flag("TriggersTraps"),
            air_targets: row.flag("AirTargets"),
            ground_targets: row.flag("GroundTargets") || !row.flag("AirTargets"),
            retaliates: row.int("DPS") > 0 && (row.text("PreferedTargetBuildingClass").is_none() || row.flag("ForceRetaliation")),
            preferred_class: row.text("PreferedTargetBuildingClass").map(str::to_string),
            preferred_damage_mod: row.int("PreferedTargetDamageMod").max(1),
            class_damage: match (row.int("DamageMultiplierPercent"), row.text("DamageMultiplierTarget")) {
                (pct, Some(class)) if pct > 0 && super::rules::UNIT_DAMAGE_MULTIPLIER_VS_CLASS => Some((class.to_string(), pct)),
                _ => None,
            },
            attack_count: row.int("AttackCount"),
            die_damage: hp(row.int("DieDamage")),
            die_radius: hundredths(row.int("DieDamageRadius")),
            die_delay: ms_to_ticks(row.int("DieDamageDelay")),
            siege,
            super_troop: row.flag("EnabledBySuperLicence"),
            does_not_open_cc: row.flag("DoesNotOpenCC"),
            storage_damage_pct: (100 - row.int("DamageReductionToStorages")).clamp(0, 100),
            bunker: !row.spread("BunkerTroops").is_empty(),
            leaves_units: row.text("SecondaryTroop").is_some() || !row.spread("BunkerTroops").is_empty() || row.text("EvolveToCharacter").is_some(),
            preferred_building: row.text("PreferedTargetBuilding").map(str::to_string),
            ramp,
            burst,
            row_track,
            travel: None,
            hero_damage_pct: if row.get("HeroDamageMultiplier").is_some() { row.int("HeroDamageMultiplier") } else { 100 },
            unmodelled: UNMODELLED_TROOP_COLUMNS.iter().copied().filter(|c| set(c)).collect(),
            columns: Self::columns_of(&row),
        }
    }

    /// Whether it can never destroy anything, so it does not keep a battle going (rules::HEALERS_ALONE_END_THE_BATTLE):
    /// a healer (negative DPS) that is not a siege machine, has no death damage and leaves no units behind.
    pub fn harmless(&self) -> bool {
        super::rules::HEALERS_ALONE_END_THE_BATTLE && self.damage < 0 && !self.siege && self.die_damage == 0 && !self.leaves_units
    }

    /// Whether its PreferedTargetBuildingClass is the walls' class (Wall Breakers, the wall-breaking siege machines).
    pub fn prefers_walls(&self) -> bool {
        self.preferred_class.as_deref() == Some(WALL_CLASS)
    }

    /// One hit worth `base` (hundredths) on building `b`: times PreferedTargetDamageMod against the preferred class,
    /// then DamageMultiplierPercent percent against DamageMultiplierTarget.
    pub fn damage_on(&self, base: i64, b: &BuildingSpec) -> i64 {
        self.class_damage_on(self.preferred_damage_on(base, b), b)
    }

    /// `base` (hundredths) times PreferedTargetDamageMod when building `b` is of the preferred class.
    pub fn preferred_damage_on(&self, base: i64, b: &BuildingSpec) -> i64 {
        if self.preferred_class.as_deref().is_some_and(|c| b.has_class(c)) {
            base * self.preferred_damage_mod
        } else {
            base
        }
    }

    /// `base` (hundredths) times DamageMultiplierPercent percent when building `b` is of DamageMultiplierTarget's class
    /// (rules::UNIT_DAMAGE_MULTIPLIER_VS_CLASS); splash hits that skip PreferedTargetDamageMod still take it.
    pub fn class_damage_on(&self, base: i64, b: &BuildingSpec) -> i64 {
        match &self.class_damage {
            Some((class, pct)) if b.has_class(class) => base * pct / 100,
            _ => base,
        }
    }

    /// The row's columns, with BunkerTroops holding its whole list (';'-separated, paired with BunkerTroopCount1..n)
    /// even where the export spread that list over the level rows (see Row::spread).
    fn columns_of(row: &Row<'_>) -> Columns {
        let bunker = row.spread("BunkerTroops");
        if bunker.len() < 2 {
            return Columns::of(row);
        }
        let mut columns = row.columns();
        columns.insert("BunkerTroops".into(), bunker.join(";").into());
        Columns::of(&Row::of(&[serde_json::Value::Object(columns)]))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrapKind {
    /// Splash damage after the fuse, at the trap or (with a projectile) at the troop that set it off.
    Blast,
    /// One projectile at one troop (Seeking Air Mine).
    Seeker,
    /// Throws troops off the map up to a housing limit; troops too heavy to throw take damage instead.
    Spring,
    /// Casts an area spell at itself (Tornado Trap).
    Caster,
    /// Releases defending units (Skeleton Trap).
    Spawner,
    /// Not modelled.
    Unsupported(&'static str),
}

#[derive(Debug, Clone)]
pub struct TrapSpec {
    pub name: String,
    pub level: usize,
    pub size: i64,
    pub kind: TrapKind,
    pub trigger_radius: i64,
    pub air: bool,
    pub ground: bool,
    pub min_housing: i64,
    pub damage: i64,
    pub splash: i64,
    pub fuse: i64,
    pub projectile_speed: i64,
    pub eject_limit: i64,
    pub eject_radius: i64,
    /// SiegeDamageReductionPercent: how much less of `damage` a siege machine takes (rules::SPRING_TRAP_SPARES_SIEGES).
    pub siege_damage_cut_pct: i64,
    /// HeroDamageReductionPercent and PetDamageReductionPercent: how much less of `damage` a hero or a pet takes.
    pub hero_damage_cut_pct: i64,
    pub pet_damage_cut_pct: i64,
    /// AttemptEjectBeforeDamage: a troop the trap could not throw takes `damage` (rules::SPRING_DAMAGES_WHAT_IT_CANNOT_EJECT).
    pub damage_unejected: bool,
    pub push: Option<Push>,
    pub spell: Option<Arc<SpellSpec>>,
    pub spawn: Option<Spawn>,
}

/// Units a trap releases: `count` of them, the first `first` ticks after it fires, then one every `gap` ticks.
#[derive(Debug, Clone)]
pub struct Spawn {
    pub ground: Option<Arc<DefenderSpec>>,
    pub air: Option<Arc<DefenderSpec>>,
    pub count: usize,
    pub first: i64,
    pub gap: i64,
}

/// Units a defending unit puts down: SummonTroop over time (read as a pet's: rules::PET_ROW_SUMMONS_ON_COOLDOWN),
/// BunkerTroops over time (rules::BUNKERS_ARE_ANY_UNIT) and its SecondaryTroop (rules::SECONDARY_TROOPS_ON_DEATH,
/// rules::SPAWN_ON_ATTACK_REPLACES). The defending track (battle/defending.rs) puts them down.
#[derive(Debug, Clone, Default)]
pub struct DefenderSpawns {
    pub summon: Option<RowSummon>,
    /// BunkerTroops with BunkerTroopCount1..n: one every `bunker_every` ticks (AttackSpeed) once `bunker_idle`
    /// (SpawnIdle) is over, while its hit points run out over `bunker_wear` ticks (BunkerDegenerationTime).
    pub bunker: Vec<(Arc<DefenderSpec>, i64)>,
    pub bunker_every: i64,
    pub bunker_idle: i64,
    pub bunker_wear: i64,
    pub secondary: Option<Secondary>,
}

/// A row's SummonTroop at SummonLevel: `count` (SummonTroopCount) every `cooldown` ticks (SummonCooldown), the first
/// `delay` ticks (SummonDelay) after the unit comes, no more than `limit` alive at once (SummonLimit; 0: no limit),
/// `dist` (SecondarySpawnDist, position units) from it.
#[derive(Debug, Clone)]
pub struct RowSummon {
    pub unit: Arc<DefenderSpec>,
    pub count: i64,
    pub delay: i64,
    pub cooldown: i64,
    pub limit: i64,
    pub dist: i64,
}

/// A row's SecondaryTroop: `count` (SecondaryTroopCnt) of it `dist` (SecondarySpawnDist, position units) from the
/// unit, scattered when RandomizeSecSpawnDist, where it falls or, with SpawnOnAttack, when its last attack is made.
#[derive(Debug, Clone)]
pub struct Secondary {
    pub unit: Arc<DefenderSpec>,
    pub count: usize,
    pub dist: i64,
    pub scatter: bool,
    pub on_attack: bool,
}

/// A defending unit: a Clan Castle troop, a hero on its banner, a Town Hall guardian, a Skeleton Trap skeleton, a
/// builder that repairs buildings, or a unit one of them puts down.
#[derive(Debug, Clone)]
pub struct DefenderSpec {
    pub name: String,
    pub level: usize,
    pub hp: i64,
    pub housing: i64,
    pub speed: i64,
    pub flying: bool,
    pub ignores_walls: bool,
    pub weapon: Option<Weapon>,
    /// Hit points (hundredths) a builder restores to a damaged building per hit, every `repair_interval` ticks.
    pub repair: i64,
    pub repair_interval: i64,
    /// Attacking troops within this distance of its home alert it (AlertRadius).
    pub alert_radius: i64,
    /// It only chases troops within this distance of its home (MaxSearchRadiusForDefender); 0 for no limit.
    pub search_radius: i64,
    pub death_blast: Option<DeathBlast>,
    /// HeroDamageMultiplier: percent of its damage an attacking hero takes (100 when the column is empty).
    pub hero_damage_pct: i64,
    /// PreferHeroes: it takes on attacking heroes before other units (rules::DEFENDER_PREFERS_HEROES_IN_SEARCH_RADIUS).
    pub prefer_heroes: bool,
    /// FrostOnHitPercent and FrostOnHitTime (ticks): each hit slows the unit it hits (rules::FROST_ON_HIT_SLOWS).
    pub frost: Option<(i64, i64)>,
    /// AttackCount: attacks before it is spent (a Firemite's jump, a Meteor Golem's meteor); 0 for no limit.
    pub attack_count: i64,
    /// SpawnIdle in ticks: it does nothing that long after it comes (rules::SPAWN_IDLE_HOLDS).
    pub idle: i64,
    /// WakeUpSpace (the defending Grand Warden's 1): it does nothing until this much attacking housing has come onto
    /// the field (rules::WAKE_UP_SPACE_BY_HOUSING_COST), then WakeUpSpeed (`wake_delay`, ticks) more
    /// (rules::DEFENDER_WAKE_UP_SPACE_HOLDS). 0: always awake.
    pub wake_space: i64,
    pub wake_delay: i64,
    /// InheritHealthPercentage: put down by a unit that falls, it comes with that unit's share of hit points.
    pub inherit_health: bool,
    /// Its SpecialAbilities at their levels that the defending track runs; what it cannot run is in `gaps`.
    pub abilities: Vec<DefenderAbility>,
    pub spawns: DefenderSpawns,
    /// Behaviour its row gives that the battle leaves out, for the battle's warnings.
    pub gaps: Vec<String>,
}

/// An ability of a defending unit with what it names resolved from the export.
#[derive(Debug, Clone)]
pub struct DefenderAbility {
    pub spec: Arc<AbilitySpec>,
    /// Its Projectile's speed in position units per second, when it names one the export has.
    pub projectile_speed: Option<i64>,
    /// Its SelfSpell at SelfSpellLevel, cast where the unit stands when it starts.
    pub self_spell: Option<Arc<SpellSpec>>,
    /// Its PoisonOnHitSpell as each hit's poison (rules::POISON_ON_HIT_AS_ITS_SPELL); its `hero_pct` is the spell's
    /// HeroDamageMultiplier (100 when empty).
    pub poison: Option<PoisonOnHit>,
}

/// Columns of a defending unit's row that change what it does but that the battle does not model (see
/// UNMODELLED_TROOP_COLUMNS for the attacking side's).
pub const UNMODELLED_DEFENDER_COLUMNS: [&str; 4] = ["AuraSpell", "EvolveToCharacter", "MergeToCharacter", "SpawnWhenDamaged"];

/// Deepest chain of units putting units down that a defending unit's spec resolves (a Golem's Golemites); deeper
/// ones are not resolved and warned about.
const SPAWN_DEPTH: usize = 3;

impl DefenderSpec {
    pub fn from_row(data: &GameData, name: &str, row: Row<'_>) -> Self {
        Self::build(data, name, row, 0)
    }

    /// Whether it needs the defending track's state: abilities, units to put down or an attack limit.
    pub fn extended(&self) -> bool {
        !self.abilities.is_empty()
            || self.spawns.summon.is_some()
            || !self.spawns.bunker.is_empty()
            || self.spawns.secondary.is_some()
            || self.attack_count > 0
    }

    fn build(data: &GameData, name: &str, row: Row<'_>, depth: usize) -> Self {
        let dps = row.int("DPS");
        let interval_ms = row.int("AttackSpeed").max(super::rules::TICK_MS);
        let weapon = Weapon::for_character(data, row);
        let mut gaps: Vec<String> = Vec::new();
        // A unit another one puts down, at `level` (None: the highest the export has).
        let unit = |what: &str, level: Option<usize>, gaps: &mut Vec<String>| -> Option<Arc<DefenderSpec>> {
            let Some(r) = data.unit(what, level) else {
                gaps.push(format!("{what} it puts down (missing from the export)"));
                return None;
            };
            if depth >= SPAWN_DEPTH {
                gaps.push(format!("{what} it puts down (nested too deep)"));
                return None;
            }
            let spec = Self::build(data, what, r, depth + 1);
            gaps.extend(spec.gaps.iter().map(|g| format!("{what} {g}")));
            Some(Arc::new(spec))
        };
        let summon = row.text("SummonTroop").and_then(|t| {
            let level = row.int("SummonLevel");
            let u = unit(t, (level > 0).then_some(level as usize), &mut gaps)?;
            Some(RowSummon {
                unit: u,
                count: row.int("SummonTroopCount").max(1),
                delay: ms_to_ticks(row.int("SummonDelay")),
                cooldown: ms_to_ticks(row.int("SummonCooldown")).max(1),
                limit: row.int("SummonLimit"),
                dist: hundredths(row.int("SecondarySpawnDist")),
            })
        });
        let bunker: Vec<(Arc<DefenderSpec>, i64)> = row
            .spread("BunkerTroops")
            .iter()
            .enumerate()
            .filter_map(|(k, t)| Some((unit(t, None, &mut gaps)?, row.int(&format!("BunkerTroopCount{}", k + 1)))))
            .collect();
        let secondary = row.text("SecondaryTroop").filter(|_| row.int("SecondaryTroopCnt") > 0).and_then(|t| {
            Some(Secondary {
                unit: unit(t, None, &mut gaps)?,
                count: row.int("SecondaryTroopCnt") as usize,
                dist: hundredths(row.int("SecondarySpawnDist")),
                scatter: row.flag("RandomizeSecSpawnDist"),
                on_attack: row.flag("SpawnOnAttack"),
            })
        });
        let mut abilities = Vec::new();
        for (ability, level) in crate::ability::listed(&row, "SpecialAbilities", "SpecialAbilitiesLevel") {
            let Some(r) = data.special_ability(&ability, Some(level)) else {
                gaps.push(format!("ability {ability} (missing from the export)"));
                continue;
            };
            let a = AbilitySpec::from_row(r);
            // Nobody presses a defending hero's ability button (rules note DEFENDING_ABILITY_TRIGGERS).
            if a.trigger == crate::ability::Trigger::PlayerInput {
                continue;
            }
            let spell = a.delivery.self_spell.as_ref().and_then(|(s, l)| data.spell(s, *l)).map(SpellSpec::from_row);
            match Self::ability_support(&a, a.delivery.self_spell.as_ref().map(|_| spell.as_ref())) {
                Err(why) => gaps.push(format!("ability {ability} ({why})")),
                Ok(off) => {
                    if !off.is_empty() {
                        gaps.push(format!("ability {ability} {}", off.join(", ")));
                    }
                    let poison = a.hit.poison.as_ref().and_then(|(n, level, ticks)| {
                        let p = data.spell(n, *level);
                        if p.is_none() {
                            gaps.push(format!("ability {ability} PoisonOnHitSpell {n} (missing from the export)"));
                        }
                        let p = p?;
                        Some(PoisonOnHit {
                            per_tick: damage_per_hit(p.int("PoisonDPS"), super::rules::TICK_MS),
                            speed_pct: p.int("SpeedBoost"),
                            attack_speed_pct: p.int("AttackSpeedBoost"),
                            duration: *ticks,
                            hero_pct: p.get("HeroDamageMultiplier").and_then(serde_json::Value::as_i64).unwrap_or(100),
                        })
                    });
                    abilities.push(DefenderAbility {
                        projectile_speed: a.stats.projectile.as_deref().and_then(|n| data.projectile(n)).map(|p| speed(p.int("Speed"))),
                        self_spell: spell.map(Arc::new),
                        poison,
                        spec: Arc::new(a),
                    });
                }
            }
        }
        for column in UNMODELLED_DEFENDER_COLUMNS {
            if row.get(column).is_some_and(|v| !matches!(v, serde_json::Value::Null | serde_json::Value::Bool(false))) {
                gaps.push(column.to_string());
            }
        }
        let bunker_unit = !bunker.is_empty();
        DefenderSpec {
            name: name.to_string(),
            level: row.level(),
            hp: hp(row.int("Hitpoints")),
            housing: row.int("HousingSpace").max(1),
            speed: speed(row.int("Speed")),
            flying: row.flag("IsFlying"),
            ignores_walls: row.flag("IsJumper"),
            repair: if dps < 0 { damage_per_hit(-dps, interval_ms) } else { 0 },
            repair_interval: ms_to_ticks(interval_ms).max(1),
            alert_radius: hundredths(row.int("AlertRadius")),
            search_radius: hundredths(row.int("MaxSearchRadiusForDefender")),
            death_blast: (row.int("DieDamage") > 0).then(|| DeathBlast {
                damage: hp(row.int("DieDamage")),
                delay: ms_to_ticks(row.int("DieDamageDelay")),
                radius: hundredths(row.int("DieDamageRadius")),
                ground: true,
                air: row.flag("DieDamageAffectsAir"),
            }),
            hero_damage_pct: row.get("HeroDamageMultiplier").and_then(serde_json::Value::as_i64).unwrap_or(100),
            prefer_heroes: row.flag("PreferHeroes"),
            frost: (row.int("FrostOnHitPercent") > 0 && row.int("FrostOnHitTime") > 0)
                .then(|| (row.int("FrostOnHitPercent"), ms_to_ticks(row.int("FrostOnHitTime")))),
            attack_count: row.int("AttackCount").max(0),
            idle: if super::rules::SPAWN_IDLE_HOLDS { ms_to_ticks(row.int("SpawnIdle")) } else { 0 },
            wake_space: if super::rules::DEFENDER_WAKE_UP_SPACE_HOLDS { row.int("WakeUpSpace").max(0) } else { 0 },
            wake_delay: ms_to_ticks(row.int("WakeUpSpeed")),
            inherit_health: row.flag("InheritHealthPercentage"),
            abilities,
            spawns: DefenderSpawns {
                summon,
                bunker,
                bunker_every: ms_to_ticks(interval_ms).max(1),
                bunker_idle: ms_to_ticks(row.int("SpawnIdle")),
                bunker_wear: ms_to_ticks(row.int("BunkerDegenerationTime")),
                secondary,
            },
            gaps,
            // A bunker puts troops down and does not attack (its DPS and AttackRange read as placeholders).
            weapon: weapon.filter(|_| (dps > 0 || row.int("Damage") > 0) && !(bunker_unit && super::rules::BUNKERS_ARE_ANY_UNIT)),
        }
    }

    /// Whether the defending track can run ability `a` for a defending unit (Err: why not) and the columns it leaves
    /// out when it runs it. `spell` is its SelfSpell's spec when it names one (Some(None): missing from the export).
    /// Runs: starts when the unit comes (no trigger column, or ActiveWhileAlive without a cooldown), while alone, on
    /// death and after the home building falls (rules note DEFENDING_ABILITY_TRIGGERS); BoostDamagePercentage,
    /// BoostAttackSpeedPercentage, SpeedBoost, AttackRange, Projectile (its speed), IsInvisible and Untargetable,
    /// on-hit poison and frost, a SelfSpell the defending side's areas can cast, HealOnActivation; ends by time,
    /// hits made, the not-alone radius and MaxActivations. TrapShieldProtectionPercent changes nothing: no trap hits
    /// a defending unit.
    pub fn ability_support(a: &AbilitySpec, spell: Option<Option<&SpellSpec>>) -> Result<Vec<&'static str>, String> {
        use crate::ability::Trigger;
        if a.placeholder {
            return Err("IsPlaceholder: behaviour in client code".into());
        }
        let runs = match a.trigger {
            Trigger::FromDeploy | Trigger::OnDeath | Trigger::WhileAlone | Trigger::AfterHomeBuildingDies => true,
            Trigger::WhileAlive => a.cooldown == 0,
            _ => false,
        };
        if !runs {
            return Err(format!("trigger {:?}", a.trigger));
        }
        match spell {
            Some(None) => return Err("SelfSpell missing from the export".into()),
            Some(Some(s)) if !s.defending_side_casts() => return Err(format!("SelfSpell {}", s.name)),
            _ => {}
        }
        let (s, h, d) = (&a.stats, &a.hit, &a.delivery);
        Ok([
            (a.pre_delay > 0, "PreActivationDelayTime"),
            (a.post_delay > 0, "PreDeactivationDelayTime"),
            (a.end_after_received_hits > 0, "DeactivateAfterNumReceivedHits"),
            (a.end_after_housing_deployed > 0, "DeactivateAfterHousingSpaceDeployed"),
            (a.end_when_master_dies || a.end_when_spawns_done, "its end"),
            (s.attack_interval > 0, "AttackSpeed"),
            (s.dps != 0, "DPS"),
            (s.health_override > 0 || s.health_pct != 0, "health"),
            (s.speed > 0, "Speed"),
            (s.shield_pct > 0, "ShieldProtectionPercent"),
            (s.min_range > 0, "MinAttackRange"),
            (s.jumper, "IsJumper"),
            (s.immune_to_friendly_spells, "ImmuneToFriendlySpells"),
            (s.disable_attacking || s.disable_retargeting || s.force_retarget, "targeting"),
            (s.self_destruct, "SelfDestruct"),
            (s.preferred_class.is_some() || s.secondary_class.is_some() || s.prefer_heroes, "target preference"),
            (s.fight_with_groups.is_some(), "FightWithGroups"),
            (s.target_killed_cooldown > 0, "TargetKilledCooldownTimer"),
            (h.damage != 0 || h.extra_flat != 0 || h.extra_pct != 0 || h.permil_hp != 0, "damage"),
            (h.splash != 0 || h.chain.is_some() || h.pushback > 0, "splash"),
            (h.stun_time > 0 || h.stun_target_on_activate > 0, "stun"),
            (h.self_damage != 0, "SelfDamagePerHit"),
            (d.projectile.is_some() || d.penetrate.is_some(), "ProjectileOnActivation"),
            (d.aura_spell.is_some() || d.cast_spell.is_some(), "spells"),
            (a.summon.is_some() || a.recall.is_some() || a.given.is_some(), "units"),
            (a.movement.is_some() || a.reflect.is_some(), "movement"),
            (a.heal.regen > 0, "Regeneration"),
            (!a.extra.is_empty(), "ExtraAbilities"),
        ]
        .into_iter()
        .filter(|(on, _)| *on)
        .map(|(_, what)| what)
        .collect())
    }
}

impl TrapSpec {
    pub fn from_row(data: &GameData, name: &str, row: Row<'_>) -> Self {
        // A trap's spell reaches what sets the trap off.
        let spell = row
            .text("Spell")
            .and_then(|n| data.spell(n, row.level()))
            .map(|r| Arc::new(SpellSpec { ground: row.flag("GroundTrigger"), air: row.flag("AirTrigger"), ..SpellSpec::from_row(r) }));
        let character = |column: &str| {
            let name = row.text(column)?;
            let r = data.character(name, Some(row.int("SpawnLvl").max(1) as usize))?;
            Some(Arc::new(DefenderSpec::from_row(data, name, r)))
        };
        let (ground_unit, air_unit) = (character("SpawnedCharGround"), character("SpawnedCharAir"));
        let spawn = (ground_unit.is_some() || air_unit.is_some()).then(|| Spawn {
            ground: ground_unit,
            air: air_unit,
            count: row.int("NumSpawns").max(1) as usize,
            first: ms_to_ticks(row.int("SpawnInitialDelayMs")),
            gap: ms_to_ticks(row.int("TimeBetweenSpawnsMs")),
        });
        // A Shrink Trap's spell halves hit points and speed (ShrinkHitpointsRatio, ShrinkReduceSpeedRatio), which the
        // battle does not model; an event trap (EnabledByCalendar) no layout places.
        let shrinks = row
            .text("Spell")
            .and_then(|n| data.spell(n, row.level()))
            .is_some_and(|r| r.get("ShrinkHitpointsRatio").is_some() || r.get("ShrinkReduceSpeedRatio").is_some());
        let kind = if shrinks {
            TrapKind::Unsupported("shrinks troops (ShrinkHitpointsRatio, ShrinkReduceSpeedRatio)")
        } else if spell.is_some() {
            TrapKind::Caster
        } else if row.text("Spell").is_some() {
            TrapKind::Unsupported("casts a spell missing from the export")
        } else if spawn.is_some() {
            TrapKind::Spawner
        } else if row.text("SpawnedCharGround").is_some() || row.text("SpawnedCharAir").is_some() {
            TrapKind::Unsupported("spawns defending troops missing from the export")
        } else if row.int("EjectHousingLimit") > 0 && row.int("EjectRadius") > 0 {
            TrapKind::Spring
        } else if row.int("DamageRadius") == 0 {
            TrapKind::Seeker
        } else {
            TrapKind::Blast
        };
        TrapSpec {
            name: name.to_string(),
            level: row.level(),
            size: row.int("Width").max(1),
            kind: kind.clone(),
            trigger_radius: hundredths(row.int("TriggerRadius")),
            air: row.flag("AirTrigger"),
            ground: row.flag("GroundTrigger"),
            min_housing: row.int("MinTriggerHousingLimit").max(1),
            damage: hp(row.int("Damage")),
            splash: hundredths(row.int("DamageRadius")),
            fuse: crate::rules::frames_to_ticks(row.int("ActionFrame")),
            projectile_speed: row.text("Projectile").and_then(|p| data.projectile(p)).map_or(0, |p| speed(p.int("Speed"))),
            eject_limit: row.int("EjectHousingLimit"),
            eject_radius: hundredths(row.int("EjectRadius")),
            siege_damage_cut_pct: row.int("SiegeDamageReductionPercent"),
            hero_damage_cut_pct: row.int("HeroDamageReductionPercent"),
            pet_damage_cut_pct: row.int("PetDamageReductionPercent"),
            damage_unejected: row.flag("AttemptEjectBeforeDamage"),
            // Bombs knock small troops back (Pushback); the Giga Bomb throws everything near it (RadialThrow*).
            push: if row.int("Pushback") > 0 {
                Some(Push {
                    distance: hundredths(row.int("Pushback")),
                    housing_limit: row.int("PushbackHousingLimit"),
                    radius: hundredths(row.int("DamageRadius")),
                })
            } else if kind == TrapKind::Blast && row.int("RadialThrowDistance") > 0 {
                Some(Push {
                    distance: hundredths(row.int("RadialThrowDistance")),
                    housing_limit: i64::MAX,
                    radius: hundredths(row.int("RadialThrowRadius")),
                })
            } else {
                None
            },
            spell,
            spawn,
        }
    }
}
