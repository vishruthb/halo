//! review_fixes track: what a piercing shot's hit carries (a defending unit's hero multiplier and frost, a building's
//! HeroDamageMultiplier), how WakeUpSpace weighs what comes onto the field (spells, heroes, pets, Clan Castle troops),
//! a defending hero held by its WakeUpSpace, and the clone-healer global read as a healer's choice of patient. Rows
//! are added to the synthetic export in tests/common; the globals carry their 18.600.7 values; expected numbers are
//! worked out by hand in the comments.
//!
//! Units: a tile is 512 position units, a tick 16 ms (ms_to_ticks truncates), ranges are hundredths of a tile, hit
//! points are hundredths (1000 HP -> 100_000) and damage per hit is DPS x AttackSpeed / 10 hundredths. `step_to(b, t)`
//! runs ticks 0..t-1.

mod common;

use cocsim::battle::Battle;
use cocsim::data::GameData;
use cocsim::geom::{dist2, isqrt};
use common::*;
use serde_json::{json, Value};

fn number(v: i64) -> Value {
    json!({ "levels": [{ "NumberValue": v }] })
}

/// A troop row: stationary, 100000 HP, `housing`, and extra columns.
fn post(housing: i64, extra: Value) -> Value {
    let mut row = json!({ "Hitpoints": 100_000, "DPS": 1, "AttackSpeed": 1000, "AttackRange": 40, "Speed": 0, "HousingSpace": housing });
    for (k, v) in extra.as_object().unwrap() {
        row[k] = v.clone();
    }
    entity(row)
}

/// The fixture with the track's rows; `patch` changes them further.
fn data_patched(patch: impl FnOnce(&mut Value)) -> GameData {
    data_with(|v| {
        let g = &mut v["globals"];
        // The housing-cost multipliers as 18.600.7 has them.
        g["UNIT_HOUSING_COST_MULTIPLIER"] = number(100);
        g["SPELL_HOUSING_COST_MULTIPLIER"] = number(500);
        g["HERO_HOUSING_COST_MULTIPLIER"] = number(100);
        g["ALLIANCE_UNIT_HOUSING_COST_MULTIPLIER"] = number(0);
        g["PET_HOUSING_COST_MULTIPLIER"] = number(0);
        g["USE_SMARTER_HEALER"] = json!({ "levels": [{ "BooleanValue": true }] });
        g["CLONE_HEALER_WEIGHT_PERCENT"] = number(40);
        v["army"]["camp_housing"] = json!(60);
        let b = &mut v["buildings"];
        // A sleeping defense: WakeUpSpace 10 (patched per test), WakeUpSpeed 1125 ms = 70 ticks (the Eagle's).
        b["Sentry"] = entity(json!({ "BuildingClass": "Defense", "Width": 3, "BuildingW": 2, "Hitpoints": 5000, "DPS": 10,
            "AttackSpeed": 1000, "AttackRange": 500, "GroundTargets": true, "WakeUpSpace": 10, "WakeUpSpeed": 1125 }));
        // A Firespitter-like piercing defense: 100 DPS x 1000 ms = 10_000 a shot to the first two troops (MaxHitObjects
        // 2) within 0.5 tiles of its line, HeroDamageMultiplier 200.
        b["Spitter"] = entity(json!({ "BuildingClass": "Defense", "Width": 3, "BuildingW": 2, "Hitpoints": 5000, "DPS": 100,
            "AttackSpeed": 1000, "AttackRange": 1600, "GroundTargets": true, "Projectile": "Spit", "PenetratingProjectile": true,
            "PenetratingRadius": 50, "PenetratingExtraRange": 100, "HeroDamageMultiplier": 200 }));
        b["Guarded Hall"] = entity(json!({ "BuildingClass": "Town Hall", "Width": 4, "BuildingW": 3, "Hitpoints": 100000,
            "HousesGuardians": true }));
        v["guardians"] = json!({
            "Logger": entity(json!({ "ActivationRadius": 16, "CharacterDatas": "Guardian Logger", "CharacterLevels": "1",
                "SpawnAmounts": "1", "LeapDistance": 3, "LeapTimeMS": 750 }))
        });
        let t = &mut v["troops"];
        t["Dummy"] = post(1, json!({}));
        t["Heavy"] = post(1, json!({ "HealerWeight": 5, "AttackRange": 200, "AttackCount": 1 }));
        t["Light"] = post(1, json!({ "HealerWeight": 3 }));
        t["Medic"] = entity(json!({ "Hitpoints": 500, "DPS": -50, "AttackSpeed": 700, "AttackRange": 450, "Speed": 200,
            "HousingSpace": 1, "IsFlying": true, "GroundTargets": true }));
        // The King stands where he is put (the Speed of the first level holds for every level).
        v["heroes"]["King"]["levels"][0]["Speed"] = json!(0);
        v["pets"]["Yak"]["levels"][0]["HousingSpace"] = json!(20);
        v["spells"]["Clone"] = entity(json!({ "HousingSpace": 1, "Radius": 300, "NumberOfHits": 1, "TimeBetweenHitsMS": 100,
            "DuplicateHousing": 48, "DuplicateLifetime": 1600 }));
        let r = &mut v["referenced"];
        r["projectiles"]["Spit"] = entity(json!({ "Speed": 1500, "DontTrackTarget": true, "MaxHitObjects": 2 }));
        r["projectiles"]["Log"] = entity(json!({ "Speed": 420, "DontTrackTarget": true, "MaxHitObjects": 0 }));
        // The Town Hall Logger at 100 DPS x 2500 ms = 25_000 a log, with a hero multiplier and a frost on hit that the
        // real row does not have, to show that a log's hits carry them.
        r["characters"]["Guardian Logger"] = entity(json!({ "AttackRange": 700, "AttackSpeed": 2500, "CoolDownOverride": 1300,
            "DPS": 100, "GroundTargets": true, "AirTargets": true, "Hitpoints": 12000, "MaxSearchRadiusForDefender": 1400,
            "Speed": 100, "HousingSpace": 25, "Projectile": "Log", "PenetratingProjectile": true, "PenetratingRadius": 180,
            "PenetratingExtraRange": 600, "Pushback": 150, "HeroDamageMultiplier": 200, "FrostOnHitPercent": 50,
            "FrostOnHitTime": 1000 }));
        patch(v);
    })
}

fn data() -> GameData {
    data_patched(|_| {})
}

fn deploy(tick: i64, troop: &str, x: f64, y: f64) -> Value {
    json!({ "type": "deploy", "tick": tick, "troop": troop, "x": x, "y": y })
}

fn lost(b: &Battle, t: usize) -> i64 {
    b.troop_max_hp(t) - b.troops[t].hp
}

fn frosted(b: &Battle, t: usize) -> i64 {
    b.troops[t].status().map_or(0, |s| s.frost.at(b.tick))
}

// ---- F4: a piercing shot's hits ----

#[test]
fn a_defending_units_log_takes_its_rows_hero_multiplier_and_frost_on_every_troop_it_hits() {
    // The hall's centre is (22, 22); the King at (22, 12.5) and a Dummy half a tile behind him wake the Logger (16
    // tiles), which leaps 3 tiles toward the King and throws at him. One log (logs come 2500 ms = 156 ticks apart) hits
    // both: 25_000 on the Dummy and, at HeroDamageMultiplier 200, 50_000 on the King; FrostOnHitPercent 50 holds on
    // both. Before the fix a log's hits left out the row's multiplier and frost: 25_000 each, no frost.
    let data = data();
    let plan = json!({ "army": { "troops": { "Dummy": 1 }, "heroes": [{ "name": "King" }] }, "actions": [
        { "type": "deploy_hero", "tick": 0, "hero": "King", "x": 22.0, "y": 12.5 }, deploy(0, "Dummy", 22.0, 12.0)] });
    let mut b = battle(&data, json!([{ "defId": "guarded-hall", "x": 20, "y": 20, "mode": "logger" }]), plan);
    step_to(&mut b, 1);
    let king = b.hero_unit("King").unwrap();
    let dummy = 1 - king;
    while b.tick < 1_000 && (lost(&b, 0) == 0 || lost(&b, 1) == 0) {
        b.step();
    }
    assert_eq!((lost(&b, dummy), lost(&b, king)), (25_000, 50_000));
    assert_eq!((frosted(&b, dummy), frosted(&b, king)), (50, 50));
}

#[test]
fn a_piercing_defenses_shot_takes_its_hero_damage_multiplier() {
    // The Spitter's centre is (11.5, 11.5); the King stands 8 tiles north on its column, a Dummy 0.3 tiles behind him.
    // The King is the nearer: its shot passes through both (MaxHitObjects 2), 10_000 on the Dummy and 20_000 on the
    // King at HeroDamageMultiplier 200. Before the fix the piercing path dropped the multiplier: 10_000 each.
    let data = data();
    let plan = json!({ "army": { "troops": { "Dummy": 1 }, "heroes": [{ "name": "King" }] }, "actions": [
        { "type": "deploy_hero", "tick": 0, "hero": "King", "x": 11.5, "y": 3.5 }, deploy(0, "Dummy", 11.5, 3.2)] });
    let mut b = battle(&data, json!([{ "defId": "spitter", "x": 10, "y": 10 }]), plan);
    step_to(&mut b, 1);
    let king = b.hero_unit("King").unwrap();
    let dummy = 1 - king;
    while b.tick < 300 && (lost(&b, 0) == 0 || lost(&b, 1) == 0) {
        b.step();
    }
    assert_eq!((lost(&b, dummy), lost(&b, king)), (10_000, 20_000));
}

// ---- F6: what WakeUpSpace counts ----

#[test]
fn a_cast_spell_counts_five_times_its_housing_toward_wake_up_space() {
    // WakeUpSpace 10 (1000 hundredths). Lightning (1 housing) at tick 5 counts 1 x SPELL_HOUSING_COST_MULTIPLIER 500
    // = 5: still asleep. Rage (2 housing) at tick 20 adds 10: awake WakeUpSpeed 70 ticks later, at 90. Counting spells
    // at their housing (3) or not at all (the earlier reading) it never wakes.
    let data = data();
    let mut b = battle(&data, json!([{ "defId": "sentry", "x": 2, "y": 2 }]), json!({
        "army": { "spells": { "Lightning": 1, "Rage": 1 } },
        "actions": [{ "type": "cast", "tick": 5, "spell": "Lightning", "x": 30.0, "y": 30.0 },
            { "type": "cast", "tick": 20, "spell": "Rage", "x": 30.0, "y": 30.0 }]
    }));
    step_to(&mut b, 20);
    assert_eq!(b.buildings[0].awake_at, i64::MAX, "a 1-housing spell is 5 of the 10");
    step_to(&mut b, 21);
    assert_eq!(b.buildings[0].awake_at, 90);
}

#[test]
fn clan_castle_troops_and_pets_count_nothing_toward_wake_up_space() {
    // WakeUpSpace 26. The King (25 at HERO_HOUSING_COST_MULTIPLIER 100) comes at tick 0 with the Yak (20 housing at
    // PET_HOUSING_COST_MULTIPLIER 0): 25. Two Clan Castle Giants (10 housing at ALLIANCE_UNIT_HOUSING_COST_MULTIPLIER 0)
    // at tick 10: still 25. A Dummy (1) at tick 20 makes 26: awake at 20 + 70 = 90. Had the castle troops counted (the
    // earlier reading) it would wake at 10 + 70 = 80; had the pet, at 0 + 70 = 70.
    let data = data_patched(|v| v["buildings"]["Sentry"]["levels"][0]["WakeUpSpace"] = json!(26));
    let mut b = battle(&data, json!([{ "defId": "sentry", "x": 2, "y": 2 }]), json!({
        "army": { "troops": { "Dummy": 1 }, "heroes": [{ "name": "King", "pet": "Yak" }], "cc_troops": { "Giant": 2 } },
        "actions": [{ "type": "deploy_hero", "tick": 0, "hero": "King", "x": 34.0, "y": 34.0 },
            { "type": "deploy_cc", "tick": 10, "x": 34.0, "y": 30.0 }, deploy(20, "Dummy", 30.0, 34.0)]
    }));
    step_to(&mut b, 20);
    assert_eq!(b.troops.len(), 4, "King, Yak and two Giants on the field");
    assert_eq!(b.buildings[0].awake_at, i64::MAX);
    step_to(&mut b, 21);
    assert_eq!(b.buildings[0].awake_at, 90);
}

// ---- F7: a defending hero's WakeUpSpace (and the PatrolRadius warning) ----

#[test]
fn a_defending_hero_with_wake_up_space_holds_until_it_wakes() {
    // The Warden's banner at (20, 20) puts him at (21, 21), with the export's WakeUpSpace 1 and WakeUpSpeed 792 ms
    // (49 ticks). A Dummy 1.5 tiles off at tick 0 is the 1 housing: he wakes at 49, finds the Dummy in his 3-tile
    // range and hits a full interval (1000 ms = 62 ticks) later: 50 DPS x 1000 ms = 5_000 at tick 111. Awake from
    // tick 0 he would have hit at 62.
    let data = data_patched(|v| {
        let w = &mut v["heroes"]["Warden"]["levels"][0];
        w["WakeUpSpace"] = json!(1);
        w["WakeUpSpeed"] = json!(792);
        w["GroundTargets"] = json!(true);
        w["PatrolRadius"] = json!(200);
    });
    let mut b = battle(&data, json!([{ "defId": "hero-banner", "x": 20, "y": 20, "mode": "warden" }]),
        json!({ "actions": [deploy(0, "Dummy", 22.5, 21.0)] }));
    // His PatrolRadius is not simulated (rules note HERO_ALERT_RADIUS_IS_DEFENSIVE), and the battle says so.
    assert!(b.warnings.contains(&"not simulated: Warden PatrolRadius on defense (it waits at its banner) (1x)".to_string()), "{:?}", b.warnings);
    let home = b.defenders[0].pos;
    step_to(&mut b, 111);
    assert_eq!(lost(&b, 0), 0, "hit before he woke");
    assert_eq!(b.defenders[0].pos, home);
    step_to(&mut b, 112);
    assert_eq!(lost(&b, 0), 5_000);
}

// ---- F5: CLONE_HEALER_WEIGHT_PERCENT as a healer's choice ----

#[test]
fn a_smarter_healer_weighs_a_clone_copy_at_clone_healer_weight_percent() {
    // A Heavy (HealerWeight 5, AttackCount 1) beside a mine is cloned at tick 40; the original's one hit at tick 62
    // spends it, and its copy (put down at 40) hits only at 102. The Medic comes at tick 70, midway between the copy
    // (10 tiles west) and a Light (HealerWeight 3, 10 tiles east): the copy weighs 5 x 40% = 2 against the Light's 3,
    // so it flies east. Were a copy weighed as its original (5), it would fly west.
    let data = data();
    let mut b = battle(&data, json!([{ "defId": "gold-mine", "x": 11, "y": 4 }]), json!({
        "army": { "troops": { "Heavy": 1, "Light": 1, "Medic": 1 }, "spells": { "Clone": 1 } },
        "actions": [deploy(0, "Heavy", 10.0, 5.5), deploy(0, "Light", 30.0, 5.5),
            { "type": "cast", "tick": 40, "spell": "Clone", "x": 10.0, "y": 5.5 }, deploy(70, "Medic", 20.0, 5.5)]
    }));
    step_to(&mut b, 70);
    assert!(!b.troops[0].alive, "the original Heavy spent its one attack");
    assert!(b.troops[2].alive, "the copy is still on the field");
    let medic = b.troops.len();
    step_to(&mut b, 100);
    let at = b.troops[medic].pos;
    assert!(at.x > 20 * 512, "the Medic went west, to the copy: {at:?}");
    let light = b.troops[1].pos;
    assert!(isqrt(dist2(at, light)) < 10 * 512);
}
