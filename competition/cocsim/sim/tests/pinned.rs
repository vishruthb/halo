//! Pinned troop-only battles: a small walled base on the synthetic export in tests/common, attacked by one troop
//! type at a time (ground melee, tank, wall breaker, flyer, defense hunter, healer with an escort). The numbers are
//! the simulator's own on this fixture, not hand-computed: they pin what a troop-only plan does, so a change to the
//! engine that moves any of them shows here and has to say why (and update the pin) in the same commit.

mod common;

use cocsim::battle::{Event, Outcome};
use common::*;
use serde_json::{json, Value};

fn pinned_data() -> cocsim::data::GameData {
    data_with(|v| {
        let b = &mut v["buildings"];
        b["Cannon"] = entity(json!({ "BuildingClass": "Defense", "Width": 3, "BuildingW": 2, "Hitpoints": 1000,
            "DPS": 160, "AttackSpeed": 800, "AttackRange": 900, "GroundTargets": true }));
        b["Air Defense"] = entity(json!({ "BuildingClass": "Defense", "Width": 3, "BuildingW": 2, "Hitpoints": 1500,
            "DPS": 300, "AttackSpeed": 1000, "AttackRange": 1000, "AirTargets": true }));
        b["Elixir Storage"] = entity(json!({ "BuildingClass": "Resource", "Width": 3, "Hitpoints": 2000, "MaxStoredElixir": 1000 }));
        let t = &mut v["troops"];
        t["Balloon"] = entity(json!({ "Hitpoints": 1000, "DPS": 100, "AttackSpeed": 3000, "Speed": 130, "HousingSpace": 5,
            "IsFlying": true, "PreferedTargetBuildingClass": "Defense" }));
        t["Dragon"] = entity(json!({ "Hitpoints": 2000, "DPS": 150, "AttackSpeed": 1250, "AttackRange": 300, "Speed": 200,
            "HousingSpace": 20, "IsFlying": true, "DamageRadius": 30 }));
        t["Wall Breaker"] = entity(json!({ "Hitpoints": 170, "DPS": 126, "AttackSpeed": 1000, "AttackRange": 50, "Speed": 300,
            "HousingSpace": 2, "PreferedTargetBuildingClass": "Wall", "PreferedTargetDamageMod": 40, "AttackCount": 1 }));
        t["Healer"] = entity(json!({ "Hitpoints": 500, "DPS": -50, "AttackSpeed": 700, "AttackRange": 500, "Speed": 200,
            "HousingSpace": 14, "IsFlying": true, "DamageRadius": 200 }));
    })
}

/// A Town Hall at 20..24 inside a wall ring (17..=27), a Cannon and an Air Defense inside the ring, an Archer Tower
/// and two Elixir Storages outside it.
fn pinned_base() -> Value {
    let side = (17..=27).flat_map(|v| [(v, 17), (v, 27), (17, v), (27, v)]);
    let mut seen = std::collections::BTreeSet::new();
    let mut objects: Vec<Value> =
        side.filter(|c| seen.insert(*c)).map(|(x, y)| json!({ "defId": "wall", "x": x, "y": y })).collect();
    objects.extend([
        json!({ "defId": "town-hall", "x": 20, "y": 20 }),
        json!({ "defId": "cannon", "x": 19, "y": 24 }),
        json!({ "defId": "air-defense", "x": 23, "y": 18 }),
        json!({ "defId": "archer-tower", "x": 10, "y": 20 }),
        json!({ "defId": "elixir-storage", "x": 30, "y": 30 }),
        json!({ "defId": "elixir-storage", "x": 30, "y": 12 }),
    ]);
    Value::Array(objects)
}

/// (ticks, percent, stars, troops died, walls destroyed, last building destroyed tick).
fn pin(out: &Outcome) -> (i64, u32, u32, usize, usize, i64) {
    let died = out.events.iter().filter(|e| matches!(e, Event::TroopDied { .. })).count();
    let walls = out.events.iter().filter(|e| matches!(e, Event::Destroyed { building, .. } if building == "Wall")).count();
    let last = out.events.iter().filter_map(|e| if let Event::Destroyed { tick, .. } = e { Some(*tick) } else { None }).max().unwrap_or(-1);
    (out.ticks, out.percent, out.stars, died, walls, last)
}

fn attack(deploys: Value) -> (i64, u32, u32, usize, usize, i64) {
    pin(&run(&pinned_data(), pinned_base(), json!({ "deploys": deploys })))
}

#[test]
fn pinned_troop_only_battles() {
    // (ticks, percent, stars, troops died, walls destroyed, last building destroyed tick). The same at f57494e (before
    // the review fixes for DoesNotOpenCC, storages, healers, bunkers, unreachable foes and the bucket-queue flow
    // fields) and after them: none of those touches a plain troop-only battle. Routes that stopped favouring the cell
    // right of and below a border and the grid's first of equally cheap steps (rules ROUTE_START_ON_A_BORDER,
    // ROUTE_TIES_TOWARD_GOAL) moved the end of the four walker battles by 4 to 29 ticks, and with it the last building
    // destroyed in the two that destroy every building (2705 -> 2734, 3460 -> 3456); percent, stars, deaths and walls
    // did not change. Every drop here is on a tile corner.
    // The percent rounds up since rules::PERCENT_ROUNDS_UP (1 or 2 of the 6 counted buildings: 17 and 34, where it
    // read 16 and 33 floored).
    assert_eq!(attack(json!([{ "tick": 0, "troop": "Barbarian", "count": 20, "x": 22.0, "y": 8.0 }])), (2735, 100, 3, 7, 2, 2734));
    assert_eq!(attack(json!([{ "tick": 0, "troop": "Giant", "count": 4, "x": 8.0, "y": 22.0 }])), (1799, 17, 0, 4, 0, 1685));
    assert_eq!(attack(json!([{ "tick": 0, "troop": "Wall Breaker", "count": 2, "x": 22.0, "y": 14.0 },
        { "tick": 60, "troop": "Barbarian", "count": 14, "x": 22.0, "y": 12.0 }])), (3457, 100, 3, 11, 2, 3456));
    assert_eq!(attack(json!([{ "tick": 0, "troop": "Dragon", "count": 2, "x": 40.0, "y": 40.0 }])), (1806, 34, 0, 2, 0, 1311));
    assert_eq!(attack(json!([{ "tick": 0, "troop": "Balloon", "count": 4, "x": 5.0, "y": 5.0 }])), (1843, 17, 0, 4, 0, 1149));
    // The Healer outlives the Giants it heals; healers alone end the battle (rules::HEALERS_ALONE_END_THE_BATTLE).
    assert_eq!(attack(json!([{ "tick": 0, "troop": "Giant", "count": 2, "x": 22.0, "y": 40.0 },
        { "tick": 30, "troop": "Healer", "count": 1, "x": 22.0, "y": 41.0 }])), (3664, 17, 0, 2, 0, 2509));
}
