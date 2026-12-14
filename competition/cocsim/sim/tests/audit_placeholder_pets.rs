//! Placeholder pets track (rules.rs "placeholder_pets hypotheses") on the synthetic export in tests/common: the six
//! IsPlaceholder pet abilities whose behaviour is the pet's own row, single-file chains (the Electro Owl's), a pet with
//! LeashLength 0 taking its master's target, the Mighty Yak's WallMovementCost and the Crow's negative leash. Every row
//! here is made up; expected values are worked out by hand in the comments.
//!
//! Units: a tile is 512 position units, a tick 16 ms (ms_to_ticks truncates), ranges are hundredths of a tile
//! (100 -> 512 units), damage per hit is DPS x AttackSpeed / 10 hundredths of a hit point (1 hp = 100).

mod common;

use cocsim::battle::Battle;
use common::*;
use serde_json::{json, Value};

/// A pet row: 500 HP, 40 DPS every 1000 ms (4000 hundredths a hit), range 100 (512 units), speed 250 (1280 units a
/// second), plus `extra` columns.
fn pet(extra: Value) -> Value {
    let mut row = json!({ "LaboratoryLevel": 1, "Hitpoints": 500, "DPS": 40, "AttackSpeed": 1000, "AttackRange": 100, "Speed": 250 });
    for (k, v) in extra.as_object().unwrap() {
        row[k] = v.clone();
    }
    entity(row)
}

/// A placeholder ability row as the export has them: active from placement for 1 ms, nothing else.
fn placeholder() -> Value {
    entity(json!({ "ActiveAfterPlaceCommand": true, "DeactivateAfterTime": 1, "MaxActivations": 1, "IsPlaceholder": true }))
}

/// The King (level 2: 1000 HP, 100 DPS every 1000 ms = 10000 hundredths a hit, range 512 units, speed 1024 units a
/// second) with `pet`, both put down at tile (x, y) at tick 0.
fn king_with(pet: &str, x: f64, y: f64) -> Value {
    json!({
        "army": { "heroes": [{ "name": "King", "pet": pet }] },
        "actions": [{ "type": "deploy_hero", "tick": 0, "hero": "King", "x": x, "y": y }]
    })
}

fn at(b: &Battle, x: i64, y: i64) -> usize {
    b.buildings.iter().position(|s| s.tile == (x, y)).unwrap_or_else(|| panic!("no building at ({x}, {y})"))
}

/// Gold mines (50000 hp = 5_000_000 hundredths, solid base the whole 3x3 footprint) at these tiles.
fn mines(tiles: &[(i64, i64)]) -> Value {
    Value::Array(tiles.iter().map(|&(x, y)| json!({ "defId": "gold-mine", "x": x, "y": y })).collect())
}

fn lost(b: &Battle, k: usize) -> i64 {
    5_000_000 - b.buildings[k].hp
}

#[test]
fn row_carried_pet_placeholders_are_not_warned_about() {
    // The Owl carries ElectrowlPlaceholderAbility, which rules::ROW_CARRIED_PLACEHOLDERS lists; the Bird carries a
    // placeholder that is not listed. Both abilities start at placement (tick 0) and do nothing.
    let data = data_with(|v| {
        v["pets"]["Owl"] = pet(json!({ "SpecialAbilities": "ElectrowlPlaceholderAbility", "SpecialAbilitiesLevel": "1" }));
        v["pets"]["Bird"] = pet(json!({ "SpecialAbilities": "BirdPlaceholderAbility", "SpecialAbilitiesLevel": "1" }));
        let a = &mut v["referenced"]["special_abilities"];
        a["ElectrowlPlaceholderAbility"] = placeholder();
        a["BirdPlaceholderAbility"] = placeholder();
    });
    let mut b = battle(&data, mines(&[(20, 20)]), king_with("Owl", 17.0, 21.5));
    step_to(&mut b, 10);
    assert_eq!(starts(&b.events, "ElectrowlPlaceholderAbility"), vec![0]);
    assert!(!b.warnings.iter().any(|w| w.contains("IsPlaceholder")), "{:?}", b.warnings);

    let mut b = battle(&data, mines(&[(20, 20)]), king_with("Bird", 17.0, 21.5));
    step_to(&mut b, 10);
    assert_eq!(starts(&b.events, "BirdPlaceholderAbility"), vec![0]);
    assert!(b.warnings.iter().any(|w| w == "not simulated: Bird ability BirdPlaceholderAbility (IsPlaceholder: behaviour in client code)"),
        "{:?}", b.warnings);
}

/// The Electro Owl's chain columns (depth 2, factor 1, 3 tiles, 20% less a hop, 128 ms = 8 ticks a hop).
fn owl_chain() -> Value {
    json!({ "ChainAttackDepth": 2, "ChainAttackFactor": 1, "ChainAttackDistance": 300, "ChainAttackDamageReductionPercent": 20,
        "ChainAttackDelay": 128 })
}

#[test]
fn a_single_file_chain_hits_depth_objects_the_first_included() {
    // The Owl's attack "bounces once" (rules::SINGLE_FILE_CHAIN_DEPTH_COUNTS_FIRST_TARGET): depth 2 is its target and
    // one hop. Mines at tiles 20, 24 and 28 on row 20: each mine's base is 2.5 tiles from the previous one's centre,
    // inside the 3-tile chain. The Owl (LeashLength 0, so the King's target, rules::PET_ZERO_LEASH_TAKES_MASTERS_TARGET)
    // and the King both attack the first mine; only the Owl's chain reaches the others: 4000 less 20% = 3200 on the
    // second mine an attack, nothing on the third (the old reading, depth = hops, gave it 2560 an attack).
    let mut row = owl_chain();
    row["LeashLength"] = json!(0);
    row["IsFlying"] = json!(true);
    let data = data_with(|v| v["pets"]["Owl"] = pet(row));
    let mut b = battle(&data, mines(&[(20, 20), (24, 20), (28, 20)]), king_with("Owl", 17.0, 21.5));
    let m = [at(&b, 20, 20), at(&b, 24, 20), at(&b, 28, 20)];
    let mut second = Vec::new();
    while b.tick < 600 {
        let before = lost(&b, m[1]);
        b.step();
        if lost(&b, m[1]) != before {
            second.push(lost(&b, m[1]) - before);
        }
    }
    assert!(second.len() >= 5, "{second:?}");
    assert!(second.iter().all(|&d| d == 3_200), "{second:?}");
    assert_eq!(lost(&b, m[2]), 0);
}

#[test]
fn an_electro_dragon_chain_hits_five_and_a_fanning_chain_still_counts_hops() {
    let data = data_with(|v| {
        let t = &mut v["troops"];
        // Electro Dragon-like: depth 5, factor 1 ("chain-linking up to 5 different targets"). An ability makes it an
        // extended unit, whose hits the hits track takes (the real Electro Dragon has ElectroDragonOnDeath).
        let mut zap = json!({ "Hitpoints": 100000, "DPS": 100, "AttackSpeed": 1000, "AttackRange": 100, "Speed": 200,
            "HousingSpace": 1, "SpecialAbilities": "Spark", "SpecialAbilitiesLevel": "1", "ChainAttackDepth": 5,
            "ChainAttackFactor": 1, "ChainAttackDistance": 300, "ChainAttackDamageReductionPercent": 20, "ChainAttackDelay": 128 });
        t["Zapper"] = entity(zap.clone());
        // Super Wizard-like: depth 1, factor 2 fans out once from its target (rules::ATTACK_CHAIN_DEPTH_IS_HOPS).
        zap["ChainAttackDepth"] = json!(1);
        zap["ChainAttackFactor"] = json!(2);
        t["Fanner"] = entity(zap);
        v["referenced"]["special_abilities"]["Spark"] = entity(json!({ "ActiveOnDeath": true, "DeactivateAfterTime": 1 }));
    });
    // Six mines in a row, 4 tiles apart: from (17, 21.5) the Zapper reaches the first one's base (1.5 tiles away)
    // after walking 0.5 tile. Its first attack: 10000, then 8000, 6400, 5120, 4096 one hop (8 ticks) after another;
    // the sixth mine is never reached.
    let row: Vec<(i64, i64)> = (0..6).map(|k| (20 + 4 * k, 20)).collect();
    let mut b = battle(&data, mines(&row), json!({ "deploys": [{ "tick": 0, "troop": "Zapper", "x": 17.0, "y": 21.5 }] }));
    let m: Vec<usize> = row.iter().map(|&(x, y)| at(&b, x, y)).collect();
    let mut first = None;
    while first.is_none() {
        b.step();
        if lost(&b, m[0]) > 0 {
            first = Some(b.tick);
        }
    }
    // A fifth hop would land 40 ticks after the first hit; the next attack comes 62 ticks after it.
    step_to(&mut b, first.unwrap() + 50);
    let got: Vec<i64> = m.iter().map(|&k| lost(&b, k)).collect();
    assert_eq!(got, [10_000, 8_000, 6_400, 5_120, 4_096, 0]);

    // Fanning: the mines at (24, 20) and (20, 24) have their bases 2.5 tiles from the target's centre (21.5, 21.5), so
    // both take 8000; the one at (24, 24) is 2.5 x sqrt 2 = 3.5 tiles off and is not hit.
    let tiles = [(20, 20), (24, 20), (20, 24), (24, 24)];
    let mut b = battle(&data, mines(&tiles), json!({ "deploys": [{ "tick": 0, "troop": "Fanner", "x": 17.0, "y": 21.5 }] }));
    let m: Vec<usize> = tiles.iter().map(|&(x, y)| at(&b, x, y)).collect();
    while lost(&b, m[0]) == 0 {
        b.step();
    }
    let t = b.tick + 8;
    step_to(&mut b, t);
    let got: Vec<i64> = m.iter().map(|&k| lost(&b, k)).collect();
    assert_eq!(got, [10_000, 8_000, 8_000, 0]);
}

#[test]
fn a_pet_with_no_leash_and_no_favourite_takes_its_masters_target() {
    // The King prefers town halls here. From tile (14, 14) = 7168 the Town Hall's base (tiles 4.5..7.5 = 2304..3840) is
    // (7168 - 3840) x sqrt 2 = 4706 away and the mine's (tiles 20..23 = 10240..11776) (10240 - 7168) x sqrt 2 = 4344:
    // both within the flying Owl's 1000 (5120 units) of him. LeashLength 0 and no favourite class: the Owl takes the
    // King's target, the hall, though the mine is nearer (rules::PET_ZERO_LEASH_TAKES_MASTERS_TARGET).
    let data = data_with(|v| {
        v["heroes"]["King"]["levels"][0]["PreferedTargetBuildingClass"] = json!("Town Hall");
        v["pets"]["Owl"] = pet(json!({ "LeashLength": 0, "AttackRange": 1000, "IsFlying": true }));
        // The same pet with a leash of its own keeps to the nearest building within it.
        v["pets"]["Kite"] = pet(json!({ "LeashLength": 50, "AttackRange": 1000, "IsFlying": true }));
    });
    let objects = json!([{ "defId": "town-hall", "x": 4, "y": 4 }, { "defId": "gold-mine", "x": 20, "y": 20 }]);
    let mut b = battle(&data, objects.clone(), king_with("Owl", 14.0, 14.0));
    let (hall, mine) = (at(&b, 4, 4), at(&b, 20, 20));
    b.step();
    assert_eq!((b.troops[0].target, b.troops[1].target), (Some(hall), Some(hall)));
    // The Owl is already in reach: its first hit comes one interval (1000 ms = 62 ticks) after reaching it, 4000
    // hundredths on the hall's 100_000; the mine is never touched.
    step_to(&mut b, 63);
    assert_eq!(b.buildings[hall].hp, 100_000 - 4_000);
    step_to(&mut b, 300);
    assert_eq!(lost(&b, mine), 0);

    let mut b = battle(&data, objects, king_with("Kite", 14.0, 14.0));
    b.step();
    assert_eq!((b.troops[0].target, b.troops[1].target), (Some(hall), Some(mine)));
}

#[test]
fn a_pet_with_a_wall_movement_cost_breaks_through_walls_its_master_walks_round() {
    // A line of walls on column 18, rows 19..=24, between the King at tile (14, 21.5) and the mine at (20, 20). The
    // King's route goes round the end of the line (a few tiles more walking, against WALL_COST_BASE's 10 tiles for a
    // wall), so no wall is in his way and the pet's first choice (rules::PET_BREAKS_MASTERS_WALL) is empty. The mine's
    // base is 6 tiles from him, inside the pets' 581 + 100 leash. The Yak's WallMovementCost 64 makes a wall cost it
    // 0.64 tiles of walking (rules::PET_WALL_MOVEMENT_COST_REPLACES_WALL_COST): its route to the mine goes through the
    // line and it attacks the wall there first, 4000 x DamageMultiplierPercent 2000 / 100 = 80_000 a hit on the wall's
    // 100_000. The same row without WallMovementCost walks round, as the King does.
    let yak = json!({ "LeashLength": 581, "DamageMultiplierPercent": 2000, "DamageMultiplierTarget": "Wall", "WallMovementCost": 64 });
    let mut ox = yak.clone();
    ox.as_object_mut().unwrap().remove("WallMovementCost");
    let data = data_with(|v| {
        v["pets"]["Yak"] = pet(yak);
        v["pets"]["Ox"] = pet(ox);
    });
    let mut objects = vec![json!({ "defId": "gold-mine", "x": 20, "y": 20 })];
    objects.extend((19..=24).map(|y| json!({ "defId": "wall", "x": 18, "y": y })));
    let objects = Value::Array(objects);

    let mut b = battle(&data, objects.clone(), king_with("Yak", 14.0, 21.5));
    b.step();
    assert_eq!(b.troops[0].wall, None, "the King walks round the line");
    let mine = at(&b, 20, 20);
    assert_eq!(b.troops[1].target, Some(mine));
    let wall = b.troops[1].wall.expect("the Yak's route crosses the line");
    assert!(b.buildings[wall].spec.is_wall());
    let mut hp = vec![b.buildings[wall].hp];
    while b.buildings[wall].alive && b.tick < 600 {
        b.step();
        if b.buildings[wall].hp != *hp.last().unwrap() {
            hp.push(b.buildings[wall].hp);
        }
    }
    assert_eq!(hp, [100_000, 20_000, -60_000]);
    assert!(!b.warnings.iter().any(|w| w.contains("WallMovementCost")), "{:?}", b.warnings);

    let mut b = battle(&data, objects, king_with("Ox", 14.0, 21.5));
    b.step();
    assert_eq!((b.troops[1].target, b.troops[1].wall), (Some(mine), None));
    step_to(&mut b, 600);
    assert!(b.buildings.iter().filter(|s| s.spec.is_wall()).all(|s| s.alive && s.hp == 100_000));
}

#[test]
fn a_negative_leash_keeps_the_crow_near_its_master() {
    // Crow-like: Resource first, 5x on resources, AttackRange 800 (4096 units), LeashLength -100 (-512): it takes
    // buildings whose base lies within 4096 - 512 = 3584 units (7 tiles) of its master (rules::PET_NEGATIVE_LEASH_IS_FREE
    // false). The King lands at tile (8, 21.5) = (4096, 11008).
    let data = data_with(|v| {
        v["pets"]["Crow"] = pet(json!({ "LeashLength": -100, "AttackRange": 800, "IsFlying": true,
            "PreferedTargetBuildingClass": "Resource", "PreferedTargetDamageMod": 5 }));
    });
    // A Town Hall at (11, 20) (base 11.5..14.5 tiles, 3.5 tiles = 1792 units from him) and the only resource, a mine at
    // (30, 20), 22 tiles off: the Crow takes the hall, not the mine across the map, and deals its plain 4000 there.
    let objects = json!([{ "defId": "town-hall", "x": 11, "y": 20 }, { "defId": "gold-mine", "x": 30, "y": 20 }]);
    let mut b = battle(&data, objects, king_with("Crow", 8.0, 21.5));
    let (hall, mine) = (at(&b, 11, 20), at(&b, 30, 20));
    b.step();
    assert_eq!(b.troops[1].target, Some(hall));
    step_to(&mut b, 63);
    assert_eq!(b.buildings[hall].hp, 100_000 - 4_000);
    assert_eq!(lost(&b, mine), 0);

    // A mine at (14, 20): its base (tiles 14..17) is 6 tiles = 3072 units from him, inside the 3584. The Crow, in range
    // where it lands, takes it before the hall and hits it one interval (62 ticks) later for 4000 x 5 = 20000; the King,
    // which walks 3072 - 512 = 2560 units first, has not hit it yet.
    let objects = json!([{ "defId": "town-hall", "x": 4, "y": 20 }, { "defId": "gold-mine", "x": 14, "y": 20 }]);
    let mut b = battle(&data, objects, king_with("Crow", 8.0, 21.5));
    let mine = at(&b, 14, 20);
    b.step();
    assert_eq!(b.troops[1].target, Some(mine));
    step_to(&mut b, 63);
    assert_eq!(lost(&b, mine), 20_000);
}
