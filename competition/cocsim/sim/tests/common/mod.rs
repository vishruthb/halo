//! Shared synthetic export and helpers for the attacking-side tests. Every number is made up; expected values in
//! the tests are worked out by hand from these rows. Track tests add rows with `data_with`.
#![allow(dead_code)]

use cocsim::battle::{Battle, Event, Outcome, Plan};
use cocsim::data::GameData;
use cocsim::layout::Layout;
use serde_json::{json, Value};

/// An entity with one level.
pub fn entity(level: Value) -> Value {
    json!({ "count": 1, "max_level": 1, "levels": [level] })
}

/// An entity with several levels (1-based in the export's order).
pub fn leveled(levels: Vec<Value>) -> Value {
    json!({ "count": 1, "max_level": levels.len(), "levels": levels })
}

/// The fixture export: a Town Hall 18-like army block and caps (Hero Hall 12, Blacksmith 10, Pet House 10).
pub fn export() -> Value {
    json!({
        "caps": { "Hero Hall": 12, "Blacksmith": 10, "Pet House": 10 },
        "army": { "camp_housing": 20, "spell_housing": 4, "siege_workshop_housing": 3, "clan_castle": { "troops": 10, "spells": 1 } },
        "globals": {
            "TAVERN_LEVEL_TO_HERO_SLOT_COUNT": { "levels": [
                { "NumberArray": 1, "AltNumberArray": 1 }, { "NumberArray": 3, "AltNumberArray": 2 },
                { "NumberArray": 5, "AltNumberArray": 3 }, { "NumberArray": 7, "AltNumberArray": 4 } ] },
            "MAX_ACTIVE_SUPER_LICENCES": { "levels": [{ "NumberValue": 2 }] },
            "SPELL_CAST_MAX_TILES_OUTSIDE_MAP": { "levels": [{ "NumberValue": 8 }] }
        },
        "buildings": {
            "Town Hall": entity(json!({ "BuildingClass": "Town Hall", "Width": 4, "BuildingW": 3, "Hitpoints": 1000 })),
            "Gold Mine": entity(json!({ "BuildingClass": "Resource", "Width": 3, "BuildingW": 3, "Hitpoints": 50000 })),
            "Wall": entity(json!({ "BuildingClass": "Wall", "Width": 1, "Hitpoints": 1000 })),
            "Archer Tower": entity(json!({ "BuildingClass": "Defense", "Width": 3, "BuildingW": 2, "Hitpoints": 1800,
                "DPS": 145, "AttackSpeed": 500, "AttackRange": 1000, "GroundTargets": true, "AirTargets": true }))
        },
        "traps": {},
        "troops": {
            "Barbarian": entity(json!({ "GlobalID": 4000000, "Hitpoints": 310, "DPS": 51, "AttackSpeed": 1000, "AttackRange": 40,
                "Speed": 200, "HousingSpace": 1, "TriggersTraps": true })),
            "Giant": entity(json!({ "Hitpoints": 1000, "DPS": 30, "AttackSpeed": 2000, "AttackRange": 100, "Speed": 150, "HousingSpace": 5 })),
            "Super Archer": entity(json!({ "Hitpoints": 800, "DPS": 100, "AttackSpeed": 1000, "AttackRange": 600, "Speed": 200,
                "HousingSpace": 12, "EnabledBySuperLicence": true })),
            "Super Barbarian": entity(json!({ "Hitpoints": 1000, "DPS": 150, "AttackSpeed": 1000, "AttackRange": 40, "Speed": 200,
                "HousingSpace": 5, "EnabledBySuperLicence": true })),
            "Super Giant": entity(json!({ "Hitpoints": 6000, "DPS": 100, "AttackSpeed": 2000, "AttackRange": 100, "Speed": 150,
                "HousingSpace": 10, "EnabledBySuperLicence": true })),
            "Wrecker": entity(json!({ "Hitpoints": 5000, "DPS": 100, "AttackSpeed": 1000, "AttackRange": 100, "Speed": 100,
                "HousingSpace": 1, "ProductionBuilding": "Siege Workshop", "PreferedTargetBuildingClass": "Town Hall" })),
            "Hitter": entity(json!({ "Hitpoints": 100000, "DPS": 10, "AttackSpeed": 1000, "AttackRange": 100, "Speed": 0,
                "HousingSpace": 1, "SpecialAbilities": "EveryThird", "SpecialAbilitiesLevel": "1" })),
            "Bomber": entity(json!({ "Hitpoints": 310, "DPS": 51, "AttackSpeed": 1000, "AttackRange": 40, "Speed": 200,
                "HousingSpace": 1, "SpecialAbilities": "LastWords", "SpecialAbilitiesLevel": "1" }))
        },
        "heroes": {
            "King": leveled(vec![
                json!({ "RequiredHeroTavernLevel": 1, "Hitpoints": 500, "DPS": 50, "AttackSpeed": 1000, "AttackRange": 100, "Speed": 200,
                    "HousingSpace": 25, "ItemSlotCount": 2, "GroundTargets": true }),
                json!({ "RequiredHeroTavernLevel": 12, "Hitpoints": 1000, "DPS": 100 }),
                json!({ "RequiredHeroTavernLevel": 13, "Hitpoints": 9999, "DPS": 999 })]),
            "Warden": entity(json!({ "RequiredHeroTavernLevel": 1, "Hitpoints": 800, "DPS": 50, "AttackSpeed": 1000, "AttackRange": 300,
                "Speed": 200, "HousingSpace": 25, "ItemSlotCount": 2, "HasAltMode": true, "AltModeFlying": true, "AltAttackRange": 700 })),
            "Queen": entity(json!({ "RequiredHeroTavernLevel": 1, "Hitpoints": 700, "DPS": 80, "AttackSpeed": 750, "AttackRange": 500, "Speed": 240, "HousingSpace": 25 })),
            "Champion": entity(json!({ "RequiredHeroTavernLevel": 1, "Hitpoints": 900, "DPS": 90, "AttackSpeed": 1000, "AttackRange": 100, "Speed": 240, "HousingSpace": 25 })),
            "Prince": entity(json!({ "RequiredHeroTavernLevel": 1, "Hitpoints": 600, "DPS": 70, "AttackSpeed": 1000, "AttackRange": 300, "Speed": 240, "HousingSpace": 25 }))
        },
        "equipment": {
            "Vial": leveled(vec![
                json!({ "AllowedCharacters": "King;", "RequiredBlacksmithLevel": 1, "HitPoints": 100, "DPS": 25, "AttackSpeedPercentage": 25,
                    "HealOnActivation": 300, "MainAbilities": "KingRage", "MainAbilityLevels": "1" }),
                json!({ "RequiredBlacksmithLevel": 10, "HitPoints": 200, "DPS": 50 }),
                json!({ "RequiredBlacksmithLevel": 11, "HitPoints": 300, "DPS": 75 })]),
            "Boots": entity(json!({ "AllowedCharacters": "King;", "RequiredBlacksmithLevel": 1, "MainAbilities": "Boots Aura", "MainAbilityLevels": "1" })),
            "Puppet": entity(json!({ "AllowedCharacters": "King;", "RequiredBlacksmithLevel": 1, "MainAbilities": "KingSummon", "MainAbilityLevels": "1" })),
            "Old": entity(json!({ "AllowedCharacters": "King;", "RequiredBlacksmithLevel": 1, "Deprecated": true })),
            "Gem": entity(json!({ "AllowedCharacters": "Warden;", "RequiredBlacksmithLevel": 1, "MainAbilities": "WardenPulse", "MainAbilityLevels": "1" })),
            "Tome": entity(json!({ "AllowedCharacters": "Warden;", "RequiredBlacksmithLevel": 1, "HitPoints": 50 }))
        },
        "pets": {
            "Owl": entity(json!({ "LaboratoryLevel": 1, "Hitpoints": 500, "DPS": 40, "AttackSpeed": 1000, "AttackRange": 100, "Speed": 250 })),
            "Yak": entity(json!({ "LaboratoryLevel": 1, "Hitpoints": 1500, "DPS": 60, "AttackSpeed": 1000, "AttackRange": 100, "Speed": 200 }))
        },
        "spells": {
            "Rage": entity(json!({ "HousingSpace": 2, "HitTimeMS": 400, "Radius": 500, "NumberOfHits": 10, "TimeBetweenHitsMS": 300,
                "DamageBoostPercent": 150, "SpeedBoost": 20 })),
            "Lightning": entity(json!({ "HousingSpace": 1, "Damage": 1000, "Radius": 200, "NumberOfHits": 1, "TimeBetweenHitsMS": 100 }))
        },
        "referenced": {
            "special_abilities": {
                "KingRage": entity(json!({ "ActiveAfterPlayerInput": true, "MaxActivations": 1, "DeactivateAfterTime": 5000, "BoostDamagePercentage": 50 })),
                "KingSummon": entity(json!({ "ActiveAfterPlayerInput": true, "MaxActivations": 1, "DeactivateAfterTime": 1,
                    "SpawnedTroop": "Barbarian", "TroopCount": 4 })),
                "WardenPulse": entity(json!({ "ActiveWhileAlive": true, "ActivationCooldown": 1000, "MaxActivations": 3, "DeactivateAfterTime": 1 })),
                "EveryThird": entity(json!({ "ActiveAfterNumHits": 3, "DeactivateAfterTime": 1 })),
                "LastWords": entity(json!({ "ActiveOnDeath": true, "DeactivateAfterTime": 1 }))
            },
            "spells": {
                "Boots Aura": entity(json!({ "Radius": 300, "NumberOfHits": 4000, "TimeBetweenHitsMS": 400, "SpeedBoost": 10 }))
            },
            "characters": {},
            "projectiles": {}
        }
    })
}

pub fn data() -> GameData {
    GameData::from_value(export()).unwrap()
}

/// The fixture export changed by `patch` (add rows for a track's tests).
pub fn data_with(patch: impl FnOnce(&mut Value)) -> GameData {
    let mut v = export();
    patch(&mut v);
    GameData::from_value(v).unwrap()
}

/// The fixture plus Huts (1 HP) and a hidden building, the Secret, with a Lightning (1000 damage) that reaches the
/// whole map: one cast fells every Hut at once and leaves the Gold Mines (50000 HP) and the unrevealed Secret standing.
pub fn strike_data() -> GameData {
    data_with(|v| {
        v["buildings"]["Hut"] = entity(json!({ "BuildingClass": "Other", "Width": 2, "Hitpoints": 1 }));
        v["buildings"]["Secret"] = entity(json!({ "BuildingClass": "Defense", "Width": 2, "Hitpoints": 1, "Hidden": true }));
        v["spells"]["Lightning"]["levels"][0]["Radius"] = json!(10000);
    })
}

/// `counted` buildings on a 3-tile grid, 14 to a row: `felled` Huts, then Gold Mines, the last one the Secret.
pub fn strike_base(felled: usize, counted: usize) -> Value {
    assert!(felled < counted);
    let name = |i: usize| if i < felled { "hut" } else if i + 1 == counted { "secret" } else { "gold-mine" };
    Value::Array((0..counted).map(|i| json!({ "defId": name(i), "x": 3 * (i % 14), "y": 3 * (i / 14) })).collect())
}

/// The plan action casting strike_data's Lightning on the map's centre at `tick`.
pub fn strike(tick: i64) -> Value {
    json!({ "type": "cast", "tick": tick, "spell": "Lightning", "x": 22.0, "y": 22.0 })
}

pub fn layout(objects: Value) -> Layout {
    serde_json::from_value(json!({ "name": "test", "buildings": objects })).unwrap()
}

pub fn plan(v: Value) -> Plan {
    serde_json::from_value(v).unwrap()
}

/// A battle on `objects` with `plan` scheduled.
pub fn battle(data: &GameData, objects: Value, p: Value) -> Battle {
    let mut b = Battle::new(data, &layout(objects)).unwrap();
    b.schedule(data, &plan(p)).unwrap();
    b
}

pub fn run(data: &GameData, objects: Value, p: Value) -> Outcome {
    battle(data, objects, p).run()
}

/// Step until the battle reaches tick `t` (or ends).
pub fn step_to(b: &mut Battle, t: i64) {
    while b.tick < t && !b.finished() {
        b.step();
    }
}

pub fn died(events: &[Event], troop: &str) -> Vec<i64> {
    events.iter().filter_map(|e| match e {
        Event::TroopDied { tick, troop: t, .. } if t == troop => Some(*tick),
        _ => None,
    }).collect()
}

/// (tick, ended) of every start and end of an ability.
pub fn ability_events(events: &[Event], ability: &str) -> Vec<(i64, bool)> {
    events.iter().filter_map(|e| match e {
        Event::Ability { tick, ability: a, ended, .. } if a == ability => Some((*tick, *ended)),
        _ => None,
    }).collect()
}

/// Ticks an ability started.
pub fn starts(events: &[Event], ability: &str) -> Vec<i64> {
    ability_events(events, ability).into_iter().filter(|e| !e.1).map(|e| e.0).collect()
}

pub fn deployed(events: &[Event], troop: &str) -> Vec<(i64, usize)> {
    events.iter().filter_map(|e| match e {
        Event::Deployed { tick, troop: t, id } if t == troop => Some((*tick, *id)),
        _ => None,
    }).collect()
}
