//! Attacking troops' own rows (troop-rows track, src/battle/troops.rs, and the core and summons readings it brings):
//! CoolDownOverride, PreferedTargetBuilding, the damage ramp, bursts, bouncing boulders, piercing arrows, frost on
//! hit, HeroDamageMultiplier and PreferHeroes, row auras, row summons, burrowing, HealerWeight, the Druid's bouncing
//! heal and evolution, and projectile travel. The rows carry the client 18.600.7 export's values for the columns under
//! test (Electro Dragon, Lava Hound, Inferno Dragon, Super Dragon, Bowler, Super Archer, Ice Golem, Headhunter,
//! Electro Titan, Apprentice Warden, Witch, Ruin Witch, Miner, Healer, Druid, Archer); every expectation is worked out
//! by hand from them. A tile is 512 units; a tick 16 ms; hit points are in hundredths.

mod common;

use cocsim::battle::{Battle, Event};
use cocsim::geom::dist2;
use common::*;
use serde_json::{json, Value};

/// A troop row: these columns over a 100000-HP, 1-housing, motionless base.
fn troop(extra: Value) -> Value {
    let mut row = json!({ "Hitpoints": 100000, "HousingSpace": 1, "Speed": 0, "AttackRange": 100, "AttackSpeed": 1000, "DPS": 0 });
    for (k, v) in extra.as_object().unwrap() {
        row[k] = v.clone();
    }
    entity(row)
}

/// The fixture plus a 600-HP Hut (2x2), an air-only Air Tower, a Clan Castle, the projectiles and spells below.
fn rows(patch: impl FnOnce(&mut Value)) -> cocsim::data::GameData {
    data_with(|v| {
        v["buildings"]["Hut"] = entity(json!({ "BuildingClass": "Resource", "Width": 2, "BuildingW": 2, "Hitpoints": 600 }));
        v["buildings"]["Air Tower"] = entity(json!({ "BuildingClass": "Defense", "Width": 3, "BuildingW": 3, "Hitpoints": 1800,
            "DPS": 1, "AttackSpeed": 1000, "AttackRange": 100, "GroundTargets": false, "AirTargets": true }));
        v["buildings"]["Clan Castle"] = entity(json!({ "BuildingClass": "Other", "Width": 3, "Hitpoints": 6000 }));
        patch(v);
    })
}

fn deploys(list: Value) -> Value {
    json!({ "deploys": list })
}

/// Hit points (hundredths) building `k` has lost.
fn lost(b: &Battle, k: usize) -> i64 {
    b.buildings[k].spec.hp - b.buildings[k].hp
}

/// Hit points (hundredths) building `k` has lost once the battle has run through tick `t - 1`.
fn lost_by(data: &cocsim::data::GameData, objects: Value, plan: Value, t: i64, k: usize) -> i64 {
    let mut b = battle(data, objects, plan);
    step_to(&mut b, t);
    lost(&b, k)
}

#[test]
fn a_cooldown_override_winds_up_a_troops_first_hit() {
    // Electro Dragon: AttackSpeed 3500, CoolDownOverride 625. In reach of the mine's base (y 20) from y 18 at tick 0,
    // its first hit comes (3500 - 625) / 16 = 179 ticks later (not a full 3500 / 16 = 218), worth 100 x 3500 / 10.
    let data = rows(|v| {
        v["troops"]["Zapper"] = troop(json!({ "DPS": 100, "AttackSpeed": 3500, "CoolDownOverride": 625, "AttackRange": 250 }));
    });
    let mine = json!([{ "defId": "gold-mine", "x": 20, "y": 20 }]);
    let plan = deploys(json!([{ "tick": 0, "troop": "Zapper", "x": 21.5, "y": 18.0 }]));
    assert_eq!(lost_by(&data, mine.clone(), plan.clone(), 179, 0), 0);
    assert_eq!(lost_by(&data, mine, plan, 180, 0), 35_000);
}

#[test]
fn a_lava_hound_goes_for_the_air_defense_it_names_before_nearer_buildings() {
    // PreferedTargetBuilding "Air Tower": the mine 1 tile away is passed over for the tower 15 tiles off, and the
    // hound flies there; with the tower down it would take the nearest building.
    let data = rows(|v| {
        v["troops"]["Hound"] = troop(json!({ "DPS": 24, "AttackSpeed": 2000, "AttackRange": 25, "Speed": 200, "IsFlying": true,
            "PreferedTargetBuilding": "Air Tower" }));
    });
    let objects = json!([{ "defId": "gold-mine", "x": 20, "y": 20 }, { "defId": "air-tower", "x": 35, "y": 20 }]);
    let mut b = battle(&data, objects, deploys(json!([{ "tick": 0, "troop": "Hound", "x": 21.5, "y": 19.0 }])));
    step_to(&mut b, 2);
    assert_eq!(b.troops[0].target, Some(1));
    step_to(&mut b, 600);
    assert_eq!(lost(&b, 0), 0, "the hound hit the mine on its way");
    assert!(lost(&b, 1) > 0);
}

#[test]
fn an_inferno_dragons_beam_ramps_on_one_target_and_starts_again_on_the_next() {
    // Inferno Dragon level 12: DPS 91 / 182 / 1820 over AttackSpeed 128 ms (8 ticks) is 1164 / 2329 / 23296 a hit;
    // Lv2SwitchTime 1700 ms = 106 ticks and Lv3SwitchTime 3200 ms = 200 ticks after the first hit. From y 18.5 the Hut
    // (base y 20) is 1.5 tiles off and the mine (base x 24, y 20) 3.35: both within its 3.5-tile range, the Hut
    // nearer. Hits at ticks 8, 16, ...: 14 of stage 1 (to 112), 11 of stage 2 (120 to 200), then 23296 at 208 takes
    // the 60000-hundredth Hut past 0 (41915 + 23296). At 209 it turns to the mine, first hit 8 ticks later at 217: back
    // to stage 1 (rules::TROOP_RAMP_RESETS_ON_NEW_TARGET), not 23296.
    let data = rows(|v| {
        v["troops"]["Inferno"] = troop(json!({ "DPS": 91, "DPSLv2": 182, "DPSLv3": 1820, "Lv2SwitchTime": 1700, "Lv3SwitchTime": 3200,
            "IncreasingDamage": true, "AttackSpeed": 128, "AttackRange": 350, "IsFlying": true }));
    });
    let objects = json!([{ "defId": "hut", "x": 20, "y": 20 }, { "defId": "gold-mine", "x": 24, "y": 20 }]);
    let mut b = battle(&data, objects, deploys(json!([{ "tick": 0, "troop": "Inferno", "x": 21.0, "y": 18.5 }])));
    step_to(&mut b, 208);
    assert_eq!(lost(&b, 0), 14 * 1164 + 11 * 2329);
    step_to(&mut b, 209);
    assert!(!b.buildings[0].alive);
    step_to(&mut b, 218);
    assert_eq!(lost(&b, 1), 1164);
}

#[test]
fn a_super_dragons_burst_fits_inside_its_attack_cycle() {
    // Super Dragon level 11: DPS 537, AttackSpeed 1800 ms (112 ticks), BurstCount 10, BurstDelay 192 ms (12 ticks),
    // CoolDownOverride 1500. One attack is 537 x 1800 / 10 = 96660, 9666 a shot. The first shot comes 300 ms = 18
    // ticks in; the others 12 ticks apart to 126; the next burst starts 112 ticks after the first, at 130. Through tick
    // 130: 11 shots. With AttackSpeed read as the reload after the last shot the second burst would wait to 238.
    let data = rows(|v| {
        v["troops"]["Burster"] = troop(json!({ "DPS": 537, "AttackSpeed": 1800, "BurstCount": 10, "BurstDelay": 192,
            "CoolDownOverride": 1500, "DamageRadius": 160, "AttackRange": 300, "IsFlying": true }));
    });
    let mine = json!([{ "defId": "gold-mine", "x": 20, "y": 20 }]);
    let plan = deploys(json!([{ "tick": 0, "troop": "Burster", "x": 21.5, "y": 18.0 }]));
    assert_eq!(lost_by(&data, mine.clone(), plan.clone(), 18, 0), 0);
    assert_eq!(lost_by(&data, mine.clone(), plan.clone(), 19, 0), 9666);
    assert_eq!(lost_by(&data, mine.clone(), plan.clone(), 127, 0), 10 * 9666);
    assert_eq!(lost_by(&data, mine, plan, 131, 0), 11 * 9666);
}

#[test]
fn a_bowlers_boulder_lands_again_past_its_target_and_no_more() {
    // Bowler level 10: DPS 160, AttackSpeed 2200 (35200 a hit), NewTargetAttackDelay 1100 ms = 68 ticks, DamageRadius
    // 30, ProjectileBounces 2, ChainShootingDistance 400. Thrown from (21, 17.5) at Hut A (centre (21, 21)), it lands
    // again 4 tiles on at (21, 25), inside Hut B's base; two landings in all (rules::TROOP_PROJECTILE_BOUNCES_COUNT_
    // IMPACTS), so Hut C's base around (21, 29) is left alone.
    let data = rows(|v| {
        v["troops"]["Roller"] = troop(json!({ "DPS": 160, "AttackSpeed": 2200, "NewTargetAttackDelay": 1100, "DamageRadius": 30,
            "AttackRange": 300, "ProjectileBounces": 2, "ChainShootingDistance": 400 }));
    });
    let objects = json!([{ "defId": "hut", "x": 20, "y": 20 }, { "defId": "hut", "x": 20, "y": 24 }, { "defId": "hut", "x": 20, "y": 28 }]);
    let mut b = battle(&data, objects, deploys(json!([{ "tick": 0, "troop": "Roller", "x": 21.0, "y": 17.5 }])));
    step_to(&mut b, 68);
    assert_eq!((lost(&b, 0), lost(&b, 1)), (0, 0));
    step_to(&mut b, 69);
    assert_eq!((lost(&b, 0), lost(&b, 1), lost(&b, 2)), (35_200, 35_200, 0));
}

#[test]
fn a_super_archers_arrow_flies_on_through_its_target() {
    // Super Archer level 10: DPS 170, AttackSpeed 1500 (25500 a hit, first at 93 ticks), range 600,
    // PenetratingExtraRange 400, PenetratingRadius 30. From (21, 16) at Hut A (centre (21, 21), 5 tiles), the arrow
    // goes on to 9 tiles: Hut B's base (y 24 to 26) is on the line, Hut C's (y 28 to 30) past its end.
    let data = rows(|v| {
        v["troops"]["Piercer"] = troop(json!({ "DPS": 170, "AttackSpeed": 1500, "AttackRange": 600, "PenetratingProjectile": true,
            "PenetratingExtraRange": 400, "PenetratingRadius": 30 }));
    });
    let objects = json!([{ "defId": "hut", "x": 20, "y": 20 }, { "defId": "hut", "x": 20, "y": 24 }, { "defId": "hut", "x": 20, "y": 28 }]);
    let mut b = battle(&data, objects, deploys(json!([{ "tick": 0, "troop": "Piercer", "x": 21.0, "y": 16.0 }])));
    step_to(&mut b, 94);
    assert_eq!((lost(&b, 0), lost(&b, 1), lost(&b, 2)), (25_500, 25_500, 0));
}

#[test]
fn an_ice_golems_hits_slow_the_defense_it_hits() {
    // Ice Golem: FrostOnHitPercent 50, FrostOnHitTime 2000 ms = 125 ticks. Its first hit on the Archer Tower comes a
    // full interval (2000 ms = 125 ticks) after it is in reach, and slows the tower's attacks by half until 250.
    let data = rows(|v| {
        v["troops"]["Chiller"] = troop(json!({ "DPS": 56, "AttackSpeed": 2000, "AttackRange": 100, "FrostOnHitPercent": 50,
            "FrostOnHitTime": 2000 }));
    });
    let mut b = battle(&data, json!([{ "defId": "archer-tower", "x": 10, "y": 10 }]), deploys(json!([{ "tick": 0, "troop": "Chiller", "x": 11.5, "y": 9.5 }])));
    step_to(&mut b, 126);
    let slow = b.buildings[0].fx.attack_slow;
    assert_eq!((slow.value, slow.until), (-50, 250));
}

#[test]
fn a_headhunter_turns_to_a_defending_hero_and_hits_it_four_times_as_hard() {
    // Headhunter level 4: DPS 135, AttackSpeed 600 (8100 a hit), HeroDamageMultiplier 400, PreferHeroes; its range
    // is stretched to 10 tiles here so that it hits from where it stands. It stands at tile (10, 10); the Clan Castle at (10, 13) lets a Barbarian out at once, 2428 units away; the
    // Queen's banner at (17, 10) is 4128 away and she walks in (tests/heroes_pets.rs: by tick 60 she is inside the
    // 7-tile retaliation radius, still further than the Barbarian). It has turned to her
    // (rules::TROOP_PREFER_HEROES_IN_RETALIATION_RADIUS), and each of its hits takes 32400 off her.
    let data = rows(|v| {
        v["troops"]["Hunter"] = troop(json!({ "DPS": 135, "AttackSpeed": 600, "AttackRange": 1000, "HeroDamageMultiplier": 400,
            "PreferHeroes": true }));
    });
    let objects = json!([{ "defId": "hero-banner", "x": 17, "y": 10, "mode": "queen" }, { "defId": "clan-castle", "x": 10, "y": 13, "troops": "1x0" }]);
    let mut b = battle(&data, objects, deploys(json!([{ "tick": 0, "troop": "Hunter", "x": 10.0, "y": 10.0 }])));
    let queen = b.defenders.iter().position(|d| d.spec.name == "Queen").unwrap();
    step_to(&mut b, 60);
    assert_eq!(b.troops[0].foe, Some(queen));
    let full = b.defenders[queen].spec.hp;
    while b.defenders[queen].hp == full && b.tick < 1000 {
        b.step();
    }
    assert_eq!(full - b.defenders[queen].hp, 32_400);
}

#[test]
fn an_electro_titans_aura_hits_buildings_around_it_but_not_walls() {
    // Electro Titan Aura level 5: Damage 60 (6000) every 400 ms (25 ticks) from HitTimeMS 400 after the Titan comes,
    // Radius 350, ImmunityWalls. The mine's base and a wall lie within 3.5 tiles of the Titan; pulses at ticks 25,
    // 50, 75, 100: four through tick 100.
    let data = rows(|v| {
        v["troops"]["Titan"] = troop(json!({ "AuraSpell": "Titan Aura", "AuraSpellLevel": 1 }));
        v["referenced"]["spells"]["Titan Aura"] = entity(json!({ "Damage": 60, "HitTimeMS": 400, "TimeBetweenHitsMS": 400,
            "NumberOfHits": 4000, "Radius": 350, "HeroDamageMultiplier": 25, "ImmunityWalls": true }));
    });
    let objects = json!([{ "defId": "gold-mine", "x": 20, "y": 20 }, { "defId": "wall", "x": 21, "y": 17 }]);
    let mut b = battle(&data, objects, deploys(json!([{ "tick": 0, "troop": "Titan", "x": 21.5, "y": 18.5 }])));
    step_to(&mut b, 101);
    assert_eq!((lost(&b, 0), lost(&b, 1)), (4 * 6000, 0));
    assert!(!b.warnings.iter().any(|w| w.contains("AuraSpell")), "{:?}", b.warnings);
}

#[test]
fn an_apprentice_wardens_aura_gives_others_extra_health_but_not_itself() {
    // Apprentice Aura level 4: ExtraHealthPermil 260 within 7 tiles, DoesNotAffectOwner, first pulse 300 ms = 18
    // ticks in. A Barbarian (310 HP) beside it goes to 310 x 1.26 = 390.6 HP; the Apprentice keeps 100000.
    let data = rows(|v| {
        v["troops"]["Apprentice"] = troop(json!({ "AuraSpell": "Growth Aura", "AuraSpellLevel": 1 }));
        v["referenced"]["spells"]["Growth Aura"] = entity(json!({ "ExtraHealthPermil": 260, "HitTimeMS": 300, "TimeBetweenHitsMS": 300,
            "NumberOfHits": 4000, "Radius": 700, "DoesNotAffectOwner": true, "ImmunitySiegeMachines": true }));
    });
    let mut b = battle(&data, json!([{ "defId": "gold-mine", "x": 30, "y": 30 }]),
        deploys(json!([{ "tick": 0, "troop": "Apprentice", "x": 5.0, "y": 5.0 }, { "tick": 0, "troop": "Barbarian", "x": 6.0, "y": 5.0 }])));
    step_to(&mut b, 19);
    assert_eq!((b.troop_max_hp(0), b.troop_max_hp(1)), (10_000_000, 39_060));
}

/// Ticks the units named `name` came onto the field, in order.
fn arrivals(events: &[Event], name: &str) -> Vec<i64> {
    deployed(events, name).into_iter().map(|d| d.0).collect()
}

#[test]
fn a_witch_stands_through_her_summon_time_and_brings_skeletons_on_her_cooldown_up_to_her_limit() {
    // Witch level 8: SummonTroopCount 5, SummonCooldown 7000 ms (437 ticks), SummonLimit 16, SummonTime 875 ms (54
    // ticks), no SummonDelay. Summons start at 0, 54 + 437 = 491, 545 + 437 = 982 and 1473; each group comes 54 ticks
    // after its start (rules::SUMMON_TIME_HOLDS_SUMMONER): 5, 5, 5, then 1 to make 16. At 1527 + 437 = 1964 she has no
    // room, so she skips that summon without a pause and looks again at 2401; with her skeletons gone by then, 5 come
    // at 2455 (a pause at 1964 would put them at 2509).
    let data = rows(|v| {
        v["troops"]["Necro"] = troop(json!({ "SummonTroop": "Bones", "SummonLevel": 1, "SummonTroopCount": 5, "SummonCooldown": 7000,
            "SummonLimit": 16, "SummonTime": 875, "SecondarySpawnDist": 150 }));
        v["referenced"]["characters"]["Bones"] = troop(json!({ "DPS": 10 }));
    });
    let mut b = battle(&data, json!([{ "defId": "gold-mine", "x": 40, "y": 40 }]), deploys(json!([{ "tick": 0, "troop": "Necro", "x": 5.0, "y": 5.0 }])));
    step_to(&mut b, 2100);
    let mut want = vec![54; 5];
    want.extend([545; 5]);
    want.extend([1036; 5]);
    want.push(1527);
    assert_eq!(arrivals(&b.events, "Bones"), want);
    for u in 1..b.troops.len() {
        b.troops[u].alive = false;
    }
    step_to(&mut b, 2600);
    want.extend([2455; 5]);
    assert_eq!(arrivals(&b.events, "Bones"), want);
}

#[test]
fn a_ruin_witch_raises_a_knight_from_each_rubble_and_dies_when_her_lifetime_summons_are_done() {
    // Ruin Witch-style row: SummonDelay 2000 ms (125 ticks), SummonTime 4000 ms (250), SummonCooldown 200 ms (12),
    // SummonLifetimeLimit 3 (the Ruin Witch's is 10), DiesWhenSpawnLimitReached, SummonPattern InFront,
    // ConsumeDebrisOnSummon. Two Huts lie in rubble from tick 1 (rules::DEBRIS_SUMMONS_NEED_RUBBLE): knights come at
    // 125 + 250 = 375 and 375 + 12 + 250 = 637; at 649 no rubble is left, so she waits; the third Hut falls at 700, she
    // starts again that tick, her third knight comes at 950 and she falls with it.
    let data = rows(|v| {
        v["troops"]["Ruin"] = troop(json!({ "SummonTroop": "Knight", "SummonLevel": 1, "SummonTroopCount": 1, "SummonDelay": 2000,
            "SummonCooldown": 200, "SummonLimit": 10, "SummonLifetimeLimit": 3, "SummonTime": 4000, "SummonPattern": "InFront",
            "DiesWhenSpawnLimitReached": true, "ConsumeDebrisOnSummon": true }));
        v["referenced"]["characters"]["Knight"] = troop(json!({ "DPS": 10 }));
    });
    let objects = json!([{ "defId": "hut", "x": 10, "y": 10 }, { "defId": "hut", "x": 14, "y": 10 }, { "defId": "hut", "x": 18, "y": 10 },
        { "defId": "gold-mine", "x": 40, "y": 40 }]);
    let mut b = battle(&data, objects, deploys(json!([{ "tick": 0, "troop": "Ruin", "x": 5.0, "y": 5.0 }])));
    step_to(&mut b, 1);
    b.buildings[0].alive = false;
    b.buildings[1].alive = false;
    step_to(&mut b, 700);
    assert_eq!(arrivals(&b.events, "Knight"), vec![375, 637]);
    b.buildings[2].alive = false;
    step_to(&mut b, 1000);
    assert_eq!(arrivals(&b.events, "Knight"), vec![375, 637, 950]);
    assert_eq!(died(&b.events, "Ruin"), vec![950]);
    assert!(b.warnings.iter().any(|w| w.starts_with("not simulated: Ruin walking to rubble")), "{:?}", b.warnings);
}

#[test]
fn a_miner_cannot_be_shot_while_it_burrows_to_its_target() {
    // Miner level 12: IsUnderground, Speed 400 (4 tiles a second), range 60. The Archer Tower (range 10 tiles) is the
    // nearest building; the Miner tunnels to it from 8.5 tiles off, out of every defense's sight, and comes up to hit it.
    let data = rows(|v| {
        v["troops"]["Digger"] = troop(json!({ "Hitpoints": 1000, "DPS": 195, "AttackSpeed": 1700, "AttackRange": 60, "Speed": 400,
            "IsUnderground": true }));
    });
    let mut b = battle(&data, json!([{ "defId": "archer-tower", "x": 10, "y": 10 }]), deploys(json!([{ "tick": 0, "troop": "Digger", "x": 2.0, "y": 11.5 }])));
    step_to(&mut b, 60);
    assert!(!b.troops[0].targetable(b.tick));
    assert_eq!(b.troops[0].hp, 100_000);
    step_to(&mut b, 400);
    assert!(b.troops[0].targetable(b.tick));
    assert!(b.troops[0].hp < 100_000 && lost(&b, 0) > 0);
}

#[test]
fn a_smarter_healer_keeps_to_the_heaviest_unit_not_the_nearest() {
    // USE_SMARTER_HEALER: a Golem (HealerWeight 5) 10 tiles off outweighs a Barbarian (no column: weight 1) beside the
    // Healer (rules::HEALER_PICKS_HIGHEST_WEIGHT); the Healer (Speed 200) flies to the Golem.
    let data = rows(|v| {
        v["globals"]["USE_SMARTER_HEALER"] = json!({ "levels": [{ "BooleanValue": true }] });
        v["troops"]["Medic"] = troop(json!({ "DPS": -82, "AttackSpeed": 700, "AttackRange": 450, "DamageRadius": 150, "Speed": 200,
            "IsFlying": true, "GroundTargets": true }));
        v["troops"]["Golem"] = troop(json!({ "DPS": 1, "HealerWeight": 5 }));
    });
    let plan = deploys(json!([
        { "tick": 0, "troop": "Medic", "x": 5.0, "y": 5.0 },
        { "tick": 0, "troop": "Barbarian", "x": 6.0, "y": 5.0 },
        { "tick": 0, "troop": "Golem", "x": 15.0, "y": 5.0 }
    ]));
    let mut b = battle(&data, json!([{ "defId": "gold-mine", "x": 40, "y": 40 }]), plan);
    // 10 tiles less its 4.5-tile range at 2 tiles a second: there within 165 ticks.
    step_to(&mut b, 200);
    let (medic, golem) = (b.troops[0].pos, b.troops[2].pos);
    assert!(dist2(medic, golem) <= (450 * 512 / 100) * (450 * 512 / 100), "{medic:?} {golem:?}");
}

#[test]
fn a_druids_heal_bounces_to_two_more_units_flyers_included_and_heroes_get_more() {
    // Druid level 6: DPS -115 over 1000 ms (11500 a heal), CoolDownOverride 450 (first heal 550 ms = 34 ticks in),
    // range 500, ProjectileBounces 3 with MaxBounceDistance 450: the patient and the two nearest units not yet healed
    // within 4.5 tiles of the last one (rules::TROOP_PROJECTILE_BOUNCES_COUNT_IMPACTS). Units 1 to 4 stand 2 tiles
    // apart in a row, unit 3 a flyer; each has lost 50000. The heal reaches 1, 2 and 3, not 4.
    let data = rows(|v| {
        v["troops"]["Druid"] = troop(json!({ "DPS": -115, "AttackSpeed": 1000, "CoolDownOverride": 450, "AttackRange": 500,
            "ProjectileBounces": 3, "Projectile": "Honey", "AirTargets": true, "GroundTargets": true, "HeroDamageMultiplier": 115,
            "SecondaryTroop": "Barbarian", "SecondaryTroopCnt": 1 }));
        v["troops"]["Flyer"] = troop(json!({ "IsFlying": true }));
        v["referenced"]["projectiles"]["Honey"] = entity(json!({ "Speed": 1200, "MaxBounceDistance": 450 }));
    });
    let plan = deploys(json!([
        { "tick": 0, "troop": "Druid", "x": 5.0, "y": 5.0 },
        { "tick": 0, "troop": "Giant", "x": 7.0, "y": 5.0 },
        { "tick": 0, "troop": "Giant", "x": 9.0, "y": 5.0 },
        { "tick": 0, "troop": "Flyer", "x": 11.0, "y": 5.0 },
        { "tick": 0, "troop": "Giant", "x": 13.0, "y": 5.0 }
    ]));
    let mut b = battle(&data, json!([{ "defId": "gold-mine", "x": 40, "y": 40 }]), plan);
    step_to(&mut b, 1);
    for u in 1..5 {
        b.troops[u].hp -= 50_000;
    }
    // The Giants walk off to the mine; the heal comes before they have gone 0.2 tiles apart.
    step_to(&mut b, 35);
    let healed: Vec<i64> = (1..5).map(|u| b.troop_max_hp(u) - b.troops[u].hp).collect();
    assert_eq!(healed, vec![50_000 - 11_500, 50_000 - 11_500, 50_000 - 11_500, 50_000]);
}

#[test]
fn a_druid_becomes_a_bear_after_her_evolve_time_without_dying() {
    // Druid: EvolveToCharacter Bear, EvolveTime 30000 ms = 1875 ticks (rules::EVOLVE_AFTER_EVOLVE_TIME). The Bear comes
    // where she stands, at her level, and her death's SecondaryTroop (a Barbarian here) is not left.
    let data = rows(|v| {
        v["troops"]["Druid"] = troop(json!({ "DPS": -115, "AttackSpeed": 1000, "AttackRange": 500, "EvolveToCharacter": "Bear",
            "EvolveTime": 30000, "SecondaryTroop": "Barbarian", "SecondaryTroopCnt": 1 }));
        v["referenced"]["characters"]["Bear"] = troop(json!({ "Hitpoints": 2750, "DPS": 225, "AttackSpeed": 1000 }));
    });
    let mut b = battle(&data, json!([{ "defId": "gold-mine", "x": 40, "y": 40 }]), deploys(json!([{ "tick": 0, "troop": "Druid", "x": 5.0, "y": 5.0 }])));
    step_to(&mut b, 1880);
    assert_eq!(arrivals(&b.events, "Bear"), vec![1875]);
    assert!(!b.troops[0].alive);
    assert!(died(&b.events, "Druid").is_empty() && arrivals(&b.events, "Barbarian").is_empty());
    assert_eq!(b.troops[1].pos, b.troops[0].pos);
}

#[test]
fn an_archers_arrow_takes_its_flight_time_to_land() {
    // Archer: Projectile speed 1400 (7168 units a second). From (21.5, 17.5) to the mine's centre (21.5, 21.5), 2048
    // units: 2048 x 60 / 7168 = 17 ticks (rules::TROOP_HITS_TRAVEL). Shot at 1000 / 16 = 62 ticks, it lands at 79.
    let data = rows(|v| {
        v["troops"]["Bowman"] = troop(json!({ "DPS": 100, "AttackSpeed": 1000, "AttackRange": 350, "Projectile": "Arrow" }));
        v["referenced"]["projectiles"]["Arrow"] = entity(json!({ "Speed": 1400 }));
    });
    let mine = json!([{ "defId": "gold-mine", "x": 20, "y": 20 }]);
    let plan = deploys(json!([{ "tick": 0, "troop": "Bowman", "x": 21.5, "y": 17.5 }]));
    assert_eq!(lost_by(&data, mine.clone(), plan.clone(), 79, 0), 0);
    assert_eq!(lost_by(&data, mine, plan, 80, 0), 10_000);
}

#[test]
fn troop_rows_without_these_columns_stay_plain() {
    // A Barbarian, a Dragon-like flyer and a Balloon-like bomber have no column of this track: no extension.
    let data = rows(|v| {
        v["troops"]["Drake"] = troop(json!({ "DPS": 100, "AttackRange": 250, "IsFlying": true }));
    });
    let mut b = battle(&data, json!([{ "defId": "gold-mine", "x": 20, "y": 20 }]),
        deploys(json!([{ "tick": 0, "troop": "Barbarian", "x": 2.0, "y": 2.0 }, { "tick": 0, "troop": "Drake", "x": 3.0, "y": 2.0 }])));
    step_to(&mut b, 2);
    assert!(b.troops.iter().all(|t| t.ext.is_none()));
}

#[test]
fn a_smarter_healer_weighs_a_row_without_the_column_above_one_set_to_zero() {
    // A Wall Breaker-style row sets HealerWeight 0; a Barbarian has no column and weighs DEFAULT_HEALER_WEIGHT (1),
    // so the Healer leaves the Breaker beside it for the Barbarian 8 tiles off.
    let data = rows(|v| {
        v["globals"]["USE_SMARTER_HEALER"] = json!({ "levels": [{ "BooleanValue": true }] });
        v["troops"]["Medic"] = troop(json!({ "DPS": -82, "AttackSpeed": 700, "AttackRange": 450, "DamageRadius": 150, "Speed": 200,
            "IsFlying": true, "GroundTargets": true }));
        v["troops"]["Breaker"] = troop(json!({ "DPS": 1, "HealerWeight": 0 }));
        v["troops"]["Barbarian"]["levels"][0]["Speed"] = json!(0);
    });
    let plan = deploys(json!([
        { "tick": 0, "troop": "Medic", "x": 5.0, "y": 5.0 },
        { "tick": 0, "troop": "Breaker", "x": 6.0, "y": 5.0 },
        { "tick": 0, "troop": "Barbarian", "x": 13.0, "y": 5.0 }
    ]));
    let mut b = battle(&data, json!([{ "defId": "gold-mine", "x": 40, "y": 40 }]), plan);
    // 8 tiles less its 4.5-tile range at 2 tiles a second: there within 110 ticks.
    step_to(&mut b, 150);
    let (medic, barbarian) = (b.troops[0].pos, b.troops[2].pos);
    assert!(dist2(medic, barbarian) <= (450 * 512 / 100) * (450 * 512 / 100), "{medic:?} {barbarian:?}");
}

#[test]
fn an_apprentice_warden_follows_a_group_rather_than_the_building_beside_it() {
    // Apprentice Warden: FightWithGroups, TargetGroupsMinWeight 1000, TargetGroupsRadius 500, TargetGroupsRange 1300.
    // Two units of FriendlyGroupWeight 600 stand together 10 tiles off: a group of 1200. The Apprentice (Speed 200,
    // 2 tiles a second, range 5 tiles) walks to them (rules::TROOP_FIGHTS_WITH_GROUPS) instead of hitting the mine
    // whose base is 2 tiles from where it lands.
    let data = rows(|v| {
        v["troops"]["Apprentice"] = troop(json!({ "DPS": 215, "AttackSpeed": 900, "AttackRange": 500, "Speed": 200, "FightWithGroups": true,
            "TargetGroupsMinWeight": 1000, "TargetGroupsRadius": 500, "TargetGroupsRange": 1300 }));
        v["troops"]["Brute"] = troop(json!({ "DPS": 1, "FriendlyGroupWeight": 600 }));
    });
    let plan = deploys(json!([
        { "tick": 0, "troop": "Apprentice", "x": 5.0, "y": 5.0 },
        { "tick": 0, "troop": "Brute", "x": 15.0, "y": 5.0 },
        { "tick": 0, "troop": "Brute", "x": 15.0, "y": 5.5 }
    ]));
    let mut b = battle(&data, json!([{ "defId": "gold-mine", "x": 4, "y": 7 }]), plan);
    step_to(&mut b, 200);
    assert!(b.troops[0].pos.x > 10 * 512, "{:?}", b.troops[0].pos);
    assert_eq!(lost(&b, 0), 0);
}
