//! A base and its plan turned or mirrored together (eval::Sym: Layout::transformed, Sym::plan) play the same battle:
//! every unit's position (mapped back through the symmetry), hit points and target, every building's hit points, on
//! every tick. Each case puts a unit on a border between path cells, where the route code once took the cell right of
//! and below the border (rules ROUTE_START_ON_A_BORDER), gives a route equally cheap next cells, which it once chose
//! in grid order (rules ROUTE_TIES_TOWARD_GOAL), or pushes a troop from a shot that lands on it, which once sent it
//! toward +y (rules KNOCKBACK_IS_INSTANT). The synthetic export's numbers are made up.

use cocsim::battle::{Battle, Plan};
use cocsim::data::GameData;
use cocsim::eval::Sym;
use cocsim::geom::Pos;
use cocsim::layout::Layout;
use cocsim::path;
use cocsim::rules::TILE;
use serde_json::{json, Value};

fn entity(level: Value) -> Value {
    json!({ "count": 1, "max_level": 1, "levels": [level] })
}

fn data() -> GameData {
    GameData::from_value(json!({
        "buildings": {
            "Town Hall": entity(json!({ "BuildingClass": "Town Hall", "Width": 4, "BuildingW": 3, "Hitpoints": 3000 })),
            "Repair Hut": entity(json!({ "BuildingClass": "Worker", "Width": 2, "BuildingW": 1, "Hitpoints": 250,
                "DefenceTroopCharacter": "Defending Builder", "DefenceTroopCount": 1, "DefenceTroopLevel": 1 })),
            "Gold Mine": entity(json!({ "BuildingClass": "Resource", "Width": 3, "BuildingW": 3, "Hitpoints": 3000 })),
            "Wall": entity(json!({ "BuildingClass": "Wall", "Width": 1, "Hitpoints": 3000 })),
            "Pusher": entity(json!({ "BuildingClass": "Defense", "Width": 3, "BuildingW": 3, "Hitpoints": 5000, "DPS": 1,
                "AttackSpeed": 1000, "AttackRange": 1500, "DamageRadius": 100, "Pushback": 100, "PushbackHousingLimit": 3,
                "GroundTargets": true }))
        },
        "traps": {},
        "troops": {
            "Barbarian": entity(json!({ "GlobalID": 4000000, "Hitpoints": 3100, "DPS": 51, "AttackSpeed": 1000, "AttackRange": 40,
                "Speed": 200, "HousingSpace": 1 })),
            "Dummy": entity(json!({ "Hitpoints": 100000, "DPS": 1, "AttackSpeed": 1000, "AttackRange": 40, "Speed": 0, "HousingSpace": 1 }))
        },
        "heroes": {
            "Archer Queen": entity(json!({ "Hitpoints": 3000, "DPS": 30, "AttackSpeed": 750, "AttackRange": 500, "Speed": 300,
                "HousingSpace": 25, "GroundTargets": true, "AirTargets": true, "AlertRadius": 1300, "MaxSearchRadiusForDefender": 1000 }))
        },
        "spells": {},
        "referenced": {
            "characters": {
                "Defending Builder": entity(json!({ "AttackRange": 50, "AttackSpeed": 1000, "DPS": -20, "Hitpoints": 100000,
                    "Speed": 250 }))
            }
        }
    }))
    .unwrap()
}

/// A position under `sym`, in position units (exact: TILE is a power of two).
fn turned(sym: Sym, p: Pos) -> (i64, i64) {
    let t = TILE as f64;
    let (x, y) = sym.point(p.x as f64 / t, p.y as f64 / t);
    ((x * t).round() as i64, (y * t).round() as i64)
}

/// What the battle looks like now, positions moved back to the base as given.
fn state(b: &Battle, back: Sym) -> String {
    let troops = b.troops.iter().map(|t| format!("{} {:?} {} {:?} {:?}", t.spec.name, turned(back, t.pos), t.hp, t.target, t.foe));
    let defenders = b.defenders.iter().map(|d| format!("{} {:?} {} {}", d.spec.name, turned(back, d.pos), d.hp, d.alive));
    let buildings = b.buildings.iter().map(|x| x.hp.to_string());
    troops.chain(defenders).chain(buildings).collect::<Vec<_>>().join(" | ")
}

/// Plays `objects` and `plan` under every symmetry for `ticks` ticks and returns, for each symmetry that departs
/// from the base as given, the first tick at which it does and both states then; empty when all eight agree.
fn departures(objects: Value, plan: Value, ticks: i64) -> Vec<String> {
    let data = data();
    let layout: Layout = serde_json::from_value(json!({ "name": "sym", "buildings": objects })).unwrap();
    let plan: Plan = serde_json::from_value(plan).unwrap();
    let play = |sym: Sym| {
        let mut b = Battle::new(&data, &layout.transformed(&data, sym)).unwrap();
        b.schedule(&data, &sym.plan(&plan)).unwrap();
        let back = sym.inverse();
        let mut states = Vec::new();
        while b.tick < ticks && !b.finished() {
            states.push(state(&b, back));
            b.step();
        }
        states
    };
    let base = play(Sym::IDENTITY);
    assert!(base.len() as i64 >= ticks / 2, "the battle ended early ({} ticks)", base.len());
    Sym::all()
        .skip(1)
        .filter_map(|sym| {
            let other = play(sym);
            let at = (0..base.len().max(other.len())).find(|&k| base.get(k) != other.get(k))?;
            Some(format!("{} departs at tick {at}:\n  id:  {:?}\n  sym: {:?}", sym.name(), base.get(at), other.get(at)))
        })
        .collect()
}

#[test]
fn cells_at_a_point_on_a_border() {
    let c = path::cell_of(Pos { x: 5 * TILE + 100, y: 7 * TILE + 100 });
    assert_eq!(path::cells_at(Pos { x: 5 * TILE + 100, y: 7 * TILE + 100 }).collect::<Vec<_>>(), vec![c]);
    // A building's centre: the corner of four cells.
    let corner: Vec<usize> = path::cells_at(Pos { x: 5 * TILE, y: 7 * TILE }).collect();
    let right_below = path::cell_of(Pos { x: 5 * TILE, y: 7 * TILE });
    let side = path::SIDE;
    assert_eq!(corner, vec![right_below - side - 1, right_below - side, right_below - 1, right_below]);
    // On a vertical border: the cells left and right of it.
    assert_eq!(path::cells_at(Pos { x: 5 * TILE, y: 7 * TILE + 100 }).count(), 2);
}

#[test]
fn spots_turn_with_the_base() {
    // A spot's point is its cell's centre, or the border point itself; either way it turns with the grid.
    for p in [Pos { x: 5 * TILE + 100, y: 7 * TILE + 300 }, Pos { x: 5 * TILE, y: 7 * TILE }, Pos { x: 5 * TILE, y: 7 * TILE + 100 }] {
        let at = path::spot_center(path::spot_of(p));
        for sym in Sym::all() {
            let (x, y) = turned(sym, p);
            let moved = path::spot_center(path::spot_of(Pos { x, y }));
            assert_eq!(turned(sym, at), (moved.x, moved.y), "{p:?} under {}", sym.name());
        }
    }
    assert_eq!(path::spot_center(path::spot_of(Pos { x: 5 * TILE, y: 7 * TILE })), Pos { x: 5 * TILE, y: 7 * TILE });
}

#[test]
fn a_builder_leaves_its_hut_the_same_way_on_every_turn() {
    // The builder starts at its hut's centre (13, 13), the corner of four cells inside the hut, and walks out to repair
    // the Gold Mine the barbarians hit, which lies off every axis and diagonal of the hut.
    let objects = json!([
        { "defId": "repair-hut", "x": 12, "y": 12 },
        { "defId": "gold-mine", "x": 16, "y": 6 },
        { "defId": "town-hall", "x": 30, "y": 30 }
    ]);
    let plan = json!({ "deploys": [{ "tick": 0, "troop": "Barbarian", "count": 3, "x": 21.3, "y": 4.1 }] });
    let off = departures(objects, plan, 900);
    assert!(off.is_empty(), "{}", off.join("\n"));
}

#[test]
fn a_builder_steps_out_toward_the_building_it_repairs() {
    // The Gold Mine west of the hut spans the hut centre's row, so the open cells just west of the hut, above and
    // below that row, are equally far from it on the route's field: the builder takes the one nearer the mine's centre
    // (7.5, 13.5), below the row, on every turn (rules ROUTE_TIES_TOWARD_GOAL).
    let objects = json!([
        { "defId": "repair-hut", "x": 12, "y": 12 },
        { "defId": "gold-mine", "x": 6, "y": 12 },
        { "defId": "town-hall", "x": 30, "y": 30 }
    ]);
    let plan = json!({ "deploys": [{ "tick": 0, "troop": "Barbarian", "count": 3, "x": 2.2, "y": 17.9 }] });
    let off = departures(objects, plan, 900);
    assert!(off.is_empty(), "{}", off.join("\n"));
}

#[test]
fn walkers_round_a_wall_the_same_way_on_every_turn() {
    // Barbarians walk around a wall line and past building corners, where equally cheap routes and route lines through
    // cell corners are common.
    let mut objects = vec![
        json!({ "defId": "town-hall", "x": 20, "y": 20 }),
        json!({ "defId": "gold-mine", "x": 13, "y": 21 }),
        json!({ "defId": "gold-mine", "x": 26, "y": 14 }),
    ];
    objects.extend((16..=28).map(|x| json!({ "defId": "wall", "x": x, "y": 17 })));
    objects.extend((18..=27).map(|y| json!({ "defId": "wall", "x": 28, "y": y })));
    let plan = json!({ "deploys": [
        { "tick": 0, "troop": "Barbarian", "count": 2, "x": 31.7, "y": 9.2 },
        { "tick": 30, "troop": "Barbarian", "count": 2, "x": 9.4, "y": 30.6 },
        { "tick": 60, "troop": "Barbarian", "count": 2, "x": 35.2, "y": 33.1 }
    ] });
    let off = departures(Value::Array(objects), plan, 1500);
    assert!(off.is_empty(), "{}", off.join("\n"));
}

#[test]
fn walkers_dropped_on_corners_by_a_building_set_off_the_same_way_on_every_turn() {
    // Each barbarian is dropped on a tile corner a tile off one of the Gold Mine's sides, off the mine's centre lines.
    // Of the four cells at the corner, the two on the mine's side are equally low on the route's field (a straight
    // step from cells in reach of the mine); the barbarian sets off from the one nearer the mine's centre (21.5, 15.5)
    // on every turn (path::start_cell, rules ROUTE_START_ON_A_BORDER, ROUTE_TIES_TOWARD_GOAL). Taking the cell right of
    // and below the corner, or the grid's first of the two, gives a different start on some turns.
    let objects = json!([{ "defId": "gold-mine", "x": 20, "y": 14 }, { "defId": "town-hall", "x": 30, "y": 30 }]);
    let plan = json!({ "deploys": [
        { "tick": 0, "troop": "Barbarian", "x": 21.0, "y": 13.0 },
        { "tick": 0, "troop": "Barbarian", "x": 24.0, "y": 16.0 }
    ] });
    let off = departures(objects, plan, 900);
    assert!(off.is_empty(), "{}", off.join("\n"));
}

#[test]
fn a_walker_dropped_at_a_wall_s_foot_rounds_its_end_the_same_way_on_every_turn() {
    // The barbarian is dropped on a tile corner on the bottom edge of a wall line (10..15, 20..21), so the two cells
    // above it are wall, and walks along the wall's foot to its east end on the way to the Gold Mine beyond it (centre
    // (23.5, 13.5)). From the first cell past the end, the next cell straight on and the one diagonally up toward the
    // mine are equally cheap, and equally far from the barbarian, which stands on the border between their rows
    // (y = 21): it takes the one nearer the mine's centre on every turn (Grid::descend_with, rules
    // ROUTE_TIES_TOWARD_GOAL).
    let mut objects = vec![json!({ "defId": "gold-mine", "x": 22, "y": 12 }), json!({ "defId": "town-hall", "x": 30, "y": 30 })];
    objects.extend((10..=14).map(|x| json!({ "defId": "wall", "x": x, "y": 20 })));
    let plan = json!({ "deploys": [{ "tick": 0, "troop": "Barbarian", "x": 12.0, "y": 21.0 }] });
    let off = departures(Value::Array(objects), plan, 900);
    assert!(off.is_empty(), "{}", off.join("\n"));
}

#[test]
fn troops_chase_a_hero_on_its_banner_the_same_way_on_every_turn() {
    // The defending Archer Queen stands at her banner's centre (21, 21), a cell corner; barbarians that come near fight
    // her and have to walk round a Gold Mine to reach her, on routes to that corner.
    let objects = json!([
        { "defId": "hero-banner", "x": 20, "y": 20, "mode": "archer-queen" },
        { "defId": "gold-mine", "x": 22, "y": 15 },
        { "defId": "town-hall", "x": 34, "y": 34 }
    ]);
    let plan = json!({ "deploys": [{ "tick": 0, "troop": "Barbarian", "count": 4, "x": 23.6, "y": 12.3 }] });
    let off = departures(objects, plan, 900);
    assert!(off.is_empty(), "{}", off.join("\n"));
}

#[test]
fn a_troop_a_shot_lands_on_is_pushed_the_same_way_on_every_turn() {
    // The Pusher's shots land on the Dummy at once, so the Dummy stands on the impact point: it goes on the way the
    // shot came, away from the Pusher, a tile a shot.
    let objects = json!([{ "defId": "pusher", "x": 20, "y": 20 }, { "defId": "town-hall", "x": 34, "y": 34 }]);
    let plan = json!({ "deploys": [{ "tick": 0, "troop": "Dummy", "x": 17.3, "y": 14.6 }] });
    let off = departures(objects, plan, 300);
    assert!(off.is_empty(), "{}", off.join("\n"));
}

#[test]
fn a_route_onto_a_goal_point_s_diagonal_turns_with_the_base() {
    // Goal cells: within 2200 of g = (32.5, 32.5) tiles. From c = (35.75, 29.25), on g's diagonal and just outside, the
    // cells west and south are equally cheap goal cells (one straight step) and equally far from g, so g alone cannot
    // choose between them; a unit standing at `from` in c, nearer the south one, takes that one on every turn (rules
    // ROUTE_TIES_TOWARD_GOAL).
    let grid = path::Grid::new(0);
    let (g, from) = (Pos { x: 16640, y: 16640 }, Pos { x: 18420, y: 15090 });
    let mut seen = Vec::new();
    for sym in Sym::all() {
        let at = |p: Pos| {
            let (x, y) = turned(sym, p);
            Pos { x, y }
        };
        let (g, from) = (at(g), at(from));
        let field = grid.field(|p| cocsim::geom::dist2(p, g) <= 2200 * 2200, false);
        let start = path::start_cell(from, &field, g);
        let cells = grid.descend(&field, start, false, from, g);
        let back = sym.inverse();
        seen.push((sym.name(), cells.iter().map(|&c| turned(back, path::center_of(c))).collect::<Vec<_>>()));
    }
    assert_eq!(seen[0].1, vec![(18304, 15232)]);
    for (name, cells) in &seen {
        assert_eq!(cells, &seen[0].1, "under {name}");
    }
}
