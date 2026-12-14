//! The attacking side's core framework on the synthetic export in tests/common: plan schema, army checks, the
//! command queue, heroes and equipment, the trigger engine, spells, siege cargo, cloning.

mod common;

use cocsim::army::{HeroLoadout, HeroMode, Loadout};
use cocsim::battle::{Battle, Event, Plan, Side, SpellSource, Timed, UnitKind};
use common::*;
use serde_json::json;
use std::collections::BTreeMap;

const KING_TILE: (f64, f64) = (11.5, 3.0);

fn tower() -> serde_json::Value {
    json!([{ "defId": "archer-tower", "x": 10, "y": 10 }])
}

fn mine() -> serde_json::Value {
    json!([{ "defId": "gold-mine", "x": 20, "y": 20 }])
}

#[test]
fn old_plans_still_parse_and_serialize_the_same() {
    let p: Plan = serde_json::from_value(json!({ "deploys": [{ "tick": 0, "troop": "Barbarian", "x": 1.0, "y": 2.0 }] })).unwrap();
    assert!(p.army.is_none() && p.actions.is_empty());
    assert_eq!(serde_json::to_value(&p).unwrap(), json!({ "deploys": [{ "tick": 0, "troop": "Barbarian", "level": null, "count": 1, "x": 1.0, "y": 2.0 }] }));
    let typed: Plan = serde_json::from_value(json!({
        "army": { "heroes": [{ "name": "King", "equipment": ["Vial"], "pet": "Owl" }], "spells": { "Rage": 1 } },
        "actions": [
            { "type": "deploy", "tick": 0, "troop": "Barbarian", "x": 1.0, "y": 2.0, "count": 2 },
            { "type": "deploy_hero", "tick": 5, "hero": "King", "x": 1.0, "y": 2.0 },
            { "type": "ability", "hero": "King", "when": { "hp_below_pct": 40 } },
            { "type": "ability", "hero": "King", "tick": 90 },
            { "type": "cast", "tick": 30, "spell": "Rage", "x": 3.0, "y": 4.0, "source": "cc" },
            { "type": "deploy_siege", "tick": 1, "x": 0.0, "y": 0.0 },
            { "type": "open_siege", "tick": 2 },
            { "type": "deploy_cc", "tick": 3, "x": 0.0, "y": 0.0 }
        ]
    })).unwrap();
    assert_eq!(typed.actions.len(), 8);
    assert!(typed.deploys.is_empty());
}

#[test]
fn deploy_actions_play_exactly_like_old_deploys() {
    let data = data();
    let old = run(&data, tower(), json!({ "deploys": [{ "tick": 0, "troop": "Barbarian", "x": 11.5, "y": 3.0, "count": 2 }] }));
    let new = run(&data, tower(), json!({ "actions": [{ "type": "deploy", "tick": 0, "troop": "Barbarian", "x": 11.5, "y": 3.0, "count": 2 }] }));
    assert_eq!(old.events, new.events);
    // Two Barbarians, 310 HP each, 72.5 damage per Archer Tower shot every 31 ticks from tick 0: 5 shots each.
    assert_eq!(died(&old.events, "Barbarian"), vec![124, 279]);
}

#[test]
fn loadout_check_keeps_the_legal_part() {
    let data = data();
    let hero = |name: &str, level: Option<usize>, eq: &[&str], pet: Option<&str>| HeroLoadout {
        name: name.into(),
        level,
        equipment: eq.iter().map(|s| s.to_string()).collect(),
        pet: pet.map(str::to_string),
        mode: None,
        ..HeroLoadout::default()
    };
    let army = Loadout {
        heroes: vec![
            hero("King", Some(3), &["Vial", "Gem", "Old", "Vial", "Boots", "Puppet"], Some("Owl")),
            hero("Warden", None, &[], Some("Owl")),
            hero("Queen", None, &[], None),
            hero("Champion", None, &[], None),
            hero("Prince", None, &[], None),
            hero("Nobody", None, &[], None),
        ],
        spells: BTreeMap::from([("Rage".to_string(), 3)]),
        siege: Some("Barbarian".into()),
        cc_troops: BTreeMap::from([("Wrecker".to_string(), 1), ("Giant".to_string(), 3)]),
        cc_spells: BTreeMap::new(),
        troops: BTreeMap::from([("Super Archer".to_string(), 1), ("Super Barbarian".to_string(), 2), ("Super Giant".to_string(), 1)]),
    };
    let (legal, problems) = army.check(&data);
    assert_eq!(problems, vec![
        "hero King: level 3 is not in 1..=2, 2 used",
        "hero King: equipment Gem belongs to Warden",
        "hero King: equipment Old is deprecated",
        "hero King: equipment Vial listed twice",
        "hero King: only 2 equipment slots, Puppet dropped",
        "hero Warden: pet Owl already goes with another hero",
        "hero Prince: only 4 hero slots",
        "hero Nobody: not in the export",
        // Rage takes 2 housing of 4.
        "spell: 3x Rage do not fit in 4 housing, 2 kept",
        "clan castle troop Wrecker: siege machines go in `siege`",
        // 3 Giants x 5 housing in 10.
        "clan castle troop: 3x Giant do not fit in 10 housing, 2 kept",
        "siege Barbarian: not a siege machine",
        "troop Super Giant: only 2 super troop types",
        // 12 + 2 x 5 = 22 > 20 camp housing.
        "troop: 2x Super Barbarian do not fit in 20 housing, 1 kept",
    ]);
    assert_eq!(legal.heroes.iter().map(|h| h.name.as_str()).collect::<Vec<_>>(), ["King", "Warden", "Queen", "Champion"]);
    assert_eq!(legal.heroes[0].level, Some(2));
    assert_eq!(legal.heroes[0].equipment, ["Vial", "Boots"]);
    assert_eq!(legal.heroes[0].pet.as_deref(), Some("Owl"));
    assert_eq!(legal.heroes[1].pet, None);
    assert_eq!(legal.spells, BTreeMap::from([("Rage".to_string(), 2)]));
    assert_eq!(legal.cc_troops, BTreeMap::from([("Giant".to_string(), 2)]));
    assert_eq!(legal.siege, None);
    assert_eq!(legal.troops, BTreeMap::from([("Super Archer".to_string(), 1), ("Super Barbarian".to_string(), 1)]));
    assert!(legal.validate(&data).is_empty());
}

#[test]
fn a_hero_gets_its_equipment_stats() {
    let data = data();
    let mut b = battle(&data, mine(), json!({
        "army": { "heroes": [{ "name": "King", "equipment": ["Vial"] }] },
        "actions": [{ "type": "deploy_hero", "tick": 0, "hero": "King", "x": 1.0, "y": 1.0 }]
    }));
    b.step();
    let i = b.hero_unit("King").unwrap();
    let king = &b.troops[i];
    // Level 2 (the Hero Hall 12 cap): 1000 HP + Vial level 2 (the Blacksmith 10 cap) 200 HP.
    assert_eq!(king.spec.hp, 120_000);
    // (100 + 50) DPS x 1000 ms / 10 hundredths per hit; 25% attack speed: 1000 * 100 / 125 = 800 ms = 50 ticks.
    assert_eq!(king.spec.damage, 15_000);
    assert_eq!(king.spec.interval, 50);
    assert!(matches!(king.kind(), Some(UnitKind::Hero { slot: 0, .. })));
    assert_eq!(b.events[0], Event::HeroDeployed { tick: 0, hero: "King".into(), id: 0 });
    assert_eq!(deployed(&b.events, "King"), vec![(0, 0)]);
    // The slot keeps the pieces' specs (columns included) at their capped levels.
    let pieces: Vec<(&str, usize)> = b.heroes()[0].equipment.iter().map(|e| (e.name.as_str(), e.level)).collect();
    assert_eq!(pieces, [("Vial", 2)]);
    assert_eq!(b.heroes()[0].equipment[0].columns.row().int("HealOnActivation"), 300);
    // The heroes track simulates a hero's behaviour, so its stub's warning is gone.
    assert!(!b.warnings.iter().any(|w| w.contains("(heroes track)")));
}

#[test]
fn an_air_warden_uses_its_alt_columns() {
    let data = data();
    let mut b = battle(&data, mine(), json!({
        "army": { "heroes": [{ "name": "Warden", "mode": "air" }, { "name": "Queen", "mode": "air" }] },
        "actions": [{ "type": "deploy_hero", "tick": 0, "hero": "Warden", "x": 1.0, "y": 1.0 }]
    }));
    assert!(b.warnings.contains(&"army: hero Queen: has no air mode".to_string()));
    b.step();
    let w = &b.troops[b.hero_unit("Warden").unwrap()];
    // AltAttackRange 700 hundredths of a tile = 3584 units; AltModeFlying.
    assert_eq!((w.spec.range, w.spec.flying), (3584, true));
    assert!(matches!(w.kind(), Some(UnitKind::Hero { mode: HeroMode::Air, .. })));
}

#[test]
fn an_ability_after_deploy_ms_fires_on_time_and_runs_its_duration() {
    let data = data();
    let out = run(&data, mine(), json!({
        "army": { "heroes": [{ "name": "King", "equipment": ["Vial"] }] },
        "actions": [
            { "type": "deploy_hero", "tick": 10, "hero": "King", "x": 19.0, "y": 21.5 },
            { "type": "ability", "hero": "King", "when": { "after_deploy_ms": 1000 } }
        ]
    }));
    // 1000 ms = 62 ticks after tick 10; DeactivateAfterTime 5000 ms = 312 ticks.
    assert_eq!(ability_events(&out.events, "KingRage"), vec![(72, false), (384, true)]);
}

#[test]
fn an_ability_fires_the_tick_after_health_falls_below() {
    let data = data();
    let out = run(&data, tower(), json!({
        "army": { "heroes": [{ "name": "King" }] },
        "actions": [
            { "type": "deploy_hero", "tick": 0, "hero": "King", "x": KING_TILE.0, "y": KING_TILE.1 },
            { "type": "ability", "hero": "King", "when": { "hp_below_pct": 50 } }
        ]
    }));
    // The King has no equipment, so no player ability: the press warns. Covered below with equipment.
    assert!(starts(&out.events, "KingRage").is_empty());
    let out = run(&data, tower(), json!({
        "army": { "heroes": [{ "name": "King", "equipment": ["Puppet"] }] },
        "actions": [
            { "type": "deploy_hero", "tick": 0, "hero": "King", "x": KING_TILE.0, "y": KING_TILE.1 },
            { "type": "ability", "hero": "King", "when": { "hp_below_pct": 50 } }
        ]
    }));
    // 100000 HP, 7250 per shot from tick 0 every 31 ticks: below 50000 after the 7th shot (tick 186), checked at 187.
    assert_eq!(starts(&out.events, "KingSummon"), vec![187]);
}

#[test]
fn a_percent_at_least_ability_reads_the_percent_the_player_sees() {
    // A Lightning fells the Hut, 1 of 3 counted buildings: the percent shows 34 (rounded up), a building before the
    // exact fraction reaches it, and the 34% watch fires the next tick. The King stands far from the rest.
    let data = strike_data();
    let mut b = battle(&data, strike_base(1, 3), json!({
        "army": { "heroes": [{ "name": "King", "equipment": ["Vial"] }], "spells": { "Lightning": 1 } },
        "actions": [
            { "type": "deploy_hero", "tick": 0, "hero": "King", "x": 40.0, "y": 40.0 },
            { "type": "ability", "hero": "King", "when": { "percent_at_least": 34 } },
            strike(10)
        ]
    }));
    step_to(&mut b, 60);
    let fell: Vec<(i64, u32)> =
        b.events.iter().filter_map(|e| match e { Event::Destroyed { tick, percent, .. } => Some((*tick, *percent)), _ => None }).collect();
    assert_eq!(fell.len(), 1);
    assert_eq!(fell[0].1, 34);
    assert_eq!(starts(&b.events, "KingRage"), vec![fell[0].0 + 1]);
}

#[test]
fn the_ability_button_works_once() {
    let data = data();
    let b = {
        let mut b = battle(&data, mine(), json!({
            "army": { "heroes": [{ "name": "King", "equipment": ["Vial"] }] },
            "actions": [
                { "type": "deploy_hero", "tick": 0, "hero": "King", "x": 19.0, "y": 21.5 },
                { "type": "ability", "hero": "King", "tick": 5 },
                { "type": "ability", "hero": "King", "tick": 9 },
                { "type": "ability", "hero": "Warden", "tick": 9 }
            ]
        }));
        step_to(&mut b, 20);
        b
    };
    assert_eq!(starts(&b.events, "KingRage"), vec![5]);
    assert!(b.warnings.contains(&"ability for Warden: not in the army".to_string()));
    assert!(b.warnings.contains(&"ability for King at tick 9: already used".to_string()));
    assert_eq!(b.heroes()[0].presses, 1);
    // The ability's stat change goes to the status track: BoostDamagePercentage 50 while KingRage lasts.
    let king = b.hero_unit("King").unwrap();
    assert_eq!(b.troops[king].status().unwrap().ability_damage_pct.at(b.tick), 50);
}

#[test]
fn a_while_alive_ability_refires_every_cooldown_up_to_max_activations() {
    let data = data();
    let mut b = battle(&data, mine(), json!({
        "army": { "heroes": [{ "name": "Warden", "equipment": ["Gem"] }] },
        "actions": [{ "type": "deploy_hero", "tick": 0, "hero": "Warden", "x": 19.0, "y": 21.5 }]
    }));
    step_to(&mut b, 400);
    // ActivationCooldown 1000 ms = 62 ticks, first one cooldown after deploy; MaxActivations 3; 1 ms duration.
    assert_eq!(ability_events(&b.events, "WardenPulse"), vec![(62, false), (62, true), (124, false), (124, true), (186, false), (186, true)]);
}

#[test]
fn troop_abilities_count_hits_and_fire_on_death() {
    let data = data();
    let mut b = battle(&data, mine(), json!({ "deploys": [{ "tick": 0, "troop": "Hitter", "x": 19.5, "y": 21.5 }] }));
    step_to(&mut b, 400);
    // In reach at tick 0, first hit one interval (62 ticks) later, then every 62: 3rd hit at 186, 6th at 372.
    assert_eq!(starts(&b.events, "EveryThird"), vec![186, 372]);
    let out = run(&data, tower(), json!({ "deploys": [{ "tick": 0, "troop": "Bomber", "x": 11.5, "y": 3.0 }] }));
    // Five Archer Tower shots kill 310 HP at tick 124.
    assert_eq!(died(&out.events, "Bomber"), vec![124]);
    assert_eq!(starts(&out.events, "LastWords"), vec![124]);
}

#[test]
fn casts_spend_spells_and_track_stubs_warn_once() {
    let data = data();
    let mut b = battle(&data, mine(), json!({
        "army": { "spells": { "Lightning": 2 } },
        "deploys": [{ "tick": 0, "troop": "Barbarian", "x": 10.0, "y": 10.0 }],
        "actions": [
            { "type": "cast", "tick": 5, "spell": "Lightning", "x": 10.0, "y": 10.0 },
            { "type": "cast", "tick": 6, "spell": "Lightning", "x": 10.0, "y": 10.0 },
            { "type": "cast", "tick": 7, "spell": "Lightning", "x": 10.0, "y": 10.0 },
            { "type": "cast", "tick": 7, "spell": "Rage", "x": 10.0, "y": 10.0 },
            { "type": "cast", "tick": 7, "spell": "Lightning", "x": 10.0, "y": 10.0, "source": "cc" }
        ]
    }));
    assert!(b.warnings.contains(&"cast Lightning at tick 7: none left in the army".to_string()));
    assert!(b.warnings.contains(&"cast Rage at tick 7: none left in the army".to_string()));
    assert!(b.warnings.contains(&"cast Lightning at tick 7: none left in the clan castle".to_string()));
    assert_eq!(b.reserve().spells["Lightning"], 0);
    step_to(&mut b, 20);
    let casts: Vec<i64> = b.events.iter().filter_map(|e| match e {
        Event::SpellCast { tick, spell, source: SpellSource::Camp, .. } if spell == "Lightning" => Some(*tick),
        _ => None,
    }).collect();
    assert_eq!(casts, vec![5, 6]);
    // The attacker's Lightning leaves its own Barbarian alone.
    assert_eq!(b.troops[0].hp, 31_000);
    // Two Lightnings landed: whatever a track still reports as not simulated, it reports once.
    let mut seen = std::collections::BTreeSet::new();
    assert!(b.warnings.iter().all(|w| seen.insert(w)), "{:?}", b.warnings);
}

#[test]
fn an_attack_spell_pulses_first_after_its_hit_time() {
    let data = data();
    let mut b = battle(&data, mine(), json!({
        "army": { "spells": { "Rage": 1 } },
        "actions": [{ "type": "cast", "tick": 10, "spell": "Rage", "x": 30.0, "y": 30.0 }]
    }));
    b.hold_open = true;
    step_to(&mut b, 11);
    let s = b.spells_on_field();
    // HitTimeMS 400 = 25 ticks after the cast at tick 10.
    assert_eq!((s.len(), s[0].name.as_str(), s[0].side, s[0].next, s[0].hits_left), (1, "Rage", Side::Attack, 35, 10));
    // Spells must land within 8 tiles of the map.
    let mut far = battle(&data, mine(), json!({
        "army": { "spells": { "Rage": 1 } },
        "actions": [{ "type": "cast", "tick": 0, "spell": "Rage", "x": -9.0, "y": 0.0 }]
    }));
    assert!(far.warnings.contains(&"cast Rage at tick 0: (-9, 0) is too far outside the map".to_string()));
    far.step();
    assert!(far.spells_on_field().is_empty());
}

#[test]
fn an_equipment_spell_is_an_aura_that_follows_its_hero() {
    let data = data();
    let mut b = battle(&data, tower(), json!({
        "army": { "heroes": [{ "name": "King", "equipment": ["Boots"] }] },
        "actions": [{ "type": "deploy_hero", "tick": 0, "hero": "King", "x": KING_TILE.0, "y": KING_TILE.1 }]
    }));
    step_to(&mut b, 30);
    let i = b.hero_unit("King").unwrap();
    let aura = b.spells_on_field().into_iter().find(|s| s.name == "Boots Aura").unwrap();
    assert_eq!((aura.side, aura.owner), (Side::Attack, Some(i)));
    // The aura moved with the King (its position at the last pulse check, tick 29).
    assert_ne!(aura.center, cocsim::geom::Pos { x: (KING_TILE.0 * 512.0) as i64, y: (KING_TILE.1 * 512.0) as i64 });
    // 100000 HP, 7250 per Archer Tower shot every 31 ticks from tick 0: the 14th shot, at tick 403, kills it.
    step_to(&mut b, 404);
    assert_eq!(died(&b.events, "King"), vec![403]);
    assert!(b.spells_on_field().iter().all(|s| s.name != "Boots Aura"));
}

#[test]
fn a_pet_comes_down_with_its_hero() {
    let data = data();
    let mut b = battle(&data, mine(), json!({
        "army": { "heroes": [{ "name": "King", "pet": "Owl" }] },
        "actions": [{ "type": "deploy_hero", "tick": 3, "hero": "King", "x": 5.0, "y": 5.0 }]
    }));
    step_to(&mut b, 4);
    assert_eq!(deployed(&b.events, "King"), vec![(3, 0)]);
    assert_eq!(deployed(&b.events, "Owl"), vec![(3, 1)]);
    assert!(matches!(b.troops[1].kind(), Some(UnitKind::Pet { master: 0 })));
    assert_eq!(b.heroes()[0].pet_unit, Some(1));
}

#[test]
fn a_siege_machine_carries_the_clan_castle_troops() {
    let data = data();
    let mut b = battle(&data, mine(), json!({
        "army": { "siege": "Wrecker", "cc_troops": { "Barbarian": 3 } },
        "actions": [
            { "type": "deploy_siege", "tick": 0, "x": 5.0, "y": 5.0 },
            { "type": "deploy_siege", "tick": 1, "x": 5.0, "y": 5.0 },
            { "type": "open_siege", "tick": 5 },
            { "type": "deploy_cc", "tick": 10, "x": 5.0, "y": 5.0 }
        ]
    }));
    assert!(b.warnings.contains(&"deploy_siege at tick 1: no siege machine left in the army".to_string()));
    step_to(&mut b, 12);
    assert!(b.events.contains(&Event::SiegeOpened { tick: 5, siege: "Wrecker".into(), id: 0 }));
    assert!(b.events.contains(&Event::CcReleased { tick: 5, count: 3 }));
    assert_eq!(deployed(&b.events, "Barbarian"), vec![(5, 1), (5, 2), (5, 3)]);
    assert!(matches!(b.troops[1].kind(), Some(UnitKind::Cc)));
    assert!(b.warnings.contains(&"deploy_cc at tick 10: the clan castle troops are already out".to_string()));
}

#[test]
fn illegal_actions_are_warnings() {
    let data = data();
    let b = battle(&data, mine(), json!({
        "army": { "troops": { "Barbarian": 3 }, "heroes": [{ "name": "King" }] },
        "actions": [
            { "type": "deploy", "tick": 0, "troop": "Barbarian", "x": 5.0, "y": 5.0, "count": 5 },
            { "type": "deploy", "tick": 0, "troop": "Giant", "x": 5.0, "y": 5.0 },
            { "type": "deploy_hero", "tick": 0, "hero": "King", "x": 5.0, "y": 5.0 },
            { "type": "deploy_hero", "tick": 9, "hero": "King", "x": 5.0, "y": 5.0 },
            { "type": "deploy_hero", "tick": 0, "hero": "Warden", "x": 5.0, "y": 5.0 },
            { "type": "ability", "hero": "King" },
            { "type": "deploy_cc", "tick": 0, "x": 5.0, "y": 5.0 },
            { "type": "open_siege", "tick": 3 }
        ]
    }));
    for w in [
        "deploy 5x Barbarian at tick 0: only 3 left in the army, 3 deployed",
        "deploy 1x Giant at tick 0: only 0 left in the army, 0 deployed",
        "deploy_hero King at tick 9: already deployed",
        "deploy_hero Warden at tick 0: not in the army",
        "ability for King: needs a tick or a when",
        "deploy_cc at tick 0: the clan castle is empty or already deployed",
    ] {
        assert!(b.warnings.contains(&w.to_string()), "missing warning {w:?} in {:?}", b.warnings);
    }
    let out = b.run();
    assert_eq!(deployed(&out.events, "Barbarian").len(), 3);
    // A deploy of a troop the export lacks is still an error.
    let mut b = Battle::new(&data, &layout(mine())).unwrap();
    assert!(b.schedule(&data, &plan(json!({ "deploys": [{ "tick": 0, "troop": "Nobody", "x": 1.0, "y": 1.0 }] }))).is_err());
}

#[test]
fn a_frozen_defense_holds_fire() {
    let data = data();
    let mut b = battle(&data, tower(), json!({ "deploys": [{ "tick": 0, "troop": "Barbarian", "x": 11.5, "y": 3.0 }] }));
    b.buildings[0].fx.frozen_until = 100;
    let out = b.run();
    // First shot when the freeze ends at tick 100, then four more 31 ticks apart.
    assert_eq!(died(&out.events, "Barbarian"), vec![100 + 4 * 31]);
}

#[test]
fn clones_run_exactly_like_the_original() {
    let data = data();
    let p = json!({
        "army": { "heroes": [{ "name": "King", "equipment": ["Vial", "Boots"], "pet": "Owl" }, { "name": "Warden", "equipment": ["Gem"] }],
                  "spells": { "Rage": 2 }, "siege": "Wrecker", "cc_troops": { "Giant": 2 } },
        "deploys": [{ "tick": 0, "troop": "Barbarian", "x": 11.5, "y": 3.0, "count": 4 }],
        "actions": [
            { "type": "deploy_hero", "tick": 20, "hero": "King", "x": 11.5, "y": 3.0 },
            { "type": "deploy_hero", "tick": 25, "hero": "Warden", "x": 12.0, "y": 3.0 },
            { "type": "ability", "hero": "King", "when": { "hp_below_pct": 70 } },
            { "type": "cast", "tick": 60, "spell": "Rage", "x": 11.5, "y": 8.0 },
            { "type": "deploy_siege", "tick": 40, "x": 11.0, "y": 2.0 },
            { "type": "deploy", "tick": 50, "troop": "Hitter", "x": 9.5, "y": 11.5 }
        ]
    });
    let template = battle(&data, tower(), p);
    let a = template.clone().run();
    let b = template.clone().run();
    assert_eq!(a.events, b.events);
    assert!(a.ticks > 100);
    let mut mid = template.clone();
    step_to(&mut mid, 90);
    let copy = mid.clone();
    assert_eq!(mid.run().events, copy.run().events);
    assert_eq!(template.run().events, a.events);
}

#[test]
fn battles_can_move_between_threads() {
    fn send<T: Send + Clone>() {}
    send::<Battle>();
}

#[test]
fn hold_open_waits_for_more_commands() {
    let data = data();
    let mut b = Battle::new(&data, &layout(mine())).unwrap();
    assert!(b.finished());
    b.hold_open = true;
    assert!(!b.finished());
    step_to(&mut b, 50);
    assert_eq!(b.tick, 50);
    // Scheduled for a past tick: it applies on the next step.
    b.schedule(&data, &plan(json!({ "deploys": [{ "tick": 10, "troop": "Barbarian", "x": 5.0, "y": 5.0 }] }))).unwrap();
    b.step();
    assert_eq!(deployed(&b.events, "Barbarian"), vec![(50, 0)]);
    b.hold_open = false;
    assert!(!b.finished());
}

#[test]
fn the_contract_example_plan_parses_schedules_and_runs() {
    let data = data();
    let p: Plan = serde_json::from_str(r#"{"army":{"heroes":[{"name":"King","equipment":["Vial","Boots"],"pet":"Owl"},{"name":"Warden","mode":"air"}],"spells":{"Rage":2},"siege":"Wrecker","cc_troops":{"Barbarian":3},"cc_spells":{"Lightning":1},"troops":{"Barbarian":10}},
 "actions":[{"type":"deploy","tick":0,"troop":"Barbarian","count":5,"x":2,"y":20},{"type":"deploy_hero","tick":5,"hero":"King","x":2,"y":22},{"type":"ability","hero":"King","when":{"hp_below_pct":40}},{"type":"cast","tick":300,"spell":"Rage","x":15,"y":20},{"type":"cast","tick":320,"spell":"Lightning","x":15,"y":20,"source":"cc"},{"type":"deploy_siege","tick":10,"x":1,"y":20},{"type":"open_siege","tick":600}]}"#).unwrap();
    let mut b = Battle::new(&data, &layout(json!([{ "defId": "archer-tower", "x": 10, "y": 18 }, { "defId": "gold-mine", "x": 20, "y": 20 }]))).unwrap();
    b.schedule(&data, &p).unwrap();
    // Everything in the example is legal for the fixture: no planning warnings.
    assert!(b.warnings.is_empty(), "{:?}", b.warnings);
    assert_eq!((b.reserve().troops.as_ref().unwrap()["Barbarian"], b.reserve().spells["Rage"], b.reserve().cc_spells["Lightning"]), (5, 1, 0));
    let out = b.run();
    let casts: Vec<(i64, &str, SpellSource)> = out.events.iter().filter_map(|e| match e {
        Event::SpellCast { tick, spell, source, .. } => Some((*tick, spell.as_str(), *source)),
        _ => None,
    }).collect();
    assert_eq!(casts, vec![(300, "Rage", SpellSource::Camp), (320, "Lightning", SpellSource::Cc)]);
    assert!(out.events.contains(&Event::HeroDeployed { tick: 5, hero: "King".into(), id: 5 }));
    // The Wrecker carries the three Clan Castle Barbarians and lets them out once (opened or destroyed).
    assert_eq!(out.events.iter().filter(|e| matches!(e, Event::SiegeOpened { .. })).count(), 1);
    assert!(out.events.iter().any(|e| matches!(e, Event::CcReleased { count: 3, .. })));
}

#[test]
fn invisible_units_dodge_defenses_but_traps_go_by_triggers_traps() {
    let data = data_with(|v| {
        v["traps"]["Bomb"] = entity(json!({ "Width": 1, "GroundTrigger": true, "TriggerRadius": 150, "Damage": 100, "DamageRadius": 300,
            "ActionFrame": 0, "MinTriggerHousingLimit": 1 }));
        v["troops"]["Bomber"]["levels"][0]["TriggersTraps"] = json!(true);
    });
    // The Bomber walks from (11.5, 3) down to the tower and over the bomb at tile (11, 6).
    let objects = json!([{ "defId": "archer-tower", "x": 10, "y": 10 }, { "defId": "bomb", "x": 11, "y": 6 }]);
    let start = |status: &dyn Fn(&mut cocsim::battle::Status)| {
        let mut b = battle(&data, objects.clone(), json!({ "deploys": [{ "tick": 0, "troop": "Bomber", "x": 11.5, "y": 3.0 }] }));
        b.step();
        status(&mut b.troops[0].ext.as_mut().unwrap().status);
        step_to(&mut b, 300);
        b
    };
    let fired = |b: &Battle| b.events.iter().filter(|e| matches!(e, Event::TrapFired { .. })).count();
    // Invisible from tick 1: the tower's tick-0 shot (7250) is its last; the bomb (100 HP = 10000) still goes off.
    let b = start(&|s| s.invisible_until = 10_000);
    assert_eq!(fired(&b), 1);
    assert_eq!(b.troops[0].hp, 31_000 - 7_250 - 10_000);
    // TriggersTraps switched off by a status: no bomb, and the tower kills it with its fifth shot at tick 4 x 31.
    let b = start(&|s| s.triggers_traps = Timed::new(-1, 10_000));
    assert_eq!(fired(&b), 0);
    assert_eq!(died(&b.events, "Bomber"), vec![124]);
}

#[test]
fn an_attack_slow_stretches_a_defense_reload() {
    let data = data();
    let mut b = battle(&data, tower(), json!({ "deploys": [{ "tick": 0, "troop": "Barbarian", "x": 11.5, "y": 3.0 }] }));
    b.buildings[0].fx.attack_slow = Timed::new(-50, 10_000);
    let out = b.run();
    // Reload 31 ticks stretched by -50%: 31 * 100 / 50 = 62. Five 7250 shots kill 310 HP: ticks 0, 62, 124, 186, 248.
    assert_eq!(died(&out.events, "Barbarian"), vec![248]);
}

#[test]
fn spell_summons_list_every_kind() {
    let data = data_with(|v| {
        v["spells"]["Launch"] = entity(json!({ "HousingSpace": 1, "SummonTroop": "Giant;Barbarian", "UnitsToSpawn": "1;2",
            "SpawnUpgradeLevel": "1;1", "SpawnFirstGroupSize": "0;2", "SpawnDuration": "1000;500" }));
        v["spells"]["Bats"] = entity(json!({ "HousingSpace": 1, "SummonTroop": "Barbarian", "UnitsToSpawn": 5 }));
    });
    let b = battle(&data, mine(), json!({
        "army": { "spells": { "Launch": 1, "Bats": 1 } },
        "actions": [{ "type": "cast", "tick": 0, "spell": "Launch", "x": 5.0, "y": 5.0 }, { "type": "cast", "tick": 0, "spell": "Bats", "x": 5.0, "y": 5.0 }]
    }));
    assert!(b.warnings.is_empty(), "{:?}", b.warnings);
    let kinds = |name: &str| -> Vec<(String, usize, i64, i64, i64)> {
        b.armory().spell(name, 0).unwrap().summon.iter().map(|s| (s.troop.clone(), s.level, s.units, s.first_group, s.duration)).collect()
    };
    // SpawnDuration 1000 ms = 62 ticks, 500 ms = 31 ticks.
    assert_eq!(kinds("Launch"), vec![("Giant".into(), 1, 1, 0, 62), ("Barbarian".into(), 1, 2, 2, 31)]);
    assert_eq!(kinds("Bats"), vec![("Barbarian".into(), 0, 5, 0, 0)]);
    assert!(b.armory().unit("Giant", 0).is_some() && b.armory().unit("Barbarian", 0).is_some());
}

#[test]
fn a_battle_reads_globals_by_name() {
    let data = data();
    let b = battle(&data, mine(), json!({}));
    let clone = b.clone();
    assert_eq!(clone.globals().int("MAX_ACTIVE_SUPER_LICENCES"), Some(2));
    assert_eq!(clone.globals().pairs("TAVERN_LEVEL_TO_HERO_SLOT_COUNT"), vec![(1, 1), (3, 2), (5, 3), (7, 4)]);
    assert_eq!((clone.globals().flag("NOT_THERE"), clone.globals().int("NOT_THERE")), (None, None));
}

#[test]
fn a_unit_resolved_at_a_lower_level_first_does_not_replace_the_armys() {
    let data = data_with(|v| {
        v["troops"]["Giant"] = leveled(vec![
            json!({ "Hitpoints": 1000, "DPS": 30, "AttackSpeed": 2000, "AttackRange": 100, "Speed": 150, "HousingSpace": 5 }),
            json!({ "Hitpoints": 2000 })]);
        v["spells"]["Launch"] = entity(json!({ "HousingSpace": 1, "SummonTroop": "Giant", "UnitsToSpawn": 1, "SpawnUpgradeLevel": 1 }));
    });
    // The cast resolves Giant level 1 for the spell; the deploy after it still brings the army's level 2.
    let mut b = battle(&data, mine(), json!({
        "army": { "spells": { "Launch": 1 } },
        "actions": [{ "type": "cast", "tick": 0, "spell": "Launch", "x": 5.0, "y": 5.0 },
                    { "type": "deploy", "tick": 0, "troop": "Giant", "x": 5.0, "y": 5.0 }]
    }));
    b.step();
    assert_eq!((b.troops[0].spec.level, b.troops[0].spec.hp), (2, 200_000));
    assert_eq!(b.armory().unit("Giant", 1).map(|u| u.spec.hp), Some(100_000));
}
