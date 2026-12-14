//! Planner rules: drops stay legal, the army is preserved, and guessed hidden objects never cover visible buildings.

use cocsim::data::GameData;
use cocsim::layout::Layout;
use cocsim::plan::{self, DeployZone, Genome, Rng};
use serde_json::{json, Value};

fn entity(level: Value) -> Value {
    json!({ "count": 1, "max_level": 1, "levels": [level] })
}

fn data() -> GameData {
    GameData::from_value(json!({
        "buildings": {
            "Town Hall": entity(json!({ "BuildingClass": "Town Hall", "Width": 4, "Hitpoints": 1000 })),
            "Hidden Tesla": entity(json!({ "BuildingClass": "Defense", "Width": 2, "Hitpoints": 100, "Hidden": true }))
        },
        "traps": { "Bomb": entity(json!({ "Width": 1, "GroundTrigger": true })) },
        "troops": { "Dragon": entity(json!({ "Hitpoints": 100, "HousingSpace": 20, "IsFlying": true })) },
        "referenced": { "projectiles": {} },
        "globals": {}
    }))
    .unwrap()
}

fn layout(objects: Value) -> Layout {
    serde_json::from_value(json!({ "name": "t", "buildings": objects })).unwrap()
}

#[test]
fn drop_points_stop_at_the_red_zone() {
    let data = data();
    // Town Hall covers tiles 20..24 in both axes; the red zone adds one tile, so x = 19 is its left edge.
    let zone = DeployZone::new(&data, &layout(json!([{ "defId": "town-hall", "x": 20, "y": 20 }])));
    let (x, y) = zone.point(3.5); // middle of the left map edge, walking right
    assert_eq!(y, 22.0);
    assert!(zone.is_legal(x, y) && !zone.is_legal(x + 0.5, y));
    assert_eq!(x, 18.75);
    for k in 0..40 {
        let (x, y) = zone.point(k as f64 * 0.1);
        assert!(zone.is_legal(x, y), "illegal drop at {x}, {y}");
    }
}

#[test]
fn decoding_keeps_the_whole_army() {
    let data = data();
    let zone = DeployZone::new(&data, &layout(json!([])));
    let army = plan::parse_army("Dragon:17").unwrap();
    let mut rng = Rng::new(7);
    for _ in 0..50 {
        let genome = Genome((0..9).map(|_| rng.normal() * 3.0).collect());
        let plan = plan::decode(&genome, &army, 3, &zone);
        assert_eq!(plan.deploys.iter().map(|d| d.count).sum::<usize>(), 17);
        assert!(plan.deploys.iter().all(|d| (0..=plan::MAX_DROP_TICK as i64).contains(&d.tick)));
    }
}

#[test]
fn scouting_sees_defending_heroes_on_their_banners() {
    // A hero banner is no building, but the hero on it is in plain sight: the planner's guesses must fight it.
    let data = data();
    let base = layout(json!([{ "defId": "town-hall", "x": 20, "y": 20 }, { "defId": "hero-banner", "x": 10, "y": 10, "mode": "queen" },
                             { "defId": "bomb", "x": 1, "y": 1 }]));
    let scout = plan::scouted(&data, &base);
    let ids: Vec<&str> = scout.buildings.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(ids, vec!["town-hall", "hero-banner"]);
    assert_eq!(scout.buildings[1].mode.as_deref(), Some("queen"));
    assert_eq!(plan::hidden(&data, &base).len(), 1);
}

#[test]
fn guessed_traps_come_from_donors_and_move_off_visible_buildings() {
    let data = data();
    let base = layout(json!([{ "defId": "town-hall", "x": 20, "y": 20 }, { "defId": "bomb", "x": 1, "y": 1 },
                             { "defId": "hidden-tesla", "x": 5, "y": 5 }]));
    let scout = plan::scouted(&data, &base);
    assert_eq!(scout.buildings.len(), 1);
    assert_eq!(plan::hidden(&data, &base).len(), 2);
    // The donor's Town Hall is 4 tiles up and left of this one, so its objects shift by (+4, +4).
    let donor = layout(json!([{ "defId": "town-hall", "x": 16, "y": 16 }, { "defId": "bomb", "x": 17, "y": 17 },
                              { "defId": "bomb", "x": 26, "y": 26 }]));
    let guesses = plan::imagine(&data, &scout, &[plan::Donor::new(&data, &donor)], 1, &mut Rng::new(1));
    let added: Vec<(i64, i64)> = guesses[0].buildings[1..].iter().map(|p| (p.x, p.y)).collect();
    // The first bomb shifts under the Town Hall (tiles 20..24) and moves to the nearest free tile; the second only shifts.
    assert_eq!(added, vec![(19, 19), (30, 30)]);
}
