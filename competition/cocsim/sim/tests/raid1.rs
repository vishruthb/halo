//! Rules raid1 settled (12 Dec 2026: a test battle on the slot-1 layout, a self-attack with 17 Dragons): a Town Hall
//! houses one guardian (rules::ONE_GUARDIAN_PER_TOWN_HALL), and the reported percent rounds up
//! (rules::PERCENT_ROUNDS_UP). raid1 stopped at 12%, so it did not settle what the 50% star and the hidden buildings'
//! 50% compare; those tests pin rules::DESTRUCTION_THRESHOLDS_EXACT as it is set (the exact fraction destroyed), and
//! fail if it is flipped.

mod common;

use cocsim::battle::{Battle, DefenderRole, Event, Outcome};
use cocsim::data::GameData;
use cocsim::rules;
use common::*;
use serde_json::{json, Value};

fn guardian(character: &str, skin: &str, banner: &str, radius: i64) -> Value {
    entity(json!({ "ActivationRadius": radius, "CharacterDatas": character, "CharacterLevels": "1", "DisplaySkin": skin,
        "BannerExportName": banner, "SpawnAmounts": "1", "LeapDistance": 3, "LeapTimeMS": 750 }))
}

/// The export's three guardians (entry, character, skin and banner names and radii as in 18.600.7, InfernoArtillery
/// the default) and a Town Hall that HousesGuardians.
fn data() -> GameData {
    data_with(|v| {
        v["buildings"]["Guarded Hall"] =
            entity(json!({ "BuildingClass": "Town Hall", "Width": 4, "BuildingW": 3, "Hitpoints": 1000, "HousesGuardians": true }));
        v["guardians"] = json!({
            "InfernoArtillery": guardian("Longshot", "RangedGuardian", "longshot_portrait", 20),
            "Logger": guardian("Guardian Logger", "LoggerGuardian", "logger_portrait", 16),
            "MeleeAreaaaa": guardian("Smasher", "MeleeGuardian", "smasher_portrait", 12),
        });
        v["guardians"]["InfernoArtillery"]["levels"][0]["isDefault"] = json!(true);
        for name in ["Longshot", "Guardian Logger", "Smasher"] {
            v["referenced"]["characters"][name] = entity(json!({ "Hitpoints": 10000, "DPS": 100, "AttackSpeed": 1000,
                "AttackRange": 100, "Speed": 200, "GroundTargets": true, "AirTargets": true, "HousingSpace": 25 }));
        }
    })
}

/// The guardian characters a Town Hall with this mode houses in a battle, and the battle's warnings.
fn housed(data: &GameData, mode: Option<&str>) -> (Vec<String>, Vec<String>) {
    let mut hall = json!({ "defId": "guarded-hall", "x": 20, "y": 20 });
    if let Some(m) = mode {
        hall["mode"] = json!(m);
    }
    let b = Battle::new(data, &layout(json!([hall]))).unwrap();
    (b.defenders.iter().filter(|d| d.role == DefenderRole::Guardian).map(|d| d.spec.name.clone()).collect(), b.warnings)
}

// ---- One guardian per Town Hall ----

#[test]
fn a_town_hall_without_a_mode_houses_only_the_default_longshot() {
    assert_eq!(housed(&data(), None), (vec!["Longshot".to_string()], vec![]));
}

#[test]
fn a_logger_town_hall_houses_only_the_logger() {
    // raid1's base: one figure on the roof, the Logger, and no Smasher all battle.
    assert_eq!(housed(&data(), Some("logger")), (vec!["Guardian Logger".to_string()], vec![]));
}

#[test]
fn a_smasher_town_hall_houses_only_the_smasher() {
    // No layout gives this mode yet; the hall takes the Smasher by its plain or table names, and alone.
    for mode in ["smasher", "MeleeGuardian"] {
        assert_eq!(housed(&data(), Some(mode)), (vec!["Smasher".to_string()], vec![]), "{mode}");
    }
}

#[test]
fn a_mode_names_a_guardian_by_any_of_its_names() {
    let data = data();
    let names = [
        ("InfernoArtillery", ["longshot", "Longshot", "InfernoArtillery", "RangedGuardian", "ranged", "longshot_portrait"]),
        ("Logger", ["logger", "Logger", "Guardian Logger", "guardian-logger", "LoggerGuardian", "logger_portrait"]),
        ("MeleeAreaaaa", ["smasher", "Smasher", "MeleeAreaaaa", "MeleeGuardian", "melee", "smasher-guardian"]),
    ];
    for (entry, modes) in names {
        for mode in modes {
            assert_eq!(data.guardian_named(mode).as_deref(), Some(entry), "{mode}");
        }
    }
    assert_eq!(data.guardian_named("guardian"), None);
    // A mode that names no guardian gets the default, with a warning.
    let (units, warnings) = housed(&data, Some("smash"));
    assert_eq!(units, ["Longshot"]);
    assert_eq!(warnings, ["Town Hall at (20, 20): no guardian for mode \"smash\", the default InfernoArtillery housed"]);
}

#[test]
fn the_switch_off_restores_the_smasher_beside_the_chosen_guardian() {
    let data = data();
    // ONE_GUARDIAN_PER_TOWN_HALL false: ALWAYS_HOUSED_GUARDIAN comes first, beside the mode's guardian or the default.
    let old = |mode| Battle::town_hall_guardians(&data, mode, Some(rules::ALWAYS_HOUSED_GUARDIAN)).0;
    assert_eq!(old(None), ["MeleeAreaaaa", "InfernoArtillery"]);
    assert_eq!(old(Some("logger")), ["MeleeAreaaaa", "Logger"]);
    assert_eq!(old(Some("smasher")), ["MeleeAreaaaa"]);
    // A battle houses what the rule gives with the switch as set.
    let also = (!rules::ONE_GUARDIAN_PER_TOWN_HALL).then_some(rules::ALWAYS_HOUSED_GUARDIAN);
    for mode in [None, Some("logger"), Some("smasher")] {
        let entries = Battle::town_hall_guardians(&data, mode, also).0;
        let characters: Vec<String> =
            entries.iter().map(|g| data.guardian(g).unwrap().text("CharacterDatas").unwrap().to_string()).collect();
        assert_eq!(housed(&data, mode).0, characters, "{mode:?}");
    }
}

// ---- Destruction percent and stars ----

#[test]
fn the_reported_percent_rounds_up() {
    // raid1: the first of its 94 counted buildings showed 2%, the eleventh 12%.
    assert_eq!(rules::destruction_percent(1, 94), 2);
    assert_eq!(rules::destruction_percent(11, 94), 12);
    assert_eq!(rules::destruction_percent(47, 94), 50);
    assert_eq!(rules::destruction_percent(47, 95), 50);
    assert_eq!(rules::destruction_percent(93, 94), 99);
    assert_eq!(rules::destruction_percent(94, 94), 100);
    assert_eq!((rules::destruction_percent(0, 94), rules::destruction_percent(0, 0)), (0, 0));
}

#[test]
fn the_half_star_needs_half_the_counted_buildings_whatever_the_percent_shows() {
    // DESTRUCTION_THRESHOLDS_EXACT as set: 47 of 95 is 49.47%, shown as 50, but no star; the 48th earns it. 47 of 94
    // is exactly half.
    assert_eq!(rules::stars(47, 95, false), 0);
    assert_eq!(rules::stars(48, 95, false), 1);
    assert_eq!((rules::stars(46, 94, false), rules::stars(47, 94, false)), (0, 1));
    // The Town Hall's star, and the third only with every counted building down (93 of 94 shows 99).
    assert_eq!((rules::stars(11, 94, true), rules::stars(93, 94, true), rules::stars(94, 94, true)), (1, 2, 3));
    assert_eq!(rules::stars(0, 0, false), 0);
}

#[test]
fn the_third_star_needs_every_counted_building_even_when_the_percent_shows_100() {
    // With more than 100 counted, 100 of 101 already shows 100%.
    assert_eq!(rules::destruction_percent(100, 101), 100);
    assert_eq!((rules::stars(100, 101, true), rules::stars(101, 101, true)), (2, 3));
}

#[test]
fn a_battle_at_47_of_95_shows_50_percent_with_no_star_and_the_hidden_building_still_hidden() {
    // One Lightning fells 47 of the 95 counted buildings: shown as 50%, but 49.47% earns no star, and hidden buildings
    // appear at 50% of the counted buildings (HIDDEN_BUILDING_APPEAR_DESTRUCTION_PERCENTAGE, 50 by default), so the
    // Secret stays hidden. The 48th does both.
    let data = strike_data();
    let revealed = |out: &Outcome| out.events.iter().filter(|e| matches!(e, Event::Revealed { .. })).count();
    for (felled, percent, stars, shown) in [(47, 50, 0, 0), (48, 51, 1, 1)] {
        let out = run(&data, strike_base(felled, 95), json!({ "army": { "spells": { "Lightning": 1 } }, "actions": [strike(1)] }));
        assert_eq!((out.percent, out.stars, revealed(&out)), (percent, stars, shown), "{felled} of 95");
    }
}
