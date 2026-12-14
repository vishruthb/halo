//! spells_heroes_levels track on synthetic rows: a spell's deploy time before its first pulse, Clone weighing healers
//! at their full housing, spells that reach units deployed into them, the spell globals that are only warned about,
//! Recall taking heroes and pets (and what goes back with a hero), abilities that run on while recalled, a summon that
//! bombs as it flies and spawns a unit with each bomb, a pet that routes as if walls were free, secondary-troop pets
//! refused, and levels per equipment piece, per pet and per layout object.

mod common;

use cocsim::army::{HeroLoadout, Loadout};
use cocsim::battle::{Battle, Event, UnitKind};
use cocsim::data::GameData;
use cocsim::layout::Layout;
use common::*;
use serde_json::{json, Value};
use std::collections::BTreeMap;

fn mine() -> Value {
    json!([{ "defId": "gold-mine", "x": 20, "y": 20 }])
}

fn global_flag(v: bool) -> Value {
    json!({ "levels": [{ "BooleanValue": v }] })
}

/// The fixture plus the rows these tests use. Every number is made up.
fn rows() -> GameData {
    rows_with(|_| {})
}

fn rows_with(patch: impl FnOnce(&mut Value)) -> GameData {
    data_with(|v| {
        // Room for ten 14-housing healers.
        v["army"]["camp_housing"] = json!(200);
        let g = &mut v["globals"];
        g["CLONE_HEALER_WEIGHT_PERCENT"] = json!({ "levels": [{ "NumberValue": 40 }] });
        g["APPLY_ACTIVE_SPELLS_FOR_DEPLOYED_TROOPS"] = global_flag(true);
        g["USE_POISON_AVOIDANCE"] = global_flag(true);
        g["USE_WALL_WEIGHTS_FOR_JUMP_SPELL"] = global_flag(true);
        let spells = &mut v["spells"];
        // Rage and Lightning as a player casts them: DeployTimeMS 800 (50 ticks), then HitTimeMS.
        spells["Slow Rage"] = entity(json!({ "HousingSpace": 1, "DeployTimeMS": 800, "ChargingTimeMS": 300, "HitTimeMS": 400,
            "Radius": 500, "NumberOfHits": 10, "TimeBetweenHitsMS": 300, "DamageBoostPercent": 150, "SpeedBoost": 20 }));
        spells["Slow Bolt"] = entity(json!({ "HousingSpace": 1, "DeployTimeMS": 800, "HitTimeMS": 100, "Damage": 1000, "Radius": 200,
            "NumberOfHits": 1, "TimeBetweenHitsMS": 100 }));
        spells["Clone"] = entity(json!({ "HousingSpace": 1, "HitTimeMS": 0, "Radius": 500, "NumberOfHits": 1, "TimeBetweenHitsMS": 160,
            "DuplicateHousing": 48, "DuplicateLifetime": 1600 }));
        spells["Poison"] = entity(json!({ "HousingSpace": 1, "HitTimeMS": 0, "Radius": 300, "NumberOfHits": 5, "TimeBetweenHitsMS": 160,
            "PoisonDPS": 50 }));
        spells["Jump"] = entity(json!({ "HousingSpace": 1, "HitTimeMS": 0, "Radius": 300, "NumberOfHits": 5, "TimeBetweenHitsMS": 160,
            "JumpBoostMS": 1600 }));
        spells["Hero Recall"] = entity(json!({ "HousingSpace": 1, "HitTimeMS": 0, "Radius": 500, "NumberOfHits": 1, "TimeBetweenHitsMS": 100,
            "RecallHousing": 50 }));
        spells["Pet Recall"] = entity(json!({ "HousingSpace": 1, "HitTimeMS": 0, "Radius": 500, "NumberOfHits": 1, "TimeBetweenHitsMS": 100,
            "RecallHousing": 20 }));
        spells["Wrap"] = entity(json!({ "HousingSpace": 1, "HitTimeMS": 0, "Radius": 500, "NumberOfHits": 1, "TimeBetweenHitsMS": 100,
            "GiveSpecialAbility": "Shell", "GivenSpecialAbilityLevel": 1 }));
        let troops = &mut v["troops"];
        troops["Healer"] = entity(json!({ "Hitpoints": 500, "DPS": -50, "AttackSpeed": 1000, "AttackRange": 300, "Speed": 0, "HousingSpace": 14 }));
        let pets = &mut v["pets"];
        pets["Pal"] = entity(json!({ "LaboratoryLevel": 1, "Hitpoints": 500, "DPS": 40, "AttackSpeed": 1000, "AttackRange": 100, "Speed": 250,
            "HousingSpace": 20, "RecallWithMaster": true }));
        pets["Yak"]["levels"][0]["HousingSpace"] = json!(20);
        pets["Egg"] = entity(json!({ "LaboratoryLevel": 1, "Hitpoints": 500, "Speed": 0, "HousingSpace": 20, "IsSecondaryTroop": true }));
        pets["Bull"] = entity(json!({ "LaboratoryLevel": 1, "Hitpoints": 1500, "DPS": 60, "AttackSpeed": 1000, "AttackRange": 100, "Speed": 200,
            "HousingSpace": 20, "LeashLength": 1600, "WallMovementCost": 64 }));
        pets["Hawk"] = leveled(vec![
            json!({ "LaboratoryLevel": 1, "Hitpoints": 500, "DPS": 40, "AttackSpeed": 1000, "AttackRange": 100, "Speed": 250, "HousingSpace": 20 }),
            json!({ "LaboratoryLevel": 2, "Hitpoints": 800 })]);
        v["heroes"]["Anchor"] = entity(json!({ "RequiredHeroTavernLevel": 1, "Hitpoints": 1000, "DPS": 10, "AttackSpeed": 1000,
            "AttackRange": 100, "Speed": 0, "HousingSpace": 25, "ItemSlotCount": 2 }));
        v["equipment"]["Doll"] = entity(json!({ "AllowedCharacters": "Anchor;", "RequiredBlacksmithLevel": 1,
            "MainAbilities": "DollSummon", "MainAbilityLevels": "1" }));
        let sa = &mut v["referenced"]["special_abilities"];
        sa["DollSummon"] = entity(json!({ "ActiveAfterPlayerInput": true, "MaxActivations": 1, "DeactivateAfterTime": 1,
            "SpawnedTroop": "Bomb Balloon", "TroopCount": 1 }));
        sa["Shell"] = entity(json!({ "ActiveAfterTime": 1, "DeactivateAfterTime": 1600, "MaxActivations": 1, "NotPausedWhileRecalled": true,
            "ShieldProtectionPercent": 50 }));
        let ch = &mut v["referenced"]["characters"];
        // Flies fast enough to be over its target within a few ticks; 100 DPS at 1600 ms is 160 a bomb, every 100 ticks,
        // the first one 1600 - 800 ms (50 ticks) after it comes.
        ch["Bomb Balloon"] = entity(json!({ "Hitpoints": 1000, "DPS": 100, "AttackSpeed": 1600, "CoolDownOverride": 800, "AttackRange": 0,
            "Speed": 51200, "HousingSpace": 5, "IsFlying": true, "DamageRadius": 100, "SelfAsAoeCenter": true, "CanAttackWhileMoving": true,
            "GroundTargets": true, "Projectile": "Bomb Shell" }));
        ch["Pup"] = entity(json!({ "Hitpoints": 100, "DPS": 0, "AttackSpeed": 1000, "AttackRange": 100, "Speed": 0, "HousingSpace": 1,
            "IsFlying": true }));
        v["referenced"]["projectiles"]["Bomb Shell"] = entity(json!({ "Speed": 300, "HitSpell": "Drop Pup", "HitSpellLevel": 1 }));
        v["referenced"]["spells"]["Drop Pup"] = entity(json!({ "HitTimeMS": 0, "Radius": 0, "NumberOfHits": 1, "TimeBetweenHitsMS": 100,
            "SummonTroop": "Pup", "UnitsToSpawn": 1 }));
        v["buildings"]["Archer Tower"] = leveled(vec![
            json!({ "BuildingClass": "Defense", "Width": 3, "BuildingW": 2, "Hitpoints": 1800, "DPS": 145, "AttackSpeed": 500,
                "AttackRange": 1000, "GroundTargets": true, "AirTargets": true }),
            json!({ "Hitpoints": 2000, "DPS": 160 })]);
        patch(v);
    })
}

fn ticks(b: &Battle, troop: &str) -> Vec<i64> {
    deployed(&b.events, troop).into_iter().map(|d| d.0).collect()
}

fn destroyed(events: &[Event]) -> Vec<i64> {
    events.iter().filter_map(|e| match e {
        Event::Destroyed { tick, .. } => Some(*tick),
        _ => None,
    }).collect()
}

// ---- SPL-3: DeployTimeMS before HitTimeMS ----

#[test]
fn a_spell_pulses_its_deploy_time_then_its_hit_time_after_the_cast() {
    let data = rows();
    let mut b = battle(&data, json!([{ "defId": "town-hall", "x": 20, "y": 20 }]), json!({
        "army": { "spells": { "Slow Rage": 1, "Slow Bolt": 1 } },
        "actions": [
            { "type": "cast", "tick": 10, "spell": "Slow Rage", "x": 5.0, "y": 5.0 },
            { "type": "cast", "tick": 10, "spell": "Slow Bolt", "x": 21.5, "y": 21.5 }
        ]
    }));
    step_to(&mut b, 11);
    // Rage: 800 ms (50 ticks) of deploy time, then HitTimeMS 400 (25 ticks): first pulse at 10 + 50 + 25 = 85. The
    // 300 ms of ChargingTimeMS run inside those, not after (that would be 103); HitTimeMS alone would be 35.
    let rage = b.spells_on_field().into_iter().find(|s| s.name == "Slow Rage").unwrap();
    assert_eq!(rage.next, 85);
    // The bolt (1000 damage on the 1000 HP Town Hall): 10 + 50 + 100 ms (6 ticks) = 66, not 16.
    step_to(&mut b, 200);
    assert_eq!(destroyed(&b.events), vec![66]);
}

// ---- SPL-6: Clone weighs healers ----

#[test]
fn clone_counts_a_healer_at_its_full_housing() {
    let data = rows();
    let mut b = battle(&data, mine(), json!({
        "army": { "troops": { "Healer": 10 }, "spells": { "Clone": 1 } },
        "actions": [
            { "type": "deploy", "tick": 0, "troop": "Healer", "x": 5.0, "y": 5.0, "count": 10 },
            { "type": "cast", "tick": 1, "spell": "Clone", "x": 5.0, "y": 5.0 }
        ]
    }));
    step_to(&mut b, 5);
    // 48 housing at the healers' full 14: 3 (42) fit, a fourth (56) does not. CLONE_HEALER_WEIGHT_PERCENT is a Clone
    // copy's HealerWeight instead (rules::CLONE_HEALER_WEIGHT_IS_PATIENT_WEIGHT); read as Clone's weighing of healers,
    // each would weigh 14 x 40% = 5.6 and 8 (44.8) would fit.
    assert_eq!(ticks(&b, "Healer").iter().filter(|&&t| t == 1).count(), 3);
    assert!(!b.warnings.iter().any(|w| w.contains("CLONE_HEALER_WEIGHT_PERCENT")));
}

// ---- SPL-8: spells reach units deployed into them; globals warned about ----

fn rage_then_barbarian(data: &GameData) -> Battle {
    let mut b = battle(data, mine(), json!({
        "army": { "troops": { "Barbarian": 1 }, "spells": { "Rage": 1 } },
        "actions": [
            { "type": "cast", "tick": 0, "spell": "Rage", "x": 5.0, "y": 5.0 },
            { "type": "deploy", "tick": 30, "troop": "Barbarian", "x": 5.0, "y": 5.0 }
        ]
    }));
    step_to(&mut b, 31);
    b
}

#[test]
fn a_unit_deployed_into_an_active_spell_gets_a_pulse_at_once() {
    // The fixture Rage: first pulse at HitTimeMS 400 (tick 25), then every 300 ms (18 ticks): 43, 61, ...
    let b = rage_then_barbarian(&rows());
    // Put down at 30 inside it, after its first pulse: raged (DamageBoostPercent 150) on the tick it comes.
    let st = b.troops[0].status().expect("the Barbarian has a status");
    assert_eq!(st.spell_damage_pct.value, 150);
    // Without the global it waits for the pulse at 43.
    let off = rows_with(|v| v["globals"]["APPLY_ACTIVE_SPELLS_FOR_DEPLOYED_TROOPS"] = global_flag(false));
    let b = rage_then_barbarian(&off);
    assert!(b.troops[0].status().is_none_or(|s| s.spell_damage_pct.value == 0));
}

#[test]
fn poison_and_jump_globals_are_warned_about_when_such_a_spell_is_cast() {
    let data = rows();
    let mut b = battle(&data, mine(), json!({
        "army": { "spells": { "Poison": 1, "Jump": 1 } },
        "actions": [
            { "type": "cast", "tick": 1, "spell": "Poison", "x": 5.0, "y": 5.0 },
            { "type": "cast", "tick": 2, "spell": "Jump", "x": 5.0, "y": 5.0 }
        ]
    }));
    step_to(&mut b, 3);
    assert!(b.warnings.contains(&"not simulated: global USE_POISON_AVOIDANCE (units walk into a poison cloud as if it were not there)".to_string()));
    assert!(b.warnings.contains(&"not simulated: global USE_WALL_WEIGHTS_FOR_JUMP_SPELL (a jumping unit routes as if walls were open ground)".to_string()));
}

#[test]
fn a_super_troop_given_no_level_is_warned_about_its_level() {
    // The fixture's Super Archer: EnabledBySuperLicence, one level.
    let data = rows();
    let warning = "not simulated: super troop level from its original troop's (MinOriginalLevel): Super Archer fights at level 1";
    let run = |deploy: Value| {
        let mut b = battle(&data, mine(), json!({ "army": { "troops": { "Super Archer": 1 } }, "actions": [deploy] }));
        step_to(&mut b, 2);
        b.warnings.iter().any(|w| w == warning)
    };
    assert!(run(json!({ "type": "deploy", "tick": 1, "troop": "Super Archer", "x": 5.0, "y": 5.0 })));
    // A level given is taken as the super troop's own.
    assert!(!run(json!({ "type": "deploy", "tick": 1, "troop": "Super Archer", "x": 5.0, "y": 5.0, "level": 1 })));
}

// ---- SPL-1: Recall takes heroes and pets ----

#[test]
fn recall_takes_a_hero_with_the_pet_that_follows_it_and_puts_them_down_together() {
    let data = rows();
    let mut b = battle(&data, mine(), json!({
        "army": { "troops": { "Barbarian": 2 }, "heroes": [{ "name": "King", "equipment": ["Vial"], "pet": "Pal" }], "spells": { "Hero Recall": 1 } },
        "actions": [
            { "type": "deploy", "tick": 0, "troop": "Barbarian", "x": 5.0, "y": 5.0, "count": 2 },
            { "type": "deploy_hero", "tick": 0, "hero": "King", "x": 5.0, "y": 5.0 },
            { "type": "ability", "hero": "King", "tick": 2 },
            { "type": "cast", "tick": 5, "spell": "Hero Recall", "x": 5.0, "y": 5.0 },
            { "type": "deploy_recalled", "tick": 20, "x": 6.0, "y": 6.0, "troop": "King" },
            { "type": "deploy_recalled", "tick": 30, "x": 6.0, "y": 6.0 }
        ]
    }));
    // Barbarians 0 and 1, the King 2, Pal 3 (no SpawnDelay).
    step_to(&mut b, 6);
    // 50 housing: two Barbarians (1 each) and the King (25) fit; Pal (RecallWithMaster) goes with the King, using none.
    assert_eq!(b.troops.iter().map(|t| t.alive).collect::<Vec<_>>(), [false, false, false, false]);
    // The King at level 2 (Hero Hall 12) has 1000 HP, plus the Vial's 200 at level 2 (Blacksmith 10): 1200.
    assert_eq!(b.recalled(), vec![("Barbarian".to_string(), 31_000), ("Barbarian".to_string(), 31_000), ("King".to_string(), 120_000)]);
    // KingRage (pressed at 2, 5000 ms) was running: it ends at the recall, with a warning.
    assert_eq!(ability_events(&b.events, "KingRage"), vec![(2, false), (5, true)]);
    assert!(b.warnings.contains(&"not simulated: ability KingRage paused while recalled (it ends at the recall)".to_string()));
    step_to(&mut b, 21);
    // The King comes down by name at 20 as unit 4 and Pal with it as unit 5, its pet again.
    assert_eq!(ticks(&b, "King"), vec![0, 20]);
    assert_eq!(ticks(&b, "Pal"), vec![0, 20]);
    assert_eq!(b.heroes()[0].unit, Some(4));
    assert_eq!(b.heroes()[0].pet_unit, Some(5));
    assert!(matches!(b.troops[5].kind(), Some(UnitKind::Pet { master: 4 })));
    assert_eq!(b.troops[4].hp, 120_000);
    assert_eq!(b.recalled().len(), 2);
    step_to(&mut b, 31);
    assert_eq!(ticks(&b, "Barbarian"), vec![0, 0, 30, 30]);
    assert!(b.recalled().is_empty());
    assert!(died(&b.events, "King").is_empty());
}

#[test]
fn recall_takes_a_pet_without_recall_with_master_on_its_own() {
    let data = rows();
    let mut b = battle(&data, mine(), json!({
        "army": { "heroes": [{ "name": "King", "pet": "Yak" }], "spells": { "Pet Recall": 1 } },
        "actions": [
            { "type": "deploy_hero", "tick": 0, "hero": "King", "x": 5.0, "y": 5.0 },
            { "type": "cast", "tick": 1, "spell": "Pet Recall", "x": 5.0, "y": 5.0 },
            { "type": "deploy_recalled", "tick": 10, "x": 6.0, "y": 6.0 }
        ]
    }));
    step_to(&mut b, 2);
    // 20 housing: the King (25) does not fit, the Yak (20) does.
    assert_eq!((b.troops[0].alive, b.troops[1].alive), (true, false));
    assert_eq!(b.recalled(), vec![("Yak".to_string(), 150_000)]);
    step_to(&mut b, 11);
    // It comes back as unit 2, still the King's pet.
    assert!(matches!(b.troops[2].kind(), Some(UnitKind::Pet { master: 0 })));
    assert_eq!(b.heroes()[0].pet_unit, Some(2));
}

#[test]
fn an_ability_not_paused_while_recalled_runs_on_its_own_clock() {
    let data = rows();
    let mut b = battle(&data, mine(), json!({
        "army": { "troops": { "Barbarian": 1 }, "spells": { "Wrap": 1, "Pet Recall": 1 } },
        "actions": [
            { "type": "deploy", "tick": 0, "troop": "Barbarian", "x": 5.0, "y": 5.0 },
            { "type": "cast", "tick": 1, "spell": "Wrap", "x": 5.0, "y": 5.0 },
            { "type": "cast", "tick": 10, "spell": "Pet Recall", "x": 5.0, "y": 5.0 },
            { "type": "deploy_recalled", "tick": 50, "x": 6.0, "y": 6.0 }
        ]
    }));
    step_to(&mut b, 200);
    // Given at the pulse at 1, Shell starts at 2 (ActiveAfterTime 1 ms) for 1600 ms (100 ticks): due to end at 102.
    // Recalled at 10, it keeps running; put down at 50, the new unit has it until 102.
    assert_eq!(ability_events(&b.events, "Shell"), vec![(2, false), (50, true), (50, false), (102, true)]);
    assert!(!b.warnings.iter().any(|w| w.contains("paused while recalled")));
}

// ---- HERO-1: a summon that bombs as it flies ----

#[test]
fn a_moving_summon_bombs_on_its_own_clock_and_each_bomb_brings_a_pup() {
    let data = rows();
    let mut b = battle(&data, json!([{ "defId": "town-hall", "x": 20, "y": 20 }]), json!({
        "army": { "heroes": [{ "name": "Anchor", "equipment": ["Doll"] }] },
        "actions": [
            { "type": "deploy_hero", "tick": 0, "hero": "Anchor", "x": 5.0, "y": 5.0 },
            { "type": "ability", "hero": "Anchor", "tick": 5 }
        ]
    }));
    step_to(&mut b, 1000);
    assert_eq!(ticks(&b, "Bomb Balloon"), vec![5]);
    // First bomb 50 ticks after it comes (it is over the Town Hall by then), then one every 100 ticks, 160 each: the
    // 1000 HP Town Hall falls to the seventh (6 x 160 = 960) at 5 + 50 + 600 = 655. Each bomb's HitSpell brings a
    // Pup where it falls; the balloon itself never makes the troop attack.
    assert_eq!(ticks(&b, "Pup"), vec![55, 155, 255, 355, 455, 555, 655]);
    assert_eq!(destroyed(&b.events), vec![655]);
    assert!(!b.warnings.iter().any(|w| w.contains("IsPlaceholder")));
}

// ---- HERO-7: a pet with WallMovementCost breaks into a wall line on its route (rules::PET_WALL_MOVEMENT_COST_REPLACES_WALL_COST) ----

#[test]
fn a_wall_movement_cost_pet_routes_through_the_wall_line() {
    let data = rows();
    let mut objects = vec![json!({ "defId": "gold-mine", "x": 20, "y": 10 })];
    objects.extend((8..=15).map(|y| json!({ "defId": "wall", "x": 14, "y": y })));
    let mut b = battle(&data, Value::Array(objects), json!({
        "army": { "heroes": [{ "name": "Anchor", "pet": "Bull" }] },
        "actions": [{ "type": "deploy_hero", "tick": 0, "hero": "Anchor", "x": 5.0, "y": 11.5 }]
    }));
    step_to(&mut b, 2);
    // Bull (LeashLength 1600: the mine is within 16 tiles plus its reach of the Anchor, who stands still) goes for the
    // Gold Mine (centre 21.5, 11.5) along the straight line y = 11.5, a wall costing it 0.64 tiles against a detour of
    // about 2: the route stops at the wall it crosses, x 14, y 11, which it breaks first. With the usual
    // wall cost it walks round the 8-wall line (y 8..15) instead.
    let pet = b.heroes()[0].pet_unit.unwrap();
    let wall = b.troops[pet].wall.expect("a wall on its route");
    let k = &b.buildings[wall];
    assert_eq!((k.spec.name.as_str(), k.center.x / 512, k.center.y / 512), ("Wall", 14, 11));
    assert!(!b.warnings.iter().any(|w| w.contains("WallMovementCost")));
}

// ---- HERO-4: secondary-troop pets are not chosen ----

#[test]
fn loadout_check_refuses_a_secondary_troop_pet() {
    let data = rows();
    let army = Loadout { heroes: vec![HeroLoadout { name: "King".into(), pet: Some("Egg".into()), ..HeroLoadout::default() }], ..Loadout::default() };
    let (legal, problems) = army.check(&data);
    assert_eq!(problems, vec!["hero King: pet Egg is a secondary troop (IsSecondaryTroop), not a pet to choose"]);
    assert_eq!(legal.heroes[0].pet, None);
}

// ---- HERO-6: levels per equipment piece, pet and layout object ----

#[test]
fn equipment_and_pet_levels_are_taken_from_the_loadout_within_their_caps() {
    let data = rows();
    let hero = |levels: &[(&str, usize)], pet_level: Option<usize>| HeroLoadout {
        name: "King".into(),
        equipment: vec!["Vial".into(), "Boots".into()],
        equipment_levels: levels.iter().map(|(n, l)| (n.to_string(), *l)).collect(),
        pet: Some("Hawk".into()),
        pet_level,
        ..HeroLoadout::default()
    };
    let army = Loadout { heroes: vec![hero(&[("Vial", 3), ("Puppet", 1)], Some(3))], ..Loadout::default() };
    let (legal, problems) = army.check(&data);
    // Vial level 3 needs Blacksmith 11 (cap 10); the Hawk's 2 levels are both within Pet House 10.
    assert_eq!(problems, vec![
        "hero King: equipment Vial level 3 is not in 1..=2 (Blacksmith cap), 2 used",
        "hero King: equipment_levels names Puppet, which it does not carry",
        "hero King: pet Hawk level 3 is not in 1..=2 (Pet House cap), 2 used",
    ]);
    assert_eq!((legal.heroes[0].equipment_levels.clone(), legal.heroes[0].pet_level), (BTreeMap::new(), None));
    // An old plan's hero (no levels) serializes as before.
    let plain = serde_json::to_value(HeroLoadout { name: "King".into(), ..HeroLoadout::default() }).unwrap();
    assert_eq!(plain, json!({ "name": "King", "equipment": [] }));

    let at = |levels: &[(&str, usize)], pet_level: Option<usize>| {
        let mut b = battle(&data, mine(), json!({
            "army": { "heroes": [serde_json::to_value(hero(levels, pet_level)).unwrap()] },
            "actions": [{ "type": "deploy_hero", "tick": 0, "hero": "King", "x": 5.0, "y": 5.0 }]
        }));
        step_to(&mut b, 1);
        let h = &b.heroes()[0];
        (h.spec.hp, h.pet.as_ref().map(|p| (p.level, p.spec.hp)))
    };
    // Default: Vial at level 2 (+200 HP on the King's 1000), Hawk at level 2 (800 HP).
    assert_eq!(at(&[], None), (120_000, Some((2, 80_000))));
    // Vial at level 1 (+100), Hawk at level 1 (500).
    assert_eq!(at(&[("Vial", 1)], Some(1)), (110_000, Some((1, 50_000))));
}

fn tower_hp(data: &GameData, layout: Value) -> (Vec<i64>, Vec<String>) {
    let layout: Layout = serde_json::from_value(layout).unwrap();
    let b = Battle::new(data, &layout).unwrap();
    (b.buildings.iter().map(|k| k.hp).collect(), b.warnings.clone())
}

#[test]
fn a_layout_object_is_built_at_its_level() {
    let data = rows();
    let towers = json!([{ "defId": "archer-tower", "x": 10, "y": 10 }, { "defId": "archer-tower", "x": 20, "y": 10, "level": 1 },
        { "defId": "archer-tower", "x": 30, "y": 10 }, { "defId": "archer-tower", "x": 10, "y": 20, "level": 7 }]);
    // No level: the highest (2: 2000 HP); `level` 1 on the placement: 1800; level 7 is not in the export: 2000 and a
    // warning.
    let (hp, warnings) = tower_hp(&data, json!({ "name": "t", "buildings": towers }));
    assert_eq!(hp, vec![200_000, 180_000, 200_000, 200_000]);
    assert_eq!(warnings, vec!["Archer Tower at (10, 20): level 7 is not in the export, its highest level used"]);
    // A levels map keyed "defId@x,y" (the real set's layouts) fills in placements without one; null is unknown.
    let (hp, _) = tower_hp(&data, json!({ "name": "t", "buildings": towers, "levels": { "archer-tower@10,10": 1, "archer-tower@30,10": null } }));
    assert_eq!(hp, vec![180_000, 180_000, 200_000, 200_000]);
}
