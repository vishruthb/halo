mod common;
use common::*;
use serde_json::json;

use cocsim::army::Loadout;
use cocsim::battle::Event;
use cocsim::env::{slot_edge, Env, EnvConfig, Shared, VecEnv, ACTION_LEN, DEPLOY_SLOTS, INFO_LEN};
use cocsim::plan::{scouted, DeployZone};
use std::sync::Arc;

/// The fixture plus a stationary long-range troop (reach 300 hundredths = 1536 units, 10000 per hit every 62 ticks)
/// and a hidden building.
fn env_data() -> cocsim::data::GameData {
    data_with(|v| {
        v["troops"]["Turret"] = entity(json!({ "Hitpoints": 1000, "DPS": 100, "AttackSpeed": 1000, "AttackRange": 300, "Speed": 0, "HousingSpace": 1 }));
        v["buildings"]["Secret"] = entity(json!({ "BuildingClass": "Defense", "Width": 2, "BuildingW": 2, "Hitpoints": 500, "Hidden": true }));
    })
}

/// Town Hall at (10, 10), footprint 4 (red zone x and y in (9, 15)); Gold Mine at (30, 30), footprint 3.
fn base() -> serde_json::Value {
    json!([{ "defId": "town-hall", "x": 10, "y": 10 }, { "defId": "gold-mine", "x": 30, "y": 30 }])
}

fn shared(objects: serde_json::Value, loadout: serde_json::Value, cfg: EnvConfig) -> Arc<Shared> {
    let data = Arc::new(env_data());
    let l: Loadout = serde_json::from_value(loadout).unwrap();
    Arc::new(Shared::new(data, &[layout(objects)], vec![l], cfg).unwrap())
}

fn cfg(gamma: f64, skip: bool) -> EnvConfig {
    EnvConfig { gamma, skip_forced_waits: skip, ..EnvConfig::default() }
}

/// Slot 4 sits on the top edge at s = 4.5 * 4 / 64 = 0.28125, x = -3 + 0.28125 * 50 = 11.0625. Walking down from
/// y = -2.75 in half tiles, the first cell inside the Town Hall's red zone (centre y 9.25 > 9) stops it at y = 8.75.
const SLOT: i32 = 4;
const SLOT_POINT: (f64, f64) = (11.0625, 8.75);

fn act(kind: i32, slot: i32, target: i32, offset: i32, count: i32) -> [i32; ACTION_LEN] {
    [kind, slot, target, offset, count]
}

const WAIT: [i32; ACTION_LEN] = [0, 0, 0, 0, 0];

#[test]
fn deploy_points_match_the_scouted_deploy_zone_and_follow_falling_buildings() {
    let objects = json!([{ "defId": "town-hall", "x": 10, "y": 10 }, { "defId": "gold-mine", "x": 30, "y": 30 },
        { "defId": "archer-tower", "x": 20, "y": 2 }, { "defId": "wall", "x": 5, "y": 40 }, { "defId": "secret", "x": 36, "y": 12 }]);
    let s = shared(objects.clone(), json!({ "troops": { "Barbarian": 5 } }), EnvConfig::default());
    let mut env = Env::new(s, 1);
    let data = env_data();
    let zone = DeployZone::new(&data, &scouted(&data, &layout(objects)));
    let points = env.deploy_points().to_vec();
    assert_eq!(points.len(), DEPLOY_SLOTS);
    for (k, p) in points.iter().enumerate() {
        assert_eq!(*p, zone.point(slot_edge(k)), "slot {k}");
    }
    assert_eq!(points[SLOT as usize], SLOT_POINT);
    // Slot 0: x = -3 + 0.03125 * 50 = -1.4375 crosses no red zone, so it walks to the last cell, y = 46.75.
    assert_eq!(points[0], (-1.4375, 46.75));
    // With the Town Hall down, slot 4's column is open to the bottom edge too.
    env.battle_mut().buildings[0].alive = false;
    assert_eq!(env.deploy_points()[SLOT as usize], (11.0625, 46.75));
}

#[test]
fn shaping_pays_destruction_when_it_happens_and_telescopes_to_the_final_reward() {
    // 10 Turrets deployed at slot 4 at tick 0 stand 896 units above the Town Hall's solid base (y0 = 5376, the
    // turret at y = 8.75 * 512 = 4480), inside their 1536 reach: first volley at tick 62, 10 x 10000 = the Town
    // Hall's 100000. That is 1 of 2 buildings: 50%, 2 stars, R = 2 + 0.5 = 2.5. The Gold Mine is out of reach, so
    // the battle runs to 10800 ticks: 360 decisions of 30 ticks.
    let gamma = 0.99;
    let s = shared(base(), json!({ "troops": { "Turret": 10 } }), cfg(gamma, false));
    let mut env = Env::new(s, 7);
    let mut rewards = vec![env.step(&act(1, SLOT, 0, 0, 4)).reward];
    loop {
        let out = env.step(&WAIT);
        rewards.push(out.reward);
        if out.done {
            assert_eq!(out.info, [out.info[0], 2.0, 50.0, 10800.0, 360.0, 0.0]);
            break;
        }
    }
    assert_eq!(rewards.len(), 360);
    // Steps 0 and 1 (ticks 0..59): nothing falls. Step 2 (ticks 60..89) pays gamma * Phi = 0.99 * 2.5; then each
    // step pays (gamma - 1) * 2.5 while nothing changes; the last pays R - Phi = 0.
    assert_eq!(&rewards[..2], &[0.0, 0.0]);
    assert!((rewards[2] - 2.475).abs() < 1e-12);
    assert!(rewards[3..359].iter().all(|r| (r + 0.025).abs() < 1e-12));
    assert!(rewards[359].abs() < 1e-12);
    let discounted: f64 = rewards.iter().enumerate().map(|(t, r)| gamma.powi(t as i32) * r).sum();
    assert!((discounted - gamma.powi(359) * 2.5).abs() < 1e-9, "{discounted}");
}

#[test]
fn forced_waits_are_skipped_and_an_army_with_nothing_left_runs_the_battle_out() {
    // Same attack with skip_forced_waits: once the turrets are down nothing but waiting is legal, so the first
    // step runs to the time limit and pays R - Phi(start) = 2.5.
    let s = shared(base(), json!({ "troops": { "Turret": 10 } }), cfg(0.99, true));
    let mut env = Env::new(s, 7);
    let out = env.step(&act(1, SLOT, 0, 0, 4));
    assert!(out.done);
    assert!((out.reward - 2.5).abs() < 1e-12);
    assert_eq!(out.info, [2.5, 2.0, 50.0, 10800.0, 1.0, 0.0]);

    // One Barbarian under an Archer Tower at (20, 2) (centre 21.5, 3.5; range 10 tiles; red zone y in (1, 6)):
    // slot 7 (x = -3 + 7.5 * 50 / 16 = 20.4375) stops at y = 0.75, 2.95 tiles from the tower. Shots at 0, 31, 62,
    // 93, 124 of 7250 kill its 31000 on the 5th, at tick 124. From then no unit is alive and nothing is held, so
    // the battle ends with that tick (the clock reads 125), not at the end of the decision interval (150): 0%.
    let tower = json!([{ "defId": "archer-tower", "x": 20, "y": 2 }]);
    let s = shared(tower, json!({ "troops": { "Barbarian": 1 } }), cfg(0.99, true));
    let mut env = Env::new(s, 7);
    assert_eq!(env.deploy_points()[7], (20.4375, 0.75));
    let out = env.step(&act(1, 7, 0, 0, 0));
    assert!(out.done);
    assert_eq!(died(&env.battle().events, "Barbarian"), vec![124]);
    assert_eq!(out.info, [0.0, 0.0, 0.0, 125.0, 1.0, 0.0]);
}

#[test]
fn spells_still_held_do_not_keep_the_battle_going() {
    // The same Barbarian with a Lightning spell held (rules::HELD_SPELLS_KEEP_BATTLE_OPEN = false). Casting stays
    // legal while it lives (types: 0 wait, 1 Barbarian, 2 siege, 3 open, 4 cc, 5 cast Lightning), so no wait is
    // forced: decisions at ticks 0 (deploy), 30, 60, 90 and 120 (waits). It dies at tick 124; no unit is alive and
    // none is left to deploy, so the battle ends then (clock 125) in the fifth decision, the spell unused.
    let tower = json!([{ "defId": "archer-tower", "x": 20, "y": 2 }]);
    let s = shared(tower, json!({ "troops": { "Barbarian": 1 }, "spells": { "Lightning": 1 } }), cfg(0.99, true));
    let mut env = Env::new(s, 7);
    assert_eq!(mask_types(&env), vec![1, 1, 0, 0, 0, 1]);
    let mut out = env.step(&act(1, 7, 0, 0, 0));
    for _ in 0..4 {
        assert!(!out.done);
        assert_eq!(mask_types(&env)[5], 1);
        out = env.step(&WAIT);
    }
    assert!(out.done);
    assert_eq!(out.info, [0.0, 0.0, 0.0, 125.0, 5.0, 0.0]);
    assert_eq!(env.battle().reserve().spells.get("Lightning"), Some(&1));
}

fn mask_types(env: &Env) -> Vec<u8> {
    let l = &env.shared().layout;
    let mut m = vec![0u8; l.mask_dim];
    env.mask(&mut m);
    m[..l.heads[0]].to_vec()
}

#[test]
fn the_action_types_come_from_the_loadout_and_masks_follow_the_battle() {
    let loadout = json!({ "heroes": [{ "name": "King", "equipment": ["Vial"] }], "spells": { "Lightning": 2, "Rage": 1 },
        "siege": "Wrecker", "cc_troops": { "Barbarian": 3 }, "cc_spells": { "Lightning": 1 }, "troops": { "Barbarian": 5 } });
    let s = shared(base(), loadout, cfg(0.99, false));
    // Types: 0 wait, 1 deploy Barbarian, 2 deploy_hero King, 3 deploy_siege, 4 open_siege, 5 deploy_cc,
    // 6 cast Lightning, 7 cast Rage, 8 cast Lightning (cc), 9 ability King.
    let spec = s.spec_json();
    assert_eq!(spec["type_names"][6], "cast Lightning");
    assert_eq!(spec["type_names"][8], "cast Lightning (cc)");
    assert_eq!(spec["categories"], json!([0, 1, 2, 3, 4, 5, 6, 6, 6, 7]));
    assert_eq!(s.layout.heads, [10, DEPLOY_SLOTS, 160, 9, 5]);
    let mut env = Env::new(s, 3);
    assert_eq!(mask_types(&env), vec![1, 1, 1, 1, 0, 1, 1, 1, 1, 0]);
    // Tick 0: the ability before the hero is down is illegal and taken as a wait.
    env.step(&act(9, 0, 0, 0, 0));
    // Tick 30: the King comes down; its Vial ability (KingRage, player input) is now ready.
    env.step(&act(2, SLOT, 0, 0, 0));
    assert_eq!(mask_types(&env), vec![1, 1, 0, 1, 0, 1, 1, 1, 1, 1]);
    let mut obs = vec![0f32; env.shared().layout.obs_dim];
    env.observe(&mut obs);
    let u = env.shared().layout.units.0;
    // Unit slot 0 is the King: present, a hero, at full health, unit id 2 (Barbarian, King, Wrecker).
    assert_eq!((obs[u], obs[u + 2], obs[u + 8], obs[u + 14]), (1.0, 1.0, 1.0, 2.0));
    // Tick 60: the button; the ability is used up.
    env.step(&act(9, 0, 0, 0, 0));
    assert_eq!(mask_types(&env)[9], 0);
    // Tick 90: the Wrecker takes the Clan Castle troops; it can be opened, the castle is empty.
    env.step(&act(3, SLOT, 0, 0, 0));
    assert_eq!(mask_types(&env), vec![1, 1, 0, 0, 1, 0, 1, 1, 1, 0]);
    // Tick 120: open it.
    env.step(&act(4, 0, 0, 0, 0));
    assert_eq!(mask_types(&env)[4], 0);
    // Tick 150: the Clan Castle Lightning at the Gold Mine (entity 1, centre 31.5, 31.5), offset 4 (none).
    // Tick 180: a camp Lightning at offset 0, 1.5 tiles up and left: (30, 30).
    env.step(&act(8, 0, 1, 4, 0));
    env.step(&act(6, 0, 1, 0, 0));
    assert_eq!(mask_types(&env), vec![1, 1, 0, 0, 0, 0, 1, 1, 0, 0]);
    // Tick 210: count bucket 2 (4 troops) of 5; tick 240: bucket 4 (all) deploys the last one.
    env.step(&act(1, SLOT, 0, 0, 2));
    assert_eq!(mask_types(&env)[1], 1);
    env.step(&act(1, SLOT, 0, 0, 4));
    assert_eq!(mask_types(&env)[1], 0);

    let events = &env.battle().events;
    let hero = events.iter().find_map(|e| match e {
        Event::HeroDeployed { tick, hero, .. } => Some((*tick, hero.clone())),
        _ => None,
    });
    assert_eq!(hero, Some((30, "King".to_string())));
    assert_eq!(starts(events, "KingRage"), vec![60]);
    assert!(events.iter().any(|e| matches!(e, Event::SiegeOpened { tick: 120, .. })));
    assert!(events.contains(&Event::CcReleased { tick: 120, count: 3 }));
    let casts: Vec<(i64, f64, f64)> = events.iter().filter_map(|e| match e {
        Event::SpellCast { tick, x, y, .. } => Some((*tick, *x, *y)),
        _ => None,
    }).collect();
    assert_eq!(casts, vec![(150, 31.5, 31.5), (180, 30.0, 30.0)]);
    let ticks: Vec<i64> = deployed(events, "Barbarian").into_iter().map(|d| d.0).collect();
    assert_eq!(ticks, vec![120, 120, 120, 210, 210, 210, 210, 240]);
    assert_eq!(env.summary()[5], 1.0, "one illegal action");
    assert!(!env.battle().warnings.iter().any(|w| w.contains("at tick")), "{:?}", env.battle().warnings);
}

#[test]
fn hidden_buildings_stay_out_of_the_observation_and_the_targets() {
    // The hidden building comes first in the layout but takes the slot after the Town Hall's, so an empty slot
    // never sits before a seen one.
    let objects = json!([{ "defId": "secret", "x": 20, "y": 20 }, { "defId": "town-hall", "x": 10, "y": 10 }]);
    let s = shared(objects, json!({ "spells": { "Lightning": 1 } }), EnvConfig::default());
    let env = Env::new(s, 1);
    let l = env.shared().layout.clone();
    let mut obs = vec![0f32; l.obs_dim];
    env.observe(&mut obs);
    let fb = l.buildings.2;
    let th = &obs[0..fb];
    // The Town Hall: present, standing, centre (12, 12) of 44 tiles, footprint 4, full health, class Town Hall,
    // building id 4 (Archer Tower, Gold Mine, Secret, Town Hall, Wall).
    assert_eq!((th[0], th[1], th[4], th[5], th[6], th[22]), (1.0, 1.0, 1.0, 1.0, 1.0, 4.0));
    assert!((th[2] - 12.0 / 44.0).abs() < 1e-6 && (th[3] - 12.0 / 44.0).abs() < 1e-6);
    assert!(obs[fb..2 * fb].iter().all(|&v| v == 0.0), "the hidden building is not seen");
    let mut m = vec![0u8; l.mask_dim];
    env.mask(&mut m);
    let targets = &m[l.heads[0] + l.heads[1]..l.heads[0] + l.heads[1] + l.heads[2]];
    assert_eq!(&targets[..3], &[1, 0, 0]);
}

#[test]
fn building_features_read_the_weapon_as_the_battle_fires_it() {
    // Archer Tower: DPS 145 every 500 ms = 31 ticks, 145 * 500 / 10 = 7250 hundredths a shot, so 7250 * 60 / 31 =
    // 14032.26 hundredths (140.32 HP) a second; range 1000 hundredths of a tile = 10 of 12 tiles. Burster: DPS 100
    // every 1000 ms = 62 ticks in bursts of 4 shots 160 ms = 10 ticks apart, 100 * 1000 / 10 / 4 = 2500 a shot; the
    // reload runs from the last shot (rules::BURST_RELOAD_AFTER_LAST_SHOT), so a burst takes 62 + 3 * 10 = 92 ticks:
    // 2500 * 4 * 60 / 92 = 6521.74 hundredths (65.22 HP) a second. The feature is HP per second / 1000.
    let data = Arc::new(data_with(|v| {
        v["buildings"]["Burster"] = entity(json!({ "BuildingClass": "Defense", "Width": 3, "Hitpoints": 1000, "DPS": 100,
            "AttackSpeed": 1000, "BurstCount": 4, "BurstDelay": 160, "AttackRange": 600, "GroundTargets": true }));
    }));
    let objects = json!([{ "defId": "archer-tower", "x": 10, "y": 10 }, { "defId": "burster", "x": 20, "y": 20 }]);
    let l: Loadout = serde_json::from_value(json!({ "troops": { "Barbarian": 1 } })).unwrap();
    let s = Arc::new(Shared::new(data, &[layout(objects)], vec![l], EnvConfig::default()).unwrap());
    let env = Env::new(s, 1);
    let lay = env.shared().layout.clone();
    let mut obs = vec![0f32; lay.obs_dim];
    env.observe(&mut obs);
    let fb = lay.buildings.2;
    let (tower, burster) = (&obs[..fb], &obs[fb..2 * fb]);
    assert!((tower[14] - 0.14032258).abs() < 1e-6, "{}", tower[14]);
    assert!((tower[15] - 10.0 / 12.0).abs() < 1e-6);
    assert_eq!((tower[16], tower[17], tower[18]), (1.0, 1.0, 0.0));
    assert!((burster[14] - 0.06521739).abs() < 1e-6, "{}", burster[14]);
    assert_eq!((burster[16], burster[17]), (0.0, 1.0));
}

#[test]
fn a_reset_clones_the_template_and_replays_identically() {
    let loadout = json!({ "heroes": [{ "name": "King" }], "troops": { "Barbarian": 10 }, "spells": { "Rage": 1 } });
    let objects = json!([{ "defId": "town-hall", "x": 10, "y": 10 }, { "defId": "archer-tower", "x": 20, "y": 20 }]);
    let s = shared(objects, loadout, cfg(0.99, true));
    // Types: 0 wait, 1 Barbarian, 2 deploy King, 3 siege, 4 open, 5 cc, 6 cast Rage, 7 ability King.
    let script = [act(1, 10, 0, 0, 2), act(2, 30, 0, 0, 0), act(7, 0, 0, 0, 0), act(1, 50, 0, 0, 4), act(6, 0, 1, 4, 0)];
    let play = |env: &mut Env| {
        let mut trace = Vec::new();
        let mut obs = vec![0f32; env.shared().layout.obs_dim];
        for a in script.iter().cycle().take(40) {
            let out = env.step(a);
            env.observe(&mut obs);
            trace.push((out.reward, out.done, obs.clone()));
            if out.done {
                break;
            }
        }
        trace
    };
    let (mut a, mut b) = (Env::new(s.clone(), 5), Env::new(s, 5));
    let first = play(&mut a);
    assert_eq!(first, play(&mut b));
    a.reset_to(0, 0, 9);
    b.reset_to(0, 0, 9);
    assert_eq!(play(&mut a), play(&mut b));
}

#[test]
fn a_recorded_plan_carries_the_battle_seed_and_replays_the_episode() {
    let loadout = json!({ "heroes": [{ "name": "King" }], "troops": { "Barbarian": 10 }, "spells": { "Rage": 1 } });
    let objects = json!([{ "defId": "town-hall", "x": 10, "y": 10 }, { "defId": "archer-tower", "x": 20, "y": 20 }]);
    let mut env = Env::new(shared(objects.clone(), loadout, cfg(0.99, true)), 5);
    env.record = true;
    env.reset_to(0, 0, 9);
    let script = [act(1, 10, 0, 0, 2), act(2, 30, 0, 0, 0), act(7, 0, 0, 0, 0), act(1, 50, 0, 0, 4), act(6, 0, 1, 4, 0)];
    for a in script.iter().cycle().take(400) {
        if env.step(a).done {
            break;
        }
    }
    assert!(env.done());
    let plan = env.plan();
    assert_eq!(plan.seed, Some(9));
    let json = serde_json::to_value(&plan).unwrap();
    assert_eq!(json["seed"], 9);
    // cocsim's replay: the layout, then the plan with its army, actions and seed.
    let data = env_data();
    let mut b = cocsim::battle::Battle::new(&data, &layout(objects)).unwrap();
    b.schedule(&data, &serde_json::from_value(json).unwrap()).unwrap();
    let out = b.run();
    assert_eq!((out.ticks, out.percent), (env.battle().tick, env.battle().percent()));
}

#[test]
fn vecenv_steps_every_environment_and_resets_finished_episodes() {
    let s = shared(base(), json!({ "troops": { "Turret": 10 } }), cfg(0.99, true));
    let l = s.layout.clone();
    let n = 5;
    let mut v = VecEnv::new(s, n, 2, 11);
    let (mut obs, mut mask) = (vec![0f32; n * l.obs_dim], vec![0u8; n * l.mask_dim]);
    v.reset(&mut obs, &mut mask).unwrap();
    let start = obs.clone();
    let (mut reward, mut done, mut info) = (vec![0f32; n], vec![0u8; n], vec![0f32; n * INFO_LEN]);
    let actions: Vec<i32> = (0..n).flat_map(|_| act(1, SLOT, 0, 0, 4)).collect();
    v.step(&actions, &mut obs, &mut mask, &mut reward, &mut done, &mut info).unwrap();
    // Every environment plays the 2.5 attack in one step, reports it, and starts over at the template.
    assert_eq!(done, vec![1; n]);
    assert_eq!(reward, vec![2.5; n]);
    for k in 0..n {
        assert_eq!(&info[k * INFO_LEN..(k + 1) * INFO_LEN], &[2.5, 2.0, 50.0, 10800.0, 1.0, 0.0]);
    }
    assert_eq!(obs, start);
}

#[test]
fn vecenv_results_do_not_depend_on_how_many_threads_share_the_environments() {
    // Environments are handed to whichever worker is free, so the same seed must give the same trajectories with one
    // thread or four. Mixed actions make the environments finish and reset at different steps.
    let loadout = json!({ "heroes": [{ "name": "King" }], "troops": { "Barbarian": 10 }, "spells": { "Rage": 1 } });
    let objects = json!([{ "defId": "town-hall", "x": 10, "y": 10 }, { "defId": "archer-tower", "x": 20, "y": 20 }]);
    let script = [act(1, 10, 0, 0, 2), act(2, 30, 0, 0, 0), act(7, 0, 0, 0, 0), act(1, 50, 0, 0, 4), act(6, 0, 1, 4, 0), WAIT];
    let n = 7;
    let trace = |threads: usize| {
        let s = shared(objects.clone(), loadout.clone(), cfg(0.99, true));
        let l = s.layout.clone();
        let mut v = VecEnv::new(s, n, threads, 3);
        let (mut obs, mut mask) = (vec![0f32; n * l.obs_dim], vec![0u8; n * l.mask_dim]);
        let (mut reward, mut done, mut info) = (vec![0f32; n], vec![0u8; n], vec![0f32; n * INFO_LEN]);
        v.reset(&mut obs, &mut mask).unwrap();
        let mut out = Vec::new();
        for t in 0..40 {
            let actions: Vec<i32> = (0..n).flat_map(|k| script[(t + k) % script.len()]).collect();
            v.step(&actions, &mut obs, &mut mask, &mut reward, &mut done, &mut info).unwrap();
            out.push((obs.clone(), mask.clone(), reward.clone(), done.clone(), info.clone()));
        }
        out
    };
    let one = trace(1);
    assert!(one.iter().any(|s| s.3.contains(&1)), "no episode finished");
    assert!(one == trace(4));
}

#[test]
fn the_c_abi_builds_steps_and_describes_the_environments() {
    use cocsim::ffi::*;
    use std::ffi::CString;
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("env_ffi");
    std::fs::create_dir_all(dir.join("bases")).unwrap();
    let mut export = export();
    export["troops"]["Turret"] = entity(json!({ "Hitpoints": 1000, "DPS": 100, "AttackSpeed": 1000, "AttackRange": 300, "Speed": 0, "HousingSpace": 1 }));
    std::fs::write(dir.join("export.json"), export.to_string()).unwrap();
    // A training-pool folder (coceval trainpool) holding base "a"; the env refuses anything else.
    let a = json!({ "name": "a", "buildings": base() }).to_string();
    std::fs::create_dir_all(dir.join("bases/main")).unwrap();
    std::fs::write(dir.join("bases/main/a.json"), &a).unwrap();
    let pool = json!({ "format": cocsim::eval::TRAINPOOL_FORMAT, "suite": "t", "version": 1, "suite_checksum": "x", "symmetries": [0],
        "bases": [{ "path": "main/a.json", "group": "a", "sha256": cocsim::eval::sha256(a.as_bytes()) }] });
    std::fs::write(dir.join("bases/index.json"), pool.to_string()).unwrap();
    // A layouts folder (an index of slugs and splits) is refused even for its train split.
    std::fs::create_dir_all(dir.join("plain")).unwrap();
    std::fs::write(dir.join("plain/index.json"), json!([{ "slug": "a", "split": "train" }]).to_string()).unwrap();
    std::fs::write(dir.join("plain/a.json"), &a).unwrap();
    let config = json!({ "data": dir.join("export.json"), "layouts": dir.join("bases"), "split": "train",
        "loadouts": [{ "troops": { "Turret": 10 } }], "envs": 3, "threads": 2, "seed": 1, "env": { "gamma": 0.99 } });
    let config = CString::new(config.to_string()).unwrap();
    let mut err = vec![0u8; 256];
    unsafe {
        let v = cocsim_vec_new(config.as_ptr(), err.as_mut_ptr() as *mut _, err.len());
        assert!(!v.is_null(), "{}", String::from_utf8_lossy(&err));
        let need = cocsim_vec_spec(v, std::ptr::null_mut(), 0);
        let mut text = vec![0u8; need + 1];
        assert_eq!(cocsim_vec_spec(v, text.as_mut_ptr() as *mut _, text.len()), need);
        let spec: serde_json::Value = serde_json::from_slice(&text[..need]).unwrap();
        assert_eq!(spec["layouts"], json!(["a"]));
        assert_eq!(spec["envs"], 3);
        let (od, md) = (spec["layout"]["obs_dim"].as_u64().unwrap() as usize, spec["layout"]["mask_dim"].as_u64().unwrap() as usize);
        let (mut obs, mut mask) = (vec![0f32; 3 * od], vec![0u8; 3 * md]);
        assert_eq!(cocsim_vec_reset(v, obs.as_mut_ptr(), mask.as_mut_ptr()), 0);
        let actions: Vec<i32> = (0..3).flat_map(|_| act(1, SLOT, 0, 0, 4)).collect();
        let (mut reward, mut done, mut info) = (vec![0f32; 3], vec![0u8; 3], vec![0f32; 3 * INFO_LEN]);
        let r = cocsim_vec_step(v, actions.as_ptr(), obs.as_mut_ptr(), mask.as_mut_ptr(), reward.as_mut_ptr(), done.as_mut_ptr(), info.as_mut_ptr());
        assert_eq!(r, 0);
        assert_eq!(reward, vec![2.5; 3]);
        assert_eq!(done, vec![1; 3]);
        cocsim_vec_free(v);
        let bad = CString::new("{\"data\": \"/nonexistent\"}").unwrap();
        assert!(cocsim_vec_new(bad.as_ptr(), err.as_mut_ptr() as *mut _, err.len()).is_null());
        assert!(String::from_utf8_lossy(&err).starts_with("config"));
        let plain = json!({ "data": dir.join("export.json"), "layouts": dir.join("plain"), "split": "train", "loadouts": [{ "troops": { "Turret": 10 } }] });
        let plain = CString::new(plain.to_string()).unwrap();
        err.fill(0);
        assert!(cocsim_vec_new(plain.as_ptr(), err.as_mut_ptr() as *mut _, err.len()).is_null());
        assert!(String::from_utf8_lossy(&err).contains("not a training-pool folder"), "{}", String::from_utf8_lossy(&err));
    }
}

#[test]
fn the_default_discount_pays_a_long_battle_as_much_as_a_short_one() {
    // The Turret attack above with the default config (gamma 1), once step by step (360 decisions to the time limit)
    // and once skipping the forced waits (1 decision): both return R = 2.5. With gamma 0.995 the long one would be
    // worth 0.995^359 x 2.5, about 0.41, and a policy would be paid for ending battles sooner.
    let ret = |skip: bool| {
        let cfg = EnvConfig { skip_forced_waits: skip, ..EnvConfig::default() };
        let gamma = cfg.gamma;
        let mut env = Env::new(shared(base(), json!({ "troops": { "Turret": 10 } }), cfg), 7);
        let mut out = env.step(&act(1, SLOT, 0, 0, 4));
        let (mut sum, mut t) = (out.reward, 0);
        while !out.done {
            out = env.step(&WAIT);
            t += 1;
            sum += gamma.powi(t) * out.reward;
        }
        (sum, out.info[4])
    };
    let (long, short) = (ret(false), ret(true));
    assert_eq!((long.1, short.1), (360.0, 1.0));
    assert!((long.0 - 2.5).abs() < 1e-9 && (short.0 - 2.5).abs() < 1e-9, "{long:?} {short:?}");
}

#[test]
fn the_summary_counts_stars_as_the_battle_does() {
    // One Lightning fells 47 of 95 counted buildings: the percent shows 50, but 49.47% earns no star (rules::stars),
    // and the episode summary reads the battle's stars (through the env's stars, which the reward reads too), not a
    // formula of its own on the shown percent.
    let data = Arc::new(strike_data());
    let l: Loadout = serde_json::from_value(json!({ "spells": { "Lightning": 1 } })).unwrap();
    let s = Arc::new(Shared::new(data.clone(), &[layout(strike_base(47, 95))], vec![l], EnvConfig::default()).unwrap());
    let mut env = Env::new(s, 1);
    let battle = env.battle_mut();
    battle.schedule(&data, &plan(json!({ "actions": [strike(1)] }))).unwrap();
    step_to(battle, 30);
    let info = env.summary();
    assert_eq!((info[1], info[2]), (0.0, 50.0));
}
