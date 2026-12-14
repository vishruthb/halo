//! Planner track: the attack search's categorical and Gaussian refits, decoding candidates into legal plans, the
//! meta templates, the search end to end on the fixture, and the army-hit-points ability trigger it relies on.
mod common;
use common::*;
use serde_json::json;

use cocsim::army::{Action, HeroMode, Loadout, SpellSource, When};
use cocsim::battle::{Battle, Event, Plan};
use cocsim::data::GameData;
use cocsim::plan::{self, AttackConfig, Candidate, Categorical, Decoded, Dist, DeployZone, Gaussian, LoadoutChoice, Rng, Space};
use std::collections::BTreeMap;
use std::path::PathBuf;

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

fn gauss(mean: f64, sd: f64, min_sd: f64) -> Gaussian {
    Gaussian { name: "g".into(), mean, sd, min_sd, lo: f64::NEG_INFINITY, hi: f64::INFINITY, period: 0.0 }
}

fn cat(space: &Space, name: &str) -> usize {
    space.cat_names().iter().position(|n| n == name).unwrap_or_else(|| panic!("no variable {name}"))
}

fn gene(space: &Space, name: &str) -> usize {
    space.dist().reals.iter().position(|g| g.name == name).unwrap_or_else(|| panic!("no gene {name}"))
}

fn option(space: &Space, var: usize, label: &str) -> usize {
    (0..space.dist().cats[var].p.len()).find(|&k| space.option_label(var, k) == label).unwrap_or_else(|| panic!("no option {label}"))
}

/// The fixture plus an Air Defense, a flying troop, and a Warden tome whose ability aura shields 100%.
fn air_data() -> GameData {
    data_with(add_air)
}

fn add_air(v: &mut serde_json::Value) {
    {
        v["buildings"]["Air Defense"] = entity(json!({ "BuildingClass": "Defense", "Width": 3, "BuildingW": 2, "Hitpoints": 2000,
            "DPS": 100, "AttackSpeed": 1000, "AttackRange": 1000, "AirTargets": true }));
        v["troops"]["Dragon"] = entity(json!({ "Hitpoints": 600, "DPS": 40, "AttackSpeed": 1000, "AttackRange": 250, "Speed": 200,
            "HousingSpace": 5, "IsFlying": true }));
        v["equipment"]["Tome"]["levels"][0]["MainAbilities"] = json!("WardenShield");
        v["equipment"]["Tome"]["levels"][0]["MainAbilityLevels"] = json!("1");
        v["referenced"]["special_abilities"]["WardenShield"] = entity(json!({ "ActiveAfterPlayerInput": true, "MaxActivations": 1,
            "DeactivateAfterTime": 3000, "AuraSpell": "Shield Aura", "AuraSpellLevel": 1 }));
        v["referenced"]["spells"]["Shield Aura"] = entity(json!({ "Radius": 500, "NumberOfHits": 10, "TimeBetweenHitsMS": 300,
            "ShieldProtectionPercent": 100 }));
    }
}

/// Town Hall covering tiles 20..24, an Air Defense at 10..13 x 30..33 (centre 11.5, 31.5) and an Archer Tower at
/// 30..33 x 10..13 (centre 31.5, 11.5).
fn base() -> serde_json::Value {
    json!([{ "defId": "town-hall", "x": 20, "y": 20 }, { "defId": "air-defense", "x": 10, "y": 30 }, { "defId": "archer-tower", "x": 30, "y": 10 }])
}

/// Warnings that mean the plan asked for something the army cannot do (schedule-time problems).
fn plan_problems(warnings: &[String]) -> Vec<&String> {
    warnings.iter().filter(|w| ["army:", "cast", "deploy", "ability", "open_siege"].iter().any(|p| w.starts_with(p))).collect()
}

#[test]
fn categorical_refit_moves_toward_the_elites_and_keeps_a_floor() {
    let mut c = Categorical::uniform(4);
    // freq = [0, 0.75, 0, 0.25]; 0.3 * 0.25 + 0.7 * freq = [0.075, 0.6, 0.075, 0.25]; then 0.9 * p + 0.1 / 4.
    c.refit(&[1, 1, 1, 3], 0.3, 0.1);
    for (p, want) in c.p.iter().zip([0.0925, 0.565, 0.0925, 0.25]) {
        assert!(close(*p, want), "{:?}", c.p);
    }
    assert!(close(c.p.iter().sum::<f64>(), 1.0));
    // No elite used the variable: nothing changes.
    let before = c.p.clone();
    c.refit(&[], 0.3, 0.1);
    assert_eq!(c.p, before);
    // Elites that always pick option 1 never push the others below floor / n = 0.025: each settles where
    // p = 0.9 * 0.3 * p + 0.025, p = 0.025 / 0.73, and option 1 takes the rest.
    for _ in 0..60 {
        c.refit(&[1], 0.3, 0.1);
        assert!(c.p.iter().all(|&p| p >= 0.025 - 1e-12));
    }
    assert!(close(c.p[0], 0.025 / 0.73) && close(c.p[1], 1.0 - 3.0 * 0.025 / 0.73), "{:?}", c.p);
    assert_eq!(c.mode(), 1);
}

#[test]
fn categorical_sampling_follows_the_probabilities() {
    let c = Categorical { p: vec![0.2, 0.0, 0.8] };
    let mut rng = Rng::new(3);
    let mut counts = [0; 3];
    for _ in 0..10_000 {
        counts[c.sample(&mut rng)] += 1;
    }
    assert_eq!(counts[1], 0);
    assert!((1800..2200).contains(&counts[0]), "{counts:?}");
}

#[test]
fn gaussian_refit_moves_toward_the_elites_with_a_minimum_spread() {
    let mut g = gauss(0.0, 1.0, 0.5);
    // Elite mean 3, spread 1: mean 0.3 * 0 + 0.7 * 3 = 2.1, sd 0.3 * 1 + 0.7 * 1 = 1.
    g.refit(&[2.0, 4.0], 0.3);
    assert!(close(g.mean, 2.1) && close(g.sd, 1.0), "{g:?}");
    // No spread: 0.3 * 1 = 0.3, held at the minimum 0.5.
    g.refit(&[5.0, 5.0], 0.3);
    assert!(close(g.mean, 0.3 * 2.1 + 0.7 * 5.0) && close(g.sd, 0.5), "{g:?}");
    g.refit(&[], 0.3);
    assert!(close(g.sd, 0.5));
}

#[test]
fn a_refit_leaves_out_what_an_elite_did_not_use() {
    let mut dist = Dist { cats: vec![Categorical::uniform(2), Categorical::uniform(3)], reals: vec![gauss(0.0, 1.0, 0.1), gauss(10.0, 2.0, 0.1)] };
    let used = |cats: Vec<Option<usize>>, reals: Vec<Option<f64>>| Decoded { plan: Plan::default(), cats, reals };
    let a = used(vec![Some(1), None], vec![Some(2.0), None]);
    let b = used(vec![Some(1), Some(2)], vec![Some(4.0), None]);
    dist.refit(&[&a, &b], 0.3, 0.0);
    // Variable 0: both picked 1, p = 0.3 * [0.5, 0.5] + 0.7 * [0, 1] = [0.15, 0.85].
    assert!(close(dist.cats[0].p[0], 0.15) && close(dist.cats[0].p[1], 0.85));
    // Variable 1: only b used it.
    assert!(close(dist.cats[1].p[2], 0.1 + 0.7));
    // Gene 0 from both (mean 3), gene 1 from neither.
    assert!(close(dist.reals[0].mean, 2.1));
    assert!(close(dist.reals[1].mean, 10.0) && close(dist.reals[1].sd, 2.0));
}

#[test]
fn a_mutant_stays_near_its_parent_and_in_range() {
    // Reals move by MUTANT_STEP sd (0.5 x 2 = 1 per standard normal draw) and stay within [lo, hi]; a categorical is
    // redrawn with probability MUTANT_REDRAW (0.15), from a distribution that never picks the parent's option here.
    let dist = Dist {
        cats: vec![Categorical { p: vec![0.0, 1.0] }],
        reals: vec![Gaussian { lo: 0.0, hi: 10.0, ..gauss(5.0, 2.0, 0.1) }],
    };
    let parent = Candidate { cats: vec![0], reals: vec![9.5] };
    let mut rng = Rng::new(3);
    let kids: Vec<Candidate> = (0..2000).map(|_| dist.mutate(&parent, &mut rng)).collect();
    assert!(kids.iter().all(|k| (0.0..=10.0).contains(&k.reals[0])));
    let moved = kids.iter().filter(|k| k.reals[0] < 10.0).map(|k| (k.reals[0] - 9.5).abs()).fold(0.0, f64::max);
    assert!(moved < 5.0, "{moved}");
    let redrawn = kids.iter().filter(|k| k.cats[0] == 1).count() as f64 / kids.len() as f64;
    assert!((redrawn - cocsim::plan::attack::MUTANT_REDRAW).abs() < 0.03, "{redrawn}");
}

#[test]
fn the_search_keeps_its_best_and_ends_on_the_best_it_saw() {
    // With elitism the result is the best of every population (first-seen on ties), and every population after the
    // first holds mutants of that incumbent.
    let data = air_data();
    let full = layout(base());
    let space = Space::new(&data, &plan::scouted(&data, &full), plan::parse_army("Dragon:4").unwrap(), 2, &LoadoutChoice::Search).unwrap();
    let bases = plan::prepare(&data, std::slice::from_ref(&full));
    let cfg = AttackConfig { population: 8, elite: 2, iterations: 4, seed: 5, threads: 2, ..AttackConfig::default() };
    let a = plan::search_attack(&data, &bases, &space, &cfg);
    let top = a.history.iter().map(|h| h.0).fold(f64::NEG_INFINITY, f64::max);
    assert_eq!(a.best.score, top);
    assert_eq!(a.battles, 8 * 4);
    let rescored = plan::evaluate_on(&data, &bases, std::slice::from_ref(&a.best.plan), 1)[0];
    assert_eq!(rescored, a.best.score);
}

#[test]
fn hero_sets_are_the_combinations_of_slots() {
    assert_eq!(plan::attack::combinations(5, 4), vec![vec![0, 1, 2, 3], vec![0, 1, 2, 4], vec![0, 1, 3, 4], vec![0, 2, 3, 4], vec![1, 2, 3, 4]]);
    assert_eq!(plan::attack::combinations(3, 0), vec![Vec::<usize>::new()]);
    assert!(plan::attack::combinations(2, 3).is_empty());
}

#[test]
fn the_search_space_comes_from_the_export_and_its_caps() {
    let data = air_data();
    let scout = layout(base());
    let space = Space::new(&data, &scout, plan::parse_army("Barbarian:10").unwrap(), 2, &LoadoutChoice::Search).unwrap();
    let names: Vec<&str> = space.heroes.iter().map(|h| h.name.as_str()).collect();
    assert_eq!(names, vec!["Champion", "King", "Prince", "Queen", "Warden"]);
    // Hero Hall 12 gives 4 slots: 5 choose 4 sets.
    assert_eq!(space.hero_sets.len(), 5);
    let king = &space.heroes[1];
    // Old is deprecated; the King's three legal pieces make three pairs.
    assert_eq!(king.equipment, vec![vec!["Boots".to_string(), "Puppet".into()], vec!["Boots".into(), "Vial".into()], vec!["Puppet".into(), "Vial".into()]]);
    assert_eq!(king.pets, vec![None, Some("Owl".to_string()), Some("Yak".into())]);
    assert_eq!(space.heroes[4].modes, vec![Some(HeroMode::Ground), Some(HeroMode::Air)]);
    assert!(space.heroes[4].flies && !king.flies);
    // 4 spell housing, the smallest spell 1: four slots of {none, Lightning, Rage}; the 1-housing Clan Castle spell
    // slot leaves Rage (2) out.
    assert_eq!(space.spell_slots.len(), 4);
    assert_eq!(space.spell_slots[0], vec![None, Some(0), Some(1)]);
    assert_eq!(space.cc_spell_slots, vec![vec![None, Some(0)]]);
    assert_eq!(space.sieges, vec![None, Some("Wrecker".to_string())]);
    // Clan Castle troops fit in 10 housing: not the Super Archer (12), not the siege machine.
    let cc: Vec<&str> = space.cc_troop_slots[0].iter().flatten().map(|(n, _)| n.as_str()).collect();
    assert_eq!(cc, vec!["Barbarian", "Bomber", "Dragon", "Giant", "Hitter", "Super Barbarian", "Super Giant"]);
    // Spells aim at the three non-wall buildings; only the Air Defense hits flyers alone.
    assert_eq!(space.targets.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), vec!["Town Hall", "Air Defense", "Archer Tower"]);
    assert_eq!(space.targets.iter().map(|t| t.anti_air()).collect::<Vec<_>>(), vec![false, true, false]);
    assert_eq!((space.targets[1].x, space.targets[1].y, space.targets[1].hp), (11.5, 31.5, 200000));
}

#[test]
fn decoding_records_what_the_plan_really_did() {
    let data = data();
    let space = Space::new(&data, &layout(base()), plan::parse_army("Barbarian:10").unwrap(), 2, &LoadoutChoice::Search).unwrap();
    let mut c = space.dist().mode();
    let set = cat(&space, "hero set");
    c.cats[set] = option(&space, set, "Champion + King + Prince + Queen");
    // Champion comes first in the set and takes the Owl; the King's Owl is then not his.
    c.cats[cat(&space, "Champion pet")] = 1;
    c.cats[cat(&space, "King pet")] = 1;
    // Rage, Rage (4 housing used), then a Rage and a Lightning that no longer fit.
    let rage = option(&space, cat(&space, "spell slot 0"), "Rage");
    for j in 0..3 {
        c.cats[cat(&space, &format!("spell slot {j}"))] = rage;
    }
    c.cats[cat(&space, "spell slot 3")] = option(&space, cat(&space, "spell slot 3"), "Lightning");
    // A Super Giant fills the Clan Castle (10); the Barbarians after it get no room.
    c.cats[cat(&space, "clan castle troop kind 0")] = option(&space, cat(&space, "clan castle troop kind 0"), "Super Giant");
    c.cats[cat(&space, "clan castle troop kind 1")] = option(&space, cat(&space, "clan castle troop kind 1"), "Barbarian");
    let d = space.decode(&c);
    let army = d.plan.army.as_ref().unwrap();
    assert_eq!(army.heroes.iter().map(|h| (h.name.as_str(), h.pet.as_deref())).collect::<Vec<_>>(),
               vec![("Champion", Some("Owl")), ("King", None), ("Prince", None), ("Queen", None)]);
    assert_eq!(d.cats[cat(&space, "Champion pet")], Some(1));
    assert_eq!(d.cats[cat(&space, "King pet")], Some(0));
    assert_eq!(army.spells, BTreeMap::from([("Rage".to_string(), 2)]));
    assert_eq!(d.cats[cat(&space, "spell slot 1")], Some(rage));
    assert_eq!((d.cats[cat(&space, "spell slot 2")], d.cats[cat(&space, "spell slot 3")]), (Some(0), Some(0)));
    assert_eq!(d.cats[cat(&space, "spell slot 2 target")], None);
    assert_eq!(d.reals[gene(&space, "spell slot 2 tick")], None);
    assert!(d.reals[gene(&space, "spell slot 1 tick")].is_some());
    assert_eq!(army.cc_troops, BTreeMap::from([("Super Giant".to_string(), 1)]));
    assert_eq!(d.cats[cat(&space, "clan castle troop kind 1")], Some(0));
    // The Warden stayed home: none of its variables count; no siege, so the Clan Castle troops come down by hand.
    assert_eq!(d.cats[cat(&space, "Warden equipment")], None);
    assert_eq!(d.reals[gene(&space, "Warden deploy tick")], None);
    assert_eq!(d.reals[gene(&space, "siege tick")], None);
    assert!(d.plan.actions.iter().any(|a| matches!(a, Action::DeployCc { .. })));
    assert!(d.reals[gene(&space, "clan castle tick")].is_some());
}

#[test]
fn every_sampled_candidate_decodes_to_a_legal_plan() {
    let data = air_data();
    let scout = layout(base());
    for army in ["Barbarian:10", "Dragon:4"] {
        let space = Space::new(&data, &scout, plan::parse_army(army).unwrap(), 3, &LoadoutChoice::Search).unwrap();
        let dist = space.dist();
        let mut rng = Rng::new(11);
        let total: usize = space.troops.iter().map(|t| t.1).sum();
        for _ in 0..150 {
            let d = space.decode(&dist.sample(&mut rng));
            let loadout = d.plan.army.clone().unwrap();
            assert!(loadout.validate(&data).is_empty(), "{:?}", loadout.validate(&data));
            let pets: Vec<&String> = loadout.heroes.iter().filter_map(|h| h.pet.as_ref()).collect();
            assert!(pets.iter().all(|p| pets.iter().filter(|q| q == &p).count() == 1));
            let mut b = Battle::new(&data, &scout).unwrap();
            b.schedule(&data, &d.plan).unwrap();
            assert!(plan_problems(&b.warnings).is_empty(), "{:?}", b.warnings);
            let mut deployed = 0;
            for a in &d.plan.actions {
                match a {
                    Action::Deploy(dep) => {
                        deployed += dep.count;
                        assert!(space.zone.is_legal(dep.x, dep.y));
                    }
                    Action::DeployHero { x, y, .. } | Action::DeploySiege { x, y, .. } | Action::DeployCc { x, y, .. } => assert!(space.zone.is_legal(*x, *y)),
                    Action::Cast { tick, .. } => assert!((0..=plan::attack::MAX_CAST_TICK as i64).contains(tick)),
                    _ => {}
                }
            }
            assert_eq!(deployed, total);
        }
    }
}

#[test]
fn a_fixed_loadout_is_kept_and_only_its_use_is_searched() {
    let data = data();
    let loadout: Loadout = serde_json::from_value(json!({
        "heroes": [{ "name": "King", "equipment": ["Vial", "Boots"], "pet": "Owl" }, { "name": "Warden", "mode": "air" }],
        "spells": { "Lightning": 2, "Rage": 1 }, "siege": "Wrecker", "cc_troops": { "Barbarian": 3 }, "cc_spells": { "Lightning": 1 },
        "troops": { "Barbarian": 10 } })).unwrap();
    let space = Space::new(&data, &layout(base()), Vec::new(), 2, &LoadoutChoice::Fixed(loadout.clone())).unwrap();
    assert!(space.problems.is_empty(), "{:?}", space.problems);
    assert_eq!(space.troops, vec![("Barbarian".to_string(), 10)]);
    assert_eq!(space.spell_slots.len(), 3);
    let dist = space.dist();
    let mut rng = Rng::new(5);
    for _ in 0..30 {
        let d = space.decode(&dist.sample(&mut rng));
        assert_eq!(d.plan.army.as_ref(), Some(&loadout));
        // The Wrecker carries the Clan Castle troops: no separate Clan Castle deploy.
        assert!(!d.plan.actions.iter().any(|a| matches!(a, Action::DeployCc { .. })));
        let casts = d.plan.actions.iter().filter(|a| matches!(a, Action::Cast { .. })).count();
        assert_eq!(casts, 4);
        let mut b = Battle::new(&data, &layout(base())).unwrap();
        b.schedule(&data, &d.plan).unwrap();
        assert!(plan_problems(&b.warnings).is_empty(), "{:?}", b.warnings);
    }
}

#[test]
fn meta_templates_zap_the_air_defense_and_tie_the_tome_to_the_army() {
    let data = air_data();
    let scout = layout(base());
    let space = Space::new(&data, &scout, plan::parse_army("Dragon:4").unwrap(), 3, &LoadoutChoice::Search).unwrap();
    let templates = space.templates(&data);
    // Packages with 4 housing, Lightning 1000 a strike and a 2000 HP Air Defense (2 strikes): "lightning on air
    // defenses" (2 Lightning + Rage), "two air defenses down" (4 Lightning), "rage and freeze" (2 Rage, no Freeze in
    // the fixture); one hero set (the Warden flies; the ground heroes have no hints); four sides.
    assert_eq!(templates.len(), 12);
    let (name, c) = &templates[0];
    assert!(name.starts_with("lightning on air defenses") && name.ends_with("side 3.5"), "{name}");
    let d = space.decode(c);
    let army = d.plan.army.as_ref().unwrap();
    assert_eq!(army.spells, BTreeMap::from([("Lightning".to_string(), 2), ("Rage".into(), 1)]));
    // The 1-housing Clan Castle spell: no Freeze, Rage does not fit, so a Lightning.
    assert_eq!(army.cc_spells, BTreeMap::from([("Lightning".to_string(), 1)]));
    let casts: Vec<(i64, &str, f64, f64, SpellSource)> = d.plan.actions.iter().filter_map(|a| match a {
        Action::Cast { tick, spell, x, y, source, .. } => Some((*tick, spell.as_str(), *x, *y, *source)),
        _ => None,
    }).collect();
    // From the left-edge point (18.75, 22.25) (the centre of the deploy cell at (18.75, 22)): both camp Lightnings
    // on the Air Defense centre (0.5 s, then 15 ticks later); it is then down (2 x 100000 hundredths), so the Clan
    // Castle Lightning goes to the next air threat, the Archer Tower. The Rage aims 30% of the way to the Town Hall
    // centre (22, 22): (19.725, 22.175), the Town Hall with offset (-2.275, 0.175), at 8 s. Every cast lands on the
    // centre of the deploy cell holding its aim: (11.5, 31.5) on (11.75, 31.75), (19.725, 22.175) on (19.75, 22.25),
    // (31.5, 11.5) on (31.75, 11.75). The plan lists them in time order.
    assert_eq!(casts.len(), 4);
    assert_eq!((casts[0].0, casts[0].1, casts[0].2, casts[0].3), (30, "Lightning", 11.75, 31.75));
    assert_eq!((casts[1].0, casts[1].2, casts[1].3), (45, 11.75, 31.75));
    assert_eq!((casts[2].0, casts[2].1, casts[2].2, casts[2].3, casts[2].4), (60, "Lightning", 31.75, 11.75, SpellSource::Cc));
    assert_eq!((casts[3].0, casts[3].1, casts[3].2, casts[3].3), (480, "Rage", 19.75, 22.25));
    // The Warden flies with the Dragons, carries the shielding tome and presses when the army falls below 75%.
    let warden = army.heroes.iter().find(|h| h.name == "Warden").unwrap();
    assert_eq!((warden.mode, warden.equipment.clone()), (Some(HeroMode::Air), vec!["Gem".to_string(), "Tome".into()]));
    let presses: Vec<(&str, Option<i64>, Option<When>)> = d.plan.actions.iter().filter_map(|a| match a {
        Action::Ability { hero, tick, when } => Some((hero.as_str(), *tick, *when)),
        _ => None,
    }).collect();
    assert!(presses.contains(&("Warden", Some(180), Some(When::ArmyHpBelowPct(75)))), "{presses:?}");
    assert!(presses.contains(&("King", Some(120), Some(When::HpBelowPct(50)))), "{presses:?}");
    // No siege machine flies, so the Clan Castle holds two Dragons (10 housing) and comes down at 4 s.
    assert_eq!(army.siege, None);
    assert_eq!(army.cc_troops, BTreeMap::from([("Dragon".to_string(), 2)]));
    assert!(d.plan.actions.iter().any(|a| matches!(a, Action::DeployCc { tick: 240, .. })));
    for (_, c) in &templates {
        let mut b = Battle::new(&data, &scout).unwrap();
        b.schedule(&data, &space.decode(c).plan).unwrap();
        assert!(plan_problems(&b.warnings).is_empty(), "{:?}", b.warnings);
    }
}

#[test]
fn prepared_bases_score_exactly_like_fresh_battles() {
    let data = air_data();
    let full = layout(base());
    let space = Space::new(&data, &full, plan::parse_army("Dragon:4").unwrap(), 2, &LoadoutChoice::Search).unwrap();
    let mut plans: Vec<Plan> = space.templates(&data).into_iter().take(2).map(|(_, c)| space.decode(&c).plan).collect();
    plans.push(plan(json!({ "deploys": [{ "tick": 0, "troop": "Barbarian", "count": 5, "x": 2, "y": 22 }] })));
    let fresh: Vec<f64> = plans.iter().map(|p| plan::score(&plan::simulate(&data, &full, p).unwrap())).collect();
    assert_eq!(plan::evaluate_on(&data, &plan::prepare(&data, std::slice::from_ref(&full)), &plans, 3), fresh);
    assert_eq!(plan::evaluate(&data, &[full.clone(), full.clone()], &plans, 2), fresh);
}

#[test]
fn the_attack_search_runs_on_the_fixture_and_repeats_itself() {
    let data = air_data();
    let full = layout(base());
    let space = Space::new(&data, &plan::scouted(&data, &full), plan::parse_army("Dragon:4").unwrap(), 2, &LoadoutChoice::Search).unwrap();
    let bases = plan::prepare(&data, std::slice::from_ref(&full));
    let cfg = AttackConfig { population: 6, elite: 2, iterations: 2, seed: 9, threads: 2, ..AttackConfig::default() };
    let a = plan::search_attack(&data, &bases, &space, &cfg);
    let b = plan::search_attack(&data, &bases, &space, &cfg);
    assert_eq!(serde_json::to_string(&a.best.plan).unwrap(), serde_json::to_string(&b.best.plan).unwrap());
    assert_eq!((a.best.score, a.battles, a.history.len()), (b.best.score, 12, 2));
    // The first population is the first six templates; the best of all is at least the best template.
    assert!(a.best.score >= a.best_template.as_ref().unwrap().score);
    let mut battle = Battle::new(&data, &full).unwrap();
    battle.schedule(&data, &a.best.plan).unwrap();
    assert!(plan_problems(&battle.warnings).is_empty(), "{:?}", battle.warnings);
    // Without templates every candidate is sampled; still deterministic.
    let plain = AttackConfig { templates: false, ..cfg.clone() };
    let c = plan::search_attack(&data, &bases, &space, &plain);
    assert!(c.best_template.is_none());
    assert_eq!(c.best.candidate, plan::search_attack(&data, &bases, &space, &plain).best.candidate);
    let _: &Candidate = &c.best.candidate;
}

#[test]
fn an_army_hit_point_watch_fires_when_the_army_as_a_whole_is_hurt() {
    // Archer Tower at tiles 10..13 (centre 11.5, 11.5): 7250 a shot every 31 ticks from tick 0. The Giant (100000) is
    // in range at (11.5, 3); the King (Vial: 1000 + 200 HP = 120000) stands far away at (40, 40) and is never hit.
    // Army: 220000; below 90% means under 198000. After 3 shots (ticks 0, 31, 62) it is 198250; after the 4th (tick
    // 93) 191000, so the watch presses the King's button at the start of tick 94. His own HP never falls, so an
    // hp_below_pct watch would not fire.
    let data = data();
    let objects = json!([{ "defId": "archer-tower", "x": 10, "y": 10 }]);
    let p = json!({ "army": { "heroes": [{ "name": "King", "equipment": ["Vial"] }] },
        "actions": [{ "type": "deploy", "tick": 0, "troop": "Giant", "x": 11.5, "y": 3 },
                    { "type": "deploy_hero", "tick": 0, "hero": "King", "x": 40, "y": 40 },
                    { "type": "ability", "hero": "King", "when": { "army_hp_below_pct": 90 } }] });
    let mut b = battle(&data, objects.clone(), p);
    step_to(&mut b, 200);
    assert_eq!(starts(&b.events, "KingRage"), vec![94]);
    let hp_watch = json!({ "army": { "heroes": [{ "name": "King", "equipment": ["Vial"] }] },
        "actions": [{ "type": "deploy", "tick": 0, "troop": "Giant", "x": 11.5, "y": 3 },
                    { "type": "deploy_hero", "tick": 0, "hero": "King", "x": 40, "y": 40 },
                    { "type": "ability", "hero": "King", "when": { "hp_below_pct": 90 } }] });
    let mut b = battle(&data, objects, hp_watch);
    step_to(&mut b, 200);
    assert!(starts(&b.events, "KingRage").is_empty());
    assert!(!b.events.iter().any(|e| matches!(e, Event::TroopDied { troop, .. } if troop == "King")));
}

#[test]
fn the_anchor_refits_around_the_map_edge() {
    // The anchor walks the map edge, one unit per side, so 0 and 4 are the same point (the top-left corner). Elites at
    // 3.5 (middle of the left side) and 0.5 (middle of the top side) straddle that corner: their circular mean is 0,
    // and moved by whole turns to lie nearest it they are -0.5 and 0.5 (spread 0.5). The old mean 3 moves to -1. With
    // keep 0.3: mean 0.3 * -1 + 0.7 * 0 = -0.3 (3.7 on the edge, the left side near the corner), sd 0.3 * 2 + 0.7 * 0.5
    // = 0.95. A plain average would give 0.3 * 3 + 0.7 * 2 = 2.3, the bottom side, which no elite chose.
    let mut g = Gaussian { period: 4.0, ..gauss(3.0, 2.0, 0.02) };
    g.refit(&[3.5, 0.5], 0.3);
    assert!(close(g.mean, -0.3) && close(g.sd, 0.95), "{g:?}");
    // Values on one side refit as on a line: 0.3 * -0.3 + 0.7 * 1.5 (1.4 and 1.6 are already nearest 1.5).
    g.refit(&[1.4, 1.6], 0.3);
    assert!(close(g.mean, 0.3 * -0.3 + 0.7 * 1.5), "{g:?}");
    // The search space's anchor is such a gene.
    let data = air_data();
    let space = Space::new(&data, &layout(base()), plan::parse_army("Dragon:4").unwrap(), 2, &LoadoutChoice::Search).unwrap();
    assert_eq!(space.dist().reals[gene(&space, "anchor edge")].period, plan::attack::EDGE_PERIOD);
    assert_eq!(space.zone.point(-0.3), space.zone.point(-0.3 + plan::attack::EDGE_PERIOD));
    assert_eq!(space.dist().reals[gene(&space, "Warden edge offset")].period, 0.0);
}

#[test]
fn an_export_without_an_army_block_still_gives_bounded_choices() {
    // ArmyCaps reads a missing army block as unlimited housing. The space then opens MAX_SPELL_SLOTS (16) slots for
    // camp and Clan Castle spells, the template packages fill those slots and no more, and no Clan Castle troops are
    // offered (nothing says how many fit).
    let data = data_with(|v| {
        add_air(v);
        v.as_object_mut().unwrap().remove("army");
    });
    let scout = layout(base());
    let space = Space::new(&data, &scout, plan::parse_army("Dragon:4").unwrap(), 2, &LoadoutChoice::Search).unwrap();
    assert_eq!((space.spell_slots.len(), space.cc_spell_slots.len()), (plan::attack::MAX_SPELL_SLOTS, plan::attack::MAX_SPELL_SLOTS));
    assert!(space.cc_troop_slots.is_empty());
    // Packages sized to 16 housing (16 slots of at least 1 housing each). Lightning 1000 a strike, the 2000 HP Air
    // Defense needs 2; 2 housing kept for a Rage: (16 - 2) / 2 = 7 Air Defenses' worth, 14 Lightnings, then a Rage
    // (16). The Clan Castle package: no Freeze, so Rages, 16 / 2 = 8.
    let templates = space.templates(&data);
    assert!(!templates.is_empty());
    let d = space.decode(&templates[0].1);
    let army = d.plan.army.as_ref().unwrap();
    assert_eq!(army.spells, BTreeMap::from([("Lightning".to_string(), 14), ("Rage".into(), 1)]));
    assert_eq!(army.cc_spells, BTreeMap::from([("Rage".to_string(), 8)]));
    let dist = space.dist();
    let mut rng = Rng::new(2);
    for d in templates.iter().map(|(_, c)| space.decode(c)).chain((0..40).map(|_| space.decode(&dist.sample(&mut rng)))) {
        let army = d.plan.army.as_ref().unwrap();
        assert!(army.cc_troops.is_empty(), "{:?}", army.cc_troops);
        assert!(army.spells.values().sum::<usize>() <= plan::attack::MAX_SPELL_SLOTS);
        let mut b = Battle::new(&data, &scout).unwrap();
        b.schedule(&data, &d.plan).unwrap();
        assert!(plan_problems(&b.warnings).is_empty(), "{:?}", b.warnings);
    }
}

#[test]
fn templates_without_a_spell_package_still_bring_the_heroes() {
    // Only a speed spell: no strike for the Air Defenses and no Rage, so no package applies. The templates still
    // come, one per side for the one hero set (the Warden flies; the fixture's ground heroes have no hints), with
    // every spell slot left empty.
    let data = data_with(|v| {
        add_air(v);
        v["spells"] = json!({ "Haste": entity(json!({ "HousingSpace": 1, "Radius": 400, "NumberOfHits": 10, "TimeBetweenHitsMS": 300,
            "SpeedBoost": 30 })) });
    });
    let space = Space::new(&data, &layout(base()), plan::parse_army("Dragon:4").unwrap(), 2, &LoadoutChoice::Search).unwrap();
    let templates = space.templates(&data);
    assert_eq!(templates.len(), 4);
    for (name, c) in &templates {
        assert!(name.starts_with("no spells; "), "{name}");
        let army = space.decode(c).plan.army.unwrap();
        assert!(army.spells.is_empty() && army.cc_spells.is_empty(), "{army:?}");
        assert_eq!(army.heroes.len(), 4);
    }
}

/// A tile coordinate as competition/cocsim/sft.py writes it in an Inkling answer (cell_centre, with scouting.py's
/// point_cell and cell_point): the centre of its half-tile deploy cell, the cells running from -3 (the outer edge of
/// the map's border) in steps of 0.5, 100 of them; a coordinate off them stays as it is.
fn sft_cell_centre(x: f64) -> f64 {
    let cell = ((x + 3.0) / 0.5).floor();
    if (0.0..100.0).contains(&cell) {
        -3.0 + (cell + 0.5) * 0.5
    } else {
        x
    }
}

/// The plan with every point moved as sft.py's answer_plan moves it: the drops and casts (its PLACED actions).
fn sft_snapped(p: &Plan) -> Plan {
    let mut out = p.clone();
    let snap = |x: &mut f64, y: &mut f64| (*x, *y) = (sft_cell_centre(*x), sft_cell_centre(*y));
    for d in &mut out.deploys {
        snap(&mut d.x, &mut d.y);
    }
    for a in &mut out.actions {
        match a {
            Action::Deploy(d) => snap(&mut d.x, &mut d.y),
            Action::DeployHero { x, y, .. }
            | Action::Cast { x, y, .. }
            | Action::DeploySiege { x, y, .. }
            | Action::DeployCc { x, y, .. }
            | Action::DeployRecalled { x, y, .. } => snap(x, y),
            Action::Ability { .. } | Action::OpenSiege { .. } => {}
        }
    }
    out
}

/// The plan's actions in the order sft.py's answer_plan lists them: by tick, stably, an ability without a tick right
/// after its hero's deploy.
fn sft_ordered(p: &Plan) -> Plan {
    let mut out = p.clone();
    let deployed: BTreeMap<String, i64> =
        p.actions.iter().filter_map(|a| if let Action::DeployHero { hero, tick, .. } = a { Some((hero.clone(), *tick)) } else { None }).collect();
    out.actions.sort_by_key(|a| match a {
        Action::Ability { hero, tick: None, .. } => (deployed.get(hero).copied().unwrap_or(0), 1),
        a => (a.tick(), 0),
    });
    out
}

fn json_of(p: &Plan) -> serde_json::Value {
    serde_json::to_value(p).unwrap()
}

#[test]
fn cell_centres_follow_the_answer_rule_and_a_centred_zone_keeps_its_cells() {
    // On the deployable square (-3..47) plan::cell_centre is sft.py's rule; off it, the nearest cell's centre.
    for k in 0..5000 {
        let x = -3.0 + k as f64 * 0.01;
        assert_eq!(plan::cell_centre(x), sft_cell_centre(x), "{x}");
    }
    for (x, centre) in [(-3.5, -2.75), (-100.0, -2.75), (47.0, 46.75), (60.0, 46.75), (11.5, 11.75), (22.0, 22.25), (19.725, 19.75)] {
        assert_eq!(plan::cell_centre(x), centre, "{x}");
    }
    // A centred zone stops in the same legal cell as a plain one, at the cell's centre.
    let data = air_data();
    let scout = layout(base());
    let (plain, centred) = (DeployZone::new(&data, &scout), DeployZone::new(&data, &scout).centred());
    for k in 0..800 {
        let s = k as f64 * 0.005;
        let ((x, y), (cx, cy)) = (plain.point(s), centred.point(s));
        assert_eq!((sft_cell_centre(x), sft_cell_centre(y)), (cx, cy), "s {s}");
        assert!(centred.is_legal(cx, cy), "s {s}");
    }
}

#[test]
fn every_point_the_attack_search_proposes_is_where_an_answer_writes_it() {
    // An SFT answer moves each drop and cast to the centre of its deploy cell and lists its actions in time order; the
    // search proposes only such points, in that order, so writing the answer changes nothing: templates, their mutants
    // and fresh samples alike, for a ground and an air army.
    let data = air_data();
    let scout = layout(base());
    for army in ["Barbarian:10", "Dragon:4"] {
        let space = Space::new(&data, &scout, plan::parse_army(army).unwrap(), 3, &LoadoutChoice::Search).unwrap();
        let dist = space.dist();
        let mut rng = Rng::new(3);
        let templates: Vec<Candidate> = space.templates(&data).into_iter().map(|(_, c)| c).collect();
        let mut candidates = templates.clone();
        for t in &templates {
            candidates.extend((0..10).map(|_| dist.mutate(t, &mut rng)));
        }
        candidates.extend((0..100).map(|_| dist.sample(&mut rng)));
        let mut casts = 0;
        for c in &candidates {
            let p = space.decode(c).plan;
            casts += p.actions.iter().filter(|a| matches!(a, Action::Cast { .. })).count();
            assert_eq!(json_of(&sft_snapped(&p)), json_of(&p));
            assert_eq!(json_of(&sft_ordered(&p)), json_of(&p));
        }
        assert!(casts > 0);
    }
}

#[test]
fn a_cocplan_report_holds_the_answer_it_scored() {
    // cocplan end to end on the fixture, with and without templates: the report's plan with its points moved as
    // sft.py moves an answer's is the report's plan byte for byte, it is already in the answer's order, and it plays to
    // the report's outcome.
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("planner-cocplan-answer");
    let _ = std::fs::remove_dir_all(&dir);
    let layouts = dir.join("layouts");
    std::fs::create_dir_all(&layouts).unwrap();
    let mut v = export();
    add_air(&mut v);
    let data_path = dir.join("data.json");
    std::fs::write(&data_path, v.to_string()).unwrap();
    std::fs::write(layouts.join("index.json"), json!([{ "slug": "b0", "split": "train" }]).to_string()).unwrap();
    std::fs::write(layouts.join("b0.json"), json!({ "name": "b0", "buildings": base() }).to_string()).unwrap();
    let (data, full) = (air_data(), layout(base()));
    let mut casts = 0;
    for (seed, templates) in [("1", "1"), ("2", "1"), ("3", "0"), ("4", "0")] {
        let out = dir.join(format!("out-{seed}"));
        let args = ["--data", data_path.to_str().unwrap(), "--layouts", layouts.to_str().unwrap(), "--split", "all", "--army", "Dragon:4",
            "--loadout", "search", "--beliefs", "0", "--population", "8", "--elite", "2", "--iterations", "3", "--groups", "2",
            "--threads", "2", "--seed", seed, "--templates", templates, "--out", out.to_str().unwrap()];
        let run = std::process::Command::new(env!("CARGO_BIN_EXE_cocplan")).args(args).output().unwrap();
        assert!(run.status.success(), "{}", String::from_utf8_lossy(&run.stderr));
        let report: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(out.join("b0.json")).unwrap()).unwrap();
        let scored: Plan = serde_json::from_value(report["plan"].clone()).unwrap();
        let answer = sft_snapped(&scored);
        assert_eq!(json_of(&answer), report["plan"], "seed {seed}");
        assert_eq!(json_of(&sft_ordered(&answer)), report["plan"], "seed {seed}");
        let o = plan::simulate(&data, &full, &answer).unwrap();
        let outcome = &report["outcome"];
        assert_eq!(json!([o.stars, o.percent, o.ticks]), json!([outcome["stars"], outcome["percent"], outcome["ticks"]]), "seed {seed}");
        casts += answer.actions.iter().filter(|a| matches!(a, Action::Cast { .. })).count();
    }
    assert!(casts > 0, "no report cast a spell");
}
