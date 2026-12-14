//! Summons track on synthetic rows: ability waves and patterns, given abilities, per-damage spawns, spell summons,
//! Clone (stacked casts too), Recall and deploy_recalled (a recalled spawner too), Revive, a chained Totem that wears
//! down and both layers' defenses target, units left where a unit dies, a building preferred by name, a repeating
//! damage-taken trigger, and healers (summoned and trained).

mod common;

use cocsim::battle::{Battle, Plan, UnitKind};
use cocsim::data::GameData;
use common::*;
use serde_json::{json, Value};

/// The King's spot in tests/core.rs: 8.5 tiles from the Archer Tower, shot from tick 0 every 31 ticks (7250 a shot).
const NEAR_TOWER: (f64, f64) = (11.5, 3.0);

fn tower() -> Value {
    json!([{ "defId": "archer-tower", "x": 10, "y": 10 }])
}

fn mine() -> Value {
    json!([{ "defId": "gold-mine", "x": 20, "y": 20 }])
}

/// The fixture plus the rows these tests use. Every number is made up.
fn rows() -> GameData {
    data_with(|v| {
        v["buildings"]["Air Tower"] = entity(json!({ "BuildingClass": "Defense", "Width": 3, "BuildingW": 2, "Hitpoints": 1800,
            "DPS": 145, "AttackSpeed": 500, "AttackRange": 1000, "GroundTargets": false, "AirTargets": true }));
        let troops = &mut v["troops"];
        troops["Yeti"] = entity(json!({ "Hitpoints": 100, "DPS": 10, "AttackSpeed": 1000, "AttackRange": 100, "Speed": 0,
            "HousingSpace": 5, "SpecialAbilities": "YetiMites", "SpecialAbilitiesLevel": "1" }));
        troops["Post"] = entity(json!({ "Hitpoints": 100, "DPS": 0, "AttackSpeed": 1000, "AttackRange": 100, "Speed": 0, "HousingSpace": 1 }));
        troops["Dummy"] = entity(json!({ "Hitpoints": 1000, "DPS": 0, "AttackSpeed": 1000, "AttackRange": 100, "Speed": 0, "HousingSpace": 1 }));
        troops["Pod"] = entity(json!({ "Hitpoints": 100, "DPS": 0, "AttackSpeed": 1000, "AttackRange": 100, "Speed": 0, "HousingSpace": 1,
            "SecondaryTroop": "Barbarian", "SecondaryTroopCnt": 3, "SecondarySpawnDist": 100 }));
        troops["Totem"] = entity(json!({ "Hitpoints": 100, "DPS": 0, "AttackSpeed": 1000, "AttackRange": 100, "Speed": 0, "HousingSpace": 1,
            "LoseHpPerTick": 10, "LoseHpInterval": 160, "TargetableByGroundAndAir": true }));
        troops["Medic"] = entity(json!({ "Hitpoints": 100, "DPS": -50, "AttackSpeed": 1000, "AttackRange": 300, "DamageRadius": 100,
            "HeroDamageMultiplier": 50, "Speed": 0, "HousingSpace": 1, "IsFlying": true }));
        troops["Launcher"] = entity(json!({ "Hitpoints": 1000, "DPS": -50, "AttackSpeed": 1000, "AttackRange": 300, "Speed": 0,
            "HousingSpace": 1, "ProductionBuilding": "Siege Workshop" }));
        troops["Floater"] = entity(json!({ "Hitpoints": 100, "DPS": 10, "AttackSpeed": 1000, "AttackRange": 100, "Speed": 200,
            "HousingSpace": 1, "IsFlying": true, "PreferedTargetBuilding": "Air Tower" }));
        v["heroes"]["King"]["levels"][0]["SpecialAbilities"] = json!("KingHum");
        v["heroes"]["King"]["levels"][0]["SpecialAbilitiesLevel"] = json!("1");
        v["heroes"]["Statue"] = entity(json!({ "RequiredHeroTavernLevel": 1, "Hitpoints": 100, "DPS": 10, "AttackSpeed": 1000,
            "AttackRange": 100, "Speed": 0, "HousingSpace": 25, "ItemSlotCount": 2 }));
        v["heroes"]["Bulwark"] = entity(json!({ "RequiredHeroTavernLevel": 1, "Hitpoints": 1000, "DPS": 10, "AttackSpeed": 1000,
            "AttackRange": 100, "Speed": 0, "HousingSpace": 25, "ItemSlotCount": 2 }));
        v["buildings"]["Cannon"] = entity(json!({ "BuildingClass": "Defense", "Width": 3, "BuildingW": 2, "Hitpoints": 1800,
            "DPS": 145, "AttackSpeed": 500, "AttackRange": 1000, "GroundTargets": true, "AirTargets": false }));
        let eq = &mut v["equipment"];
        let piece = |hero: &str, ability: &str| entity(json!({ "AllowedCharacters": format!("{hero};"), "RequiredBlacksmithLevel": 1,
            "MainAbilities": ability, "MainAbilityLevels": "1" }));
        eq["Drum"] = piece("King", "KingWaves");
        eq["Mirror"] = piece("King", "KingMirror");
        eq["Bracelet"] = piece("King", "SnakeShed");
        eq["Ring"] = piece("Statue", "RingSummon");
        eq["Arrow"] = piece("Statue", "ArrowSummon");
        eq["Nurse"] = piece("Bulwark", "NurseSummon");
        let sa = &mut v["referenced"]["special_abilities"];
        sa["KingHum"] = entity(json!({ "ActiveAfterTime": 100000, "DeactivateAfterTime": 1 }));
        sa["KingWaves"] = entity(json!({ "ActiveAfterPlayerInput": true, "MaxActivations": 1, "DeactivateAfterTime": 1,
            "SpawnedTroop": "Barbarian", "TroopCount": 5, "SpawnnedTroopsPerHit": 2, "SpawnDelayBetweenHitsMS": 160 }));
        sa["KingMirror"] = entity(json!({ "ActiveAfterPlayerInput": true, "MaxActivations": 1, "DeactivateAfterTime": 1,
            "SpawnedTroop": "King", "TroopCount": 2, "SpawnnedTroopsPerHit": 2, "SpawnPattern": "SemiCircleBehind",
            "CopySpawnnedTroopLevelFromAvatar": true, "GiveAbilityToSpawnedTroop": true, "GivenAbility": "MirrorLife", "GivenAbilityLevel": 1 }));
        sa["MirrorLife"] = entity(json!({ "HealthOverride": 321, "DPS": 77, "AttackSpeed": 500, "DeactivateAfterTime": 3200,
            "DisableDefaultEquipment": true, "SelfDestruct": true }));
        sa["RingSummon"] = entity(json!({ "ActiveAfterPlayerInput": true, "MaxActivations": 1, "DeactivateAfterTime": 1,
            "SpawnedTroop": "Post", "TroopCount": 3, "SpawnnedTroopsPerHit": 3, "SpawnPattern": "SemiCircleInFront" }));
        sa["ArrowSummon"] = entity(json!({ "ActiveAfterPlayerInput": true, "MaxActivations": 1, "DeactivateAfterTime": 1,
            "SpawnedTroop": "Post", "TroopCount": 1, "SpawnPattern": "InFront" }));
        sa["NurseSummon"] = entity(json!({ "ActiveAfterPlayerInput": true, "MaxActivations": 1, "DeactivateAfterTime": 1,
            "SpawnedTroop": "Medic", "TroopCount": 1 }));
        sa["YetiMites"] = entity(json!({ "SpawnedTroop": "Barbarian", "TroopCount": 4, "SpawnnedTroopsPerDamage": 30,
            "SpawnRemainingTroopsOnDeath": true, "DeactivateWhenAllSpawnsDone": true }));
        sa["SnakeShed"] = entity(json!({ "ActiveAfterTakingDamage": 30, "MaxActivations": 3, "SelfSpell": "SnakeSpawn", "SelfSpellLevel": 1 }));
        let spells = &mut v["spells"];
        spells["Clone"] = entity(json!({ "HousingSpace": 1, "HitTimeMS": 0, "Radius": 500, "NumberOfHits": 3, "TimeBetweenHitsMS": 160,
            "DuplicateHousing": 3, "DuplicateLifetime": 1600 }));
        spells["Recall"] = entity(json!({ "HousingSpace": 1, "HitTimeMS": 0, "Radius": 500, "NumberOfHits": 1, "TimeBetweenHitsMS": 100,
            "RecallHousing": 2 }));
        spells["Big Recall"] = entity(json!({ "HousingSpace": 1, "HitTimeMS": 0, "Radius": 500, "NumberOfHits": 1, "TimeBetweenHitsMS": 100,
            "RecallHousing": 10 }));
        spells["Revive"] = entity(json!({ "HousingSpace": 1, "HitTimeMS": 0, "Radius": 0, "NumberOfHits": 1, "TimeBetweenHitsMS": 100,
            "ResurrectHitpointPercentage": 50, "TargetingRadius": 300, "TargetedProjectile": "ReviveShot" }));
        spells["Bats"] = entity(json!({ "HousingSpace": 1, "HitTimeMS": 0, "Radius": 300, "NumberOfHits": 1, "TimeBetweenHitsMS": 100,
            "SummonTroop": "Post", "UnitsToSpawn": 5, "SpawnFirstGroupSize": 2, "SpawnDuration": 480 }));
        spells["Pods"] = entity(json!({ "HousingSpace": 1, "HitTimeMS": 0, "Radius": 100, "NumberOfHits": 1, "TimeBetweenHitsMS": 100,
            "SummonTroop": "Pod", "UnitsToSpawn": 1 }));
        spells["Floaters"] = entity(json!({ "HousingSpace": 1, "HitTimeMS": 0, "Radius": 100, "NumberOfHits": 1, "TimeBetweenHitsMS": 100,
            "SummonTroop": "Floater", "UnitsToSpawn": 1 }));
        spells["Totem Drop"] = entity(json!({ "HousingSpace": 1, "HitTimeMS": 0, "Radius": 500, "NumberOfHits": 1, "TimeBetweenHitsMS": 100,
            "ChainSpell": "TotemSummon", "ChainSpellLevel": 1 }));
        let rs = &mut v["referenced"]["spells"];
        rs["TotemSummon"] = entity(json!({ "HitTimeMS": 0, "Radius": 100, "NumberOfHits": 1, "TimeBetweenHitsMS": 100,
            "SummonTroop": "Totem", "UnitsToSpawn": 1 }));
        rs["SnakeSpawn"] = entity(json!({ "HitTimeMS": 0, "Radius": 100, "NumberOfHits": 1, "TimeBetweenHitsMS": 100,
            "SummonTroop": "Barbarian", "UnitsToSpawn": 1, "SpawnFirstGroupSize": 1 }));
        v["referenced"]["projectiles"]["ReviveShot"] = entity(json!({ "FixedTravelTime": 160, "Speed": 500 }));
    })
}

fn ticks(b: &Battle, troop: &str) -> Vec<i64> {
    deployed(&b.events, troop).into_iter().map(|d| d.0).collect()
}

fn owner(b: &Battle, i: usize) -> Option<usize> {
    match b.troops[i].kind() {
        Some(UnitKind::Summon { owner, .. }) => *owner,
        other => panic!("troop {i} is not a summon: {other:?}"),
    }
}

#[test]
fn an_ability_spawns_its_troops_in_waves() {
    let data = rows();
    let mut b = battle(&data, mine(), json!({
        "army": { "heroes": [{ "name": "King", "equipment": ["Drum"] }] },
        "actions": [
            { "type": "deploy_hero", "tick": 0, "hero": "King", "x": 5.0, "y": 5.0 },
            { "type": "ability", "hero": "King", "tick": 5 }
        ]
    }));
    step_to(&mut b, 40);
    // TroopCount 5, 2 per wave, 160 ms (10 ticks) apart from the press at tick 5: 2 at 5, 2 at 15, the last at 25.
    assert_eq!(ticks(&b, "Barbarian"), vec![5, 5, 15, 15, 25]);
    for (_, i) in deployed(&b.events, "Barbarian") {
        assert_eq!(owner(&b, i), Some(0));
    }
}

#[test]
fn spawn_patterns_place_units_ahead_of_the_summoner() {
    let data = rows();
    let mut b = battle(&data, mine(), json!({
        "army": { "heroes": [{ "name": "Statue", "equipment": ["Ring", "Arrow"] }] },
        "actions": [
            { "type": "deploy_hero", "tick": 0, "hero": "Statue", "x": 5.0, "y": 5.0 },
            { "type": "ability", "hero": "Statue", "tick": 3 }
        ]
    }));
    step_to(&mut b, 4);
    let me = b.troops[0].pos;
    let center = b.buildings[b.troops[0].target.expect("the Statue has a target")].center;
    let (dx, dy) = ((center.x - me.x) as f64, (center.y - me.y) as f64);
    let len = dx.hypot(dy);
    let (fx, fy) = (dx / len, dy / len);
    // One tile (512) ahead: SemiCircleInFront puts 3 at -60, 0 and +60 degrees from straight ahead, InFront 1 straight ahead.
    let at = |deg: f64| {
        let (s, c) = deg.to_radians().sin_cos();
        ((me.x as f64 + (fx * c - fy * s) * 512.0).round() as i64, (me.y as f64 + (fx * s + fy * c) * 512.0).round() as i64)
    };
    let posts: Vec<(i64, i64)> = deployed(&b.events, "Post").into_iter().map(|(_, i)| (b.troops[i].pos.x, b.troops[i].pos.y)).collect();
    assert_eq!(posts, vec![at(-60.0), at(0.0), at(60.0), at(0.0)]);
}

#[test]
fn a_mirror_copy_is_the_summoner_with_the_given_stats_and_a_lifetime() {
    let data = rows();
    let mut b = battle(&data, mine(), json!({
        "army": { "heroes": [{ "name": "King", "equipment": ["Mirror"] }] },
        "actions": [
            { "type": "deploy_hero", "tick": 0, "hero": "King", "x": 5.0, "y": 5.0 },
            { "type": "ability", "hero": "King", "tick": 5 }
        ]
    }));
    step_to(&mut b, 6);
    let copies: Vec<usize> = deployed(&b.events, "King").into_iter().filter(|d| d.0 == 5).map(|d| d.1).collect();
    assert_eq!(copies.len(), 2);
    for &c in &copies {
        let t = &b.troops[c];
        // The King's own level (2 of the fixture's 3), HealthOverride 321 HP, DPS 77 at 500 ms: 77 * 500 / 10 = 3850 a hit
        // every 31 ticks; the King's own KingHum dropped (DisableDefaultEquipment), only the given ability kept.
        assert_eq!((t.spec.level, t.hp, t.spec.damage, t.spec.interval), (2, 32_100, 3_850, 31));
        let names: Vec<&str> = t.ext.as_ref().unwrap().abilities.iter().map(|a| a.spec.name.as_str()).collect();
        assert_eq!(names, ["MirrorLife"]);
        // Spawned one tile behind the King, 45 degrees off its line to the target (-362 along it), then one tick of
        // walking for both: still well behind.
        let (king, goal) = (b.troops[0].pos, b.buildings[b.troops[0].target.unwrap()].center);
        let (fx, fy) = ((goal.x - king.x) as f64, (goal.y - king.y) as f64);
        let along = ((t.pos.x - king.x) as f64 * fx + (t.pos.y - king.y) as f64 * fy) / fx.hypot(fy);
        assert!(along < -300.0, "{along}");
    }
    let out = {
        step_to(&mut b, 300);
        b.events.clone()
    };
    // SelfDestruct after DeactivateAfterTime 3200 ms (200 ticks): both copies go at 5 + 200 = 205, the King lives on.
    assert_eq!(died(&out, "King"), vec![205, 205]);
    assert!(b.troops[0].alive);
}

#[test]
fn per_damage_spawns_follow_lost_health_and_the_rest_come_at_death() {
    let data = rows();
    let out = run(&data, tower(), json!({
        "army": { "troops": { "Yeti": 1 } },
        "actions": [{ "type": "deploy", "tick": 0, "troop": "Yeti", "x": NEAR_TOWER.0, "y": NEAR_TOWER.1 }]
    }));
    // 100 HP Yeti, one unit per 30 HP lost: the tick-0 shot (72.5) is seen at tick 1, 2 units; the tick-31 shot kills
    // it, and SpawnRemainingTroopsOnDeath brings the other 2 at once.
    assert_eq!(died(&out.events, "Yeti"), vec![31]);
    let at: Vec<i64> = deployed(&out.events, "Barbarian").into_iter().map(|d| d.0).collect();
    assert_eq!(at, vec![1, 1, 31, 31]);
}

#[test]
fn a_summoning_spell_sends_its_first_group_then_the_rest_over_its_duration() {
    let data = rows();
    let mut b = battle(&data, mine(), json!({
        "army": { "spells": { "Bats": 1 } },
        "actions": [{ "type": "cast", "tick": 10, "spell": "Bats", "x": 5.0, "y": 5.0 }]
    }));
    step_to(&mut b, 60);
    // 5 units, 2 at the pulse (tick 10), the other 3 evenly over 480 ms (30 ticks): ticks 20, 30, 40.
    assert_eq!(ticks(&b, "Post"), vec![10, 10, 20, 30, 40]);
}

#[test]
fn clone_copies_the_nearest_units_within_its_housing_once_each() {
    let data = rows();
    let mut b = battle(&data, mine(), json!({
        "army": { "troops": { "Barbarian": 3, "Giant": 1 }, "spells": { "Clone": 1 } },
        "actions": [
            { "type": "deploy", "tick": 0, "troop": "Barbarian", "x": 5.0, "y": 5.0, "count": 2 },
            { "type": "deploy", "tick": 0, "troop": "Giant", "x": 5.0, "y": 5.0 },
            { "type": "cast", "tick": 1, "spell": "Clone", "x": 5.0, "y": 5.0 },
            { "type": "deploy", "tick": 5, "troop": "Barbarian", "x": 5.0, "y": 5.0 }
        ]
    }));
    step_to(&mut b, 200);
    // 3 housing: pulse at tick 1 copies both Barbarians (2), the Giant (5) does not fit; the pulse at 11 copies the
    // Barbarian put down at 5 (1 left); the pulse at 21 has no room. The Giant is never copied.
    assert_eq!(ticks(&b, "Barbarian"), vec![0, 0, 1, 1, 5, 11]);
    assert_eq!(ticks(&b, "Giant"), vec![0]);
    // Copies last DuplicateLifetime 1600 ms (100 ticks).
    assert_eq!(died(&b.events, "Barbarian"), vec![101, 101, 111]);
}

#[test]
fn two_clones_cast_together_each_copy_their_own_housing() {
    let data = rows();
    let mut b = battle(&data, mine(), json!({
        "army": { "troops": { "Barbarian": 6 }, "spells": { "Clone": 2 } },
        "actions": [
            { "type": "deploy", "tick": 0, "troop": "Barbarian", "x": 5.0, "y": 5.0, "count": 6 },
            { "type": "cast", "tick": 1, "spell": "Clone", "x": 5.0, "y": 5.0 },
            { "type": "cast", "tick": 1, "spell": "Clone", "x": 5.0, "y": 5.0 }
        ]
    }));
    step_to(&mut b, 40);
    // Same spot, same tick, 3 housing each: both pulse at tick 1 and each copies 3 Barbarians (the nearest, so the
    // first three, once per cast), 6 copies in all; their later pulses (11, 21) have no room.
    assert_eq!(ticks(&b, "Barbarian"), vec![0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 1, 1]);
}

#[test]
fn recall_takes_units_back_and_deploy_recalled_puts_them_down() {
    let data = rows();
    let p = json!({
        "army": { "troops": { "Barbarian": 3 }, "spells": { "Recall": 1 } },
        "actions": [
            { "type": "deploy", "tick": 0, "troop": "Barbarian", "x": 5.0, "y": 5.0, "count": 3 },
            { "type": "cast", "tick": 1, "spell": "Recall", "x": 5.0, "y": 5.0 },
            { "type": "deploy_recalled", "tick": 20, "x": 6.0, "y": 6.0, "count": 1 },
            { "type": "deploy_recalled", "tick": 30, "x": 6.0, "y": 6.0, "troop": "Giant" }
        ]
    });
    let parsed: Plan = serde_json::from_value(p.clone()).unwrap();
    assert_eq!(serde_json::to_value(&parsed.actions[2]).unwrap(), json!({ "type": "deploy_recalled", "tick": 20, "x": 6.0, "y": 6.0, "count": 1 }));
    let mut b = battle(&data, mine(), p);
    step_to(&mut b, 2);
    // RecallHousing 2: the first two Barbarians (all at the same spot, so by order) leave, unhurt; the third stays.
    assert_eq!(b.troops.iter().map(|t| t.alive).collect::<Vec<_>>(), [false, false, true]);
    assert_eq!(b.recalled(), vec![("Barbarian".to_string(), 31_000), ("Barbarian".to_string(), 31_000)]);
    step_to(&mut b, 40);
    assert_eq!(ticks(&b, "Barbarian"), vec![0, 0, 0, 20]);
    // It comes back with the hit points it left with, as a trained troop again (no summon kind).
    assert_eq!((b.troops[3].hp, b.troops[3].kind().is_some_and(|k| matches!(k, UnitKind::Summon { .. }))), (31_000, false));
    assert_eq!(b.recalled().len(), 1);
    assert!(b.warnings.contains(&"deploy_recalled at tick 30: no recalled Giant troops to deploy".to_string()));
    assert!(died(&b.events, "Barbarian").is_empty());
}

#[test]
fn a_recalled_spawner_does_not_bring_its_units_again() {
    let data = rows();
    let mut b = battle(&data, tower(), json!({
        "army": { "troops": { "Yeti": 1 }, "spells": { "Big Recall": 1 } },
        "actions": [
            { "type": "deploy", "tick": 0, "troop": "Yeti", "x": NEAR_TOWER.0, "y": NEAR_TOWER.1 },
            { "type": "cast", "tick": 5, "spell": "Big Recall", "x": NEAR_TOWER.0, "y": NEAR_TOWER.1 },
            { "type": "deploy_recalled", "tick": 10, "x": 30.0, "y": 30.0 }
        ]
    }));
    step_to(&mut b, 40);
    // The tick-0 shot leaves the 100 HP Yeti 27.5: 72.5 lost is 2 units (one per 30), seen at tick 1. Recalled at 5
    // (housing 5 of 10) and put down at 10 out of the tower's reach with the same 27.5: the same 72.5 lost brings
    // nothing more.
    assert_eq!(ticks(&b, "Yeti"), vec![0, 10]);
    let back = deployed(&b.events, "Yeti")[1].1;
    assert_eq!(b.troops[back].hp, 2_750);
    assert_eq!(ticks(&b, "Barbarian"), vec![1, 1]);
}

#[test]
fn revive_brings_a_fallen_hero_back_with_part_of_its_health() {
    let data = rows();
    let mut b = battle(&data, tower(), json!({
        "army": { "heroes": [{ "name": "Statue" }], "spells": { "Revive": 1 } },
        "actions": [
            { "type": "deploy_hero", "tick": 0, "hero": "Statue", "x": NEAR_TOWER.0, "y": NEAR_TOWER.1 },
            { "type": "cast", "tick": 40, "spell": "Revive", "x": NEAR_TOWER.0, "y": 4.0 }
        ]
    }));
    step_to(&mut b, 50);
    // 100 HP: shots at 0 and 31 kill it. Revive pulses at 40, its shot flies 160 ms (10 ticks): back at 50.
    assert_eq!(died(&b.events, "Statue"), vec![31]);
    b.step();
    assert_eq!(ticks(&b, "Statue"), vec![0, 50]);
    let back = b.heroes()[0].unit.unwrap();
    assert_eq!(back, 1);
    // 50% of 100 HP is less than one 72.5 shot (full health would take two): the tower, reloaded at 31 + 31 = 62,
    // kills it with its next shot.
    assert_eq!(b.troops[back].hp, 5_000);
    step_to(&mut b, 200);
    assert_eq!(died(&b.events, "Statue"), vec![31, 62]);
}

#[test]
fn a_unit_leaves_its_secondary_troops_where_it_dies_unless_its_time_ran_out() {
    let data = rows();
    let out = run(&data, tower(), json!({
        "army": { "spells": { "Pods": 1 } },
        "actions": [{ "type": "cast", "tick": 10, "spell": "Pods", "x": NEAR_TOWER.0, "y": NEAR_TOWER.1 }]
    }));
    // The Pod comes at the pulse, after the defenses acted in tick 10; 100 HP, shots at 11 and 42: dead at 42, and
    // 3 Barbarians on a ring of 1 tile where it fell.
    assert_eq!(died(&out.events, "Pod"), vec![42]);
    assert_eq!(deployed(&out.events, "Barbarian").into_iter().map(|d| d.0).collect::<Vec<_>>(), vec![42, 42, 42]);
    // Trained (a plain troop, no extension), it is shot from tick 0, dead at 31, and leaves them too.
    let mut b = battle(&data, tower(), json!({
        "army": { "troops": { "Pod": 1 } },
        "actions": [{ "type": "deploy", "tick": 0, "troop": "Pod", "x": NEAR_TOWER.0, "y": NEAR_TOWER.1 }]
    }));
    step_to(&mut b, 32);
    assert_eq!(died(&b.events, "Pod"), vec![31]);
    let fell = b.troops[0].pos;
    let pups: Vec<(i64, i64)> = deployed(&b.events, "Barbarian").into_iter().map(|(_, i)| (b.troops[i].pos.x - fell.x, b.troops[i].pos.y - fell.y)).collect();
    // 512 units out at 0, 120 and 240 degrees: (512, 0), (-256, 443.4), (-256, -443.4).
    assert_eq!(pups, vec![(512, 0), (-256, 443), (-256, -443)]);
    assert!(b.troops.iter().skip(1).all(|t| t.alive && matches!(t.kind(), Some(UnitKind::Summon { owner: Some(0), .. }))));
    // A Clone copy whose DuplicateLifetime (100 ticks) runs out at 101 leaves nothing.
    let out = run(&data, mine(), json!({
        "army": { "troops": { "Pod": 1 }, "spells": { "Clone": 1 } },
        "actions": [
            { "type": "deploy", "tick": 0, "troop": "Pod", "x": 5.0, "y": 5.0 },
            { "type": "cast", "tick": 1, "spell": "Clone", "x": 5.0, "y": 5.0 }
        ]
    }));
    assert_eq!(died(&out.events, "Pod"), vec![101]);
    assert!(deployed(&out.events, "Barbarian").is_empty());
}

#[test]
fn a_chained_totem_wears_down_and_air_only_defenses_target_it() {
    let data = rows();
    let p = json!({
        "army": { "spells": { "Totem Drop": 1 } },
        "actions": [{ "type": "cast", "tick": 10, "spell": "Totem Drop", "x": NEAR_TOWER.0, "y": NEAR_TOWER.1 }]
    });
    let out = run(&data, mine(), p.clone());
    // The chained TotemSummon pulses the tick after (11). 100 HP, 10 lost every 160 ms (10 ticks): gone at 11 + 100.
    assert_eq!(deployed(&out.events, "Totem").into_iter().map(|d| d.0).collect::<Vec<_>>(), vec![11]);
    assert_eq!(died(&out.events, "Totem"), vec![111]);
    // Next to an air-only tower: shot at 12 (it came after the defenses acted in 11; 27.5 left), then 10 lost at 21
    // and 31, and the loss at 41 finishes it.
    let out = run(&data, json!([{ "defId": "air-tower", "x": 10, "y": 10 }]), p);
    assert_eq!(died(&out.events, "Totem"), vec![41]);
}

#[test]
fn a_unit_with_a_preferred_building_name_goes_for_it_first() {
    let data = rows();
    let mut b = battle(&data, json!([{ "defId": "gold-mine", "x": 4, "y": 4 }, { "defId": "air-tower", "x": 30, "y": 30 }]), json!({
        "army": { "spells": { "Floaters": 1 } },
        "actions": [{ "type": "cast", "tick": 0, "spell": "Floaters", "x": 5.0, "y": 8.0 }]
    }));
    step_to(&mut b, 5);
    // The Gold Mine is next to it, but its row names Air Tower.
    let floater = deployed(&b.events, "Floater")[0].1;
    let target = b.troops[floater].target.expect("a target");
    assert_eq!(b.buildings[target].spec.name, "Air Tower");
}

#[test]
fn a_repeating_damage_trigger_fires_on_each_hit_up_to_its_activations() {
    let data = rows();
    let mut b = battle(&data, tower(), json!({
        "army": { "heroes": [{ "name": "King", "equipment": ["Bracelet"] }] },
        "actions": [{ "type": "deploy_hero", "tick": 0, "hero": "King", "x": NEAR_TOWER.0, "y": NEAR_TOWER.1 }]
    }));
    step_to(&mut b, 150);
    // One start for each full 30 HP taken: the 72.5 shot at tick 0 is two (12.5 left over), the one at 31 brings it to
    // 85, the third start (MaxActivations 3) and no more. Each casts SnakeSpawn at the King's feet, which pulses at
    // once and brings one Barbarian.
    assert_eq!(starts(&b.events, "SnakeShed"), vec![0, 0, 31]);
    assert_eq!(ticks(&b, "Barbarian"), vec![0, 0, 31]);
}

#[test]
fn a_summoned_healer_heals_its_summoner() {
    let data = rows();
    let p = |press: bool| {
        let mut actions = vec![json!({ "type": "deploy_hero", "tick": 0, "hero": "Bulwark", "x": NEAR_TOWER.0, "y": NEAR_TOWER.1 })];
        if press {
            actions.push(json!({ "type": "ability", "hero": "Bulwark", "tick": 1 }));
        }
        json!({ "army": { "heroes": [{ "name": "Bulwark", "equipment": ["Nurse"] }] }, "actions": actions })
    };
    let cannon = json!([{ "defId": "cannon", "x": 10, "y": 10 }]);
    let hp_at = |press: bool, t: i64| {
        let mut b = battle(&data, cannon.clone(), p(press));
        step_to(&mut b, t);
        b.troops[0].hp
    };
    // A ground-only Cannon shoots the 1000 HP Bulwark at 0, 31 and 62 (72.5 each): 782.5 left by tick 63.
    assert_eq!(hp_at(false, 64), 78_250);
    // The Medic comes at tick 1 on the Bulwark (in range), first heals one interval (62 ticks) later, at 63: 50 HP a
    // heal, half of it on a hero (HeroDamageMultiplier 50).
    assert_eq!(hp_at(true, 63), 78_250);
    assert_eq!(hp_at(true, 64), 80_750);
}

#[test]
fn a_trained_healer_heals_ground_units_and_leaves_buildings_alone() {
    let data = rows();
    let p = |medic: bool| {
        let mut troops = json!({ "Dummy": 1 });
        let mut actions = vec![json!({ "type": "deploy", "tick": 0, "troop": "Dummy", "x": NEAR_TOWER.0, "y": NEAR_TOWER.1 })];
        if medic {
            troops["Medic"] = json!(1);
            actions.push(json!({ "type": "deploy", "tick": 0, "troop": "Medic", "x": NEAR_TOWER.0, "y": NEAR_TOWER.1 }));
        }
        json!({ "army": { "troops": troops }, "actions": actions })
    };
    // A Gold Mine within the Medic's 3 tiles (its solid edge 1 tile away), the nearest building.
    let base = json!([{ "defId": "cannon", "x": 10, "y": 10 }, { "defId": "gold-mine", "x": 12, "y": 4 }]);
    let at = |medic: bool, t: i64| {
        let mut b = battle(&data, base.clone(), p(medic));
        step_to(&mut b, t);
        (b.troops[0].hp, b.buildings[1].hp)
    };
    // The ground-only Cannon shoots the 1000 HP Dummy at 0, 31 and 62 (72.5 each): 782.5 after tick 62.
    assert_eq!(at(false, 63), (78_250, 5_000_000));
    // The Medic (flying, out of the Cannon's reach, Speed 0) keeps to the Dummy, the nearest ground unit, and heals
    // 50 HP one interval (62 ticks) after it came: 855 after tick 61, +50 in its turn at 62 before the Cannon's third
    // shot, 832.5 after it. It never treats the Gold Mine as a target, which stays at its 50000 HP.
    assert_eq!(at(true, 62), (85_500, 5_000_000));
    assert_eq!(at(true, 63), (83_250, 5_000_000));
    assert_eq!(at(true, 400).1, 5_000_000);
}

#[test]
fn a_battle_ends_when_only_healers_are_left() {
    // The Cannon's instant 72.5 shots every 31 ticks wear the 1000 HP Dummy down while the Medic heals it 50 every 62
    // ticks. The tick the Dummy falls, only the Medic (negative DPS) is left: the battle ends then, the Medic alive,
    // instead of running on to the time limit (rules::HEALERS_ALONE_END_THE_BATTLE).
    let data = rows();
    let mut b = battle(&data, json!([{ "defId": "cannon", "x": 10, "y": 10 }, { "defId": "gold-mine", "x": 12, "y": 4 }]), json!({
        "army": { "troops": { "Dummy": 1, "Medic": 1 } },
        "actions": [
            { "type": "deploy", "tick": 0, "troop": "Dummy", "x": NEAR_TOWER.0, "y": NEAR_TOWER.1 },
            { "type": "deploy", "tick": 0, "troop": "Medic", "x": NEAR_TOWER.0, "y": NEAR_TOWER.1 }
        ]
    }));
    while !b.finished() && b.tick < 3000 {
        b.step();
    }
    let fell = died(&b.events, "Dummy");
    assert_eq!(fell.len(), 1);
    assert!(b.troops[1].alive && b.troops[1].spec.name == "Medic");
    assert_eq!(b.tick, fell[0] + 1);
    assert!(!b.attackers_left());
}

#[test]
fn a_siege_machine_with_a_negative_dps_is_not_a_healer() {
    let data = rows();
    let mut b = battle(&data, tower(), json!({
        "army": { "troops": { "Dummy": 1 }, "siege": "Launcher" },
        "actions": [
            { "type": "deploy", "tick": 0, "troop": "Dummy", "x": NEAR_TOWER.0, "y": NEAR_TOWER.1 },
            { "type": "deploy_siege", "tick": 0, "x": NEAR_TOWER.0, "y": NEAR_TOWER.1 }
        ]
    }));
    step_to(&mut b, 200);
    let (dummy, launcher) = (deployed(&b.events, "Dummy")[0].1, deployed(&b.events, "Launcher")[0].1);
    // The tower keeps to the Dummy (put down first): shots at 0, 31, ..., 186, seven by tick 200, 1000 - 7 x 72.5 =
    // 492.5 left. The Launcher (DPS -50, every 62 ticks) adds nothing to it; as a healer it would have added 50 at 62,
    // 124 and 186.
    assert_eq!(b.troops[dummy].hp, 49_250);
    assert_eq!(b.troops[launcher].hp, 100_000);
}
