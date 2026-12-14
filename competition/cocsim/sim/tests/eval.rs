//! Evaluation harness on synthetic fixtures: symmetries of the grid and of layouts, checksums, near-copy leakage
//! checks, the suite builder, the scoring protocol and the bootstrap statistics.

mod common;

use cocsim::battle::{Battle, Plan};
use cocsim::data::GameData;
use cocsim::eval::{self, BaseRef, Case, Cluster, Policy, PoolDir, Row, Runner, Suite, SuiteSpec, Sym};
use cocsim::layout::{Layout, GRID};
use cocsim::plan::{self, DeployZone, Rng};
use serde_json::{json, Value};
use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};

fn entity(level: Value) -> Value {
    json!({ "count": 1, "max_level": 1, "levels": [level] })
}

fn data() -> GameData {
    GameData::from_value(data_value()).unwrap()
}

fn data_value() -> Value {
    json!({
        "buildings": {
            "Town Hall": entity(json!({ "BuildingClass": "Town Hall", "Width": 4, "BuildingW": 3, "Hitpoints": 1000 })),
            "Wall": entity(json!({ "BuildingClass": "Wall", "Width": 1, "Hitpoints": 1000 })),
            "Archer Tower": entity(json!({ "BuildingClass": "Defense", "Width": 3, "BuildingW": 2, "Hitpoints": 1800,
                "DPS": 145, "AttackSpeed": 500, "AttackRange": 1000, "GroundTargets": true, "AirTargets": true })),
            "Gold Mine": entity(json!({ "BuildingClass": "Resource", "Width": 3, "BuildingW": 2, "Hitpoints": 800 })),
            "Clan Castle": entity(json!({ "BuildingClass": "Army", "Width": 3, "BuildingW": 2, "Hitpoints": 1500 })),
            "Hidden Tesla": entity(json!({ "BuildingClass": "Defense", "Width": 2, "BuildingW": 1, "Hitpoints": 1000,
                "Hidden": true, "TriggerRadius": 600, "DPS": 100, "AttackSpeed": 600, "AttackRange": 700,
                "GroundTargets": true, "AirTargets": true })),
            "Sweeper": entity(json!({ "BuildingClass": "Defense", "Width": 2, "Hitpoints": 1000, "AttackSpeed": 5000,
                "CoolDownOverride": 4800, "AttackRange": 1500, "MinAttackRange": 100, "AirTargets": true, "Projectile": "Sweep Wave",
                "ShockwavePushStrength": 400, "ShockwaveArcLength": 700, "ShockwaveExpandRadius": 250, "TargetingConeAngle": 105 }))
        },
        "traps": { "Bomb": entity(json!({ "Width": 1, "GroundTrigger": true, "TriggerRadius": 150, "Damage": 400,
            "DamageRadius": 300, "ActionFrame": 24, "MinTriggerHousingLimit": 1 })) },
        "troops": {
            "Barbarian": entity(json!({ "Hitpoints": 310, "DPS": 51, "AttackSpeed": 1000, "AttackRange": 40, "Speed": 200,
                "HousingSpace": 1, "TriggersTraps": true })),
            "Air Dummy": entity(json!({ "Hitpoints": 100000, "DPS": 1, "AttackSpeed": 1000, "AttackRange": 40, "Speed": 0,
                "HousingSpace": 1, "IsFlying": true }))
        },
        "referenced": { "projectiles": { "Sweep Wave": entity(json!({ "Speed": 600 })) } },
        "globals": {}
    })
}

fn layout(objects: Value) -> Layout {
    serde_json::from_value(json!({ "name": "t", "buildings": objects })).unwrap()
}

fn plan_of(deploys: Value) -> Plan {
    serde_json::from_value(json!({ "deploys": deploys })).unwrap()
}

fn placements(l: &Layout) -> Vec<(String, i64, i64, Option<i64>)> {
    l.buildings.iter().map(|p| (p.id.clone(), p.x, p.y, p.facing)).collect()
}

/// A small base with every footprint size, a facing, a trap, a hidden building and an id the export lacks.
fn mixed_base() -> Layout {
    layout(json!([
        { "defId": "town-hall", "x": 20, "y": 18 }, { "defId": "archer-tower", "x": 5, "y": 30 },
        { "defId": "sweeper", "x": 33, "y": 7, "facing": 45 }, { "defId": "hidden-tesla", "x": 12, "y": 12 },
        { "defId": "bomb", "x": 26, "y": 25 }, { "defId": "wall", "x": 0, "y": 0 }, { "defId": "wall", "x": 43, "y": 17 },
        { "defId": "hero-banner", "x": 40, "y": 40, "mode": "archer-queen" }, { "defId": "mystery-hut", "x": 9, "y": 2 },
        { "defId": "gold-mine", "x": 41, "y": 0 }
    ]))
}

// ---------------------------------------------------------------------------------------------------------------
// Symmetries

#[test]
fn the_eight_symmetries_form_a_group() {
    let all: Vec<Sym> = Sym::all().collect();
    assert_eq!(all.len(), 8);
    for &a in &all {
        assert_eq!(a.compose(Sym::IDENTITY), a);
        assert_eq!(Sym::IDENTITY.compose(a), a);
        assert_eq!(a.compose(a.inverse()), Sym::IDENTITY);
        assert_eq!(a.inverse().compose(a), Sym::IDENTITY);
        for &b in &all {
            for &c in &all {
                assert_eq!(a.compose(b).compose(c), a.compose(b.compose(c)), "associative");
            }
            // Composition matches applying one after the other.
            let (x, y) = (7.25, -2.5);
            let (bx, by) = b.point(x, y);
            assert_eq!(a.point(bx, by), a.compose(b).point(x, y));
        }
    }
    // The quarter turn generates the rotations; reflections undo themselves.
    let r90 = Sym::new(1).unwrap();
    let turns: HashSet<Sym> = (0..4).scan(Sym::IDENTITY, |s, _| { *s = r90.compose(*s); Some(*s) }).collect();
    assert_eq!(turns.len(), 4);
    for k in 4..8 {
        let s = Sym::new(k).unwrap();
        assert_eq!(s.inverse(), s);
    }
    assert!(Sym::new(8).is_err());
}

#[test]
fn quarter_turn_moves_the_top_left_corner_to_the_top_right() {
    let r90 = Sym::new(1).unwrap();
    assert_eq!(r90.grid_point(0, 0), (GRID, 0));
    // A 4-wide square at the top-left corner ends up in the top-right corner.
    assert_eq!(r90.tile(0, 0, 4), (GRID - 4, 0));
    // A 3-wide square at (5, 30): its moved square spans x 44-33..44-30, y 5..8.
    assert_eq!(r90.tile(5, 30, 3), (11, 5));
    // Mirror left-right keeps y.
    assert_eq!(Sym::new(4).unwrap().tile(5, 30, 3), (36, 30));
}

#[test]
fn footprints_stay_on_the_grid_and_come_back_under_the_inverse() {
    for s in Sym::all() {
        for w in 1..=4 {
            for x in 0..=GRID - w {
                for y in 0..=GRID - w {
                    let (tx, ty) = s.tile(x, y, w);
                    assert!((0..=GRID - w).contains(&tx) && (0..=GRID - w).contains(&ty), "{s:?} w {w} ({x}, {y}) -> ({tx}, {ty})");
                    assert_eq!(s.inverse().tile(tx, ty, w), (x, y));
                    // The footprint's centre moves like a point.
                    let c = s.point(x as f64 + w as f64 / 2.0, y as f64 + w as f64 / 2.0);
                    assert_eq!(c, (tx as f64 + w as f64 / 2.0, ty as f64 + w as f64 / 2.0));
                }
            }
        }
    }
}

#[test]
fn facings_turn_with_the_grid() {
    // rules::facing_vector: degrees clockwise from -y. A clockwise quarter turn adds 90.
    let r90 = Sym::new(1).unwrap();
    for f in (0..360).step_by(45) {
        assert_eq!(r90.facing(f), (f + 90) % 360);
        assert_eq!(Sym::new(2).unwrap().facing(f), (f + 180) % 360);
        // Mirror left-right turns east (90) into west (270) and keeps north and south.
        assert_eq!(Sym::new(4).unwrap().facing(f), (360 - f) % 360);
        // Mirror top-bottom keeps east and west.
        assert_eq!(Sym::new(5).unwrap().facing(f), (540 - f) % 360);
    }
    for a in Sym::all() {
        for b in Sym::all() {
            for f in (0..360).step_by(45) {
                assert_eq!(a.facing(b.facing(f)), a.compose(b).facing(f));
            }
        }
    }
}

#[test]
fn transformed_layouts_keep_every_object_and_compose() {
    let data = data();
    let base = mixed_base();
    for a in Sym::all() {
        let t = base.transformed(&data, a);
        assert_eq!(t.buildings.len(), base.buildings.len());
        for (p, q) in base.buildings.iter().zip(&t.buildings) {
            assert_eq!((&p.id, &p.mode, &p.troops), (&q.id, &q.mode, &q.troops));
            let w = eval::footprint(&data, &p.id);
            assert!((0..=GRID - w).contains(&q.x) && (0..=GRID - w).contains(&q.y), "{} at ({}, {})", q.id, q.x, q.y);
        }
        assert_eq!(placements(&t.transformed(&data, a.inverse())), placements(&base));
        for b in Sym::all() {
            assert_eq!(placements(&t.transformed(&data, b)), placements(&base.transformed(&data, b.compose(a))));
        }
    }
    // Footprints: Town Hall 4, Archer Tower 3, Sweeper and hero banner 2, wall, trap and unknown ids 1.
    let widths: Vec<i64> = base.buildings.iter().map(|p| eval::footprint(&data, &p.id)).collect();
    assert_eq!(widths, vec![4, 3, 2, 2, 1, 1, 1, 2, 1, 3]);
    let r90 = base.transformed(&data, Sym::new(1).unwrap());
    assert_eq!((r90.buildings[0].x, r90.buildings[0].y), (GRID - 18 - 4, 20));
    assert_eq!(r90.buildings[2].facing, Some(135));
}

#[test]
fn a_moved_plan_on_a_moved_base_plays_the_same_battle() {
    let data = data();
    let mut objects = vec![
        json!({ "defId": "town-hall", "x": 20, "y": 20 }), json!({ "defId": "archer-tower", "x": 12, "y": 13 }),
        json!({ "defId": "gold-mine", "x": 28, "y": 15 }), json!({ "defId": "gold-mine", "x": 15, "y": 27 }), json!({ "defId": "archer-tower", "x": 26, "y": 26 }),
    ];
    objects.extend((17..27).map(|x| json!({ "defId": "wall", "x": x, "y": 17 })));
    let base = layout(Value::Array(objects));
    let attack = plan_of(json!([{ "tick": 0, "troop": "Barbarian", "count": 6, "x": 21.0, "y": 8.5 },
                                { "tick": 90, "troop": "Barbarian", "count": 3, "x": 6.0, "y": 22.25 }]));
    let reference = eval::play(&data, &base, &attack, 0).unwrap().unwrap().0;
    assert!(reference.percent > 0 && reference.percent < 100, "a battle with something to lose: {}%", reference.percent);
    for s in Sym::all() {
        let o = eval::play(&data, &base.transformed(&data, s), &s.plan(&attack), 0).unwrap().unwrap().0;
        // Ties between equally near targets or path steps can break differently once the base turns, so the end
        // time may move by a few ticks; what was destroyed may not.
        assert_eq!((o.stars, o.percent), (reference.stars, reference.percent), "{}", s.name());
        assert!((o.ticks - reference.ticks).abs() <= 30, "{}: {} vs {} ticks", s.name(), o.ticks, reference.ticks);
    }
}

/// Distance in position units from a dummy flyer to where it started after `ticks`, near a sweeper.
fn swept(data: &GameData, base: &Layout, dummy: (f64, f64), ticks: i64) -> (i64, i64) {
    let mut battle = Battle::new(data, base).unwrap();
    battle.schedule(data, &plan_of(json!([{ "tick": 0, "troop": "Air Dummy", "x": dummy.0, "y": dummy.1 }]))).unwrap();
    for _ in 0..ticks {
        battle.step();
    }
    (battle.troops[0].pos.x, battle.troops[0].pos.y)
}

#[test]
fn a_turned_air_sweeper_still_faces_the_same_flyer() {
    let data = data();
    // Facing 0 points toward -y, where the dummy is; the wave pushes it 4 tiles further up.
    let base = layout(json!([{ "defId": "sweeper", "x": 10, "y": 10, "facing": 0 }, { "defId": "town-hall", "x": 30, "y": 30 }]));
    let start = (11.0, 5.5);
    let (x0, y0) = swept(&data, &base, start, 400);
    assert!(y0 < (5.5 * 512.0) as i64 - 1500, "pushed up: {y0}");
    for s in Sym::all() {
        let (sx, sy) = s.point(start.0, start.1);
        let (x, y) = swept(&data, &base.transformed(&data, s), (sx, sy), 400);
        let (ex, ey) = s.point(x0 as f64 / 512.0, y0 as f64 / 512.0);
        assert!((x - (ex * 512.0).round() as i64).abs() <= 2 && (y - (ey * 512.0).round() as i64).abs() <= 2, "{}: ({x}, {y})", s.name());
    }
    // Without turning the facing, a half-turned sweeper faces away and the dummy stays put.
    let half = Sym::new(2).unwrap();
    let mut wrong = base.transformed(&data, half);
    wrong.buildings[0].facing = Some(0);
    let (sx, sy) = half.point(start.0, start.1);
    assert_eq!(swept(&data, &wrong, (sx, sy), 400), ((sx * 512.0).round() as i64, (sy * 512.0).round() as i64));
}

// ---------------------------------------------------------------------------------------------------------------
// Checksums and near-copies

#[test]
fn sha256_matches_the_standard_vectors() {
    assert_eq!(eval::sha256(b""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
    assert_eq!(eval::sha256(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    assert_eq!(eval::sha256(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
               "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1");
    assert_eq!(eval::sha256(&vec![b'a'; 1_000_000]), "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0");
}

#[test]
fn jaccard_counts_shared_placements() {
    let mut ids = Default::default();
    let a = eval::cells(&layout(json!([{ "defId": "wall", "x": 1, "y": 1 }, { "defId": "wall", "x": 2, "y": 1 },
                                      { "defId": "bomb", "x": 3, "y": 3 }])), &mut ids);
    let b = eval::cells(&layout(json!([{ "defId": "wall", "x": 1, "y": 1 }, { "defId": "bomb", "x": 2, "y": 1 },
                                      { "defId": "bomb", "x": 3, "y": 3 }, { "defId": "bomb", "x": 3, "y": 3 }])), &mut ids);
    assert_eq!(b.len(), 3, "duplicates collapse");
    assert_eq!(eval::jaccard(&a, &a), 1.0);
    assert_eq!(eval::jaccard(&a, &b), 2.0 / 4.0);
    assert_eq!(eval::jaccard(&a, &[]), 0.0);
}

/// A pseudo-random base: a Town Hall, buildings and many walls, different for each seed.
fn random_base(seed: u64) -> Layout {
    let mut rng = Rng::new(seed);
    let mut taken = vec![false; (GRID * GRID) as usize];
    let mut objects = Vec::new();
    let mut put = |id: &str, w: i64, extra: Value, rng: &mut Rng| loop {
        let (x, y) = ((rng.next_u64() % (GRID - w + 1) as u64) as i64, (rng.next_u64() % (GRID - w + 1) as u64) as i64);
        let tiles: Vec<usize> = (y..y + w).flat_map(|ty| (x..x + w).map(move |tx| (ty * GRID + tx) as usize)).collect();
        if tiles.iter().all(|&t| !taken[t]) {
            tiles.iter().for_each(|&t| taken[t] = true);
            let mut o = json!({ "defId": id, "x": x, "y": y });
            if let (Value::Object(o), Value::Object(e)) = (&mut o, extra) {
                o.extend(e);
            }
            objects.push(o);
            return;
        }
    };
    put("town-hall", 4, json!({}), &mut rng);
    put("sweeper", 2, json!({ "facing": 90 }), &mut rng);
    put("clan-castle", 3, if seed % 2 == 1 { json!({ "troops": format!("{}x0", seed % 5 + 1) }) } else { json!({}) }, &mut rng);
    for _ in 0..6 {
        put("archer-tower", 3, json!({}), &mut rng);
        put("gold-mine", 3, json!({}), &mut rng);
        put("hidden-tesla", 2, json!({}), &mut rng);
        put("bomb", 1, json!({}), &mut rng);
    }
    for _ in 0..60 {
        put("wall", 1, json!({}), &mut rng);
    }
    layout(Value::Array(objects))
}

fn bref(source: &str, slug: &str) -> BaseRef {
    BaseRef { source: source.into(), slug: slug.into(), group: slug.into() }
}

#[test]
fn near_copies_are_found_under_any_symmetry() {
    let data = data();
    let eval_base = random_base(1);
    let unrelated = random_base(2);
    let turned = eval_base.transformed(&data, Sym::new(6).unwrap());
    // A near-copy: the turned base with a few walls moved.
    let mut edited = eval_base.transformed(&data, Sym::new(3).unwrap());
    for p in edited.buildings.iter_mut().filter(|p| p.id == "wall").take(5) {
        p.y = (p.y + 1) % GRID;
    }
    let train = [(bref("t", "turned"), &turned), (bref("t", "edited"), &edited), (bref("t", "unrelated"), &unrelated)];
    let targets = [("heldout".to_string(), bref("e", "base"), &eval_base)];
    let found = eval::near_copies(&data, &train, &targets, |_, _, _| false);
    let names: Vec<&str> = found.iter().map(|n| n.base.slug.as_str()).collect();
    assert_eq!(names, vec!["turned", "edited"]);
    assert_eq!(found[0].jaccard, 1.0);
    assert!(found[1].jaccard >= eval::NEAR_COPY && found[1].jaccard < 1.0);
    // The recorded symmetry maps the training base onto the eval base.
    for (n, l) in found.iter().zip([&turned, &edited]) {
        let mut ids = Default::default();
        let back = eval::cells(&l.transformed(&data, Sym::new(n.sym).unwrap()), &mut ids);
        assert_eq!((eval::jaccard(&back, &eval::cells(&eval_base, &mut ids)) * 1e4).round() / 1e4, n.jaccard);
    }
    // Without the symmetry search the turned copy is not caught.
    let mut ids = Default::default();
    assert!(eval::jaccard(&eval::cells(&turned, &mut ids), &eval::cells(&eval_base, &mut ids)) < eval::NEAR_COPY);
}

/// `base` with every object moved by (dx, dy) tiles, dropping what would leave the grid.
fn moved(data: &GameData, base: &Layout, dx: i64, dy: i64) -> Layout {
    let mut out = base.clone();
    out.buildings.retain(|p| (0..=GRID - eval::footprint(data, &p.id)).contains(&(p.x + dx)) && (0..=GRID - eval::footprint(data, &p.id)).contains(&(p.y + dy)));
    for p in &mut out.buildings {
        (p.x, p.y) = (p.x + dx, p.y + dy);
    }
    out
}

#[test]
fn near_copies_moved_by_some_tiles_are_found() {
    let data = data();
    let eval_base = random_base(1);
    // The design turned and moved three tiles: exact positions share almost nothing and buildings are too far apart
    // for the overlap test, but lining up the Town Halls finds it.
    let shifted = moved(&data, &eval_base.transformed(&data, Sym::new(2).unwrap()), 3, 0);
    // The same buildings each a tile or two off, with new walls (a redesign at another Town Hall level): only the
    // building overlap sees it.
    let mut redesign = moved(&data, &eval_base, 0, 1);
    let mut rng = Rng::new(9);
    for p in redesign.buildings.iter_mut() {
        if p.id == "wall" {
            (p.x, p.y) = ((rng.next_u64() % GRID as u64) as i64, (rng.next_u64() % GRID as u64) as i64);
        } else if p.id != "town-hall" && rng.next_u64() % 2 == 0 {
            p.x = (p.x + 1).min(GRID - eval::footprint(&data, &p.id));
        }
    }
    let unrelated: Vec<Layout> = (100..110).map(random_base).collect();
    let mut ids = Default::default();
    let exact = |l: &Layout, ids: &mut _| (0..8).map(|k| eval::jaccard(&eval::cells(&l.transformed(&data, Sym::new(k).unwrap()), ids), &eval::cells(&eval_base, ids))).fold(0.0, f64::max);
    assert!(exact(&shifted, &mut ids) < 0.2 && exact(&redesign, &mut ids) < 0.2, "exact positions miss both");
    let mut train = vec![(bref("t", "shifted"), &shifted), (bref("t", "redesign"), &redesign)];
    train.extend(unrelated.iter().enumerate().map(|(i, l)| (bref("t", &format!("u{i}")), l)));
    let targets = [("heldout".to_string(), bref("e", "base"), &eval_base)];
    let found = eval::near_copies(&data, &train, &targets, |_, _, _| false);
    let names: Vec<&str> = found.iter().map(|n| n.base.slug.as_str()).collect();
    assert_eq!(names, vec!["shifted", "redesign"]);
    // The half turn undoes the turn and turns the move into (-3, 0); the shift undoes that.
    assert_eq!((found[0].sym, found[0].shift), (2, [3, 0]));
    assert!(found[0].jaccard > 0.9);
    assert!(found[1].jaccard < eval::NEAR_COPY && found[1].overlap >= eval::NEAR_OVERLAP, "{:?}", found[1]);
}

#[test]
fn dev_takes_whole_groups_in_a_fixed_order() {
    let train: Vec<BaseRef> = (0..20)
        .map(|i| BaseRef { source: "m".into(), slug: format!("b{i:02}"), group: format!("g{}", i / 3) })
        .collect();
    let skip: HashSet<String> = ["g1".to_string()].into();
    let dev = eval::choose_dev(&train, 5, &skip);
    assert_eq!(dev, eval::choose_dev(&train, 5, &skip), "deterministic");
    assert!(dev.len() >= 5 && dev.len() < 5 + 3);
    let groups: HashSet<&str> = dev.iter().map(|b| b.group.as_str()).collect();
    assert!(!groups.contains("g1"));
    for g in groups {
        assert_eq!(dev.iter().filter(|b| b.group == g).count(), train.iter().filter(|b| b.group == g).count(), "whole group {g}");
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Suites and the protocol, end to end on synthetic layout folders

fn write(path: &Path, v: &Value) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, serde_json::to_string(v).unwrap()).unwrap();
}

fn layout_value(l: &Layout, slug: &str) -> Value {
    json!({ "slug": slug, "name": format!("secret name {slug}"), "buildings": eval::layout_json(l, "")["buildings"] })
}

/// Layout folders: main (8 train incl. a near-copy of a heldout base under a symmetry, 2 heldout), shift (2 train,
/// 2 heldout) and real (1 base).
fn fixture(dir: &Path) -> Vec<(String, String, Layout)> {
    let data = data();
    let _ = std::fs::remove_dir_all(dir);
    let mut all = Vec::new();
    let mut seed = 10;
    let mut add = |source: &str, split: &str, slug: &str, l: Option<Layout>, all: &mut Vec<(String, String, Layout)>| {
        seed += 1;
        let l = l.unwrap_or_else(|| random_base(seed));
        write(&dir.join(source).join(format!("{slug}.json")), &layout_value(&l, slug));
        all.push((source.to_string(), split.to_string(), l));
        json!({ "slug": slug, "split": split, "group": slug })
    };
    let mut main = Vec::new();
    for i in 0..8 {
        main.push(add("main", "train", &format!("m{i}"), None, &mut all));
    }
    main.push(add("main", "heldout", "h0", None, &mut all));
    main.push(add("main", "heldout", "h1", None, &mut all));
    let copy = all[8].2.transformed(&data, Sym::new(5).unwrap());
    main.push(add("main", "train", "copy-of-h0", Some(copy), &mut all));
    // An unrelated-looking base the index puts in the copy's near-copy group.
    let mut mate = add("main", "train", "mate-of-copy", None, &mut all);
    mate["group"] = json!("copy-of-h0");
    main.push(mate);
    write(&dir.join("main/index.json"), &Value::Array(main));
    let shift: Vec<Value> = ["train", "train", "heldout", "heldout"]
        .iter()
        .enumerate()
        .map(|(i, s)| add("shift", s, &format!("s{i}"), None, &mut all))
        .collect();
    write(&dir.join("shift/index.json"), &Value::Array(shift));
    let real = vec![add("real", "real", "r0", None, &mut all)];
    write(&dir.join("real/index.json"), &Value::Array(real));
    all
}

fn spec() -> SuiteSpec {
    SuiteSpec { name: "t".into(), version: 1, main: "main".into(), shift: "shift".into(), real: "real".into(), dev_size: 2, seeds: vec![0, 1, 2] }
}

fn tmp(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name)
}

#[test]
fn suite_keeps_eval_bases_and_their_near_copies_out_of_training() {
    let dir = tmp("suite");
    fixture(&dir);
    let data = data();
    let suite = eval::build_suite(&data, "x", &dir, &spec()).unwrap();
    let keys = |bases: &[BaseRef]| bases.iter().map(BaseRef::key).collect::<HashSet<_>>();
    assert_eq!(keys(&suite.sets["heldout"].bases), ["main/h0", "main/h1"].iter().map(|s| s.to_string()).collect());
    assert_eq!(suite.sets["heldout_sym"].symmetries.len(), 8);
    assert_eq!(keys(&suite.sets["shift"].bases), ["shift/s2", "shift/s3"].iter().map(|s| s.to_string()).collect());
    assert_eq!(keys(&suite.sets["real"].bases), ["real/r0".to_string()].into());
    assert_eq!(suite.sets["dev"].bases.len(), 2);
    let train = keys(&suite.train.bases);
    for set in suite.sets.values() {
        assert!(set.bases.iter().all(|b| !train.contains(&b.key())), "an eval base is in the training pool");
    }
    // 10 main train bases minus 2 dev plus 2 shift train: 10 candidates; the flipped copy of h0 is dropped, and with it
    // the other base of its group.
    assert_eq!(suite.train.candidates, 10);
    assert_eq!(suite.train.dropped.len(), 1);
    assert_eq!((suite.train.dropped[0].base.slug.as_str(), suite.train.dropped[0].other.slug.as_str()), ("copy-of-h0", "h0"));
    assert_eq!(suite.train.dropped[0].jaccard, 1.0);
    assert_eq!(suite.train.dropped_group_mates.iter().map(|b| b.slug.as_str()).collect::<Vec<_>>(), vec!["mate-of-copy"]);
    assert!(!train.contains("main/copy-of-h0") && !train.contains("main/mate-of-copy"));
    assert_eq!(train.len(), 8);
    // Checksums: the suite reloads, and a changed suite or layout is refused.
    let path = dir.join("suite.json");
    std::fs::write(&path, serde_json::to_string_pretty(&suite).unwrap()).unwrap();
    let loaded = Suite::load(&path).unwrap();
    assert_eq!(loaded.checksum, suite.checksum);
    let mut tampered = suite.clone();
    tampered.train.bases.push(bref("main", "h0"));
    std::fs::write(&path, serde_json::to_string(&tampered).unwrap()).unwrap();
    assert!(Suite::load(&path).is_err());
    let h0 = suite.sets["heldout"].bases[0].clone();
    assert!(suite.load_base(&dir, &h0).is_ok());
    std::fs::write(dir.join(h0.path()), "{\"buildings\": []}").unwrap();
    assert!(suite.load_base(&dir, &h0).unwrap_err().contains("SHA-256"));
}

#[test]
fn the_policy_sees_only_the_scouted_base_and_bad_plans_score_nothing() {
    let dir = tmp("protocol");
    let all = fixture(&dir);
    let data = data();
    let suite = eval::build_suite(&data, "x", &dir, &spec()).unwrap();
    let seen = dir.join("seen.json");
    // An external planner that records what it is shown and drops one barbarian at a fixed legal corner.
    let command = format!("cat > {}; echo '{{\"deploys\": [{{\"tick\": 0, \"troop\": \"Barbarian\", \"x\": -2.5, \"y\": -2.5}}], \"stats\": {{\"battles\": 7}}}}'", seen.display());
    let (policy, _) = Policy::parse(&format!("cmd:{command}")).unwrap();
    let runner = Runner::new(&data, &suite, &dir, policy, "Barbarian:1").unwrap();
    assert!(runner.donors.is_empty(), "cmd planners get no donors from the harness");
    let h0 = suite.sets["heldout"].bases.iter().find(|b| b.slug == "h0").unwrap().clone();
    let case = Case { set: "heldout_sym".into(), base: h0.clone(), sym: Sym::new(1).unwrap() };
    let full = suite.load_base(&dir, &h0).unwrap();
    let rows = runner.run(std::slice::from_ref(&case), 1, 1, false).unwrap();
    assert_eq!(rows.len(), 3, "one row per suite seed");
    assert!(rows.iter().all(|r| !r.invalid && r.policy_battles == Some(7) && r.sym == 1));
    assert_eq!(rows.iter().map(|r| r.seed).collect::<Vec<_>>(), vec![0, 1, 2]);
    let input: Value = serde_json::from_str(&std::fs::read_to_string(&seen).unwrap()).unwrap();
    assert_eq!(input, runner.case_input_for(&case, &full).unwrap(), "offline case files match what cmd: planners get");
    let case_key = runner.case_key.clone();
    let text = input.to_string();
    assert!(!text.contains("h0") && !text.contains("secret name"), "the case does not name the base");
    assert!(input.get("symmetry").is_none() && input.get("sym").is_none());
    let shown: Vec<&str> = input["layout"]["buildings"].as_array().unwrap().iter().map(|b| b["defId"].as_str().unwrap()).collect();
    assert!(!shown.contains(&"bomb") && !shown.contains(&"hidden-tesla"), "traps and hidden buildings stay hidden");
    assert!(shown.contains(&"clan-castle") && !text.contains("troops"), "the castle shows, its troops do not");
    assert!(full.buildings.iter().any(|p| p.troops.is_some()), "the fixture's h0 has Clan Castle troops to hide");
    let turned = full.transformed(&data, case.sym);
    assert_eq!(shown.len(), plan::scouted(&data, &turned).buildings.len());
    assert_eq!(input["layout"]["buildings"][0]["x"], json!(turned.buildings[0].x), "the policy sees the turned base");
    // Training bases named to the planner are the pool only.
    let train: HashSet<String> = suite.train.bases.iter().map(BaseRef::path).collect();
    for p in input["train"]["bases"].as_array().unwrap() {
        assert!(train.contains(p.as_str().unwrap()));
    }
    assert!(all.iter().any(|(s, _, _)| s == "real"));

    // Plans that break the rules score 0 stars and 0% and are flagged.
    let plans = dir.join("plans");
    std::fs::create_dir_all(&plans).unwrap();
    std::fs::write(plans.join("h0.json"), "{\"deploys\": [{\"tick\": 0, \"troop\": \"Barbarian\", \"count\": 2, \"x\": -2.5, \"y\": -2.5}]}").unwrap();
    std::fs::write(plans.join("h1.json"), "not json").unwrap();
    let (policy, _) = Policy::parse(&format!("plans:{}", plans.display())).unwrap();
    let mut runner = Runner::new(&data, &suite, &dir, policy, "Barbarian:1").unwrap();
    let cases = eval::cases(&suite, "heldout", None, None).unwrap();
    let rows = runner.run(&cases, 2, 2, false).unwrap();
    assert_eq!(rows.len(), 6);
    assert!(rows.iter().all(|r| r.invalid && r.stars == 0 && r.percent == 0 && r.reason.is_some()));
    // A missing file for a symmetry counts as invalid too.
    let cases = eval::cases(&suite, "heldout_sym", None, Some("h0")).unwrap();
    assert_eq!(cases.len(), 8);
    let rows = runner.run(&cases[1..2], 1, 1, false).unwrap();
    assert!(rows[0].invalid && rows[0].reason.as_ref().unwrap().contains("no plan"));
    // Offline planners answer by case id, the name `coceval cases` gives the case file; ids match under the same key.
    assert_ne!(runner.case_id(&cases[1]), input["case"].as_str().unwrap(), "another run, another key");
    runner.case_key = case_key;
    let id = runner.case_id(&cases[1]);
    assert_eq!(id, input["case"].as_str().unwrap(), "the id the planner saw");
    std::fs::write(plans.join(format!("{id}.json")), "{\"deploys\": [{\"tick\": 0, \"troop\": \"Barbarian\", \"x\": -2.5, \"y\": -2.5}]}").unwrap();
    let rows = runner.run(&cases[1..2], 1, 1, false).unwrap();
    assert!(rows.iter().all(|r| !r.invalid), "{:?}", rows[0].reason);
}

#[test]
fn a_planner_past_its_timeout_is_killed_with_what_it_started() {
    let pid_file = tmp("planner.pid");
    let _ = std::fs::remove_file(&pid_file);
    // The planner's shell starts a child (as `uv run python` would) and waits on it.
    let command = format!("sh -c 'echo $$ > {}; exec sleep 30'; echo done", pid_file.display());
    let started = std::time::Instant::now();
    let err = eval::run_command(&command, "{}", 0.5).unwrap_err();
    assert!(err.contains("timed out") && started.elapsed().as_secs_f64() < 5.0, "{err}");
    let pid = std::fs::read_to_string(&pid_file).unwrap().trim().to_string();
    std::thread::sleep(std::time::Duration::from_millis(100));
    let alive = std::process::Command::new("kill").args(["-0", &pid]).status().unwrap().success();
    assert!(!alive, "the planner's child {pid} outlived the timeout");
    assert_eq!(eval::run_command("cat", "{\"x\": 1}", 5.0).unwrap(), "{\"x\": 1}");
    assert!(eval::run_command("exit 3", "", 5.0).unwrap_err().contains("exited"));
}

#[test]
fn best_side_and_search_borrow_only_from_the_training_pool() {
    let dir = tmp("donors");
    fixture(&dir);
    let data = data();
    let suite = eval::build_suite(&data, "x", &dir, &spec()).unwrap();
    let (policy, army) = Policy::parse("best-side:Barbarian:5").unwrap();
    let runner = Runner::new(&data, &suite, &dir, policy, &army.unwrap()).unwrap();
    assert_eq!(runner.donors.len(), suite.train.bases.len() * 8);
    // Every donor's hidden objects are those of a (turned) training base; none from an eval base.
    let key = |hidden: &[cocsim::layout::Placement]| hidden.iter().map(|p| (p.id.clone(), p.x, p.y)).collect::<Vec<_>>();
    let mut pool = HashSet::new();
    for b in &suite.train.bases {
        let l = suite.load_base(&dir, b).unwrap();
        for s in Sym::all() {
            pool.insert(key(&plan::hidden(&data, &l.transformed(&data, s))));
        }
    }
    assert!(runner.donors.iter().all(|d| pool.contains(&key(&d.hidden))));
    // Clan Castle troops are guessed from the training bases' castles only.
    let castles: Vec<Option<String>> = suite.train.bases.iter().map(|b| suite.load_base(&dir, b).unwrap().buildings.iter().find_map(|p| p.troops.clone())).collect();
    assert_eq!(runner.castle_troops, castles);
    assert!(castles.iter().any(Option::is_some) && castles.iter().any(Option::is_none));
    let rows = runner.run(&eval::cases(&suite, "heldout", None, None).unwrap(), 1, 2, false).unwrap();
    assert!(rows.iter().all(|r| !r.invalid && r.policy_battles == Some(16)));
    // Planning is seeded per case, so a rerun gives the same rows.
    let again = runner.run(&eval::cases(&suite, "heldout", None, None).unwrap(), 2, 2, false).unwrap();
    let outcome = |rs: &[Row]| rs.iter().map(|r| (r.stars, r.percent, r.ticks)).collect::<Vec<_>>();
    assert_eq!(outcome(&rows), outcome(&again));
}

// ---------------------------------------------------------------------------------------------------------------
// Training pools and what planners see

/// Every slug of an eval base, in any set.
fn eval_slugs(suite: &Suite) -> BTreeSet<String> {
    suite.sets.values().flat_map(|s| s.bases.iter().map(|b| b.slug.clone())).collect()
}

/// SHA-256 of every eval base file.
fn eval_hashes(suite: &Suite) -> BTreeSet<String> {
    suite.sets.values().flat_map(|s| s.bases.iter().map(|b| suite.files[&b.path()].clone())).collect()
}

/// Words of a text: runs of letters, digits, '-' and '_' (a slug is one word, "copy-of-h0" is not "h0").
fn words(text: &str) -> HashSet<&str> {
    text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_')).filter(|w| !w.is_empty()).collect()
}

/// Asserts that `text` names no eval base and carries no eval file's hash.
fn assert_no_eval_marks(suite: &Suite, what: &str, text: &str) {
    let w = words(text);
    for slug in eval_slugs(suite) {
        assert!(!w.contains(slug.as_str()), "{what} names eval base {slug}");
    }
    for h in eval_hashes(suite) {
        assert!(!text.contains(&h), "{what} carries an eval file hash");
    }
}

/// Files under `dir` as '/'-separated relative paths.
fn files_in(dir: &Path) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(&d).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                todo.push(p);
            } else {
                out.insert(p.strip_prefix(dir).unwrap().to_string_lossy().replace('\\', "/"));
            }
        }
    }
    out
}

fn fresh(name: &str) -> PathBuf {
    let dir = tmp(name);
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

#[test]
fn a_trainpool_holds_exactly_the_training_files_and_nothing_of_the_eval_sets() {
    let dir = tmp("pool-layouts");
    fixture(&dir);
    let data = data();
    let suite = eval::build_suite(&data, "x", &dir, &spec()).unwrap();
    let pool = fresh("pools/pool");
    let index = eval::write_trainpool(&suite, &dir, &pool).unwrap();
    // The training files, byte for byte under their relative paths, and the index; nothing else.
    let want: BTreeSet<String> = suite.train.bases.iter().map(BaseRef::path).chain(["index.json".to_string()]).collect();
    assert_eq!(files_in(&pool), want);
    for b in &suite.train.bases {
        assert_eq!(std::fs::read(pool.join(b.path())).unwrap(), std::fs::read(dir.join(b.path())).unwrap());
    }
    // The index: the suite's name, version and checksum, the symmetries and each base's group and SHA-256.
    let v: Value = serde_json::from_slice(&std::fs::read(pool.join("index.json")).unwrap()).unwrap();
    let keys: BTreeSet<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(keys, ["format", "suite", "version", "suite_checksum", "symmetries", "bases"].into_iter().collect());
    assert_eq!((&v["suite"], &v["version"], &v["suite_checksum"]), (&json!("t"), &json!(1), &json!(suite.checksum)));
    assert_eq!(v["symmetries"], json!([0, 1, 2, 3, 4, 5, 6, 7]));
    assert_eq!(v["bases"].as_array().unwrap().len(), suite.train.bases.len());
    for (b, e) in suite.train.bases.iter().zip(v["bases"].as_array().unwrap()) {
        assert_eq!((e["path"].as_str(), e["group"].as_str()), (Some(b.path().as_str()), Some(b.group.as_str())));
        assert_eq!(e["sha256"].as_str().unwrap(), eval::sha256_file(&dir.join(b.path())).unwrap());
    }
    assert_eq!(serde_json::to_value(&index).unwrap(), v);
    // No eval slug or eval file hash anywhere in the folder.
    for f in files_in(&pool) {
        assert_no_eval_marks(&suite, &f, &std::fs::read_to_string(pool.join(&f)).unwrap());
    }
    // The folder opens as the suite's pool; the layouts root does not.
    assert_eq!(PoolDir::open(&suite, &pool).unwrap().index, index);
    assert!(PoolDir::open(&suite, &dir).is_err());

    // An earlier pool is replaced; any other non-empty folder is refused and left as it was.
    eval::write_trainpool(&suite, &dir, &pool).unwrap();
    assert_eq!(files_in(&pool), want);
    std::fs::write(pool.join("main/notes.txt"), "mine").unwrap();
    assert!(PoolDir::open(&suite, &pool).unwrap_err().contains("notes.txt"), "an edited pool is refused");
    assert!(eval::write_trainpool(&suite, &dir, &pool).unwrap_err().contains("not empty"));
    assert!(pool.join("main/notes.txt").exists() && pool.join("index.json").exists());
    // Never in or beside the layouts root: a planner pointed at the pool could list its way to the eval bases.
    for near in [dir.clone(), dir.join("pool"), dir.join("main/pool"), fresh("pool-beside-layouts")] {
        let err = eval::write_trainpool(&suite, &dir, &near).unwrap_err();
        assert!(err.contains("beside the layouts root"), "{}: {err}", near.display());
        assert!(!near.join("index.json").exists());
    }
    assert!(dir.join("main/index.json").exists());
    // A pool moved beside the layouts root opens, but a run will not point a planner at it.
    let moved = fresh("pools/moved");
    eval::write_trainpool(&suite, &dir, &moved).unwrap();
    let beside = fresh("pool-moved-beside-layouts");
    std::fs::rename(&moved, &beside).unwrap();
    let (policy, _) = Policy::parse("cmd:cat").unwrap();
    let mut runner = Runner::new(&data, &suite, &dir, policy, "Barbarian:1").unwrap();
    runner.trainpool = Some(PoolDir::open(&suite, &beside).unwrap());
    let cases = eval::cases(&suite, "heldout", None, Some("h0")).unwrap();
    assert!(runner.run(&cases, 1, 1, false).unwrap_err().contains("beside the layouts root"));
    std::fs::remove_dir_all(&beside).unwrap();

    // The writer itself refuses to carry an eval slug: a training file that names h0, pinned by a rebuilt suite.
    let t = suite.train.bases[0].path();
    let mut named: Value = serde_json::from_slice(&std::fs::read(dir.join(&t)).unwrap()).unwrap();
    named["name"] = json!("like h0");
    write(&dir.join(&t), &named);
    assert!(suite.eval_mark(b"{\"name\": \"like h0\"}").is_some() && suite.eval_mark(b"copy-of-h0 h00").is_none());
    let rebuilt = eval::build_suite(&data, "x", &dir, &spec()).unwrap();
    assert!(rebuilt.train.bases.iter().any(|b| b.path() == t));
    let err = eval::write_trainpool(&rebuilt, &dir, &fresh("pools/named")).unwrap_err();
    assert!(err.contains("eval base main/h0"), "{err}");
    // And a training file changed since the suite was built is refused.
    assert!(eval::write_trainpool(&suite, &dir, &fresh("pools/changed")).unwrap_err().contains("SHA-256"));
}

#[test]
fn a_cmd_planner_reads_only_the_trainpool_and_runs_in_an_empty_folder_outside_the_repo() {
    let dir = tmp("planner-layouts");
    fixture(&dir);
    let data = data();
    let suite = eval::build_suite(&data, "x", &dir, &spec()).unwrap();
    let log = fresh("planner-log");
    std::fs::create_dir_all(&log).unwrap();
    let (stdin, cwd) = (log.join("stdin.json"), log.join("cwd.txt"));
    // The planner records where it runs and what it is given, then drops one barbarian at a legal corner.
    let command = format!(
        "{{ pwd -P; echo \"$PWD\"; ls -A | wc -l; test -e evalsets || echo none; echo \"${{CARGO_MANIFEST_DIR:-unset}}\"; }} > {}; \
         cat > {}; echo '{{\"deploys\": [{{\"tick\": 0, \"troop\": \"Barbarian\", \"x\": -2.5, \"y\": -2.5}}]}}'",
        cwd.display(), stdin.display());
    let (policy, _) = Policy::parse(&format!("cmd:{command}")).unwrap();
    let runner = Runner::new(&data, &suite, &dir, policy, "Barbarian:1").unwrap();
    let cases = eval::cases(&suite, "heldout_sym", None, Some("h0")).unwrap();
    let rows = runner.run(&cases[3..4], 1, 1, false).unwrap();
    assert!(rows.iter().all(|r| !r.invalid), "{:?}", rows[0].reason);

    // Its working folder was fresh, empty and not the repo, and is gone afterwards.
    let lines: Vec<String> = std::fs::read_to_string(&cwd).unwrap().lines().map(|l| l.trim().to_string()).collect();
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).canonicalize().unwrap();
    for at in &lines[..2] {
        let at = Path::new(at);
        assert!(!at.starts_with(&repo) && !repo.starts_with(at), "planner ran in {}", at.display());
        assert!(!at.starts_with(dir.canonicalize().unwrap()), "planner ran in the layouts root");
    }
    assert_eq!(lines[2..], ["0", "none", "unset"], "an empty folder, no evalsets/, no pointer to the repo");
    assert!(!Path::new(&lines[0]).exists(), "the planner's folder is removed after the call");

    // Its input names no eval base and no path outside the training pool, which is the suite's pool exactly.
    let text = std::fs::read_to_string(&stdin).unwrap();
    let mut input: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(input["protocol"], json!("coceval-2"));
    assert!(input["train"].get("layouts_root").is_none());
    let pool = PathBuf::from(input["train"]["trainpool"].as_str().unwrap());
    assert_eq!(pool, runner.trainpool.as_ref().unwrap().path);
    assert!(pool.is_absolute() && !pool.starts_with(&repo) && !pool.starts_with(dir.canonicalize().unwrap()));
    assert_eq!(PoolDir::open(&suite, &pool).unwrap().index, suite.pool_index().unwrap());
    let in_pool = files_in(&pool);
    for b in input["train"]["bases"].as_array().unwrap() {
        let b = b.as_str().unwrap();
        assert!(Path::new(b).is_relative() && in_pool.contains(b), "{b} is not a file of the training pool");
    }
    assert!(!text.contains(dir.to_str().unwrap()) && !text.contains(repo.to_str().unwrap()));
    input["train"]["trainpool"] = json!("");
    assert_no_eval_marks(&suite, "the planner's stdin", &input.to_string());
    // The seed is the run's, the same for every case, so it does not tell bases apart either.
    let other = eval::cases(&suite, "heldout", None, Some("h1")).unwrap();
    let full = |c: &Case| suite.load_base(&dir, &c.base).unwrap();
    let (a, b) = (runner.case_input_for(&cases[3], &full(&cases[3])).unwrap(), runner.case_input_for(&other[0], &full(&other[0])).unwrap());
    assert_eq!(a["seed"], b["seed"]);
    assert_ne!(a["case"], b["case"]);
    // The pool the run wrote for its planners sits alone in a fresh folder, and both are removed with the run.
    let holder = pool.parent().unwrap().to_path_buf();
    assert_eq!(std::fs::read_dir(&holder).unwrap().count(), 1);
    drop(runner);
    assert!(!pool.exists() && !holder.exists());
}

#[test]
fn case_ids_come_from_a_secret_key_per_run() {
    let dir = tmp("keys-layouts");
    fixture(&dir);
    let data = data();
    let suite = eval::build_suite(&data, "x", &dir, &spec()).unwrap();
    let runner = || Runner::new(&data, &suite, &dir, Policy::Blind, "Barbarian:1").unwrap();
    let (first, mut second) = (runner(), runner());
    let cases = eval::cases(&suite, "heldout_sym", None, None).unwrap();
    let ids = |r: &Runner| cases.iter().map(|c| r.case_id(c)).collect::<Vec<_>>();
    assert_eq!(ids(&first).iter().collect::<HashSet<_>>().len(), cases.len(), "one id per case");
    assert!(ids(&first).iter().zip(ids(&second)).all(|(a, b)| *a != b), "two runs share no case id");
    // The key, recorded in the results file, rebuilds the same ids, and so does that file as --case-key.
    second.case_key = first.case_key.clone();
    assert_eq!(ids(&first), ids(&second));
    let results = tmp("keys-results.json");
    std::fs::write(&results, json!({ "case_key": first.case_key, "rows": [] }).to_string()).unwrap();
    assert_eq!(eval::read_case_key(results.to_str().unwrap()).unwrap(), first.case_key);
    assert_eq!(eval::read_case_key(&first.case_key.to_uppercase()).unwrap(), first.case_key);
    assert!(eval::read_case_key("abc").is_err());
    // Cases are visited in an order the key shuffles: every case once.
    let order = eval::visit_order(cases.len(), &first.case_key);
    assert_eq!(order.iter().copied().collect::<BTreeSet<_>>(), (0..cases.len()).collect());
    assert_eq!(order, eval::visit_order(cases.len(), &second.case_key));
}

/// Runs the coceval binary; its status, stdout and stderr.
fn coceval(args: &[&str]) -> (bool, String, String) {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_coceval")).args(args).output().unwrap();
    (out.status.success(), String::from_utf8_lossy(&out.stdout).into_owned(), String::from_utf8_lossy(&out.stderr).into_owned())
}

#[test]
fn offline_case_files_carry_what_a_cmd_planner_gets_and_the_key_stays_apart() {
    let dir = fresh("cli");
    let layouts = dir.join("layouts");
    fixture(&layouts);
    let data = data();
    let suite = eval::build_suite(&data, "x", &layouts, &spec()).unwrap();
    let suite_path = dir.join("suite.json");
    std::fs::write(&suite_path, serde_json::to_string_pretty(&suite).unwrap()).unwrap();
    let data_path = dir.join("data.json");
    write(&data_path, &data_value());
    let p = |path: &Path| path.to_str().unwrap().to_string();
    let common = |cmd: &str| vec![cmd.to_string(), "--suite".into(), p(&suite_path), "--layouts".into(), p(&layouts)];

    // coceval trainpool writes the pool, and will not write into a folder of other files, nor in or beside the
    // layouts root.
    let pool = dir.join("pools/pool");
    let (ok, _, err) = coceval(&[common("trainpool"), vec!["--out".into(), p(&pool)]].concat().iter().map(String::as_str).collect::<Vec<_>>());
    assert!(ok, "{err}");
    assert_eq!(PoolDir::open(&suite, &pool).unwrap().index, suite.pool_index().unwrap());
    let other = dir.join("pools/other");
    std::fs::create_dir_all(&other).unwrap();
    std::fs::write(other.join("notes.txt"), "mine").unwrap();
    let (ok, _, err) = coceval(&[common("trainpool"), vec!["--out".into(), p(&other)]].concat().iter().map(String::as_str).collect::<Vec<_>>());
    assert!(!ok && err.contains("not empty"), "{err}");
    assert!(other.join("notes.txt").exists());
    for near in [layouts.clone(), layouts.join("pool"), dir.join("pool")] {
        let (ok, _, err) = coceval(&[common("trainpool"), vec!["--out".into(), p(&near)]].concat().iter().map(String::as_str).collect::<Vec<_>>());
        assert!(!ok && err.contains("beside the layouts root"), "{}: {err}", near.display());
    }
    assert!(!layouts.join("pool").exists() && !dir.join("pool").exists());

    // coceval cases refuses a case folder near the layouts root, and a key file where the planner reads (the case
    // folder, the pool, or the folders holding them), before writing anything.
    let cases_dir = dir.join("work/cases");
    let key = dir.join("cases.key.json");
    let cases_args = |out: &Path, key: &Path, extra: &[&str]| {
        let mut a = common("cases");
        a.extend(["--set", "heldout_sym", "--army", "Barbarian:1", "--data", &p(&data_path), "--out", &p(out), "--key", &p(key)].map(String::from));
        a.extend(extra.iter().map(|s| s.to_string()));
        a
    };
    let run = |a: Vec<String>| coceval(&a.iter().map(String::as_str).collect::<Vec<_>>());
    for out in [dir.join("cases"), layouts.join("cases")] {
        let (ok, _, err) = run(cases_args(&out, &key, &[]));
        assert!(!ok && err.contains("beside the layouts root"), "{err}");
        assert!(!out.exists());
    }
    for (at, extra) in [(cases_dir.join("key.json"), vec![]), (dir.join("work/cases.key.json"), vec![]), (pool.join("key.json"), vec!["--trainpool", &p(&pool)]),
                        (dir.join("pools/key.json"), vec!["--trainpool", &p(&pool)])] {
        let (ok, _, err) = run(cases_args(&cases_dir, &at, &extra));
        assert!(!ok && err.contains("where the planner reads"), "{}: {err}", at.display());
        assert!(!at.exists());
    }
    assert!(!cases_dir.exists());
    let (ok, _, err) = run(cases_args(&cases_dir, &key, &["--trainpool", &p(&pool)]));
    assert!(ok, "{err}");
    let (ok, _, err) = run(cases_args(&cases_dir, &dir.join("again.key.json"), &[]));
    assert!(!ok && err.contains("not empty"), "{err}");

    // The case files are what a cmd: planner gets on stdin: same fields, the same pool, no eval slug, no key.
    let key_text = std::fs::read_to_string(&key).unwrap();
    let case_key = eval::read_case_key(key.to_str().unwrap()).unwrap();
    let mut runner = Runner::new(&data, &suite, &layouts, Policy::Blind, "Barbarian:1").unwrap();
    runner.case_key = case_key.clone();
    runner.trainpool = Some(PoolDir::open(&suite, &pool).unwrap());
    let cases = eval::cases(&suite, "heldout_sym", None, None).unwrap();
    let names: BTreeSet<String> = cases.iter().map(|c| format!("{}.json", runner.case_id(c))).collect();
    assert_eq!(files_in(&cases_dir), names, "one file per case, named by its id, and nothing else");
    for c in &cases {
        let text = std::fs::read_to_string(cases_dir.join(format!("{}.json", runner.case_id(c)))).unwrap();
        let mut file: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(file, runner.case_input_for(c, &suite.load_base(&layouts, &c.base).unwrap()).unwrap());
        assert!(!text.contains(&case_key) && !text.contains(layouts.to_str().unwrap()));
        file["train"]["trainpool"] = json!("");
        assert_no_eval_marks(&suite, "a case file", &file.to_string());
    }
    assert!(key_text.contains(&suite.checksum));

    // Plans answered by case id score with the key, and only with it.
    let plans = dir.join("plans");
    std::fs::create_dir_all(&plans).unwrap();
    for name in &names {
        std::fs::write(plans.join(name), "{\"deploys\": [{\"tick\": 0, \"troop\": \"Barbarian\", \"x\": -2.5, \"y\": -2.5}]}").unwrap();
    }
    let score = |extra: &[&str], out: &Path| {
        let mut a = common("run");
        a.extend(["--set", "heldout_sym", "--policy", &format!("plans:{}", p(&plans)), "--army", "Barbarian:1", "--data", &p(&data_path),
                  "--out", &p(out), "--quiet"].map(String::from));
        a.extend(extra.iter().map(|s| s.to_string()));
        let (ok, _, err) = run(a);
        assert!(ok, "{err}");
        eval::Results::load(out).unwrap()
    };
    let with_key = score(&["--case-key", &p(&key)], &dir.join("with-key.json"));
    assert_eq!(with_key.rows.len(), cases.len() * 3);
    assert!(with_key.rows.iter().all(|r| !r.invalid), "{:?}", with_key.rows.iter().find(|r| r.invalid));
    assert_eq!(with_key.case_key.as_deref(), Some(case_key.as_str()));
    let without = score(&[], &dir.join("without-key.json"));
    assert!(without.rows.iter().all(|r| r.invalid), "a fresh key finds none of the plans");
    assert_ne!(without.case_key, with_key.case_key);
    // A cmd: planner could read a key from coceval's command line, so cmd: runs refuse one.
    let mut a = common("run");
    a.extend(["--set", "heldout", "--policy", "cmd:cat", "--army", "Barbarian:1", "--data", &p(&data_path), "--out", &p(&dir.join("cmd.json")),
              "--case-key", &p(&key)].map(String::from));
    let (ok, _, err) = run(a);
    assert!(!ok && err.contains("--case-key is for plans"), "{err}");
}

#[test]
fn plan_rules() {
    let data = data();
    let base = layout(json!([{ "defId": "town-hall", "x": 20, "y": 20 }]));
    let zone = DeployZone::new(&data, &base);
    let army = plan::parse_army("Barbarian:3").unwrap();
    let ok = plan_of(json!([{ "tick": 0, "troop": "Barbarian", "count": 2, "x": 1.0, "y": 1.0 },
                            { "tick": 600, "troop": "Barbarian", "x": 40.0, "y": 2.0 }]));
    assert!(eval::check_plan(&data, &ok, Some(&army), &zone).is_ok());
    let bad = [
        json!([{ "tick": 0, "troop": "Barbarian", "count": 4, "x": 1.0, "y": 1.0 }]),
        json!([{ "tick": 0, "troop": "Barbarian", "count": 2, "x": 1.0, "y": 1.0 }, { "tick": 5, "troop": "Barbarian", "count": 2, "x": 1.0, "y": 1.0 }]),
        json!([{ "tick": 0, "troop": "Dragon", "x": 1.0, "y": 1.0 }]),
        json!([{ "tick": 0, "troop": "Barbarian", "x": 21.0, "y": 21.0 }]),
        json!([{ "tick": 0, "troop": "Barbarian", "x": 19.5, "y": 22.0 }]),
        json!([{ "tick": -1, "troop": "Barbarian", "x": 1.0, "y": 1.0 }]),
        json!([{ "tick": cocsim::rules::BATTLE_TICKS, "troop": "Barbarian", "x": 1.0, "y": 1.0 }]),
        json!([{ "tick": 0, "troop": "Barbarian", "x": 60.0, "y": 1.0 }]),
    ];
    for b in bad {
        assert!(eval::check_plan(&data, &plan_of(b.clone()), Some(&army), &zone).is_err(), "{b}");
    }
    // Plans parse bare or wrapped, with reported battles.
    let (p, n) = eval::parse_plan("{\"plan\": {\"deploys\": []}, \"stats\": {\"battles\": 12}}").unwrap();
    assert_eq!((p.deploys.len(), n), (0, Some(12)));
    assert!(eval::parse_plan("{\"deploys\": [{\"troop\": \"Barbarian\"}]}").is_err());
    // A misspelt or unsupported field is refused, not dropped (a "cnt" would otherwise deploy one troop).
    let drop = "\"tick\": 0, \"troop\": \"Barbarian\", \"x\": 1.0, \"y\": 1.0";
    assert!(eval::parse_plan(&format!("{{\"deploys\": [{{{drop}, \"count\": 3}}], \"stats\": {{\"battles\": 1}}}}")).is_ok());
    let err = eval::parse_plan(&format!("{{\"deploys\": [{{{drop}, \"cnt\": 3}}]}}")).unwrap_err();
    assert!(err.contains("deploys.0.'cnt'"), "{err}");
    assert!(eval::parse_plan(&format!("{{\"deploys\": [{{{drop}}}], \"spells\": [{{\"x\": 1}}]}}")).unwrap_err().contains("'spells'"));
    assert!(eval::parse_plan(&format!("{{\"plan\": {{\"deploys\": [{{{drop}}}], \"stats\": 1}}}}")).is_err(), "stats belong outside the plan");
    assert!(eval::parse_plan(&format!("{{\"deploys\": [{{{drop}, \"level\": null}}], \"notes\": {{}}}}")).is_ok(), "empty values pass");
}

#[test]
fn the_attacker_sees_buildings_and_heroes_but_no_traps_hidden_buildings_or_castle_troops() {
    let data = data();
    let mut base = mixed_base();
    base.buildings.push(serde_json::from_value(json!({ "defId": "clan-castle", "x": 30, "y": 30, "troops": "2x0" })).unwrap());
    let seen = eval::observe(&data, &base);
    let ids: Vec<&str> = seen.buildings.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(ids, vec!["town-hall", "archer-tower", "sweeper", "wall", "wall", "hero-banner", "gold-mine", "clan-castle"]);
    assert!(seen.buildings.iter().all(|p| p.troops.is_none()));
    assert_eq!(seen.buildings[2].facing, Some(45), "facings and modes stay");
    assert_eq!(seen.buildings[5].mode.as_deref(), Some("archer-queen"));
}

// ---------------------------------------------------------------------------------------------------------------
// Statistics

fn row(base: &str, sym: u8, seed: u64, stars: u32, percent: u32) -> Row {
    Row {
        set: "s".into(), source: "src".into(), base: base.into(), group: base.into(), sym, seed, stars, percent, ticks: 0,
        town_hall_destroyed: stars > 0, warnings: 0, invalid: false, reason: None, policy_seconds: None, policy_battles: None,
    }
}

#[test]
fn bootstrap_of_a_constant_is_that_constant() {
    let e = eval::bootstrap(&[2.0; 9], 1000, 1);
    assert_eq!((e.mean, e.lo, e.hi), (2.0, 2.0, 2.0));
    let v: Vec<f64> = (0..40).map(|i| (i % 4) as f64).collect();
    let e = eval::bootstrap(&v, 4000, 1);
    assert_eq!(e.mean, 1.5);
    assert!(e.lo < 1.5 && e.hi > 1.5 && e.lo > 1.0 && e.hi < 2.0, "{e:?}");
    // About 1.96 standard errors either side: sd 1.118 / sqrt(40) = 0.177.
    assert!(((e.hi - e.lo) / 2.0 - 0.35).abs() < 0.06, "{e:?}");
    assert_eq!(eval::bootstrap(&v, 4000, 1), e, "seeded");
}

#[test]
fn bases_weigh_equally_whatever_their_row_count() {
    // Base a: 8 rows at 3 stars; base b: 1 row at 0 stars. The mean over bases is 1.5, not 8 x 3 / 9.
    let mut rows: Vec<Row> = (0..8).map(|s| row("a", s, 0, 3, 100)).collect();
    rows.push(row("b", 0, 0, 0, 10));
    let refs: Vec<&Row> = rows.iter().collect();
    assert_eq!(eval::clustered(&refs, Cluster::Base, |r| r.stars as f64), vec![vec![3.0], vec![0.0]]);
    let s = eval::summarize(&refs, Cluster::Base, 2000);
    assert_eq!(s["metrics"]["stars"]["mean"], json!(1.5));
    assert_eq!(s["metrics"]["three_star"]["mean"], json!(0.5));
    assert_eq!(s["metrics"]["zero_star"]["mean"], json!(0.5));
    assert_eq!(s["metrics"]["percent"]["mean"], json!(55.0));
    assert_eq!((s["bases"].as_u64(), s["rows"].as_u64()), (Some(2), Some(9)));
    // Grouping by near-copy group puts bases of one group in one cluster; each base still counts once.
    let mut grouped = rows.clone();
    grouped[8].group = "a".into();
    let refs: Vec<&Row> = grouped.iter().collect();
    assert_eq!(eval::clustered(&refs, Cluster::Group, |r| r.stars as f64), vec![vec![3.0, 0.0]]);
    assert_eq!(eval::summarize(&refs, Cluster::Group, 2000)["metrics"]["stars"]["mean"], json!(1.5));
}

#[test]
fn the_group_bootstrap_keeps_the_mean_over_bases_and_resamples_whole_groups() {
    // Four bases: a group of three at 1 star and a lone base at 0. Bases weigh equally either way (mean 0.75); the
    // group bootstrap moves three bases at once, so its interval is that of two clusters: all 0, 0.75 or all 1.
    let mut rows: Vec<Row> = ["a1", "a2", "a3", "b"].iter().map(|b| row(b, 0, 0, (*b != "b") as u32, 0)).collect();
    for r in rows.iter_mut().take(3) {
        r.group = "a".into();
    }
    let refs: Vec<&Row> = rows.iter().collect();
    let by_base = eval::summarize(&refs, Cluster::Base, 4000)["metrics"]["stars"].clone();
    let by_group = eval::summarize(&refs, Cluster::Group, 4000)["metrics"]["stars"].clone();
    assert_eq!((by_base["mean"].as_f64(), by_group["mean"].as_f64()), (Some(0.75), Some(0.75)));
    assert_eq!((by_group["lo"].as_f64(), by_group["hi"].as_f64()), (Some(0.0), Some(1.0)));
    assert!(by_base["lo"].as_f64().unwrap() > 0.0, "{by_base}");
    let e = eval::bootstrap_clusters(&[vec![1.0, 1.0, 1.0], vec![0.0]], 4000, 3);
    assert_eq!(e.mean, 0.75);
}

#[test]
fn comparison_pairs_rows_and_counts_wins_per_base() {
    let a = vec![row("x", 0, 0, 1, 50), row("x", 0, 1, 1, 50), row("y", 0, 0, 2, 80), row("z", 0, 0, 0, 10), row("only-a", 0, 0, 3, 100)];
    let b = vec![row("x", 0, 0, 2, 60), row("x", 0, 1, 2, 70), row("y", 0, 0, 2, 80), row("z", 0, 0, 0, 5), row("only-b", 0, 0, 3, 100)];
    let d = eval::compare(&a, &b, Cluster::Base, 2000).unwrap();
    assert_eq!((d["common_rows"].as_u64(), d["only_a"].as_u64(), d["only_b"].as_u64()), (Some(4), Some(1), Some(1)));
    assert_eq!((d["b_better"].as_u64(), d["a_better"].as_u64(), d["tied"].as_u64()), (Some(1), Some(1), Some(1)));
    // Per-base star differences: x +1, y 0, z 0, so the mean over bases is 1/3.
    let stars = &d["metrics"]["stars"];
    assert!((stars["b_minus_a"]["mean"].as_f64().unwrap() - 1.0 / 3.0).abs() < 1e-12);
    assert!((stars["a"].as_f64().unwrap() - 1.0).abs() < 1e-12);
    // Percent: x +15, y 0, z -5.
    assert!((d["metrics"]["percent"]["b_minus_a"]["mean"].as_f64().unwrap() - 10.0 / 3.0).abs() < 1e-12);
    // Row order does not matter; a repeated row (two shards with the same base, say) or nothing in common is refused.
    let mut shuffled = b.clone();
    shuffled.reverse();
    assert_eq!(eval::compare(&a, &shuffled, Cluster::Base, 2000).unwrap(), d);
    let mut twice = b.clone();
    twice.push(b[0].clone());
    assert!(eval::compare(&a, &twice, Cluster::Base, 2000).unwrap_err().contains("twice"));
    assert!(eval::compare(&twice, &a, Cluster::Base, 2000).is_err());
    assert!(eval::check_rows(&twice).is_err() && eval::check_rows(&b).is_ok());
    assert!(eval::compare(&a[..1], &b[2..3], Cluster::Base, 2000).is_err());
    // Missing rows: a base with fewer seeds in B is compared on the seeds both have.
    let d = eval::compare(&a, &b[1..], Cluster::Base, 2000).unwrap();
    assert_eq!((d["common_rows"].as_u64(), d["only_a"].as_u64(), d["bases"].as_u64()), (Some(3), Some(2), Some(3)));
    assert!((d["metrics"]["percent"]["b_minus_a"]["mean"].as_f64().unwrap() - (20.0 + 0.0 - 5.0) / 3.0).abs() < 1e-12);
}

// ---------------------------------------------------------------------------------------------------------------
// Full loadouts: plans that bring their army and use it through typed actions

/// The eval fixture's export with the shared attacking-side rows (army caps, heroes, equipment, pets, spells, a siege
/// machine) of tests/common.
fn full_data_value() -> Value {
    let mut v = common::export();
    let mine = data_value();
    for section in ["buildings", "traps", "troops"] {
        for (k, e) in mine[section].as_object().unwrap() {
            if v[section].get(k).is_none() {
                v[section][k] = e.clone();
            }
        }
    }
    v["referenced"]["projectiles"]["Sweep Wave"] = mine["referenced"]["projectiles"]["Sweep Wave"].clone();
    v
}

fn full_data() -> GameData {
    GameData::from_value(full_data_value()).unwrap()
}

fn full_plan(v: Value) -> Plan {
    serde_json::from_value(v).unwrap()
}

/// A plan with one action of every kind and a legal place for each on a base with a Town Hall at (20, 20).
fn every_action() -> Value {
    json!({
        "army": { "troops": { "Barbarian": 4, "Giant": 1 }, "heroes": [{ "name": "King", "equipment": ["Vial"], "pet": "Owl" }],
                  "spells": { "Lightning": 2 }, "siege": "Wrecker", "cc_troops": { "Giant": 1 }, "cc_spells": { "Lightning": 1 } },
        "deploys": [{ "tick": 0, "troop": "Barbarian", "x": 1.0, "y": 2.0 }],
        "actions": [
            { "type": "deploy", "tick": 1, "troop": "Barbarian", "count": 3, "x": 3.0, "y": 4.25 },
            { "type": "deploy_hero", "tick": 2, "hero": "King", "x": 5.0, "y": 6.0 },
            { "type": "ability", "hero": "King", "tick": 300 },
            { "type": "ability", "hero": "King", "when": { "hp_below_pct": 40 } },
            { "type": "cast", "tick": 3, "spell": "Lightning", "x": 21.5, "y": 21.5 },
            { "type": "cast", "tick": 4, "spell": "Lightning", "x": -7.5, "y": 30.0 },
            { "type": "cast", "tick": 5, "spell": "Lightning", "x": 22.0, "y": 22.0, "source": "cc" },
            { "type": "deploy_siege", "tick": 6, "x": 7.0, "y": 40.5 },
            { "type": "open_siege", "tick": 400 },
            { "type": "deploy_cc", "tick": 8, "x": 40.0, "y": 41.0 },
            { "type": "deploy_recalled", "tick": 9, "x": 45.5, "y": 12.0, "troop": "Barbarian" },
            { "type": "deploy", "tick": 10, "troop": "Giant", "x": 46.0, "y": -2.0 }
        ],
        "seed": 9
    })
}

#[test]
fn a_symmetry_moves_every_place_of_a_full_plan_and_nothing_else() {
    let plan = full_plan(every_action());
    let original = serde_json::to_value(&plan).unwrap();
    for s in Sym::all() {
        let moved = s.plan(&plan);
        // What the plan should become: each object with a place moved as a grid point, the rest as it was.
        let mut want = original.clone();
        for list in ["deploys", "actions"] {
            for a in want[list].as_array_mut().unwrap() {
                if let (Some(x), Some(y)) = (a["x"].as_f64(), a["y"].as_f64()) {
                    let (mx, my) = s.point(x, y);
                    (a["x"], a["y"]) = (json!(mx), json!(my));
                }
            }
        }
        assert_eq!(serde_json::to_value(&moved).unwrap(), want, "{}", s.name());
        assert_eq!(serde_json::to_value(s.inverse().plan(&moved)).unwrap(), original, "{} and back", s.name());
    }
    // Places that were legal stay legal on the moved base.
    let data = full_data();
    let base = layout(json!([{ "defId": "town-hall", "x": 20, "y": 20 }]));
    for s in Sym::all() {
        let moved_base = base.transformed(&data, s);
        let zone = DeployZone::new(&data, &eval::observe(&data, &moved_base));
        assert_eq!(eval::plan_problems(&data, &s.plan(&plan), None, &zone), Vec::<String>::new(), "{}", s.name());
    }
}

#[test]
fn a_moved_full_plan_on_a_moved_base_plays_the_same_battle() {
    let data = full_data();
    let mut objects = vec![
        json!({ "defId": "town-hall", "x": 20, "y": 20 }), json!({ "defId": "archer-tower", "x": 12, "y": 13 }),
        json!({ "defId": "gold-mine", "x": 28, "y": 15 }), json!({ "defId": "gold-mine", "x": 15, "y": 27 }), json!({ "defId": "archer-tower", "x": 26, "y": 26 }),
    ];
    objects.extend((17..27).map(|x| json!({ "defId": "wall", "x": x, "y": 17 })));
    let base = layout(Value::Array(objects));
    let attack = full_plan(json!({
        "army": { "troops": { "Barbarian": 6 }, "heroes": [{ "name": "King" }], "spells": { "Lightning": 2 } },
        "actions": [
            { "type": "cast", "tick": 0, "spell": "Lightning", "x": 13.5, "y": 14.5 },
            { "type": "cast", "tick": 10, "spell": "Lightning", "x": 13.5, "y": 14.5 },
            { "type": "deploy", "tick": 30, "troop": "Barbarian", "count": 6, "x": 21.0, "y": 8.5 },
            { "type": "deploy_hero", "tick": 60, "hero": "King", "x": 6.0, "y": 22.25 }
        ] }));
    let reference = eval::play(&data, &base, &attack, 0).unwrap().unwrap().0;
    assert!(reference.percent > 0 && reference.percent < 100, "a battle with something to lose: {}%", reference.percent);
    assert!(reference.events.iter().any(|e| matches!(e, cocsim::battle::Event::SpellCast { .. })));
    for s in Sym::all() {
        let o = eval::play(&data, &base.transformed(&data, s), &s.plan(&attack), 0).unwrap().unwrap().0;
        assert_eq!((o.stars, o.percent), (reference.stars, reference.percent), "{}", s.name());
        assert!((o.ticks - reference.ticks).abs() <= 30, "{}: {} vs {} ticks", s.name(), o.ticks, reference.ticks);
    }
}

#[test]
fn full_plans_keep_to_their_own_army() {
    let data = full_data();
    let base = layout(json!([{ "defId": "town-hall", "x": 20, "y": 20 }]));
    let zone = DeployZone::new(&data, &eval::observe(&data, &base));
    let ok = every_action();
    assert_eq!(eval::plan_problems(&data, &full_plan(ok.clone()), None, &zone), Vec::<String>::new());
    // One change at a time, and the words of the rule it breaks.
    let change = |f: &dyn Fn(&mut Value)| {
        let mut v = ok.clone();
        f(&mut v);
        eval::plan_problems(&data, &full_plan(v), None, &zone)
    };
    let action = |k: usize, field: &'static str, value: Value| move |v: &mut Value| v["actions"][k][field] = value.clone();
    let place = |k: usize, x: f64, y: f64| move |v: &mut Value| (v["actions"][k]["x"], v["actions"][k]["y"]) = (json!(x), json!(y));
    type Change = Box<dyn Fn(&mut Value)>;
    let cases: Vec<(Change, &str)> = vec![
        (Box::new(|v| v["army"]["troops"]["Barbarian"] = json!(30)), "army: troop"),
        (Box::new(|v| v["army"]["heroes"][0]["name"] = json!("Nobody")), "army: hero Nobody"),
        (Box::new(|v| v["army"]["heroes"][0]["equipment"] = json!(["Gem"])), "army: hero King: equipment Gem"),
        (Box::new(|v| v["army"]["spells"]["Rage"] = json!(2)), "army: spell"),
        (Box::new(|v| v["army"]["siege"] = json!("Giant")), "army: siege Giant"),
        (Box::new(action(0, "count", json!(4))), "action 0 (deploy): 4 Barbarian deployed, 3 left"),
        (Box::new(action(11, "troop", json!("Wrecker"))), "action 11 (deploy): Wrecker is not in the loadout"),
        (Box::new(action(1, "hero", json!("Queen"))), "action 1 (deploy_hero): Queen is not a hero of the army"),
        (Box::new(|v| v["actions"][10] = json!({ "type": "deploy_hero", "tick": 9, "hero": "King", "x": 1.0, "y": 1.0 })), "King is already deployed"),
        (Box::new(action(2, "hero", json!("Queen"))), "action 2 (ability): Queen is not a hero"),
        (Box::new(|v| v["actions"][2] = json!({ "type": "ability", "hero": "King" })), "needs a tick or a when"),
        (Box::new(action(4, "spell", json!("Rage"))), "action 4 (cast): no Rage left in the army spells"),
        (Box::new(|v| v["actions"][10] = json!({ "type": "cast", "tick": 9, "spell": "Lightning", "x": 1.0, "y": 1.0 })), "action 10 (cast): no Lightning left"),
        (Box::new(action(6, "spell", json!("Rage"))), "no Rage left in the clan castle spells"),
        (Box::new(action(5, "x", json!(-8.5))), "too far outside the map"),
        (Box::new(|v| v["army"].as_object_mut().unwrap().remove("siege").map(|_| ()).unwrap()), "the army has no siege machine"),
        (Box::new(|v| v["actions"][10] = json!({ "type": "deploy_siege", "tick": 9, "x": 1.0, "y": 1.0 })), "siege machine(s) per battle"),
        (Box::new(|v| v["army"].as_object_mut().unwrap().remove("cc_troops").map(|_| ()).unwrap()), "no Clan Castle troops"),
        (Box::new(|v| v["actions"][10] = json!({ "type": "deploy_cc", "tick": 9, "x": 1.0, "y": 1.0 })), "already deployed"),
        (Box::new(place(1, 21.0, 21.0)), "action 1 (deploy_hero): (21, 21) is not a legal deploy spot"),
        (Box::new(place(7, 24.5, 19.25)), "action 7 (deploy_siege): (24.5, 19.25) is not a legal deploy spot"),
        (Box::new(place(9, 19.25, 22.0)), "action 9 (deploy_cc): (19.25, 22) is not"),
        (Box::new(action(10, "x", json!(60.0))), "action 10 (deploy_recalled): (60, 12) is not"),
        (Box::new(place(11, 1.0, 47.5)), "action 11 (deploy): (1, 47.5) is not"),
        (Box::new(action(4, "tick", json!(cocsim::rules::BATTLE_TICKS))), "action 4 (cast): tick 10800 is outside the battle"),
        (Box::new(action(2, "tick", json!(-5))), "action 2 (ability): tick -5"),
        (Box::new(action(8, "tick", json!(20000))), "action 8 (open_siege): tick 20000"),
        (Box::new(|v| (v["deploys"][0]["x"], v["deploys"][0]["y"]) = (json!(20.5), json!(23.5))), "deploy 0: (20.5, 23.5) is not a legal deploy spot"),
    ];
    for (f, words) in &cases {
        let found = change(f.as_ref());
        assert!(found.iter().any(|p| p.contains(words)), "expected '{words}' in {found:?}");
    }
    // Without an army a plan has no troops to deploy; the run's army gives them, and caps a plan army's troops.
    let troops_only = full_plan(json!({ "deploys": [{ "tick": 0, "troop": "Barbarian", "count": 2, "x": 1.0, "y": 1.0 }] }));
    assert!(eval::check_plan(&data, &troops_only, None, &zone).unwrap_err().contains("not in the loadout"));
    let run = plan::parse_army("Barbarian:2").unwrap();
    assert!(eval::check_plan(&data, &troops_only, Some(&run), &zone).is_ok());
    assert!(eval::check_plan(&data, &full_plan(ok.clone()), Some(&run), &zone).unwrap_err().contains("army: 4 Barbarian, the run's army has 2"));
    let spells_only = full_plan(json!({ "army": { "spells": { "Lightning": 1 } },
        "deploys": [{ "tick": 0, "troop": "Barbarian", "count": 3, "x": 1.0, "y": 1.0 }] }));
    assert!(eval::check_plan(&data, &spells_only, Some(&run), &zone).unwrap_err().contains("3 Barbarian deployed, 2 left"));
    assert!(eval::check_plan(&data, &spells_only, None, &zone).is_err(), "an army without troops deploys none");
}

#[test]
fn the_eval_picks_the_battle_seed_not_the_plan() {
    let mut v = full_data_value();
    v["buildings"]["Random Tower"] = common::entity(json!({ "BuildingClass": "Defense", "Width": 3, "BuildingW": 2, "Hitpoints": 3000,
        "DPS": 60, "AttackSpeed": 1000, "AttackRange": 1000, "GroundTargets": true, "RandomizeTarget": true }));
    let data = GameData::from_value(v).unwrap();
    let base = layout(json!([{ "defId": "town-hall", "x": 20, "y": 20 }, { "defId": "random-tower", "x": 14, "y": 14 },
                             { "defId": "random-tower", "x": 27, "y": 26 }]));
    let drops = json!([{ "tick": 0, "troop": "Barbarian", "count": 10, "x": 21.0, "y": 8.5 }]);
    let plain = plan_of(drops.clone());
    let seeded = full_plan(json!({ "deploys": drops, "seed": 5 }));
    let outcome = |p: &Plan, seed| {
        let o = eval::play(&data, &base, p, seed).unwrap().unwrap().0;
        (o.percent, o.ticks)
    };
    let by_seed: Vec<_> = (0..6).map(|s| outcome(&plain, s)).collect();
    assert!(by_seed.iter().any(|o| *o != by_seed[0]), "seeds matter on this base: {by_seed:?}");
    for s in 0..6 {
        assert_eq!(outcome(&seeded, s), by_seed[s as usize], "seed {s}: the plan's seed 5 is ignored");
    }
}

#[test]
fn plans_and_cmd_planners_bring_their_own_army() {
    let dir = tmp("full-loadout");
    fixture(&dir);
    let data = full_data();
    let suite = eval::build_suite(&data, "x", &dir, &spec()).unwrap();
    let corner = |t: i64, kind: &str, extra: Value| {
        let mut a = json!({ "type": kind, "tick": t, "x": -2.5, "y": -2.5 });
        a.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        a
    };
    let full = json!({ "army": { "troops": { "Barbarian": 5 }, "heroes": [{ "name": "King", "pet": "Yak" }], "spells": { "Lightning": 1 } },
        "actions": [corner(0, "deploy", json!({ "troop": "Barbarian", "count": 5 })), corner(20, "deploy_hero", json!({ "hero": "King" })),
                    { "type": "cast", "tick": 40, "spell": "Lightning", "x": 22.0, "y": 22.0 },
                    { "type": "ability", "hero": "King", "when": { "percent_at_least": 10 } }] });
    let plans = dir.join("plans");
    std::fs::create_dir_all(&plans).unwrap();
    // h0 as a cocplan report holds it (under "plan", battles in "search"); h1 over the camp's housing.
    std::fs::write(plans.join("h0.json"), json!({ "base": "h0", "plan": full, "search": { "battles": 96 }, "outcome": {} }).to_string()).unwrap();
    let mut over = full.clone();
    over["army"]["troops"]["Barbarian"] = json!(21);
    std::fs::write(plans.join("h1.json"), over.to_string()).unwrap();
    let (policy, _) = Policy::parse(&format!("plans:{}", plans.display())).unwrap();
    let runner = Runner::new(&data, &suite, &dir, policy, "").unwrap();
    let cases = eval::cases(&suite, "heldout", None, None).unwrap();
    let rows = runner.run(&cases, 1, 1, false).unwrap();
    let (h0, h1): (Vec<&Row>, Vec<&Row>) = rows.iter().partition(|r| r.base == "h0");
    assert!(h0.iter().all(|r| !r.invalid && r.policy_battles == Some(96)), "{:?}", h0[0].reason);
    assert!(h0.iter().all(|r| r.ticks > 0), "played: {h0:?}");
    assert!(h1.iter().all(|r| r.invalid && r.reason.as_ref().unwrap().contains("army: troop")), "{:?}", h1[0].reason);
    // With a run army, the plan's troops must fit in it.
    let (policy, _) = Policy::parse(&format!("plans:{}", plans.display())).unwrap();
    let rows = Runner::new(&data, &suite, &dir, policy, "Barbarian:3").unwrap().run(&cases[..1], 1, 1, false).unwrap();
    assert!(rows.iter().all(|r| r.invalid && r.reason.as_ref().unwrap().contains("the run's army has 3")), "{:?}", rows[0].reason);
    // Built-in policies need the run's army.
    assert!(Runner::new(&data, &suite, &dir, Policy::Blind, "").is_err());

    // A cmd: planner is told the army is its own to choose, and its full plan is played.
    let seen = dir.join("seen-full.json");
    let command = format!("cat > {}; echo '{}'", seen.display(), full);
    let (policy, _) = Policy::parse(&format!("cmd:{command}")).unwrap();
    let runner = Runner::new(&data, &suite, &dir, policy, "").unwrap();
    let rows = runner.run(&cases[..1], 1, 1, false).unwrap();
    assert!(rows.iter().all(|r| !r.invalid), "{:?}", rows[0].reason);
    let input: Value = serde_json::from_str(&std::fs::read_to_string(&seen).unwrap()).unwrap();
    assert_eq!(input["army"], Value::Null);
}

fn cocplan(args: &[String]) -> (bool, String, String) {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_cocplan")).args(args).output().unwrap();
    (out.status.success(), String::from_utf8_lossy(&out.stdout).into_owned(), String::from_utf8_lossy(&out.stderr).into_owned())
}

#[test]
fn cocplan_borrows_traps_only_from_the_training_pool() {
    let dir = fresh("cocplan");
    let layouts = dir.join("layouts");
    fixture(&layouts);
    let data = data();
    let suite = eval::build_suite(&data, "x", &layouts, &spec()).unwrap();
    let suite_path = dir.join("suite.json");
    std::fs::write(&suite_path, serde_json::to_string_pretty(&suite).unwrap()).unwrap();
    let data_path = dir.join("data.json");
    write(&data_path, &data_value());
    let p = |path: &Path| path.to_str().unwrap().to_string();
    let args = |extra: &[&str]| -> Vec<String> {
        let mut a: Vec<String> = ["--data", &p(&data_path), "--layouts", &p(&layouts.join("main")), "--army", "Barbarian:3", "--split", "heldout",
            "--only", "h0", "--population", "4", "--elite", "2", "--iterations", "1", "--beliefs", "2", "--threads", "1"]
            .iter().map(|s| s.to_string()).collect();
        a.extend(extra.iter().map(|s| s.to_string()));
        a
    };
    // A layouts folder is no training pool: its train split holds dev bases and near-copies of eval bases.
    let (ok, _, err) = cocplan(&args(&["--suite", &p(&suite_path), "--donors", &p(&layouts.join("main"))]));
    assert!(!ok && err.contains("not a training-pool folder"), "{err}");
    // An edited pool is refused too.
    let pool = dir.join("pools/pool");
    eval::write_trainpool(&suite, &layouts, &pool).unwrap();
    let (ok, out, err) = cocplan(&args(&["--suite", &p(&suite_path), "--donors", &p(&pool)]));
    assert!(ok, "{err}");
    assert!(out.lines().any(|l| l.starts_with("h0")), "{out}");
    let extra = layouts.join("main/h0.json");
    std::fs::copy(&extra, pool.join("main/h0.json")).unwrap();
    let (ok, _, err) = cocplan(&args(&["--suite", &p(&suite_path), "--donors", &p(&pool)]));
    assert!(!ok && err.contains("main/h0.json is not a training file"), "{err}");
    // Without --donors the suite's pool is written for the run from the layouts root.
    let (ok, out, err) = cocplan(&args(&["--suite", &p(&suite_path)]));
    assert!(ok && out.lines().any(|l| l.starts_with("h0")), "{err}");
    // No suite, no guesses: refused unless the planner plans on the scouted base alone.
    let (ok, _, err) = cocplan(&args(&["--suite", "/nonexistent/suite.json"]));
    assert!(!ok && err.contains("--suite"), "{err}");
    let (ok, _, err) = cocplan(&args(&["--suite", "/nonexistent/suite.json", "--beliefs", "0"]));
    assert!(ok, "{err}");
}
