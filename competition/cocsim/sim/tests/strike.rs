//! The strike track on the synthetic export: attack spells and ability effects on buildings, walls and defending
//! units. Every row below is made up; expected ticks and damage are worked out by hand in the comments.
//! Units: 1 tick = 16 ms; hit points in hundredths; a spell's first pulse comes HitTimeMS after its cast.

mod common;

use cocsim::battle::{Battle, DefenderRole, Event, Timed};
use cocsim::data::GameData;
use cocsim::rules;
use common::*;
use serde_json::{json, Value};

fn strike_data() -> GameData {
    data_with(|v| {
        v["army"]["spell_housing"] = json!(20);
        v["globals"]["GUARDIAN_POISON_SPEED_MULTIPLIER"] = json!({ "levels": [{ "NumberValue": 30 }] });
        v["globals"]["GUARDIAN_POISON_ATTACK_SPEED_MULTIPLIER"] = json!({ "levels": [{ "NumberValue": 30 }] });
        let b = &mut v["buildings"];
        b["Air Defense"] = entity(json!({ "BuildingClass": "Defense", "Width": 3, "Hitpoints": 2000 }));
        b["Gold Storage"] = entity(json!({ "BuildingClass": "Resource", "Width": 3, "Hitpoints": 2000, "MaxStoredGold": 1000 }));
        b["Clan Castle"] = entity(json!({ "BuildingClass": "Army", "Width": 3, "Hitpoints": 2000, "Bunker": true }));
        b["Inferno Tower"] = entity(json!({ "BuildingClass": "Defense", "Width": 2, "BuildingW": 2, "Hitpoints": 5000,
            "DPS": 10, "DPSLv2": 100, "DPSLv3": 1000, "Lv2SwitchTime": 160, "Lv3SwitchTime": 320, "IncreasingDamage": true,
            "AttackSpeed": 128, "AttackRange": 900, "GroundTargets": true, "AirTargets": true }));
        let t = &mut v["troops"];
        t["Dummy"] = entity(json!({ "Hitpoints": 100000, "DPS": 1, "AttackSpeed": 1000, "AttackRange": 40, "Speed": 0, "HousingSpace": 1 }));
        t["Digger"] = entity(json!({ "Hitpoints": 310, "DPS": 51, "AttackSpeed": 1000, "AttackRange": 40, "Speed": 200,
            "HousingSpace": 1, "SpecialAbilities": "SurfaceStun", "SpecialAbilitiesLevel": "1" }));
        let s = &mut v["spells"];
        s["Zap"] = entity(json!({ "HousingSpace": 1, "Damage": 720, "NumberOfHits": 2, "TimeBetweenHitsMS": 400, "HitTimeMS": 100,
            "Radius": 200, "StunTimeMS": 100, "FreezeTimeMS": 100, "ImmunityStorages": true, "ImmunityTH_CC": true }));
        s["Stun"] = entity(json!({ "HousingSpace": 1, "StunTimeMS": 1000, "Radius": 200, "NumberOfHits": 1 }));
        s["Chill"] = entity(json!({ "HousingSpace": 1, "FreezeTimeMS": 320, "Radius": 200, "NumberOfHits": 1 }));
        s["Freeze"] = entity(json!({ "HousingSpace": 1, "FreezeTimeMS": 6000, "FreezeOuterTimeMS": 5400, "Radius": 350,
            "NumberOfHits": 1, "HitTimeMS": 400 }));
        s["Quake"] = entity(json!({ "HousingSpace": 1, "BuildingDamagePermil": 58, "TroopDamagePermil": 29, "NumberOfHits": 5,
            "TimeBetweenHitsMS": 400, "HitTimeMS": 400, "Radius": 470, "PreferredTarget": "Wall", "PreferredTargetDamageMod": 5,
            "ImmunityStorages": true, "TargetInfoString": "TID_INFO_TARGET_TYPE_GROUND" }));
        s["Toxin"] = entity(json!({ "HousingSpace": 1, "PoisonDPS": 380, "NumberOfHits": 40, "TimeBetweenHitsMS": 400, "HitTimeMS": 400,
            "Radius": 400, "SpeedBoost": -52, "AttackSpeedBoost": -74, "BoostTimeMS": 500, "PoisonIncreaseSlowly": true,
            "BoostLinkedToPoison": true, "HeroDamageMultiplier": 5, "GuardianDamageMultiplier": 30, "PoisonAffectAir": true,
            "ImmunityOtherBuildings": true, "ImmunityStorages": true, "ImmunityTH_CC": true, "ImmunityWalls": true }));
        s["Growth"] = entity(json!({ "HousingSpace": 1, "FreezeTimeMS": 26000, "FreezeOuterTimeMS": 26000, "InvisibilityTime": 26000,
            "ShieldProtectionPercent": 100, "ShieldTime": 26000, "Overgrowth": true, "Radius": 600, "NumberOfHits": 1,
            "HitTimeMS": 400, "NumTombStones": 40, "TombStone": "Grass", "ImmunityHeroes": true, "ImmunityGuardians": true,
            "ImmunityOtherCharacters": true, "ImmunityWalls": true }));
        s["Smash"] = entity(json!({ "HousingSpace": 1, "BuildingDamagePermil": 80, "DestroyWalls": true, "Radius": 400, "NumberOfHits": 1 }));
        v["referenced"]["special_abilities"]["SurfaceStun"] =
            entity(json!({ "ActiveAfterNumHits": 1, "MaxActivations": 1, "StunTargetOnActivateTime": 1000, "DeactivateAfterTime": 1 }));
        v["referenced"]["special_abilities"]["KingBlast"] =
            entity(json!({ "ActiveAfterPlayerInput": true, "MaxActivations": 1, "DeactivateAfterTime": 1, "SelfSpell": "Blast", "SelfSpellLevel": 1 }));
        v["referenced"]["spells"]["Blast"] = entity(json!({ "Damage": 500, "Radius": 1000, "ConeAngle": 60, "NumberOfHits": 1 }));
        v["equipment"]["Blower"] =
            entity(json!({ "AllowedCharacters": "King;", "RequiredBlacksmithLevel": 1, "MainAbilities": "KingBlast", "MainAbilityLevels": "1" }));
    })
}

/// A battle with `spells` in the army and `casts` as (tick, spell, x, y), kept open so it runs without troops.
fn cast_battle(data: &GameData, objects: Value, spells: Value, casts: &[(i64, &str, f64, f64)]) -> Battle {
    let actions: Vec<Value> =
        casts.iter().map(|&(tick, spell, x, y)| json!({ "type": "cast", "tick": tick, "spell": spell, "x": x, "y": y })).collect();
    let mut b = battle(data, objects, json!({ "army": { "spells": spells }, "actions": actions }));
    b.hold_open = true;
    b
}

fn building(b: &Battle, name: &str) -> usize {
    b.buildings.iter().position(|x| x.spec.name == name).unwrap()
}

fn destroyed(events: &[Event], name: &str) -> Vec<i64> {
    events.iter().filter_map(|e| match e {
        Event::Destroyed { tick, building, .. } if building == name => Some(*tick),
        _ => None,
    }).collect()
}

#[test]
fn lightning_bolts_hit_buildings_and_stun_but_spare_storages_town_hall_and_castle() {
    let data = strike_data();
    let objects = json!([{ "defId": "air-defense", "x": 10, "y": 10 }, { "defId": "gold-storage", "x": 20, "y": 10 },
                         { "defId": "town-hall", "x": 30, "y": 10 }, { "defId": "clan-castle", "x": 10, "y": 20 }]);
    // One Zap on each centre at tick 0: bolts at 0 + 100 ms (6 ticks) and 6 + 400 ms (25 ticks) = 31.
    let mut b = cast_battle(&data, objects, json!({ "Zap": 4 }),
        &[(0, "Zap", 11.5, 11.5), (0, "Zap", 21.5, 11.5), (0, "Zap", 32.0, 12.0), (0, "Zap", 11.5, 21.5)]);
    step_to(&mut b, 7);
    let ad = building(&b, "Air Defense");
    // 2000 HP = 200000; one 720 bolt = 72000. Stunned and frozen 100 ms = 6 ticks from the bolt at tick 6.
    assert_eq!(b.buildings[ad].hp, 128_000);
    assert_eq!((b.buildings[ad].fx.stunned_until, b.buildings[ad].fx.frozen_until), (12, 12));
    step_to(&mut b, 32);
    assert_eq!(b.buildings[ad].hp, 56_000);
    assert_eq!(b.buildings[ad].fx.stunned_until, 37);
    // ImmunityStorages and ImmunityTH_CC (the Town Hall class, the Bunker column): untouched and not stunned.
    for (name, hp) in [("Gold Storage", 200_000), ("Town Hall", 100_000), ("Clan Castle", 200_000)] {
        let k = building(&b, name);
        assert_eq!((b.buildings[k].hp, b.buildings[k].fx.stunned_until), (hp, 0), "{name}");
    }
    assert!(!b.warnings.iter().any(|w| w.contains("strike track")), "{:?}", b.warnings);
}

#[test]
fn a_stunned_defense_holds_fire_then_aims_again() {
    let data = strike_data();
    let p = |casts: Value| json!({ "army": { "spells": { "Stun": 1 } },
        "deploys": [{ "tick": 0, "troop": "Barbarian", "x": 11.5, "y": 3.0 }], "actions": casts });
    // Without the stun the tower shoots at 0, 31, 62, 93, 124: five 7250 shots kill the 31000 Barbarian at 124.
    let out = run(&data, json!([{ "defId": "archer-tower", "x": 10, "y": 10 }]), p(json!([])));
    assert_eq!(died(&out.events, "Barbarian"), vec![124]);
    // Stun cast at 20 on the tower (no HitTimeMS: it pulses at 20) for 1000 ms = 62 ticks, to tick 82. After the shot
    // at 0 the tower is stunned at 31 and 62 and drops its target; at 82 it acquires again and fires (no wind-up),
    // then 113, 144 and 175: the fifth shot kills at 175.
    let out = run(&data, json!([{ "defId": "archer-tower", "x": 10, "y": 10 }]),
                  p(json!([{ "type": "cast", "tick": 20, "spell": "Stun", "x": 11.5, "y": 11.5 }])));
    assert_eq!(died(&out.events, "Barbarian"), vec![175]);
}

#[test]
fn a_freeze_resets_an_inferno_ramp() {
    let data = strike_data();
    let mut b = battle(&data, json!([{ "defId": "inferno-tower", "x": 10, "y": 10 }]), json!({
        "army": { "spells": { "Chill": 1 } },
        "deploys": [{ "tick": 0, "troop": "Dummy", "x": 11.0, "y": 5.0 }],
        "actions": [{ "type": "cast", "tick": 25, "spell": "Chill", "x": 11.0, "y": 11.0 }]
    }));
    // Shots every 8 ticks; 10 DPS (128) until 10 ticks on target, 100 DPS (1280) until 20, then 1000 DPS (12800):
    // ticks 0, 8 -> 128; 16 -> 1280; 24 -> 12800. The Chill pulses at 25 and freezes 320 ms = 20 ticks, to 45.
    step_to(&mut b, 45);
    let before = 128 + 128 + 1280 + 12800;
    assert_eq!(10_000_000 - b.troops[0].hp, before);
    // Thawed at 45, the tower starts over at 10 DPS: 45, 53 -> 128; 61 -> 1280.
    step_to(&mut b, 62);
    assert_eq!(10_000_000 - b.troops[0].hp, before + 128 + 128 + 1280);
}

#[test]
fn freeze_lasts_less_toward_the_edge() {
    let data = strike_data();
    let objects = json!([{ "defId": "air-defense", "x": 10, "y": 10 }, { "defId": "hero-banner", "x": 12, "y": 10, "mode": "queen" }]);
    let mut b = cast_battle(&data, objects, json!({ "Freeze": 1 }), &[(0, "Freeze", 11.5, 11.5)]);
    step_to(&mut b, 26);
    // Pulse at 400 ms = tick 25. FreezeTimeMS 6000 = 375 ticks at the centre (the Air Defense centre), 5400 = 337 at
    // the 3.5-tile edge (1792 units). The Queen stands at tile (13, 11): 768 and 256 units away, isqrt(655360) = 809,
    // so 375 - 38 * 809 / 1792 = 358 ticks.
    let ad = building(&b, "Air Defense");
    assert_eq!(b.buildings[ad].fx.frozen_until, 25 + 375);
    assert_eq!(b.defenders[0].fx.frozen_until, 25 + 358);
    assert_eq!(rules::freeze_ticks(375, 337, 1792, 1792), 337);
}

#[test]
fn earthquakes_take_a_share_of_max_hp_walls_five_times_and_weaken_when_repeated() {
    let data = strike_data();
    let objects = json!([{ "defId": "air-defense", "x": 10, "y": 10 }, { "defId": "wall", "x": 14, "y": 11 },
                         { "defId": "gold-storage", "x": 10, "y": 14 }, { "defId": "hero-banner", "x": 11, "y": 8, "mode": "queen" }]);
    let mut b = cast_battle(&data, objects, json!({ "Quake": 3 }),
        &[(0, "Quake", 11.5, 11.5), (200, "Quake", 11.5, 11.5), (400, "Quake", 11.5, 11.5)]);
    // Pulses at 25, 50, 75, 100, 125. Air Defense 200000: 58 permil = 11600 a pulse, 58000 for the quake.
    // Wall 100000 (3 tiles off): 5800 x 5 = 29000 a pulse, so it falls on the fourth pulse, tick 100. This pins
    // rules::PREFERRED_TARGET_MULTIPLIES_ALL_DAMAGE: 4 x 29 percent passes 100, so one quake breaks every wall in its
    // reach whatever the wall's hit points (multiplying Damage only, a Damage-less quake would take 5 x 5.8 percent).
    // Queen (2.55 tiles off) 70000: TroopDamagePermil 29 = 2030 a pulse. The storage (4 tiles off) is immune.
    step_to(&mut b, 126);
    let ad = building(&b, "Air Defense");
    assert_eq!(b.buildings[ad].hp, 142_000);
    assert_eq!(destroyed(&b.events, "Wall"), vec![100]);
    assert_eq!(b.buildings[building(&b, "Gold Storage")].hp, 200_000);
    assert_eq!(b.defenders[0].hp, 70_000 - 5 * 2030);
    // The second quake on the same building does a third: 11600 / 3 = 3866 a pulse.
    step_to(&mut b, 326);
    assert_eq!(b.buildings[ad].hp, 142_000 - 5 * 3866);
    // The third a fifth: 11600 / 5 = 2320 a pulse. Troops take TroopDamagePermil in full each time.
    step_to(&mut b, 526);
    assert_eq!(b.buildings[ad].hp, 142_000 - 5 * 3866 - 5 * 2320);
    assert_eq!(b.defenders[0].hp, 70_000 - 15 * 2030);
    assert_eq!((rules::quake_divisor(1), rules::quake_divisor(4)), (1, 7));
}

#[test]
fn poison_ramps_up_slows_and_spares_heroes_and_guardians() {
    let data = strike_data();
    let objects = json!([{ "defId": "hero-banner", "x": 20, "y": 20, "mode": "queen" }, { "defId": "hero-banner", "x": 22, "y": 20, "mode": "queen" },
                         { "defId": "hero-banner", "x": 20, "y": 22, "mode": "queen" }, { "defId": "archer-tower", "x": 23, "y": 23 }]);
    let mut b = cast_battle(&data, objects, json!({ "Toxin": 1 }), &[(0, "Toxin", 22.0, 22.0)]);
    // Defenders 0, 1, 2 stand at tiles (21, 21), (23, 21), (21, 23), 1.41 tiles from the cloud: a hero, a guardian
    // and a Clan Castle troop.
    b.defenders[1].role = DefenderRole::Guardian;
    b.defenders[2].role = DefenderRole::ClanCastle;
    step_to(&mut b, 26);
    // Pulse 1 at 25: 380 DPS x 400 ms = 15200 at full strength, ramping 20% a pulse: 3040.
    // Hero x5%: 152; guardian x30%: 912; others in full: 3040.
    assert_eq!([b.defenders[0].hp, b.defenders[1].hp, b.defenders[2].hp], [70_000 - 152, 70_000 - 912, 70_000 - 3040]);
    // BoostLinkedToPoison: slows ramp too. -52 x 20% = -10, -74 x 20% = -14, for BoostTimeMS 500 = 31 ticks.
    // The guardian takes 30% (globals): -52 x 30% = -15 then x 20% = -3; -74 x 30% = -22 then -4.
    assert_eq!((b.defenders[0].fx.slow, b.defenders[0].fx.attack_slow), (Timed::new(-10, 56), Timed::new(-14, 56)));
    assert_eq!((b.defenders[1].fx.slow, b.defenders[1].fx.attack_slow), (Timed::new(-3, 56), Timed::new(-4, 56)));
    // Pulses 2-5 at 25-tick steps: 40, 60, 80, 100% = 6080, 9120, 12160, 15200; the hero's 5% of them 304, 456, 608, 760.
    step_to(&mut b, 126);
    assert_eq!(b.defenders[0].hp, 70_000 - (152 + 304 + 456 + 608 + 760));
    assert_eq!(b.defenders[1].hp, 70_000 - (912 + 1824 + 2736 + 3648 + 4560));
    assert_eq!(b.defenders[2].hp, 70_000 - (3040 + 6080 + 9120 + 12160 + 15200));
    assert_eq!((b.defenders[0].fx.slow, b.defenders[0].fx.attack_slow), (Timed::new(-52, 156), Timed::new(-74, 156)));
    // ImmunityOtherBuildings: the tower inside the cloud takes nothing.
    assert_eq!(b.buildings[0].hp, 180_000);
}

#[test]
fn overgrowth_puts_buildings_to_sleep_but_not_walls_or_heroes() {
    let data = strike_data();
    let objects = json!([{ "defId": "archer-tower", "x": 10, "y": 10 }, { "defId": "wall", "x": 12, "y": 8 },
                         { "defId": "hero-banner", "x": 13, "y": 13, "mode": "queen" }]);
    let mut b = battle(&data, objects, json!({
        "army": { "spells": { "Growth": 1, "Lightning": 1 } },
        "deploys": [{ "tick": 0, "troop": "Barbarian", "x": 11.5, "y": 3.0 }],
        "actions": [{ "type": "cast", "tick": 0, "spell": "Growth", "x": 11.5, "y": 11.5 },
                    { "type": "cast", "tick": 50, "spell": "Lightning", "x": 11.5, "y": 11.5 }]
    }));
    // The Queen banner is far from the Barbarian's path but chases it; keep it out of the picture.
    b.defenders[0].fx.frozen_until = 10_000;
    step_to(&mut b, 100);
    // Pulse at 400 ms = 25: 26000 ms = 1625 ticks inert, untargetable and invulnerable, to 1650.
    let fx = b.buildings[0].fx;
    assert_eq!((fx.inert_until, fx.untargetable_until, fx.invulnerable_until), (1650, 1650, 1650));
    // The tower's only shot was at tick 0 (7250); the Barbarian has nothing left to target. The Lightning (1000) at
    // 50 does nothing to the invulnerable tower.
    assert_eq!(b.troops[0].hp, 31_000 - 7_250);
    assert_eq!(b.buildings[0].hp, 180_000);
    // Walls and heroes are immune.
    assert_eq!(b.buildings[1].fx.inert_until, 0);
    assert_eq!(b.defenders[0].fx.inert_until, 0);
    assert!(b.warnings.contains(&"not simulated: spell Growth tombstones (NumTombStones)".to_string()), "{:?}", b.warnings);
}

#[test]
fn destroy_walls_flattens_walls_in_reach() {
    let data = strike_data();
    let objects = json!([{ "defId": "wall", "x": 10, "y": 10 }, { "defId": "wall", "x": 20, "y": 20 },
                         { "defId": "air-defense", "x": 12, "y": 10 }]);
    // Smash at the first wall's centre (10.5, 10.5), no HitTimeMS: it pulses at 0. The Air Defense centre (13.5, 11.5)
    // is 3.16 tiles off, inside the 4-tile radius: 80 permil of 200000 = 16000. The far wall stands.
    let mut b = cast_battle(&data, objects, json!({ "Smash": 1 }), &[(0, "Smash", 10.5, 10.5)]);
    step_to(&mut b, 1);
    assert_eq!(destroyed(&b.events, "Wall"), vec![0]);
    assert!(b.buildings[1].alive);
    assert_eq!(b.buildings[2].hp, 184_000);
}

#[test]
fn a_cone_self_spell_burns_only_toward_the_heros_target() {
    let data = strike_data();
    // The King lands at (11.5, 12); its target is the nearest building, A at (10, 16) (centre 11.5, 17.5, 5.5 tiles
    // ahead). B (centre 11.5, 5.5) is behind it and C (centre 17.5, 12.5) to its side, both outside the 60-degree cone.
    let objects = json!([{ "defId": "air-defense", "x": 10, "y": 16 }, { "defId": "air-defense", "x": 10, "y": 4 },
                         { "defId": "air-defense", "x": 16, "y": 11 }]);
    let mut b = battle(&data, objects, json!({
        "army": { "heroes": [{ "name": "King", "equipment": ["Blower"] }] },
        "actions": [{ "type": "deploy_hero", "tick": 0, "hero": "King", "x": 11.5, "y": 12.0 },
                    { "type": "ability", "hero": "King", "tick": 1 }]
    }));
    step_to(&mut b, 2);
    // The ability starts at 1 and its Blast (500 = 50000, radius 10 tiles, no HitTimeMS) pulses at once.
    assert_eq!(starts(&b.events, "KingBlast"), vec![1]);
    assert_eq!([b.buildings[0].hp, b.buildings[1].hp, b.buildings[2].hp], [150_000, 200_000, 200_000]);
}

#[test]
fn a_stun_on_activate_stuns_the_units_target() {
    let data = strike_data();
    // The Digger starts 0.3 tiles from the tower's solid base, in reach: its first hit comes one interval (62 ticks)
    // later and starts SurfaceStun, stunning the tower 1000 ms = 62 ticks, to 124. The tower shoots at 0 and 31, is
    // stunned at 62 (troops act before defenses), then fires at 124, 155, 186: the fifth 7250 shot kills the 31000
    // Digger at 186 instead of 124.
    let out = run(&data, json!([{ "defId": "archer-tower", "x": 10, "y": 10 }]),
                  json!({ "deploys": [{ "tick": 0, "troop": "Digger", "x": 11.5, "y": 10.2 }] }));
    assert_eq!(starts(&out.events, "SurfaceStun"), vec![62]);
    assert_eq!(died(&out.events, "Digger"), vec![186]);
}

#[test]
fn two_quakes_cast_on_the_same_tick_and_spot_still_weaken() {
    let data = strike_data();
    // Both Quakes pulse at 25, 50, 75, 100, 125 on the Air Defense (200000): the first 58 permil = 11600 a pulse, the
    // second, though cast with it, is the second quake on the building and does a third, 11600 / 3 = 3866.
    let mut b = cast_battle(&data, json!([{ "defId": "air-defense", "x": 10, "y": 10 }]), json!({ "Quake": 2 }),
        &[(0, "Quake", 11.5, 11.5), (0, "Quake", 11.5, 11.5)]);
    step_to(&mut b, 26);
    assert_eq!(b.buildings[0].hp, 200_000 - 11600 - 3866);
    step_to(&mut b, 126);
    assert_eq!(b.buildings[0].hp, 200_000 - 5 * 11600 - 5 * 3866);
}

#[test]
fn a_cone_keeps_its_direction_when_it_destroys_the_heros_target() {
    let data = strike_data();
    // The King lands at (11.5, 12) and targets the Air Defense ahead (centre 11.5, 17.5). The Queen stands 3 tiles
    // behind it at (12, 9), inside the Blast's 10-tile radius but outside its 60-degree cone; she is made
    // untargetable so the King does not turn to fight her, and frozen so she stays put.
    let objects = json!([{ "defId": "air-defense", "x": 10, "y": 16 }, { "defId": "hero-banner", "x": 11, "y": 8, "mode": "queen" }]);
    let mut b = battle(&data, objects, json!({
        "army": { "heroes": [{ "name": "King", "equipment": ["Blower"] }] },
        "actions": [{ "type": "deploy_hero", "tick": 0, "hero": "King", "x": 11.5, "y": 12.0 },
                    { "type": "ability", "hero": "King", "tick": 1 }]
    }));
    b.defenders[0].fx.frozen_until = 10_000;
    b.defenders[0].fx.untargetable_until = 10_000;
    b.buildings[0].hp = 10_000;
    step_to(&mut b, 2);
    // The Blast (50000) at tick 1 destroys the 10000-HP Air Defense in the building pass; the defender pass still
    // aims the cone at it, so the Queen behind the King keeps her 70000.
    assert_eq!(b.troops[0].target, Some(0));
    assert!(!b.buildings[0].alive);
    assert_eq!(b.defenders[0].hp, 70_000);
}
