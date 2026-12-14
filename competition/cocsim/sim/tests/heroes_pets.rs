//! Heroes and pets on the synthetic export in tests/common: hero wind-ups, group following, pet leashes and pet
//! abilities. Every row added here is made up; expected values are worked out by hand in the comments.
//!
//! Units: a tile is 512 position units, a tick 16 ms (ms_to_ticks truncates), ranges are hundredths of a tile
//! (100 -> 512 units), damage per hit is DPS x AttackSpeed / 10 hundredths of a hit point.

mod common;

use cocsim::battle::{Battle, UnitKind};
use cocsim::geom::dist2;
use common::*;
use serde_json::{json, Value};

/// A Town Hall at tile (4, 4) (solid base 4.5..7.5 tiles = 2304..3840 units) and a Gold Mine at tile (20, 20)
/// (solid base 20..23 tiles = 10240..11776 units).
fn hall_and_mine() -> Value {
    json!([{ "defId": "town-hall", "x": 4, "y": 4 }, { "defId": "gold-mine", "x": 20, "y": 20 }])
}

fn building(b: &Battle, name: &str) -> usize {
    b.buildings.iter().position(|x| x.spec.name == name).unwrap()
}

/// A pet row: 500 HP, 40 DPS every 1000 ms, range 100 (512 units), speed 250, plus `extra` columns.
fn pet(extra: Value) -> Value {
    let mut row = json!({ "LaboratoryLevel": 1, "Hitpoints": 500, "DPS": 40, "AttackSpeed": 1000, "AttackRange": 100, "Speed": 250 });
    for (k, v) in extra.as_object().unwrap() {
        row[k] = v.clone();
    }
    entity(row)
}

/// The King (level 2: 1000 HP = 100_000 hundredths, 100 DPS, 1000 ms, range 512 units, speed 1024 units/s) with
/// `pet`, both put down at tile (x, y) at tick 0.
fn king_with(pet: &str, x: f64, y: f64) -> Value {
    json!({
        "army": { "heroes": [{ "name": "King", "pet": pet }] },
        "actions": [{ "type": "deploy_hero", "tick": 0, "hero": "King", "x": x, "y": y }]
    })
}

#[test]
fn a_cooldown_override_winds_up_the_first_hit() {
    let data = data_with(|v| v["heroes"]["Champion"]["levels"][0]["CoolDownOverride"] = json!(600));
    // At tile (19.5, 21.5) = (9984, 11008) the Champion is 256 units from the mine's base, within its 512 reach.
    let mut b = battle(&data, json!([{ "defId": "gold-mine", "x": 20, "y": 20 }]), json!({
        "army": { "heroes": [{ "name": "Champion" }] },
        "actions": [{ "type": "deploy_hero", "tick": 0, "hero": "Champion", "x": 19.5, "y": 21.5 }]
    }));
    b.step();
    // AttackSpeed 1000 - CoolDownOverride 600 = 400 ms = 25 ticks to the first hit; then every 1000 ms = 62 ticks.
    let i = b.hero_unit("Champion").unwrap();
    assert_eq!((b.troops[i].spec.first_hit_delay, b.troops[i].spec.interval), (25, 62));
    // 90 DPS x 1000 ms / 10 = 9000 hundredths a hit on 50000 HP = 5_000_000.
    step_to(&mut b, 25);
    assert_eq!(b.buildings[0].hp, 5_000_000);
    step_to(&mut b, 26);
    assert_eq!(b.buildings[0].hp, 4_991_000);
    step_to(&mut b, 87);
    assert_eq!(b.buildings[0].hp, 4_991_000);
    step_to(&mut b, 88);
    assert_eq!(b.buildings[0].hp, 4_982_000);

    // NewTargetAttackDelay is the first-hit delay itself: 200 ms = 12 ticks, whatever the override.
    let data = data_with(|v| {
        v["heroes"]["Champion"]["levels"][0]["CoolDownOverride"] = json!(600);
        v["heroes"]["Champion"]["levels"][0]["NewTargetAttackDelay"] = json!(200);
    });
    let mut b = battle(&data, mine_only(), json!({
        "army": { "heroes": [{ "name": "Champion" }] },
        "actions": [{ "type": "deploy_hero", "tick": 0, "hero": "Champion", "x": 19.5, "y": 21.5 }]
    }));
    b.step();
    assert_eq!(b.troops[0].spec.first_hit_delay, 12);
}

fn mine_only() -> Value {
    json!([{ "defId": "gold-mine", "x": 20, "y": 20 }])
}

/// The Warden fights with groups: TargetGroupsMinWeight 2000, TargetGroupsRadius 400 (2048 units, so he follows
/// within 1024), TargetGroupsRange 1300 (6656 units); a Barbarian weighs 1000. `equipment` goes on the Warden.
fn warden_run(barbarians: i64, equipment: Value) -> Battle {
    let mut b = warden_battle(barbarians, 0, equipment);
    step_to(&mut b, 600);
    b
}

/// The Warden comes down at tick 0 and the Barbarians at tick `late`.
fn warden_battle(barbarians: i64, late: i64, equipment: Value) -> Battle {
    let data = data_with(|v| {
        let w = &mut v["heroes"]["Warden"]["levels"][0];
        w["FightWithGroups"] = json!(true);
        w["TargetGroupsMinWeight"] = json!(2000);
        w["TargetGroupsRadius"] = json!(400);
        w["TargetGroupsRange"] = json!(1300);
        v["troops"]["Barbarian"]["levels"][0]["FriendlyGroupWeight"] = json!(1000);
        v["equipment"]["Tome"]["levels"][0]["MainAbilities"] = json!("Solo");
        v["equipment"]["Tome"]["levels"][0]["MainAbilityLevels"] = json!("1");
        v["referenced"]["special_abilities"]["Solo"] = entity(json!({ "DeactivateAfterTime": 60000, "FightWithGroups": false }));
    });
    // The Barbarians come down at tile (17, 17), 2172 units from the mine's base and much further from the hall;
    // the Warden at tile (9, 9) = 4608, whose distance to the hall's base is 768 x sqrt 2 = 1086, inside his reach
    // (range 300 = 1536), and 4096 x sqrt 2 = 5793 from the Barbarians, inside TargetGroupsRange.
    battle(&data, hall_and_mine(), json!({
        "army": { "troops": { "Barbarian": 2 }, "heroes": [{ "name": "Warden", "equipment": equipment }] },
        "actions": [
            { "type": "deploy", "tick": late, "troop": "Barbarian", "x": 17.0, "y": 17.0, "count": barbarians },
            { "type": "deploy_hero", "tick": 0, "hero": "Warden", "x": 9.0, "y": 9.0 }
        ]
    }))
}

#[test]
fn the_warden_follows_a_group_instead_of_the_nearest_building() {
    // Two Barbarians weigh 2000: a group. They walk to the mine and stop near (10096, 10096) after about 2 s; the
    // Warden (1024 units/s) walks after them and stops 1024 from the first one, about 6 s in, near (9372, 9372),
    // where the mine's base is (10240 - 9372) x sqrt 2 = 1227 away, inside his 1536 reach: he attacks the mine
    // and never the hall, though the hall was in his reach where he came down.
    let b = warden_run(2, json!([]));
    let (hall, mine) = (building(&b, "Town Hall"), building(&b, "Gold Mine"));
    let w = b.hero_unit("Warden").unwrap();
    assert_eq!(b.buildings[hall].hp, 100_000);
    assert_eq!(b.troops[w].target, Some(mine));
    let (wp, lp) = (b.troops[w].pos, b.troops[0].pos);
    assert!((wp.x - lp.x).pow(2) + (wp.y - lp.y).pow(2) <= 1024 * 1024, "{wp:?} {lp:?}");

    // One Barbarian weighs 1000 < 2000: no group, so he is a troop and hits the hall from where he stands, every
    // 1000 ms = 62 ticks from tick 62: 9 hits of 50 DPS x 1000 / 10 = 5000 by tick 600.
    let b = warden_run(1, json!([]));
    assert_eq!(b.buildings[building(&b, "Town Hall")].hp, 100_000 - 9 * 5000);

    // An active ability with FightWithGroups false (here from the Tome, from deploy) overrides the row.
    let b = warden_run(2, json!(["Tome"]));
    assert_eq!(b.buildings[building(&b, "Town Hall")].hp, 100_000 - 9 * 5000);
}

#[test]
fn the_warden_looks_for_a_group_again_only_at_the_next_regroup() {
    // Alone at tile (9, 9) = (4608, 4608) at tick 0 he finds no group, so he stands and hits the hall in his reach,
    // and looks again 1000 ms = 62 ticks later. The two Barbarians (a group) come down at tick 20; he does not leave
    // for them before about tick 62 (looking every tick he would have walked 1024 / 60 = 17 units a tick from tick
    // 20, some 600 units by tick 55), and after that he walks to them.
    let mut b = warden_battle(2, 20, json!([]));
    step_to(&mut b, 55);
    let w = b.hero_unit("Warden").unwrap();
    assert_eq!((b.troops[w].pos.x, b.troops[w].pos.y), (4608, 4608));
    step_to(&mut b, 120);
    assert!(b.troops[w].pos.x > 4608 + 500 && b.troops[w].pos.y > 4608 + 500, "{:?}", b.troops[w].pos);
}

#[test]
fn the_warden_does_not_follow_his_own_pet() {
    // His Owl alone weighs 2000, a group by itself, but it follows him. Put down at tile (14, 14), with nothing in
    // his 1536 reach (the mine's base is 4344 away), he would wait next to it while it waits for him; with no other
    // group he is a troop instead: he walks 4344 - 1536 = 2808 units at 1024 a second (about 165 ticks) and hits
    // the mine 62 ticks later, so it is damaged by tick 600.
    let data = data_with(|v| {
        let w = &mut v["heroes"]["Warden"]["levels"][0];
        w["FightWithGroups"] = json!(true);
        w["TargetGroupsMinWeight"] = json!(2000);
        w["TargetGroupsRadius"] = json!(400);
        w["TargetGroupsRange"] = json!(1300);
        v["pets"]["Owl"] = pet(json!({ "FriendlyGroupWeight": 2000 }));
    });
    let mut b = battle(&data, hall_and_mine(), json!({
        "army": { "heroes": [{ "name": "Warden", "pet": "Owl" }] },
        "actions": [{ "type": "deploy_hero", "tick": 0, "hero": "Warden", "x": 14.0, "y": 14.0 }]
    }));
    step_to(&mut b, 600);
    let mine = building(&b, "Gold Mine");
    assert_eq!(b.troops[0].target, Some(mine));
    assert!(b.buildings[mine].hp < 5_000_000);
}

#[test]
fn a_leashed_pet_attacks_only_near_its_master() {
    // The Owl prefers town halls. Put down with the King at tile (14, 14) = 7168: the mine's base is
    // (10240 - 7168) x sqrt 2 = 4344 away and the hall's (7168 - 3840) x sqrt 2 = 4706, so the King goes for the
    // mine. LeashLength 0: the Owl attacks only buildings within its 512 reach of the King, so it follows him to the
    // mine and never touches the hall.
    let data = data_with(|v| v["pets"]["Owl"] = pet(json!({ "PreferedTargetBuildingClass": "Town Hall", "LeashLength": 0 })));
    let mut b = battle(&data, hall_and_mine(), king_with("Owl", 14.0, 14.0));
    let (hall, mine) = (building(&b, "Town Hall"), building(&b, "Gold Mine"));
    b.step();
    assert_eq!((b.troops[0].target, b.troops[1].target), (Some(mine), None));
    step_to(&mut b, 600);
    assert_eq!(b.buildings[hall].hp, 100_000);
    assert_eq!(b.troops[1].target, Some(mine));

    // PreferMasterTarget: from the first tick it takes the King's target.
    let data = data_with(|v| {
        v["pets"]["Owl"] = pet(json!({ "PreferedTargetBuildingClass": "Town Hall", "LeashLength": 0, "PreferMasterTarget": true }))
    });
    let mut b = battle(&data, hall_and_mine(), king_with("Owl", 14.0, 14.0));
    b.step();
    assert_eq!(b.troops[1].target, Some(mine));

    // A negative LeashLength shortens the reach (rules::PET_NEGATIVE_LEASH_IS_FREE false; tests/audit_placeholder_pets.rs
    // has the Crow's -100): -100 leaves this Owl 512 - 512 = 0 units, so it never goes for the hall, 4706 away, and
    // follows the King.
    let data = data_with(|v| v["pets"]["Owl"] = pet(json!({ "PreferedTargetBuildingClass": "Town Hall", "LeashLength": -100 })));
    let mut b = battle(&data, hall_and_mine(), king_with("Owl", 14.0, 14.0));
    step_to(&mut b, 600);
    assert_eq!(b.buildings[hall].hp, 100_000);
    assert_ne!(b.troops[1].target, Some(hall));
}

#[test]
fn a_healing_pet_heals_its_master() {
    // DPS -50 x 1000 ms = 5000 hundredths a heal, doubled on heroes by HeroDamageMultiplier 200: 10000. Next to the
    // King from tick 0, it heals at ticks 62, 124, 186... up to the King's 100_000.
    let data = data_with(|v| v["pets"]["Uni"] = pet(json!({ "DPS": -50, "AttackRange": 300, "HeroDamageMultiplier": 200 })));
    let mut b = battle(&data, mine_only(), king_with("Uni", 19.5, 21.5));
    b.step();
    b.troops[0].hp = 70_000;
    step_to(&mut b, 62);
    assert_eq!(b.troops[0].hp, 70_000);
    step_to(&mut b, 63);
    assert_eq!(b.troops[0].hp, 80_000);
    step_to(&mut b, 125);
    assert_eq!(b.troops[0].hp, 90_000);
    step_to(&mut b, 187);
    assert_eq!(b.troops[0].hp, 100_000);
    step_to(&mut b, 249);
    assert_eq!(b.troops[0].hp, 100_000);
    // Only the King hurt the mine: 10_000 hundredths at ticks 62, 124, 186 (and the next at 248).
    assert_eq!(b.buildings[0].hp, 5_000_000 - 4 * 10_000);
}

#[test]
fn an_underground_pet_surfaces_at_its_target() {
    // Put down next to the mine with the King (256 units from its base, inside the Mole's 512 reach). Below ground
    // and untargetable when it comes; at tick 0 it takes the mine as target, and on its next turn (tick 1) it is in
    // reach, comes up, and its ActiveOnBecomingTargetable ability starts.
    let data = data_with(|v| {
        v["pets"]["Mole"] = pet(json!({ "IsUnderground": true, "LeashLength": 0, "SpecialAbilities": "MoleUp", "SpecialAbilitiesLevel": "1" }));
        v["referenced"]["special_abilities"]["MoleUp"] = entity(json!({ "ActiveOnBecomingTargetable": true, "DeactivateAfterTime": 1 }));
    });
    let mut b = battle(&data, mine_only(), king_with("Mole", 19.5, 21.5));
    b.step();
    assert!(!b.troops[1].targetable(b.tick));
    assert!(starts(&b.events, "MoleUp").is_empty());
    step_to(&mut b, 2);
    assert!(b.troops[1].targetable(b.tick));
    assert_eq!(starts(&b.events, "MoleUp"), vec![1]);
}

#[test]
fn a_pet_ability_with_a_cooldown_repeats_and_gives_its_master_an_ability() {
    // FoxCycle starts at deploy, lasts 500 ms = 31 ticks and cools down 1000 ms = 62 ticks from each start, three
    // times; each start gives the King FoxGift (no duration of its own), which ends with it.
    let data = data_with(|v| {
        v["pets"]["Fox"] = pet(json!({ "SpecialAbilities": "FoxCycle", "SpecialAbilitiesLevel": "1" }));
        v["referenced"]["special_abilities"]["FoxCycle"] = entity(json!({ "ActivationCooldown": 1000, "DeactivateAfterTime": 500,
            "MaxActivations": 3, "GivenAbility": "FoxGift", "GiveAbilityToMaster": true }));
        v["referenced"]["special_abilities"]["FoxGift"] = entity(json!({ "BoostDamagePercentage": 10 }));
    });
    let mut b = battle(&data, mine_only(), king_with("Fox", 2.0, 2.0));
    step_to(&mut b, 400);
    assert_eq!(starts(&b.events, "FoxCycle"), vec![0, 62, 124]);
    assert_eq!(ability_events(&b.events, "FoxGift"), vec![(0, false), (31, true), (62, false), (93, true), (124, false), (155, true)]);
    let on_king = b.events.iter().filter(|e| matches!(e, cocsim::battle::Event::Ability { ability, id: 0, .. } if ability == "FoxGift")).count();
    assert_eq!(on_king, 6);
}

#[test]
fn an_attached_pet_rides_on_its_master() {
    // The Jelly cannot walk (speed 0); while JellyRide lasts (2000 ms = 125 ticks) it stands where the King stands.
    // The King, walking from tile (14, 14) to the mine (3832 units at 1024 a second, about 224 ticks), is still on
    // the way at tick 200.
    let data = data_with(|v| {
        v["pets"]["Jelly"] = pet(json!({ "Speed": 0, "SpecialAbilities": "JellyRide", "SpecialAbilitiesLevel": "1" }));
        v["referenced"]["special_abilities"]["JellyRide"] = entity(json!({ "DeactivateAfterTime": 2000, "GivenAbility": "JellyGift",
            "GiveAbilityToMaster": true, "AttachToMaster": true }));
        v["referenced"]["special_abilities"]["JellyGift"] = entity(json!({ "BoostDamagePercentage": 10 }));
    });
    let mut b = battle(&data, mine_only(), king_with("Jelly", 14.0, 14.0));
    step_to(&mut b, 60);
    assert_eq!(b.troops[1].pos, b.troops[0].pos);
    // The ride ends as tick 125 begins, so the Jelly stays where the King was after tick 124.
    step_to(&mut b, 125);
    let left = b.troops[0].pos;
    assert_eq!(b.troops[1].pos, left);
    step_to(&mut b, 200);
    assert_eq!(b.troops[1].pos, left);
    assert_ne!(b.troops[0].pos, left);
    assert_eq!(ability_events(&b.events, "JellyGift"), vec![(0, false), (125, true)]);
}

#[test]
fn pet_row_frost_and_stun_become_on_hit_effects() {
    // The Owl's row also chains, and the Yak's multiplies its damage on walls. The hits track reads ChainAttack* and
    // DamageMultiplier* from the row of every extended unit, so they must not also become on_hit entries: the Yak's
    // 1000% would then hit walls for 10 x 10 = 100 times its damage instead of 10.
    let data = data_with(|v| {
        v["pets"]["Owl"] = pet(json!({ "ChainAttackDepth": 3, "ChainAttackFactor": 2, "ChainAttackDistance": 250,
            "ChainAttackDamageReductionPercent": 30, "ChainAttackDelay": 160, "FrostOnHitPercent": 40, "FrostOnHitTime": 2000,
            "StunOnHitTime": 500 }));
        v["pets"]["Yak"] = pet(json!({ "DamageMultiplierPercent": 1000, "DamageMultiplierTarget": "Wall" }));
    });
    let mut b = battle(&data, mine_only(), json!({
        "army": { "heroes": [{ "name": "King", "pet": "Owl" }, { "name": "Champion", "pet": "Yak" }] },
        "actions": [
            { "type": "deploy_hero", "tick": 0, "hero": "King", "x": 2.0, "y": 2.0 },
            { "type": "deploy_hero", "tick": 0, "hero": "Champion", "x": 2.0, "y": 4.0 }
        ]
    }));
    b.step();
    // Frost 40% for 2000 ms = 125 ticks, stun 500 ms = 31 ticks, on every hit for the whole battle; no chain or extra.
    let owl = &b.troops[1].status().unwrap().on_hit;
    assert_eq!(owl.len(), 1);
    assert_eq!((owl[0].frost_pct, owl[0].frost_time, owl[0].stun_time), (40, 125, 31));
    assert_eq!((owl[0].chain, owl[0].extra_pct, owl[0].extra_vs.as_deref()), (None, 0, None));
    assert_eq!((owl[0].hits_left, owl[0].until, owl[0].ability), (-1, i64::MAX, None));
    // The Yak and the King have none.
    assert!(b.troops[3].status().unwrap().on_hit.is_empty());
    assert!(b.troops[0].status().is_none_or(|s| s.on_hit.is_empty()));
}

#[test]
fn a_pet_brings_its_row_summons_on_cooldown() {
    // First summon SummonDelay 500 ms = 31 ticks after deploy: 2 Mites; then every 1000 ms = 62 ticks, keeping at
    // most SummonLimit 3 alive: 1 more at 93, none at 155, 217...
    let data = data_with(|v| {
        v["pets"]["Frost"] = pet(json!({ "SummonTroop": "Mite", "SummonTroopCount": 2, "SummonCooldown": 1000, "SummonLimit": 3,
            "SummonDelay": 500, "SecondarySpawnDist": 100 }));
        v["referenced"]["characters"]["Mite"] = entity(json!({ "Hitpoints": 100, "DPS": 10, "AttackSpeed": 1000, "AttackRange": 40,
            "Speed": 300, "FrostOnHitPercent": 40, "FrostOnHitTime": 2000 }));
    });
    let mut b = battle(&data, mine_only(), king_with("Frost", 19.5, 21.5));
    // SecondarySpawnDist 100 = 512 units from the pet, which stands with the King at (9984, 11008): the first at
    // angle 0, the second at angle pi. They act from the next tick, so after tick 31 they are where they came.
    step_to(&mut b, 32);
    let mites = deployed(&b.events, "Mite");
    assert_eq!(mites.len(), 2);
    assert_eq!((b.troops[mites[0].1].pos.x, b.troops[mites[0].1].pos.y), (10496, 11008));
    assert_eq!((b.troops[mites[1].1].pos.x, b.troops[mites[1].1].pos.y), (9472, 11008));
    step_to(&mut b, 300);
    let mites = deployed(&b.events, "Mite");
    assert_eq!(mites.iter().map(|m| m.0).collect::<Vec<_>>(), vec![31, 31, 93]);
    for &(_, m) in &mites {
        assert!(matches!(b.troops[m].kind(), Some(UnitKind::Summon { owner: Some(1), .. })));
        // FrostOnHitTime 2000 ms = 125 ticks.
        let hit = &b.troops[m].status().unwrap().on_hit[0];
        assert_eq!((hit.frost_pct, hit.frost_time), (40, 125));
    }
}

/// An Archer Tower at tile (10, 10) (7250 hundredths a shot, range 10 tiles from its centre (5888, 5888)); the King
/// comes down with `pet` at tile (2, 2) = 1024, outside that range (4864 x sqrt 2 = 6879 > 5120), and walks in.
/// With 1 hundredth of health left he falls to the first shot. Returns the tick he fell.
fn king_falls(b: &mut Battle) -> i64 {
    b.step();
    let k = b.hero_unit("King").unwrap();
    b.troops[k].hp = 1;
    while died(&b.events, "King").is_empty() && b.tick < 1200 {
        b.step();
    }
    died(&b.events, "King")[0]
}

fn tower_and_heroes(pet: &str) -> Value {
    json!({
        "army": { "heroes": [{ "name": "King", "pet": pet }, { "name": "Champion" }] },
        "actions": [
            { "type": "deploy_hero", "tick": 0, "hero": "King", "x": 2.0, "y": 2.0 },
            { "type": "deploy_hero", "tick": 0, "hero": "Champion", "x": 40.0, "y": 40.0 }
        ]
    })
}

#[test]
fn a_switching_pet_follows_another_hero_when_its_master_falls() {
    // The pet stays out of the tower's range (speed 0). King 0, pet 1, Champion 2.
    let data = data_with(|v| v["pets"]["Digger"] = pet(json!({ "Speed": 0, "HeroDeathAbilityType": "SwitchHero" })));
    let mut b = battle(&data, json!([{ "defId": "archer-tower", "x": 10, "y": 10 }]), tower_and_heroes("Digger"));
    king_falls(&mut b);
    assert!(matches!(b.troops[1].kind(), Some(UnitKind::Pet { master: 2 })));
}

#[test]
fn a_pet_ability_given_to_a_fallen_master_ends_on_him_after_the_pet_switches() {
    // DiggerGift starts at deploy and lasts 20000 ms = 1250 ticks; it gives the King (unit 0) DiggerBoost, which ends
    // with it. The King falls well before that and the pet switches to the Champion (unit 2), who has no abilities.
    // When DiggerGift ends, the ability it gave is ended on the King, who got it, not looked up on the Champion
    // (which indexed past the Champion's abilities and panicked).
    let data = data_with(|v| {
        v["pets"]["Digger"] = pet(json!({ "Speed": 0, "HeroDeathAbilityType": "SwitchHero", "SpecialAbilities": "DiggerGift",
            "SpecialAbilitiesLevel": "1" }));
        v["referenced"]["special_abilities"]["DiggerGift"] = entity(json!({ "DeactivateAfterTime": 20000, "GivenAbility": "DiggerBoost",
            "GiveAbilityToMaster": true }));
        v["referenced"]["special_abilities"]["DiggerBoost"] = entity(json!({ "BoostDamagePercentage": 10 }));
    });
    let mut b = battle(&data, json!([{ "defId": "archer-tower", "x": 10, "y": 10 }]), tower_and_heroes("Digger"));
    let fell = king_falls(&mut b);
    assert!(fell < 1250);
    assert!(matches!(b.troops[1].kind(), Some(UnitKind::Pet { master: 2 })));
    step_to(&mut b, 1300);
    assert_eq!(ability_events(&b.events, "DiggerGift"), vec![(0, false), (1250, true)]);
    let boost: Vec<(usize, bool)> = b
        .events
        .iter()
        .filter_map(|e| match e {
            cocsim::battle::Event::Ability { ability, id, ended, .. } if ability == "DiggerBoost" => Some((*id, *ended)),
            _ => None,
        })
        .collect();
    assert_eq!(boost.first(), Some(&(0, false)));
    assert!(boost.iter().all(|&(id, _)| id == 0), "{boost:?}");
}

#[test]
fn a_boosting_pet_casts_its_spell_on_itself_when_its_master_falls() {
    let data = data_with(|v| {
        v["pets"]["Bull"] = pet(json!({ "Speed": 0, "HeroDeathAbilityType": "BoostSelf", "HeroDeathAbilitySpell": "Rage", "HeroDeathAbilityLevel": 1 }))
    });
    let mut b = battle(&data, json!([{ "defId": "archer-tower", "x": 10, "y": 10 }]), tower_and_heroes("Bull"));
    king_falls(&mut b);
    let rage: Vec<_> = b.spells_on_field().into_iter().filter(|s| s.name == "Rage").collect();
    assert_eq!(rage.len(), 1);
    assert_eq!((rage[0].owner, rage[0].center), (Some(1), b.troops[1].pos));
}

#[test]
fn a_resurrecting_pet_brings_its_hero_back() {
    // The Egg's AltProjectile takes FixedTravelTime 500 ms = 31 ticks to where the King fell; then the King comes
    // back there as a new unit with Rage (the HeroDeathAbilitySpell) on him, and the Egg is spent.
    let data = data_with(|v| {
        v["pets"]["Egg"] = pet(json!({ "Speed": 0, "DPS": 0, "HeroDeathAbilityType": "ResurrectHero", "HeroDeathAbilitySpell": "Rage",
            "HeroDeathAbilityLevel": 1, "AltProjectile": "EggShot" }));
        v["referenced"]["projectiles"]["EggShot"] = entity(json!({ "FixedTravelTime": 500 }));
    });
    let mut b = battle(&data, json!([{ "defId": "archer-tower", "x": 10, "y": 10 }]), tower_and_heroes("Egg"));
    let fell = king_falls(&mut b);
    let at = b.troops[0].pos;
    step_to(&mut b, fell + 31);
    assert_eq!(deployed(&b.events, "King").len(), 1);
    step_to(&mut b, fell + 32);
    let king = deployed(&b.events, "King");
    assert_eq!(king.len(), 2);
    let (tick, new) = king[1];
    assert_eq!(tick, fell + 31);
    assert_eq!(b.hero_unit("King"), Some(new));
    assert!(matches!(b.troops[new].kind(), Some(UnitKind::Hero { slot: 0, .. })));
    // Full health (100_000) when he comes back; at most one tower shot (7250) can have landed in that tick.
    assert!(b.troops[new].alive && b.troops[new].hp >= 100_000 - 7250);
    assert_eq!(died(&b.events, "Egg"), vec![fell + 31]);
    assert!(b.spells_on_field().iter().any(|s| s.name == "Rage" && s.owner == Some(new) && s.center == at));
}

#[test]
fn a_revived_hero_does_not_use_an_ability_again() {
    // KingRage (the Vial's player ability, MaxActivations 1) here has SimulatePlayerInputOnDeath: never pressed, it
    // starts as the King falls. The Egg brings him back 31 ticks later; a press 14 ticks after that starts nothing,
    // since its one start is spent.
    let data = data_with(|v| {
        v["pets"]["Egg"] = pet(json!({ "Speed": 0, "DPS": 0, "HeroDeathAbilityType": "ResurrectHero", "AltProjectile": "EggShot" }));
        v["referenced"]["projectiles"]["EggShot"] = entity(json!({ "FixedTravelTime": 500 }));
        v["referenced"]["special_abilities"]["KingRage"]["levels"][0]["SimulatePlayerInputOnDeath"] = json!(true);
    });
    let mut b = battle(&data, json!([{ "defId": "archer-tower", "x": 10, "y": 10 }]), json!({
        "army": { "heroes": [{ "name": "King", "pet": "Egg", "equipment": ["Vial"] }] },
        "actions": [{ "type": "deploy_hero", "tick": 0, "hero": "King", "x": 2.0, "y": 2.0 }]
    }));
    let fell = king_falls(&mut b);
    b.schedule(&data, &plan(json!({ "actions": [{ "type": "ability", "tick": fell + 45, "hero": "King" }] }))).unwrap();
    step_to(&mut b, fell + 60);
    assert_eq!(deployed(&b.events, "King").iter().map(|k| k.0).collect::<Vec<_>>(), vec![0, fell + 31]);
    assert_eq!(starts(&b.events, "KingRage"), vec![fell]);
    let warning = format!("ability for King at tick {}: nothing to activate", fell + 45);
    assert!(b.warnings.iter().any(|w| w.starts_with(&warning)), "{:?}", b.warnings);
}

#[test]
fn a_pet_that_prefers_heroes_turns_to_a_defending_hero() {
    // The King and a pet that cannot move stand at tile (10, 10) = (5120, 5120). A Clan Castle at tile (10, 13) lets
    // a Barbarian out at once at its centre (5888, 7424), 2428 units away, inside the 7-tile = 3584 retaliation
    // radius: the pet takes it on first. The Queen's banner at tile (17, 10) puts her at (9216, 5632), 4128 away;
    // she walks in, and by tick 60 she is inside the radius but still further than the Barbarian. With PreferHeroes
    // the pet has turned to her; without, it keeps on the Barbarian until it falls.
    let foe = |prefer: bool| {
        let data = data_with(|v| {
            v["buildings"]["Clan Castle"] = entity(json!({ "BuildingClass": "Other", "Width": 3, "Hitpoints": 6000 }));
            v["pets"]["Liz"] = pet(json!({ "Hitpoints": 50000, "Speed": 0, "PreferHeroes": prefer }));
        });
        let objects = json!([
            { "defId": "hero-banner", "x": 17, "y": 10, "mode": "queen" },
            { "defId": "clan-castle", "x": 10, "y": 13, "troops": "1x0" }
        ]);
        let mut b = battle(&data, objects, king_with("Liz", 10.0, 10.0));
        step_to(&mut b, 60);
        let (queen, barbarian) = (b.defenders.iter().position(|d| d.spec.name == "Queen").unwrap(), b.defenders.iter().position(|d| d.spec.name == "Barbarian").unwrap());
        let (pet, r) = (b.troops[1].pos, 7 * 512);
        let (dq, db) = (dist2(pet, b.defenders[queen].pos), dist2(pet, b.defenders[barbarian].pos));
        assert!(b.defenders[barbarian].alive && db < dq && dq <= r * r, "{dq} {db}");
        let names = [(queen, "Queen"), (barbarian, "Barbarian")];
        b.troops[1].foe.and_then(|d| names.iter().find(|n| n.0 == d).map(|n| n.1))
    };
    assert_eq!(foe(true), Some("Queen"));
    assert_eq!(foe(false), Some("Barbarian"));
}

#[test]
fn a_masters_ability_button_ends_the_pets_input_ability() {
    // SneezeForm starts at deploy (ActiveAfterPlaceCommand) and has DeactivateAfterPlayerInput: the King's press at
    // tick 100 ends it on the pet's turn that tick.
    let data = data_with(|v| {
        v["pets"]["Sneeze"] = pet(json!({ "SpecialAbilities": "SneezeForm", "SpecialAbilitiesLevel": "1" }));
        v["referenced"]["special_abilities"]["SneezeForm"] = entity(json!({ "ActiveAfterPlaceCommand": true, "DeactivateAfterPlayerInput": true,
            "BoostDamagePercentage": 10 }));
    });
    let mut b = battle(&data, mine_only(), json!({
        "army": { "heroes": [{ "name": "King", "pet": "Sneeze", "equipment": ["Vial"] }] },
        "actions": [
            { "type": "deploy_hero", "tick": 0, "hero": "King", "x": 2.0, "y": 2.0 },
            { "type": "ability", "tick": 100, "hero": "King" }
        ]
    }));
    step_to(&mut b, 200);
    assert_eq!(ability_events(&b.events, "SneezeForm"), vec![(0, false), (100, true)]);
    assert_eq!(starts(&b.events, "KingRage"), vec![100]);
}

/// The King with a flying "Bird" that brings one flying Egg at once (SummonTroop, SummonsInheritMaster), at tile
/// (2, 2) = 1024 by a mine at tile (0, 3) (its base 512 away: in reach of both) and a ground-only Archer Tower at
/// tile (6, 6) (centre 3840, 3982 away: in range), which fires 7250-hundredth shots every 31 ticks at the King only.
/// With `bird_attacks` 1 the Bird is spent by its first hit (AttackCount), at tick 62. At tick 70 (three shots in, at
/// 78_250) the King is left 1 hundredth and falls to the next shot. Returns the battle and the tick he fell.
fn egg_run(bird_attacks: i64) -> (Battle, i64) {
    let data = data_with(|v| {
        v["buildings"]["Archer Tower"]["levels"][0]["AirTargets"] = json!(false);
        v["pets"]["Bird"] = pet(json!({ "IsFlying": true, "SummonTroop": "Egg", "SummonTroopCount": 1, "SummonLimit": 1,
            "SummonCooldown": 100000, "SummonsInheritMaster": true, "AttackCount": bird_attacks }));
        v["referenced"]["characters"]["Egg"] = entity(json!({ "Hitpoints": 100, "DPS": 0, "AttackSpeed": 1000, "Speed": 0, "IsFlying": true,
            "HeroDeathAbilityType": "ResurrectHero", "HeroDeathAbilitySpell": "Rage", "HeroDeathAbilityLevel": 1, "AltProjectile": "EggShot" }));
        v["referenced"]["projectiles"]["EggShot"] = entity(json!({ "FixedTravelTime": 500 }));
    });
    let objects = json!([{ "defId": "gold-mine", "x": 0, "y": 3 }, { "defId": "archer-tower", "x": 6, "y": 6 }]);
    let mut b = battle(&data, objects, king_with("Bird", 2.0, 2.0));
    step_to(&mut b, 70);
    assert!(b.troops[0].alive);
    b.troops[0].hp = 1;
    while died(&b.events, "King").is_empty() && b.tick < 600 {
        b.step();
    }
    let fell = died(&b.events, "King")[0];
    step_to(&mut b, fell + 32);
    (b, fell)
}

#[test]
fn a_summon_that_inherits_the_master_resurrects_it() {
    // The Bird lives: its Egg (Summon of the Bird) acts on the King's death; 31 ticks later he is back.
    let (b, fell) = egg_run(0);
    assert_eq!(deployed(&b.events, "Egg").len(), 1);
    assert!(b.troops[1].alive);
    let king = deployed(&b.events, "King");
    assert_eq!((king.len(), king[1].0), (2, fell + 31));
    assert_eq!(died(&b.events, "Egg"), vec![fell + 31]);
    // The revived King has the Bird again.
    assert!(matches!(b.troops[1].kind(), Some(UnitKind::Pet { master }) if *master == king[1].1));

    // The Bird fell first (tick 62): its Egg still brings the King back.
    let (b, fell) = egg_run(1);
    assert_eq!(died(&b.events, "Bird"), vec![62]);
    let king = deployed(&b.events, "King");
    assert_eq!((king.len(), king[1].0), (2, fell + 31));
    assert_eq!(died(&b.events, "Egg"), vec![fell + 31]);
}

#[test]
fn a_pet_that_lays_its_egg_when_placed_gets_its_hero_back() {
    // Phoenix-like: the Bird's own ability (ActiveAfterPlaceCommand, SpawnedTroop) lays one Egg on the Bird as it is
    // put down at tick 0 (summons track spawns it, owned by the Bird). Same field and shots as egg_run: the King is
    // left 1 hundredth at tick 70 and falls to the next shot; the Egg, which inherits the Bird's master, brings him
    // back 31 ticks later (FixedTravelTime 500 ms) and is spent.
    let data = data_with(|v| {
        v["buildings"]["Archer Tower"]["levels"][0]["AirTargets"] = json!(false);
        v["pets"]["Bird"] = pet(json!({ "IsFlying": true, "SummonsInheritMaster": true, "SpecialAbilities": "LayEgg", "SpecialAbilitiesLevel": "1" }));
        v["referenced"]["special_abilities"]["LayEgg"] = entity(json!({ "ActiveAfterPlaceCommand": true, "DeactivateAfterTime": 1,
            "MaxActivations": 1, "SpawnedTroop": "Egg", "SpawnnedTroopsPerHit": 1, "TroopCount": 1 }));
        v["referenced"]["characters"]["Egg"] = entity(json!({ "Hitpoints": 100, "DPS": 0, "AttackSpeed": 1000, "Speed": 0, "IsFlying": true,
            "HeroDeathAbilityType": "ResurrectHero", "HeroDeathAbilitySpell": "Rage", "HeroDeathAbilityLevel": 1, "AltProjectile": "EggShot" }));
        v["referenced"]["projectiles"]["EggShot"] = entity(json!({ "FixedTravelTime": 500 }));
    });
    let objects = json!([{ "defId": "gold-mine", "x": 0, "y": 3 }, { "defId": "archer-tower", "x": 6, "y": 6 }]);
    let mut b = battle(&data, objects, king_with("Bird", 2.0, 2.0));
    step_to(&mut b, 70);
    let egg = deployed(&b.events, "Egg");
    assert_eq!(egg.len(), 1);
    assert_eq!(egg[0].0, 0);
    assert!(matches!(b.troops[egg[0].1].kind(), Some(UnitKind::Summon { owner: Some(1), .. })));
    b.troops[0].hp = 1;
    while died(&b.events, "King").is_empty() && b.tick < 600 {
        b.step();
    }
    let fell = died(&b.events, "King")[0];
    step_to(&mut b, fell + 32);
    let king = deployed(&b.events, "King");
    assert_eq!((king.len(), king[1].0), (2, fell + 31));
    assert_eq!(died(&b.events, "Egg"), vec![fell + 31]);
    assert!(!b.warnings.iter().any(|w| w.contains("spawns (pets track)")), "{:?}", b.warnings);
}

#[test]
fn a_wall_breaking_pet_takes_the_wall_in_its_masters_way() {
    // A ring of walls on tiles 18 and 24 round the mine (tiles 20..23), with open ground between; the King, from tile
    // (14, 14), routes to the mine through one of them (Troop::wall). The Yak's DamageMultiplierTarget is Wall, so it
    // takes that wall at once.
    let data = data_with(|v| v["pets"]["Yak"] = pet(json!({ "LeashLength": 581, "DamageMultiplierPercent": 1000, "DamageMultiplierTarget": "Wall" })));
    let mut objects = vec![json!({ "defId": "gold-mine", "x": 20, "y": 20 })];
    for t in 18..=24 {
        objects.push(json!({ "defId": "wall", "x": t, "y": 18 }));
        objects.push(json!({ "defId": "wall", "x": t, "y": 24 }));
    }
    for t in 19..=23 {
        objects.push(json!({ "defId": "wall", "x": 18, "y": t }));
        objects.push(json!({ "defId": "wall", "x": 24, "y": t }));
    }
    let mut b = battle(&data, Value::Array(objects), king_with("Yak", 14.0, 14.0));
    b.step();
    let wall = b.troops[0].wall.expect("the King's route crosses a wall");
    assert!(b.buildings[wall].spec.is_wall());
    assert_eq!(b.troops[1].target, Some(wall));
}

#[test]
fn a_pets_spawn_delay_holds_it_off_the_field_then_it_idles() {
    // SpawnDelay 1600 ms = 100 ticks: placed with the King on tick 0, the pet comes to where he is on tick 100;
    // SpawnIdle 800 ms = 50 ticks: it stands until tick 150. The King lands at tile (40, 40) and walks toward the mine.
    let data = data_with(|v| v["pets"]["Liz"] = pet(json!({ "SpawnDelay": 1600, "SpawnIdle": 800 })));
    let mut b = battle(&data, mine_only(), king_with("Liz", 40.0, 40.0));
    let pet = |b: &Battle| b.heroes().iter().find(|h| h.name == "King").and_then(|h| h.pet_unit).unwrap();
    step_to(&mut b, 100);
    assert!(!b.troops[pet(&b)].alive);
    assert!(deployed(&b.events, "Liz").is_empty());
    step_to(&mut b, 101);
    let p = pet(&b);
    assert_eq!(deployed(&b.events, "Liz"), vec![(100, p)]);
    let (king, at) = (b.hero_unit("King").unwrap(), b.troops[p].pos);
    assert!(dist2(at, b.troops[king].pos) <= 64 * 64, "{at:?} {:?}", b.troops[king].pos);
    assert!(dist2(at, cocsim::geom::Pos { x: 40 * 512, y: 40 * 512 }) > 512 * 512, "the pet came where the King was placed");
    step_to(&mut b, 150);
    assert_eq!(b.troops[p].pos, at);
    step_to(&mut b, 151);
    assert_ne!(b.troops[p].pos, at);
}

#[test]
fn a_pet_whose_spawn_delay_outlasts_the_battle_never_comes_but_its_placement_ability_does() {
    // SpawnDelay 400000 ms is past the time limit: the pet never comes onto the field, but Lay (ActiveAfterPlaceCommand)
    // starts on placement and puts an Egg (no DPS) down with the King, and the Egg keeps to the King, not to buildings.
    let data = data_with(|v| {
        v["referenced"]["special_abilities"]["Lay"] = entity(json!({ "ActiveAfterPlaceCommand": true, "MaxActivations": 1,
            "DeactivateAfterTime": 1, "SpawnedTroop": "Egg", "TroopCount": 1 }));
        v["pets"]["Fen"] = pet(json!({ "SpawnDelay": 400000, "SpecialAbilities": "Lay", "SpecialAbilitiesLevel": "1" }));
        v["pets"]["Egg"] = pet(json!({ "DPS": 0, "Speed": 300 }));
    });
    let mut b = battle(&data, hall_and_mine(), king_with("Fen", 40.0, 40.0));
    step_to(&mut b, 600);
    assert!(deployed(&b.events, "Fen").is_empty());
    let eggs = deployed(&b.events, "Egg");
    assert_eq!(eggs.len(), 1);
    assert!(eggs[0].0 <= 1, "{eggs:?}");
    let (egg, king) = (eggs[0].1, b.hero_unit("King").unwrap());
    // The King has walked some 10 tiles toward a building; the Egg stays within the pet follow reach of him.
    let reach = cocsim::rules::pet_follow_reach(0) + 512;
    assert!(dist2(b.troops[egg].pos, b.troops[king].pos) <= reach * reach);
    assert!(b.troops[egg].target.is_none());
}

#[test]
fn a_hero_with_only_its_pet_beside_it_is_alone() {
    // AloneRage holds while no other attacking unit is within 300 (1536 units); the King's own pet, placed on the same
    // spot, does not count (rules::ALONE_COUNTS_ALL_ATTACKERS), so it starts on tick 0.
    let data = data_with(|v| {
        v["referenced"]["special_abilities"]["AloneRage"] = entity(json!({ "ActiveWhileAlive": true, "ActiveWhileAloneRadius": 300,
            "DeactivateWhileNotAloneRadius": 300, "MaxActivations": 9999, "BoostDamagePercentage": 100 }));
        v["equipment"]["Solo"] = entity(json!({ "AllowedCharacters": "King;", "RequiredBlacksmithLevel": 1,
            "MainAbilities": "AloneRage", "MainAbilityLevels": "1" }));
    });
    let mut b = battle(&data, mine_only(), json!({
        "army": { "heroes": [{ "name": "King", "pet": "Owl", "equipment": ["Solo"] }] },
        "actions": [{ "type": "deploy_hero", "tick": 0, "hero": "King", "x": 40.0, "y": 40.0 }]
    }));
    step_to(&mut b, 30);
    assert_eq!(ability_events(&b.events, "AloneRage"), vec![(0, false)]);
}
