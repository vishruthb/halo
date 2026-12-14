//! Battle behaviour on a small synthetic export, so expected ticks and damage can be worked out by hand.

use cocsim::battle::{Battle, Event, Plan};
use cocsim::data::GameData;
use cocsim::layout::Layout;
use cocsim::rules;
use serde_json::{json, Value};

fn entity(level: Value) -> Value {
    json!({ "count": 1, "max_level": 1, "levels": [level] })
}

fn data() -> GameData {
    GameData::from_value(json!({
        "buildings": {
            "Town Hall": entity(json!({ "BuildingClass": "Town Hall", "Width": 4, "BuildingW": 3, "Hitpoints": 1000 })),
            "Builders Hut": entity(json!({ "BuildingClass": "Worker", "Width": 2, "BuildingW": 1, "Hitpoints": 250 })),
            "Repair Hut": entity(json!({ "BuildingClass": "Worker", "Width": 2, "BuildingW": 1, "Hitpoints": 250,
                "DefenceTroopCharacter": "Defending Builder", "DefenceTroopCount": 1, "DefenceTroopLevel": 1 })),
            "Guarded Hall": entity(json!({ "BuildingClass": "Town Hall", "Width": 4, "BuildingW": 3, "Hitpoints": 100000, "HousesGuardians": true })),
            "Revenge Tower": entity(json!({ "BuildingClass": "Defense", "Width": 3, "Hitpoints": 6000, "Damage": 60,
                "AttackSpeed": 1200, "AttackRange": 1100, "GroundTargets": true, "AirTargets": true,
                "SpecialAbilities": "DebrisTowerTier1;DebrisTowerTier2", "SpecialAbilitiesLevel": "1;1" })),
            "Crafting Station": entity(json!({ "Width": 3, "Hitpoints": 1000, "SeasonalDefense": true })),
            "Clan Castle": entity(json!({ "BuildingClass": "Other", "Width": 3, "Hitpoints": 6000 })),
            "Wall": entity(json!({ "BuildingClass": "Wall", "Width": 1, "Hitpoints": 1000 })),
            "Archer Tower": entity(json!({ "BuildingClass": "Defense", "Width": 3, "BuildingW": 2, "Hitpoints": 1800,
                "DPS": 145, "AttackSpeed": 500, "AttackRange": 1000, "GroundTargets": true, "AirTargets": true })),
            "Inferno Tower": entity(json!({ "BuildingClass": "Defense", "Width": 2, "BuildingW": 2, "Hitpoints": 5000,
                "DPS": 10, "DPSLv2": 100, "DPSLv3": 1000, "Lv2SwitchTime": 160, "Lv3SwitchTime": 320, "IncreasingDamage": true,
                "AttackSpeed": 128, "AttackRange": 900, "GroundTargets": true, "AirTargets": true })),
            "Cannon": entity(json!({ "BuildingClass": "Defense", "Width": 3, "BuildingW": 2, "Hitpoints": 1000,
                "DPS": 160, "AttackSpeed": 800, "AttackRange": 900, "GroundTargets": true,
                "AltAttackMode": true, "AltDPS": 320, "AltAttackSpeed": 1600, "AltAttackRange": 700, "AltGroundTargets": true,
                "AltBurstCount": 4, "AltBurstDelay": 192 })),
            "Multi Archer Tower": entity(json!({ "BuildingClass": "Defense", "Width": 3, "BuildingW": 2, "Hitpoints": 5500,
                "Damage": 73, "AttackSpeed": 600, "AttackRange": 1000, "GroundTargets": true, "AirTargets": true,
                "MultiTargets": true, "NumMultiTargets": 3, "MultiHitsTarget": true })),
            "Monolith": entity(json!({ "BuildingClass": "Defense", "Width": 3, "BuildingW": 2, "Hitpoints": 6000,
                "DPS": 225, "AttackSpeed": 1500, "AttackRange": 1100, "GroundTargets": true, "AirTargets": true, "DamagePermilHp": 150 })),
            "Air Sweeper": entity(json!({ "BuildingClass": "Defense", "Width": 2, "Hitpoints": 1000, "AttackRange": 1500,
                "AttackSpeed": 5000, "AirTargets": true })),
            "Super Wizard Tower": entity(json!({ "BuildingClass": "Defense", "Width": 3, "BuildingW": 2, "Hitpoints": 3000,
                "DPS": 320, "AttackSpeed": 1300, "AttackRange": 800, "GroundTargets": true, "AirTargets": true,
                "ChainAttackDepth": 1, "ChainAttackFactor": 2, "ChainAttackDistance": 400, "ChainAttackDamageReductionPercent": 60,
                "ChainAttackDelay": 128 })),
            "Ricochet Cannon": entity(json!({ "BuildingClass": "Defense", "Width": 3, "BuildingW": 2, "Hitpoints": 5000,
                "DPS": 412, "AttackSpeed": 800, "AttackRange": 900, "GroundTargets": true, "Projectile": "Ricochet Ball",
                "ProjectileBounces": 1 })),
            "Firespitter": entity(json!({ "BuildingClass": "Defense", "Width": 3, "BuildingW": 2, "Hitpoints": 5000,
                "DPS": 400, "AttackSpeed": 1000, "AttackRange": 1600, "GroundTargets": true, "AirTargets": true,
                "Projectile": "Fire Ball", "PenetratingProjectile": true, "PenetratingRadius": 50, "PenetratingExtraRange": 100 })),
            "Scattershot": entity(json!({ "BuildingClass": "Defense", "Width": 3, "BuildingW": 2, "Hitpoints": 5000,
                "DPS": 190, "AttackSpeed": 3000, "CoolDownOverride": 1500, "NewTargetAttackDelay": 2200, "AttackRange": 1000,
                "MinAttackRange": 300, "DamageRadius": 100, "GroundTargets": true, "AirTargets": true, "Projectile": "Scatter Ball" })),
            "Bomb Tower": entity(json!({ "BuildingClass": "Defense", "Width": 3, "BuildingW": 2, "Hitpoints": 100,
                "DPS": 1, "AttackSpeed": 1000, "AttackRange": 600, "GroundTargets": true,
                "DieDamage": 700, "DieDamageDelay": 1000, "DieDamageRadius": 275 })),
            "Random Tower": entity(json!({ "BuildingClass": "Defense", "Width": 3, "BuildingW": 2, "Hitpoints": 5000,
                "DPS": 100, "AttackSpeed": 1000, "AttackRange": 1000, "GroundTargets": true, "RandomizeTarget": true })),
            "Sweeper": entity(json!({ "BuildingClass": "Defense", "Width": 2, "Hitpoints": 1000, "AttackSpeed": 5000,
                "CoolDownOverride": 4800, "AttackRange": 1500, "MinAttackRange": 100, "AirTargets": true, "Projectile": "Sweep Wave",
                "ShockwavePushStrength": 400, "ShockwaveArcLength": 700, "ShockwaveExpandRadius": 250, "TargetingConeAngle": 105 })),
            "Spell Tower": entity(json!({ "BuildingClass": "Defense", "Width": 2, "BuildingW": 1, "Hitpoints": 3200,
                "UnlockWeaponMode": "SpellTowerRage" })),
            "Hidden Tesla": entity(json!({ "BuildingClass": "Defense", "Width": 2, "BuildingW": 1, "Hitpoints": 1000,
                "Hidden": true, "TriggerRadius": 600, "DPS": 100, "AttackSpeed": 600, "AttackRange": 700,
                "GroundTargets": true, "AirTargets": true }))
        },
        "traps": {
            "Bomb": entity(json!({ "Width": 1, "GroundTrigger": true, "TriggerRadius": 150, "Damage": 400, "DamageRadius": 300,
                "ActionFrame": 24, "MinTriggerHousingLimit": 1 })),
            "Spring Trap": entity(json!({ "Width": 1, "GroundTrigger": true, "TriggerRadius": 100, "Damage": 1400, "EjectHousingLimit": 18,
                "EjectRadius": 200, "ActionFrame": 5, "MinTriggerHousingLimit": 1 })),
            "Seeking Air Mine": entity(json!({ "Width": 1, "AirTrigger": true, "TriggerRadius": 400, "Damage": 3350, "ActionFrame": 7,
                "MinTriggerHousingLimit": 5 })),
            "Push Bomb": entity(json!({ "Width": 1, "GroundTrigger": true, "TriggerRadius": 150, "Damage": 1, "DamageRadius": 300,
                "ActionFrame": 24, "MinTriggerHousingLimit": 1, "Pushback": 100, "PushbackHousingLimit": 3 })),
            "Tornado Trap": entity(json!({ "Width": 1, "AirTrigger": true, "GroundTrigger": true, "Spell": "Tornado Trap",
                "TriggerRadius": 300, "MinTriggerHousingLimit": 1 })),
            "Skeleton Trap": entity(json!({ "Width": 1, "GroundTrigger": true, "TriggerRadius": 300, "MinTriggerHousingLimit": 1,
                "SpawnedCharGround": "Trap Skeleton", "SpawnedCharAir": "Trap Skeleton", "SpawnLvl": 1, "NumSpawns": 5,
                "SpawnInitialDelayMs": 600, "TimeBetweenSpawnsMs": 150 })),
            "Ghost Trap": entity(json!({ "Width": 1, "GroundTrigger": true, "TriggerRadius": 100, "SpawnedCharGround": "Nobody" }))
        },
        "troops": {
            "Barbarian": entity(json!({ "GlobalID": 4000000, "Hitpoints": 310, "DPS": 51, "AttackSpeed": 1000, "AttackRange": 40, "Speed": 200, "HousingSpace": 1, "TriggersTraps": true })),
            "Balloon": entity(json!({ "Hitpoints": 1000, "DPS": 100, "AttackSpeed": 3000, "Speed": 130, "HousingSpace": 5, "IsFlying": true, "TriggersTraps": true })),
            "Minion": entity(json!({ "Hitpoints": 100, "DPS": 50, "AttackSpeed": 1000, "AttackRange": 275, "Speed": 400, "HousingSpace": 2, "IsFlying": true, "TriggersTraps": true })),
            "Hog Rider": entity(json!({ "Hitpoints": 1750, "DPS": 250, "AttackSpeed": 1000, "AttackRange": 60, "Speed": 300, "HousingSpace": 5, "IsJumper": true })),
            "Dummy": entity(json!({ "Hitpoints": 100000, "DPS": 1, "AttackSpeed": 1000, "AttackRange": 40, "Speed": 0, "HousingSpace": 1, "TriggersTraps": true })),
            "Air Dummy": entity(json!({ "Hitpoints": 100000, "DPS": 1, "AttackSpeed": 1000, "AttackRange": 40, "Speed": 0, "HousingSpace": 1, "IsFlying": true })),
            "Wall Breaker": entity(json!({ "Hitpoints": 170, "DPS": 126, "AttackSpeed": 1000, "AttackRange": 50, "Speed": 300,
                "HousingSpace": 2, "PreferedTargetBuildingClass": "Wall", "PreferedTargetDamageMod": 40, "AttackCount": 1 }))
        },
        "heroes": {
            "Archer Queen": entity(json!({ "Hitpoints": 3000, "DPS": 300, "AttackSpeed": 750, "AttackRange": 500, "Speed": 300,
                "HousingSpace": 25, "GroundTargets": true, "AirTargets": true, "AlertRadius": 1300, "MaxSearchRadiusForDefender": 1000 }))
        },
        "spells": {
            "Poison": entity(json!({ "PoisonDPS": 380, "SpeedBoost": -52, "AttackSpeedBoost": -74, "Radius": 400 }))
        },
        "seasonal_defense_archetypes": {
            "Headhunter Tower": entity(json!({ "Modules": "HHP;HAttack;HEffect", "SpecialAbility": "SDHeadhunter" }))
        },
        "seasonal_defense_modules": {
            "HHP": entity(json!({ "SpecialAbility": "HHP Ability" })),
            "HAttack": entity(json!({ "SpecialAbility": "HAttack Ability" })),
            "HEffect": entity(json!({ "SpecialAbility": "HEffect Ability" }))
        },
        "guardians": {
            "MeleeAreaaaa": entity(json!({ "ActivationRadius": 12, "CharacterDatas": "Smasher", "CharacterLevels": "1",
                "SpawnAmounts": "1", "LeapDistance": 3, "LeapTimeMS": 750 })),
            "InfernoArtillery": entity(json!({ "ActivationRadius": 20, "CharacterDatas": "Longshot", "CharacterLevels": "1",
                "SpawnAmounts": "1", "LeapDistance": 3, "LeapTimeMS": 750, "isDefault": true }))
        },
        "referenced": {
            "special_abilities": {
                "DebrisTowerTier1": entity(json!({ "ActiveOnAttackBegin": true, "DisableAttacking": true, "DeactivateAfterNumBuildingsDestroyed": 5 })),
                "DebrisTowerTier2": entity(json!({ "ActiveAfterNumBuildingsDestroyed": 5, "Damage": 500, "DeactivateAfterNumBuildingsDestroyed": 25 })),
                "SDHeadhunter": entity(json!({ "AttackRange": 950, "AirTargets": true, "GroundTargets": true, "Projectile": "Card;BigCard" })),
                "HHP Ability": entity(json!({ "HealthOverride": 6000 })),
                "HAttack Ability": entity(json!({ "AttackSpeed": 600, "DPS": 385 })),
                "HEffect Ability": entity(json!({ "PoisonOnHitDuration": 3000, "PoisonOnHitSpell": "Poison", "PoisonOnHitSpellLevel": 1 }))
            },
            "characters": {
                "Trap Skeleton": entity(json!({ "AttackRange": 40, "AttackSpeed": 700, "DPS": 30, "GroundTargets": true, "Hitpoints": 45,
                    "HousingSpace": 1, "Speed": 300 })),
                "Smasher": entity(json!({ "AttackRange": 125, "AttackSpeed": 1800, "DPS": 700, "DamageRadius": 250, "GroundTargets": true,
                    "AirTargets": true, "Hitpoints": 16000, "MaxSearchRadiusForDefender": 1200, "Speed": 250, "HousingSpace": 25 })),
                "Longshot": entity(json!({ "AttackRange": 1100, "AttackSpeed": 1800, "CoolDownOverride": 1200, "DPS": 450,
                    "GroundTargets": true, "AirTargets": true, "Hitpoints": 11000, "MaxSearchRadiusForDefender": 1600, "Speed": 150,
                    "HousingSpace": 25 })),
                "Defending Builder": entity(json!({ "AttackRange": 50, "AttackSpeed": 1000, "DPS": -20, "Hitpoints": 100000,
                    "Speed": 250, "IsJumper": true }))
            },
            "weapons": {
                "SpellTowerRage": entity(json!({ "AttackRange": 900, "AttackSpeed": 70000, "CoolDownOverride": 68800, "DPS": 1,
                    "GroundTargets": true, "AirTargets": true, "Projectile": "Rage Orb", "SelfAsAoeCenter": true, "AttackCenterOnDeath": true })),
                "SpellTowerPoison": entity(json!({ "AttackRange": 900, "AttackSpeed": 70000, "CoolDownOverride": 68800, "DPS": 1,
                    "GroundTargets": true, "AirTargets": true, "Projectile": "Poison Orb", "AttackCenterOnDeath": true })),
                "SpellTowerInvisibility": entity(json!({ "AttackRange": 450, "AttackSpeed": 50000, "CoolDownOverride": 48800, "DPS": 1,
                    "GroundTargets": true, "Projectile": "Invisibility Orb", "SelfAsAoeCenter": true }))
            },
            "projectiles": {
                "Rage Orb": entity(json!({ "DontTrackTarget": true, "FixedTravelTime": 800, "HitSpell": "Spell Tower Rage", "HitSpellLevel": 1 })),
                "Poison Orb": entity(json!({ "DontTrackTarget": true, "FixedTravelTime": 800, "HitSpell": "Spell Tower Poison", "HitSpellLevel": 1 })),
                "Invisibility Orb": entity(json!({ "DontTrackTarget": true, "FixedTravelTime": 800, "HitSpell": "Spell Tower Invisibility", "HitSpellLevel": 1 })),
                "Ricochet Ball": entity(json!({ "Speed": 1200, "MaxBounceDistance": 350, "BounceDamageReductionPercent": 30 })),
                "Sweep Wave": entity(json!({ "Speed": 600 })),
                "Card": entity(json!({ "Speed": 1400 })),
                "Fire Ball": entity(json!({ "Speed": 2000, "DontTrackTarget": true, "MaxHitObjects": 2 })),
                "Scatter Ball": entity(json!({ "Speed": 1200, "HitSpell": "Scatter Hit", "HitSpellLevel": 1 }))
            },
            "spells": {
                "Spell Tower Rage": entity(json!({ "BoostTimeMS": 1000, "BuildingDamageBoostPercent": 60, "HitTimeMS": 400,
                    "NumberOfHits": 60, "Radius": 500, "SpeedBoost": 30, "TimeBetweenHitsMS": 300 })),
                "Spell Tower Poison": entity(json!({ "AttackSpeedBoost": -25, "BoostTimeMS": 500, "NumberOfHits": 30,
                    "PoisonAffectAir": true, "PoisonDPS": 60, "Radius": 500, "SpeedBoost": -35, "TimeBetweenHitsMS": 400 })),
                "Spell Tower Invisibility": entity(json!({ "HitTimeMS": 400, "InvisibilityTime": 600, "NumberOfHits": 18,
                    "Radius": 450, "TimeBetweenHitsMS": 250 })),
                "Tornado Trap": entity(json!({ "Damage": 1, "HitTimeMS": 375, "NumberOfHits": 55, "Radius": 400, "TimeBetweenHitsMS": 128,
                    "TornadoForce1": 400, "TornadoForce2": 300, "TornadoForce3": 200, "TornadoForce4": 100, "TornadoForce5": 100,
                    "TornadoForceAir1": 500, "TornadoForceAir2": 400, "TornadoForceAir3": 300, "TornadoForceAir4": 200,
                    "TornadoForceAir5": 150, "TornadoInnerForcePercent": 100, "TornadoInnerRadius": 70, "TornadoOuterForcePercent": 65 })),
                "Scatter Hit": entity(json!({ "ConeAngle": 90, "Damage": 450, "MinDamage": 160, "Radius": 500, "MinRadius": 100 }))
            }
        },
        "globals": { "HIDDEN_BUILDING_APPEAR_DESTRUCTION_PERCENTAGE": { "levels": [{ "NumberValue": 50 }] } }
    }))
    .unwrap()
}

fn layout(objects: Value) -> Layout {
    serde_json::from_value(json!({ "name": "test", "buildings": objects })).unwrap()
}

fn plan(deploys: Value) -> Plan {
    serde_json::from_value(json!({ "deploys": deploys })).unwrap()
}

fn run(objects: Value, deploys: Value) -> cocsim::battle::Outcome {
    let data = data();
    let mut battle = Battle::new(&data, &layout(objects)).unwrap();
    battle.schedule(&data, &plan(deploys)).unwrap();
    battle.run()
}

fn died(events: &[Event], troop: &str) -> Vec<i64> {
    events.iter().filter_map(|e| match e {
        Event::TroopDied { tick, troop: t, .. } if t == troop => Some(*tick),
        _ => None,
    }).collect()
}

#[test]
fn archer_tower_needs_five_hits_on_a_barbarian() {
    // 145 DPS x 500 ms = 72.5 damage per hit; 310 HP takes 5 hits. Instant shots every 500/16 = 31 ticks from tick 0.
    let out = run(json!([{ "defId": "archer-tower", "x": 10, "y": 10 }]),
                  json!([{ "tick": 0, "troop": "Barbarian", "x": 11.5, "y": 3.0 }]));
    assert_eq!(died(&out.events, "Barbarian"), vec![4 * 31]);
    assert_eq!(out.percent, 0);
}

#[test]
fn walls_do_not_count_and_the_town_hall_is_a_star() {
    let out = run(
        json!([{ "defId": "town-hall", "x": 10, "y": 10 }, { "defId": "builder-s-hut", "x": 16, "y": 10 },
               { "defId": "wall", "x": 30, "y": 30 }, { "defId": "bomb", "x": 5, "y": 5 }, { "defId": "squad-barracks", "x": 1, "y": 1 }]),
        json!([{ "tick": 0, "troop": "Barbarian", "count": 10, "x": 14.0, "y": 9.0 }]),
    );
    assert_eq!((out.percent, out.stars, out.town_hall_destroyed), (100, 3, true));
    assert!(!out.events.iter().any(|e| matches!(e, Event::Destroyed { building, .. } if building == "Wall")));
}

#[test]
fn layout_entries_without_a_simulated_building_are_reported() {
    let data = data();
    let battle = Battle::new(&data, &layout(json!([{ "defId": "squad-barracks", "x": 1, "y": 1 }, { "defId": "ghost-trap", "x": 2, "y": 2 }]))).unwrap();
    assert_eq!(battle.warnings, vec![
        "skipped 1x Ghost Trap (spawns defending troops missing from the export: not simulated yet)",
        "skipped 1x squad-barracks (no building or trap of that name in the export)",
    ]);
}

#[test]
fn wall_breaker_goes_for_walls_and_is_spent() {
    // 126 DPS x 1000 ms x 40 against walls = 5040 damage, enough for a 1000 HP wall in one hit.
    let out = run(json!([{ "defId": "town-hall", "x": 20, "y": 20 }, { "defId": "wall", "x": 10, "y": 10 }]),
                  json!([{ "tick": 0, "troop": "Wall Breaker", "x": 10.5, "y": 8.0 }]));
    let wall_down = out.events.iter().position(|e| matches!(e, Event::Destroyed { building, .. } if building == "Wall"));
    let breaker_gone = out.events.iter().position(|e| matches!(e, Event::TroopDied { troop, .. } if troop == "Wall Breaker"));
    assert!(wall_down.is_some() && breaker_gone > wall_down);
    assert!(!out.town_hall_destroyed);
}

#[test]
fn inferno_damage_ramps_while_it_holds_one_target() {
    // Shots every 128/16 = 8 ticks. Stage 2 after 160/16 = 10 ticks on target, stage 3 after 20.
    // Ticks 0, 8 -> 10 DPS (128 each); 16 -> 100 DPS (1280); 24, 32 -> 1000 DPS (12800 each). Hit points are x100.
    let data = data();
    let mut battle = Battle::new(&data, &layout(json!([{ "defId": "inferno-tower", "x": 10, "y": 10 }]))).unwrap();
    battle.schedule(&data, &plan(json!([{ "tick": 0, "troop": "Dummy", "x": 11.0, "y": 5.0 }]))).unwrap();
    for _ in 0..=32 {
        battle.step();
    }
    assert_eq!(10_000_000 - battle.troops[0].hp, 128 + 128 + 1280 + 12800 + 12800);
}

#[test]
fn hidden_tesla_stays_hidden_until_a_troop_comes_close() {
    let out = run(json!([{ "defId": "hidden-tesla", "x": 10, "y": 10 }, { "defId": "town-hall", "x": 30, "y": 30 }]),
                  json!([{ "tick": 0, "troop": "Barbarian", "x": 11.0, "y": 2.0 }]));
    let revealed = out.events.iter().find_map(|e| match e { Event::Revealed { tick, .. } => Some(*tick), _ => None });
    // Tesla centre (11, 11). Walking from (11, 2) toward the Town Hall centre (32, 32), the barbarian is within 6 tiles
    // after 4.31 tiles; at 200 (2 tiles/s, 1024 units/s) that is tick 129.
    let tick = revealed.expect("tesla never revealed");
    assert!((128..=131).contains(&tick), "revealed at {tick}");
}

#[test]
fn same_input_gives_the_same_battle() {
    let objects = json!([{ "defId": "town-hall", "x": 20, "y": 20 }, { "defId": "archer-tower", "x": 14, "y": 20 },
                         { "defId": "inferno-tower", "x": 25, "y": 20 }, { "defId": "wall", "x": 18, "y": 18 }]);
    let deploys = json!([{ "tick": 0, "troop": "Barbarian", "count": 20, "x": 21.0, "y": 12.0 },
                         { "tick": 90, "troop": "Wall Breaker", "count": 3, "x": 18.0, "y": 15.0 }]);
    let a = run(objects.clone(), deploys.clone());
    let b = run(objects, deploys);
    assert_eq!(a.events, b.events);
    assert_eq!((a.ticks, a.percent), (b.ticks, b.percent));
}

fn walls(cells: impl Iterator<Item = (i64, i64)>) -> Vec<Value> {
    cells.map(|(x, y)| json!({ "defId": "wall", "x": x, "y": y })).collect()
}

fn ring() -> Vec<Value> {
    let side = (12..=19).flat_map(|v| [(v, 12), (v, 19), (12, v), (19, v)]);
    let mut seen = std::collections::BTreeSet::new();
    walls(side.filter(|c| seen.insert(*c)))
}

fn walls_destroyed(events: &[Event]) -> usize {
    events.iter().filter(|e| matches!(e, Event::Destroyed { building, .. } if building == "Wall")).count()
}

#[test]
fn walkers_go_around_a_wall_line_when_the_gap_is_close() {
    // A wall line from x=10 to x=20 on y=10; walking round its end costs ~4 extra tiles, less than a wall (10 tiles).
    let mut objects = walls((10..=20).map(|x| (x, 10)));
    objects.push(json!({ "defId": "town-hall", "x": 14, "y": 13 }));
    let out = run(Value::Array(objects), json!([{ "tick": 0, "troop": "Barbarian", "count": 10, "x": 15.5, "y": 5.0 }]));
    assert!(out.town_hall_destroyed);
    assert_eq!(walls_destroyed(&out.events), 0);
}

#[test]
fn walkers_break_into_a_closed_ring() {
    let mut objects = ring();
    objects.push(json!({ "defId": "town-hall", "x": 14, "y": 14 }));
    let out = run(Value::Array(objects), json!([{ "tick": 0, "troop": "Barbarian", "count": 10, "x": 16.0, "y": 8.0 }]));
    assert!(out.town_hall_destroyed);
    assert!(walls_destroyed(&out.events) >= 1);
}

#[test]
fn jumpers_cross_walls_without_breaking_them() {
    let mut objects = ring();
    objects.push(json!({ "defId": "town-hall", "x": 14, "y": 14 }));
    let out = run(Value::Array(objects), json!([{ "tick": 0, "troop": "Hog Rider", "count": 2, "x": 16.0, "y": 8.0 }]));
    assert!(out.town_hall_destroyed);
    assert_eq!(walls_destroyed(&out.events), 0);
}

fn fired(events: &[Event]) -> Vec<(i64, String)> {
    events.iter().filter_map(|e| match e {
        Event::TrapFired { tick, trap, .. } => Some((*tick, trap.clone())),
        _ => None,
    }).collect()
}

#[test]
fn bomb_goes_off_after_its_fuse_and_splashes_the_group() {
    // ActionFrame 24 at 24 fps = 1000 ms = 62 ticks; 400 damage kills every 310 HP barbarian in the 3-tile splash.
    let out = run(json!([{ "defId": "town-hall", "x": 20, "y": 20 }, { "defId": "bomb", "x": 21, "y": 14 }]),
                  json!([{ "tick": 0, "troop": "Barbarian", "count": 5, "x": 21.5, "y": 10.0 }]));
    let shots = fired(&out.events);
    assert_eq!(shots.len(), 1);
    assert_eq!(died(&out.events, "Barbarian"), vec![shots[0].0 + 62; 5]);
}

#[test]
fn spring_trap_throws_out_up_to_its_housing_limit() {
    let out = run(json!([{ "defId": "town-hall", "x": 20, "y": 20 }, { "defId": "spring-trap", "x": 21, "y": 14 }]),
                  json!([{ "tick": 0, "troop": "Barbarian", "count": 20, "x": 21.5, "y": 10.0 }]));
    // ActionFrame 5 at 24 fps = 208 ms = 13 ticks after the trigger, 18 one-housing barbarians go at once.
    let thrown = died(&out.events, "Barbarian");
    assert_eq!(thrown[0], fired(&out.events)[0].0 + 13);
    assert_eq!(thrown.iter().filter(|&&t| t == thrown[0]).count(), 18);
}

#[test]
fn seeking_air_mine_ignores_small_flyers_and_hits_a_balloon() {
    let base = json!([{ "defId": "town-hall", "x": 20, "y": 20 }, { "defId": "seeking-air-mine", "x": 21, "y": 14 }]);
    let minions = run(base.clone(), json!([{ "tick": 0, "troop": "Minion", "count": 10, "x": 21.5, "y": 10.0 }]));
    assert!(fired(&minions.events).is_empty());
    let balloon = run(base, json!([{ "tick": 0, "troop": "Balloon", "x": 21.5, "y": 10.0 }]));
    assert_eq!(fired(&balloon.events).len(), 1);
    assert_eq!(died(&balloon.events, "Balloon").len(), 1);
    assert!(!balloon.town_hall_destroyed);
}

fn cannon_damage_by_tick(mode: Option<&str>, last_tick: i64) -> Vec<i64> {
    let data = data();
    let mut cannon = json!({ "defId": "cannon", "x": 10, "y": 10 });
    if let Some(mode) = mode {
        cannon["mode"] = json!(mode);
    }
    let mut battle = Battle::new(&data, &layout(json!([cannon]))).unwrap();
    battle.schedule(&data, &plan(json!([{ "tick": 0, "troop": "Dummy", "x": 11.5, "y": 6.0 }]))).unwrap();
    (0..=last_tick).map(|_| { battle.step(); 10_000_000 - battle.troops[0].hp }).collect()
}

#[test]
fn cannon_burst_mode_fires_four_quick_shots_then_reloads() {
    // Normal mode: 160 DPS x 800 ms = 128 damage every 50 ticks. Burst mode splits 320 DPS x 1600 ms over 4 shots,
    // also 128 each, 192/16 = 12 ticks apart, then reloads 1600/16 = 100 ticks after the last shot.
    let normal = cannon_damage_by_tick(None, 100);
    assert_eq!((normal[0], normal[49], normal[50], normal[100]), (12_800, 12_800, 25_600, 38_400));
    let burst = cannon_damage_by_tick(Some("burst"), 136);
    let shots: Vec<usize> = (0..burst.len()).filter(|&t| t == 0 || burst[t] != burst[t - 1]).collect();
    assert_eq!(shots, vec![0, 12, 24, 36, 136]);
    assert_eq!(burst[136], 5 * 12_800);
}

#[test]
fn unknown_building_modes_fall_back_to_normal_with_a_warning() {
    let data = data();
    let battle = Battle::new(&data, &layout(json!([{ "defId": "cannon", "x": 10, "y": 10, "mode": "sideways" }]))).unwrap();
    assert_eq!(battle.warnings, vec!["Cannon at (10, 10): mode 'sideways' not simulated, default mode used"]);
}

fn damage_to_one_dummy(def_id: &str, ticks: i64) -> i64 {
    let data = data();
    let mut battle = Battle::new(&data, &layout(json!([{ "defId": def_id, "x": 10, "y": 10 }]))).unwrap();
    battle.schedule(&data, &plan(json!([{ "tick": 0, "troop": "Dummy", "x": 11.5, "y": 6.0 }]))).unwrap();
    for _ in 0..ticks {
        battle.step();
    }
    10_000_000 - battle.troops[0].hp
}

#[test]
fn multi_archer_tower_puts_all_three_archers_on_a_lone_troop() {
    // 73 damage per hit (no DPS column), three archers, every 600/16 = 37 ticks: volleys at ticks 0 and 37.
    assert_eq!(damage_to_one_dummy("multi-archer-tower", 1), 3 * 7_300);
    assert_eq!(damage_to_one_dummy("multi-archer-tower", 38), 6 * 7_300);
}

#[test]
fn monolith_adds_a_share_of_the_target_max_hit_points() {
    // 225 DPS x 1500 ms = 337.5, plus 150/1000 of the dummy's 100000 hit points.
    assert_eq!(damage_to_one_dummy("monolith", 1), 33_750 + 1_500_000);
}

#[test]
fn defenses_without_a_simulated_attack_are_reported() {
    let data = data();
    let battle = Battle::new(&data, &layout(json!([{ "defId": "air-sweeper", "x": 1, "y": 1 }, { "defId": "air-sweeper", "x": 5, "y": 1 }]))).unwrap();
    assert_eq!(battle.warnings, vec!["not simulated: Air Sweeper attack (2x)"]);
}

#[test]
fn super_wizard_tower_chains_to_the_nearest_troops_close_to_its_target() {
    // 320 DPS x 1300 ms = 416 on the target at tick 0, then 40% (166.4) on the two nearest others within 4 tiles,
    // 128/16 = 8 ticks later. The third dummy, 5 tiles away, is out of chain reach and out of the tower's range.
    let data = data();
    let mut battle = Battle::new(&data, &layout(json!([{ "defId": "super-wizard-tower", "x": 10, "y": 10 }]))).unwrap();
    battle.schedule(&data, &plan(json!([
        { "tick": 0, "troop": "Dummy", "x": 11.5, "y": 4.5 },
        { "tick": 0, "troop": "Dummy", "x": 13.5, "y": 3.5 },
        { "tick": 0, "troop": "Dummy", "x": 9.5, "y": 3.5 },
        { "tick": 0, "troop": "Dummy", "x": 11.5, "y": -0.5 }
    ]))).unwrap();
    let taken = |b: &Battle| b.troops.iter().map(|t| 10_000_000 - t.hp).collect::<Vec<_>>();
    for _ in 0..8 {
        battle.step();
    }
    assert_eq!(taken(&battle), vec![41_600, 0, 0, 0]);
    battle.step();
    assert_eq!(taken(&battle), vec![41_600, 16_640, 16_640, 0]);
}

/// Damage taken by each dummy after `ticks` steps, with one defense at (10, 10) (centre 11.5, 11.5).
fn dummies_hit(def_id: &str, dummies: &[(f64, f64)], ticks: i64, seed: u64) -> Vec<i64> {
    dummies_hit_in(json!([{ "defId": def_id, "x": 10, "y": 10 }]), dummies, ticks, seed)
}

fn dummies_hit_in(objects: Value, dummies: &[(f64, f64)], ticks: i64, seed: u64) -> Vec<i64> {
    let data = data();
    let mut battle = Battle::new(&data, &layout(objects)).unwrap();
    battle.seed(seed);
    let deploys: Vec<Value> = dummies.iter().map(|&(x, y)| json!({ "tick": 0, "troop": "Dummy", "x": x, "y": y })).collect();
    battle.schedule(&data, &plan(Value::Array(deploys))).unwrap();
    for _ in 0..ticks {
        battle.step();
    }
    battle.troops.iter().map(|t| 10_000_000 - t.hp).collect()
}

#[test]
fn ricochet_cannon_bounces_once_to_the_next_troop_for_less() {
    // 412 DPS x 800 ms = 329.6. Speed 1200 = 6144 units/s: 7 tiles takes 35 ticks; the 2.5-tile bounce 12 more,
    // for 30% less. The second dummy is out of the cannon's 9-tile range, so only the bounce reaches it.
    let dummies = [(11.5, 4.5), (11.5, 2.0)];
    assert_eq!(dummies_hit("ricochet-cannon", &dummies, 35, 0), vec![0, 0]);
    assert_eq!(dummies_hit("ricochet-cannon", &dummies, 36, 0), vec![32_960, 0]);
    assert_eq!(dummies_hit("ricochet-cannon", &dummies, 48, 0), vec![32_960, 23_072]);
}

#[test]
fn firespitter_shot_goes_through_its_target_to_hit_two_troops() {
    // 400 per shot through the target at 7 tiles and on to the dummy 1.5 tiles behind it; MaxHitObjects 2 spares
    // the third. Speed 2000 = 10240 units/s: 21 and 25 ticks.
    let dummies = [(11.5, 4.5), (11.5, 3.0), (11.5, 1.0)];
    assert_eq!(dummies_hit("firespitter", &dummies, 22, 0), vec![40_000, 0, 0]);
    assert_eq!(dummies_hit("firespitter", &dummies, 26, 0), vec![40_000, 40_000, 0]);
}

#[test]
fn scattershot_waits_then_sprays_a_cone_behind_its_target() {
    // First shot after NewTargetAttackDelay 2200 ms = 137 ticks (longer than the 1500 ms wind-up), landing 35 ticks
    // later. The target takes 190 x 3 = 570; the dummy 2 tiles behind it, inside the 90-degree cone, takes
    // 450 - (450 - 160) x (2 - 1) / (5 - 1) = 377.5; the one 3 tiles to the side is outside the cone.
    let dummies = [(11.5, 4.5), (11.5, 2.5), (14.5, 4.5)];
    assert_eq!(dummies_hit("scattershot", &dummies, 172, 0), vec![0, 0, 0]);
    assert_eq!(dummies_hit("scattershot", &dummies, 173, 0), vec![57_000, 37_750, 0]);
}

#[test]
fn bomb_tower_blows_up_a_second_after_it_falls() {
    let data = data();
    let mut battle = Battle::new(&data, &layout(json!([{ "defId": "bomb-tower", "x": 10, "y": 10 }]))).unwrap();
    battle.schedule(&data, &plan(json!([{ "tick": 0, "troop": "Barbarian", "count": 3, "x": 11.5, "y": 9.0 }]))).unwrap();
    let mut fell = None;
    for _ in 0..400 {
        battle.step();
        if fell.is_none() && !battle.buildings[0].alive {
            fell = Some(battle.tick - 1);
        }
    }
    // 700 damage 1000/16 = 62 ticks later kills every 310 HP barbarian within 2.75 tiles.
    let fell = fell.expect("bomb tower never fell");
    let out = battle.outcome();
    assert_eq!(died(&out.events, "Barbarian"), vec![fell + 62; 3]);
}

#[test]
fn bomb_knocks_a_small_troop_one_tile_back() {
    let data = data();
    let mut battle = Battle::new(&data, &layout(json!([{ "defId": "push-bomb", "x": 21, "y": 14 }]))).unwrap();
    battle.schedule(&data, &plan(json!([{ "tick": 0, "troop": "Dummy", "x": 21.5, "y": 13.5 }]))).unwrap();
    for _ in 0..62 {
        battle.step();
    }
    assert_eq!(battle.troops[0].pos.y, 13 * 512 + 256);
    battle.step();
    // 1 tile (512 units) further from the trap's centre at (21.5, 14.5).
    assert_eq!((battle.troops[0].pos.x, battle.troops[0].pos.y), (21 * 512 + 256, 12 * 512 + 256));
}

#[test]
fn randomized_targeting_does_not_always_pick_the_nearest() {
    let dummies = [(11.5, 5.5), (11.5, 3.0)];
    let first: Vec<usize> = (0..16).map(|seed| {
        let hit = dummies_hit("random-tower", &dummies, 1, seed);
        hit.iter().position(|&h| h > 0).unwrap()
    }).collect();
    assert!(first.contains(&0) && first.contains(&1), "{first:?}");
}

/// Distance in position units from the sweeper's centre (11, 11) to a hovering dummy after `ticks` steps.
fn swept_distance(facing: i64, ticks: i64) -> i64 {
    let data = data();
    let mut battle = Battle::new(&data, &layout(json!([{ "defId": "sweeper", "x": 10, "y": 10, "facing": facing }]))).unwrap();
    battle.schedule(&data, &plan(json!([{ "tick": 0, "troop": "Air Dummy", "x": 11.5, "y": 5.5 }]))).unwrap();
    for _ in 0..ticks {
        battle.step();
    }
    let p = battle.troops[0].pos;
    cocsim::geom::isqrt((p.x - 11 * 512).pow(2) + (p.y - 11 * 512).pow(2))
}

#[test]
fn air_sweeper_wave_pushes_a_flyer_four_tiles_once_it_arrives() {
    // Wind-up 5000 - 4800 = 200 ms (12 ticks). The wave front moves 600 = 3072 units/s and is 2.5 tiles deep, so
    // it reaches the dummy 2828 units away when within 640 of it: tick 55. Push strength 400 = 4 tiles = 2048.
    assert_eq!(swept_distance(0, 55), 2827);
    let pushed = swept_distance(0, 56);
    assert!((pushed - (2827 + 2048)).abs() <= 1, "{pushed}");
    assert_eq!(swept_distance(0, 400), pushed, "one wave pushes once; the next, 5 s later, has not reached it by tick 400");
}

#[test]
fn air_sweeper_facing_away_does_not_fire() {
    // Facing 180 points toward +y; the dummy is toward -y, outside the 105-degree cone.
    assert_eq!(swept_distance(180, 400), 2827);
}

#[test]
fn poison_spell_tower_casts_once_on_its_target_and_ticks_for_twelve_seconds() {
    // Wind-up 70000 - 68800 = 1200 ms (75 ticks), then the orb flies 800 ms (50 ticks): pulses from tick 125 every
    // 400 ms (25 ticks), 60 DPS x 400 ms = 24 each, 30 pulses. The tower then waits out its 70 s attack speed.
    let tower = || json!([{ "defId": "spell-tower", "x": 10, "y": 10, "mode": "poison" }]);
    let dummy = [(11.0, 6.0)];
    assert_eq!(dummies_hit_in(tower(), &dummy, 125, 0), vec![0]);
    assert_eq!(dummies_hit_in(tower(), &dummy, 126, 0), vec![2_400]);
    assert_eq!(dummies_hit_in(tower(), &dummy, 151, 0), vec![4_800]);
    assert_eq!(dummies_hit_in(tower(), &dummy, 2_000, 0), vec![30 * 2_400]);
}

#[test]
fn rage_spell_tower_boosts_the_defenses_around_it() {
    // The cannon (12800 a shot, every 50 ticks from tick 0) sits inside the 5-tile Rage the tower casts on itself at
    // tick 75, first pulse 25 ticks later. The tick-100 shot is fired before that pulse; the tick-150 one is boosted 60%.
    let base = || json!([{ "defId": "spell-tower", "x": 10, "y": 10 }, { "defId": "cannon", "x": 13, "y": 10 }]);
    let dummy = [(12.0, 5.0)];
    assert_eq!(dummies_hit_in(base(), &dummy, 101, 0), vec![3 * 12_800]);
    assert_eq!(dummies_hit_in(base(), &dummy, 151, 0), vec![3 * 12_800 + 20_480]);
}

#[test]
fn tornado_trap_holds_a_walker_then_lets_it_go() {
    let data = data();
    let objects = json!([{ "defId": "tornado-trap", "x": 15, "y": 10 }, { "defId": "builders-hut", "x": 30, "y": 10 }]);
    let mut battle = Battle::new(&data, &layout(objects)).unwrap();
    battle.schedule(&data, &plan(json!([{ "tick": 0, "troop": "Barbarian", "x": 8.5, "y": 10.5 }]))).unwrap();
    let trap = (15 * 512 + 256, 10 * 512 + 256);
    let from_trap = |b: &Battle| cocsim::geom::isqrt((b.troops[0].pos.x - trap.0).pow(2) + (b.troops[0].pos.y - trap.1).pow(2));
    let mut fired = None;
    for _ in 0..1_000 {
        battle.step();
        if fired.is_none() && !fired_traps(&battle).is_empty() {
            fired = Some(battle.tick);
        }
        if let Some(f) = fired {
            // 55 pulses 128 ms apart (8 ticks), the first 375 ms (23 ticks) after the trap fires.
            if battle.tick == f + 300 {
                assert!(from_trap(&battle) <= 512, "held within a tile of the centre, got {}", from_trap(&battle));
            }
        }
    }
    assert!(fired.is_some(), "the barbarian never set the trap off");
    assert!(from_trap(&battle) > 5 * 512, "walked on once the tornado ended, only {} from the trap", from_trap(&battle));
}

fn fired_traps(battle: &Battle) -> Vec<i64> {
    battle.events.iter().filter_map(|e| if let Event::TrapFired { tick, .. } = e { Some(*tick) } else { None }).collect()
}

#[test]
fn invisibility_spell_tower_turns_troops_away_from_the_buildings_near_it() {
    let data = data();
    let objects = json!([
        { "defId": "builders-hut", "x": 20, "y": 10 },
        { "defId": "spell-tower", "x": 22, "y": 10, "mode": "invisibility" },
        { "defId": "town-hall", "x": 30, "y": 25 }
    ]);
    let mut battle = Battle::new(&data, &layout(objects)).unwrap();
    battle.schedule(&data, &plan(json!([{ "tick": 0, "troop": "Barbarian", "x": 12.0, "y": 11.0 }]))).unwrap();
    let mut targets = Vec::new();
    for _ in 0..600 {
        battle.step();
        let t = battle.troops[0].target;
        if targets.last() != Some(&t) {
            targets.push(t);
        }
    }
    assert_eq!(targets[..2], [Some(0), Some(2)], "{targets:?}");
}

fn appeared(events: &[Event]) -> Vec<(i64, String)> {
    events.iter().filter_map(|e| if let Event::DefenderAppeared { tick, unit, .. } = e { Some((*tick, unit.clone())) } else { None }).collect()
}

fn defenders_died(events: &[Event]) -> usize {
    events.iter().filter(|e| matches!(e, Event::DefenderDied { .. })).count()
}

#[test]
fn skeleton_trap_releases_five_skeletons_that_the_troop_fights() {
    let data = data();
    let objects = json!([{ "defId": "skeleton-trap", "x": 15, "y": 10 }, { "defId": "town-hall", "x": 30, "y": 8 }]);
    let mut battle = Battle::new(&data, &layout(objects)).unwrap();
    battle.schedule(&data, &plan(json!([{ "tick": 0, "troop": "Barbarian", "x": 10.5, "y": 10.5 }]))).unwrap();
    for _ in 0..600 {
        battle.step();
    }
    let fired = fired_traps(&battle)[0];
    // 600 ms (37 ticks) after the trap goes off, then one every 150 ms (9 ticks).
    let ticks: Vec<i64> = appeared(&battle.events).iter().map(|a| a.0).collect();
    assert_eq!(ticks, (0..5).map(|k| fired + 37 + 9 * k).collect::<Vec<_>>());
    assert!(defenders_died(&battle.events) >= 1, "the barbarian never killed a skeleton");
}

#[test]
fn air_mode_skeleton_trap_ignores_walkers() {
    let data = data();
    let objects = json!([{ "defId": "skeleton-trap", "x": 15, "y": 10, "mode": "air" }, { "defId": "town-hall", "x": 30, "y": 8 }]);
    let mut battle = Battle::new(&data, &layout(objects)).unwrap();
    battle.schedule(&data, &plan(json!([{ "tick": 0, "troop": "Barbarian", "x": 10.5, "y": 10.5 }]))).unwrap();
    for _ in 0..600 {
        battle.step();
    }
    assert!(fired_traps(&battle).is_empty());
}

#[test]
fn hero_on_its_banner_only_fights_troops_near_home() {
    let data = data();
    let objects = json!([{ "defId": "hero-banner", "x": 20, "y": 20, "mode": "archer-queen" }, { "defId": "town-hall", "x": 2, "y": 2 }]);
    let mut battle = Battle::new(&data, &layout(objects)).unwrap();
    // The first barbarian lands 7 tiles from the banner's centre (21, 21); the second 19 tiles away.
    let deploys = json!([{ "tick": 0, "troop": "Barbarian", "x": 21.0, "y": 14.0 }, { "tick": 0, "troop": "Barbarian", "x": 40.0, "y": 21.0 }]);
    battle.schedule(&data, &plan(deploys)).unwrap();
    for _ in 0..300 {
        battle.step();
    }
    assert!(!battle.troops[0].alive, "the queen let a barbarian 7 tiles from home live");
    assert_eq!(battle.troops[1].hp, 31_000, "the queen chased past her 10-tile search radius");
}

#[test]
fn town_hall_guardians_wake_when_a_troop_comes_within_their_activation_radius() {
    let run = |mode: Option<&str>, y: f64| {
        let data = data();
        let mut hall = json!({ "defId": "guarded-hall", "x": 20, "y": 20 });
        if let Some(m) = mode {
            hall["mode"] = json!(m);
        }
        let mut battle = Battle::new(&data, &layout(json!([hall]))).unwrap();
        battle.schedule(&data, &plan(json!([{ "tick": 0, "troop": "Barbarian", "x": 22.0, "y": y }]))).unwrap();
        for _ in 0..100 {
            battle.step();
        }
        appeared(&battle.events)
    };
    // The hall houses one guardian (rules::ONE_GUARDIAN_PER_TOWN_HALL): the Longshot by default, or the Smasher by
    // mode. 18 tiles from the hall's centre (22, 22) is inside the Longshot's 20 and outside the Smasher's 12; 10 tiles
    // is inside both. A guardian leaps out 750 ms (46 ticks) after waking.
    assert_eq!(run(None, 4.0), vec![(46, "Longshot".to_string())]);
    assert_eq!(run(None, 12.0), vec![(46, "Longshot".to_string())]);
    assert_eq!(run(Some("smasher"), 4.0), vec![]);
    assert_eq!(run(Some("smasher"), 12.0), vec![(46, "Smasher".to_string())]);
}

#[test]
fn builder_repairs_its_hut_while_a_troop_hits_it() {
    let destroyed_at = |hut: &str| {
        let out = run(json!([{ "defId": hut, "x": 20, "y": 20 }]), json!([{ "tick": 0, "troop": "Barbarian", "x": 21.0, "y": 19.0 }]));
        out.events.iter().find_map(|e| if let Event::Destroyed { tick, .. } = e { Some(*tick) } else { None }).unwrap()
    };
    let (plain, repaired) = (destroyed_at("builders-hut"), destroyed_at("repair-hut"));
    // 5100 a hit every 62 ticks against 25000 takes 5 hits. The builder starts once the hut is damaged and restores
    // 2000 every 62 ticks, after the barbarian's hit on the same tick, so the hut lasts 7 hits.
    assert_eq!(repaired - plain, 2 * 62, "plain {plain}, repaired {repaired}");
}

#[test]
fn clan_castle_troops_come_out_one_by_one_when_a_troop_is_near() {
    let data = data();
    let objects = json!([{ "defId": "clan-castle", "x": 20, "y": 20, "troops": "2x0" }]);
    let mut battle = Battle::new(&data, &layout(objects)).unwrap();
    // 12.5 tiles from the castle's centre (21.5, 21.5): inside the 13-tile radius.
    battle.schedule(&data, &plan(json!([{ "tick": 0, "troop": "Dummy", "x": 21.5, "y": 9.0 }]))).unwrap();
    for _ in 0..600 {
        battle.step();
    }
    assert_eq!(appeared(&battle.events), vec![(0, "Barbarian".to_string()), (12, "Barbarian".to_string())]);
    assert!(battle.troops[0].hp < 10_000_000, "the castle barbarians never reached the dummy");
}

#[test]
fn revenge_tower_holds_fire_until_five_buildings_are_destroyed() {
    // Tiers count buildings destroyed (rules::REVENGE_TIERS_BY_PERCENT false): ActiveAfterNumBuildingsDestroyed 5 starts
    // tier 2 with the 5th building down. One Barbarian takes the five huts in turn; read as percent, the first hut
    // (1 of 6 counted, 16%) would already wake the tower.
    let data = data();
    let huts = (0..5).map(|k| json!({ "defId": "builders-hut", "x": 30, "y": 4 + 4 * k }));
    let objects = Value::Array(std::iter::once(json!({ "defId": "revenge-tower", "x": 10, "y": 10 })).chain(huts).collect());
    let mut battle = Battle::new(&data, &layout(objects)).unwrap();
    let deploys = json!([{ "tick": 0, "troop": "Dummy", "x": 11.5, "y": 8.0 }, { "tick": 0, "troop": "Barbarian", "x": 33.0, "y": 5.0 }]);
    battle.schedule(&data, &plan(deploys)).unwrap();
    let fallen = |b: &Battle| b.events.iter().filter(|e| matches!(e, Event::Destroyed { .. })).count();
    let mut fallen_at_first_hit = None;
    // The huts fall about 430 ticks apart, the 5th at tick 2037.
    for _ in 0..2400 {
        battle.step();
        if fallen_at_first_hit.is_none() && battle.troops[0].hp < 10_000_000 {
            fallen_at_first_hit = Some(fallen(&battle));
        }
    }
    assert_eq!(fallen(&battle), 5, "the huts did not all fall");
    assert_eq!(fallen_at_first_hit, Some(5));
    // Tier 2: 500 a hit.
    let taken = 10_000_000 - battle.troops[0].hp;
    assert!(taken > 0 && taken % 50_000 == 0, "{taken}");
}

#[test]
fn revenge_tiers_read_by_percent_compare_the_exact_fraction() {
    // By percent (REVENGE_TIERS_BY_PERCENT true) a tier compares rules::threshold_percent: 47 of 95 shows 50% but is
    // short of the 50 tier, the 48th reaches it. By buildings it is the count destroyed.
    assert_eq!((rules::revenge_tier_count(47, 95, true), rules::revenge_tier_count(48, 95, true)), (49, 50));
    assert_eq!((rules::revenge_tier_count(47, 95, false), rules::revenge_tier_count(0, 0, true)), (47, 0));
}

#[test]
fn crafting_station_builds_its_seasonal_defense_from_the_modules() {
    let data = data();
    let objects = json!([{ "defId": "crafting-station", "x": 10, "y": 10, "mode": "hero-hunter" }]);
    let mut battle = Battle::new(&data, &layout(objects)).unwrap();
    assert_eq!(battle.buildings[0].spec.hp, 600_000);
    assert!(battle.warnings.is_empty(), "{:?}", battle.warnings);
    battle.schedule(&data, &plan(json!([{ "tick": 0, "troop": "Dummy", "x": 11.5, "y": 5.5 }]))).unwrap();
    // 385 DPS x 600 ms = 231 a card, flying 6 tiles at 14 tiles/s (25 ticks). Each hit poisons for 3 s: 380 DPS is
    // 6.08 a tick from the next tick on.
    for _ in 0..26 {
        battle.step();
    }
    assert_eq!(10_000_000 - battle.troops[0].hp, 23_100);
    for _ in 0..10 {
        battle.step();
    }
    assert_eq!(10_000_000 - battle.troops[0].hp, 23_100 + 10 * 608);
}

#[test]
fn a_plans_seed_seeds_the_battle() {
    // The randomized tower's first pick with the seed set on the battle and with the same seed in the plan.
    let dummies = [(11.5, 5.5), (11.5, 3.0)];
    let data = data();
    for seed in 0..16 {
        let mut battle = Battle::new(&data, &layout(json!([{ "defId": "random-tower", "x": 10, "y": 10 }]))).unwrap();
        let deploys: Vec<Value> = dummies.iter().map(|&(x, y)| json!({ "tick": 0, "troop": "Dummy", "x": x, "y": y })).collect();
        battle.schedule(&data, &serde_json::from_value(json!({ "deploys": deploys, "seed": seed })).unwrap()).unwrap();
        battle.step();
        let hit: Vec<i64> = battle.troops.iter().map(|t| 10_000_000 - t.hp).collect();
        assert_eq!(hit, dummies_hit("random-tower", &dummies, 1, seed), "seed {seed}");
    }
}
