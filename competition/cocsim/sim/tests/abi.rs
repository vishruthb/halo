//! The scoring C ABI (src/abi.rs, include/cocsim.h) against the cocsim command and the eval on the shared synthetic
//! export: the same outcome and warnings for the same base, plan and seed, errors as JSON, the buffer contract, one
//! parse per export shared by threads, and the eval's scouted view and plan verdict.

mod common;

use cocsim::abi::{self, cocsim_check, cocsim_play, cocsim_scout, cocsim_transform, cocsim_transform_plan, cocsim_version};
use cocsim::battle::{play_plan, Plan};
use cocsim::eval::{self, Sym};
use cocsim::layout::Layout;
use cocsim::plan::DeployZone;
use common::*;
use serde_json::{json, Value};
use std::ffi::{CStr, CString};
use std::path::{Path, PathBuf};

/// The shared export plus a tower that picks a random target (so seeds matter), a hidden tesla, a trap and a castle.
fn export_value() -> Value {
    let mut v = export();
    v["buildings"]["Random Tower"] = entity(json!({ "BuildingClass": "Defense", "Width": 3, "BuildingW": 2, "Hitpoints": 3000,
        "DPS": 60, "AttackSpeed": 1000, "AttackRange": 1000, "GroundTargets": true, "RandomizeTarget": true }));
    v["buildings"]["Hidden Tesla"] = entity(json!({ "BuildingClass": "Defense", "Width": 2, "BuildingW": 1, "Hitpoints": 1000,
        "Hidden": true, "TriggerRadius": 600, "DPS": 100, "AttackSpeed": 600, "AttackRange": 700, "GroundTargets": true, "AirTargets": true }));
    v["buildings"]["Clan Castle"] = entity(json!({ "BuildingClass": "Army", "Width": 3, "BuildingW": 2, "Hitpoints": 1500 }));
    v["traps"]["Bomb"] = entity(json!({ "Width": 1, "GroundTrigger": true, "TriggerRadius": 150, "Damage": 400, "DamageRadius": 300,
        "ActionFrame": 24, "MinTriggerHousingLimit": 1 }));
    v
}

fn base() -> Value {
    json!({ "name": "abi base", "slug": "ignored", "buildings": [
        { "defId": "town-hall", "x": 20, "y": 20 }, { "defId": "random-tower", "x": 14, "y": 14 },
        { "defId": "random-tower", "x": 27, "y": 26 }, { "defId": "archer-tower", "x": 27, "y": 13 },
        { "defId": "gold-mine", "x": 12, "y": 27 }, { "defId": "hidden-tesla", "x": 18, "y": 25 },
        { "defId": "bomb", "x": 10, "y": 20 }, { "defId": "wall", "x": 19, "y": 19 }, { "defId": "wall", "x": 24, "y": 19 },
        { "defId": "clan-castle", "x": 30, "y": 30, "troops": "2x0" },
        { "defId": "hero-banner", "x": 8, "y": 8, "mode": "king" }
    ] })
}

/// Plans the command and the library must agree on: troops only, full loadouts, a plan with its own seed, and plans
/// the battle cuts or skips with warnings.
fn plans() -> Vec<(&'static str, Value)> {
    let army = json!({ "troops": { "Barbarian": 12, "Giant": 1 }, "heroes": [{ "name": "King", "equipment": ["Vial", "Puppet"], "pet": "Yak" },
        { "name": "Warden", "mode": "air", "equipment": ["Gem"] }], "spells": { "Lightning": 2, "Rage": 1 }, "siege": "Wrecker",
        "cc_troops": { "Barbarian": 3 }, "cc_spells": { "Lightning": 1 } });
    vec![
        ("barbarians", json!({ "deploys": [{ "tick": 0, "troop": "Barbarian", "count": 10, "x": 21.0, "y": 8.5 },
                                           { "tick": 120, "troop": "Giant", "x": 6.0, "y": 22.25 }] })),
        ("full", json!({ "army": army, "actions": [
            { "type": "deploy", "tick": 0, "troop": "Barbarian", "count": 8, "x": 21.0, "y": 8.5 },
            { "type": "deploy_hero", "tick": 30, "hero": "King", "x": 21.5, "y": 8.5 },
            { "type": "deploy_hero", "tick": 40, "hero": "Warden", "x": 22.0, "y": 8.5 },
            { "type": "ability", "hero": "King", "when": { "hp_below_pct": 60 } },
            { "type": "ability", "hero": "Warden", "tick": 400 },
            { "type": "cast", "tick": 200, "spell": "Lightning", "x": 15.5, "y": 15.5 },
            { "type": "cast", "tick": 210, "spell": "Lightning", "x": 15.5, "y": 15.5 },
            { "type": "cast", "tick": 260, "spell": "Rage", "x": 20.0, "y": 14.0 },
            { "type": "cast", "tick": 300, "spell": "Lightning", "x": 28.5, "y": 27.5, "source": "cc" },
            { "type": "deploy_siege", "tick": 90, "x": 40.0, "y": 22.0 },
            { "type": "open_siege", "tick": 600 },
            { "type": "deploy", "tick": 700, "troop": "Barbarian", "count": 4, "x": 45.0, "y": 45.0 },
            { "type": "deploy", "tick": 720, "troop": "Giant", "x": -2.0, "y": 30.0 }
        ] })),
        ("own seed", json!({ "seed": 7, "deploys": [{ "tick": 0, "troop": "Barbarian", "count": 10, "x": 21.0, "y": 8.5 }] })),
        ("over the army", json!({ "army": { "troops": { "Barbarian": 30 }, "spells": { "Rage": 3 }, "heroes": [{ "name": "Nobody" }] },
            "actions": [{ "type": "deploy", "tick": 0, "troop": "Barbarian", "count": 25, "x": 21.0, "y": 8.5 },
                        { "type": "cast", "tick": 5, "spell": "Lightning", "x": 15.0, "y": 15.0 },
                        { "type": "deploy_hero", "tick": 5, "hero": "Queen", "x": 21.0, "y": 8.5 },
                        { "type": "deploy_cc", "tick": 5, "x": 21.0, "y": 8.5 }] })),
        ("off the ground", json!({ "deploys": [{ "tick": 0, "troop": "Barbarian", "count": 3, "x": 80.0, "y": 8.5 },
                                               { "tick": 20000, "troop": "Barbarian", "x": 21.0, "y": 8.5 },
                                               { "tick": 0, "troop": "Barbarian", "count": 2, "x": 21.0, "y": 8.5 }] })),
    ]
}

struct Files {
    dir: PathBuf,
    data: PathBuf,
}

fn files(name: &str) -> Files {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let data = dir.join("export.json");
    std::fs::write(&data, export_value().to_string()).unwrap();
    std::fs::write(dir.join("base.json"), base().to_string()).unwrap();
    Files { dir, data }
}

fn c(s: &str) -> CString {
    CString::new(s).unwrap()
}

/// A call's return value and reply text.
fn call(len: usize, f: impl FnOnce(*mut std::ffi::c_char, usize) -> i64) -> (i64, String) {
    let mut out = vec![0u8; len];
    let n = f(out.as_mut_ptr() as *mut _, len);
    let used = n.unsigned_abs().min(len as u64) as usize;
    (n, String::from_utf8(out[..used].to_vec()).unwrap())
}

fn play(data: &Path, layout: &str, plan: &str, seed: u64) -> (i64, String) {
    let (d, l, p) = (c(data.to_str().unwrap()), c(layout), c(plan));
    call(1 << 20, |out, len| unsafe { cocsim_play(d.as_ptr(), l.as_ptr(), p.as_ptr(), seed, out, len) })
}

/// The command's report (or its error, after "cocsim: ") for a plan file and seed.
fn command(f: &Files, plan: &Value, seed: Option<u64>) -> Result<Value, String> {
    let path = f.dir.join("plan.json");
    std::fs::write(&path, plan.to_string()).unwrap();
    let mut args = vec!["--data".to_string(), f.data.display().to_string(), "--layout".into(), f.dir.join("base.json").display().to_string(),
                        "--plan".into(), path.display().to_string()];
    if let Some(s) = seed {
        args.extend(["--seed".to_string(), s.to_string()]);
    }
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_cocsim")).args(&args).output().unwrap();
    if out.status.success() {
        Ok(serde_json::from_slice(&out.stdout).unwrap())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().strip_prefix("cocsim: ").unwrap().to_string())
    }
}

#[test]
fn play_gives_what_the_command_gives_for_every_plan_and_seed() {
    let f = files("abi_parity");
    let layout = base().to_string();
    let mut by_seed = Vec::new();
    for (name, plan) in plans() {
        for seed in [0u64, 1, 2, 3, u64::MAX] {
            let (n, text) = play(&f.data, &layout, &plan.to_string(), seed);
            assert!(n > 0, "{name} seed {seed}: {text}");
            let reply: Value = serde_json::from_str(&text).unwrap();
            let report = command(&f, &plan, Some(seed)).unwrap();
            let o = &report["outcome"];
            let want = json!({ "stars": o["stars"], "percent": o["percent"], "ticks": o["ticks"],
                               "town_hall_destroyed": o["town_hall_destroyed"], "warnings": report["warnings"] });
            assert_eq!(reply, want, "{name} seed {seed}");
            by_seed.push((name, seed, reply));
        }
    }
    // The seed matters on this base, the plan's own seed gives way to the call's, and the cut plans warn.
    let barbarians: Vec<&Value> = by_seed.iter().filter(|r| r.0 == "barbarians").map(|r| &r.2).collect();
    assert!(barbarians.iter().any(|r| r["ticks"] != barbarians[0]["ticks"] || r["percent"] != barbarians[0]["percent"]),
            "the random towers make seeds differ: {barbarians:?}");
    let own: Vec<&Value> = by_seed.iter().filter(|r| r.0 == "own seed").map(|r| &r.2).collect();
    assert!(own.iter().any(|r| r != &own[0]), "the call's seed replaces the plan's");
    for name in ["over the army", "off the ground"] {
        assert!(by_seed.iter().filter(|r| r.0 == name).all(|r| !r.2["warnings"].as_array().unwrap().is_empty()), "{name}");
    }
    // Without --seed the command plays the plan's own seed, which the library gives when asked for that seed.
    let plan = &plans()[2].1;
    let report = command(&f, plan, None).unwrap();
    let reply: Value = serde_json::from_str(&play(&f.data, &layout, &plan.to_string(), 7).1).unwrap();
    assert_eq!((&reply["percent"], &reply["ticks"]), (&report["outcome"]["percent"], &report["outcome"]["ticks"]));
    // The library and the command call the same function.
    let parsed: Plan = serde_json::from_value(plans()[1].1.clone()).unwrap();
    let lay: Layout = serde_json::from_value(base()).unwrap();
    let (o, w) = play_plan(&data_of(&f), &lay, &parsed, Some(2)).unwrap();
    let reply: Value = serde_json::from_str(&play(&f.data, &layout, &plans()[1].1.to_string(), 2).1).unwrap();
    assert_eq!((json!(o.percent), json!(o.ticks), json!(w)), (reply["percent"].clone(), reply["ticks"].clone(), reply["warnings"].clone()));
}

fn data_of(f: &Files) -> cocsim::data::GameData {
    cocsim::data::GameData::load(&f.data).unwrap()
}

#[test]
fn plans_the_battle_cannot_take_fail_alike_with_a_json_error() {
    let f = files("abi_errors");
    let layout = base().to_string();
    for (plan, why) in [
        (json!({ "deploys": [{ "tick": 0, "troop": "Dragon", "x": 1.0, "y": 1.0 }] }), "Dragon"),
        (json!({ "deploys": [{ "tick": 0, "troop": "Barbarian", "level": 9, "x": 1.0, "y": 1.0 }] }), "level"),
        (json!({ "deploys": [{ "tick": 0, "x": 1.0, "y": 1.0 }] }), "troop"),
        (json!({ "actions": [{ "type": "teleport", "tick": 0 }] }), "teleport"),
    ] {
        let (n, text) = play(&f.data, &layout, &plan.to_string(), 0);
        assert!(n < -1, "{plan}: {text}");
        let error: Value = serde_json::from_str(&text).unwrap();
        let message = error["error"].as_str().unwrap();
        assert!(message.contains(why), "{message}");
        let by_command = command(&f, &plan, Some(0)).unwrap_err();
        // The same message, but for how each names the plan (a file path, or "plan").
        let tail = |m: &str| m.split_once(": ").map_or(m.to_string(), |(head, rest)| if head == "plan" || head.ends_with(".json") { rest.to_string() } else { m.to_string() });
        assert_eq!(tail(message), tail(&by_command), "{plan}");
    }
    let (n, text) = play(&f.data, &layout, "{not json", 0);
    assert!(n < -1 && text.contains("\"error\":\"plan:"), "{text}");
    let (n, text) = play(&f.data, "{\"buildings\": 3}", "{}", 0);
    assert!(n < -1 && text.contains("layout:"), "{text}");
    let (n, text) = play(Path::new("/nonexistent/export.json"), &layout, "{}", 0);
    assert!(n < -1 && text.contains("/nonexistent/export.json"), "{text}");
    // Null arguments are errors, not crashes.
    let (n, text) = call(4096, |out, len| unsafe { cocsim_play(std::ptr::null(), std::ptr::null(), std::ptr::null(), 0, out, len) });
    assert!(n < -1 && text.contains("null pointer"), "{text}");
}

#[test]
fn replies_keep_to_the_buffer() {
    let f = files("abi_buffer");
    let (d, l, p) = (c(f.data.to_str().unwrap()), c(&base().to_string()), c(&plans()[3].1.to_string()));
    let play = |len: usize| call(len, |out, n| unsafe { cocsim_play(d.as_ptr(), l.as_ptr(), p.as_ptr(), 1, out, n) });
    let (n, full) = play(1 << 16);
    assert!(n > 0);
    // Too small for anything: nothing written. Too small for the reply: an error saying what is needed.
    assert_eq!(play(abi::MIN_BUFFER - 1).0, abi::NO_BUFFER);
    assert_eq!(unsafe { cocsim_play(d.as_ptr(), l.as_ptr(), p.as_ptr(), 1, std::ptr::null_mut(), 1 << 16) }, abi::NO_BUFFER);
    let (m, text) = play(abi::MIN_BUFFER);
    assert!(m < -1 && -m as usize <= abi::MIN_BUFFER);
    let needed = serde_json::from_str::<Value>(&text).unwrap()["needed"].as_u64().unwrap() as usize;
    assert_eq!(needed, full.len() + 1);
    assert_eq!(play(needed), (n, full.clone()), "the size it asked for is enough, NUL included");
    assert_eq!(play(needed - 1), (n, full), "the reply alone fits without its NUL");
    // A long error message is cut to fit and stays JSON.
    let long = c(&format!("{{\"deploys\": [{{\"tick\": 0, \"troop\": \"{}\", \"x\": 1, \"y\": 1}}]}}", "Z".repeat(2000)));
    let (m, text) = call(abi::MIN_BUFFER, |out, n| unsafe { cocsim_play(d.as_ptr(), l.as_ptr(), long.as_ptr(), 0, out, n) });
    assert!(m < -1 && -m as usize <= abi::MIN_BUFFER, "{m}");
    assert!(serde_json::from_str::<Value>(&text).unwrap()["error"].as_str().unwrap().ends_with("..."), "{text}");
}

#[test]
fn threads_share_one_parse_of_each_export() {
    let f = files("abi_threads");
    let first = abi::cached_data(&f.data).unwrap();
    assert!(std::sync::Arc::ptr_eq(&first, &abi::cached_data(&f.data).unwrap()), "parsed once");
    let layout = base().to_string();
    let want: Vec<String> = plans().iter().map(|(_, p)| play(&f.data, &layout, &p.to_string(), 3).1).collect();
    std::thread::scope(|s| {
        for _ in 0..8 {
            s.spawn(|| {
                for (k, (_, p)) in plans().iter().enumerate() {
                    assert_eq!(play(&f.data, &layout, &p.to_string(), 3).1, want[k]);
                }
            });
        }
    });
    assert!(std::sync::Arc::ptr_eq(&first, &abi::cached_data(&f.data).unwrap()), "still the one parse");
    // A changed file is parsed again.
    let mut v = export_value();
    v["troops"]["Barbarian"]["levels"][0]["DPS"] = json!(500);
    std::fs::write(&f.data, v.to_string()).unwrap();
    assert!(!std::sync::Arc::ptr_eq(&first, &abi::cached_data(&f.data).unwrap()));
}

#[test]
fn scout_and_transforms_are_the_evals() {
    let f = files("abi_scout");
    let data = data_of(&f);
    let d = c(f.data.to_str().unwrap());
    let scout = |layout: &str| {
        let l = c(layout);
        let (n, text) = call(1 << 16, |out, len| unsafe { cocsim_scout(d.as_ptr(), l.as_ptr(), out, len) });
        assert!(n > 0, "{text}");
        serde_json::from_str::<Value>(&text).unwrap()
    };
    let full: Layout = serde_json::from_value(base()).unwrap();
    let seen = scout(&base().to_string());
    assert_eq!(seen, eval::layout_json(&eval::observe(&data, &full), "abi base"));
    let ids: Vec<&str> = seen["buildings"].as_array().unwrap().iter().map(|b| b["defId"].as_str().unwrap()).collect();
    assert!(!ids.contains(&"hidden-tesla") && !ids.contains(&"bomb") && ids.contains(&"hero-banner") && ids.contains(&"clan-castle"));
    assert!(!seen.to_string().contains("troops"));
    assert_eq!(scout(&seen.to_string()), seen, "the scouted view of the scouted view is itself");

    for s in Sym::all() {
        let l = c(&base().to_string());
        let (n, text) = call(1 << 16, |out, len| unsafe { cocsim_transform(d.as_ptr(), l.as_ptr(), s.index() as u32, out, len) });
        assert!(n > 0, "{text}");
        assert_eq!(serde_json::from_str::<Value>(&text).unwrap(), eval::layout_json(&full.transformed(&data, s), "abi base"));
        let p = c(&plans()[1].1.to_string());
        let (n, text) = call(1 << 16, |out, len| unsafe { cocsim_transform_plan(p.as_ptr(), s.index() as u32, out, len) });
        assert!(n > 0, "{text}");
        let plan: Plan = serde_json::from_value(plans()[1].1.clone()).unwrap();
        assert_eq!(serde_json::from_str::<Value>(&text).unwrap(), serde_json::to_value(s.plan(&plan)).unwrap());
    }
    let l = c(&base().to_string());
    let (n, text) = call(4096, |out, len| unsafe { cocsim_transform(d.as_ptr(), l.as_ptr(), 8, out, len) });
    assert!(n < -1 && text.contains("symmetry 8"), "{text}");
}

#[test]
fn check_gives_the_evals_verdict() {
    let f = files("abi_check");
    let data = data_of(&f);
    let d = c(f.data.to_str().unwrap());
    let check = |layout: &str, plan: &str| {
        let (l, p) = (c(layout), c(plan));
        let (n, text) = call(1 << 16, |out, len| unsafe { cocsim_check(d.as_ptr(), l.as_ptr(), p.as_ptr(), out, len) });
        assert!(n > 0, "{text}");
        serde_json::from_str::<Value>(&text).unwrap()
    };
    let layout = base().to_string();
    let full: Layout = serde_json::from_value(base()).unwrap();
    let zone = DeployZone::new(&data, &eval::observe(&data, &full));
    // A legal full plan, its spells cast in the red zone and outside the map: valid.
    let legal = json!({ "army": { "troops": { "Barbarian": 10 }, "heroes": [{ "name": "King", "equipment": ["Vial"] }], "spells": { "Lightning": 2 } },
        "actions": [{ "type": "deploy", "tick": 0, "troop": "Barbarian", "count": 10, "x": 21.0, "y": 8.5 },
                    { "type": "deploy_hero", "tick": 30, "hero": "King", "x": -2.5, "y": -2.5 },
                    { "type": "ability", "hero": "King", "tick": 300 },
                    { "type": "cast", "tick": 60, "spell": "Lightning", "x": 21.0, "y": 21.0 },
                    { "type": "cast", "tick": 70, "spell": "Lightning", "x": -7.5, "y": 50.0 }] });
    let v = check(&layout, &legal.to_string());
    assert_eq!(v["valid"], json!(true), "{v}");
    assert_eq!(v["problems"], json!([]));
    // The scouted view gives the same verdict as the full base.
    let seen = eval::layout_json(&eval::observe(&data, &full), "x").to_string();
    assert_eq!(check(&seen, &legal.to_string())["valid"], json!(true));
    // Every broken rule is listed, as eval::plan_problems lists it.
    let broken = plans()[3].1.clone();
    let v = check(&layout, &broken.to_string());
    let plan: Plan = serde_json::from_value(broken).unwrap();
    let want = eval::plan_problems(&data, &plan, None, &zone);
    assert!(want.len() >= 4, "{want:?}");
    assert_eq!((v["valid"].clone(), v["problems"].clone()), (json!(false), json!(want)));
    assert!(!v["warnings"].as_array().unwrap().is_empty(), "the battle's own warnings about the army come along");
    // Plans that do not parse, carry a field the battle does not read, or that the battle refuses are invalid too.
    for (plan, why) in [("{", "not JSON"), ("{\"deploys\": [{\"tick\": 0, \"troop\": \"Barbarian\", \"cnt\": 3, \"x\": 1, \"y\": 1}]}", "'cnt'"),
                        ("{\"deploys\": [{\"tick\": 0, \"troop\": \"Dragon\", \"x\": 1, \"y\": 1}]}", "Dragon")] {
        let v = check(&layout, plan);
        assert_eq!(v["valid"], json!(false), "{plan}");
        assert!(v["problems"].to_string().contains(why), "{v}");
    }
    // A layout that is not one is an error, not a verdict.
    let (l, p) = (c("[]"), c("{}"));
    let (n, text) = call(4096, |out, len| unsafe { cocsim_check(d.as_ptr(), l.as_ptr(), p.as_ptr(), out, len) });
    assert!(n < -1 && text.contains("layout:"), "{text}");
}

#[test]
fn the_version_names_the_contract() {
    let v: Value = serde_json::from_str(unsafe { CStr::from_ptr(cocsim_version()) }.to_str().unwrap()).unwrap();
    assert_eq!(v["abi"], json!(abi::ABI_VERSION));
    assert_eq!(v["version"], json!(env!("CARGO_PKG_VERSION")));
    let header = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("include/cocsim.h")).unwrap();
    assert!(header.contains(&format!("#define COCSIM_ABI_VERSION {}", abi::ABI_VERSION)));
    assert!(header.contains(&format!("#define COCSIM_MIN_BUFFER {}", abi::MIN_BUFFER)));
    assert!(header.contains(&format!("#define COCSIM_NO_BUFFER ({})", abi::NO_BUFFER)));
}
