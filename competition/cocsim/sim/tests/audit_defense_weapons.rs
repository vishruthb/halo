//! Defense weapons track: the Eagle Artillery's wake-up, group targeting and homing shell, the Cake Thrower's shell,
//! the Headhunter's hero preference and hero damage, the Spell Tower against heroes and totems, the Inferno Candle's
//! timed targets, the Logger's log, the Spring Trap on heroes, pets and leftovers, the armed Builder's Hut as a
//! defense, and the warnings for what is not simulated. Rows are added to the synthetic export in tests/common with
//! the 18.600.7 values of the real rows; expected numbers are worked out by hand in the comments.
//!
//! Units: a tile is 512 position units, a tick 16 ms (ms_to_ticks truncates), ranges and radii are hundredths of a
//! tile (100 -> 512 units), hit points are hundredths (1000 HP -> 100_000), damage per hit is DPS x AttackSpeed / 10
//! hundredths and a Damage column is x100. `step_to(b, t)` runs ticks 0..t-1.

mod common;

use cocsim::battle::Battle;
use cocsim::data::GameData;
use cocsim::geom::{dist2, isqrt};
use common::*;
use serde_json::{json, Value};

/// A stationary troop: `hp` hit points, `housing`, and extra columns.
fn post(hp: i64, housing: i64, extra: Value) -> Value {
    let mut row = json!({ "Hitpoints": hp, "DPS": 1, "AttackSpeed": 1000, "AttackRange": 40, "Speed": 0, "HousingSpace": housing });
    for (k, v) in extra.as_object().unwrap() {
        row[k] = v.clone();
    }
    entity(row)
}

/// The fixture with the track's rows; `patch` changes them further.
fn data_patched(patch: impl FnOnce(&mut Value)) -> GameData {
    data_with(|v| {
        let b = &mut v["buildings"];
        // Eagle Artillery level 7: Damage 50 in 3 tiles, shells of 525 in 0.75 tiles flying 5000 ms, bursts of 3.
        b["Eagle Artillery"] = entity(json!({ "BuildingClass": "Defense", "Width": 4, "BuildingW": 3, "Hitpoints": 6200,
            "DPS": 0, "Damage": 50, "DamageRadius": 300, "AttackRange": 5000, "MinAttackRange": 700, "AttackSpeed": 10000,
            "CoolDownOverride": 6992, "BurstCount": 3, "BurstDelay": 750, "GroundTargets": true, "AirTargets": true,
            "Projectile": "Artillery Ammo", "Pushback": 50, "PushbackHousingLimit": 3, "TargetGroups": true,
            "TargetGroupsRadius": 500, "WakeUpSpace": 200, "WakeUpSpeed": 1125 }));
        // The Cake Thrower as its crafted row comes out (archetype level 4, modules level 10).
        b["Cake Thrower"] = entity(json!({ "BuildingClass": "Defense", "Width": 3, "BuildingW": 2, "Hitpoints": 5800,
            "DPS": 125, "AttackSpeed": 3000, "CoolDownOverride": 2200, "AttackRange": 1200, "MinAttackRange": 300,
            "DamageRadius": 250, "GroundTargets": true, "AirTargets": true, "Projectile": "Cake", "HitSpellLevelOverride": 1 }));
        // The Headhunter Tower as its crafted row comes out.
        b["Headhunter"] = entity(json!({ "BuildingClass": "Defense", "Width": 3, "BuildingW": 2, "Hitpoints": 6000,
            "DPS": 385, "AttackSpeed": 600, "AttackRange": 950, "GroundTargets": true, "AirTargets": true, "Projectile": "Card",
            "PreferHeroes": true, "HeroDamageMultiplier": 200, "PoisonOnHitDuration": 3000, "PoisonOnHitSpell": "Poison",
            "PoisonOnHitSpellLevel": 1 }));
        // The Inferno Candle: 6 targets, then 4 after 78 s and 3 after 132 s (its effect module's extra abilities).
        b["Candle"] = entity(json!({ "BuildingClass": "Defense", "Width": 3, "BuildingW": 2, "Hitpoints": 5000,
            "Damage": 125, "AttackSpeed": 500, "AttackRange": 1050, "GroundTargets": true, "AirTargets": true,
            "MultiTargets": true, "NumMultiTargets": 6, "MultiHitsTarget": true,
            "ExtraAbilities": "Candle2;Candle3", "ExtraAbilityLevels": "1;1" }));
        b["Spell Tower"] = entity(json!({ "BuildingClass": "Defense", "Width": 2, "BuildingW": 1, "Hitpoints": 3200,
            "UnlockWeaponMode": "SpellTowerPoison", "TargetingImmunityTotems": true }));
        // An armed Builder's Hut (level 8).
        b["Builders Hut"] = entity(json!({ "BuildingClass": "Worker", "Width": 2, "BuildingW": 1, "Hitpoints": 1000,
            "DPS": 180, "AttackSpeed": 400, "AttackRange": 700, "GroundTargets": true, "AirTargets": true,
            "WakeUpSpace": 1, "WakeUpSpeed": 1600, "ActivatedCombatAddBuildingClass": "Defense" }));
        b["Guarded Hall"] = entity(json!({ "BuildingClass": "Town Hall", "Width": 4, "BuildingW": 3, "Hitpoints": 100000,
            "HousesGuardians": true, "ActivatedCombatAddBuildingClass": "Defense" }));
        v["traps"]["Spring Trap"] = entity(json!({ "Width": 1, "GroundTrigger": true, "TriggerRadius": 100, "Damage": 1400,
            "EjectHousingLimit": 18, "EjectRadius": 200, "ActionFrame": 5, "MinTriggerHousingLimit": 1,
            "SiegeDamageReductionPercent": 50, "HeroDamageReductionPercent": 50, "PetDamageReductionPercent": 50,
            "AttemptEjectBeforeDamage": true, "TargetHighestHousing": true }));
        v["traps"]["Shrink Trap"] = entity(json!({ "Width": 1, "GroundTrigger": true, "TriggerRadius": 200, "Spell": "Shrink Trap Spell",
            "MinTriggerHousingLimit": 1 }));
        let t = &mut v["troops"];
        t["Lump"] = post(100_000, 100, json!({}));
        t["Dummy"] = post(100_000, 1, json!({ "TriggersTraps": true }));
        t["Post"] = post(100_000, 1, json!({ "EnemyGroupWeight": 100 }));
        t["Bulk"] = post(100_000, 20, json!({ "EnemyGroupWeight": 100 }));
        t["Frail"] = post(100, 1, json!({ "EnemyGroupWeight": 100 }));
        t["Brute"] = post(5_000, 5, json!({ "TriggersTraps": true }));
        t["Totem"] = post(100_000, 1, json!({ "IsTotem": true }));
        t["Giant"]["levels"][0]["PreferedTargetBuildingClass"] = json!("Defense");
        v["pets"]["Yak"]["levels"][0]["HousingSpace"] = json!(20);
        v["spells"]["Poison"] = entity(json!({ "HousingSpace": 1, "PoisonDPS": 380, "SpeedBoost": -52, "AttackSpeedBoost": -74,
            "Radius": 400, "HeroDamageMultiplier": 5 }));
        v["guardians"] = json!({
            "Logger": entity(json!({ "ActivationRadius": 16, "CharacterDatas": "Guardian Logger", "CharacterLevels": "1",
                "SpawnAmounts": "1", "LeapDistance": 3, "LeapTimeMS": 750 })),
            "InfernoArtillery": entity(json!({ "ActivationRadius": 20, "CharacterDatas": "Longshot", "CharacterLevels": "1",
                "SpawnAmounts": "1", "LeapDistance": 3, "LeapTimeMS": 750 }))
        });
        let r = &mut v["referenced"];
        r["special_abilities"]["Candle2"] = entity(json!({ "ActiveAfterBattleBegin": 78000, "MultiTargets": true, "NumMultiTargets": 4,
            "MultiHitsTarget": true }));
        r["special_abilities"]["Candle3"] = entity(json!({ "ActiveAfterBattleBegin": 132000, "MultiTargets": true, "NumMultiTargets": 3,
            "MultiHitsTarget": true }));
        // The Longshot's ability row has nothing but its name, level and texts.
        r["special_abilities"]["RangedGuardianAbility"] = entity(json!({ "Name": "RangedGuardianAbility", "Level": 1,
            "TID": "TID_INFERNO_GUARDIAN_ABILITY", "InfoTID": "TID_INFERNO_GUARDIAN_ABILITY_INFO" }));
        r["projectiles"]["Artillery Ammo"] = entity(json!({ "FixedTravelTime": 5000, "Speed": 500, "DamageDelay": 580,
            "HitSpell": "Eagle Artillery Hit Spell", "HitSpellLevel": 1, "IsBallistic": true, "MaxHitObjects": 0 }));
        r["projectiles"]["Cake"] = entity(json!({ "Speed": 750, "DontTrackTarget": true, "HitSpell": "Cake Boom", "HitSpellLevel": 1,
            "IsBallistic": true }));
        r["projectiles"]["Card"] = entity(json!({ "Speed": 1400 }));
        r["projectiles"]["Poison Orb"] = entity(json!({ "DontTrackTarget": true, "FixedTravelTime": 800, "HitSpell": "Spell Tower Poison",
            "HitSpellLevel": 1 }));
        r["projectiles"]["Log"] = entity(json!({ "Speed": 420, "DontTrackTarget": true, "MaxHitObjects": 0 }));
        r["spells"]["Eagle Artillery Hit Spell"] = entity(json!({ "Damage": 525, "Radius": 75, "NumberOfHits": 1, "TimeBetweenHitsMS": 150 }));
        r["spells"]["Cake Boom"] = entity(json!({ "ChargingTimeMS": 300, "DeployTimeMS": 1999, "Damage": 950, "HitTimeMS": 0,
            "NumberOfHits": 1, "Radius": 250 }));
        r["spells"]["Spell Tower Poison"] = entity(json!({ "AttackSpeedBoost": -25, "BoostTimeMS": 500, "NumberOfHits": 30,
            "PoisonAffectAir": true, "PoisonDPS": 60, "Radius": 500, "SpeedBoost": -35, "TimeBetweenHitsMS": 400,
            "HeroDamageMultiplier": 20 }));
        r["spells"]["Shrink Trap Spell"] = entity(json!({ "Radius": 300, "ShrinkHitpointsRatio": 50, "ShrinkReduceSpeedRatio": 50 }));
        r["weapons"] = json!({
            "SpellTowerPoison": entity(json!({ "AttackRange": 900, "AttackSpeed": 70000, "CoolDownOverride": 68800, "DPS": 1,
                "GroundTargets": true, "AirTargets": true, "Projectile": "Poison Orb", "AttackCenterOnDeath": true }))
        });
        // The Town Hall Logger: 350 DPS x 2500 ms = 875 a log, MaxHitObjects 0, Pushback 150 with no housing limit.
        r["characters"]["Guardian Logger"] = entity(json!({ "AttackRange": 700, "AttackSpeed": 2500, "CoolDownOverride": 1300,
            "DPS": 350, "GroundTargets": true, "AirTargets": true, "Hitpoints": 12000, "MaxSearchRadiusForDefender": 1400,
            "Speed": 100, "HousingSpace": 25, "Projectile": "Log", "PenetratingProjectile": true, "PenetratingRadius": 180,
            "PenetratingExtraRange": 600, "Pushback": 150 }));
        r["characters"]["Longshot"] = entity(json!({ "AttackRange": 1100, "AttackSpeed": 1800, "CoolDownOverride": 1200, "DPS": 450,
            "GroundTargets": true, "AirTargets": true, "Hitpoints": 11000, "MaxSearchRadiusForDefender": 1600, "Speed": 150,
            "HousingSpace": 25, "SpecialAbilities": "RangedGuardianAbility", "SpecialAbilitiesLevel": "1" }));
        patch(v);
    })
}

fn data() -> GameData {
    data_patched(|_| {})
}

fn deploy(tick: i64, troop: &str, x: f64, y: f64) -> Value {
    json!({ "type": "deploy", "tick": tick, "troop": troop, "x": x, "y": y })
}

fn hero(tick: i64, x: f64, y: f64) -> Value {
    json!({ "type": "deploy_hero", "tick": tick, "hero": "King", "x": x, "y": y })
}

/// A plan of `actions` with the King (and `pet`) in the army.
fn with_king(pet: Option<&str>, actions: Value) -> Value {
    let king = match pet {
        Some(p) => json!({ "name": "King", "pet": p }),
        None => json!({ "name": "King" }),
    };
    json!({ "army": { "heroes": [king] }, "actions": actions })
}

fn lost(b: &Battle, t: usize) -> i64 {
    b.troops[t].spec.hp - b.troops[t].hp
}

// ---- Eagle Artillery ----

#[test]
fn eagle_sleeps_until_two_hundred_housing_then_its_wake_up_speed() {
    // The Eagle at tile (2, 2) is centred on (4, 4) = (2048, 2048). Lump A (100 housing) comes at tick 0, 18 tiles
    // south; Lump B (100) at tick 160, 19.7 tiles away. 200 housing on the field at tick 160 wakes it WakeUpSpeed
    // 1125 ms (70 ticks) later: tick 230. It takes the nearer A (no EnemyGroupWeight on either), winds up
    // 10000 - 6992 = 3008 ms (188 ticks) and fires at 418; the shell flies FixedTravelTime 5000 ms (312 ticks) and
    // lands at 730: 50 x 100 in 3 tiles plus the hit spell's 525 x 100 in 0.75 tiles.
    let data = data();
    let mut b = battle(&data, json!([{ "defId": "eagle-artillery", "x": 2, "y": 2 }]),
        json!({ "actions": [deploy(0, "Lump", 4.0, 22.0), deploy(160, "Lump", 12.0, 22.0)] }));
    step_to(&mut b, 160);
    assert_eq!(b.buildings[0].awake_at, i64::MAX, "100 housing must not wake it");
    step_to(&mut b, 161);
    assert_eq!(b.buildings[0].awake_at, 230);
    // Awake from tick 0 (the old model), it would have landed a shell at 188 + 312 = 500.
    step_to(&mut b, 730);
    assert_eq!((lost(&b, 0), lost(&b, 1)), (0, 0));
    step_to(&mut b, 731);
    assert_eq!((lost(&b, 0), lost(&b, 1)), (5_000 + 52_500, 0));
}

#[test]
fn a_heros_housing_counts_toward_wake_up_space() {
    // WakeUpSpace 125: Lump (100) at tick 0, then the King (HousingSpace 25) at tick 100 makes 125, so the Eagle is
    // awake 70 ticks later (rules::WAKE_UP_SPACE_BY_HOUSING_COST: a hero at HERO_HOUSING_COST_MULTIPLIER, 100 when
    // the export lacks it, as here).
    let data = data_patched(|v| v["buildings"]["Eagle Artillery"]["levels"][0]["WakeUpSpace"] = json!(125));
    let mut b = battle(&data, json!([{ "defId": "eagle-artillery", "x": 2, "y": 2 }, { "defId": "gold-mine", "x": 30, "y": 30 }]),
        with_king(None, json!([deploy(0, "Lump", 4.0, 22.0), hero(100, 34.0, 34.0)])));
    step_to(&mut b, 100);
    assert_eq!(b.buildings[0].awake_at, i64::MAX);
    step_to(&mut b, 101);
    assert_eq!(b.buildings[0].awake_at, 170);
}

#[test]
fn eagle_shell_homes_on_a_walking_target() {
    // WakeUpSpace 5: the Giant (5 housing) wakes it at tick 0, awake at 70, fires at 70 + 188 = 258, lands at 570.
    // The Giant walks toward the Eagle at 150 x 512 / 100 = 768 units a second, 3994 units in the 312-tick flight:
    // further than the 1536 + 384 a shell aimed at its old spot could reach. The homing shell lands on it: 57_500.
    let data = data_patched(|v| v["buildings"]["Eagle Artillery"]["levels"][0]["WakeUpSpace"] = json!(5));
    let mut b = battle(&data, json!([{ "defId": "eagle-artillery", "x": 2, "y": 2 }]), json!({ "actions": [deploy(0, "Giant", 40.0, 4.0)] }));
    step_to(&mut b, 259);
    let fired_at = b.troops[0].pos;
    step_to(&mut b, 570);
    assert_eq!(lost(&b, 0), 0);
    step_to(&mut b, 571);
    assert_eq!(lost(&b, 0), 57_500);
    assert!(isqrt(dist2(fired_at, b.troops[0].pos)) > 1536 + 384, "the giant barely moved");
}

#[test]
fn eagle_takes_the_heaviest_group_and_pushes_light_troops_after_its_spell() {
    // Bulk (housing 20, EnemyGroupWeight 100) stands 10 tiles south of the Eagle's centre (4, 4); four Posts
    // (housing 1, weight 100 each) stand at x = 4, 4.5, 6, 8 on y = 24, all within TargetGroupsRadius 5 tiles of each
    // other: each Post's group weighs 400, Bulk's 100. It takes the nearest Post, (4, 24). (By housing, Bulk's 20
    // would beat the Posts' 4.) Awake at 70, fires at 258, lands at 570 on (4, 24):
    // - 50 in 3 tiles: Posts at 0, 0.5 and 2 tiles; the hit spell's 525 in 0.75 tiles (384 units): Posts at 0 and 0.5.
    // - Then Pushback 50 (256 units) on housing <= 3 within 3 tiles, away from the impact: the Post at 0.5 tiles
    //   would be at 1 tile (512 units), outside the spell, had it been pushed first.
    let data = data_patched(|v| v["buildings"]["Eagle Artillery"]["levels"][0]["WakeUpSpace"] = json!(1));
    let actions = json!([deploy(0, "Bulk", 4.0, 14.0), deploy(0, "Post", 4.0, 24.0), deploy(0, "Post", 4.5, 24.0),
        deploy(0, "Post", 6.0, 24.0), deploy(0, "Post", 8.0, 24.0)]);
    let mut b = battle(&data, json!([{ "defId": "eagle-artillery", "x": 2, "y": 2 }]), json!({ "actions": actions }));
    step_to(&mut b, 571);
    let hit: Vec<i64> = (0..5).map(|t| lost(&b, t)).collect();
    assert_eq!(hit, vec![0, 57_500, 57_500, 5_000, 0]);
    let at: Vec<(i64, i64)> = (1..5).map(|t| (b.troops[t].pos.x, b.troops[t].pos.y)).collect();
    // On the impact point: pushed straight down (+y). The others: +256 in x. The Post 4 tiles off is not reached.
    assert_eq!(at, vec![(2048, 12288 + 256), (2304 + 256, 12288), (3072 + 256, 12288), (4096, 12288)]);
}

#[test]
fn eagle_shells_in_flight_land_where_their_target_fell() {
    // The Frail (100 HP = 10_000, weight 100) at (4, 24) and a Post (weight 100) half a tile south at (4, 24.5) weigh
    // 200 each; the nearer Frail is the target. The burst's shells, fired at 258, 304 and 350 (BurstDelay 750 ms =
    // 46 ticks), land at 570, 616 and 662. The first kills the Frail and hits the Post (256 units off, inside the
    // spell's 384) for 5_000 + 52_500, then pushes it to 512. The other two still land on the Frail's spot: 5_000
    // each on the Post (outside the spell), each pushing it 256 further: 57_500 + 10_000 in all, at y = 12288 + 1024.
    let data = data_patched(|v| v["buildings"]["Eagle Artillery"]["levels"][0]["WakeUpSpace"] = json!(1));
    let mut b = battle(&data, json!([{ "defId": "eagle-artillery", "x": 2, "y": 2 }]),
        json!({ "actions": [deploy(0, "Frail", 4.0, 24.0), deploy(0, "Post", 4.0, 24.5)] }));
    step_to(&mut b, 571);
    assert!(!b.troops[0].alive);
    assert_eq!(lost(&b, 1), 57_500);
    step_to(&mut b, 663);
    assert_eq!((lost(&b, 1), b.troops[1].pos.y), (67_500, 12288 + 1024));
}

// ---- Cake Thrower ----

#[test]
fn cake_thrower_shell_deals_its_own_damage_and_its_explosion_where_it_was_aimed() {
    // Centre (11.5, 11.5); the Dummy 6 tiles (3072 units) north. Wind-up 3000 - 2200 = 800 ms (50 ticks), then the cake
    // flies 3072 x 60 / (750 x 512 / 100 = 3840) = 48 ticks to tick 98: 125 DPS x 3000 ms = 37_500 in 2.5 tiles. The
    // explosion's 950 x 100 = 95_000 in 2.5 tiles comes DeployTimeMS 1999 ms = 124 ticks later, at tick 222
    // (rules::SPELL_DEPLOY_TIME_DELAYS_FIRST_HIT; ChargingTimeMS 300 is animation).
    let data = data();
    let mut b = battle(&data, json!([{ "defId": "cake-thrower", "x": 10, "y": 10 }]), json!({ "actions": [deploy(0, "Dummy", 11.5, 5.5)] }));
    step_to(&mut b, 98);
    assert_eq!(lost(&b, 0), 0);
    step_to(&mut b, 99);
    assert_eq!(lost(&b, 0), 37_500);
    step_to(&mut b, 222);
    assert_eq!(lost(&b, 0), 37_500);
    step_to(&mut b, 223);
    assert_eq!(lost(&b, 0), 37_500 + 95_000);
}

#[test]
fn cake_thrower_shell_lands_where_its_target_stood() {
    // DontTrackTarget: the cake fired at tick 50 lands at tick 98 on the Dummy's tick-50 spot. Moved 3 tiles (1536
    // units, beyond both 2.5-tile radii) in between, the Dummy is not hit.
    let data = data();
    let mut b = battle(&data, json!([{ "defId": "cake-thrower", "x": 10, "y": 10 }]), json!({ "actions": [deploy(0, "Dummy", 11.5, 5.5)] }));
    step_to(&mut b, 51);
    b.troops[0].pos.x += 3 * 512;
    step_to(&mut b, 99);
    assert_eq!(lost(&b, 0), 0);
}

// ---- Headhunter ----

#[test]
fn headhunter_drops_a_troop_for_a_hero_and_hits_heroes_double_with_a_twentieth_of_its_poison() {
    // Centre (11.5, 11.5). The Dummy (tick 0, 6 tiles north) is shot at tick 0: 385 DPS x 600 ms = 23_100, landing
    // 3072 x 60 / 7168 = 25 ticks later, then poisoned 380 x 16 / 10 = 608 a tick. The King comes at tick 10;
    // PreferHeroes drops the Dummy for him, and the tick-37 card (37-tick reload) hits him for 23_100 x 200% = 46_200,
    // then his poison is 608 x HeroDamageMultiplier 5% = 30 a tick.
    let data = data();
    let mut b = battle(&data, json!([{ "defId": "headhunter", "x": 10, "y": 10 }, { "defId": "gold-mine", "x": 30, "y": 30 }]),
        with_king(None, json!([deploy(0, "Dummy", 11.5, 5.5), hero(10, 11.5, 2.5)])));
    step_to(&mut b, 26);
    assert_eq!(lost(&b, 0), 23_100);
    step_to(&mut b, 38);
    let king = b.hero_unit("King").unwrap();
    let travel = isqrt(dist2(b.buildings[0].center, b.troops[king].pos)) * 60 / 7168;
    let lands = 37 + travel;
    step_to(&mut b, lands);
    assert_eq!(lost(&b, king), 0);
    step_to(&mut b, lands + 1);
    assert_eq!(lost(&b, king), 46_200);
    step_to(&mut b, lands + 11);
    assert_eq!(lost(&b, king), 46_200 + 10 * 30);
    // The Dummy took no second card: only its poison, from tick 26 on.
    assert_eq!(lost(&b, 0), 23_100 + (lands + 11 - 26) * 608);
}

// ---- Spell Tower ----

#[test]
fn spell_tower_poison_hurts_heroes_at_a_fifth() {
    // Poison mode at tile (10, 10), centre (11, 11). The King 4 tiles north is nearer than the Dummy at 5: the orb is
    // aimed at him (wind-up 1200 ms = 75 ticks, flight 800 ms = 50), pulses from tick 125 every 25 ticks within 5
    // tiles: 60 DPS x 400 ms = 2_400 a pulse, on the King x HeroDamageMultiplier 20% = 480.
    let data = data();
    let mut b = battle(&data, json!([{ "defId": "spell-tower", "x": 10, "y": 10, "mode": "poison" }]),
        with_king(None, json!([deploy(0, "Dummy", 11.0, 6.0), hero(0, 11.0, 7.0)])));
    step_to(&mut b, 1);
    let king = b.hero_unit("King").unwrap();
    step_to(&mut b, 125);
    assert_eq!((lost(&b, 0), lost(&b, king)), (0, 0));
    step_to(&mut b, 126);
    assert_eq!((lost(&b, 0), lost(&b, king)), (2_400, 480));
    step_to(&mut b, 151);
    assert_eq!((lost(&b, 0), lost(&b, king)), (4_800, 960));
}

#[test]
fn spell_tower_never_targets_a_totem() {
    // A Totem 3 tiles south of the centre (11, 11) is nearer than the Dummy 6 tiles north; TargetingImmunityTotems
    // aims the orb at the Dummy, and its 5-tile cloud does not reach the Totem 9 tiles away.
    let data = data();
    let mut b = battle(&data, json!([{ "defId": "spell-tower", "x": 10, "y": 10, "mode": "poison" }]),
        json!({ "actions": [deploy(0, "Totem", 11.0, 14.0), deploy(0, "Dummy", 11.0, 5.0)] }));
    step_to(&mut b, 126);
    assert_eq!((lost(&b, 0), lost(&b, 1)), (0, 2_400));
}

// ---- Inferno Candle ----

#[test]
fn inferno_candle_drops_to_four_then_three_targets_with_battle_time() {
    let data = data();
    let b = battle(&data, json!([{ "defId": "candle", "x": 10, "y": 10 }]), json!({ "actions": [] }));
    let spec = &b.buildings[0].spec;
    // ActiveAfterBattleBegin 78000 ms = tick 4875, 132000 ms = tick 8250.
    let targets = |tick| spec.weapon_at(0, tick).unwrap().targets;
    assert_eq!((targets(4874), targets(4875), targets(8249), targets(8250)), (6, 4, 4, 3));
    assert!(b.warnings.iter().all(|w| !w.contains("extra abilities")), "{:?}", b.warnings);

    // Six Dummies in range. Volleys every 500 ms (31 ticks) from tick 0: tick 4867 still hits six (125 x 100 each),
    // tick 4898 four, tick 8246 four, tick 8277 three.
    let spots = [(11.5, 6.5), (11.5, 16.5), (6.5, 11.5), (16.5, 11.5), (11.5, 4.5), (11.5, 18.5)];
    let actions: Vec<Value> = spots.iter().map(|&(x, y)| deploy(0, "Dummy", x, y)).collect();
    let mut b = battle(&data, json!([{ "defId": "candle", "x": 10, "y": 10 }]), json!({ "actions": actions }));
    let volley = |b: &mut Battle, tick: i64| {
        step_to(b, tick);
        let before: Vec<i64> = b.troops.iter().map(|t| t.hp).collect();
        step_to(b, tick + 1);
        b.troops.iter().zip(before).filter(|(t, hp)| *hp - t.hp == 12_500).count()
    };
    assert_eq!(volley(&mut b, 4867), 6);
    assert_eq!(volley(&mut b, 4898), 4);
    assert_eq!(volley(&mut b, 8246), 4);
    assert_eq!(volley(&mut b, 8277), 3);
}

// ---- Town Hall Logger ----

#[test]
fn logger_log_hits_every_troop_on_its_path_and_pushes_each_back_one_and_a_half_tiles() {
    // Five Dummies within 0.4 tiles of each other, 10 tiles north of the hall: one log (MaxHitObjects 0: no limit)
    // passes through all of them within a few ticks (logs come 2500 ms = 156 ticks apart), 875 x 100 each, and
    // pushes each Pushback 150 = 768 units away from the Logger.
    let data = data();
    let spots = [(22.0, 12.0), (22.1, 12.0), (22.2, 12.0), (22.3, 12.0), (22.4, 12.0)];
    let actions: Vec<Value> = spots.iter().map(|&(x, y)| deploy(0, "Dummy", x, y)).collect();
    let mut b = battle(&data, json!([{ "defId": "guarded-hall", "x": 20, "y": 20, "mode": "logger" }]), json!({ "actions": actions }));
    assert_eq!(b.defenders.len(), 1);
    let mut hit = [None; 5];
    for _ in 0..1_500 {
        let before: Vec<_> = b.troops.iter().map(|t| t.pos).collect();
        let logger = b.defenders[0].pos;
        b.step();
        for (k, h) in hit.iter_mut().enumerate() {
            if h.is_none() && lost(&b, k) > 0 {
                let moved = isqrt(dist2(before[k], b.troops[k].pos));
                let away = isqrt(dist2(logger, b.troops[k].pos)) - isqrt(dist2(logger, before[k]));
                *h = Some((lost(&b, k), moved, away, b.tick));
            }
        }
        if hit.iter().all(Option::is_some) {
            break;
        }
    }
    for (k, h) in hit.iter().enumerate() {
        let (damage, moved, away, _) = h.unwrap_or_else(|| panic!("dummy {k} was never hit: {hit:?}"));
        assert_eq!(damage, 87_500, "dummy {k}");
        assert!((767..=769).contains(&moved) && (700..=769).contains(&away), "dummy {k}: moved {moved}, {away} further away");
    }
    let ticks: Vec<i64> = hit.iter().map(|h| h.unwrap().3).collect();
    assert!(ticks.iter().max().unwrap() - ticks.iter().min().unwrap() < 10, "not one log: hit at ticks {ticks:?}");
}

// ---- Spring Trap ----

#[test]
fn spring_trap_halves_its_damage_on_heroes_and_pets_and_hurts_what_does_not_fit() {
    // All on the trap at tick 0; it fires ActionFrame 5 at 24 fps = 13 ticks later, heaviest first:
    // - the King (25 > EjectHousingLimit 18): 1400 x (100 - HeroDamageReductionPercent 50)% = 70_000 of his 100_000;
    // - the Yak (20 > 18): 1400 x (100 - PetDamageReductionPercent 50)% = 70_000 of 150_000;
    // - four Brutes (5 each): three thrown (15 of the 18), the fourth does not fit the 3 left and takes 140_000 of its
    //   500_000 (AttemptEjectBeforeDamage).
    let data = data();
    let mut actions = vec![hero(0, 21.5, 14.5)];
    actions.extend((0..4).map(|_| deploy(0, "Brute", 21.5, 14.5)));
    let mut b = battle(&data, json!([{ "defId": "spring-trap", "x": 21, "y": 14 }, { "defId": "town-hall", "x": 36, "y": 36 }]),
        with_king(Some("Yak"), json!(actions)));
    step_to(&mut b, 40);
    let king = b.hero_unit("King").unwrap();
    let brutes: Vec<usize> = (0..b.troops.len()).filter(|&t| b.troops[t].spec.name == "Brute").collect();
    let yak = (0..b.troops.len()).find(|&t| b.troops[t].spec.name == "Yak").unwrap();
    assert_eq!((lost(&b, king), lost(&b, yak)), (70_000, 70_000));
    let thrown = brutes.iter().filter(|&&t| !b.troops[t].alive).count();
    let hurt: Vec<i64> = brutes.iter().filter(|&&t| b.troops[t].alive).map(|&t| lost(&b, t)).collect();
    assert_eq!((thrown, hurt), (3, vec![140_000]));
}

// ---- Builder's Hut ----

#[test]
fn an_armed_builders_hut_counts_as_a_defense_once_awake() {
    // A Barbarian far off at tick 0 is the 1 housing of WakeUpSpace: the hut is awake WakeUpSpeed 1600 ms = 100 ticks
    // later. A Giant (prefers Defense) put down at tick 50 has no defense to go for and takes the nearer mine; one put
    // down at tick 120 goes for the hut (ActivatedCombatAddBuildingClass "Defense").
    let data = data();
    let objects = json!([{ "defId": "builders-hut", "x": 30, "y": 4 }, { "defId": "gold-mine", "x": 4, "y": 4 }]);
    let mut b = battle(&data, objects, json!({ "actions": [deploy(0, "Barbarian", 40.0, 40.0), deploy(50, "Giant", 8.0, 12.0),
        deploy(120, "Giant", 8.0, 12.0)] }));
    step_to(&mut b, 125);
    assert_eq!(b.buildings[0].awake_at, 100);
    assert_eq!((b.troops[1].target, b.troops[2].target), (Some(1), Some(0)));
}

#[test]
fn the_town_hall_is_never_a_defense_without_a_weapon() {
    // TH18 rows carry ActivatedCombatAddBuildingClass "Defense" but no weapon or activation: Giants pass it by for the
    // mine when no defense stands.
    let data = data();
    let objects = json!([{ "defId": "guarded-hall", "x": 4, "y": 4 }, { "defId": "gold-mine", "x": 30, "y": 30 }]);
    let mut b = battle(&data, objects, json!({ "actions": [deploy(0, "Giant", 34.0, 34.0)] }));
    step_to(&mut b, 5);
    assert_eq!(b.troops[0].target, Some(1));
}

// ---- Warnings ----

#[test]
fn a_town_hall_mode_names_its_guardian_and_an_empty_ability_is_no_gap() {
    // The hall's mode picks the guardian it houses; it is no attack mode, so no "mode not simulated" warning. The
    // Longshot's RangedGuardianAbility row has no column that does anything, so it is no gap either.
    let hall = |mode: &str| layout(json!([{ "defId": "guarded-hall", "x": 20, "y": 20, "mode": mode }]));
    let data = data();
    for mode in ["logger", "longshot"] {
        let b = Battle::new(&data, &hall(mode)).unwrap();
        assert_eq!(b.defenders.len(), 1, "{mode}");
        assert!(b.warnings.is_empty(), "{mode}: {:?}", b.warnings);
    }
    // An ability row with a column the defending side does not run is still a gap.
    let data = data_patched(|v| v["referenced"]["special_abilities"]["RangedGuardianAbility"]["levels"][0]["TargetKilledCooldownTimer"] = json!(600));
    let b = Battle::new(&data, &hall("longshot")).unwrap();
    assert_eq!(b.warnings, vec!["not simulated: Longshot ability RangedGuardianAbility TargetKilledCooldownTimer (1x)"]);
}

#[test]
fn shrink_traps_and_supercharges_are_reported_not_simulated() {
    let data = data_patched(|v| v["buildings"]["Gold Mine"]["levels"][0]["MiniLevels"] = json!("Gold Mine Mini Levels"));
    let b = Battle::new(&data, &layout(json!([{ "defId": "shrink-trap", "x": 2, "y": 2 }, { "defId": "gold-mine", "x": 10, "y": 10 },
        { "defId": "gold-mine", "x": 20, "y": 10 }]))).unwrap();
    assert_eq!(b.warnings, vec![
        "skipped 1x Shrink Trap (shrinks troops (ShrinkHitpointsRatio, ShrinkReduceSpeedRatio): not simulated yet)",
        "not simulated: supercharge levels (MiniLevels), which layouts do not give (2x)",
    ]);
}
