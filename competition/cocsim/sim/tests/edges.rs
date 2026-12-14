//! Rules at the edges of the battle on the synthetic export in tests/common: when a battle ends, units that do not
//! open the Clan Castle, reduced damage to storages, bunkers that are trained troops, defending units no route
//! reaches, and plans with deploys off the map or past the time limit. Every row is made up; expected ticks and damage
//! are worked out by hand in the comments. Units: 1 tick = 16 ms; hit points in hundredths.

mod common;

use cocsim::battle::{Event, Outcome};
use cocsim::rules::BATTLE_TICKS;
use common::*;
use serde_json::{json, Value};

fn edge_data() -> cocsim::data::GameData {
    data_with(|v| {
        let b = &mut v["buildings"];
        b["Clan Castle"] = entity(json!({ "BuildingClass": "Other", "Width": 3, "Hitpoints": 6000 }));
        b["Gold Storage"] = entity(json!({ "BuildingClass": "Resource", "Width": 3, "Hitpoints": 2000, "MaxStoredGold": 1000 }));
        b["Town Hall"]["levels"][0]["MaxStoredGold"] = json!(1000);
        let t = &mut v["troops"];
        // 100 DPS x 1000 ms = 10000 hundredths a hit.
        t["Smasher"] = entity(json!({ "Hitpoints": 1000, "DPS": 100, "AttackSpeed": 1000, "AttackRange": 40, "Speed": 200, "HousingSpace": 1 }));
        t["Mite"] = entity(json!({ "Hitpoints": 1000, "DPS": 100, "AttackSpeed": 1000, "AttackRange": 40, "Speed": 200, "HousingSpace": 1,
            "DoesNotOpenCC": true, "DamageReductionToStorages": 50 }));
        t["Medic"] = entity(json!({ "Hitpoints": 310, "DPS": -50, "AttackSpeed": 1000, "AttackRange": 300, "Speed": 200, "HousingSpace": 1 }));
        // A healer that leaves a unit behind (as the Druid leaves its Bear) is never harmless; it heals 1000 HP a hit.
        t["Druid"] = entity(json!({ "Hitpoints": 310, "DPS": -1000, "AttackSpeed": 1000, "AttackRange": 300, "Speed": 200, "HousingSpace": 1,
            "SecondaryTroop": "Barbarian", "SecondaryTroopCnt": 0 }));
        t["Oven"] = entity(json!({ "Hitpoints": 1000, "AttackSpeed": 1600, "Speed": 0, "HousingSpace": 1,
            "BunkerTroops": "Barbarian", "BunkerTroopCount1": 3, "BunkerDegenerationTime": 8000 }));
        t["Brute"] = entity(json!({ "Hitpoints": 100000, "DPS": 10, "AttackSpeed": 1000, "AttackRange": 40, "Speed": 200, "HousingSpace": 1 }));
    })
}

fn deploys(list: Value) -> Value {
    json!({ "deploys": list })
}

fn hp_lost(out_hp: i64, max: i64) -> i64 {
    max - out_hp
}

#[test]
fn a_unit_that_does_not_open_the_castle_leaves_it_shut() {
    let data = edge_data();
    let objects = json!([{ "defId": "clan-castle", "x": 10, "y": 10, "troops": "1x0" }, { "defId": "gold-mine", "x": 30, "y": 30 }]);
    // Both land 3.5 tiles from the castle's centre (11.5, 11.5), well inside its 13-tile radius.
    let appears = |troop: &str| {
        let mut b = battle(&data, objects.clone(), deploys(json!([{ "tick": 0, "troop": troop, "x": 11.5, "y": 8.0 }])));
        step_to(&mut b, 60);
        b.defenders[0].appears
    };
    assert_eq!(appears("Mite"), None);
    // Any other troop lets the first castle troop out on the tick it is seen.
    assert!(appears("Smasher").is_some_and(|t| t <= 1), "{:?}", appears("Smasher"));
}

#[test]
fn damage_reduction_to_storages_cuts_hits_on_storages_but_not_the_town_hall() {
    let data = edge_data();
    let lost = |def_id: &str, troop: &str| {
        let mut b = battle(&data, json!([{ "defId": def_id, "x": 10, "y": 10 }]),
            deploys(json!([{ "tick": 0, "troop": troop, "x": 11.5, "y": 7.0 }])));
        step_to(&mut b, 400);
        hp_lost(b.buildings[0].hp, b.buildings[0].spec.hp)
    };
    // A plain hit is 10000; DamageReductionToStorages 50 leaves 5000 of it on a storage, the same number of hits.
    let (full, reduced) = (lost("gold-storage", "Smasher"), lost("gold-storage", "Mite"));
    assert!(full > 0 && full % 10_000 == 0, "{full}");
    assert_eq!(reduced * 2, full);
    // The Town Hall holds gold too, but takes the full hit (rules::STORAGE_REDUCTION_SPARES_TOWN_HALL).
    assert_eq!(lost("town-hall", "Mite"), lost("town-hall", "Smasher"));
}

#[test]
fn healers_left_alone_end_the_battle_but_a_healer_that_leaves_a_unit_does_not() {
    let data = edge_data();
    let mine = json!([{ "defId": "gold-mine", "x": 30, "y": 30 }]);
    // The Medic lands on tick 0; from then on nothing is queued and only a unit that can do no damage is left.
    let out: Outcome = run(&data, mine.clone(), deploys(json!([{ "tick": 0, "troop": "Medic", "x": 2.0, "y": 2.0 }])));
    assert_eq!(out.ticks, 1);
    // The Druid-like healer might still leave a unit, so the battle runs to the time limit.
    let out = run(&data, mine, deploys(json!([{ "tick": 0, "troop": "Druid", "x": 2.0, "y": 2.0 }])));
    assert_eq!(out.ticks, BATTLE_TICKS);
}

#[test]
fn healers_do_not_heal_each_other() {
    let data = edge_data();
    // Two Druids under an Archer Tower (centre (11.5, 11.5), range 10 tiles): 145 DPS x 500 ms = 7250 a shot every
    // 31 ticks from tick 0, so 31000 HP takes 5 shots: the nearer falls on 4 x 31 = 124, the other 5 shots later on
    // 124 + 5 x 31 = 279. Healing each other (1000 HP a second against 145) they would never fall.
    let out = run(&data, json!([{ "defId": "archer-tower", "x": 10, "y": 10 }, { "defId": "gold-mine", "x": 30, "y": 30 }]),
        deploys(json!([{ "tick": 0, "troop": "Druid", "x": 11.5, "y": 3.0 }, { "tick": 0, "troop": "Druid", "x": 12.5, "y": 3.0 }])));
    assert_eq!(died(&out.events, "Druid"), vec![124, 279]);
}

#[test]
fn a_trained_bunker_lets_out_its_troops_and_wears_away() {
    let data = edge_data();
    let out = run(&data, json!([{ "defId": "gold-mine", "x": 30, "y": 30 }]),
        deploys(json!([{ "tick": 0, "troop": "Oven", "x": 2.0, "y": 2.0 }])));
    // One Barbarian on its first turn and then one every AttackSpeed 1600 ms = 100 ticks, three in all; it loses its
    // 1000 HP evenly over BunkerDegenerationTime 8000 ms = 500 ticks and falls 500 ticks after its first turn.
    let out_ticks: Vec<i64> = deployed(&out.events, "Barbarian").iter().map(|d| d.0).collect();
    assert_eq!(out_ticks, vec![0, 100, 200]);
    assert_eq!(died(&out.events, "Oven"), vec![500]);
}

#[test]
fn a_troop_with_no_route_to_a_defending_unit_goes_back_to_buildings() {
    let data = edge_data();
    // The Queen's banner inside a closed ring of walls (12..=19); the Brute lands outside it, 2 tiles above the ring
    // and within the 7-tile retaliation radius of the Queen. A chase route never crosses walls, so it cannot reach
    // her: it drops her and walks to the Town Hall instead of standing under her fire.
    let mut objects: Vec<Value> = (12..=19).flat_map(|v| [(v, 12), (v, 19), (12, v), (19, v)]).collect::<std::collections::BTreeSet<_>>()
        .into_iter().map(|(x, y)| json!({ "defId": "wall", "x": x, "y": y })).collect();
    objects.push(json!({ "defId": "hero-banner", "x": 15, "y": 15, "mode": "queen" }));
    objects.push(json!({ "defId": "town-hall", "x": 32, "y": 8 }));
    let mut b = battle(&data, Value::Array(objects), deploys(json!([{ "tick": 0, "troop": "Brute", "x": 15.5, "y": 10.0 }])));
    let start = b.troops.first().map(|t| t.pos);
    step_to(&mut b, 240);
    let brute = &b.troops[0];
    assert_eq!(brute.foe, None);
    assert!(brute.pos.x > start.map_or(0, |p| p.x) + 5 * 512, "{:?} -> {:?}", start, brute.pos);
}

#[test]
fn deploys_off_the_map_or_past_the_time_limit_are_skipped_with_a_warning() {
    let data = edge_data();
    let finish = |p: Value| {
        let mut b = battle(&data, json!([{ "defId": "gold-mine", "x": 30, "y": 30 }]), p);
        step_to(&mut b, BATTLE_TICKS);
        b
    };
    // 1e9 tiles out: far past the deployable border (rules::MAP_BORDER_TILES).
    let b = finish(deploys(json!([{ "tick": 0, "troop": "Smasher", "x": 1.0e9, "y": 5.0 }])));
    assert!(b.warnings.iter().any(|w| w.contains("off the deployable ground")), "{:?}", b.warnings);
    assert!(!b.events.iter().any(|e| matches!(e, Event::Deployed { .. })));
    // It is dropped when the plan is scheduled; nothing else is queued, so the battle is over before its first tick
    // instead of waiting for the time limit.
    assert_eq!(b.tick, 0);
    let b = finish(deploys(json!([{ "tick": BATTLE_TICKS + 60, "troop": "Smasher", "x": 2.0, "y": 2.0 }])));
    assert!(b.warnings.iter().any(|w| w.contains("Smasher")), "{:?}", b.warnings);
    assert_eq!(b.tick, 0);
}
