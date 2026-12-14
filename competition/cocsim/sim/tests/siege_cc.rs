//! Siege machines (siege track): synthetic rows whose numbers are made up, expectations worked out by hand.
//!
//! Units used throughout: TILE 512 position units, a tick is 16 ms (ms_to_ticks = ms / 16), Speed 750 is
//! 750 * 512 / 100 = 3840 units a second = 64 units a tick, hit points and damage are in hundredths (1 HP = 100),
//! one hit deals DPS x AttackSpeed / 10, AttackRange / DamageRadius r is r * 512 / 100 units, and a building at tile
//! (x, y) of size s has its centre at ((x + s/2) * 512, (y + s/2) * 512) and its solid base inset by (s - BuildingW) / 2.

mod common;
use cocsim::battle::{Battle, Event, UnitKind};
use cocsim::data::GameData;
use common::*;
use serde_json::{json, Value};

fn siege(extra: Value) -> Value {
    let mut row = json!({ "HousingSpace": 1, "ProductionBuilding": "Siege Workshop" });
    row.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    entity(row)
}

/// The fixture plus a siege machine of each kind, a defense that does not shoot (Post), a 2x2 Hut, two
/// projectiles and two spells for them.
fn sieges() -> GameData {
    sieges_with(|_| {})
}

fn sieges_with(patch: impl FnOnce(&mut Value)) -> GameData {
    data_with(|v| {
        v["buildings"]["Post"] = entity(json!({ "BuildingClass": "Defense", "Width": 2, "BuildingW": 2, "Hitpoints": 5000 }));
        v["buildings"]["Hut"] = entity(json!({ "BuildingClass": "Resource", "Width": 2, "BuildingW": 2, "Hitpoints": 5000 }));
        let t = &mut v["troops"];
        t["Blimp"] = siege(json!({ "IsFlying": true, "Hitpoints": 5000, "DPS": 100, "AttackSpeed": 1000, "CoolDownOverride": 500,
            "AttackRange": 100, "DamageRadius": 100, "AttackCount": 20, "CanAttackWhileMoving": true,
            "PreferredMovementTarget": "Town Hall", "DieDamage": 300, "DieDamageRadius": 300, "DieDamageDelay": 160, "Speed": 750 }));
        t["Slammer"] = siege(json!({ "IsFlying": true, "Hitpoints": 7000, "DPS": 400, "AttackSpeed": 2000, "CoolDownOverride": 500,
            "NewTargetAttackDelay": 1000, "AttackRange": 0, "DamageRadius": 100, "Damage2": 200, "Damage2Radius": 300,
            "Damage2Min": 100, "Damage2FalloffStart": 100, "Damage2FalloffEnd": 300, "DamageMultiplierPercent": 500,
            "DamageMultiplierTarget": "Wall", "PreferedTargetBuildingClass": "Defense", "Speed": 750 }));
        t["AirLauncher"] = siege(json!({ "IsFlying": true, "Hitpoints": 4000, "DPS": 4, "AttackSpeed": 2000, "CoolDownOverride": 1000,
            "AttackRange": 500, "AttackCount": 3, "PreferedTargetBuildingClass": "Any Building", "Projectile": "Barrel", "Speed": 750 }));
        t["Launcher"] = siege(json!({ "Hitpoints": 1000, "DPS": -1, "AttackSpeed": 2000, "AttackRange": 8000, "AttackCount": 2,
            "SpawnIdle": 800, "LoseHpPerTick": 100, "LoseHpInterval": 1000, "Projectile": "Barrel", "Speed": 0 }));
        t["Barracks"] = leveled(vec![
            json!({ "HousingSpace": 1, "ProductionBuilding": "Siege Workshop", "Hitpoints": 1000, "AttackSpeed": 160, "SpawnIdle": 320,
                "BunkerDegenerationTime": 1600, "BunkerTroops": "Giant", "BunkerTroopCount1": 1, "BunkerTroopCount2": 20, "Speed": 0 }),
            json!({ "BunkerTroops": "Barbarian" }),
            json!({})]);
        t["Buster"] = siege(json!({ "Hitpoints": 5000, "DPS": 100, "AttackSpeed": 1000, "AttackRange": 100,
            "PreferedTargetBuildingClass": "Wall", "PreferedTargetDamageMod": 10, "PreferredTargetNoTargeting": true,
            "PreferredMovementTarget": "Town Hall", "WallMovementCost": 16, "Speed": 750 }));
        t["Drill"] = siege(json!({ "IsUnderground": true, "Hitpoints": 5000, "DPS": 100, "AttackSpeed": 1000, "AttackRange": 100,
            "PreferedTargetBuildingClass": "Defense", "SpawnIdle": 160, "Speed": 750,
            "SpecialAbilities": "Surface", "SpecialAbilitiesLevel": "1" }));
        t["Flinger"] = siege(json!({ "Hitpoints": 2000, "DPS": 300, "AttackSpeed": 1000, "BurstCount": 3, "BurstDelay": 160,
            "CoolDownOverride": 500, "AttackRange": 1000, "DamageRadius": 200, "DamageMultiplierPercent": 800,
            "DamageMultiplierTarget": "Wall", "Projectile": "Fireball", "Speed": 750 }));
        t["Logger"] = siege(json!({ "Hitpoints": 5000, "DPS": 100, "AttackSpeed": 1000, "AttackRange": 100, "CanAttackWhileMoving": true,
            "PenetratingProjectile": true, "PenetratingRadius": 50, "PenetratingExtraRange": 1500, "Projectile": "Log",
            "PreferedTargetBuildingClass": "Wall", "PreferedTargetDamageMod": 4, "PreferredTargetNoTargeting": true,
            "PreferredMovementTarget": "Town Hall", "Speed": 0 }));
        let r = &mut v["referenced"];
        r["projectiles"]["Barrel"] = entity(json!({ "FixedTravelTime": 800, "HasBunkerTroops": true, "HitSpell": "Drop", "HitSpellLevel": 1 }));
        r["projectiles"]["Fireball"] = entity(json!({ "Speed": 1250, "HitSpell": "Embers", "HitSpellLevel": 1 }));
        r["projectiles"]["Log"] = entity(json!({ "Speed": 1250, "MaxHitBuildings": 2 }));
        r["spells"]["Drop"] = entity(json!({ "Radius": 100, "NumberOfHits": 100, "TimeBetweenHitsMS": 1000 }));
        r["spells"]["Embers"] = entity(json!({ "Radius": 100, "NumberOfHits": 100, "TimeBetweenHitsMS": 1000 }));
        r["special_abilities"]["Surface"] = entity(json!({ "ActiveOnBecomingTargetable": true, "DeactivateAfterTime": 1, "MaxActivations": 9999 }));
        patch(v);
    })
}

fn released(events: &[Event]) -> Vec<(i64, usize)> {
    events.iter().filter_map(|e| match e {
        Event::CcReleased { tick, count } => Some((*tick, *count)),
        _ => None,
    }).collect()
}

fn opened(events: &[Event]) -> Vec<i64> {
    events.iter().filter_map(|e| match e {
        Event::SiegeOpened { tick, .. } => Some(*tick),
        _ => None,
    }).collect()
}

fn destroyed(events: &[Event]) -> Vec<(i64, usize)> {
    events.iter().filter_map(|e| match e {
        Event::Destroyed { tick, index, .. } => Some((*tick, *index)),
        _ => None,
    }).collect()
}

fn hp(b: &Battle) -> Vec<i64> {
    b.buildings.iter().map(|k| k.hp).collect()
}

fn sent(siege: &str, cc: usize, x: f64, y: f64) -> Value {
    json!({
        "army": { "siege": siege, "cc_troops": { "Barbarian": cc } },
        "actions": [{ "type": "deploy_siege", "tick": 0, "x": x, "y": y }]
    })
}

#[test]
fn a_blimp_bombs_what_it_passes_and_opens_at_the_town_hall() {
    let data = sieges();
    // Gold Mine (0) at (21, 10): solid x 10752..12288, y 5120..6656. Town Hall (1) at (20, 20): solid 10496..12032.
    let objects = json!([{ "defId": "gold-mine", "x": 21, "y": 10 }, { "defId": "town-hall", "x": 20, "y": 20 }]);
    let mut b = battle(&data, objects, sent("Blimp", 2, 22.0, 4.0));
    // Flies straight down x = 11264 from y = 2048, 64 a tick: after its move on tick t, y = 2048 + 64 (t + 1).
    // Bomb clock: windup(1000, CoolDownOverride 500) = 500 ms = 31 ticks after it lands, then every 62 ticks, each bomb
    // 100 x 1000 / 10 = 10000 on the nearest building within reach 512 of its solid base, waiting while none is.
    // Tick 31: y = 4096, mine 1024 away, no bomb. Tick 39: y = 4608, mine 512 away: bomb; next due 101.
    step_to(&mut b, 39);
    assert_eq!(hp(&b), vec![5_000_000, 100_000]);
    step_to(&mut b, 40);
    assert_eq!(hp(&b), vec![4_990_000, 100_000]);
    // From 101 nothing is in reach until tick 123 (y = 9984, the Town Hall 512 away): bomb it.
    step_to(&mut b, 124);
    assert_eq!(hp(&b), vec![4_990_000, 90_000]);
    assert!(opened(&b.events).is_empty());
    // Tick 124, before moving: within 512 of the Town Hall, its movement target: the cargo comes out and it
    // self-destructs (global default), its DieDamage 30000 landing 160 ms = 10 ticks later within 1536 of (11264, 9984).
    step_to(&mut b, 125);
    assert_eq!(opened(&b.events), vec![124]);
    assert_eq!(released(&b.events), vec![(124, 2)]);
    assert_eq!(died(&b.events, "Blimp"), vec![124]);
    assert_eq!(deployed(&b.events, "Barbarian"), vec![(124, 1), (124, 2)]);
    assert!(matches!(b.troops[1].kind(), Some(UnitKind::Cc)));
    assert_eq!(b.troops[1].pos, b.troops[0].pos);
    step_to(&mut b, 134);
    assert_eq!(hp(&b)[1], 90_000);
    step_to(&mut b, 135);
    assert_eq!(hp(&b)[1], 60_000);
    assert!(!b.warnings.iter().any(|w| w.contains("Blimp")), "{:?}", b.warnings);
}

#[test]
fn open_siege_lets_the_cargo_out_and_destroys_the_machine() {
    let data = sieges();
    let objects = json!([{ "defId": "town-hall", "x": 20, "y": 30 }]);
    let mut p = sent("Blimp", 3, 22.0, 4.0);
    p["actions"].as_array_mut().unwrap().push(json!({ "type": "open_siege", "tick": 10 }));
    let mut b = battle(&data, objects, p);
    step_to(&mut b, 11);
    assert_eq!(opened(&b.events), vec![10]);
    assert_eq!(released(&b.events), vec![(10, 3)]);
    assert_eq!(died(&b.events, "Blimp"), vec![10]);
    assert_eq!(deployed(&b.events, "Barbarian"), vec![(10, 1), (10, 2), (10, 3)]);
}

#[test]
fn a_stone_slammer_hits_defenses_with_a_falling_off_second_ring() {
    let data = sieges();
    // Post (0) at (20, 20): centre (10752, 10752), solid 10240..11264. Gold Mine (1) much nearer the drop point but
    // not a Defense. Walls: (2) at (23, 20), solid x from 11776: 1024 from the impact; (3) at (25, 20): 2048 away;
    // (4) at (21, 22), solid y from 11264: 512 away.
    let objects = json!([
        { "defId": "post", "x": 20, "y": 20 }, { "defId": "gold-mine", "x": 17, "y": 9 },
        { "defId": "wall", "x": 23, "y": 20 }, { "defId": "wall", "x": 25, "y": 20 }, { "defId": "wall", "x": 21, "y": 22 }
    ]);
    let mut b = battle(&data, objects, sent("Slammer", 1, 21.0, 10.0));
    // Reach max(0, 128) = 128: from y = 5120 at 64 a tick it is within 128 of y = 10240 on tick 78. NewTargetAttackDelay
    // 1000 ms = 62 ticks (it wins over CoolDownOverride): the first hit is on tick 140.
    step_to(&mut b, 140);
    assert_eq!(hp(&b), vec![500_000, 5_000_000, 100_000, 100_000, 100_000]);
    step_to(&mut b, 141);
    // Hit 400 x 2000 / 10 = 80000 within splash 512; Damage2 ring: 20000 to 512, falling linearly to 10000 at 1536,
    // nothing past 1536; walls x 500%.
    // Post: 80000 + 20000 = 100000. Wall 2 at 1024: 20000 - 10000 x 512 / 1024 = 15000, x 5 = 75000.
    // Wall 3 at 2048: nothing. Wall 4 at 512: (80000 + 20000) x 5 = 500000, destroyed (hit points go below zero).
    assert_eq!(hp(&b), vec![400_000, 5_000_000, 25_000, 100_000, -400_000]);
    assert_eq!(destroyed(&b.events), vec![(140, 4)]);
}

#[test]
fn an_air_troop_launcher_drops_the_cargo_in_its_barrels() {
    let data = sieges();
    // Gold Mine (0) at (20, 20): centre (11008, 11008), solid y from 10240. "Any Building" matches no class, so it
    // takes the nearest building.
    let objects = json!([{ "defId": "gold-mine", "x": 20, "y": 20 }]);
    let mut b = battle(&data, objects, sent("AirLauncher", 5, 21.5, 10.0));
    // Reach 2560: from y = 5120 at 64 a tick, in reach on tick 40. First barrel windup(2000, 1000) = 62 ticks later
    // (102), then every 125 (227, 352); each lands FixedTravelTime 800 ms = 50 ticks later on the mine's centre.
    // Passengers: ceil(5 / 3) = 2, ceil(3 / 2) = 2, then the last 1. AttackCount 3: spent on firing the third.
    step_to(&mut b, 153);
    assert_eq!(released(&b.events), vec![(152, 2)]);
    let drops: Vec<_> = b.spells_on_field().into_iter().filter(|s| s.name == "Drop").collect();
    assert_eq!(drops.len(), 1);
    assert_eq!((drops[0].center, drops[0].owner), (b.buildings[0].center, Some(0)));
    assert_eq!(b.troops[1].pos, b.buildings[0].center);
    assert!(matches!(b.troops[1].kind(), Some(UnitKind::Cc)));
    step_to(&mut b, 403);
    assert_eq!(released(&b.events), vec![(152, 2), (277, 2), (402, 1)]);
    let barbarians: Vec<i64> = deployed(&b.events, "Barbarian").into_iter().map(|d| d.0).collect();
    assert_eq!(barbarians, vec![152, 152, 277, 277, 402]);
    assert_eq!(died(&b.events, "AirLauncher"), vec![352]);
    assert_eq!(opened(&b.events), vec![352]);
    assert_eq!(hp(&b)[0] % 100, 0, "barrels deal no damage of their own");
}

#[test]
fn a_troop_launcher_idles_wears_down_and_fires_at_the_nearest_building() {
    let data = sieges();
    // Gold Mine (0) at (20, 20) is nearer the launcher at (11008, 6144) than the Town Hall (1) at (30, 30).
    let objects = json!([{ "defId": "gold-mine", "x": 20, "y": 20 }, { "defId": "town-hall", "x": 30, "y": 30 }]);
    let mut b = battle(&data, objects, sent("Launcher", 3, 21.5, 12.0));
    // LoseHpPerTick 100 HP every 1000 ms = 62 ticks from landing: 10000 hundredths on ticks 62, 124, ...
    step_to(&mut b, 62);
    assert_eq!(b.troops[0].hp, 100_000);
    step_to(&mut b, 63);
    assert_eq!(b.troops[0].hp, 90_000);
    // SpawnIdle 800 ms = 50 ticks, then in reach at once: first barrel one interval (125) later on 175, the second on
    // 300 (spent), landing 50 ticks later with ceil(3 / 2) = 2 and 1 passengers.
    step_to(&mut b, 351);
    assert_eq!(released(&b.events), vec![(225, 2), (350, 1)]);
    assert_eq!(died(&b.events, "Launcher"), vec![300]);
    let at: Vec<_> = (1..=3).map(|k| b.troops[k].pos).collect();
    assert!(at.iter().all(|&p| p == b.buildings[0].center));
}

#[test]
fn a_troop_launcher_keeps_its_clock_when_its_target_falls() {
    let data = sieges_with(|v| v["buildings"]["Hut"]["levels"][0]["Hitpoints"] = json!(1));
    // Hut (0) at (21, 14), solid y from 7168, 1024 from the launcher (troop 1) at (11008, 6144): its first target.
    // The Barbarian (troop 0) stands 102 from it, within its reach 204, and destroys it with its first hit on tick 62.
    let objects = json!([{ "defId": "hut", "x": 21, "y": 14 }, { "defId": "gold-mine", "x": 20, "y": 20 }]);
    let mut p = sent("Launcher", 1, 21.5, 12.0);
    p["deploys"] = json!([{ "tick": 0, "troop": "Barbarian", "x": 22.0, "y": 13.8 }]);
    let mut b = battle(&data, objects, p);
    // Its clock started on tick 50 (first barrel due 175); taking the mine on tick 62 does not restart it (62 + 125).
    step_to(&mut b, 226);
    assert_eq!(destroyed(&b.events), vec![(62, 0)]);
    assert_eq!(released(&b.events), vec![(225, 1)]);
    assert_eq!(b.troops[2].pos, b.buildings[1].center);
}

#[test]
fn a_siege_barracks_puts_its_troops_down_until_it_wears_out() {
    // BunkerTroops spread over the level rows (Giant on level 1, Barbarian on level 2); the machine is level 3.
    let data = sieges();
    let mut b = battle(&data, json!([{ "defId": "gold-mine", "x": 30, "y": 30 }]), sent("Barracks", 1, 5.0, 5.0));
    // SpawnIdle 320 ms = 20 ticks, then one troop every 160 ms = 10 ticks: 1 Giant, then Barbarians (20 listed).
    // BunkerDegenerationTime 1600 ms = 100 ticks: 1000 a tick, so its 100000 are gone on tick 100, before it puts
    // the tenth troop down; the rest are lost and its cargo comes out.
    step_to(&mut b, 101);
    assert_eq!(deployed(&b.events, "Giant"), vec![(20, 1)]);
    let barbarians: Vec<(i64, usize)> = deployed(&b.events, "Barbarian");
    assert_eq!(barbarians, vec![(30, 2), (40, 3), (50, 4), (60, 5), (70, 6), (80, 7), (90, 8), (100, 9)]);
    assert!(b.troops[1].kind().is_none() && matches!(b.troops[9].kind(), Some(UnitKind::Cc)));
    assert_eq!(died(&b.events, "Barracks"), vec![100]);
    assert_eq!(released(&b.events), vec![(100, 1)]);
}

#[test]
fn a_frozen_siege_barracks_pauses_its_wear_and_its_troops() {
    // As above, but frozen for ticks 30..49 (Status::frozen_until 50). Its clock pauses: from tick 50 it is 20 ticks
    // behind, so the Barbarians come on 50, 60, ... 110, and the 100 ticks of wear end on tick 120, with the cargo.
    let data = sieges();
    let mut b = battle(&data, json!([{ "defId": "gold-mine", "x": 30, "y": 30 }]), sent("Barracks", 1, 5.0, 5.0));
    step_to(&mut b, 30);
    b.troops[0].ext.as_mut().unwrap().status.frozen_until = 50;
    step_to(&mut b, 121);
    assert_eq!(deployed(&b.events, "Giant"), vec![(20, 1)]);
    let barbarians: Vec<i64> = deployed(&b.events, "Barbarian").into_iter().map(|d| d.0).collect();
    assert_eq!(barbarians, vec![50, 60, 70, 80, 90, 100, 110, 120]);
    assert_eq!(died(&b.events, "Barracks"), vec![120]);
    assert_eq!(released(&b.events), vec![(120, 1)]);
}

#[test]
fn a_wall_buster_routes_through_walls_breaks_them_and_opens_at_the_town_hall() {
    let objects = || {
        let mut o = vec![json!({ "defId": "town-hall", "x": 20, "y": 20 })];
        o.extend((19..=25).map(|x| json!({ "defId": "wall", "x": x, "y": 15 })));
        Value::Array(o)
    };
    // Straight down from (22.5, 10) the wall at (22, 15) (index 4) is in the way. A hit: 100 x 1000 / 10 = 10000,
    // x PreferedTargetDamageMod 10 on walls = 100000, the wall's hit points: one hit each.
    let data = sieges();
    let out = run(&data, objects(), sent("Buster", 2, 22.5, 10.0));
    let walls: Vec<usize> = destroyed(&out.events).into_iter().map(|d| d.1).filter(|&k| k > 0).collect();
    assert_eq!(walls, vec![4]);
    // It reaches the Town Hall and destroys itself there without attacking it (no DieDamage); its cargo does the rest.
    let gone = died(&out.events, "Buster");
    assert_eq!(gone.len(), 1);
    assert_eq!(opened(&out.events), gone);
    assert_eq!(released(&out.events), vec![(gone[0], 2)]);
    let mut b = battle(&data, objects(), sent("Buster", 2, 22.5, 10.0));
    step_to(&mut b, gone[0] + 1);
    assert_eq!(hp(&b)[0], 100_000);

    // With SIEGE_MACHINE_SELF_DESTRUCT_ON_REACHING_TARGET false it lets the cargo out and fights on.
    let data = sieges_with(|v| v["globals"]["SIEGE_MACHINE_SELF_DESTRUCT_ON_REACHING_TARGET"] = json!({ "levels": [{ "BooleanValue": false }] }));
    let mut b = battle(&data, objects(), sent("Buster", 2, 22.5, 10.0));
    step_to(&mut b, gone[0] + 1);
    assert_eq!(opened(&b.events), gone);
    assert!(died(&b.events, "Buster").is_empty());
    step_to(&mut b, gone[0] + 200);
    assert!(b.buildings[0].hp < 100_000);
}

#[test]
fn a_spring_trap_hurts_a_siege_machine_instead_of_throwing_it() {
    // A Spring Trap (0) at (22, 13), centre (11520, 6912): it throws up to 18 housing within 512 of it (a Barbarian, a
    // siege machine: housing 1 each) the tick a ground unit comes within 512, and deals 100 HP to what it cannot throw;
    // SiegeDamageReductionPercent 50.
    let data = sieges_with(|v| {
        v["traps"]["Spring Trap"] = entity(json!({ "Width": 1, "TriggerRadius": 100, "GroundTrigger": true, "MinTriggerHousingLimit": 1,
            "Damage": 100, "EjectHousingLimit": 18, "EjectRadius": 100, "SiegeDamageReductionPercent": 50 }));
        v["troops"]["Buster"]["levels"][0]["TriggersTraps"] = json!(true);
    });
    let objects = json!([{ "defId": "spring-trap", "x": 22, "y": 13 }, { "defId": "town-hall", "x": 20, "y": 30 }]);
    let mut b = battle(&data, objects, sent("Buster", 2, 22.5, 10.0));
    // The Buster walks from y = 5120 toward the Town Hall at 64 a tick and sets the trap off about 20 ticks later. It is
    // not thrown: it takes 10000 x 50% = 5000 of its 500000 and walks on with its cargo aboard.
    step_to(&mut b, 25);
    assert_eq!(b.events.iter().filter(|e| matches!(e, Event::TrapFired { .. })).count(), 1);
    assert!(died(&b.events, "Buster").is_empty());
    assert!(opened(&b.events).is_empty());
    assert_eq!(b.troops[0].hp, 495_000);
}

#[test]
fn a_defensive_poison_leaves_siege_machines_alone_when_they_are_immune() {
    // A trap (0) at (22, 13) casting a defensive poison (ImmunitySiegeMachines) the tick a Barbarian sets it off: 3
    // pulses, ticks 0, 10, 20, of 100 x 160 / 10 = 1600 within 2560 of the trap's centre, slowing units 50%.
    let with_trap = |trap: bool| {
        sieges_with(|v| {
            v["traps"]["Poison Trap"] = entity(json!({ "Width": 1, "TriggerRadius": 300, "GroundTrigger": true, "MinTriggerHousingLimit": 1,
                "Spell": "Trap Poison" }));
            v["referenced"]["spells"]["Trap Poison"] = entity(json!({ "Radius": 500, "NumberOfHits": 3, "TimeBetweenHitsMS": 160,
                "PoisonDPS": 100, "SpeedBoost": -50, "AttackSpeedBoost": -50, "ImmunitySiegeMachines": trap }));
        })
    };
    let objects = json!([{ "defId": "poison-trap", "x": 22, "y": 13 }, { "defId": "town-hall", "x": 20, "y": 30 }]);
    let mut p = sent("Buster", 1, 22.5, 13.0);
    p["deploys"] = json!([{ "tick": 0, "troop": "Barbarian", "x": 22.5, "y": 13.0 }]);
    let mut immune = battle(&with_trap(true), objects.clone(), p.clone());
    let mut hit = battle(&with_trap(false), objects, p);
    step_to(&mut immune, 25);
    step_to(&mut hit, 25);
    // The Barbarian (troop 0: plan deploys queue before actions) takes all three pulses either way; the Buster
    // (troop 1) only when not immune.
    assert_eq!(immune.troops[0].hp, 31_000 - 3 * 1600);
    assert_eq!(hit.troops[0].hp, 31_000 - 3 * 1600);
    assert_eq!(hit.troops[1].hp, 500_000 - 3 * 1600);
    assert_eq!(immune.troops[1].hp, 500_000);
    // Not slowed either: the immune Buster is further along its route than the poisoned one.
    assert!(immune.troops[1].pos.y > hit.troops[1].pos.y);
}

#[test]
fn a_battle_drill_digs_unseen_and_surfaces_at_each_target() {
    // Post (0) at (20, 20): solid y from 10240, 100 HP is one hit. Gold Mine (1) far away at (30, 30).
    let data = sieges_with(|v| v["buildings"]["Post"]["levels"][0]["Hitpoints"] = json!(100));
    let objects = json!([{ "defId": "post", "x": 20, "y": 20 }, { "defId": "gold-mine", "x": 30, "y": 30 }]);
    let mut b = battle(&data, objects, sent("Drill", 1, 21.0, 10.0));
    // SpawnIdle 160 ms = 10 ticks, then 64 a tick from y = 5120: within 512 of y = 10240 on tick 10 + 72 = 82.
    step_to(&mut b, 82);
    assert!(!b.troops[0].targetable(b.tick));
    step_to(&mut b, 83);
    assert!(b.troops[0].targetable(b.tick));
    assert_eq!(starts(&b.events, "Surface"), vec![82]);
    // First hit one interval (62) later, on 144: 10000 destroys the Post; on 145 it digs toward the mine.
    step_to(&mut b, 146);
    assert_eq!(destroyed(&b.events), vec![(144, 0)]);
    assert!(!b.troops[0].targetable(b.tick));
    step_to(&mut b, 500);
    assert_eq!(starts(&b.events, "Surface").len(), 2);
    assert!(b.troops[0].targetable(b.tick));
}

#[test]
fn a_battle_drill_knocked_back_while_up_does_not_surface_again() {
    // As above, plus a Pusher (1) at (21, 25), centre (11520, 13568): a ground weapon whose shot lands at once with
    // splash 512 and knocks units of housing 3 or less (the drill's is 1) a tile straight away from the impact, at once
    // when it acquires a target, then every 62 ticks. Its range 7680 covers the drill where it surfaces.
    let data = sieges_with(|v| {
        v["buildings"]["Post"]["levels"][0]["Hitpoints"] = json!(100_000);
        v["buildings"]["Pusher"] = entity(json!({ "BuildingClass": "Resource", "Width": 3, "BuildingW": 3, "Hitpoints": 5000,
            "DPS": 1, "AttackSpeed": 1000, "AttackRange": 1500, "DamageRadius": 100, "Pushback": 100, "PushbackHousingLimit": 3,
            "GroundTargets": true }));
    });
    let objects = json!([{ "defId": "post", "x": 20, "y": 20 }, { "defId": "pusher", "x": 21, "y": 25 }]);
    let mut b = battle(&data, objects, sent("Drill", 1, 21.0, 10.0));
    // It surfaces on tick 82 at (10752, 9728); the Pusher shoots it that tick and on 144, 206, 268. Each shot lands on
    // the drill itself, so it goes a tile on the way the shot came, away from the Pusher's centre (rules
    // KNOCKBACK_IS_INSTANT): (-768, -3840) from it, 3916 long, so (-100, -502). That takes it out of the Post's reach
    // and it walks back up top. Being pushed is not digging: it stays up and surfaces only once.
    step_to(&mut b, 83);
    assert_eq!((b.troops[0].pos.x, b.troops[0].pos.y), (10752 - 100, 9728 - 502));
    step_to(&mut b, 300);
    assert_eq!(starts(&b.events, "Surface"), vec![82]);
    assert!(b.troops[0].targetable(b.tick));
}

#[test]
fn a_flame_flinger_throws_bursts_of_shells_that_fly_splash_and_burn() {
    let data = sieges();
    // Gold Mine (0) at (20, 20): centre (11008, 11008). Wall (1) at (23, 21): 768 from it; wall (2) at (25, 21): 1792.
    let objects = json!([
        { "defId": "gold-mine", "x": 20, "y": 20 }, { "defId": "wall", "x": 23, "y": 21 }, { "defId": "wall", "x": 25, "y": 21 }
    ]);
    let mut b = battle(&data, objects, sent("Flinger", 1, 21.5, 15.25));
    // In reach (5120) where it lands, 3200 from the centre. Burst on windup(1000, 500) = 31: shells on 31, 41, 51,
    // each flying 3200 / (1250 x 512 / 100 = 6400 a second) = 30 ticks, landing 61, 71, 81 with 30000 / 3 = 10000 in
    // splash 1024, walls x 800% = 80000.
    step_to(&mut b, 61);
    assert_eq!(hp(&b), vec![5_000_000, 100_000, 100_000]);
    step_to(&mut b, 62);
    assert_eq!(hp(&b), vec![4_990_000, 20_000, 100_000]);
    step_to(&mut b, 82);
    assert_eq!(hp(&b), vec![4_970_000, -60_000, 100_000]);
    assert_eq!(destroyed(&b.events), vec![(71, 1)]);
    assert_eq!(b.spells_on_field().iter().filter(|s| s.name == "Embers" && s.owner == Some(0)).count(), 3);
}

#[test]
fn a_log_launcher_rolls_logs_through_walls_and_a_few_buildings() {
    let data = sieges();
    // From (11264, 2048) toward the Town Hall's centre (11264, 13312) for 512 + 7680 = 8192, hitting what comes within
    // 256 of the line when the log (6400 a second) gets there: wall (1) at 1280 (12 ticks), Hut (2) at 2560 (24),
    // Hut (3) at 4096 (38), wall (4) at 4864 (45); Hut (5) at 6144 is past MaxHitBuildings 2 (walls not counted);
    // Hut (6) is 1536 off the line.
    let objects = json!([
        { "defId": "town-hall", "x": 20, "y": 24 }, { "defId": "wall", "x": 22, "y": 6 }, { "defId": "hut", "x": 21, "y": 8 },
        { "defId": "hut", "x": 21, "y": 11 }, { "defId": "wall", "x": 22, "y": 13 }, { "defId": "hut", "x": 21, "y": 15 },
        { "defId": "hut", "x": 25, "y": 8 }
    ]);
    let mut b = battle(&data, objects, sent("Logger", 1, 22.0, 4.0));
    // First log one interval (62) after it lands. Each hit 10000, x PreferedTargetDamageMod 4 on walls.
    step_to(&mut b, 74);
    assert_eq!(hp(&b)[1], 100_000);
    step_to(&mut b, 75);
    assert_eq!(hp(&b)[1], 60_000);
    step_to(&mut b, 100);
    assert_eq!(hp(&b)[3], 500_000);
    step_to(&mut b, 124);
    assert_eq!(hp(&b), vec![100_000, 60_000, 490_000, 490_000, 60_000, 500_000, 500_000]);
}

#[test]
fn clan_castle_troops_come_at_the_highest_level() {
    let data = data_with(|v| {
        v["troops"]["Barbarian"] = leveled(vec![
            json!({ "GlobalID": 4000000, "Hitpoints": 310, "DPS": 51, "AttackSpeed": 1000, "AttackRange": 40, "Speed": 200, "HousingSpace": 1 }),
            json!({ "Hitpoints": 400 })]);
    });
    let mut b = battle(&data, json!([{ "defId": "gold-mine", "x": 20, "y": 20 }]), json!({
        "army": { "cc_troops": { "Barbarian": 2 } },
        "actions": [{ "type": "deploy_cc", "tick": 3, "x": 5.0, "y": 5.0 }]
    }));
    step_to(&mut b, 4);
    assert_eq!(released(&b.events), vec![(3, 2)]);
    assert!(b.troops.iter().all(|t| t.spec.level == 2 && t.hp == 40_000));
}

#[test]
fn siege_battles_replay_exactly_from_a_clone() {
    let data = sieges();
    let objects = json!([
        { "defId": "gold-mine", "x": 20, "y": 20 }, { "defId": "town-hall", "x": 10, "y": 30 },
        { "defId": "archer-tower", "x": 26, "y": 22 }, { "defId": "wall", "x": 23, "y": 21 }
    ]);
    for name in ["Blimp", "Slammer", "AirLauncher", "Launcher", "Barracks", "Buster", "Drill", "Flinger", "Logger"] {
        let mut b = battle(&data, objects.clone(), sent(name, 4, 21.5, 8.0));
        step_to(&mut b, 150);
        let a = b.clone().run();
        let c = b.run();
        assert_eq!(a.events, c.events, "{name}");
    }
}
