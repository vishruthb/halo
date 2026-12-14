//! Hits track on the synthetic export in tests/common: damage changes on each hit, on-hit effects, chains, projectiles
//! in flight, activation projectiles (splash, bounce, pierce, several targets), cast-spell targeting, dashes and
//! reflect. Every row here is made up; expected numbers are worked out by hand in the comments (hit points are kept in
//! hundredths: 1 hp = 100).

mod common;

use cocsim::battle::{Battle, DefenderRole, Timed};
use cocsim::data::GameData;
use common::*;
use serde_json::{json, Value};

/// The fixture with this file's rows added.
fn data() -> GameData {
    data_with(rows)
}

/// `data()` with one more change.
fn data_and(patch: impl FnOnce(&mut Value)) -> GameData {
    data_with(|v| {
        rows(v);
        patch(v);
    })
}

/// The data with a hero standing still (Speed 0), so geometry is exact.
fn still(hero: &str) -> GameData {
    data_and(|v| v["heroes"][hero]["levels"][0]["Speed"] = json!(0))
}

fn rows(v: &mut Value) {
    {
        let b = &mut v["buildings"];
        b["Cannon"] = entity(json!({ "BuildingClass": "Defense", "Width": 3, "BuildingW": 3, "Hitpoints": 2000 }));
        b["Air Defense"] = entity(json!({ "BuildingClass": "Defense", "SecondaryTargetingClass": "Air Defense", "Width": 3,
            "BuildingW": 3, "Hitpoints": 1000 }));
        // Its only class is "Air Defense"; the class table makes that a kind of "Defense".
        b["Sky Ward"] = entity(json!({ "BuildingClass": "Air Defense", "Width": 3, "BuildingW": 3, "Hitpoints": 1000 }));
        b["Clan Castle"] = entity(json!({ "BuildingClass": "Army", "Width": 3, "BuildingW": 3, "Hitpoints": 6000 }));
        v["building_classes"] = json!({ "Air Defense": { "levels": [{ "Name": "Air Defense", "ParentClass": "Defense" }] } });

        let t = &mut v["troops"];
        let troop = |abilities: &str| json!({ "Hitpoints": 1000, "DPS": 100, "AttackSpeed": 1000, "AttackRange": 100, "Speed": 200,
            "HousingSpace": 1, "SpecialAbilities": abilities, "SpecialAbilitiesLevel": "1;1" });
        t["Striker"] = entity(troop("Sharp"));
        t["Leech"] = entity(troop("Chill"));
        t["Smasher"] = entity(troop("Gauntlet"));
        t["Spearman"] = entity(troop("Spear"));
        t["Marksman"] = entity(troop("TierA;TierB"));
        t["Biter"] = entity(troop("Fangs"));
        t["Caster"] = entity(troop("Staff"));
        // Electro Dragon-like: the chain is in the unit's own columns (depth 3 of a single-file chain: the first target
        // and two hops, rules::SINGLE_FILE_CHAIN_DEPTH_COUNTS_FIRST_TARGET).
        let mut zapper = troop("Spark");
        zapper["ChainAttackDepth"] = json!(3);
        zapper["ChainAttackFactor"] = json!(1);
        zapper["ChainAttackDistance"] = json!(300);
        zapper["ChainAttackDamageReductionPercent"] = json!(20);
        zapper["ChainAttackDelay"] = json!(128);
        t["Zapper"] = entity(zapper);
        // Yetimite-like: a full frost on every hit, one hit every 2000 ms; tough enough to outlast the tower.
        let mut mite = troop("Zap");
        mite["AttackSpeed"] = json!(2000);
        mite["Hitpoints"] = json!(100000);
        t["Mite"] = entity(mite);
        t["Spitter"] = entity(troop("Venom"));
        // Super Giant-like: 500% against walls, which it goes for; plain, and with an ability that never fires.
        let rammer = |abilities: Option<&str>| {
            let mut r = json!({ "Hitpoints": 1000, "DPS": 100, "AttackSpeed": 1000, "AttackRange": 100, "Speed": 200, "HousingSpace": 1,
                "PreferedTargetBuildingClass": "Wall", "DamageMultiplierPercent": 500, "DamageMultiplierTarget": "Wall" });
            if let Some(a) = abilities {
                r["SpecialAbilities"] = json!(a);
                r["SpecialAbilitiesLevel"] = json!("1");
            }
            entity(r)
        };
        t["Rammer"] = rammer(None);
        t["Ram Rider"] = rammer(Some("Spark"));

        let e = &mut v["equipment"];
        let gear = |hero: &str, ability: &str| entity(json!({ "AllowedCharacters": format!("{hero};"), "RequiredBlacksmithLevel": 1,
            "MainAbilities": ability, "MainAbilityLevels": "1" }));
        e["Torch"] = gear("Warden", "Blast");
        e["Disc"] = gear("Champion", "Bounce");
        e["Charm"] = gear("Champion", "Chill Blast");
        e["Lance"] = gear("Queen", "Pierce");
        e["Backpack"] = gear("King", "Dash");
        e["Scales"] = gear("King", "Counter");
        e["Last Torch"] = gear("Warden", "Last Blast");

        let a = &mut v["referenced"]["special_abilities"];
        a["Sharp"] = entity(json!({ "ExtraDamageFlat": 30, "ExtraDamagePercentageAgainstTarget": 50, "ExtraDamageTarget": "Resource",
            "DamagePermilHp": 10 }));
        a["Chill"] = entity(json!({ "FrostOnHitPercent": 60, "FrostOnHitTime": 1000, "SelfDamagePerHit": -20 }));
        a["Gauntlet"] = entity(json!({ "DamageRadius": 300 }));
        a["Spear"] = entity(json!({ "ExtraDamageFlat": 50, "DeactivateAfterNumberOfHits": 2, "Projectile": "Spear Shot" }));
        a["TierA"] = entity(json!({ "DamagePermilHp": 20, "DeactivateAfterHousingSpaceDeployed": 5 }));
        a["TierB"] = entity(json!({ "DamagePermilHp": 10 }));
        a["Spark"] = entity(json!({ "ActiveOnDeath": true, "DeactivateAfterTime": 1 }));
        // DD Electro Attack-like: depth 2 of a single-file chain is the first target and one hop
        // (rules::SINGLE_FILE_CHAIN_DEPTH_COUNTS_FIRST_TARGET).
        a["Fangs"] = entity(json!({ "Damage": 50, "ChainAttackDepth": 2, "ChainAttackFactor": 1, "ChainAttackDistance": 300,
            "ChainAttackDamageReductionPercent": 20, "ChainAttackDelay": 128, "ChainAttackKeepOriginalDamageForInitialHit": true }));
        a["Staff"] = entity(json!({ "ActiveWhileAlive": true, "ActivationCooldown": 1000, "DeactivateAfterTime": -1,
            "CastSpell": "Meteor", "CastSpellLevel": 1, "CastSpellTarget": "Defense" }));
        a["Blast"] = entity(json!({ "ActiveAfterPlayerInput": true, "DeactivateAfterTime": -1, "Damage": 300, "DamageRadius": 300,
            "PreferedTargetBuildingClass": "Defense", "ProjectileOnActivation": "Fireball" }));
        a["Bounce"] = entity(json!({ "ActiveAfterPlayerInput": true, "DeactivateAfterTime": -1, "Damage": 100, "ProjectileBounces": 2,
            "PreferedTargetBuildingClass": "Defense", "ProjectileOnActivation": "Shield Disc" }));
        a["Chill Blast"] = entity(json!({ "ActiveAfterPlayerInput": true, "DeactivateAfterTime": -1, "Damage": 50,
            "FrostOnHitPercent": 100, "FrostOnHitTime": 1000, "PreferedTargetBuildingClass": "Defense",
            "ProjectileOnActivation": "Frost Shard", "ProjectileOnActivationCount": 3, "ProjectileOnActivationDifferentTargets": true }));
        a["Pierce"] = entity(json!({ "ActiveAfterPlayerInput": true, "DeactivateAfterTime": -1, "Damage": 100,
            "ExtraDamagePercentageAgainstTarget": 100, "PenetratingRadius": 100, "PenetratingExtraRange": 2000,
            "PreferedTargetBuildingClass": "Air Defense", "ProjectileOnActivation": "Lance Shot" }));
        a["Dash"] = entity(json!({ "ActiveAfterPlayerInput": true, "MovementOverrideTarget": "MapCenter", "MovementOverrideDistance": 71,
            "Speed": 1500, "ActAsPenetratingProjectile": true, "ActAsPenetratingDamage": 100, "ActAsPenetratingRadius": 100,
            "ActAsPenetratingGroundTargets": true, "ActAsPenetratingAirTargets": true }));
        a["Zap"] = entity(json!({ "FrostOnHitPercent": 100, "FrostOnHitTime": 1000 }));
        a["Venom"] = entity(json!({ "PoisonOnHitSpell": "Venom Cloud", "PoisonOnHitSpellLevel": 1, "PoisonOnHitDuration": 1000 }));
        a["Last Blast"] = entity(json!({ "ActiveAfterPlayerInput": true, "SimulatePlayerInputOnDeath": true, "DeactivateAfterTime": -1,
            "DeactivateAfterNumberOfHits": 1, "Damage": 300, "DamageRadius": 300, "PreferedTargetBuildingClass": "Defense",
            "ProjectileOnActivation": "Fireball" }));
        a["Counter"] = entity(json!({ "ActiveWhileAlive": true, "ReflectsDamage": true, "ReflectedDamage": 50, "ReflectCooldownMS": 800,
            "ReflectedRange": 1000, "HealOnReflect": 20, "ReflectProjectile": "Card" }));

        let p = &mut v["referenced"]["projectiles"];
        p["Spear Shot"] = entity(json!({ "FixedTravelTime": 160 }));
        p["Fireball"] = entity(json!({ "FixedTravelTime": 480, "DontTrackTarget": true, "HitsGroundAndAir": true }));
        p["Shield Disc"] = entity(json!({ "FixedTravelTime": 160, "MaxBounceDistance": 500, "BounceDamageReductionPercent": 20 }));
        p["Frost Shard"] = entity(json!({ "FixedTravelTime": 160, "SlowdownDefencePercent": 50 }));
        p["Lance Shot"] = entity(json!({ "Speed": 1000, "DontTrackTarget": true }));
        p["Card"] = entity(json!({ "FixedTravelTime": 160 }));
        p["Queen Arrow"] = entity(json!({ "FixedTravelTime": 320 }));
        v["referenced"]["spells"]["Venom Cloud"] = entity(json!({ "PoisonDPS": 100, "SpeedBoost": -40, "AttackSpeedBoost": -50,
            "HeroDamageMultiplier": 10, "GuardianDamageMultiplier": 30, "ImmunityWalls": true, "ImmunityTH_CC": true,
            "ImmunityStorages": true, "ImmunityOtherBuildings": true, "Radius": 300, "NumberOfHits": 1, "TimeBetweenHitsMS": 100 }));
        v["globals"]["GUARDIAN_POISON_SPEED_MULTIPLIER"] = json!({ "levels": [{ "NumberValue": 30 }] });
        v["globals"]["GUARDIAN_POISON_ATTACK_SPEED_MULTIPLIER"] = json!({ "levels": [{ "NumberValue": 40 }] });
        v["referenced"]["spells"]["Meteor"] = entity(json!({ "Damage": 100, "Radius": 100, "NumberOfHits": 1, "TimeBetweenHitsMS": 100 }));
    }
}

/// Index of the building placed at layout tile (x, y).
fn at(b: &Battle, x: i64, y: i64) -> usize {
    b.buildings.iter().position(|s| s.tile == (x, y)).unwrap_or_else(|| panic!("no building at ({x}, {y})"))
}

/// Every change of `f` while the battle runs to `until`: (the tick that ran, new value).
fn changes(b: &mut Battle, until: i64, f: impl Fn(&Battle) -> i64) -> Vec<(i64, i64)> {
    let (mut last, mut out) = (f(b), Vec::new());
    while b.tick < until && !b.finished() {
        let t = b.tick;
        b.step();
        let v = f(b);
        if v != last {
            out.push((t, v));
            last = v;
        }
    }
    out
}

/// Damage of each change of a building's hit points (positive), with its tick.
fn hits(b: &mut Battle, until: i64, building: usize) -> Vec<(i64, i64)> {
    let mut prev = b.buildings[building].hp;
    changes(b, until, |b| b.buildings[building].hp).into_iter().map(|(t, hp)| (t, std::mem::replace(&mut prev, hp) - hp)).collect()
}

fn deploy(troop: &str, x: f64, y: f64) -> Value {
    json!({ "deploys": [{ "tick": 0, "troop": troop, "x": x, "y": y }] })
}

/// A hero deployed at tick 0 at (x, y) with one piece of equipment, its ability pressed at tick 1.
fn hero_plan(hero: &str, equipment: &str, x: f64, y: f64) -> Value {
    json!({
        "army": { "heroes": [{ "name": hero, "equipment": [equipment] }] },
        "actions": [
            { "type": "deploy_hero", "tick": 0, "hero": hero, "x": x, "y": y },
            { "type": "ability", "hero": hero, "tick": 1 }
        ]
    })
}

#[test]
fn hit_extras_add_after_the_boosts() {
    let data = data();
    let mut b = battle(&data, json!([{ "defId": "gold-mine", "x": 20, "y": 20 }]), deploy("Striker", 17.0, 21.5));
    b.step();
    let st = &mut b.troops[0].ext.as_mut().unwrap().status;
    st.ability_damage_pct = Timed::new(50, i64::MAX);
    st.spell_damage_pct = Timed::new(20, i64::MAX);
    // 100 DPS x 1000 ms = 10000 a hit, boosted by 50 + 20 percent (added): 17000. Then +50% against Resource: 8500;
    // ExtraDamageFlat 30 hp: 3000; DamagePermilHp 10 of the mine's 50000 hp: 50000. 17000 + 8500 + 3000 + 50000.
    let mine = at(&b, 20, 20);
    let got = hits(&mut b, 400, mine);
    assert!(got.len() >= 2, "{got:?}");
    assert!(got.iter().all(|&(_, d)| d == 78_500), "{got:?}");
}

#[test]
fn extra_percent_only_counts_against_its_class() {
    let data = data();
    let mut b = battle(&data, json!([{ "defId": "cannon", "x": 20, "y": 20 }]), deploy("Striker", 17.0, 21.5));
    // Not a Resource: 10000 + 3000 flat + 10 permil of 2000 hp (2000) = 15000.
    let cannon = at(&b, 20, 20);
    let got = hits(&mut b, 400, cannon);
    assert!(!got.is_empty() && got.iter().all(|&(_, d)| d == 15_000), "{got:?}");
}

#[test]
fn permil_tiers_take_the_highest_until_one_ends() {
    let data = data();
    let p = json!({ "deploys": [
        { "tick": 0, "troop": "Marksman", "x": 17.0, "y": 21.5 },
        { "tick": 200, "troop": "Barbarian", "x": -2.0, "y": 44.0, "count": 5 }
    ] });
    let mut b = battle(&data, json!([{ "defId": "gold-mine", "x": 20, "y": 20 }]), p);
    let mine = at(&b, 20, 20);
    let got = hits(&mut b, 600, mine);
    // Before the five Barbarians land (TierA ends after 5 housing deployed): 10000 + 20 permil of 5000000 = 110000, not
    // 10000 + 100000 + 50000. After: TierB alone, 10000 + 50000 = 60000. The Barbarians are still far off at tick 600.
    let (before, after): (Vec<_>, Vec<_>) = got.iter().partition(|&&(t, _)| t < 200);
    assert!(!before.is_empty() && before.iter().all(|&&(_, d)| d == 110_000), "{got:?}");
    assert!(!after.is_empty() && after.iter().all(|&&(_, d)| d == 60_000), "{got:?}");
}

#[test]
fn frost_slows_the_defense_and_lifesteal_heals() {
    let data = data();
    let mut b = battle(&data, json!([{ "defId": "gold-mine", "x": 20, "y": 20 }]), deploy("Leech", 17.0, 21.5));
    b.step();
    b.troops[0].hp = 50_000;
    let mine = at(&b, 20, 20);
    let got = hits(&mut b, 200, mine);
    // SelfDamagePerHit -20: each hit gives back 2000, so after the first two hits 50000 + 4000.
    assert_eq!(got.len(), 2, "{got:?}");
    assert_eq!(b.troops[0].hp, 54_000);

    let tower = json!([{ "defId": "archer-tower", "x": 20, "y": 20 }]);
    let mut b = battle(&data, tower, deploy("Leech", 17.0, 21.5));
    let tw = at(&b, 20, 20);
    let last = hits(&mut b, 400, tw).last().unwrap().0;
    // FrostOnHitPercent 60 for 1000 ms = 62 ticks: the tower's attacks run 60% slower until 62 ticks after the latest
    // hit.
    assert_eq!(b.buildings[tw].fx.attack_slow, Timed::new(-60, last + 62));
}

#[test]
fn a_splash_override_hits_every_building_near_the_target() {
    let data = data();
    let objects = json!([
        { "defId": "gold-mine", "x": 20, "y": 20 },
        { "defId": "gold-mine", "x": 23, "y": 20 },
        { "defId": "gold-mine", "x": 30, "y": 20 }
    ]);
    let mut b = battle(&data, objects, deploy("Smasher", 17.0, 21.5));
    let (a, n, far) = (at(&b, 20, 20), at(&b, 23, 20), at(&b, 30, 20));
    step_to(&mut b, 300);
    // DamageRadius 300 = 3 tiles from the first mine's centre (21.5, 21.5); the next mine's base starts 1.5 tiles
    // away, the far one 8.5. Each hit of 10000 lands on both near mines.
    let lost = |k: usize| 5_000_000 - b.buildings[k].hp;
    assert!(lost(a) > 0 && lost(a) % 10_000 == 0);
    assert_eq!(lost(n), lost(a));
    assert_eq!(lost(far), 0);
}

#[test]
fn a_unit_chain_hops_to_the_nearest_buildings_with_less_damage() {
    let data = data();
    let objects = json!([
        { "defId": "gold-mine", "x": 20, "y": 20 },
        { "defId": "gold-mine", "x": 24, "y": 20 },
        { "defId": "gold-mine", "x": 28, "y": 20 },
        { "defId": "gold-mine", "x": 32, "y": 20 }
    ]);
    let mut b = battle(&data, objects, deploy("Zapper", 17.0, 21.5));
    let m: Vec<usize> = [20, 24, 28, 32].iter().map(|&x| at(&b, x, 20)).collect();
    let first = {
        let mut probe = b.clone();
        hits(&mut probe, 400, m[0])[0].0
    };
    step_to(&mut b, first + 1);
    // Each mine's base is 2.5 tiles from the previous mine's centre, within the 3-tile chain. Depth 3: two hops, 128 ms
    // = 8 ticks apart, each 20% less: 10000, 8000, 6400; the fourth mine is never reached.
    let lost = |b: &Battle, k: usize| 5_000_000 - b.buildings[k].hp;
    assert_eq!((lost(&b, m[0]), lost(&b, m[1])), (10_000, 0));
    step_to(&mut b, first + 9);
    assert_eq!((lost(&b, m[1]), lost(&b, m[2])), (8_000, 0));
    step_to(&mut b, first + 17);
    assert_eq!((lost(&b, m[2]), lost(&b, m[3])), (6_400, 0));
    step_to(&mut b, first + 40);
    assert_eq!(lost(&b, m[3]), 0);
}

#[test]
fn an_ability_chain_starts_from_its_damage_and_keeps_the_first_hit() {
    let data = data();
    let objects = json!([
        { "defId": "gold-mine", "x": 20, "y": 20 },
        { "defId": "gold-mine", "x": 24, "y": 20 },
        { "defId": "gold-mine", "x": 28, "y": 20 }
    ]);
    let mut b = battle(&data, objects, deploy("Biter", 17.0, 21.5));
    let m: Vec<usize> = [20, 24, 28].iter().map(|&x| at(&b, x, 20)).collect();
    let first = hits(&mut b.clone(), 400, m[0])[0].0;
    step_to(&mut b, first + 9);
    // KeepOriginalDamageForInitialHit: the first mine takes the unit's 10000; the one hop (depth 1) takes the
    // ability's Damage 50 hp less 20%: 4000. The third mine is one hop too far (depth 2: the first target and one hop).
    let lost = |k: usize| 5_000_000 - b.buildings[k].hp;
    assert_eq!((lost(m[0]), lost(m[1]), lost(m[2])), (10_000, 4_000, 0));
}

#[test]
fn a_projectile_override_delays_hits_and_its_ability_ends_after_its_hits() {
    let data = data();
    let mine = json!([{ "defId": "gold-mine", "x": 20, "y": 20 }]);
    let plain = data_and(|v| {
        v["referenced"]["special_abilities"]["Spear"]["levels"][0].as_object_mut().unwrap().remove("Projectile");
    });
    let mut a = battle(&plain, mine.clone(), deploy("Spearman", 17.0, 21.5));
    let mut b = battle(&data, mine, deploy("Spearman", 17.0, 21.5));
    let (ha, hb) = (hits(&mut a, 400, 0), hits(&mut b, 400, 0));
    // Spear Shot takes 160 ms = 10 ticks. ExtraDamageFlat 50 hp on the first two attacks (DeactivateAfterNumberOfHits
    // 2), then the plain 10000.
    assert_eq!(ha.iter().map(|h| h.1).take(4).collect::<Vec<_>>(), [15_000, 15_000, 10_000, 10_000]);
    assert_eq!(hb.iter().map(|h| h.1).take(4).collect::<Vec<_>>(), [15_000, 15_000, 10_000, 10_000]);
    assert_eq!(hb[0].0, ha[0].0 + 10);
    assert_eq!(hb[1].0, ha[1].0 + 10);
    assert_eq!(hb[2].0, ha[2].0, "after the ability ends hits are instant again");
    assert_eq!(ability_events(&b.events, "Spear").len(), 2);
}

#[test]
fn a_hero_shot_flies_for_its_projectile_travel_time() {
    let instant = data();
    let arrows = data_and(|v| v["heroes"]["Queen"]["levels"][0]["Projectile"] = json!("Queen Arrow"));
    let mine = json!([{ "defId": "gold-mine", "x": 20, "y": 20 }]);
    let p = json!({ "army": { "heroes": [{ "name": "Queen" }] }, "actions": [{ "type": "deploy_hero", "tick": 0, "hero": "Queen", "x": 11.5, "y": 3.0 }] });
    let ha = hits(&mut battle(&instant, mine.clone(), p.clone()), 600, 0);
    let hb = hits(&mut battle(&arrows, mine, p), 600, 0);
    // Queen Arrow: FixedTravelTime 320 ms = 20 ticks; same damage (80 DPS x 750 ms = 6000).
    assert!(ha.len() >= 2);
    assert_eq!(hb[0], (ha[0].0 + 20, 6_000));
    assert_eq!(hb[1], (ha[1].0 + 20, 6_000));
}

#[test]
fn a_fireball_splashes_where_it_lands_and_its_ability_ends_with_it() {
    let data = still("Warden");
    let objects = json!([
        { "defId": "gold-mine", "x": 5, "y": 10 },
        { "defId": "cannon", "x": 30, "y": 30 },
        { "defId": "gold-mine", "x": 33, "y": 30 },
        { "defId": "gold-mine", "x": 38, "y": 30 }
    ]);
    let mut b = battle(&data, objects, hero_plan("Warden", "Torch", 11.5, 3.0));
    let (cannon, near, far) = (at(&b, 30, 30), at(&b, 33, 30), at(&b, 38, 30));
    step_to(&mut b, 2);
    let s = starts(&b.events, "Blast")[0];
    // It goes to the nearest Defense (the cannon, not the closer mine) and lands 480 ms = 30 ticks later; DamageRadius
    // 3 tiles from the cannon's centre (31.5, 31.5) reaches the mine whose base starts 1.5 tiles off, not the one 6.5
    // off. Damage 300 hp each.
    step_to(&mut b, s + 30);
    assert_eq!(b.buildings[cannon].hp, 200_000);
    step_to(&mut b, s + 31);
    assert_eq!(b.buildings[cannon].hp, 200_000 - 30_000);
    assert_eq!(b.buildings[near].hp, 5_000_000 - 30_000);
    assert_eq!(b.buildings[far].hp, 5_000_000);
    assert_eq!(ability_events(&b.events, "Blast"), [(s, false), (s + 30, true)]);
}

#[test]
fn a_bouncing_projectile_seeks_the_next_defense_within_reach() {
    let data = still("Champion");
    let objects = json!([
        { "defId": "cannon", "x": 30, "y": 30 },
        { "defId": "cannon", "x": 34, "y": 30 },
        { "defId": "cannon", "x": 38, "y": 30 },
        { "defId": "cannon", "x": 30, "y": 40 }
    ]);
    let mut b = battle(&data, objects, hero_plan("Champion", "Disc", 11.5, 3.0));
    let c: Vec<usize> = [(30, 30), (34, 30), (38, 30), (30, 40)].iter().map(|&(x, y)| at(&b, x, y)).collect();
    let got: Vec<Vec<(i64, i64)>> = {
        let mut b = b.clone();
        let mut trace: Vec<Vec<(i64, i64)>> = vec![Vec::new(); 4];
        let mut prev: Vec<i64> = c.iter().map(|&k| b.buildings[k].hp).collect();
        while b.tick < 120 {
            let t = b.tick;
            b.step();
            for (n, &k) in c.iter().enumerate() {
                if b.buildings[k].hp != prev[n] {
                    trace[n].push((t, prev[n] - b.buildings[k].hp));
                    prev[n] = b.buildings[k].hp;
                }
            }
        }
        trace
    };
    step_to(&mut b, 2);
    let s = starts(&b.events, "Bounce")[0];
    // First the nearest cannon to the Champion, then each next cannon 2.5 tiles on (MaxBounceDistance 5 tiles); the
    // cannon at (30, 40) is 8.5 tiles from both. 160 ms = 10 ticks a flight; 100 hp, then 20% less a bounce.
    assert_eq!(got[0], [(s + 10, 10_000)]);
    assert_eq!(got[1], [(s + 20, 8_000)]);
    assert_eq!(got[2], [(s + 30, 6_400)]);
    assert!(got[3].is_empty());
}

#[test]
fn several_projectiles_go_to_different_defenses_and_frost_them() {
    let data = still("Champion");
    // The Sky Ward's only class is "Air Defense", a Defense through the class table's ParentClass.
    let objects = json!([
        { "defId": "cannon", "x": 12, "y": 10 },
        { "defId": "sky-ward", "x": 16, "y": 10 },
        { "defId": "gold-mine", "x": 8, "y": 8 },
        { "defId": "cannon", "x": 20, "y": 12 },
        { "defId": "cannon", "x": 30, "y": 30 }
    ]);
    let mut b = battle(&data, objects, hero_plan("Champion", "Charm", 11.5, 3.0));
    let hit = [at(&b, 12, 10), at(&b, 16, 10), at(&b, 20, 12)];
    let (mine, far) = (at(&b, 8, 8), at(&b, 30, 30));
    step_to(&mut b, 2);
    let s = starts(&b.events, "Chill Blast")[0];
    step_to(&mut b, s + 11);
    // Three projectiles to the three nearest Defenses, 50 hp each, 10 ticks out; frost 1000 ms = 62 ticks, at the
    // projectile's SlowdownDefencePercent 50 on defenses.
    for k in hit {
        let full = b.buildings[k].spec.hp;
        assert_eq!(b.buildings[k].hp, full - 5_000, "{}", b.buildings[k].spec.name);
        assert_eq!(b.buildings[k].fx.attack_slow, Timed::new(-50, s + 10 + 62));
    }
    assert_eq!(b.buildings[mine].hp, 5_000_000);
    assert_eq!(b.buildings[far].hp, 200_000);
    assert_eq!(ability_events(&b.events, "Chill Blast"), [(s, false), (s + 10, true)]);
}

#[test]
fn a_piercing_projectile_hits_everything_along_its_line() {
    let data = still("Queen");
    let objects = json!([
        { "defId": "gold-mine", "x": 20, "y": 10 },
        { "defId": "air-defense", "x": 20, "y": 20 },
        { "defId": "wall", "x": 21, "y": 26 },
        { "defId": "gold-mine", "x": 20, "y": 30 },
        { "defId": "gold-mine", "x": 25, "y": 15 }
    ]);
    let mut b = battle(&data, objects, hero_plan("Queen", "Lance", 21.5, 3.0));
    let (m1, ad, wall, m2, off) = (at(&b, 20, 10), at(&b, 20, 20), at(&b, 21, 26), at(&b, 20, 30), at(&b, 25, 15));
    step_to(&mut b, 2);
    let s = starts(&b.events, "Pierce")[0];
    // Straight down x = 21.5 at 10 tiles/s (5120 units/s) from y = 3: the first mine's centre is 8.5 tiles on (51
    // ticks), the Air Defense's 18.5 (111 ticks), the far mine's 28.5 (171 ticks; the line runs 20 tiles past the Air
    // Defense). 100 hp each, doubled on the Air Defense (its class, the ability's preferred one). Walls and the mine
    // 3.5 tiles off the line are spared.
    let hp = |b: &Battle, k: usize| b.buildings[k].spec.hp - b.buildings[k].hp;
    step_to(&mut b, s + 51);
    assert_eq!(hp(&b, m1), 0);
    step_to(&mut b, s + 52);
    assert_eq!(hp(&b, m1), 10_000);
    step_to(&mut b, s + 112);
    assert_eq!(hp(&b, ad), 20_000);
    step_to(&mut b, s + 171);
    assert_eq!(hp(&b, m2), 0);
    step_to(&mut b, s + 172);
    assert_eq!(hp(&b, m2), 10_000);
    assert_eq!((hp(&b, wall), hp(&b, off)), (0, 0));
    assert_eq!(ability_events(&b.events, "Pierce"), [(s, false), (s + 171, true)]);
}

#[test]
fn a_cast_spell_targets_its_class_and_fires_every_cooldown() {
    let data = data();
    // The Caster walks 2 tiles a second from (2, 2) toward the mine at (20, 20), about 25 tiles off, so by tick 200 it
    // has hit nothing itself: any damage is the staff's Meteor (Damage 100 = 10000 at the target's centre).
    // No Defense standing: nothing to cast at, so the mine is untouched.
    let mut b = battle(&data, json!([{ "defId": "gold-mine", "x": 20, "y": 20 }]), deploy("Caster", 2.0, 2.0));
    let mine = at(&b, 20, 20);
    step_to(&mut b, 200);
    assert_eq!(b.buildings[mine].hp, b.buildings[mine].spec.hp);
    // The Sky Ward is a Defense through ParentClass: the staff casts at it, once a cooldown (1000 ms = 62 ticks), the
    // ability ending the tick after each cast. Three casts by tick 200: 3 x 10000 off the Sky Ward, none off the mine.
    let objects = json!([{ "defId": "gold-mine", "x": 20, "y": 20 }, { "defId": "sky-ward", "x": 30, "y": 30 }]);
    let mut b = battle(&data, objects, deploy("Caster", 2.0, 2.0));
    let (mine, ward) = (at(&b, 20, 20), at(&b, 30, 30));
    step_to(&mut b, 200);
    let ev = ability_events(&b.events, "Staff");
    let first = ev[0].0;
    assert_eq!(ev, [(first, false), (first + 1, true), (first + 62, false), (first + 63, true), (first + 124, false), (first + 125, true)]);
    assert_eq!(b.buildings[ward].spec.hp - b.buildings[ward].hp, 30_000);
    assert_eq!(b.buildings[mine].hp, b.buildings[mine].spec.hp);
}

#[test]
fn a_dash_crosses_to_the_map_centre_hitting_what_it_passes() {
    let data = still("King");
    let objects = json!([
        { "defId": "gold-mine", "x": 21, "y": 8 },
        { "defId": "gold-mine", "x": 25, "y": 14 },
        { "defId": "wall", "x": 22, "y": 15 },
        { "defId": "gold-mine", "x": 20, "y": 30 }
    ]);
    let mut b = battle(&data, objects, hero_plan("King", "Backpack", 22.0, 2.0));
    let (on, off, wall, past) = (at(&b, 21, 8), at(&b, 25, 14), at(&b, 22, 15), at(&b, 20, 30));
    step_to(&mut b, 2);
    let s = starts(&b.events, "Dash")[0];
    let king = b.hero_unit("King").unwrap();
    // Speed 1500 = 15 tiles/s = 128 units a tick, from (22, 2) to the centre (22, 22): 20 tiles = 80 steps, the first
    // on the start tick, so it arrives on tick s + 79. The mine across the path (centre 7.5 tiles on) is hit when the
    // King gets there: step 30, tick s + 29; 100 hp. The mine 3 tiles to the side, the wall and the mine past the
    // centre are not.
    step_to(&mut b, s + 29);
    assert_eq!(b.buildings[on].hp, 5_000_000);
    step_to(&mut b, s + 30);
    assert_eq!(b.buildings[on].hp, 5_000_000 - 10_000);
    step_to(&mut b, s + 79);
    assert!(b.troops[king].pos.y < 22 * 512);
    step_to(&mut b, s + 80);
    assert_eq!((b.troops[king].pos.x, b.troops[king].pos.y), (22 * 512, 22 * 512));
    assert_eq!(ability_events(&b.events, "Dash"), [(s, false), (s + 79, true)]);
    assert_eq!(b.buildings[off].hp, 5_000_000);
    assert_eq!(b.buildings[wall].hp, 100_000);
    assert_eq!(b.buildings[past].hp, 5_000_000);
}

#[test]
fn reflect_sends_damage_back_at_most_once_a_cooldown() {
    let data = still("King");
    let mut b = battle(&data, json!([{ "defId": "archer-tower", "x": 10, "y": 10 }]), hero_plan("King", "Scales", 11.5, 3.0));
    let king = {
        let mut probe = b.clone();
        probe.step();
        probe.hero_unit("King").unwrap()
    };
    let tower_hits = hits(&mut b.clone(), 200, 0);
    let king_hp = changes(&mut b, 200, |b| b.troops.get(king).map_or(100_000, |t| t.hp));
    let t0 = king_hp[0].0;
    // The tower shoots the King (1000 hp at level 2) every 31 ticks for 72.5 hp. Each hit is seen at the next tick's check: ReflectedDamage
    // 50 hp goes back to the tower on a 160 ms (10 tick) card and the King heals HealOnReflect 20 hp. The cooldown
    // (800 ms = 50 ticks from t0 + 1) skips the shot at t0 + 31; the one at t0 + 62 is reflected again.
    assert_eq!(&king_hp[..5], [(t0, 92_750), (t0 + 1, 94_750), (t0 + 31, 87_500), (t0 + 62, 80_250), (t0 + 63, 82_250)]);
    assert_eq!(&tower_hits[..2], [(t0 + 11, 5_000), (t0 + 73, 5_000)]);
}

#[test]
fn a_full_frost_freezes_the_defense_for_its_time_only() {
    let data = data();
    let mut b = battle(&data, json!([{ "defId": "archer-tower", "x": 20, "y": 20 }]), deploy("Mite", 17.0, 21.5));
    let tw = at(&b, 20, 20);
    // Every change of the tower's and the Mite's hit points: (tick, which, new hp).
    let mut seen = Vec::new();
    let (mut tower_hp, mut mite_hp) = (b.buildings[tw].hp, 10_000_000);
    while b.tick < 400 {
        let t = b.tick;
        b.step();
        if b.buildings[tw].hp != tower_hp {
            tower_hp = b.buildings[tw].hp;
            seen.push((t, "tower"));
        }
        if b.troops[0].hp != mite_hp {
            mite_hp = b.troops[0].hp;
            seen.push((t, "mite"));
        }
    }
    let h = seen.iter().find(|e| e.1 == "tower").unwrap().0;
    // FrostOnHitPercent 100 for 1000 ms = 62 ticks freezes the tower from the Mite's hit (units act before defenses)
    // to tick h + 62. It then fires again on its 500 ms (31-tick) reload: h + 62, h + 93, h + 124; the Mite's next hit,
    // 2000 ms = 125 ticks after its first, freezes it again. A 100% attack slow would instead have stretched the next
    // reload a hundredfold (3100 ticks) at the tower's first shot inside the frost.
    let mite_hits: Vec<i64> = seen.iter().filter(|e| e.1 == "mite" && e.0 >= h && e.0 < h + 125).map(|e| e.0).collect();
    assert_eq!(mite_hits, [h + 62, h + 93, h + 124], "{seen:?}");
    assert!(!b.buildings[tw].fx.attack_slow.active(b.tick));
}

#[test]
fn wall_damage_multiplier_is_the_same_for_plain_and_extended_troops() {
    let data = data();
    for troop in ["Rammer", "Ram Rider"] {
        let mut b = battle(&data, json!([{ "defId": "wall", "x": 20, "y": 20 }]), deploy(troop, 17.0, 20.5));
        let got = hits(&mut b, 400, 0);
        // 100 DPS x 1000 ms = 10000 a hit, DamageMultiplierPercent 500 against walls: 50000; the 1000 hp wall falls to
        // the second hit.
        assert_eq!(got.iter().map(|h| h.1).collect::<Vec<_>>(), [50_000, 50_000], "{troop}: {got:?}");
        assert_eq!(b.troops[0].ext.is_some(), troop == "Ram Rider");
    }
}

#[test]
fn a_dash_fired_by_a_fallen_unit_ends_at_once() {
    let data = data_and(|v| {
        for level in v["heroes"]["King"]["levels"].as_array_mut().unwrap() {
            level["Hitpoints"] = json!(1);
        }
        v["referenced"]["special_abilities"]["Dash"]["levels"][0]["SimulatePlayerInputOnDeath"] = json!(true);
    });
    let p = json!({ "army": { "heroes": [{ "name": "King", "equipment": ["Backpack"] }] },
        "actions": [{ "type": "deploy_hero", "tick": 0, "hero": "King", "x": 11.5, "y": 3.0 }] });
    let mut b = battle(&data, json!([{ "defId": "archer-tower", "x": 10, "y": 10 }]), p);
    step_to(&mut b, 200);
    // The tower's first shot kills the 1 hp King; SimulatePlayerInputOnDeath starts his dash then, and it ends on the
    // same tick instead of staying active on a dead unit.
    let d = died(&b.events, "King")[0];
    assert_eq!(ability_events(&b.events, "Dash"), [(d, false), (d, true)]);
}

#[test]
fn a_projectile_fired_on_death_ends_its_ability_when_it_lands() {
    let data = data_and(|v| v["heroes"]["Warden"]["levels"][0]["Hitpoints"] = json!(1));
    let p = json!({ "army": { "heroes": [{ "name": "Warden", "equipment": ["Last Torch"] }] },
        "actions": [{ "type": "deploy_hero", "tick": 0, "hero": "Warden", "x": 11.5, "y": 3.0 }] });
    let mut b = battle(&data, json!([{ "defId": "archer-tower", "x": 10, "y": 10 }]), p);
    step_to(&mut b, 200);
    // The Warden dies to the tower's first shot and throws the fireball at the nearest Defense, the tower; it lands
    // 480 ms = 30 ticks later. DeactivateAfterNumberOfHits 1 can never be met by a dead Warden, so the ability ends
    // with its projectile.
    let d = died(&b.events, "Warden")[0];
    assert_eq!(ability_events(&b.events, "Last Blast"), [(d, false), (d + 30, true)]);
    assert_eq!(b.buildings[0].spec.hp - b.buildings[0].hp, 30_000);
}

#[test]
fn a_poison_on_hit_spares_immune_defenses_and_scales_on_heroes_and_guardians() {
    let data = data();
    // ImmunityOtherBuildings covers defenses: the tower's attacks are not slowed.
    let mut b = battle(&data, json!([{ "defId": "archer-tower", "x": 20, "y": 20 }]), deploy("Spitter", 17.0, 21.5));
    let tw = at(&b, 20, 20);
    let first = hits(&mut b, 400, tw)[0].0;
    assert!(first < 400);
    assert!(!b.buildings[tw].fx.attack_slow.active(b.tick), "{:?}", b.buildings[tw].fx.attack_slow);

    // A Clan Castle Barbarian made a defending hero, then a guardian, fights the Spitter.
    let poisoned = |role: DefenderRole| {
        let objects = json!([{ "defId": "clan-castle", "x": 20, "y": 20, "troops": "1x0" }]);
        let mut b = battle(&data, objects, deploy("Spitter", 21.5, 15.0));
        b.defenders[0].role = role;
        while b.tick < 600 && !b.defenders[0].fx.poison.active(b.tick + 1) {
            b.step();
        }
        let t = b.tick - 1;
        let fx = b.defenders[0].fx;
        (fx.poison, fx.slow, fx.attack_slow, t)
    };
    // PoisonDPS 100 is 100 x 16 ms / 10 = 160 a tick, for 1000 ms = 62 ticks from the hit. A hero takes
    // HeroDamageMultiplier 10%: 16 a tick, and the full slows (40% moves, 50% attacks).
    let (poison, slow, attack, t) = poisoned(DefenderRole::Hero);
    assert_eq!((poison, slow, attack), (Timed::new(16, t + 62), Timed::new(-40, t + 62), Timed::new(-50, t + 62)));
    // A guardian takes GuardianDamageMultiplier 30%: 48 a tick, and the globals' 30% and 40% of the slows: 12 and 20.
    let (poison, slow, attack, t) = poisoned(DefenderRole::Guardian);
    assert_eq!((poison, slow, attack), (Timed::new(48, t + 62), Timed::new(-12, t + 62), Timed::new(-20, t + 62)));
}
