//! Defending units (the defending_units audit track): Clan Castle troops jumping walls, defending units' abilities,
//! summons, bunkers, secondary troops, frost, freeze and targeting, the Smasher's two abilities and a banner hero's
//! own ability. Every expectation is worked out by hand from the fixture rows below (made-up numbers in the export's
//! columns). Units: a tile is 512 position units, a tick 16 ms, hit points in hundredths, damage per hit
//! DPS x AttackSpeed / 10.

mod common;

use cocsim::battle::unit::{DefenderRole, Timed};
use cocsim::battle::{Battle, Event};
use cocsim::data::GameData;
use cocsim::geom::{dist2, isqrt, Pos};
use common::*;
use serde_json::{json, Value};

/// The Clan Castle at tile (20, 20) has its centre at tile (21.5, 21.5) = (11008, 11008).
const CC: Pos = Pos { x: 11008, y: 11008 };
/// A Dummy's 100000 HP.
const DUMMY_HP: i64 = 10_000_000;

fn fixture(jump: bool) -> GameData {
    data_with(|v| patch(v, jump))
}

/// The fixture as JSON, to change before loading.
fn fixture_value(jump: bool) -> Value {
    let mut v = export();
    patch(&mut v, jump);
    v
}

fn patch(v: &mut Value, jump: bool) {
    {
        v["globals"]["ENABLE_DEFENDING_ALLIANCE_TROOP_JUMP"] = json!({ "levels": [{ "BooleanValue": jump }] });
        v["buildings"]["Clan Castle"] = entity(json!({ "BuildingClass": "Other", "Width": 3, "BuildingW": 3, "Hitpoints": 100000 }));
        v["buildings"]["Guarded Hall"] =
            entity(json!({ "BuildingClass": "Town Hall", "Width": 4, "BuildingW": 3, "Hitpoints": 1000, "HousesGuardians": true }));
        v["guardians"] = json!({
            "MeleeAreaaaa": entity(json!({ "ActivationRadius": 12, "CharacterDatas": "Smasher", "CharacterLevels": "1",
                "SpawnAmounts": "1", "LeapDistance": 3, "LeapTimeMS": 750 })),
            "InfernoArtillery": entity(json!({ "ActivationRadius": 20, "CharacterDatas": "Longshot", "CharacterLevels": "1",
                "SpawnAmounts": "1", "LeapDistance": 3, "LeapTimeMS": 750, "isDefault": true }))
        });
        let t = &mut v["troops"];
        t["Dummy"] = entity(json!({ "Hitpoints": 100000, "DPS": 1, "AttackSpeed": 1000, "AttackRange": 40, "Speed": 0, "HousingSpace": 1 }));
        t["Air Dummy"] = entity(json!({ "Hitpoints": 100000, "DPS": 1, "AttackSpeed": 1000, "AttackRange": 40, "Speed": 0,
            "HousingSpace": 1, "IsFlying": true }));
        t["Sniper"] = entity(json!({ "Hitpoints": 100000, "DPS": 100, "AttackSpeed": 1000, "AttackRange": 1000, "Speed": 0,
            "HousingSpace": 1 }));
        t["Brute"] = entity(json!({ "GlobalID": 4000100, "Hitpoints": 100000, "DPS": 100, "AttackSpeed": 1000, "AttackRange": 40,
            "Speed": 200, "HousingSpace": 5, "GroundTargets": true }));
        t["Headhunter"] = entity(json!({ "GlobalID": 4000101, "Hitpoints": 100000, "DPS": 135, "AttackSpeed": 600,
            "AttackRange": 300, "Speed": 300, "HousingSpace": 6, "GroundTargets": true, "HeroDamageMultiplier": 400,
            "PreferHeroes": true, "IsJumper": true, "SpecialAbilities": "HeadhunterPoison", "SpecialAbilitiesLevel": "1" }));
        t["Ice Golem"] = entity(json!({ "GlobalID": 4000102, "Hitpoints": 2600, "DPS": 24, "AttackSpeed": 2000, "Speed": 100,
            "HousingSpace": 15, "DefensiveTroop": "Defensive Ice Golem" }));
        t["Witch"] = entity(json!({ "GlobalID": 4000103, "Hitpoints": 100000, "DPS": 260, "AttackSpeed": 700, "AttackRange": 400,
            "Speed": 120, "HousingSpace": 12, "GroundTargets": true, "SummonTroop": "Skeleton", "SummonTroopCount": 5,
            "SummonCooldown": 7000, "SummonLimit": 16, "SummonTime": 875, "SummonLevel": 1, "SecondarySpawnDist": 150 }));
        t["Furnace"] = entity(json!({ "GlobalID": 4000104, "Hitpoints": 1800, "HousingSpace": 18, "DefensiveTroop": "Furnace_DEF" }));
        t["Lava Hound"] = entity(json!({ "GlobalID": 4000105, "Hitpoints": 7000, "HousingSpace": 30, "DefensiveTroop": "Defensive Lava Hound" }));
        t["Meteor Golem"] =
            entity(json!({ "GlobalID": 4000106, "Hitpoints": 17500, "HousingSpace": 40, "DefensiveTroop": "Defensive Meteor Golem" }));
        t["Firemite"] = entity(json!({ "GlobalID": 4000107, "Hitpoints": 325, "HousingSpace": 1, "DefensiveTroop": "Firemite Spawn_DEF" }));
        t["Rocket Balloon"] = entity(json!({ "GlobalID": 4000108, "Hitpoints": 100000, "DPS": 100, "AttackSpeed": 1000,
            "AttackRange": 50, "Speed": 300, "HousingSpace": 8, "IsFlying": true, "GroundTargets": true,
            "SpecialAbilities": "RocketBallonAbility", "SpecialAbilitiesLevel": "1" }));
        t["Super Minion"] =
            entity(json!({ "GlobalID": 4000109, "Hitpoints": 1500, "HousingSpace": 12, "DefensiveTroop": "Defensive Super Minion" }));
        t["Trickster"] = entity(json!({ "GlobalID": 4000110, "Hitpoints": 100000, "DPS": 10, "AttackSpeed": 1000, "AttackRange": 40,
            "Speed": 200, "HousingSpace": 1, "GroundTargets": true, "SpecialAbilities": "TrickAbility", "SpecialAbilitiesLevel": "1" }));
        v["heroes"]["Duke"] = entity(json!({ "RequiredHeroTavernLevel": 1, "Hitpoints": 100000, "DPS": 400, "AttackSpeed": 1200,
            "AttackRange": 125, "Speed": 300, "HousingSpace": 25, "IsFlying": true, "GroundTargets": true,
            "MaxSearchRadiusForDefender": 1000, "SpecialAbilities": "DukeRage;DukeHeal", "SpecialAbilitiesLevel": "1;1" }));
        let c = &mut v["referenced"]["characters"];
        c["Defensive Ice Golem"] = entity(json!({ "Hitpoints": 900, "DPS": 56, "AttackSpeed": 2000, "AttackRange": 100,
            "Speed": 150, "HousingSpace": 15, "GroundTargets": true, "FrostOnHitPercent": 50, "FrostOnHitTime": 2000,
            "SpecialAbilities": "IceGolemOnDeathDEF", "SpecialAbilitiesLevel": "1" }));
        c["Skeleton"] = entity(json!({ "Hitpoints": 45, "DPS": 30, "AttackSpeed": 1000, "AttackRange": 40, "Speed": 300,
            "HousingSpace": 1, "SpawnIdle": 500, "GroundTargets": true }));
        c["Furnace_DEF"] = entity(json!({ "Hitpoints": 1800, "DPS": 4, "AttackSpeed": 800, "AttackRange": 100, "Speed": 0,
            "HousingSpace": 18, "GroundTargets": true, "BunkerTroops": "Firemite Spawn_DEF", "BunkerTroopCount1": 3,
            "BunkerDegenerationTime": 60000 }));
        c["Firemite Spawn_DEF"] = entity(json!({ "Hitpoints": 325, "DPS": 80, "AttackSpeed": 1000, "AttackRange": 200, "Speed": 400,
            "HousingSpace": 1, "GroundTargets": true, "IsJumper": true, "AttackCount": 1, "Projectile": "FireSpiritJump_DEF" }));
        c["Defensive Lava Hound"] = entity(json!({ "Hitpoints": 50, "DPS": 24, "AttackSpeed": 2000, "AttackRange": 25, "Speed": 200,
            "HousingSpace": 30, "IsFlying": true, "GroundTargets": true, "SecondaryTroop": "Lava Pup", "SecondaryTroopCnt": 3,
            "SecondarySpawnDist": 350 }));
        c["Lava Pup"] = entity(json!({ "Hitpoints": 50, "DPS": 35, "AttackSpeed": 1000, "AttackRange": 225, "Speed": 300,
            "HousingSpace": 1, "IsFlying": true, "GroundTargets": true }));
        c["Defensive Meteor Golem"] = entity(json!({ "Hitpoints": 16000, "DPS": 550, "AttackSpeed": 1000, "AttackRange": 500,
            "Speed": 150, "HousingSpace": 40, "GroundTargets": true, "DamageRadius": 100, "AttackCount": 1, "SpawnOnAttack": true,
            "SecondaryTroop": "Defensive Meteormite", "SecondaryTroopCnt": 1 }));
        c["Defensive Meteormite"] = entity(json!({ "Hitpoints": 8000, "DPS": 220, "AttackSpeed": 1500, "AttackRange": 80,
            "Speed": 200, "HousingSpace": 20, "GroundTargets": true, "IsJumper": true, "InheritHealthPercentage": true }));
        c["Defensive Super Minion"] = entity(json!({ "Hitpoints": 2300, "DPS": 415, "AttackSpeed": 1000, "AttackRange": 350,
            "Speed": 200, "HousingSpace": 12, "IsFlying": true, "GroundTargets": true, "AirTargets": true, "Projectile": "small_ball",
            "SpecialAbilities": "SuperMinionSpecialProjectiles_DEF", "SpecialAbilitiesLevel": "1" }));
        c["Smasher"] = entity(json!({ "Hitpoints": 16000, "DPS": 700, "AttackSpeed": 1800, "AttackRange": 125, "DamageRadius": 250,
            "Speed": 250, "MaxSearchRadiusForDefender": 1200, "HousingSpace": 25, "GroundTargets": true, "AirTargets": true,
            "SpecialAbilities": "MeleeGuardianOnDeath;MeleeGuardianOnHomeDeath", "SpecialAbilitiesLevel": "1;1" }));
        c["Longshot"] = entity(json!({ "Hitpoints": 11000, "DPS": 450, "AttackSpeed": 1800, "AttackRange": 1100, "Speed": 150,
            "MaxSearchRadiusForDefender": 1600, "HousingSpace": 25, "GroundTargets": true, "AirTargets": true,
            "SpecialAbilities": "RangedGuardianAbility", "SpecialAbilitiesLevel": "1" }));
        let a = &mut v["referenced"]["special_abilities"];
        a["HeadhunterPoison"] = entity(json!({ "MaxActivations": 1, "PoisonOnHitSpell": "HunterPoison", "PoisonOnHitSpellLevel": 1,
            "PoisonOnHitDuration": 3000 }));
        a["IceGolemOnDeathDEF"] = entity(json!({ "ActiveOnDeath": true, "DeactivateAfterTime": 1, "MaxActivations": 1,
            "SelfSpell": "IceGolemFreeze_DEF", "SelfSpellLevel": 1 }));
        a["MeleeGuardianOnDeath"] = entity(json!({ "ActiveOnDeath": true, "MaxActivations": 1, "SelfSpell": "SmasherRageArea",
            "SelfSpellLevel": 1 }));
        a["MeleeGuardianOnHomeDeath"] = entity(json!({ "ActivateAfterHomeBuildingDies": true, "BoostDamagePercentage": 60,
            "SpeedBoost": 150, "MaxActivations": 1 }));
        a["RangedGuardianAbility"] = entity(json!({ "Name": "RangedGuardianAbility", "Level": 1 }));
        a["RocketBallonAbility"] = entity(json!({ "DeactivateAfterTime": 4000, "MaxActivations": 1, "SpeedBoost": 318 }));
        a["SuperMinionSpecialProjectiles_DEF"] = entity(json!({ "AttackRange": 975, "DeactivateAfterNumberOfHits": 3,
            "MaxActivations": 1, "Projectile": "big_ball" }));
        a["DukeRage"] = entity(json!({ "ActiveWhileAlive": true, "ActiveWhileAloneRadius": 600, "DeactivateWhileNotAloneRadius": 600,
            "BoostDamagePercentage": 100, "BoostAttackSpeedPercentage": 50, "MaxActivations": 9999,
            "TargetKilledCooldownTimer": 200, "TrapShieldProtectionPercent": 20 }));
        a["DukeHeal"] = entity(json!({ "ActiveAfterPlayerInput": true, "HealOnActivation": 4750, "SimulatePlayerInputOnDeath": true }));
        a["TrickAbility"] = entity(json!({ "IsPlaceholder": true, "ActiveAfterPlaceCommand": true }));
        let s = &mut v["referenced"]["spells"];
        s["HunterPoison"] = entity(json!({ "PoisonDPS": 300, "HeroDamageMultiplier": 5, "SpeedBoost": -46, "SpeedBoost2": -46,
            "AttackSpeedBoost": -68, "Radius": 100 }));
        s["IceGolemFreeze_DEF"] = entity(json!({ "FreezeTimeMS": 3250, "FreezeOuterTimeMS": 2681, "Radius": 550, "HitTimeMS": 400,
            "NumberOfHits": 1 }));
        s["SmasherRageArea"] = entity(json!({ "BoostTimeMS": 1000, "BuildingDamageBoostPercent": 60, "DamageBoostPercent": 60,
            "SpeedBoost": 30, "SpeedBoost2": 15, "NumberOfHits": 60, "TimeBetweenHitsMS": 300, "Radius": 500, "HitTimeMS": 400 }));
        s["FireSpiritBurn_DEF"] = entity(json!({ "PoisonDPS": 145, "NumberOfHits": 25, "TimeBetweenHitsMS": 400, "Radius": 80 }));
        let p = &mut v["referenced"]["projectiles"];
        p["FireSpiritJump_DEF"] = entity(json!({ "Speed": 400, "HitSpell": "FireSpiritBurn_DEF", "HitSpellLevel": 1 }));
        p["small_ball"] = entity(json!({ "Speed": 400 }));
        p["big_ball"] = entity(json!({ "Speed": 600 }));
    }
}

fn castle(troops: &str) -> Value {
    json!({ "defId": "clan-castle", "x": 20, "y": 20, "troops": troops })
}

fn deploy(troop: &str, x: f64, y: f64) -> Value {
    json!({ "type": "deploy", "tick": 0, "troop": troop, "x": x, "y": y })
}

fn start(data: &GameData, objects: Value, plan: Value) -> Battle {
    battle(data, objects, plan)
}

/// Indices of the defending units of a name.
fn named(b: &Battle, name: &str) -> Vec<usize> {
    (0..b.defenders.len()).filter(|&d| b.defenders[d].spec.name == name).collect()
}

/// The hit point drops of attacking unit `t`, one entry per tick it lost any, as (tick, loss), up to tick `end`.
fn drops(b: &mut Battle, t: usize, end: i64) -> Vec<(i64, i64)> {
    let mut out = Vec::new();
    while b.tick < end && !b.finished() {
        if t >= b.troops.len() {
            b.step();
            continue;
        }
        let before = b.troops[t].hp;
        let tick = b.tick;
        b.step();
        if b.troops[t].hp < before {
            out.push((tick, before - b.troops[t].hp));
        }
    }
    out
}

fn defender_died(b: &Battle, name: &str) -> Vec<i64> {
    b.events.iter().filter_map(|e| match e {
        Event::DefenderDied { tick, unit, .. } if unit == name => Some(*tick),
        _ => None,
    }).collect()
}

// ---- D3: Clan Castle troops jump walls ----

#[test]
fn clan_castle_troops_jump_walls_when_the_global_allows() {
    // A closed ring of walls round the castle; the Dummy outside it, 9.5 tiles from the castle's centre (inside the
    // 13-tile castle radius), wakes the Brute.
    let mut objects = vec![castle("1x100")];
    let ring: std::collections::BTreeSet<(i64, i64)> = (18..=25).flat_map(|k| [(k, 18), (k, 25), (18, k), (25, k)]).collect();
    for (x, y) in ring {
        objects.push(json!({ "defId": "wall", "x": x, "y": y }));
    }
    let run = |jump: bool| {
        let data = fixture(jump);
        let mut b = start(&data, Value::Array(objects.clone()), json!({ "actions": [deploy("Dummy", 21.5, 12.0)] }));
        step_to(&mut b, 900);
        let walls_whole = b.buildings.iter().filter(|w| w.spec.is_wall()).all(|w| w.alive && w.hp == 100_000);
        (b.troops[0].hp, walls_whole, b.defenders[0].jumps())
    };
    // Jumping: the Brute crosses the ring without breaking a wall and hits the Dummy, 100 DPS x 1000 ms / 10 = 10000
    // a hit.
    let (hp, walls_whole, jumps) = run(true);
    assert!(jumps && walls_whole);
    assert!(hp < DUMMY_HP && (DUMMY_HP - hp) % 10_000 == 0, "dummy at {hp}");
    // Without the global the ring shuts the Brute in.
    let (hp, walls_whole, jumps) = run(false);
    assert!(!jumps && walls_whole);
    assert_eq!(hp, DUMMY_HP);
}

// ---- T03/D8: row summons, and units a Clan Castle troop puts down ----

#[test]
fn a_castle_witch_summons_skeletons_on_its_cooldown_up_to_the_limit() {
    let data = fixture(true);
    // The Air Dummy wakes the castle; Witch and skeletons only hit the ground, so they stay home.
    let mut b = start(&data, json!([castle("1x103")]), json!({ "actions": [deploy("Air Dummy", 21.5, 12.0)] }));
    let skeletons = |b: &Battle| named(b, "Skeleton").len();
    // The Witch comes at tick 0 and summons at once (no SummonDelay), then every 7000 ms = 437 ticks: 5, 10, 15, then
    // one more, the SummonLimit of 16.
    step_to(&mut b, 1);
    assert_eq!(skeletons(&b), 5);
    step_to(&mut b, 437);
    assert_eq!(skeletons(&b), 5);
    step_to(&mut b, 438);
    assert_eq!(skeletons(&b), 10);
    step_to(&mut b, 875);
    assert_eq!(skeletons(&b), 15);
    step_to(&mut b, 1312);
    assert_eq!(skeletons(&b), 16);
    step_to(&mut b, 1749);
    assert_eq!(skeletons(&b), 16);
    // SecondarySpawnDist 150 = 768 units, evenly round the Witch at the castle's centre: the first at angle 0.
    let first = named(&b, "Skeleton")[0];
    assert_eq!(b.defenders[first].pos, Pos { x: CC.x + 768, y: CC.y });
    // The skeletons are Clan Castle troops: they jump walls as the Witch does, and the Witch is their owner.
    let witch = named(&b, "Witch")[0];
    let s = &b.defenders[first];
    assert_eq!((s.role, s.jumps(), s.owner()), (DefenderRole::ClanCastle, true, Some(witch)));
}

#[test]
fn skeletons_a_castle_witch_puts_down_stand_idle_first() {
    let data = fixture(true);
    // A ground Dummy 3.5 tiles from the castle: the skeletons go for it once SpawnIdle 500 ms = 31 ticks is over.
    let mut b = start(&data, json!([castle("1x103")]), json!({ "actions": [deploy("Dummy", 21.5, 18.0)] }));
    step_to(&mut b, 1);
    let first = named(&b, "Skeleton")[0];
    let spot = b.defenders[first].pos;
    assert_eq!((spot, b.defenders[first].appears), (Pos { x: CC.x + 768, y: CC.y }, Some(0)));
    step_to(&mut b, 31);
    assert_eq!(b.defenders[first].pos, spot, "it moved inside its SpawnIdle");
    step_to(&mut b, 32);
    assert_ne!(b.defenders[first].pos, spot, "it stood past its SpawnIdle");
}

#[test]
fn a_castle_furnace_puts_its_firemites_down_and_wears_out() {
    let data = fixture(true);
    let mut b = start(&data, json!([castle("1x104")]), json!({ "actions": [deploy("Air Dummy", 21.5, 12.0)] }));
    let furnace = 0;
    let mites = |b: &Battle| named(b, "Firemite Spawn_DEF").len();
    // One firemite every AttackSpeed 800 ms = 50 ticks from tick 0, BunkerTroopCount1 = 3 in all.
    step_to(&mut b, 1);
    assert_eq!(mites(&b), 1);
    step_to(&mut b, 50);
    assert_eq!(mites(&b), 1);
    step_to(&mut b, 51);
    assert_eq!(mites(&b), 2);
    step_to(&mut b, 101);
    assert_eq!(mites(&b), 3);
    step_to(&mut b, 400);
    assert_eq!(mites(&b), 3);
    // 1800 HP worn away over BunkerDegenerationTime 60000 ms = 3750 ticks: 180000 x 399 / 3750 = 19152 gone after
    // tick 399. It does not attack (a bunker).
    assert_eq!(b.defenders[furnace].hp, 180_000 - 180_000 * 399 / 3750);
    assert!(b.defenders[furnace].spec.weapon.is_none());
    step_to(&mut b, 3752);
    assert_eq!(defender_died(&b, "Furnace_DEF"), vec![3750]);
}

#[test]
fn a_firemite_jumps_once_hits_and_burns_then_is_spent() {
    let data = fixture(true);
    let mut b = start(&data, json!([castle("1x107")]), json!({ "actions": [deploy("Dummy", 21.5, 18.0)] }));
    let lost = drops(&mut b, 0, 1200);
    let spent = defender_died(&b, "Firemite Spawn_DEF");
    assert_eq!(spent.len(), 1, "{spent:?}");
    // The shot: 80 DPS x 1000 ms / 10 = 8000; the burn where it lands: PoisonDPS 145 x 400 ms / 10 = 5800 a pulse,
    // 25 pulses 25 ticks apart, the first on landing.
    let (land, first) = lost[0];
    assert!(land > spent[0], "the shot left when the firemite was spent and lands later");
    assert_eq!(first, 8000 + 5800);
    assert!(lost[1..].iter().enumerate().all(|(k, &(t, d))| d == 5800 && t == land + 25 * (k as i64 + 1)), "{lost:?}");
    let total: i64 = lost.iter().map(|d| d.1).sum();
    assert_eq!(total, 8000 + 25 * 5800);
}

// ---- T03: PreferHeroes, HeroDamageMultiplier, HeadhunterPoison ----

#[test]
fn a_castle_headhunter_takes_heroes_first_four_times_as_hard_and_poisons_them() {
    let data = fixture(true);
    // The Dummy, 3.5 tiles from the castle, is far nearer than the King, 11.5 tiles away.
    let mut b = start(&data, json!([castle("1x101")]), json!({
        "army": { "heroes": [{ "name": "King" }] },
        "actions": [deploy("Dummy", 21.5, 18.0), { "type": "deploy_hero", "tick": 0, "hero": "King", "x": 21.5, "y": 33.0 }]
    }));
    b.step();
    let king = b.hero_unit("King").unwrap();
    let lost = drops(&mut b, king, 3000);
    assert!(!b.troops[king].alive, "the King outlived the Headhunter");
    // 135 DPS x 600 ms / 10 = 8100 a hit, x HeroDamageMultiplier 400 / 100 = 32400 on a hero. HeadhunterPoison
    // (HunterPoison: PoisonDPS 300, 300 x 16 / 10 = 480 a tick, x HeroDamageMultiplier 5 / 100 = 24 on a hero) ticks
    // from the tick after a hit lands.
    assert_eq!(lost[0].1, 32400, "{lost:?}");
    assert!(lost.iter().all(|&(_, d)| d == 24 || d == 32400 + 24 || d == 32400), "{lost:?}");
    assert!(lost.windows(2).all(|w| w[1].0 == w[0].0 + 1 || w[1].1 > 24), "the poison stopped between hits: {lost:?}");
    let king_died = b.events.iter().find_map(|e| match e {
        Event::TroopDied { tick, id, .. } if *id == king => Some(*tick),
        _ => None,
    }).unwrap();
    // Not a scratch on the nearer Dummy while the King lived.
    let mut b2 = start(&data, json!([castle("1x101")]), json!({
        "army": { "heroes": [{ "name": "King" }] },
        "actions": [deploy("Dummy", 21.5, 18.0), { "type": "deploy_hero", "tick": 0, "hero": "King", "x": 21.5, "y": 33.0 }]
    }));
    let dummy = drops(&mut b2, 0, king_died + 1);
    assert!(dummy.is_empty(), "the Headhunter hit the Dummy before the King fell: {dummy:?}");
    // Then the Dummy: 8100 a hit, poison 480 a tick.
    let dummy = drops(&mut b2, 0, king_died + 400);
    assert!(dummy.iter().any(|d| d.1 == 8100) && dummy.iter().all(|&(_, d)| [480, 8100, 8580].contains(&d)), "{dummy:?}");
}

// ---- D6: frost on hit, freeze on death ----

#[test]
fn a_castle_ice_golem_frosts_what_it_hits_and_freezes_round_where_it_falls() {
    let data = fixture(true);
    let mut b = start(&data, json!([castle("1x102")]), json!({
        "army": { "spells": { "Lightning": 1 } },
        "actions": [deploy("Dummy", 21.5, 18.0)]
    }));
    // The castle's Ice Golem is the Defensive Ice Golem (DefensiveTroop), at the troop's level.
    let golem = named(&b, "Defensive Ice Golem")[0];
    let lost = drops(&mut b, 0, 600);
    // 56 DPS x 2000 ms / 10 = 11200 a hit; FrostOnHitPercent 50 for 2000 ms = 125 ticks from the hit.
    let (land, d) = lost[0];
    assert_eq!(d, 11200);
    let frost = b.troops[0].status().unwrap().frost;
    let last = lost.last().unwrap().0;
    assert_eq!(frost, Timed::new(50, last + 125), "first hit at {land}, last at {last}");
    // Lightning (1000 damage) on the golem (900 HP): IceGolemOnDeathDEF casts IceGolemFreeze_DEF where it fell, its one
    // pulse HitTimeMS 400 ms = 25 ticks later: 3250 ms = 203 ticks at the centre down to 2681 ms = 167 at the
    // 550 = 2816-unit edge.
    let at = b.defenders[golem].pos;
    let now = b.tick;
    b.schedule(&data, &plan(json!({ "actions": [{ "type": "cast", "tick": now, "spell": "Lightning",
        "x": at.x as f64 / 512.0, "y": at.y as f64 / 512.0 }] }))).unwrap();
    step_to(&mut b, now + 60);
    let fell = defender_died(&b, "Defensive Ice Golem");
    assert_eq!(fell.len(), 1);
    let dist = isqrt(dist2(b.defenders[golem].pos, b.troops[0].pos));
    assert!(dist <= 2816);
    let frozen = b.troops[0].status().unwrap().frozen_until;
    assert_eq!(frozen, fell[0] + 25 + 203 - 36 * dist / 2816);
}

// ---- D7: hounds leave pups ----

#[test]
fn a_castle_lava_hound_leaves_its_pups_on_a_ring_where_it_falls() {
    let data = fixture(true);
    let mut b = start(&data, json!([castle("1x105")]), json!({
        "army": { "spells": { "Lightning": 1 } },
        "actions": [deploy("Dummy", 21.5, 9.0), { "type": "cast", "tick": 3, "spell": "Lightning", "x": 21.5, "y": 21.5 }]
    }));
    step_to(&mut b, 4);
    let hound = named(&b, "Defensive Lava Hound")[0];
    let fell = defender_died(&b, "Defensive Lava Hound");
    assert_eq!(fell, vec![3]);
    // SecondaryTroopCnt 3 at SecondarySpawnDist 350 = 1792 units, at 0, 120 and 240 degrees.
    let p = b.defenders[hound].pos;
    let pups: Vec<Pos> = named(&b, "Lava Pup").into_iter().map(|d| b.defenders[d].pos).collect();
    assert_eq!(pups, vec![
        Pos { x: p.x + 1792, y: p.y },
        Pos { x: p.x - 896, y: p.y + 1552 },
        Pos { x: p.x - 896, y: p.y - 1552 },
    ]);
    let pup = named(&b, "Lava Pup")[0];
    assert_eq!((b.defenders[pup].owner(), b.defenders[pup].appears, b.defenders[pup].role), (Some(hound), Some(3), DefenderRole::ClanCastle));
}

#[test]
fn a_castle_meteor_golem_becomes_its_meteormite_on_its_one_throw() {
    let data = fixture(true);
    // The Sniper (10-tile range) hits the golem on its way; the golem throws from 5 tiles.
    let mut b = start(&data, json!([castle("1x106")]), json!({ "actions": [deploy("Sniper", 21.5, 10.0)] }));
    let golem = named(&b, "Defensive Meteor Golem")[0];
    let mut lost = Vec::new();
    while named(&b, "Defensive Meteormite").is_empty() && b.tick < 1500 {
        let next = b.tick + 1;
        lost.extend(drops(&mut b, 0, next));
    }
    let mite = named(&b, "Defensive Meteormite");
    assert_eq!(mite.len(), 1);
    let (g, m) = (&b.defenders[golem], &b.defenders[mite[0]]);
    assert!(!g.alive && g.hp > 0 && g.hp < 1_600_000, "golem at {}", g.hp);
    // InheritHealthPercentage: 8000 HP times the golem's share left, where the golem stood.
    assert_eq!(m.hp, 800_000 * g.hp / 1_600_000);
    assert_eq!((m.owner(), m.pos), (Some(golem), g.pos));
    assert_eq!(defender_died(&b, "Defensive Meteor Golem").len(), 1);
    // The meteor: 550 DPS x 1000 ms / 10 = 55000 on the Sniper, landing as the golem goes.
    assert_eq!(lost.iter().map(|d| d.1).collect::<Vec<_>>(), vec![55_000]);
}

// ---- D12: the Smasher ----

#[test]
fn the_smasher_hits_harder_once_its_town_hall_falls() {
    let data = fixture(true);
    // The Dummy 8 tiles from the hall's centre (22, 22) wakes the Smasher (12 tiles); Lightning takes the hall's
    // 1000 HP at tick 500. A far castle keeps the battle going once the hall is down.
    let objects = json!([{ "defId": "guarded-hall", "x": 20, "y": 20, "mode": "MeleeAreaaaa" }, { "defId": "clan-castle", "x": 40, "y": 40 }]);
    let mut b = start(&data, objects, json!({
        "army": { "spells": { "Lightning": 1 } },
        "actions": [deploy("Dummy", 22.0, 14.0), { "type": "cast", "tick": 500, "spell": "Lightning", "x": 22.0, "y": 22.0 }]
    }));
    let lost = drops(&mut b, 0, 1500);
    let fell = b.events.iter().find_map(|e| if let Event::Destroyed { tick, .. } = e { Some(*tick) } else { None }).unwrap();
    assert_eq!(fell, 500);
    // 700 DPS x 1800 ms / 10 = 126000 a hit; BoostDamagePercentage 60 after: 201600.
    let before: Vec<_> = lost.iter().filter(|d| d.0 <= fell).collect();
    let after: Vec<_> = lost.iter().filter(|d| d.0 > fell).collect();
    assert!(!before.is_empty() && before.iter().all(|d| d.1 == 126_000), "{before:?}");
    assert!(!after.is_empty() && after.iter().all(|d| d.1 == 201_600), "{after:?}");
}

#[test]
fn the_smasher_falling_rages_the_defending_units_round_it() {
    let data = data_with_smasher_hp(900);
    // Castle at (26, 20), hall at (20, 20) with 1000000 HP; the Dummy near both wakes the Brute and the Smasher, and
    // Lightning on the Dummy at tick 450 kills the Smasher (900 HP) standing by it.
    let objects = json!([
        { "defId": "guarded-hall", "x": 20, "y": 20, "mode": "MeleeAreaaaa" },
        { "defId": "clan-castle", "x": 26, "y": 20, "troops": "1x100" }
    ]);
    let mut b = start(&data, objects,
        json!({
            "army": { "spells": { "Lightning": 1 } },
            "actions": [deploy("Dummy", 24.5, 14.0), { "type": "cast", "tick": 450, "spell": "Lightning", "x": 24.5, "y": 14.0 }]
        }));
    let lost = drops(&mut b, 0, 1000);
    let fell = defender_died(&b, "Smasher");
    assert_eq!(fell, vec![450]);
    let brute = named(&b, "Brute")[0];
    assert!(b.defenders[brute].alive);
    // The Brute's 10000 a hit before; SmasherRageArea pulses from 450 + 25 ticks (HitTimeMS 400), DamageBoostPercent 60:
    // 16000 a hit while it lasts (60 pulses 18 ticks apart, each held 1000 ms = 62 ticks).
    assert!(lost.iter().any(|d| d.0 < 450 && d.1 == 10_000), "{lost:?}");
    let raged: Vec<_> = lost.iter().filter(|d| d.0 > 475).collect();
    assert!(!raged.is_empty() && raged.iter().all(|d| d.1 == 16_000), "{raged:?}");
}

fn data_with_smasher_hp(hp: i64) -> GameData {
    let mut data = fixture_value(true);
    data["referenced"]["characters"]["Smasher"]["levels"][0]["Hitpoints"] = json!(hp);
    data["buildings"]["Guarded Hall"]["levels"][0]["Hitpoints"] = json!(1_000_000);
    GameData::from_value(data).unwrap()
}

#[test]
fn guardians_warn_only_for_what_they_leave_out() {
    let data = fixture(true);
    // One hall houses the default Longshot, the other the Smasher by mode (rules::ONE_GUARDIAN_PER_TOWN_HALL).
    let halls = json!([{ "defId": "guarded-hall", "x": 20, "y": 20 }, { "defId": "guarded-hall", "x": 30, "y": 30, "mode": "smasher" },
        castle("1x110")]);
    let b = start(&data, halls, json!([]));
    let guardians: Vec<&str> = b.defenders.iter().filter(|d| d.role == DefenderRole::Guardian).map(|d| d.spec.name.as_str()).collect();
    assert_eq!(guardians, ["Longshot", "Smasher"]);
    // The Longshot's RangedGuardianAbility has no effect columns: nothing is left out. The Smasher's two run.
    assert!(!b.warnings.iter().any(|w| w.contains("Longshot") || w.contains("Smasher")), "{:?}", b.warnings);
    assert!(b.warnings.contains(&"not simulated: Trickster ability TrickAbility (IsPlaceholder: behaviour in client code) (1x)".to_string()),
        "{:?}", b.warnings);
}

// ---- HERO-5: a banner hero's own ability ----

#[test]
fn a_banner_dragon_duke_rages_while_alone() {
    let run = |troops: Option<&str>| {
        let data = fixture(true);
        let mut objects = vec![json!({ "defId": "hero-banner", "x": 20, "y": 20, "mode": "duke" })];
        if let Some(t) = troops {
            objects.push(json!({ "defId": "clan-castle", "x": 22, "y": 20, "troops": t }));
        }
        let mut b = start(&data, Value::Array(objects), json!({ "actions": [deploy("Dummy", 21.0, 17.0)] }));
        let lost = drops(&mut b, 0, 400);
        (lost, b.warnings.clone())
    };
    // Alone: 400 DPS x 1200 ms / 10 = 48000, BoostDamagePercentage 100: 96000 a hit; AttackSpeed 1200 ms = 75 ticks
    // shortened by BoostAttackSpeedPercentage 50: 75 x 100 / 150 = 50 ticks.
    let (lost, warnings) = run(None);
    assert!(lost.len() >= 3 && lost.iter().all(|d| d.1 == 96_000), "{lost:?}");
    assert!(lost.windows(2).all(|w| w[1].0 - w[0].0 == 50), "{lost:?}");
    // TargetKilledCooldownTimer is left out; the heal behind the ability button never fires on defense; the hero's
    // level and equipment come from no layout.
    assert!(warnings.contains(&"not simulated: Duke ability DukeRage TargetKilledCooldownTimer (1x)".to_string()), "{warnings:?}");
    assert!(warnings.iter().any(|w| w.starts_with("not simulated: Duke equipment on defense")), "{warnings:?}");
    assert!(!warnings.iter().any(|w| w.contains("DukeHeal")), "{warnings:?}");
    // With a Brute from a castle beside it (not its own unit) the Duke is not alone: 48000 every 75 ticks.
    let (lost, _) = run(Some("1x100"));
    assert!(lost.iter().filter(|d| d.1 >= 48_000).count() >= 3, "{lost:?}");
    assert!(lost.iter().all(|d| [10_000, 48_000, 58_000].contains(&d.1)), "{lost:?}");
}

// ---- T03: abilities that change range, projectile and speed ----

#[test]
fn a_castle_super_minion_opens_with_three_long_range_shots() {
    let data = fixture(true);
    // The Dummy 8 tiles (4096 units) from the castle: inside the ability's AttackRange 975 (4992 units), outside the
    // minion's own 350 (1792).
    let mut b = start(&data, json!([castle("1x109")]), json!({ "actions": [deploy("Dummy", 21.5, 13.5)] }));
    let sm = named(&b, "Defensive Super Minion")[0];
    // In range at tick 0, first shot after AttackSpeed 1000 ms = 62 ticks, then every 62; big_ball at Speed 600 = 3072
    // units/s flies 4096 x 60 / 3072 = 80 ticks: hits land at 142, 204, 266, 415 DPS x 1000 / 10 = 41500 each.
    let mut lost = drops(&mut b, 0, 187);
    assert_eq!(b.defenders[sm].pos, CC, "it shot three times from home");
    lost.extend(drops(&mut b, 0, 267));
    assert_eq!(lost, vec![(142, 41_500), (204, 41_500), (266, 41_500)]);
    // DeactivateAfterNumberOfHits 3: back to 350, it closes in before the fourth.
    step_to(&mut b, 600);
    assert!(isqrt(dist2(b.defenders[sm].pos, b.troops[0].pos)) <= 1792);
}

#[test]
fn a_castle_rocket_balloon_speeds_off_for_four_seconds() {
    let data = fixture(true);
    let mut b = start(&data, json!([castle("1x108")]), json!({ "actions": [deploy("Dummy", 21.5, 9.0)] }));
    // Speed 300 = 1536 units/s plus SpeedBoost 318 = 1628 (table units): 3164 units in the first 60 ticks, straight at
    // the Dummy 12.5 tiles north.
    step_to(&mut b, 60);
    assert_eq!(b.defenders[0].pos, Pos { x: CC.x, y: CC.y - 3164 });
}
