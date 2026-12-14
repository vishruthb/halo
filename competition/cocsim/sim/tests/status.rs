//! The status track on the synthetic export in tests/common: spells that help attacking units (Rage, Haste-like
//! boosts, Healing and its stacking, Invisibility, Jump, Ice Block, AngrySpell, Life Gem auras) and ability stats
//! (shields, heals, overrides, regeneration, health increases, alone-rage, invisibility, self-destruct).
//!
//! Tick arithmetic used throughout: 16 ms ticks, so 300 ms = 18 ticks, 400 ms = 25, 1000 ms = 62, 1600 ms = 100.
//! A cast at tick t first pulses at t + HitTimeMS; a pulse's effect holds rules::spell_hold ticks (BoostTimeMS, but
//! at least the pulse interval plus one). Hit points are hundredths. The Archer Tower fires 7250 every 31 ticks from
//! tick 0 at a unit at (11.5, 3).

mod common;

use cocsim::battle::{Battle, Event, Timed};
use common::*;
use serde_json::{json, Value};

const TOWER_TILE: (f64, f64) = (11.5, 3.0);

fn tower() -> Value {
    json!([{ "defId": "archer-tower", "x": 10, "y": 10 }])
}

fn mine() -> Value {
    json!([{ "defId": "gold-mine", "x": 20, "y": 20 }])
}

/// The fixture plus a troop that never moves (1000 HP) and the rows a test adds.
fn data_plus(patch: impl FnOnce(&mut Value)) -> cocsim::data::GameData {
    data_with(|v| {
        v["troops"]["Statue"] = entity(json!({ "Hitpoints": 1000, "DPS": 10, "AttackSpeed": 1000, "AttackRange": 100, "Speed": 0, "HousingSpace": 1 }));
        patch(v);
    })
}

fn ability(v: &mut Value, name: &str, row: Value) {
    v["referenced"]["special_abilities"][name] = entity(row);
}

fn unit(b: &Battle, troop: &str) -> usize {
    b.events.iter().find_map(|e| match e {
        Event::Deployed { troop: t, id, .. } if t == troop => Some(*id),
        _ => None,
    }).unwrap()
}

fn status(b: &Battle, i: usize) -> &cocsim::battle::Status {
    b.troops[i].status().expect("an extended unit")
}

#[test]
fn rage_boosts_damage_and_speed_and_heroes_get_the_global_share() {
    let data = data_plus(|v| {
        v["globals"]["HERO_RAGE_MULTIPLIER"] = json!({ "levels": [{ "NumberValue": 50 }] });
        v["globals"]["HERO_RAGE_SPEED_MULTIPLIER"] = json!({ "levels": [{ "NumberValue": 50 }] });
        ability(v, "Aloof", json!({ "ImmuneToFriendlySpells": true }));
        v["troops"]["Hermit"] = entity(json!({ "Hitpoints": 100, "AttackSpeed": 1000, "Speed": 0, "HousingSpace": 1,
            "SpecialAbilities": "Aloof", "SpecialAbilitiesLevel": "1" }));
    });
    let mut b = battle(&data, mine(), json!({
        "army": { "heroes": [{ "name": "King" }], "spells": { "Rage": 1 } },
        "deploys": [{ "tick": 0, "troop": "Statue", "x": 10.0, "y": 10.0 }, { "tick": 0, "troop": "Hermit", "x": 10.0, "y": 10.5 }],
        "actions": [
            { "type": "deploy_hero", "tick": 0, "hero": "King", "x": 10.5, "y": 10.0 },
            { "type": "cast", "tick": 0, "spell": "Rage", "x": 10.0, "y": 10.0 }
        ]
    }));
    step_to(&mut b, 26);
    let (statue, king, hermit) = (unit(&b, "Statue"), b.hero_unit("King").unwrap(), unit(&b, "Hermit"));
    // First pulse at tick 25; no BoostTimeMS, so it holds 18 + 1 = 19 ticks: until 44.
    assert_eq!((status(&b, statue).spell_damage_pct, status(&b, statue).speed_pct), (Timed::new(150, 44), Timed::new(20, 44)));
    // The King: DamageBoostPercent 150 x 50% = 75; no SpeedBoost2, so SpeedBoost 20 x 50% = 10.
    assert_eq!((status(&b, king).spell_damage_pct, status(&b, king).speed_pct), (Timed::new(75, 44), Timed::new(10, 44)));
    // ImmuneToFriendlySpells: the Hermit's own ability keeps the Rage off.
    assert_eq!(status(&b, hermit).spell_damage_pct, Timed::NONE);
    // Ten pulses, the last at 25 + 9 x 18 = 187; the Statue (it never moves) keeps the boost to 206.
    step_to(&mut b, 300);
    assert_eq!(status(&b, statue).spell_damage_pct, Timed::new(150, 206));
    assert_eq!(status(&b, statue).spell_damage_pct.at(300), 0);
}

#[test]
fn a_haste_like_spell_gives_heroes_speed_boost_2_and_lingers() {
    let data = data_plus(|v| {
        v["spells"]["Hurry"] = entity(json!({ "HousingSpace": 1, "HitTimeMS": 400, "Radius": 500, "NumberOfHits": 1, "TimeBetweenHitsMS": 300,
            "SpeedBoost": 40, "SpeedBoost2": 25, "BoostTimeMS": 1000 }));
    });
    let mut b = battle(&data, mine(), json!({
        "army": { "heroes": [{ "name": "King" }], "spells": { "Hurry": 1 } },
        "deploys": [{ "tick": 0, "troop": "Statue", "x": 10.0, "y": 10.0 }],
        "actions": [
            { "type": "deploy_hero", "tick": 0, "hero": "King", "x": 10.5, "y": 10.0 },
            { "type": "cast", "tick": 0, "spell": "Hurry", "x": 10.0, "y": 10.0 }
        ]
    }));
    step_to(&mut b, 26);
    // One pulse at 25, held BoostTimeMS 1000 = 62 ticks: until 87. Heroes take SpeedBoost2.
    assert_eq!(status(&b, unit(&b, "Statue")).speed_pct, Timed::new(40, 87));
    assert_eq!(status(&b, b.hero_unit("King").unwrap()).speed_pct, Timed::new(25, 87));
}

#[test]
fn raged_walkers_cover_more_ground() {
    // A Barbarian walks from (4.25, 21.75) toward a gold mine at (20, 20) for 85 ticks, with and without a Rage on it.
    let data = data();
    let walk = |rage: bool| {
        let spells = if rage { json!({ "Rage": 1 }) } else { json!({}) };
        let mut actions = vec![json!({ "type": "deploy", "tick": 0, "troop": "Barbarian", "x": 4.25, "y": 21.75 })];
        if rage {
            actions.push(json!({ "type": "cast", "tick": 0, "spell": "Rage", "x": 4.25, "y": 21.75 }));
        }
        let mut b = battle(&data, mine(), json!({ "army": { "spells": spells }, "actions": actions }));
        step_to(&mut b, 85);
        let (dx, dy) = ((b.troops[0].pos.x - 2176) as f64, (b.troops[0].pos.y - 11136) as f64);
        dx.hypot(dy).round() as i64
    };
    // Speed 200 = 1024 units a second: 1024 x 85 / 60 = 1450 units in ticks 0..=84. With the Rage (first pulse at 25,
    // so from tick 26) SpeedBoost 20 adds 250 table Speed, 1280 units a second: (1024 x 26 + 2304 x 59) / 60 = 2709.
    assert!((walk(false) - 1450).abs() <= 2, "plain walked {}", walk(false));
    assert!((walk(true) - 2709).abs() <= 2, "raged walked {}", walk(true));
}

#[test]
fn healing_heals_heroes_less_and_overlapping_heals_stack_down() {
    let data = data_plus(|v| {
        v["spells"]["Heal"] = entity(json!({ "HousingSpace": 1, "HitTimeMS": 400, "Radius": 500, "NumberOfHits": 3, "TimeBetweenHitsMS": 300,
            "Damage": -100, "HeroDamageMultiplier": 50 }));
        v["globals"]["HEAL_STACK_PERCENT"] = json!({ "levels": [{ "NumberArray": 100 }, { "NumberArray": 50 }, { "NumberArray": 0 }] });
    });
    let mut b = battle(&data, mine(), json!({
        "army": { "heroes": [{ "name": "King" }], "spells": { "Heal": 2 } },
        "deploys": [{ "tick": 0, "troop": "Statue", "x": 10.0, "y": 10.0 }],
        "actions": [
            { "type": "deploy_hero", "tick": 0, "hero": "King", "x": 10.5, "y": 10.0 },
            { "type": "cast", "tick": 0, "spell": "Heal", "x": 10.0, "y": 10.0 },
            { "type": "cast", "tick": 5, "spell": "Heal", "x": 10.0, "y": 10.0 }
        ]
    }));
    step_to(&mut b, 1);
    let (statue, king) = (unit(&b, "Statue"), b.hero_unit("King").unwrap());
    b.troops[statue].hp = 10_000;
    b.troops[king].hp = 10_000;
    step_to(&mut b, 100);
    // Pulses: the first Heal at 25, 43, 61, the second at 30, 48, 66. Each second pulse falls in the 18-tick window
    // the first opened, so it heals 50%: 10000 + 3 x (10000 + 5000) = 55000.
    assert_eq!(b.troops[statue].hp, 55_000);
    // The King takes HeroDamageMultiplier 50% of each: 10000 + 3 x (5000 + 2500) = 32500.
    assert_eq!(b.troops[king].hp, 32_500);
}

#[test]
fn an_invisibility_spell_hides_units_from_defenses() {
    let data = data_plus(|v| {
        v["spells"]["Hide"] = entity(json!({ "HousingSpace": 1, "HitTimeMS": 400, "Radius": 400, "NumberOfHits": 2, "TimeBetweenHitsMS": 250,
            "InvisibilityTime": 600 }));
    });
    let mut b = battle(&data, tower(), json!({
        "army": { "spells": { "Hide": 1 } },
        "deploys": [{ "tick": 0, "troop": "Statue", "x": TOWER_TILE.0, "y": TOWER_TILE.1 }],
        "actions": [{ "type": "cast", "tick": 0, "spell": "Hide", "x": TOWER_TILE.0, "y": TOWER_TILE.1 }]
    }));
    step_to(&mut b, 77);
    // Pulses at 25 and 25 + 15 = 40, each hiding it InvisibilityTime 600 ms = 37 ticks: until 77.
    assert_eq!(status(&b, 0).invisible_until, 77);
    // Only the tower's tick-0 shot landed.
    assert_eq!(b.troops[0].hp, 100_000 - 7_250);
}

fn ring_walls() -> Vec<Value> {
    // A closed square of walls around tiles 17..=25, with a Town Hall in the middle.
    let mut v = vec![json!({ "defId": "town-hall", "x": 20, "y": 20 })];
    for k in 17..=25 {
        for (x, y) in [(k, 17), (k, 25), (17, k), (25, k)] {
            v.push(json!({ "defId": "wall", "x": x, "y": y }));
        }
    }
    v.sort_by_key(|o| (o["x"].as_i64(), o["y"].as_i64()));
    v.dedup();
    v
}

#[test]
fn a_jump_spell_lets_walkers_over_walls() {
    let data = data_plus(|v| {
        v["spells"]["Leap"] = entity(json!({ "HousingSpace": 1, "HitTimeMS": 400, "Radius": 350, "NumberOfHits": 200, "TimeBetweenHitsMS": 250,
            "JumpBoostMS": 400, "TargetInfoString": "TID_INFO_TARGET_TYPE_GROUND" }));
    });
    let raid = |jump: bool| {
        let mut actions = vec![json!({ "type": "deploy", "tick": 0, "troop": "Barbarian", "x": 21.5, "y": 13.0 })];
        if jump {
            actions.push(json!({ "type": "cast", "tick": 0, "spell": "Leap", "x": 21.5, "y": 16.0 }));
        }
        let b = battle(&data, json!(ring_walls()), json!({ "army": { "spells": { "Leap": 1 } }, "actions": actions }));
        let out = b.run();
        let walls = out.events.iter().filter(|e| matches!(e, Event::Destroyed { building, .. } if building == "Wall")).count();
        let hall = out.events.iter().any(|e| matches!(e, Event::Destroyed { building, .. } if building == "Town Hall"));
        (walls, hall)
    };
    // Without the spell the Barbarian has to break a wall first; with it, it crosses and takes the Town Hall.
    assert!(raid(false).0 >= 1);
    assert_eq!(raid(true), (0, true));
}

#[test]
fn ice_block_freezes_and_shields_its_units() {
    let data = data_plus(|v| {
        v["spells"]["Ice"] = entity(json!({ "HousingSpace": 1, "HitTimeMS": 400, "Radius": 500, "NumberOfHits": 1, "TimeBetweenHitsMS": 100,
            "FreezeTimeMS": 1600, "GiveSpecialAbility": "IceShell", "GivenSpecialAbilityLevel": 1 }));
        ability(v, "IceShell", json!({ "ActiveAfterTime": 1, "DeactivateAfterTime": 1600, "MaxActivations": 1, "ShieldProtectionPercent": 96 }));
    });
    let mut b = battle(&data, tower(), json!({
        "army": { "spells": { "Ice": 1 } },
        "deploys": [{ "tick": 0, "troop": "Statue", "x": TOWER_TILE.0, "y": TOWER_TILE.1 }],
        "actions": [{ "type": "cast", "tick": 0, "spell": "Ice", "x": TOWER_TILE.0, "y": TOWER_TILE.1 }]
    }));
    step_to(&mut b, 130);
    // The pulse at 25 freezes it for 100 ticks and gives IceShell, which starts the next tick (ActiveAfterTime 1 ms
    // is 0 ticks) and ends 100 ticks later.
    assert_eq!(status(&b, 0).frozen_until, 125);
    assert_eq!(ability_events(&b.events, "IceShell"), vec![(26, false), (126, true)]);
    // Shots at 0 (full), 31, 62, 93, 124 (96% shield: 7250 x 4 / 100 = 290 each).
    assert_eq!(b.troops[0].hp, 100_000 - 7_250 - 4 * 290);
}

#[test]
fn an_angry_spell_turns_units_toward_defenses_once() {
    let data = data_plus(|v| {
        v["spells"]["Fury"] = entity(json!({ "HousingSpace": 1, "HitTimeMS": 400, "Radius": 500, "NumberOfHits": 2, "TimeBetweenHitsMS": 100,
            "GiveSpecialAbility": "Furious", "GivenSpecialAbilityLevel": 1 }));
        ability(v, "Furious", json!({ "DeactivateAfterTime": 1600, "MaxActivations": 1, "PreferedTargetBuildingClass": "Defense",
            "ForceRetargetOnActivation": true }));
    });
    let objects = json!([{ "defId": "gold-mine", "x": 5, "y": 5 }, { "defId": "archer-tower", "x": 30, "y": 30 }]);
    let mut b = battle(&data, objects, json!({
        "army": { "spells": { "Fury": 1 } },
        "deploys": [{ "tick": 0, "troop": "Barbarian", "x": 9.5, "y": 9.5 }],
        "actions": [{ "type": "cast", "tick": 0, "spell": "Fury", "x": 9.5, "y": 9.5 }]
    }));
    step_to(&mut b, 25);
    assert_eq!(b.buildings[b.troops[0].target.unwrap()].spec.name, "Gold Mine");
    step_to(&mut b, 40);
    // Given at the pulse at 25 (it starts at once: no trigger column), for 100 ticks; the pulse at 31 gives no second.
    assert_eq!(status(&b, 0).prefer, Some(("Defense".to_string(), 125)));
    assert_eq!(starts(&b.events, "Furious"), vec![25]);
    assert_eq!(b.buildings[b.troops[0].target.unwrap()].spec.name, "Archer Tower");
}

/// A King whose equipment piece Pants brings ability Stone and heals 300 HP when the ability button is pressed.
fn pants(stone: Value) -> cocsim::data::GameData {
    data_plus(|v| {
        v["equipment"]["Pants"] = entity(json!({ "AllowedCharacters": "King;", "RequiredBlacksmithLevel": 1, "HealOnActivation": 300,
            "MainAbilities": "Stone", "MainAbilityLevels": "1" }));
        ability(v, "Stone", stone);
    })
}

#[test]
fn a_hero_ability_heals_shields_and_changes_its_stats_while_it_lasts() {
    let data = pants(json!({ "ActiveAfterPlayerInput": true, "MaxActivations": 1, "DeactivateAfterTime": 1600, "HealOnActivation": 200,
        "ShieldProtectionPercent": 70, "SpeedBoost": 300, "AttackSpeed": 500, "AttackRange": 300, "BoostAttackSpeedPercentage": 25 }));
    let mut b = battle(&data, tower(), json!({
        "army": { "heroes": [{ "name": "King", "equipment": ["Pants"] }] },
        "actions": [
            { "type": "deploy_hero", "tick": 0, "hero": "King", "x": TOWER_TILE.0, "y": TOWER_TILE.1 },
            { "type": "ability", "hero": "King", "tick": 5 }
        ]
    }));
    step_to(&mut b, 6);
    let king = b.hero_unit("King").unwrap();
    // 100000 - 7250 (tick-0 shot) + 20000 (Stone) + 30000 (Pants) is capped at the King's 100000.
    assert_eq!(b.troops[king].hp, 100_000);
    let st = status(&b, king);
    // AttackSpeed 500 ms = 31 ticks; AttackRange 300 = 3 tiles = 1536 units.
    assert_eq!((st.tag("ability.shield", 6), st.speed_boost.at(6), st.interval.at(6), st.range.at(6), st.attack_speed_pct.at(6)), (70, 300, 31, 1536, 25));
    // Shots at 31, 62 and 93 take 70% off: 7250 x 30 / 100 = 2175. Stone ends at 105; the shot at 124 is full.
    step_to(&mut b, 125);
    assert_eq!(b.troops[king].hp, 100_000 - 3 * 2_175 - 7_250);
    let st = status(&b, king);
    assert_eq!((st.tag("ability.shield", 125), st.speed_boost.at(125), st.interval.at(125), st.range.at(125)), (0, 0, 0, 0));
}

#[test]
fn an_invisibility_ability_hides_the_hero_until_it_ends() {
    let data = pants(json!({ "ActiveAfterPlayerInput": true, "MaxActivations": 1, "DeactivateAfterTime": 1600, "IsInvisible": true }));
    let mut b = battle(&data, tower(), json!({
        "army": { "heroes": [{ "name": "King", "equipment": ["Pants"] }] },
        "actions": [
            { "type": "deploy_hero", "tick": 0, "hero": "King", "x": TOWER_TILE.0, "y": TOWER_TILE.1 },
            { "type": "ability", "hero": "King", "tick": 5 }
        ]
    }));
    step_to(&mut b, 100);
    let king = b.hero_unit("King").unwrap();
    // Invisible from the press at 5 to the ability's end at 105; the tick-0 shot was healed back by Pants.
    assert_eq!(status(&b, king).invisible_until, 105);
    assert_eq!(b.troops[king].hp, 100_000);
}

#[test]
fn regeneration_heals_every_interval() {
    let data = data_plus(|v| {
        ability(v, "Mend", json!({ "MaxActivations": 1, "Regeneration": 10, "RegenerationTimeBetweenHitsMS": 1000 }));
        v["troops"]["Medic"] = entity(json!({ "Hitpoints": 1000, "AttackSpeed": 1000, "Speed": 0, "HousingSpace": 1,
            "SpecialAbilities": "Mend", "SpecialAbilitiesLevel": "1" }));
    });
    let mut b = battle(&data, mine(), json!({ "deploys": [{ "tick": 0, "troop": "Medic", "x": 5.0, "y": 5.0 }] }));
    step_to(&mut b, 1);
    b.troops[0].hp = 50_000;
    step_to(&mut b, 200);
    // Mend starts at deploy (tick 0); 10 HP every 62 ticks: at 62, 124 and 186.
    assert_eq!(b.troops[0].hp, 53_000);
}

#[test]
fn health_increases_take_the_strongest_and_add_the_gain() {
    let data = data_plus(|v| {
        ability(v, "TierLow", json!({ "MaxActivations": 1, "PercentHealthIncrease": 10, "BoostDamagePercentage": 10 }));
        ability(v, "TierHigh", json!({ "MaxActivations": 1, "PercentHealthIncrease": 30, "BoostDamagePercentage": 30 }));
        v["troops"]["Crowned"] = entity(json!({ "Hitpoints": 1000, "AttackSpeed": 1000, "Speed": 0, "HousingSpace": 1,
            "SpecialAbilities": "TierLow;TierHigh", "SpecialAbilitiesLevel": "1;1" }));
    });
    let mut b = battle(&data, mine(), json!({ "deploys": [{ "tick": 0, "troop": "Crowned", "x": 5.0, "y": 5.0 }] }));
    step_to(&mut b, 1);
    // TierLow: 100000 -> 110000 (+10000); TierHigh: the maximum goes to 130000, so +20000 more.
    assert_eq!(b.troops[0].hp, 130_000);
    assert_eq!((status(&b, 0).health_pct.at(1), status(&b, 0).ability_damage_pct.at(1)), (30, 30));
}

#[test]
fn a_health_override_caps_health_and_self_destruct_ends_the_unit() {
    let data = data_plus(|v| {
        ability(v, "Fade", json!({ "MaxActivations": 1, "DeactivateAfterTime": 1600, "HealthOverride": 500, "SelfDestruct": true }));
        v["troops"]["Clone"] = entity(json!({ "Hitpoints": 1000, "AttackSpeed": 1000, "Speed": 0, "HousingSpace": 1,
            "SpecialAbilities": "Fade", "SpecialAbilitiesLevel": "1" }));
    });
    let mut b = battle(&data, mine(), json!({ "deploys": [{ "tick": 0, "troop": "Clone", "x": 5.0, "y": 5.0 }] }));
    step_to(&mut b, 1);
    assert_eq!(b.troops[0].hp, 50_000);
    let out = b.run();
    // Fade lasts 100 ticks from tick 0.
    assert_eq!(died(&out.events, "Clone"), vec![100]);
}

#[test]
fn alone_rage_holds_only_while_nobody_is_near() {
    let data = data_plus(|v| {
        ability(v, "AloneRage", json!({ "ActiveWhileAlive": true, "ActiveWhileAloneRadius": 300, "DeactivateWhileNotAloneRadius": 300,
            "MaxActivations": 9999, "BoostDamagePercentage": 100, "BoostAttackSpeedPercentage": 50, "TrapShieldProtectionPercent": 20 }));
        v["troops"]["Loner"] = entity(json!({ "Hitpoints": 1000, "AttackSpeed": 1000, "Speed": 0, "HousingSpace": 1,
            "SpecialAbilities": "AloneRage", "SpecialAbilitiesLevel": "1" }));
    });
    let mut b = battle(&data, mine(), json!({ "deploys": [
        { "tick": 0, "troop": "Loner", "x": 5.0, "y": 5.0 }, { "tick": 10, "troop": "Statue", "x": 5.5, "y": 5.0 }] }));
    step_to(&mut b, 5);
    let st = status(&b, 0);
    assert_eq!((st.ability_damage_pct.at(5), st.attack_speed_pct.at(5), st.trap_shield_pct.at(5)), (100, 50, 20));
    step_to(&mut b, 11);
    // A Statue half a tile away at tick 10 ends it.
    assert_eq!(ability_events(&b.events, "AloneRage"), vec![(0, false), (10, true)]);
    let st = status(&b, 0);
    assert_eq!((st.ability_damage_pct, st.attack_speed_pct, st.trap_shield_pct), (Timed::NONE, Timed::NONE, Timed::NONE));
}

#[test]
fn a_life_aura_raises_the_health_of_units_around_its_owner() {
    let data = data_plus(|v| {
        v["referenced"]["spells"]["Life Aura"] = entity(json!({ "Radius": 500, "NumberOfHits": 3, "TimeBetweenHitsMS": 300, "HitTimeMS": 300,
            "ExtraHealthPermil": 500, "ExtraHealthMax": 200, "DoesNotAffectOwner": true }));
        v["equipment"]["Life"] = entity(json!({ "AllowedCharacters": "Warden;", "RequiredBlacksmithLevel": 1, "MainAbilities": "Life Aura", "MainAbilityLevels": "1" }));
    });
    let mut b = battle(&data, mine(), json!({
        "army": { "heroes": [{ "name": "Warden", "equipment": ["Life"] }] },
        "deploys": [{ "tick": 0, "troop": "Statue", "x": 10.0, "y": 10.0 }],
        "actions": [{ "type": "deploy_hero", "tick": 0, "hero": "Warden", "x": 10.0, "y": 10.0 }]
    }));
    step_to(&mut b, 19);
    let (statue, warden) = (unit(&b, "Statue"), b.hero_unit("Warden").unwrap());
    // First pulse at 18: 50% of 100000 is 50000, capped at ExtraHealthMax 200 HP = 20000, added to its health.
    assert_eq!(b.troops[statue].hp, 120_000);
    assert_eq!(status(&b, statue).extra_hp, Timed::new(20_000, 18 + 19));
    // DoesNotAffectOwner: the Warden gets none.
    assert_eq!(status(&b, warden).extra_hp, Timed::NONE);
    // Three pulses (18, 36, 54); the last holds to 73, when the Statue's health falls back to its maximum.
    step_to(&mut b, 73);
    assert_eq!(b.troops[statue].hp, 120_000);
    step_to(&mut b, 74);
    assert_eq!(b.troops[statue].hp, 100_000);
}

/// Ticks at which building 0 lost health, up to tick `until`.
fn hits_on_first_building(b: &mut Battle, until: i64) -> Vec<i64> {
    let (mut hits, mut last) = (Vec::new(), b.buildings[0].hp);
    while b.tick < until {
        let now = b.tick;
        b.step();
        if b.buildings[0].hp != last {
            last = b.buildings[0].hp;
            hits.push(now);
        }
    }
    hits
}

#[test]
fn a_jump_or_a_longer_reach_does_not_restart_an_attack_in_progress() {
    // Both units start in reach of the gold mine (solid from x = 20 tiles = 10240 units): in range at tick 0, first hit
    // a full interval (1000 ms = 62 ticks) later, then every 62 ticks: 62, 124, ..., 372.
    let steady = vec![62, 124, 186, 248, 310, 372];
    // A Barbarian at x = 19.7 tiles (10086 units, 154 from the mine, reach 40 = 204). A Jump cast at 100 pulses at
    // 125, 140, 155 and 170 and lets it cross walls until 170 + 25 = 195; it keeps hitting on time.
    let jump = data_plus(|v| {
        v["spells"]["Leap"] = entity(json!({ "HousingSpace": 1, "HitTimeMS": 400, "Radius": 350, "NumberOfHits": 4, "TimeBetweenHitsMS": 250,
            "JumpBoostMS": 400, "TargetInfoString": "TID_INFO_TARGET_TYPE_GROUND" }));
    });
    let mut b = battle(&jump, mine(), json!({
        "army": { "spells": { "Leap": 1 } },
        "actions": [
            { "type": "deploy", "tick": 0, "troop": "Barbarian", "x": 19.7, "y": 21.0 },
            { "type": "cast", "tick": 100, "spell": "Leap", "x": 19.7, "y": 21.0 }
        ]
    }));
    assert_eq!(hits_on_first_building(&mut b, 400), steady);
    assert_eq!(status(&b, 0).jumper_until, 195);
    // The King at x = 19.5 (256 units off, reach 100 = 512): Stone's AttackRange 300 from the press at 100 to its end
    // at 200 changes its reach twice, never its attack rhythm.
    let data = pants(json!({ "ActiveAfterPlayerInput": true, "MaxActivations": 1, "DeactivateAfterTime": 1600, "AttackRange": 300 }));
    let mut b = battle(&data, mine(), json!({
        "army": { "heroes": [{ "name": "King", "equipment": ["Pants"] }] },
        "actions": [
            { "type": "deploy_hero", "tick": 0, "hero": "King", "x": 19.5, "y": 21.0 },
            { "type": "ability", "hero": "King", "tick": 100 }
        ]
    }));
    assert_eq!(hits_on_first_building(&mut b, 400), steady);
    assert_eq!(ability_events(&b.events, "Stone"), vec![(100, false), (200, true)]);
}

#[test]
fn spells_immune_to_totems_leave_totems_alone() {
    let data = data_plus(|v| {
        v["spells"]["Rage"]["levels"][0]["ImmunityTotems"] = json!(true);
        v["troops"]["Idol"] = entity(json!({ "Hitpoints": 1000, "AttackSpeed": 1000, "Speed": 0, "HousingSpace": 1, "IsTotem": true }));
    });
    let mut b = battle(&data, mine(), json!({
        "army": { "spells": { "Rage": 1 } },
        "deploys": [{ "tick": 0, "troop": "Statue", "x": 10.0, "y": 10.0 }, { "tick": 0, "troop": "Idol", "x": 10.5, "y": 10.0 }],
        "actions": [{ "type": "cast", "tick": 0, "spell": "Rage", "x": 10.0, "y": 10.0 }]
    }));
    step_to(&mut b, 26);
    // The pulse at 25 boosts the Statue (150, held 19 ticks); the Idol carries IsTotem and the Rage ImmunityTotems.
    assert_eq!(status(&b, unit(&b, "Statue")).spell_damage_pct, Timed::new(150, 44));
    assert!(b.troops[unit(&b, "Idol")].status().is_none_or(|s| s.spell_damage_pct == Timed::NONE));
}
