//! Unit conversions and every behavioural assumption the tables do not settle. Each one is a hypothesis to confirm
//! against the client (see the game2sim calibration plan); nothing else in the crate hard-codes engine behaviour.
//!
//! A `pub const` bool here is a switch: the code takes one branch or the other on it, so flipping it changes the
//! battle (tests/rules_switches.rs fails when one gates nothing). A choice the code makes with no switch to flip
//! (one reading of a column, or what a mechanic it does not animate looks like) is a `// NAME (descriptive...)` note
//! beside the switches, so calibration notes can still cite it by name.

/// Position units per tile. Supercell's shared logic stores positions with 9 fractional bits.
pub const TILE: i64 = 512;
/// Logic tick length in milliseconds, so 62.5 ticks a second. Measured on the 18.600.7 client: a battle with no drop
/// while scouting freezes at game tick 13125, 1875 ticks of scouting (30 s) and 11250 of battle (180 s), and recorded
/// battles' lengths in ticks match their reported seconds at 16 ms a tick. Every conversion goes through it in integer
/// arithmetic (no rounded ticks-per-second): table times in ms with ms_to_ticks, lengths in seconds with
/// secs_to_ticks, per-second rates (speeds) with travel_ticks and distance_in.
pub const TICK_MS: i64 = 16;
pub const MS_PER_SECOND: i64 = 1000;
/// Battle length after the scouting phase (globals: ATTACK_LENGTH_SEC = 180): 11250 ticks. Tick 0 is the battle's
/// start: the first drop, or the end of the 30 s scouting phase (ATTACK_PREPARATION_LENGTH_SEC) without one.
pub const BATTLE_TICKS: i64 = secs_to_ticks(180);

pub const fn ms_to_ticks(ms: i64) -> i64 {
    ms / TICK_MS
}

pub const fn secs_to_ticks(secs: i64) -> i64 {
    ms_to_ticks(secs * MS_PER_SECOND)
}

/// Ticks to cover `distance` at `rate` (> 0) a second, truncated: distance / rate seconds of TICK_MS ticks.
pub fn travel_ticks(distance: i64, rate: i64) -> i64 {
    distance * MS_PER_SECOND / (rate * TICK_MS)
}

/// How far `rate` a second goes in `ticks` ticks, truncated.
pub fn distance_in(rate: i64, ticks: i64) -> i64 {
    rate * ticks * TICK_MS / MS_PER_SECOND
}

/// Ranges and radii in the tables are hundredths of a tile.
pub fn hundredths(v: i64) -> i64 {
    v * TILE / 100
}

/// Troop and projectile speeds are hundredths of a tile per second; returns position units per second.
pub fn speed(v: i64) -> i64 {
    v * TILE / 100
}

/// Hit points are kept in hundredths so per-hit damage (DPS x interval) stays exact.
pub fn hp(v: i64) -> i64 {
    v * 100
}

/// Damage per hit, in hundredths of a hit point, from a table DPS and attack interval in ms.
pub fn damage_per_hit(dps: i64, attack_ms: i64) -> i64 {
    dps * attack_ms / 10
}

/// Ticks a troop waits after reaching attack range before its first hit, unless its table sets
/// NewTargetAttackDelay. Hypothesis: one full attack interval.
pub const TROOP_FIRST_HIT_AFTER_INTERVAL: bool = true;

/// A defense fires on the tick it acquires a target. Hypothesis.
pub const DEFENSE_FIRES_ON_ACQUIRE: bool = true;

/// A burst weapon (BurstCount shots, BurstDelay ms apart) splits one attack's damage, DPS x AttackSpeed, evenly over
/// its shots, and AttackSpeed is the reload from a burst's last shot to the next burst's first. Hypothesis: the tables'
/// bursts often outlast AttackSpeed (Multi Gear Tower fast attack: 4 shots 192 ms apart, 350 ms AttackSpeed), so
/// AttackSpeed cannot be start-to-start for them, and Cannon burst mode then deals its normal mode's damage per shot.
pub const BURST_RELOAD_AFTER_LAST_SHOT: bool = true;

/// Ticks from a defense acquiring a target while idle to its first shot. A CoolDownOverride (always below AttackSpeed in
/// the tables: Super Wizard Tower 700 of 1300 ms, Spell Tower 68.8 of 70 s) is read as the cooldown part of the
/// attack cycle, so the rest of AttackSpeed is a wind-up before each shot. Hypothesis.
pub fn windup(attack_ms: i64, cooldown_override_ms: i64, interval: i64) -> i64 {
    if cooldown_override_ms > 0 {
        ms_to_ticks((attack_ms - cooldown_override_ms).max(0))
    } else if DEFENSE_FIRES_ON_ACQUIRE {
        0
    } else {
        interval
    }
}

// KNOCKBACK_IS_INSTANT (descriptive: the code follows it, with no switch to flip).
// Knockback (Pushback, RadialThrowDistance) moves a troop that far straight away from the impact, at once. Hypothesis:
// the client animates it over some ticks. A troop at the impact point itself, such as the one a homing shell lands on,
// goes on the way the shell travelled (from the defense that fired it); it went toward +y before, whichever way the
// base was turned. Hypothesis. A building's death blast (DieDamage) hits the troops its weapon targets.

/// Layout facings are degrees clockwise from the grid's -y direction (toward row 0). Hypothesis about the
/// goofygoblins format; a defense with a TargetingConeAngle only targets troops within half that angle of its facing.
pub fn facing_vector(degrees: i64) -> (f64, f64) {
    let r = (degrees as f64).to_radians();
    (r.sin(), -r.cos())
}

// SWEEP_PUSH_IS_INSTANT (descriptive: the code follows it, with no switch to flip).
// An Air Sweeper's wave pushes a troop the full ShockwavePushStrength at once, straight away from the sweeper, when
// its front (ShockwaveExpandRadius deep, ShockwaveArcLength wide) reaches the troop. Hypothesis.

/// A building whose mode picks a weapon (UnlockWeaponMode, the Spell Tower) and whose layout gives no mode uses the
/// mode unlocked at level 1 (Rage). Hypothesis.
pub const DEFAULT_WEAPON_MODE_IS_FIRST_UNLOCKED: bool = true;

/// A spell pulse reaches a building or wall when any point of its footprint (the Width-square of whole tiles it
/// stands on, not the smaller BuildingW solid base) lies within the spell's Radius of the pulse's centre; the distance
/// a falloff or a fading freeze reads is that same distance, and a cone still aims by the building's centre. false
/// measures to the building's centre. Measured for Lightning in the 18.600.7 client (battles a2-a4, 13 Dec 2026: 15
/// casts on 5 spots, Radius 200): every building and wall whose tiles were 0 to 1.65 tiles from the cast lost the
/// spell's Damage (an X-Bow with its centre 3.50 tiles off, a Spell Tower 2.93, an Inferno Tower 2.96, walls 2.05 to
/// 2.32), and none whose tiles were 2.07 or more off (walls 2.07 and 2.11, an Air Defense 2.33). The solid base does
/// not fit: the hit X-Bow's base was 2.13 tiles off, the spared wall's 2.07. Other spells on buildings
/// (Earthquake, Freeze, Overgrowth, Totem, equipment blasts and auras) go through the same pulse and are assumed to
/// follow it. Hypothesis for them.
pub const SPELL_REACHES_BUILDING_FOOTPRINT: bool = true;

/// Tornado force tier (1..=5, 1 pulled hardest) by housing space; the table only gives TORNADO_SIEGE_FORCE_TIER for
/// siege machines. The housing bands are a hypothesis to calibrate.
pub fn tornado_tier(housing: i64) -> usize {
    match housing {
        ..=4 => 1,
        5..=9 => 2,
        10..=19 => 3,
        20..=29 => 4,
        _ => 5,
    }
}

// TORNADO_PULL_IS_RADIAL (descriptive: the code follows it, with no switch to flip).
// Each Tornado pulse pulls a troop straight toward the centre by its tier's force (hundredths of a tile per second)
// times the pulse interval; TornadoRotationSpeed and TornadoSpeedTowardsCenter only swirl it and are ignored.
// Hypothesis.

/// Characters fighting other characters reach at least half a tile (centre to centre); a Trap Air Skeleton has no
/// AttackRange at all. Hypothesis, in hundredths of a tile.
pub const MELEE_REACH: i64 = 50;

/// Attacking troops that fight defenders (no favourite target, or ForceRetaliation) take on one within this many
/// tiles; the global CHAR_VS_CHAR_RADIUS_FOR_ATTACKER, read as tiles, overrides it.
pub const DEFAULT_RETALIATION_TILES: i64 = 7;

/// An attacking unit that finds no route to the defending unit it fights (a Clan Castle troop behind walls it will not
/// break, chase routes never crossing walls) drops it and goes back to buildings, and leaves that defending unit alone
/// until the terrain changes (a wall or building falls) or that defending unit moves to another spot (path::spot_of:
/// the half-tile cell it stands inside, or the border or corner between cells it stands on, so a step from inside a
/// cell onto that cell's border counts; one just let out inside the castle's footprint walks clear). False keeps the
/// old reading: it stands and waits for a route. Hypothesis.
pub const UNREACHABLE_FOE_IS_DROPPED: bool = true;

/// Clan Castle troops come out when an attacking troop is within CLAN_CASTLE_RADIUS tiles (default here), one every
/// CC_RELEASE_GAP_MS. The gap is a hypothesis.
pub const DEFAULT_CLAN_CASTLE_RADIUS_TILES: i64 = 13;
pub const CC_RELEASE_GAP_MS: i64 = 200;

/// An attacking unit whose row sets DoesNotOpenCC (spell Bats and Skeletons, the Totem, Ice, Yeti and Electro mites,
/// the King's snakes, the Phoenix Egg) never lets the defending Clan Castle troops out by coming near. The flag names
/// only the Clan Castle, so with this true such a unit still wakes Town Hall guardians (ActivationRadius); false
/// would spare them too. Hypothesis.
pub const DOES_NOT_OPEN_CC_WAKES_GUARDIANS: bool = true;

/// DamageReductionToStorages (spell Bats and Skeletons 85, Ice and Yeti mites 50) cuts that percent of a unit's hits
/// on storages (MaxStoredGold, MaxStoredElixir or MaxStoredDarkElixir above 0). With this true the Town Hall and the
/// Clan Castle, which hold resources too, are not storages here, as the spells' Immunity* groups set them apart;
/// false counts them. Hypothesis.
pub const STORAGE_REDUCTION_SPARES_TOWN_HALL: bool = true;

/// A hero banner is a square this many tiles wide; the hero's home is its centre. Hypothesis.
pub const HERO_BANNER_TILES: i64 = 2;

/// A Town Hall that HousesGuardians houses one guardian: the guardians table entry its layout mode names
/// (GameData::guardian_named: "logger", "longshot", "smasher", or a table, character, skin or banner name), else the
/// table's isDefault entry (InfernoArtillery, the Longshot), which a mode naming no guardian also gets, with a warning.
/// False restores the earlier reading, drawn from the layouts never giving the mode "smasher": ALWAYS_HOUSED_GUARDIAN
/// (the Smasher) housed beside that one. Evidence, read 2026-12-12: the export has no guardian count or always-housed
/// column (SpawnAmounts 1, isDefault on InfernoArtillery alone); Supercell's Town Hall 18 release notes (17 Nov 2025,
/// supercell.com/en/games/clashofclans/blog/release-notes/town-hall-18-crash-lands-update/) say "Only one Guardian can
/// defend at a time", picked in the Town Hall's Guardian menu, and the client's texts agree. raid1 (12 Dec 2026) was a
/// battle in the game client against our own TH18 base, not a matchmade raid: a self-attack with 17 Dragons on the
/// nulls-slot1 layout, made in the nulls-clash layout editor. The roof held one figure, the level-5 Logger, which left
/// it when the first Dragons came within its 16 tiles. No Smasher ever appeared, though the buildings the Dragons
/// destroyed stood 6 to 7 tiles from the Town Hall's centre and the Dragons (range 2.5 tiles) were within about 10
/// tiles of it, inside the Smasher's 12-tile ActivationRadius (it targets air), for about 20 s. Which guardian a layout
/// without a mode holds is not known: the export's default is used. Hypothesis.
pub const ONE_GUARDIAN_PER_TOWN_HALL: bool = true;
/// The guardian the earlier reading (ONE_GUARDIAN_PER_TOWN_HALL false) housed in every guardian Town Hall.
pub const ALWAYS_HOUSED_GUARDIAN: &str = "MeleeAreaaaa";

/// A builder repairs damaged buildings within this many tiles of its hut. Hypothesis. Against it (probe b1, 13 Dec):
/// the Air Defense at (20, 25), its centre 8.75 tiles from the hut at (13, 30), took three Lightnings at 156, 358 and
/// 554 and was never repaired between them, while that builder's neighbours repaired an Army Camp about 8.1 tiles off
/// from 925 (first damage 772); here the builder repairs it between the casts and it survives to 4285. The game's
/// repairs come 50-400 ticks after the damage, 67.5 hit points a step; what delays or bounds them is not known.
pub const BUILDER_REPAIR_TILES: i64 = 10;

/// A Skeleton Trap set to air mode triggers on flyers only and spawns air skeletons; otherwise ground. Hypothesis.
pub const SKELETON_AIR_MODE: &str = "air";

/// Crafting Station modes in layouts and the seasonal defense archetype each one builds.
pub const SEASONAL_MODES: [(&str, &str); 3] =
    [("cake-a-pult", "Cake Thrower"), ("hero-hunter", "Headhunter Tower"), ("hot-candle", "Inferno Candle")];

// SEASONAL_MODULES_MAXED (descriptive: the code follows it, with no switch to flip).
// A crafted defense has every module (hit points, attack, effect) at its last level, so its archetype ability is at
// its last tier too, and it is targeted as a Defense. Layouts give no module levels. Hypothesis.

/// Revenge Tower tiers (DebrisTowerTier2 to 4: ActiveAfterNumBuildingsDestroyed 5, 25 and 50) count the buildings
/// destroyed, not destruction percent (revenge_tier_count). True reads the column as percent (threshold_percent), the
/// earlier reading, which on a full TH18 base of 94 counted buildings starts stage 3 a building early (24) and stage 4
/// three early (47). Evidence, read 2026-12-12: the column names buildings, and the export has no percent column for
/// the tower. The client's text for the tiers (TID_REVENGE_TOWER_ABILITY_INFO, filled from DebrisTowerTier1's
/// InfoScreenAttribute1 to 3: 5, 25 and 50) reads "Gets angrier and stronger when <num>, <num2> and <num3> buildings
/// are destroyed". Supercell's Town Hall 18 release notes (17 Nov 2025,
/// supercell.com/en/games/clashofclans/blog/release-notes/town-hall-18-crash-lands-update/) give stages at "5, 20, and
/// 40 buildings are destroyed in a defense"; its balance notes of 28 Jan 2026
/// (supercell.com/en/games/clashofclans/blog/news/balance-changes-4) moved stage 3 to 25 and stage 4 to 50 destroyed
/// buildings (were 20 and 40) and slowed its attack from 300 to 350 ms, the export's Tier4 AttackSpeed, so the export
/// carries the changed values. Inferred: the buildings that count are the percent's (walls left out), and the last
/// tier holds past Tier4's DeactivateAfterNumBuildingsDestroyed 100, which is not modelled. Hypothesis.
pub const REVENGE_TIERS_BY_PERCENT: bool = false;

// POISON_ON_HIT_FULL_DPS (descriptive: the code follows it, with no switch to flip).
// A poison-on-hit (Headhunter Tower) slows the troop it hits and deals the poison spell's PoisonDPS for
// PoisonOnHitDuration, refreshed by each hit (a hero takes the spell's HeroDamageMultiplier of it,
// DEFENSE_HERO_DAMAGE_MULTIPLIER); PoisonIncreaseSlowly's ramp is ignored, which overstates it. Hypothesis.

/// Troop attack range is measured to the edge of the target's solid base (BuildingW), not its footprint.
/// Defense range is measured from the defense's centre to the troop's position. Hypotheses.
pub const RANGE_TO_SOLID_EDGE: bool = true;

/// The reported destruction percent (Outcome::percent, the Destroyed events, a plan's PercentAtLeast trigger) is
/// ceil(100 x destroyed / counted): walls do not count and every other building counts the same, whatever its hit
/// points. False floors it, the earlier reading. Evidence (raid1, 12 Dec 2026): the HUD read 0, then 2, 3, 4, 5, 6,
/// 7, 8, 9, 10, 11 and 12, no step missing, as the 1st to 11th of the base's 94 counted buildings fell (the 6 shows in
/// the frames at 6.59 s; only the run's record.json missed it), and the result screen 12; ceil fits a count of 92 to 99
/// buildings, and floor, rounding half up and hit-point weighting fit none. With more than 100 counted the formula
/// reads 100 before the last one falls (the third star still waits for it); that follows from the formula and was not
/// observed. Hypothesis.
pub const PERCENT_ROUNDS_UP: bool = true;

/// The battle's own destruction thresholds (the 50% star, hidden buildings appearing at
/// HIDDEN_BUILDING_APPEAR_DESTRUCTION_PERCENTAGE, and Revenge Tower tiers if read by percent, REVENGE_TIERS_BY_PERCENT)
/// compare the exact fraction destroyed: 100 x destroyed >= threshold x counted, as cocsim did before
/// PERCENT_ROUNDS_UP. False compares the reported, rounded-up percent. Unknown (2026-12-12): neither the export nor a
/// public source says which, and raid1 stopped at 12%. For the star they differ only one building short of half, with an odd count above 50 or any count above 101:
/// 47 of 95 is 49.47%, shown as 50%; with 94 counted (raid1's base) the star comes at 47 either way. A raid stopped
/// there on a base with an odd count, Town Hall standing, would settle it on the result screen. The third star needs
/// every counted building destroyed either way. Hypothesis.
pub const DESTRUCTION_THRESHOLDS_EXACT: bool = true;

/// The reported destruction percent (PERCENT_ROUNDS_UP).
pub fn destruction_percent(destroyed: usize, counted: usize) -> u32 {
    match counted {
        0 => 0,
        _ if PERCENT_ROUNDS_UP => (destroyed * 100).div_ceil(counted) as u32,
        _ => (destroyed * 100 / counted) as u32,
    }
}

/// The percent the battle's thresholds compare (DESTRUCTION_THRESHOLDS_EXACT): floor(100 x destroyed / counted),
/// which reaches a whole-number threshold exactly when the fraction destroyed does, or the reported percent.
pub fn threshold_percent(destroyed: usize, counted: usize) -> u32 {
    match counted {
        0 => 0,
        _ if DESTRUCTION_THRESHOLDS_EXACT => (destroyed * 100 / counted) as u32,
        _ => destruction_percent(destroyed, counted),
    }
}

/// Stars: one for 50% (threshold_percent), one for the Town Hall, one for every counted building destroyed.
pub fn stars(destroyed: usize, counted: usize, town_hall_destroyed: bool) -> u32 {
    (threshold_percent(destroyed, counted) >= 50) as u32 + town_hall_destroyed as u32 + (counted > 0 && destroyed >= counted) as u32
}

/// What a Revenge Tower's tiers (ActiveAfterNumBuildingsDestroyed) are compared with: the counted buildings destroyed,
/// or, read `by_percent` (the battle passes REVENGE_TIERS_BY_PERCENT), threshold_percent. The reading is an argument
/// so both stay testable whichever way the switch is set.
pub fn revenge_tier_count(destroyed: usize, counted: usize, by_percent: bool) -> u32 {
    if by_percent {
        threshold_percent(destroyed, counted)
    } else {
        destroyed as u32
    }
}

/// Troops cannot be placed within this many tiles of a visible building's footprint (the red zone). Hypothesis.
pub const RED_ZONE_TILES: f64 = 1.0;

/// Deployable border around the 44x44 building grid, in tiles. Hypothesis.
pub const MAP_BORDER_TILES: i64 = 3;

/// Path cost of one half-tile step, in hundredths of a tile; a diagonal step costs sqrt(2) times as much. The
/// globals' WALL_COST_BASE (1000) is read in the same unit: crossing a wall costs as much as walking 10 tiles.
pub const STEP_COST: u32 = 50;
pub const DIAGONAL_COST: u32 = 71;
pub const DEFAULT_WALL_COST: u32 = 1000;

// ROUTE_START_ON_A_BORDER (descriptive: the code follows it, with no switch to flip).
// Routes run over half-tile cells, and every building's centre, every hero banner's and every tile corner a plan drops
// on lies on a border between cells. A unit standing on a border starts its route from whichever cell there is lowest
// on the route's field (path::start_cell); one inside a building steps out to the open cell nearest its exact position,
// the lowest on the field of equally near ones (Grid::nearest_open); a route line through a cell corner needs all four
// cells there clear (Grid::clear_line), as a diagonal step does; and a route to a unit standing on a border leads to
// that border point (path::spot_of). Taking the cell right of and below a border instead, as plain flooring does,
// turned with the base into a different choice. Hypothesis: the client's own path grid and rounding are unknown.

// ROUTE_TIES_TOWARD_GOAL (descriptive: the code follows it, with no switch to flip).
// Of equally cheap next cells on a route (Grid::descend_with), and of equally good cells to start one from
// (path::start_cell, Grid::nearest_open), a unit takes the one whose centre is nearest the route's goal point (the
// target building's centre, or the unit chased); of next cells still tied (two goal cells either side of a corner, on
// the goal point's diagonal), the one nearest where the unit stands; then the first in grid order. The grid's order
// alone decided before, which turned with the base into a different route. Ties left after all of these (the unit
// and the goal both on a line of symmetry of the cells, such as a builder at its hut's centre heading for a building
// level with it) still go by grid order. Hypothesis.

/// A ground troop compares this many of the nearest candidate buildings by path cost (globals TARGET_LIST_SIZE).
pub const DEFAULT_TARGET_LIST_SIZE: usize = 3;

/// Trap fuses are given as an animation frame (ActionFrame); frames are assumed to run at this rate.
pub const TRAP_ACTION_FPS: i64 = 24;

pub fn frames_to_ticks(frames: i64) -> i64 {
    ms_to_ticks(frames * 1000 / TRAP_ACTION_FPS)
}

/// A Spring Trap never throws a siege machine (its HousingSpace of 1 is a Workshop slot, not camp space): it deals its
/// Damage less SiegeDamageReductionPercent instead, as the trap's column for siege machines implies. Hypothesis.
pub const SPRING_TRAP_SPARES_SIEGES: bool = true;

/// A trap's MinTriggerHousingLimit counts the housing of all qualifying troops inside its trigger radius together
/// (the Giga Bomb's 18), except for single-target traps, where one troop must meet it. Hypothesis.
pub const AREA_TRAPS_SUM_HOUSING: bool = true;

// ---- Attacking side: army, heroes, abilities, spells. ----

/// Hero slots when the export has no TAVERN_LEVEL_TO_HERO_SLOT_COUNT or no Hero Hall cap.
/// Hypothesis.
pub const DEFAULT_HERO_SLOTS: usize = 4;
/// Equipment pieces per hero when the hero row has no ItemSlotCount. Hypothesis.
pub const DEFAULT_EQUIPMENT_SLOTS: usize = 2;
/// Super troop types per army when the export has no MAX_ACTIVE_SUPER_LICENCES. Hypothesis.
pub const DEFAULT_SUPER_TROOP_TYPES: usize = 2;
/// Siege machines one battle may deploy (the loadout names one; Clan Castle siege machines are not modelled).
/// Hypothesis.
pub const SIEGES_PER_BATTLE: usize = 1;
/// Heroes take no army camp housing, so they are not counted against camp_housing. Hypothesis.
pub const HEROES_USE_NO_CAMP_HOUSING: bool = true;
/// An export without an army block (or without one of its numbers) sets no limit on that part of the army.
/// Hypothesis.
pub const ARMY_UNLIMITED_WITHOUT_EXPORT_BLOCK: bool = true;
/// A cast needs the spell in the plan's army (camp or Clan Castle); without an army no spell can be cast.
/// Hypothesis.
pub const SPELLS_NEED_LOADOUT: bool = true;
/// Equipment HitPoints and DPS add to the hero's own (hit points and raw table DPS). Hypothesis.
pub const EQUIPMENT_STATS_ADD: bool = true;

/// A hero's attack interval in ms with equipment AttackSpeedPercentage `pct` (summed over its pieces): the
/// attacks come `pct` percent more often, so interval = base * 100 / (100 + pct); damage per hit stays the
/// table's DPS x base interval. Hypothesis.
pub fn equipment_attack_ms(base_ms: i64, pct: i64) -> i64 {
    base_ms * 100 / (100 + pct).max(1)
}

/// An equipment piece whose MainAbilities names a spell rather than an ability carries that spell as an aura for
/// as long as the hero lives. Hypothesis.
pub const EQUIPMENT_SPELL_IS_PERMANENT_AURA: bool = true;
/// A hero with an alternate mode (Grand Warden) deploys on the ground when the loadout names no mode. Hypothesis.
pub const DEFAULT_ALT_MODE_IS_AIR: bool = false;
/// A hero's ability button starts every player-input ability it has (both equipment pieces' at once).
/// Hypothesis.
pub const PLAYER_INPUT_FIRES_ALL: bool = true;
/// A hero's ability button works once per battle, whatever the abilities' MaxActivations. Hypothesis.
pub const HERO_ABILITY_ONCE: bool = true;
/// An ability with SimulatePlayerInputOnDeath that was never used starts when its unit dies, from the corpse. False:
/// the game reads that column on the hit that would knock the unit out, while it still stands (AUTO_ABILITIES_ON_KO,
/// Battle::knocked_out), so a dead unit never starts one. In 18.600.7 the column is set on 40 rows: every hero player
/// ability (the six heroes' heals and 33 equipment main abilities, THBounceFootball and THPierceFootball on unused
/// pieces among them) and Sneezy's FlyingSpawnerTransformAbility (ActiveAfterPlaceCommand, not a button). Started from
/// the corpse, a heal saved nobody and the rest (the Barbarian Puppet's 44 Barbarians, the Seeking Shield's bounces)
/// came from a fallen hero. A living hero's unused button is also pressed once the battle is over (g2 and b2 of 13 Dec
/// 2026: the King's hit points rose by BarbarianKingAbilityHeal's 3250 plus the pieces' HealOnActivation 1386 + 1890
/// in the poll that read the ended battle, and five Barbarians stood at his feet with the game clock stopped; the
/// Dragon Duke's in b2 too); nothing that brings can act, and the battle here ends at that tick, so it is left out.
/// Measured.
pub const SIMULATE_PLAYER_INPUT_ON_DEATH: bool = false;
/// The attacker's in-game setting "Automatically use Abilities on KO" (TID_SETTING_AUTO_USE_HERO_ABILITIES: "Heroes or
/// Troops about to be knocked out will use their Ability if available"), when a plan does not give it
/// (Plan::auto_abilities_on_ko). It is the player's variable TriggerHeroAbilityOnDeath (variables.csv row 35,
/// DefaultValue 255: on for a new account). On, a hit (after shields) of at least an attacking hero's hit points first
/// presses his button if it is unused: each player ability with SimulatePlayerInputOnDeath starts (the usual checks,
/// charges and cooldown included), the heals on activation (the hero's own XAbilityHeal and the equipment's
/// HealOnActivation) land, and only then the hit; the button then counts as used, so a later planned press does
/// nothing. Every piece does what its button does: heals (Royal Gem's RCProtectiveCloak 2400), auras (Eternal Tome's
/// invulnerability, Healing Tome, Heroic Torch), shields (Giant Gauntlet, Metal Pants, Cosmic Portal), summons
/// (Barbarian, Archer, Healer, Hog Rider, Lavaloon and Henchmen Puppets, Action Figure, Magic Mirror), strikes (Seeking
/// Shield, Fireball, Frost Charm, Spiky Ball, Rocket Spear, Piercing Arrow, Dark Orb, Flame Blower, Stun Blaster,
/// Earthquake Boots), boosts (Rage Vial, Haste Vial, Invisibility Vial) and the Dragon Duke's dashes.
/// Read from the 18.600.7 client (libg.so): the hit-point component's damage function (0xe5a164), on a hit of at least
/// the unit's hit points, reads the visitor's variable 35 and simulates the button press of each ability with the
/// column for its level (0xe695a0 -> 0xe2e6d4) while the unit is alive. The real game, five cases on 13 Dec 2026, none
/// with a command for it: a2, the Grand Warden 34.92 of 3169 at 1940, 259.76 with the Eternal Tome aura at 1970 (less
/// two 30.08 hits, plus GrandWardenAbilityHeal 285), dead at 2584; b2 (no ability in the plan), the Warden 70.76 at
/// 2172, 265.52 at 2202; a3, the Royal Champion 579.91 at 2508, 3651.11 at 2546 with her shield thrown
/// (RoyalChampionAbilityHeal 1500 + RCProtectiveCloak 2400, less the hits between), dead at 2861; b1, the Champion
/// 25.12 at 2528, 3889.28 at 2542; b2, the Champion 97.04 at 4569, 3792.54 at 4583. Only g3, three and a half hours
/// earlier on the same account, stands against it: the King fell from 851.98 to 0 at 1436 and the Champion from 62.95
/// to 0 at 5484 with every ability unused and nothing started. Its clock started by itself under a host load of
/// 53-62; it is taken as an anomaly (or the setting off for that battle: a plan replaying it can say false). Measured.
pub const AUTO_ABILITIES_ON_KO: bool = true;
/// When abilities start on a knock-out hit (AUTO_ABILITIES_ON_KO) and the equipment or one of them heals on activation,
/// the hit leaves the hero at least one hundredth of a hit point, so a hit larger than the heal does not kill him that
/// tick. The client's condition (libg 0xe5a7ec-0xe5a810) is the equipment's heal (0xe072b0) or an ability column flag
/// (0xe6bf50) read here as the heal; every hero's own heal ability heals, so it holds for every hero whose abilities
/// start there. Hypothesis (no real hit has been seen larger than the heal it set off).
pub const KO_ABILITIES_KEEP_HERO_UP: bool = true;

/// Ticks from the cast of a spell (a plan's cast, a spell an ability, a death or a projectile delivers, or a defense's
/// spell) to its first pulse: DeployTimeMS then HitTimeMS (rules::SPELL_DEPLOY_TIME_DELAYS_FIRST_HIT), or HitTimeMS
/// alone with that switch off. ChargingTimeMS only times the charging effect. Hypothesis.
pub fn attack_spell_first_hit(spell: &crate::spec::SpellSpec) -> i64 {
    if SPELL_DEPLOY_TIME_DELAYS_FIRST_HIT {
        spell.deploy_time + spell.first_hit
    } else {
        spell.first_hit
    }
}

/// A WhileAlive ability with an ActivationCooldown starts again every cooldown, the first time one cooldown after
/// the unit comes; without a cooldown it starts once, when the unit comes. Hypothesis.
pub const WHILE_ALIVE_COOLDOWN_REFIRES: bool = true;
/// When a unit dies its active abilities end (their End effects run), whether or not DeactivateOnDeath is set.
/// Hypothesis.
pub const ABILITIES_END_AT_DEATH: bool = true;
// DEACTIVATE_ON_FIRST_CRITERION (descriptive: the code follows it, with no switch to flip).
// An active ability ends as soon as any of its deactivation criteria is met (time, hits, received hits, housing
// deployed, not alone, master death), with or without DeactivateWhenAnyCriteriaMet. Hypothesis.
/// ActiveAfterPlaceCommand (pets) means: when the unit is placed on the field. Hypothesis.
pub const PLACE_COMMAND_IS_DEPLOY: bool = true;
/// DeactivateAfterHousingSpaceDeployed counts housing the player deploys from the plan (troops, siege machines),
/// not heroes or summoned units. Hypothesis.
pub const DEPLOYED_HOUSING_COUNTS_PLAYER_DEPLOYS: bool = true;
/// ActiveAfterFriendlyHousingSpaceDied counts the housing of every attacking unit that dies (heroes, pets and
/// summons included) after the ability's unit came. Hypothesis.
pub const FRIENDLY_HOUSING_COUNTS_ALL_ATTACKERS: bool = true;
/// Received hits (ActivateAfterNumReceivedHits, DeactivateAfterNumReceivedHits) count every damage instance except
/// poison ticks and self-inflicted damage. Hypothesis.
pub const RECEIVED_HITS_SKIP_POISON: bool = true;
// AVATAR_TROOP_LEVEL_IS_MAX (descriptive: the code follows it, with no switch to flip).
// A summoned troop whose ability copies the level from the army (CopySpawnnedTroopLevelFromAvatar) is at the
// highest level the export allows. Hypothesis.
/// "Alone" (ActiveWhileAloneRadius, DeactivateWhileNotAloneRadius): with this false, no other living attacking unit
/// within the radius but the unit's own followers (its pet, units it summoned, and what those brought, such as the
/// Phoenix's egg), which keep to it by design: counting them would leave the Dragon Duke's rage-when-alone dead with
/// any pet. True counts every attacking unit. Calibrate against a client replay. Hypothesis.
pub const ALONE_COUNTS_ALL_ATTACKERS: bool = false;

/// A frozen, stunned or Overgrown defense drops its targets, burst and ramp-up, and must acquire again (wind-up
/// included) afterwards. Hypothesis.
pub const FREEZE_CLEARS_TARGETS: bool = true;
/// While DisableRetargeting holds, a unit does not turn to fight defending units either. Hypothesis.
pub const DISABLE_RETARGETING_SKIPS_DEFENDERS: bool = true;
/// An extended unit whose hit works out negative (a healer, a self-heal) does not damage or heal the building or
/// defending unit it hits. Plain troops keep the old path. Hypothesis.
pub const NEGATIVE_DAMAGE_SPARES_TARGETS: bool = true;
/// Traps go by TriggersTraps alone: invisible or untargetable attacking units still set them off, and a Seeking Air
/// Mine still picks them (traps do not choose targets the way defenses do). Hypothesis.
pub const TRAPS_SEE_UNTARGETABLE: bool = true;
/// A chain attack's next hop (Super Wizard Tower) skips invisible or untargetable attacking units, as a defense
/// choosing a target does. Hypothesis.
pub const CHAIN_SKIPS_UNTARGETABLE: bool = true;
/// Tiles outside the 44-tile map a spell may land when the export has no SPELL_CAST_MAX_TILES_OUTSIDE_MAP.
/// Hypothesis.
pub const DEFAULT_SPELL_CAST_MAX_TILES_OUTSIDE_MAP: i64 = 8;
/// A hero's pet comes down with it, at the same spot. Hypothesis.
pub const PET_DEPLOYS_WITH_HERO: bool = true;
/// A pet's SpawnDelay (ms; 100 for most pets, 400000 for the Phoenix, longer than a battle) holds it off the field
/// after its hero is placed: it is not alive meanwhile (nothing targets, heals or counts it) and comes to where its
/// master then is when the delay is over. Its AfterPlaceCommand abilities start at placement all the same, so the
/// Phoenix's egg (SpawnPhoenixEggAbility) comes down with the hero while the Phoenix itself never does. Hypothesis.
pub const PET_SPAWN_DELAY_HOLDS: bool = true;
/// Attacking Clan Castle troops (deploy_cc, or a siege machine's cargo) come down this many ms apart; 0 is all at
/// once. Hypothesis.
pub const CC_DEPLOY_GAP_MS: i64 = 0;
/// An aura (AuraSpell) moves with the unit carrying it, pulse by pulse. Hypothesis.
pub const AURA_FOLLOWS_OWNER: bool = true;
// CAST_SPELL_TARGET_NEAREST (descriptive: the code follows it, with no switch to flip).
// An ability's CastSpell lands on the nearest standing building of class CastSpellTarget (any non-wall building
// when the column is empty). Hypothesis.

// ---- status hypotheses ----

/// Table Speed units (hundredths of a tile per second) per point of a spell's SpeedBoost or SpeedBoost2. Spell
/// boosts are flat and in the movement speed the game displays, which is Speed / 12.5 (Speed 200 shows as 16,
/// Speed 400 as 32): Rage's 20..32 then adds 250..400 Speed and Haste's 28..56 adds 350..700. Read as table units
/// they would add 10..16% to a Dragon, too little for spells sold on speed. Hypothesis.
pub fn spell_speed_boost(v: i64) -> i64 {
    v * 25 / 2
}

/// Table Speed units per point of an ability's SpeedBoost (Rage Vial and Haste Vial 225..480, Stick Horse
/// 120..300): taken as table units added to Speed, so a Barbarian King's 200 rises to 425..680. Their size (ten
/// times a spell's) rules out the spells' display units. Hypothesis.
pub fn ability_speed_boost(v: i64) -> i64 {
    v
}

/// Table Speed a unit gains from a spell's movement boost and an ability's together (both in table Speed), attacking
/// or defending: the larger of the two, not their sum; a negative part (a slow) still counts in full. Measured only
/// where the ability's boost is the larger (probe b1, 13 Dec): the Barbarian King under Rage Vial (SpeedBoost 480)
/// walked through a level 7 Rage (a hero's SpeedBoost2 16 = 200) at 658 Speed (6.17 tiles in ticks 2934..2994),
/// against 680 for the Vial alone and 880 for the sum. That cannot tell "the larger holds" from "an active ability's
/// boost replaces the spell's"; where the spell's is the larger (Rage or Haste on a Super Barbarian, a defending
/// Smasher in a Spell Tower Rage) the larger is taken, a hypothesis.
pub fn movement_boost(spell: i64, ability: i64) -> i64 {
    spell.max(0).max(ability.max(0)) + spell.min(0) + ability.min(0)
}

/// Percent of a spell's DamageBoostPercent and of its SpeedBoost a hero gets, when the export has no
/// HERO_RAGE_MULTIPLIER / HERO_RAGE_SPEED_MULTIPLIER: all of it. Hypothesis.
pub const DEFAULT_HERO_RAGE_MULTIPLIER: i64 = 100;
pub const DEFAULT_HERO_RAGE_SPEED_MULTIPLIER: i64 = 100;

/// The SpeedBoost a hero gets from a spell: SpeedBoost2 when the spell sets it, else SpeedBoost x
/// HERO_RAGE_SPEED_MULTIPLIER / 100. Rage and Haste carry a SpeedBoost2 of half their SpeedBoost, matching the
/// global's 50; auras meant for heroes (Heroic Torch) set both alike. Hypothesis.
pub fn hero_spell_speed(speed: i64, speed2: i64, multiplier: i64) -> i64 {
    if speed2 > 0 {
        speed2
    } else {
        speed * multiplier / 100
    }
}

// DAMAGE_BOOST_IS_EXTRA_PERCENT (descriptive: the code follows it, with no switch to flip).
// DamageBoostPercent (spells) and BoostDamagePercentage (abilities) are extra damage in percent, kept as is in
// Status::spell_damage_pct and Status::ability_damage_pct (heroes' spell share already applied) for the hits
// track: a unit deals damage x (100 + boost) / 100. VisualRage's 1 only makes sense as +1%; the doubt is Rage's
// 130..190, which as extra damage makes a raged troop hit 2.3..2.9 times as hard. Hypothesis.

/// Ticks a spell pulse's boost, shield, invisibility, jump or extra health holds: BoostTimeMS (ShieldTime,
/// InvisibilityTime, JumpBoostMS), but at least one pulse interval and a tick, so a unit standing in a pulsing
/// spell keeps it from pulse to pulse (pulses land after units act). Hypothesis.
pub fn spell_hold(effect: i64, interval: i64) -> i64 {
    effect.max(interval + 1)
}

// STATUS_STRONGEST_WINS (descriptive: the code follows it, with no switch to flip).
// Stacking: several spells of a kind on one unit do not add; the strongest value holds, and on a tie the later
// expiry. Among a unit's active abilities the strongest value of each stat holds (an attack interval override:
// the shortest). A spell's and an ability's movement boosts do not add either: the larger holds (movement_boost;
// measured where the ability's is the larger). Spell and ability attack speed boosts add. Hypothesis.

/// Damage reduction: the stronger of the spell shield (ShieldProtectionPercent of Eternal Tome, Heroic Torch) and
/// the abilities' shield applies; a trap shield (TrapShieldProtectionPercent) then cuts trap damage further.
/// Damage a unit does to itself is never shielded. Hypothesis.
pub const SHIELDS_TAKE_STRONGEST: bool = true;

/// Ability stats (and their gates: invisible, untargetable...) hold from the ability's start to its end, not
/// during a PreActivationDelayTime wind-up. Hypothesis.
pub const ABILITY_STATS_DURING_WINDUP: bool = false;

// HEAL_ON_ACTIVATION_AT_ONCE (descriptive: the code follows it, with no switch to flip).
// HealOnActivation (a hero's own ability and every equipment piece) heals at once when the ability starts, not
// spread over its DeactivateAfterTime. Hypothesis.

/// The n-th heal pulse a unit takes within one heal interval of the first heals HEAL_STACK_PERCENT[n-1] percent of
/// its amount (the last entry for later ones); Healing spells and healing auras count alike. Without the global
/// every pulse heals in full. Hypothesis.
pub const HEAL_STACK_COUNTS_AURAS: bool = true;

/// Extra maximum health (ExtraHealthPermil): thousandths of the unit's maximum health, at least ExtraHealthMin and
/// at most ExtraHealthMax hit points (0: no bound). Gaining it adds as much health; losing it only caps health at
/// the lower maximum. The same holds for PercentHealthIncrease and HealthOverride. Hypothesis.
pub fn extra_health(max_hp: i64, permil: i64, min: i64, max: i64) -> i64 {
    let v = (max_hp * permil / 1000).max(hp(min));
    if max > 0 {
        v.min(hp(max))
    } else {
        v
    }
}

/// A SelfSpell with no Radius (TroopRage, TroopImmortality) acts on the unit that cast it only. Hypothesis.
pub const ZERO_RADIUS_SPELL_IS_SELF: bool = true;

/// A helping spell with FreezeTimeMS (Ice Block) freezes the attacker's own units it covers for that long; their
/// shield comes from the ability it gives (GiveSpecialAbility). Hypothesis.
pub const HELPING_FREEZE_HOLDS_OWN_UNITS: bool = true;

/// A unit given a spell's ability (GiveSpecialAbility: Ice Block, AngrySpell) gets it once per spell: not again
/// while it holds one of that name that is active, winding up or not yet started. Hypothesis.
pub const GIVEN_SPELL_ABILITY_ONCE: bool = true;

/// Jumping (Jump spell, IsJumper): a walker routes over walls from the moment it gains it and routes again,
/// around walls, when it loses it (same target: the global RETARGET_WHEN_EXITING_JUMP_SPELL is false in the export;
/// true would have it pick a target afresh, which the status track does when it is set). A walker
/// already in reach of its target with no wall in the way keeps attacking without a new route (the same holds when
/// an ability changes its reach). Flyers ignore the Jump spell. Hypothesis.
pub const JUMP_REROUTES: bool = true;

/// SelfDestruct on a unit's ability (a Queen clone) kills the unit when the ability ends; siege machines' own
/// self-destruct belongs to the siege track. Hypothesis.
pub const SELF_DESTRUCT_AT_END: bool = true;

// GROWTH_IS_VISUAL (descriptive: the code follows it, with no switch to flip).
// GrowthScale and JumpHeightPercentage only change how a unit looks. Hypothesis.

// ---- strike hypotheses ----

/// A spell's Immunity* columns exempt an object from every effect of that spell (damage, building and troop permil,
/// freeze, stun, slows, Overgrowth), not only from its damage. Objects fall in one group each: walls (BuildingClass
/// Wall), Town Hall and Clan Castle (BuildingClass Town Hall, or the Bunker column), storages (MaxStoredGold,
/// MaxStoredElixir or MaxStoredDarkElixir above 0; mines and collectors are not storages), other buildings; defending
/// heroes, guardians, and other characters (Clan Castle troops, builders, trap skeletons). Hypothesis; the damage
/// part is measured for Lightning's ImmunityTH_CC (battle a2, 13 Dec 2026: the Town Hall, its tiles 0.92 tiles from
/// two casts, took nothing).
pub const SPELL_IMMUNITY_COVERS_ALL_EFFECTS: bool = true;

/// Attack spells leave hidden buildings that are not yet revealed (a Hidden Tesla) alone, as troop splash does.
/// Measured for Lightning (battle a3, 13 Dec 2026): an unrevealed Hidden Tesla whose tiles were 1.91 tiles from two
/// casts took nothing. Hypothesis for other spells.
pub const SPELLS_SKIP_HIDDEN_BUILDINGS: bool = true;

/// Freeze ticks at `dist` (position units) from a spell's centre: FreezeTimeMS at the centre falling linearly to
/// FreezeOuterTimeMS at the edge of its radius ("outer"); without a FreezeOuterTimeMS, FreezeTimeMS everywhere.
/// `inner` and `outer` are ticks, `radius` position units. Hypothesis: the column might instead be the time for
/// characters, or for an outer ring.
pub fn freeze_ticks(inner: i64, outer: i64, dist: i64, radius: i64) -> i64 {
    if outer <= 0 || radius <= 0 {
        inner
    } else {
        inner - (inner - outer) * dist.clamp(0, radius) / radius
    }
}

/// A freeze with a FreezePercent (TH13 Frost) slows attacks and movement by that percent for its time instead of
/// stopping the object. Hypothesis.
pub const FREEZE_PERCENT_SLOWS: bool = true;

/// A spell that gives an ability (Ice Block's GiveSpecialAbility) freezes the attacker's own units it gives the
/// ability to, not defenses or defending units: its FreezeTimeMS is left to the status track. Hypothesis.
pub const FREEZE_WITH_GIVEN_ABILITY_IS_FRIENDLY: bool = true;

/// Repeated Earthquakes weaken: the n-th quake (a spell with BuildingDamagePermil, Earthquake Boots included, counted
/// together) to reach a building deals its BuildingDamagePermil part divided by this. 1, 3, 5, 7...: the in-game
/// "each further Earthquake deals less" with the commonly quoted 1/(2n-1) series. Hypothesis.
pub fn quake_divisor(n: i64) -> i64 {
    (2 * n - 1).max(1)
}

/// A spell's PreferredTargetDamageMod multiplies its whole damage (Damage and BuildingDamagePermil) on buildings of
/// the PreferredTarget class or name; false multiplies only Damage, leaving the permil part as it is. Walls an
/// Earthquake prefers leave this rule when QUAKE_WALLS_HAVE_OWN_SERIES is true (the client does not multiply their
/// BuildingDamagePermil by 5: battles b1-b3). Hypothesis for other preferred targets.
pub const PREFERRED_TARGET_MULTIPLIES_ALL_DAMAGE: bool = true;

/// Repeated Earthquakes on a wall the spell prefers (PreferredTarget Wall) do not weaken by quake_divisor and are not
/// multiplied by PreferredTargetDamageMod: the n-th quake to reach the wall deals quake_wall_hit_permil(n) thousandths
/// of the wall's hit points a pulse, scaled by the spell's BuildingDamagePermil over QUAKE_WALL_MEASURED_PERMIL.
/// Measured in the 18.600.7 client with Earthquake level 8 (BuildingDamagePermil 58, NumberOfHits 5,
/// PreferredTargetDamageMod 5; battles b1, b2 and b3 of 13 Dec 2026, four casts 200 ticks apart on one spot, walls of
/// 8000, 9000, 13000 and 14000 hit points alike): 5.8, 3.9, 5.933 and 10.45 percent a pulse for casts 1 to 4, so a
/// wall falls to the third pulse of the fourth quake, while other buildings took 5.8 percent and then a third, a fifth
/// and a seventh of it (quake_divisor). No column carries the wall series: spells.csv's DamagePermilMin and
/// PreferredDamagePermilMin are empty for Earthquake, and buildings.csv, building_classes.csv and globals.csv have no
/// Earthquake or wall-damage entry, so the series is a measured constant, not a table value. Scaling it by
/// BuildingDamagePermil for levels 1-4 (levels 5-8 all have 58, so the probes cannot tell this from a series that
/// ignores the level), holding the fourth value for a fifth quake, and counting quakes per wall rather than per battle
/// are hypotheses. false: walls take PreferredTargetDamageMod times the building series.
pub const QUAKE_WALLS_HAVE_OWN_SERIES: bool = true;

/// The BuildingDamagePermil the wall series (QUAKE_WALLS_HAVE_OWN_SERIES) was measured with.
pub const QUAKE_WALL_MEASURED_PERMIL: i64 = 58;

/// Thousandths of a wall's hit points a pulse of the n-th Earthquake (from 1) on it takes at
/// QUAKE_WALL_MEASURED_PERMIL, as (numerator, denominator): 58, 39, 178/3 and 209/2, the last for any later quake.
pub fn quake_wall_hit_permil(n: i64) -> (i64, i64) {
    const SERIES: [(i64, i64); 4] = [(58, 1), (39, 1), (178, 3), (209, 2)];
    SERIES[(n.max(1) as usize - 1).min(SERIES.len() - 1)]
}

/// DestroyWalls (Earthquake Boots, a Battle Drill surfacing) destroys every wall a pulse reaches outright, even when
/// the spell lists ImmunityWalls (which then only spares walls its damage and stun). Hypothesis.
pub const DESTROY_WALLS_DESTROYS_IN_RADIUS: bool = true;

/// Pulses a PoisonIncreaseSlowly spell takes to reach full strength: pulse k (from 1) deals min(k, this) / this of
/// its damage, and of its slows when the spell sets BoostLinkedToPoison. The ramp is counted from the cast, not per
/// target. Hypothesis: the ramp length is not in the tables.
pub const POISON_RAMP_PULSES: i64 = 5;

/// Percent of full strength of pulse `pulse` (0-based) of a ramping poison (see POISON_RAMP_PULSES).
pub fn poison_ramp_pct(pulse: i64) -> i64 {
    (pulse + 1).clamp(1, POISON_RAMP_PULSES) * 100 / POISON_RAMP_PULSES
}

// HERO_MULTIPLIERS_SCALE_DAMAGE_ONLY (descriptive: the code follows it, with no switch to flip).
// HeroDamageMultiplier and GuardianDamageMultiplier (percent; empty column = 100) scale only a spell's damage to
// defending heroes and guardians; heroes take its slows, freezes and stuns in full. Hypothesis.

/// Percent of a poison's slows a guardian takes when the export lacks the globals GUARDIAN_POISON_SPEED_MULTIPLIER
/// and GUARDIAN_POISON_ATTACK_SPEED_MULTIPLIER (which give that percent for movement and attack speed). Used for
/// poison spells (strike track) and for a PoisonOnHitSpell (hits track) alike. Hypothesis.
pub const DEFAULT_GUARDIAN_POISON_SLOW_PCT: i64 = 100;

/// Slows on a defending unit or a defense, from attack spells (strike track) or from poison and frost on a hit (hits
/// track), keep the strongest (most negative) one; an equal slow keeps the later expiry. Freezes and stuns keep the
/// later end. Hypothesis.
pub const SLOWS_KEEP_STRONGEST: bool = true;

/// A cone spell (ConeAngle, the Dragon Duke's Flame Blower) points from where it is cast toward its owner's current
/// target (the defending unit it fights, else the wall or building it attacks, even one the pulse itself destroys);
/// with no owner or target it covers the full circle. A MinRadius/MinDamage pair makes damage fall linearly from
/// Damage at MinRadius to MinDamage at the radius, as for defenses' cone shots. Hypothesis.
pub const CONE_SPELL_AIMS_AT_OWNER_TARGET: bool = true;

/// Overgrowth (the Overgrowth column) makes each non-immune building it reaches inert (does nothing) for its
/// FreezeTimeMS, untargetable by troops for its InvisibilityTime, and, with ShieldProtectionPercent 100, invulnerable
/// for its ShieldTime. Hypothesis.
pub const OVERGROWTH_INERT_UNTARGETABLE_INVULNERABLE: bool = true;

// STUN_ON_ACTIVATE_HITS_CURRENT_TARGET (descriptive: the code follows it, with no switch to flip).
// StunTargetOnActivateTime (Diggy surfacing) stuns the unit's current target when the ability starts: the defending
// unit it fights, else the building it is after (not a wall in the way). Hypothesis.

// ---- hits hypotheses ----

/// Damage boosts on an attacking unit's hit add up: damage x (100 + spell boost + ability boost) / 100, the boosts
/// being Status::spell_damage_pct (Rage, as added percent after any hero multiplier) and ability_damage_pct
/// (BoostDamagePercentage). Hypothesis: the client may multiply them instead.
pub const DAMAGE_BOOSTS_ADD: bool = true;

/// An ability's DPS override (Status::dps) gives damage per hit = DPS x the attack interval in ms of the active
/// ability that sets it (its AttackSpeed column), else the unit's own AttackSpeed column. Hypothesis.
pub const DPS_OVERRIDE_USES_ABILITY_ATTACK_SPEED: bool = true;

/// ExtraDamagePercentageAgainstTarget is a percent of the boosted hit, added to it; ExtraDamageFlat (hundredths) and
/// DamagePermilHp (thousandths of the target's maximum hit points) are added after the boosts, unboosted. Hypothesis.
pub const HIT_EXTRAS_AFTER_BOOSTS: bool = true;

/// An ExtraDamagePercentageAgainstTarget whose ExtraDamageTarget is empty applies against the ability's
/// PreferedTargetBuildingClass (the Piercing Arrow's Air Defense), or against every target when that is empty too.
/// Hypothesis.
pub const EXTRA_PCT_DEFAULT_TARGET_IS_PREFERRED_CLASS: bool = true;

/// Several DamagePermilHp on one unit (the Monolith Arrow's three tiers, 140, 100 and 50, each ending after its own
/// DeactivateAfterHousingSpaceDeployed) do not stack: the highest active one applies. Hypothesis.
pub const PERMIL_HP_TAKES_HIGHEST: bool = true;

/// The building class "Any Building" (Spiky Ball, Electromite) matches every building but walls. Hypothesis.
pub const ANY_BUILDING_SKIPS_WALLS: bool = true;

// ON_HIT_EFFECTS_AT_ATTACK (descriptive: the code follows it, with no switch to flip).
// On-hit effects of a unit's attack (frost, stun, poison, lifesteal or self damage) act on the attack's main target
// and the attacker when the attack is made, before a projectile lands; splashed targets only take damage.
// Hypothesis.

// FROST_ON_HIT_SLOWS (descriptive: the code follows it, with no switch to flip).
// Frost on a hit (FrostOnHitPercent for FrostOnHitTime) slows a defense's attacks (Effects::attack_slow) and a
// defending unit's attacks and moves (attack_slow, slow) by that percent; a projectile's SlowdownDefencePercent, when
// set, replaces the percent for defenses (Frost Charm: 50 on defenses, 100 on units). Two slows combine as
// SLOWS_KEEP_STRONGEST says. Hypothesis.

/// A frost of 100 percent or more (the Yetimite's FrostOnHitPercent 100 for 100 ms, Frost Charm's 100 on defending
/// units) stops the object for its time: it freezes it (Effects::frozen_until) instead of slowing it, since an attack
/// slowed by 100 percent would otherwise be stretched a hundredfold past the frost's end. Hypothesis.
pub const FULL_FROST_FREEZES: bool = true;

/// A PoisonOnHitSpell (Headhunter, Poison Lizard) acts on the hit object as its spell's pulse would: the spell's
/// Immunity* columns spare whole groups (walls; Town Hall and Clan Castle; storages; every other building, defenses
/// included, so ImmunityOtherBuildings leaves all defenses unslowed; defending heroes, guardians, other characters),
/// and heroes and guardians take HeroDamageMultiplier and GuardianDamageMultiplier percent of its PoisonDPS.
/// Hypothesis.
pub const POISON_ON_HIT_AS_ITS_SPELL: bool = true;

// SELF_DAMAGE_PER_ATTACK (descriptive: the code follows it, with no switch to flip).
// SelfDamagePerHit acts once per attack, however many buildings it splashes: negative heals the attacker
// (Vampstache), positive damages it. Hypothesis.

/// ChainAttackDepth counts hops after the first target (as the Super Wizard Tower and Super Wizard, depth 1 with
/// factor 15 or 10, must). Each hop goes to the ChainAttackFactor nearest objects not yet in the chain within
/// ChainAttackDistance of the last one (to a building's solid base), ChainAttackDelay later, its damage cut by
/// ChainAttackDamageReductionPercent of the previous hop's. Hypothesis.
pub const ATTACK_CHAIN_DEPTH_IS_HOPS: bool = true;

/// Whether an attacking unit's chain may hop onto walls. True: it hops from building to building, walls included.
/// False (taken): walls are skipped and each hop goes on to the nearest other building within ChainAttackDistance not
/// yet in the chain; hops from a defending unit go only to other defending units either way. This covers every
/// attacking unit with ChainAttack* columns: the Electro Dragon (measured), and by the same code path the Electro Owl,
/// the Dragon Duke's Electro Attack and the Super Wizard's ten-target chain (unmeasured: no probe used them).
/// Measured in the real game, Electro Dragon level 9: in probe b1 (13 Dec) the lone Electro Dragon hit the Revenge
/// Tower at (30, 4) at ticks 665, 882 and 1100 for 1785 each, with wall (29, 5) 1.5 tiles from the tower's centre and
/// the nearest building 3.54 tiles away, and no link followed (no wall and no building lost anything); its hit at 448 sent
/// its first link to the Crafting Station. Over the whole battle, of the timeline's hit-point steps in the chain's
/// series (1785, 1428, 1142.4, 913.92, 731.14, and those x2.9 under Rage) 112 fell on buildings and none on any of
/// the 325 walls (b2: 65 and none).
pub const CHAIN_HITS_WALLS: bool = false;

/// A chain whose ability gives a Damage starts its first hop from that Damage (boosted like the hit); with
/// ChainAttackKeepOriginalDamageForInitialHit the first target takes the unit's own hit, otherwise the ability's
/// Damage. ChainAttackAllowMultipleChains is not modelled (one chain per attack). Hypothesis.
pub const CHAIN_DAMAGE_FROM_ABILITY: bool = true;

/// A hero's attacks, and any unit's attacks while an ability overrides its Projectile, fly at the projectile's Speed
/// (or take its FixedTravelTime) from the unit to the target's centre; the damage is fixed at launch and the shot
/// does not miss. Other units keep instant hits, like plain troops. Hypothesis.
pub const HERO_HITS_TRAVEL: bool = true;

/// Projectiles an ability fires (ProjectileOnActivation) deal the ability's Damage without the unit's damage boosts.
/// Hypothesis.
pub const ABILITY_PROJECTILES_BOOSTED: bool = false;

// ACTIVATION_PROJECTILE_TARGETS_NEAREST (descriptive: the code follows it, with no switch to flip).
// An activation projectile with ProjectileOnActivationCopyTarget starts at what the unit attacks (its defending unit,
// wall or building), else the nearest building of the ability's PreferedTargetBuildingClass; without it, the nearest
// building of that class anywhere, else what the unit attacks. ProjectileOnActivationCount with DifferentTargets
// goes to that many nearest buildings of the class (fewer when fewer stand). Hypothesis.

// BOUNCES_SEEK_THE_CLASS (descriptive: the code follows it, with no switch to flip).
// A bouncing activation projectile (ProjectileBounces) bounces to the nearest building of the ability's class not yet
// hit, within the projectile's MaxBounceDistance, each bounce cut by its BounceDamageReductionPercent. Hypothesis.

/// A piercing activation projectile flies from the unit through its aim, out to PenetratingExtraRange past it but no
/// further than MaxTravelTime at its Speed or the map's edge (MAP_BORDER_TILES out), and hits once every building but
/// walls whose solid base, and every defending unit, lies within PenetratingRadius of its line, when it gets there.
/// Hypothesis.
pub const PIERCE_SKIPS_WALLS: bool = true;

/// An activation projectile's splash (DamageRadius, the Fireball's) hits buildings, walls included, and defending
/// units of the kinds it reaches (HitsGroundAndAir: both; else ground). Hypothesis.
pub const ABILITY_SPLASH_HITS_WALLS: bool = true;

/// An ability that fires activation projectiles and lasts "until criteria" (DeactivateAfterTime -1) with no other
/// end criterion ends when its last projectile has landed. Hypothesis.
pub const ABILITY_ENDS_WITH_ITS_PROJECTILES: bool = true;

/// MovementOverrideDistance is in tiles (71, about the 50-tile map's diagonal, so a dash always reaches its target):
/// position units of a dash at most. Hypothesis.
pub fn dash_distance(table: i64) -> i64 {
    table * TILE
}

// DASH_TAKES_THE_TURN (descriptive: the code follows it, with no switch to flip).
// A dash (MovementOverrideTarget) goes straight at the ability's Speed to its target (MapCenter: the centre of the
// 44-tile grid; TownHall: the Town Hall while it stands, else the centre); the unit does nothing else until it
// arrives, then picks a new target. With ActAsPenetratingProjectile it hits once every building but walls whose solid
// base, and every defending unit of the kinds named (at its position when the dash starts), lies within
// ActAsPenetratingRadius of its path, when it gets there. Hypothesis.

/// A dash started for a unit already dead (an ActiveOnDeath ability, or the Rocket Backpack's under
/// SIMULATE_PLAYER_INPUT_ON_DEATH; the knock-out start of AUTO_ABILITIES_ON_KO comes while the unit stands) does nothing
/// and ends at once: a fallen unit does not move or hit what it would have passed. Hypothesis.
pub const DEAD_UNITS_DO_NOT_DASH: bool = true;

// REFLECT_TO_NEAREST_ATTACKER (descriptive: the code follows it, with no switch to flip).
// Reflect (ReflectsDamage): when the unit has been hit since the last check (counted as received hits, checked at
// the start of each tick) and ReflectCooldownMS has passed, ReflectedDamage (hit points) goes to the nearest defense
// or defending unit that is targeting it within ReflectedRange, at the ReflectProjectile's Speed, and the unit heals
// HealOnReflect hit points. Hits taken during the cooldown are not reflected later. Hypothesis.

/// Units with DamageMultiplierPercent against DamageMultiplierTarget (Mighty Yak 2000, Super Giant 500, Stone Slammer
/// 2500: walls) deal that percent of each hit, after PreferedTargetDamageMod, to buildings of that class
/// (TroopSpec::damage_on). Every attacking unit's hits, plain troops' included, so a troop does not change when a
/// status makes it an extended unit; a siege machine's splash and Damage2 ring take it too (without the preferred
/// mod). Hypothesis.
pub const UNIT_DAMAGE_MULTIPLIER_VS_CLASS: bool = true;

/// An ability that casts a spell (CastSpell) and lasts "until criteria" with no criterion (Meteor Staff) ends the tick
/// after its cast, so an ActivationCooldown fires it again every cooldown. Hypothesis.
pub const CAST_SPELL_ABILITY_ENDS_AFTER_CAST: bool = true;

// ---- summons hypotheses ----

/// An ability with a trigger that can fire again and again (ActiveAfterTakingDamage, ActiveAfterNumHits,
/// ActivateAfterNumReceivedHits, ActiveAfterFriendlyHousingSpaceDied), more than one activation, no
/// DeactivateAfterTime and no hit, received-hit or housing end criterion is a one-off effect each time it fires
/// (Duration::Instant): Snake Bracelet's BarbarianKingSpawnOnTakeDamage (54 activations) would otherwise stay active
/// after its first snake and never fire again. With ActiveAfterTakingDamage it fires once for each full amount taken,
/// several times for one big hit (core took_damage). Hypothesis.
pub const REPEATING_TRIGGER_WITHOUT_DURATION_IS_INSTANT: bool = true;

// SPAWN_RINGS_ON_MAP_AXES (descriptive: the code follows it, with no switch to flip).
// Units put down evenly on a ring (a trap's, a defending unit's or a dying unit's SecondaryTroop, a hero's or a pet's
// summons without a SummonPattern) start on the map's +x axis and go round toward +y, and the scatter_offset spiral is
// laid out from the same axes. On a turned or mirrored base these points move relative to the base (the set of them
// too, unless their number is a multiple of four), and a mirror also reverses the order a ring or a SemiCircle
// pattern goes round in, so choices later left to unit order go another way. The export says nothing of where on a
// ring a unit goes, and the client scatters RandomizeSecSpawnDist units at random, so the layout is left as it is; it
// is where most turned battles still first depart (examples/symdiff --first). Hypothesis.

/// How far from the summoner, in hundredths of a tile, an ability's SpawnPattern puts its units: InFront one unit at
/// this distance ahead; SemiCircleInFront and SemiCircleBehind spread them evenly over a half circle of this radius
/// ahead of or behind it. Without a pattern they appear on the summoner. Ahead is toward the summoner's target
/// (building, else the defending unit it fights, else the map centre). Hypothesis.
pub const SPAWN_PATTERN_DISTANCE: i64 = 100;

/// An ability's SpawnedTroop comes in waves of SpawnnedTroopsPerHit (all of TroopCount when that is empty) every
/// SpawnDelayBetweenHitsMS, the first when the ability starts, each where the summoner stands at that tick. Waves go on
/// after the summoner dies (where it fell) or the ability ends: in the tables the waves always fit in
/// DeactivateAfterTime. Hypothesis.
pub const SPAWN_WAVES_OUTLIVE_SUMMONER: bool = true;

/// CopySpawnnedTroopLevelFromAvatar: a unit that is the summoner's own kind (Magic Mirror's Archer Queen) comes as the
/// summoner itself, at its level and with a hero's equipment stats (which a given HealthOverride, DPS or AttackSpeed
/// replaces); any other unit at the highest level the export allows (rules::AVATAR_TROOP_LEVEL_IS_MAX). Hypothesis.
pub const COPY_LEVEL_OF_OWN_KIND_FROM_SUMMONER: bool = true;

/// A spawned unit's given ability (GiveAbilityToSpawnedTroop) with HealthOverride, DPS or AttackSpeed brings the unit
/// onto the field with those stats in its spec (it starts at the overridden health), and with
/// DisableDefaultEquipment it has none of its own SpecialAbilities (a hero clone without the hero's ability). A given
/// ability with SelfDestruct and a DeactivateAfterTime ends the unit's life then (UnitKind::Summon expires).
/// Hypothesis.
pub const SPAWNED_UNIT_TAKES_GIVEN_OVERRIDES: bool = true;

/// SpawnnedTroopsPerDamage: one unit for each that many hit points the summoner has lost from its maximum (up to
/// TroopCount), checked every tick; SpawnRemainingTroopsOnDeath brings the rest where it dies. Hypothesis.
pub const SPAWNS_PER_DAMAGE_FROM_LOST_HEALTH: bool = true;

/// Ticks after a summoning spell's pulse at which the `k`-th (1-based) of the `rest` units that follow the first group
/// (SpawnFirstGroupSize, at once) comes: evenly over SpawnDuration, the last one at its end. UnitsToSpawn counts every
/// unit, the first group included (TroopCatapultSummonTroopNew lists 1 Giant with a first group of 2). Hypothesis.
pub fn spell_summon_delay(k: i64, rest: i64, duration: i64) -> i64 {
    if rest <= 0 {
        0
    } else {
        duration * k / rest
    }
}

/// Where the `k`-th of `n` units a spell (RandomRadius, unless RandomRadiusAffectsOnlyGfx) or a death
/// (SecondarySpawnDist with RandomizeSecSpawnDist) scatters within `radius` position units lands: a fixed sunflower
/// spiral instead of the client's random points, so no random draw is used. Returns the offset. Hypothesis.
pub fn scatter_offset(k: usize, n: usize, radius: i64) -> (i64, i64) {
    if radius <= 0 || n == 0 {
        return (0, 0);
    }
    let r = radius as f64 * ((k as f64 + 0.5) / n as f64).sqrt();
    let a = k as f64 * 2.399_963_229_728_653;
    ((r * a.cos()).round() as i64, (r * a.sin()).round() as i64)
}

/// A unit with SpawnIdle does nothing at all for that many ms after it comes: summoned units (summons track:
/// skeletons, snakes) and siege machines from the tick they land (siege track: the drill digging in, a launcher or a
/// barracks setting up; a moving machine's attack clock starts after it) and pets from the tick they come onto the
/// field (pets track: 100 ms for most, 576 the Phoenix, 768 Diggy). Hypothesis.
pub const SPAWN_IDLE_HOLDS: bool = true;

/// A unit with LoseHpPerTick loses that many hit points every LoseHpInterval ms, as damage it does to itself
/// (Source::Own), the first loss one interval after it comes: summoned units (summons track: the Totem) and siege
/// machines from the tick they land (siege track: Flame Flinger, Log Launcher, Troop Launcher). Every row with
/// LoseHpPerTick has an interval; without one a siege machine would lose it every tick and a summon nothing.
/// Hypothesis.
pub const LOSE_HP_OVER_TIME: bool = true;

/// A unit with TargetableByGroundAndAir (the Totem) can be targeted by defenses that hit air only as well as by those
/// that hit ground only. Hypothesis.
pub const BOTH_LAYERS_TARGETABLE: bool = true;

/// A summoned unit whose row names a PreferedTargetBuilding (GW Equipment Lavaloon: Air Defense) goes for the nearest
/// standing building of that name while any is left, and does not turn to fight defending units meanwhile.
/// Hypothesis.
pub const PREFERRED_BUILDING_BY_NAME: bool = true;

/// A summoned unit with no DPS that belongs to a hero (the Phoenix's egg: spawned by the Phoenix, whose master the
/// summons inherit) follows that hero like a pet (rules::pet_follow_reach) and stands once the hero is down; it never
/// chooses buildings it cannot damage, which would only send it walking (and rebuild routes) like an attacker.
/// Hypothesis.
pub const ZERO_DPS_SUMMON_ESCORTS_ITS_HERO: bool = true;

/// An attacking unit with a SecondaryTroop (trained, Clan Castle or summoned) leaves SecondaryTroopCnt of them where it
/// dies (Lavaloon and Lava Hound pups, Golemites, a Druid's Bear, a shielded skeleton's unshielded one), on a ring of
/// radius SecondarySpawnDist, or scattered within it when RandomizeSecSpawnDist, at the highest level resolved, as
/// summons owned by the fallen unit. A summoned unit whose time runs out (a Clone copy) and a recalled unit leave
/// nothing. Hypothesis.
pub const SECONDARY_TROOPS_ON_DEATH: bool = true;

/// Clone copies the attacking units inside its radius, nearest the centre first, while DuplicateHousing allows (a unit
/// that does not fit is skipped for smaller ones), each unit once per cast. Every cast has its own DuplicateHousing,
/// also when two are cast at one spot on one tick. A copy is a fresh unit at full health that lasts
/// DuplicateLifetime. Heroes, pets, siege machines and summoned units (copies, Totems) are not copied. Hypothesis.
pub const CLONE_NEAREST_FIRST: bool = true;

/// Recall (the spell, and an ability's RecallHousing) takes back the attacking units inside its radius, nearest the
/// centre first, while the housing allows (a unit that does not fit is skipped for smaller ones). Siege machines,
/// summoned units and the recalling unit itself stay; heroes and pets go as rules::RECALL_TAKES_HEROES_AND_PETS says,
/// active abilities as rules::RECALL_KEEPS_UNPAUSED_ABILITIES says. A recalled unit keeps its hit points (plus
/// RecallHealPercent of its maximum) for when deploy_recalled puts it down again; its statuses and ability states are
/// dropped, except how many units a SpawnnedTroopsPerDamage ability has brought (a recalled Yeti does not bring its
/// Yetimites again for health it had already lost). Hypothesis.
pub const RECALL_NEAREST_FIRST: bool = true;

/// RecallSpeedBoost is in the same units as a spell's SpeedBoost (Cosmic Portal 56 = Haste's 56), so it goes into
/// Status::speed_pct and is scaled by rules::spell_speed_boost like a Haste; it is given to a recalled unit for
/// RecallSpeedBoostTimeMS once it is put down again. Hypothesis.
pub const RECALL_SPEED_BOOST_IS_SPELL_PERCENT: bool = true;

/// Revive brings back the fallen hero nearest its target point within TargetingRadius, one per cast, when its
/// TargetedProjectile lands (FixedTravelTime, else distance over Speed), with ResurrectHitpointPercentage of its
/// maximum health (capped by REVIVE_MAX_HITPOINTS when that global is above 0). The hero keeps its used ability
/// button, and its pet, if alive, follows it again. Hypothesis.
pub const REVIVE_NEAREST_FALLEN_HERO: bool = true;

/// An attacking unit with a negative DPS (trained, Clan Castle and Healer Puppet Healers, the Druid) keeps within
/// AttackRange of its summoner while that is a living unit it can heal (its row's GroundTargets and AirTargets), else of
/// the unit it can heal that HEALER_PICKS_HIGHEST_WEIGHT chooses (moving straight to it, flyer or not), and each attack
/// (AttackSpeed) heals the units it can heal within DamageRadius of that unit, and those its projectile bounces to, by
/// -DPS over the interval, heroes by HeroDamageMultiplier percent of it. It never attacks buildings or defending
/// units. A pet's own track may take its turn first (the Unicorn); siege machines (a Troop Launcher) are not healers.
/// Hypothesis.
pub const HEALERS_HEAL_GROUND_UNITS: bool = true;

/// A healer never heals another attacking unit with negative DPS (a Druid, a ground Healer copy): with this false
/// a group of Druids heals itself out of reach of a base's damage and fights on to the time limit. The client's air
/// Healers cannot heal one another (they heal ground units only), and the Druid's own heal (ProjectileBounces) is not
/// modelled, so false is the reading that keeps both alike; true lets healers heal each other. Hypothesis.
pub const HEALERS_HEAL_HEALERS: bool = false;

/// The battle ends once the only attacking units left are healers (negative DPS: Healers, the Healer Puppet's, a
/// Unicorn; not a siege machine such as the Troop Launcher, whose negative DPS is a placeholder), since they cannot
/// destroy anything; it does not run on to the time limit. A healer that leaves units behind (the Druid's Bear,
/// SecondaryTroop) or has death damage is not counted as harmless (TroopSpec::harmless). Hypothesis.
pub const HEALERS_ALONE_END_THE_BATTLE: bool = true;

/// A spell's ChainSpell (Totem Spell's TotemSummon) is cast at the same point on every pulse, and takes effect from
/// the next tick. Hypothesis.
pub const CHAIN_SPELL_EVERY_PULSE: bool = true;

// ---- heroes_pets hypotheses ----

/// A hero whose row has a CoolDownOverride (Dragon Duke 700 of 1200 ms, Grand Warden 1050 of 1800 ms) and no
/// NewTargetAttackDelay hits a new target AttackSpeed - CoolDownOverride ms after reaching it, the rest of the cycle
/// being its cooldown (as rules::windup reads it for defenses); NewTargetAttackDelay, when set, is that first-hit delay
/// itself. Returns ms. Hypothesis.
pub fn hero_first_hit_ms(attack_ms: i64, cooldown_override_ms: i64, new_target_ms: i64) -> i64 {
    if new_target_ms > 0 {
        new_target_ms
    } else {
        (attack_ms - cooldown_override_ms).max(0)
    }
}

// HERO_ALERT_RADIUS_IS_DEFENSIVE (descriptive: the code follows it, with no switch to flip).
// A hero row's AlertRadius, PatrolRadius, MaxSearchRadiusForDefender, WakeUpSpace and WakeUpSpeed act only while the
// hero defends; an attacking hero fights defending units within CHAR_VS_CHAR_RADIUS_FOR_ATTACKER (ForceRetaliation)
// and nothing else. On defense the battle reads MaxSearchRadiusForDefender (the hero chases attacking units that close
// to its banner) and WakeUpSpace and WakeUpSpeed (DEFENDER_WAKE_UP_SPACE_HOLDS, review_fixes section). AlertRadius
// (1200 to 1300) is wider than MaxSearchRadiusForDefender (1000) at every level, so an alert there changes nothing the
// battle models; PatrolRadius is not simulated (the hero waits at its banner) and a battle warns so. Hypothesis.

/// A hero row's own AuraSpell (the Grand Warden's GrandWardenRangeRing: Damage 0, no boost) only draws the range
/// ring of the equipment auras, so it is not cast. Descriptive. Hypothesis.
pub const HERO_ROW_AURA_IS_VISUAL: bool = true;

/// A unit with FightWithGroups (the Grand Warden) follows a "group": an attacking unit whose own FriendlyGroupWeight
/// plus that of every other attacking unit within TargetGroupsRadius (hundredths of a tile) reaches
/// TargetGroupsMinWeight. Air and ground units count alike, whatever the Warden's mode. Hypothesis.
pub const WARDEN_FOLLOWS_ANY_LAYER: bool = true;

/// The Warden picks the nearest group unit within TargetGroupsRange (hundredths of a tile) of him; with none in range
/// he heads for the nearest group anywhere. Ties go to the lower troop index. His own pets and summons, which follow
/// him, add their weight to a group but are never the unit he follows. Hypothesis.
pub const WARDEN_SEEKS_GROUPS_BEYOND_RANGE: bool = true;

/// The Warden keeps the unit he follows while it lives and chooses again this often (ms) and when it dies; having
/// found no group, he also looks again only this often. Hypothesis.
pub const WARDEN_REGROUP_MS: i64 = 1000;

/// How close (position units) the Warden walks or flies to the unit he follows before he stops: half the
/// TargetGroupsRadius, `group_radius` being that radius in position units. Hypothesis.
pub fn warden_follow_reach(group_radius: i64) -> i64 {
    group_radius / 2
}

/// The global WARDEN_WAITS_FOR_GROUP_RETARGETING when the export lacks it. True: next to his group, the Warden only
/// attacks a building already in his reach (the group's target first) and otherwise waits for the group; false: he
/// walks to the group's target himself. Hypothesis.
pub const DEFAULT_WARDEN_WAITS_FOR_GROUP_RETARGETING: bool = true;

/// A pet with a living master only attacks buildings whose solid base lies within LeashLength (hundredths of a tile)
/// plus its own reach of the master; `leash` is LeashLength in position units (a negative one shortens the reach),
/// `reach` the pet's reach. Returns position units. Hypothesis.
pub fn pet_leash_reach(leash: i64, reach: i64) -> i64 {
    (leash + reach).max(0)
}

/// True: a negative LeashLength (the Crow, -100) means no leash, the pet picking targets like a troop (its preferred
/// class first) wherever its master is. False: it is a leash like any other, shortening the reach (pet_leash_reach),
/// so the Crow takes resource buildings first within 8 - 1 = 7 tiles of its hero and otherwise follows it. Supercell's
/// February 2026 notes have the Crow (Greedy Raven) prioritizing "resource buildings near its Hero" (2026-02-23,
/// https://supercell.com/en/games/clashofclans/blog/release-notes/the-february-update-has-escaped, checked 2026-12-12;
/// placeholder_pets track). Hypothesis.
pub const PET_NEGATIVE_LEASH_IS_FREE: bool = false;

/// With nothing to attack within its leash, a pet moves back to within this many hundredths of a tile of its master,
/// or its LeashLength when that is longer. Hypothesis.
pub const PET_FOLLOW_HUNDREDTHS: i64 = 100;

/// A pet follows its master within `leash` (LeashLength, position units), at least PET_FOLLOW_HUNDREDTHS. Returns
/// position units. Hypothesis.
pub fn pet_follow_reach(leash: i64) -> i64 {
    leash.max(hundredths(PET_FOLLOW_HUNDREDTHS))
}

/// PreferMasterTarget: the pet attacks its master's building target (and joins the master's fight with a defending
/// unit), whatever the leash, before anything else. Hypothesis.
pub const PET_PREFERS_MASTER_TARGET_AND_FOE: bool = true;

/// PreferHeroes: a pet that fights defending units turns to the nearest defending hero within
/// CHAR_VS_CHAR_RADIUS_FOR_ATTACKER before any other defending unit. Hypothesis.
pub const PET_PREFER_HEROES_IN_RETALIATION_RADIUS: bool = true;

/// A pet whose DamageMultiplierTarget names a building class (the Mighty Yak: Wall) attacks the building of that class
/// blocking its master's route (Troop::wall) before anything else. Hypothesis.
pub const PET_BREAKS_MASTERS_WALL: bool = true;

/// A pet's (and a pet summon's) own FrostOnHitPercent/FrostOnHitTime (Frosty, Icemite) and StunOnHitTime become a
/// permanent Status::on_hit entry when it comes onto the field; the hits track applies them. Its ChainAttack* (Electro
/// Owl) and DamageMultiplierPercent against DamageMultiplierTarget (Mighty Yak: 2000 = 20x against walls) stay on the
/// row: the hits track reads those for every extended unit, so an on_hit entry would apply them twice. Hypothesis.
pub const PET_ROW_ON_HIT: bool = true;

// PET_HEALS_AT_ONCE (descriptive: the code follows it, with no switch to flip).
// A pet with negative DPS (the Unicorn) heals its master by |DPS| x AttackSpeed per attack, at once (its projectile's
// travel is ignored), times the row's HeroDamageMultiplier percent when the patient is a hero (100 when empty). Its
// master dead, it heals the nearest wounded attacking unit. A heal is not an attack: no on-hit or ability hit
// counting. Hypothesis.

/// A pet's row summons (SummonTroop, SummonTroopCount, SummonLevel): the first SummonDelay ms after it comes (0 when
/// empty; SummonTime is taken as animation), then every SummonCooldown ms; no more than SummonLimit of them alive at
/// once; placed SecondarySpawnDist hundredths of a tile from the pet, evenly round it. Hypothesis.
pub const PET_ROW_SUMMONS_ON_COOLDOWN: bool = true;

/// A pet ability that starts from deploy and has an ActivationCooldown (Spirit Fox's PhaseFennecInvis, 4 s every 10 s)
/// starts again once the cooldown from its last start is over, while it has charges. Hypothesis.
pub const PET_COOLDOWN_ABILITY_REPEATS: bool = true;

/// An ability a pet gives its master (GiveAbilityToMaster: Angry Jelly's Defense preference, Spirit Fox's
/// invisibility) ends no later than the pet's ability that gave it, which also ends when the pet dies. Hypothesis.
pub const PET_GIVEN_ABILITY_ENDS_WITH_GIVER: bool = true;

/// A pet ability with DeactivateAfterPlayerInput (Sneezy's transform) ends when its master's ability button is
/// pressed. Hypothesis.
pub const PET_INPUT_ENDS_WITH_MASTERS_PRESS: bool = true;

/// An underground attacker (IsUnderground: the pet Diggy, the Battle Drill) is untargetable while it travels to a
/// target and surfaces once that target is in reach, which starts its ActiveOnBecomingTargetable abilities (the stun
/// on surfacing); it burrows again when it heads for a new target. It comes down burrowed (the drill from the tick it
/// lands, attacking after its first-hit delay once up). The drill surfaces once per dig: knocked back while up, it
/// stays up and does not surface (or stun) again. Pets track and siege track. Hypothesis.
pub const UNDERGROUND_SURFACES_IN_REACH: bool = true;

/// While an ability with AttachToMaster is active (Angry Jelly), the pet rides on its master: it stands where the
/// master stands and attacks what is in its own reach from there. Hypothesis.
pub const PET_ATTACHED_RIDES_MASTER: bool = true;

/// HeroDeathAbilityType SwitchHero (Diggy): when its master falls, the pet follows the nearest living hero of the army
/// (lower troop index on a tie); with none it fights on as a troop. Hypothesis.
pub const PET_SWITCHES_TO_NEAREST_HERO: bool = true;

/// HeroDeathAbilityType BoostSelf (Mighty Yak's TroopRage, Sneezy's VisualRage): the HeroDeathAbilitySpell at
/// HeroDeathAbilityLevel is cast on the pet where it stands, with the spell's own radius (0 for these: the pet
/// alone). Hypothesis.
pub const PET_BOOST_SELF_CASTS_AT_PET: bool = true;

/// HeroDeathAbilityType ResurrectHero (the Phoenix Egg, which the Phoenix spawns and which takes the Phoenix's master
/// by SummonsInheritMaster): when the master falls, the egg sends its AltProjectile (FixedTravelTime, else Speed) to
/// where the hero fell; on landing the hero comes back there at full health as a new unit with its loadout's abilities
/// (starts already used stay used, so a MaxActivations 1 ability fired by the button, or by its death, does not
/// start again), takes over its pets, and gets the HeroDeathAbilitySpell (TroopImmortality) cast
/// on it. The egg is spent. Hypothesis.
pub const PET_RESURRECTS_AT_FULL_HEALTH: bool = true;

// ---- siege_cc hypotheses ----

/// Siege machines only attack buildings: they never turn to fight defending units, whatever ForceRetaliation or a
/// missing preferred class would make an ordinary troop do (the Battle Blimp has no PreferedTargetBuildingClass).
/// Hypothesis.
pub const SIEGES_IGNORE_DEFENDERS: bool = true;

/// A siege machine with a PreferredMovementTarget (a building class: Town Hall) heads for the nearest building of that
/// class instead of its PreferedTargetBuildingClass, which (with PreferredTargetNoTargeting) then only picks out what
/// PreferedTargetDamageMod multiplies; with none of that class standing it takes the nearest building, as any troop
/// whose favourite class is gone. Hypothesis.
pub const SIEGE_MOVEMENT_TARGET_OVERRIDES_PREFERRED: bool = true;

/// Reaching the movement target means coming within attack reach of the building of that class it headed for. It then
/// lets its cargo out and, when the global SIEGE_MACHINE_SELF_DESTRUCT_ON_REACHING_TARGET holds (this default when the
/// export lacks it), destroys itself at once, before attacking; otherwise it fights on. Hypothesis.
pub const DEFAULT_SIEGE_SELF_DESTRUCT_ON_REACHING_TARGET: bool = true;

/// The plan's open_siege fires the machine's SelfDestruct ability (ActiveAfterPlayerInput): the cargo comes out, then
/// the machine is destroyed. Hypothesis.
pub const OPEN_SIEGE_SELF_DESTRUCTS: bool = true;

/// A siege machine that destroys itself (open_siege, or reaching its target) sets off its death blast (DieDamage:
/// Battle Blimp, Stone Slammer) as if shot down. Hypothesis.
pub const SIEGE_SELF_DESTRUCT_BLASTS: bool = true;

/// A siege machine that has made AttackCount attacks (Battle Blimp bombs, launcher barrels) is spent and goes without
/// a death blast (a Wall Breaker blasts: SPENT_WALL_BREAKER_BLASTS); cargo still aboard comes out where it was.
/// Hypothesis.
pub const SIEGE_SPENT_AFTER_ATTACK_COUNT: bool = true;

/// A siege machine without NewTargetAttackDelay but with a CoolDownOverride first attacks rules::windup(AttackSpeed,
/// CoolDownOverride) after it comes within reach (the defenses' reading of CoolDownOverride); otherwise it waits its
/// spec's first-hit delay like any troop. Either way it never attacks sooner than one interval after its last attack.
/// Ticks. Hypothesis.
pub const SIEGE_COOLDOWN_OVERRIDE_IS_WINDUP: bool = true;

/// A frozen siege machine's clock stops: the ticks it spends frozen do not count toward its SpawnIdle, its hit point
/// loss (LoseHpPerTick, BunkerDegenerationTime) or its bunker's troop spawns, which all resume where they stopped when
/// it thaws. Hypothesis.
pub const SIEGE_CLOCK_PAUSES_WHILE_FROZEN: bool = true;

/// BunkerDegenerationTime: a bunker machine (Siege Barracks) loses its full hit points evenly over that many ms from
/// the tick it lands, so it falls exactly then unless something else brings it down first. Hundredths per tick, the
/// remainder spread so the sum is exact. Hypothesis.
pub fn bunker_wear(max_hp: i64, span_ticks: i64, since: i64) -> i64 {
    if span_ticks <= 0 || since <= 0 || since > span_ticks {
        return 0;
    }
    max_hp * since / span_ticks - max_hp * (since - 1) / span_ticks
}

/// Any attacking unit with BunkerTroops is a bunker, not only siege machines: the Furnace (a Dark Barracks troop, also
/// a Clan Castle troop) wears down over its BunkerDegenerationTime and puts its Firemites down as bunker_wear and
/// BUNKER_TROOPS_LOST_ON_DEATH say, and does not walk or attack (its DPS of 4 and AttackRange of 1 read as
/// placeholders, as the launchers' are). Hypothesis.
pub const BUNKERS_ARE_ANY_UNIT: bool = true;

/// A bunker machine puts its BunkerTroops down one every AttackSpeed ms once SpawnIdle is over, BunkerTroopCount1 of
/// the first, then BunkerTroopCount2 of the second..., at its own position, as ordinary troops at the highest level the
/// export allows (the table gives no level). Units not yet out when it falls are lost. Hypothesis.
pub const BUNKER_TROOPS_LOST_ON_DEATH: bool = true;

/// CanAttackWhileMoving without a penetrating projectile (Battle Blimp): it keeps flying to its movement target and,
/// every AttackSpeed (the first one its first-hit delay after it lands), bombs the nearest standing non-wall building
/// within its AttackRange, its DamageRadius splash centred on that building, at once (troop attacks have no travel time
/// in this model). Nothing in range, no bomb, and the clock waits. Hypothesis.
pub const BLIMP_BOMBS_NEAREST_IN_RANGE: bool = true;

/// Damage2 with Damage2FalloffStart/End/Min (Stone Slammer): every building whose solid base lies within Damage2Radius
/// of the impact takes Damage2 hit points on top of the hit itself, the full amount out to FalloffStart, falling
/// linearly to Damage2Min at FalloffEnd (radii in position units, damage in hundredths). Hypothesis.
pub fn falloff_damage(full: i64, min: i64, start: i64, end: i64, radius: i64, d: i64) -> i64 {
    if d > radius {
        0
    } else if d <= start || end <= start {
        full
    } else if d >= end {
        min
    } else {
        full - (full - min) * (d - start) / (end - start)
    }
}

/// A siege machine whose Projectile casts a HitSpell (Flame Flinger) throws real projectiles: each flies at the
/// projectile's Speed to the target building's centre (TargetPosRandomRadius ignored: no random draw), deals the
/// machine's splash where it lands, then casts the HitSpell there. With BurstCount, the shots are BurstDelay ms apart
/// and split DPS x AttackSpeed evenly, and AttackSpeed is the reload after the last (BURST_RELOAD_AFTER_LAST_SHOT).
/// Other siege attacks land at once, as troop attacks do. Hypothesis.
pub const SIEGE_SHELLS_FLY: bool = true;

/// Launcher barrels (a Projectile with HasBunkerTroops: Troop Launcher, Air Troop Launcher) land FixedTravelTime ms
/// after firing (else at the projectile's Speed) at the target building's centre, deal no damage (the launchers' DPS of
/// 4 and -1 read as placeholders), and cast their HitSpell there. Hypothesis.
pub const LAUNCHER_BARRELS_DEAL_NO_DAMAGE: bool = true;

/// Clan Castle troops ride a launcher's barrels: each barrel takes ceil(aboard / barrels left) of those still aboard,
/// in name order, the launcher firing AttackCount barrels (all aboard ride the first when AttackCount is 0); they come
/// down where the barrel lands, when it lands. Hypothesis.
pub fn barrel_passengers(aboard: usize, barrels_left: i64) -> usize {
    if barrels_left <= 1 {
        aboard
    } else {
        aboard.div_ceil(barrels_left as usize)
    }
}

/// TargetAlwaysValidDuringAttack (Air Troop Launcher): once a machine is in reach of a target its attack is committed;
/// if the target falls before the attack goes, it fires at the place the target stood instead of taking a new target
/// and starting its windup again. Measured on 18.600.7 friendly battles (8 launches): the first barrel lands about 220
/// ticks after the launcher is dropped and the rest about every AttackSpeed (500 ticks). In battle fc11 the game's
/// barrels brought their Minions at battle ticks 382, 888 and 1382; cocsim's at 383, 883 and 1383 with this rule, and
/// at 1130, 1873 and 2373 without it (its first targets fell to Lightning and other troops during the windup). The
/// alternative (false) retargets.
pub const TARGET_ALWAYS_VALID_COMMITS_ATTACK: bool = true;

/// A stationary siege machine (Speed 0: Troop Launcher) takes the nearest standing building by straight-line distance
/// to its solid base (no route to compare). Hypothesis.
pub const STATIONARY_SIEGE_TAKES_NEAREST: bool = true;

/// A stationary siege machine's attack clock starts once, when it first takes a target, and runs on through target
/// changes and pushes: it does not wait its first-hit delay again for each new target, as a moving one does. Hypothesis.
pub const STATIONARY_SIEGE_KEEPS_ITS_CLOCK: bool = true;

/// Log Launcher logs (CanAttackWhileMoving with PenetratingProjectile): one every AttackSpeed, rolled from the machine
/// toward the centre of what it is heading for (a wall in its way, else its target) for AttackRange +
/// PenetratingExtraRange at the projectile's Speed. Each building whose solid base comes within PenetratingRadius of
/// the line takes one hit (PreferedTargetDamageMod against its preferred class, walls) when the log reaches the point
/// nearest the building's centre; the log stops counting after MaxHitBuildings buildings, walls not counted. Which
/// buildings it hits is settled at launch. Hypothesis.
pub const LOGS_SKIP_WALLS_IN_HIT_COUNT: bool = true;

/// A siege machine with a WallMovementCost column (Wall Wrecker and Log Launcher: 16, against WALL_COST_BASE 1000)
/// routes as if walls cost nothing and breaks every wall on that route in turn. Hypothesis.
pub const SIEGE_WALL_MOVEMENT_COST_IS_FREE: bool = true;

// CC_TROOPS_AT_MAX_LEVEL (descriptive: the code follows it, with no switch to flip).
// Clan Castle troops (deploy_cc, a siege machine's cargo) are at the highest level the export allows for the Town
// Hall; the export has no Clan Castle troop level cap. Descriptive: the core resolves them at that level. Hypothesis.

// SIEGE_CARGO_AT_MACHINE (descriptive: the code follows it, with no switch to flip).
// A siege machine's cargo comes down where the machine is when it opens (destroyed, reaching its target, or
// open_siege), all at once (CC_DEPLOY_GAP_MS). Descriptive: the core's release_cargo does this. Hypothesis.

// ---- planner hypotheses ----

/// Damage, in hundredths of a hit point, one attack spell deals to a building of `hp` hundredths when it lands on the
/// building's centre, as the planner reckons it to size its meta-template spell packages (how many Lightnings, or
/// Lightnings after an Earthquake, take down an Air Defense): a strike's per-pulse Damage over its pulses, or
/// BuildingDamagePermil thousandths of the building's hit points per pulse. Each package puts at most one
/// Earthquake on an Air Defense, so the weakening of repeated quakes (quake_divisor) is left out, and nothing scales
/// a spell's damage against defenses. Hypothesis.
pub fn planned_spell_damage(spell: &crate::spec::SpellSpec, hp: i64) -> i64 {
    if spell.building_permil > 0 {
        hp * spell.building_permil * spell.hits / 1000
    } else {
        spell.damage.max(0) * spell.hits
    }
}

// ---- env hypotheses ----

/// The red zone follows the buildings standing now: a destroyed building (walls included) stops blocking deployment
/// around it, and a hidden building blocks once revealed. The RL environment's deploy points (env::Env) are
/// recomputed from this zone after every decision; plan::DeployZone keeps the scouted zone. Hypothesis.
pub const RED_ZONE_FOLLOWS_STANDING_BUILDINGS: bool = true;
/// Spells still held do not keep a battle going: once no attacking unit is alive and no unit is left to deploy (a
/// troop, hero, siege machine or Clan Castle troop), the battle ends as soon as what is in flight has landed, spells
/// left or not. env::Env ends its episodes by this rule, checked every tick; a plan's battle ends when its queue is
/// empty and no attacking unit is alive. Hypothesis.
pub const HELD_SPELLS_KEEP_BATTLE_OPEN: bool = false;

// ---- defense_weapons hypotheses ----

/// A defense whose projectile carries a HitSpell (Eagle Artillery, Cake Thrower, the Spell Tower's orbs, the TH17
/// cannon) fires a shell: it lands FixedTravelTime ms after firing (else at the projectile's Speed over the distance),
/// on its target where that is then when the projectile homes (DontTrackTarget false: the Eagle), else where the
/// target stood when it fired (the Cake Thrower, the Spell Tower). The weapon's own damage (DPS x AttackSpeed, or
/// Damage: the Cake Thrower's 375, the Eagle's 50) hits the troops within its DamageRadius where the shell lands, and
/// the HitSpell is cast there; a weapon with the placeholder DPS 1 (Spell Tower) deals nothing itself. A defending
/// unit's projectile HitSpell (the Firemite's FireSpiritBurn_DEF) is read the same way: it is cast where the target
/// stood when the shot left, landing with the shot, on top of the shot's own damage (DPS x AttackSpeed: 80 for a
/// Firemite). With this false only the HitSpell hits, for both. The Cake Thrower's info screen lists both its
/// DamagePerHit and its ProjectileHitSpellExplosionDamage, so both are taken to land. Hypothesis.
pub const SHELL_DAMAGE_WITH_HIT_SPELL: bool = true;

/// A homing shell (the Eagle's 5 s flight) whose target dies on the way lands where the target fell; false loses it,
/// as other homing shots are lost. Hypothesis.
pub const HOMING_SHELL_LANDS_WHERE_TARGET_FELL: bool = true;

/// A shell's knockback (the Eagle's Pushback 50 on troops of at most PushbackHousingLimit 3 housing within its
/// DamageRadius) moves troops after its HitSpell's first pulse on the landing tick, so a troop near the impact takes
/// the spell before it is thrown out of the spell's 0.75-tile radius; false pushes first. Hypothesis.
pub const SHELL_PUSH_AFTER_SPELL_PULSE: bool = true;

// DEFENSE_HIT_SPELL_FIRST_HIT (descriptive: the code follows it, with no switch to flip).
// A defense shell's HitSpell is cast where the shell lands and first pulses as rules::attack_spell_first_hit reads any
// spell: DeployTimeMS then HitTimeMS later (SPELL_DEPLOY_TIME_DELAYS_FIRST_HIT), so the Cake Thrower's own damage
// lands with the cake and its explosion (DeployTimeMS 1999, HitTimeMS 0) about 2 s after; ChargingTimeMS (the
// explosion's 300) is animation. The projectile's DamageDelay (the Eagle ammo's 580) and BallisticHeight are animation
// too. Hypothesis.

// WakeUpSpace (the Eagle Artillery's 200, the Builder's Hut's 1): the building does nothing until that much housing of
// attacking units has come onto the field, then waits its WakeUpSpeed ms before it looks for targets (and then winds
// up as usual, rules::windup). What counts, and how much, is WAKE_UP_SPACE_BY_HOUSING_COST (review_fixes section).

/// TargetGroups (Eagle Artillery): of the troops it may target, it takes the one with the most EnemyGroupWeight (its
/// own plus every troop's on the layers it hits within TargetGroupsRadius of it), nearest first on a tie. False weighs
/// housing space instead. Like every defense it keeps a target while the target stays valid (DEFENSE_KEEPS_TARGET).
/// Hypothesis.
pub const TARGET_GROUPS_BY_ENEMY_GROUP_WEIGHT: bool = true;

// DEFENSE_KEEPS_TARGET (descriptive: the code follows it, with no switch to flip).
// A defense keeps each target while it stays alive, targetable and in range, and only then looks for another (by
// distance, by TargetGroups, or a hero first). Hypothesis.

/// A penetrating projectile whose row has MaxHitObjects 0 (the Town Hall Logger's log, the Super Archer's arrow) hits
/// every troop along its path, as the attack-side logs read MaxHitBuildings 0; false reads 0 as one. Hypothesis.
pub const PIERCE_MAX_HIT_OBJECTS_ZERO_IS_UNLIMITED: bool = true;

/// A weapon with Pushback and no PushbackHousingLimit (the Logger's 150) pushes every troop it hits, whatever its
/// housing, as the Logger's info text says its logs "push and crush all troop types" (TID_LOGGER_GUARDIAN_INFO,
/// texts.csv of 18.600.7); false pushes none. Which troops a log hits is PIERCE_BAND_IS_PENETRATING_RADIUS
/// (review_fixes section). Hypothesis.
pub const PUSHBACK_WITHOUT_LIMIT_PUSHES_ALL: bool = true;

// PUSH_WITHOUT_RADIUS_MOVES_THE_TROOP_HIT (descriptive: the code follows it, with no switch to flip).
// A knockback with no DamageRadius to spread over (the Logger's) moves only the troop hit, straight away from the
// shooter, when the hit lands. Hypothesis.

/// PreferHeroes on a defense (the crafted Headhunter Tower): while an attacking hero is a valid target it shoots a hero
/// (the nearest), dropping a non-hero target for it; false only prefers a hero when it picks a new target. Hypothesis.
pub const PREFER_HEROES_SWITCHES_TARGET: bool = true;

/// HeroDamageMultiplier on what the defense side deals (a weapon's: the Headhunter Tower's 200; a poison-on-hit's
/// spell: Poison's 5; a defensive spell's: Spell Tower Poison's 20; a defending unit's row: the Clan Castle
/// Headhunter's 400) is the percent of that damage an attacking hero takes, as the attack side reads the column against
/// defending heroes; it does not change slows (HERO_MULTIPLIERS_SCALE_DAMAGE_ONLY). A defending unit's multiplier
/// applies to each hero its hit damages, splash and chain hops included, after its damage boosts; the poison its
/// ability puts on a hit (HeadhunterPoison: Poison at level 8 for 3000 ms) deals the spell's PoisonDPS every tick,
/// times the spell's HeroDamageMultiplier on a hero (5), and slows by the spell's SpeedBoost and AttackSpeedBoost, as
/// POISON_ON_HIT_AS_ITS_SPELL reads it. False lets heroes take the plain damage. Hypothesis.
pub const DEFENSE_HERO_DAMAGE_MULTIPLIER: bool = true;

/// AttemptEjectBeforeDamage (Spring Trap): a ground troop in its EjectRadius that it cannot throw (too heavy for
/// EjectHousingLimit, or not fitting in the housing left) takes its Damage instead, less HeroDamageReductionPercent for
/// heroes and PetDamageReductionPercent for pets; false damages only troops above EjectHousingLimit and leaves the
/// rest alone. Hypothesis.
pub const SPRING_DAMAGES_WHAT_IT_CANNOT_EJECT: bool = true;

/// ActivatedCombatAddBuildingClass ("Defense" on every Town Hall and Builder's Hut level): once a building's combat is
/// active it also counts as that class for troops that prefer one (Giants, Hog Riders, Balloons). The model activates
/// combat only by WakeUpSpace (the armed Builder's Hut: awake after 1 housing and 1.6 s). The TH18 Town Hall has no
/// weapon and no activation column (ActivateAfterSeconds, ActivateCombatOnDamageTaken, CombatActivationDelay are
/// empty), so it never becomes a Defense; TH12-17 weapons are not simulated. False ignores the column. Hypothesis.
pub const ACTIVATED_COMBAT_CLASS_ON_WAKE: bool = true;

// BATTLE_BEGIN_IS_TICK_ZERO (descriptive: the code follows it, with no switch to flip).
// ActiveAfterBattleBegin (the Inferno Candle's 78 s to 4 targets, 132 s to 3) counts from tick 0, the end of
// scouting; a defense holding more targets than its new tier allows drops the extra ones. Hypothesis.

// SUPERCHARGES_UNKNOWN (descriptive: the code follows it, with no switch to flip).
// Supercharge levels (a building's MiniLevels rows: DPS, DPSLv2/3, Hitpoints) are not in the layouts, which give only
// defId, position, mode, facing and Clan Castle troops; buildings fight at their plain maximum level and a battle on
// such buildings warns that supercharges are not simulated. Hypothesis.

// ---- defending_units hypotheses ----

/// Units a Clan Castle troop puts down (a Witch's skeletons, a Furnace's firemites, a hound's pups, a Meteor Golem's
/// Meteormite) are Clan Castle troops too: they jump walls when the global ENABLE_DEFENDING_ALLIANCE_TROOP_JUMP is true
/// (it is in 18.600.7), as the castle's own troops do, and take poison and the like as Clan Castle troops. A
/// defending unit's jump is read as IsJumper's: its routes to the units it chases ignore walls, and it breaks none.
/// False: they walk round walls unless their own row has IsJumper. Hypothesis.
pub const DEFENDING_SPAWNS_ARE_ALLIANCE_TROOPS: bool = true;

/// PreferHeroes on a defending unit's row (the Headhunter): while an attacking hero it may take on is on the field,
/// it takes the nearest such hero, however far, before nearer units, and keeps a hero it is on. The client may only
/// prefer heroes within some search radius (CASTLE_DEFENDER_SEARCH_RADIUS 9 tiles); false ignores the column. Hypothesis.
pub const DEFENDER_PREFERS_HEROES: bool = true;

// A defending unit's hits on an attacking hero take its row's HeroDamageMultiplier (DEFENSE_HERO_DAMAGE_MULTIPLIER).

/// A defensive area's DamageBoostPercent, SpeedBoost and AttackSpeedBoost (Spell Tower Rage, the Smasher's
/// SmasherRageArea) boost the defending units inside it as an attacking Rage boosts attacking units: extra damage
/// percent (a hero's share by HERO_RAGE_MULTIPLIER), speed by spell_speed_boost (a hero's SpeedBoost2 or share by
/// HERO_RAGE_SPEED_MULTIPLIER; with an ability's SpeedBoost the larger holds, movement_boost), held BoostTimeMS
/// (spell_hold), besides BuildingDamageBoostPercent on defenses. False: only defenses are boosted. Hypothesis.
pub const DEFENSIVE_RAGE_BOOSTS_DEFENDING_UNITS: bool = true;

// DEFENSIVE_FREEZE (descriptive: the code follows it, with no switch to flip).
// A defensive area's FreezeTimeMS (the Ice Golem's and Ice Hound's IceGolemFreeze_DEF on death, a Freeze Bomb)
// stops the attacking units inside a pulse for freeze_ticks at their distance (FreezeOuterTimeMS at the edge); with a
// FreezePercent it slows them by that percent instead (FREEZE_PERCENT_SLOWS). FrostOnHitPercent for FrostOnHitTime on
// a defending unit's row (Ice Golem, Ice Hound, Ice Hound Pup) slows the attacking unit each hit lands on by that
// percent, moves and attacks (Status::frost; a stronger frost holds), as FROST_ON_HIT_SLOWS slows a defending one; a
// full frost freezes (FULL_FROST_FREEZES). Hypothesis.

// A defending unit's projectile HitSpell (the Firemite's) lands on top of the shot's own damage
// (SHELL_DAMAGE_WITH_HIT_SPELL).

/// A unit with AttackCount and SpawnOnAttack (the Meteor Golem: one meteor) is replaced, when it makes its last
/// attack, by its SecondaryTroop at its position (the Meteormite, the half golem left), which comes with the golem's
/// share of hit points when its row has InheritHealthPercentage; it then leaves nothing where it falls. A spent unit
/// without SpawnOnAttack (a Firemite) leaves the field as if killed. False: SpawnOnAttack is ignored, the spent unit is
/// killed and its SecondaryTroop comes where it falls at full health (SECONDARY_TROOPS_ON_DEATH), as on the attacking
/// side. Defending units only. Hypothesis.
pub const SPAWN_ON_ATTACK_REPLACES: bool = true;

// DEFENDING_ABILITY_TRIGGERS (descriptive: the code follows it, with no switch to flip).
// A defending unit's SpecialAbilities run as an attacking unit's would (DefenderSpec::ability_support lists the
// columns): with no trigger column, or ActiveWhileAlive without a cooldown, from the moment it comes (once); while
// alone (ActiveWhileAloneRadius: no other defending unit in play that close, those it put down not counted, as
// ALONE_COUNTS_ALL_ATTACKERS says for attackers), ending when one comes within DeactivateWhileNotAloneRadius; on death
// (ActiveOnDeath: a SelfSpell cast where it fell); after its home building falls (ActivateAfterHomeBuildingDies: the
// Town Hall for a guardian, the castle for a Clan Castle troop; at once if it is in play, else when it comes). An
// ability behind the player's button (ActiveAfterPlayerInput: every hero's heal) never starts on defense, as no player
// defends (in the real probe battles g2 and g3 the defending King fell at 1022 and the defending Champion at 1314 with
// no heal, and g3's King, Queen and Warden, wearing Rage Vial, Archer Puppet, Invisibility Vial and Eternal Tome, only
// ever lost hit points and brought no Archers); HERO_DEFENCE_AUTO_HEAL is read as heroes healing between battles
// (beside FREE_HERO_HEALTH_CAP and HERO_HEALTH_SPEED_UP_COST_MULTIPLIER), not in one. SpawnIdle holds a defending unit
// put down mid-battle (skeletons, a Skeleton Trap's included) as SPAWN_IDLE_HOLDS says. Hypothesis.

// DEFENDING_HERO_LOADOUT (descriptive: the code follows it, with no switch to flip).
// The client fights a defending hero at the defending player's saved hero level; no table column sets it for defense
// (DefaultItems is the starter equipment a hero is unlocked with) and a goofygoblins layout does not carry it (a
// placement has defId, x, y, mode, facing and troops only). A banner hero is at the level its layout gives
// (Placement::level): the placement's own, the layout's levels map (PLACEMENT_LEVEL_FROM_LAYOUT), the banner's
// game.hero_level, or its hero's entry in layout["defender"]["heroes"] (the real-game runner's reading of the
// defender's record), where an entry without a level is level 1, as a hero the record has no upgrade entry for is: in
// probe g3 (18.600.7, 13 Dec UTC) the record's hero_upgrade had no King or Queen entry (Warden and Champion count 1)
// and memory showed 1445 and 580 hit points, the export's level-1 rows (868 and 2550 for the others, level 2). Without
// any, the hero is at the highest level the export keeps and each battle warns "not simulated: <hero> equipment on
// defense (a layout names no hero level or equipment: top level, none worn)", as for every training layout (none
// carries a hero level, equipment or a defender record).
// The equipment a layout names it wearing adds nothing on defense, and only its row's own SpecialAbilities run
// (DEFENDING_ABILITY_TRIGGERS). Memory showed each defending hero with its row's bare hit points: g3, level-1 pieces
// (King 1 1445 in Earthquake Boots and Rage Vial, Queen 1 580, Warden 2 868, Champion 2 2550, though Earthquake Boots,
// Invisibility Vial, Life Gem, Seeking Shield and Royal Gem carry 209, 80, 170, 40 and 60 HitPoints); g4, pieces at
// 18 and 27 (King 105 12725 with Spiky Ball 27 and Snake Bracelet 27, 3290 and 4050 HitPoints; Queen 105 3456 with
// Healer Puppet 18 and Piercing Arrow 18, 968 and 581; Warden 80 2584 with Healing Tome 18, 685; Champion 55 4298 with
// Electro Boots 27 and Rocket Spear 27, 700 each). Each g3 hit was its row's too (DPS x AttackSpeed: 122.4, 102, 79.2,
// 420, though Rage Vial, Archer Puppet, Life Gem and Royal Gem carry DPS 17, 28, 11 and 35); g4's defending heroes
// never hit. In g2 (equipment not read) the King had level 4's 1556 hit points and hit for 129.6, that row's 108 x
// 1.2 s. The attacking heroes of the same battles carry their pieces' share (King 110 in Barbarian Puppet and Rage
// Vial 18: 13350 + 3366 = 16716 hit points and (713 + 128) x 1.2 = 1009.2 a hit; Champion 55: 4298 + 380 + 570 = 5248
// and (575 + 120) x 1.2 = 834), so the reading includes equipment where the game applies it. The pieces are only
// checked against the export (a warning for an unknown piece, one for another hero or a level the export lacks); a
// layout that names none warns "(a layout names no equipment: none worn)". A pet a layout names on a defending hero is
// not put on the field and is warned of: in g4 all four defending heroes had pets and none appeared among the
// characters memory listed (heroes, guardian and builders all did), but no battle has yet shown the watcher listing a
// pet at all, attacking or defending.

// DEFENDING_CASTLE_CONTENTS (descriptive: the code follows it, with no switch to flip).
// A defending Clan Castle holds the troops its placement names (Placement::castle, or layout["defender"]["clan_castle"]
// as the real-game runner reads the defender's record: name, count, level, kind), each at its given level (the highest
// the export keeps when none is given or the export lacks it, with a warning), else the layout's troops string at the
// highest levels. Entries with count 0 are empty slots (g4's record lists "Rage", count 0). Siege machines stay in the
// castle: g4's held 2 Miners, a Meteor Golem, 3 Archers and 2 Troop Launchers (the record's kind "troop"), and memory
// showed the Archers, Miners and the Defensive Meteor Golem come out, no Troop Launcher. Spells in a defending castle
// (g4: 4 Totem Spells) are not cast, with a warning naming them: the battle has no defending spell caster, and whether
// the game casts them has not been read (spell objects are not yet told apart by owner). Probes g2, g3, b1 and b3 had
// empty castles. A castle whose raw client mode (`game.mode` on its placement) is not 0 is asleep and releases nothing:
// g5, g6, a2, a3, a4 and b2 had mode 1 with troops in the record (g5 1 Archer and 3 Yetis, a3 9 Barbarians, 4 Minions,
// a Bowler, 2 Miners and a Yeti...), and none of them appeared in those battles' unit logs; g4's mode-0 castle released
// its troops. So an asleep castle's contents are dropped (Placement::castle becomes empty) when the layout loads.

// ---- attacking_troops hypotheses ----

/// A troop row (not a siege machine's, not a hero's: rules::hero_first_hit_ms) with a CoolDownOverride and no
/// NewTargetAttackDelay hits a new target AttackSpeed - CoolDownOverride ms after reaching it (rules::windup: Electro
/// Dragon 3500 - 625 ms, Thrower 2500 - 1250 ms, Druid 1000 - 450 ms, Super Dragon 1800 - 1500 ms); without one it
/// waits a full interval (TROOP_FIRST_HIT_AFTER_INTERVAL). Hypothesis.
pub const TROOP_COOLDOWN_OVERRIDE_IS_WINDUP: bool = true;

// ---- Wall Breakers in the real game (ground probes g2 and g3, 13 Dec 2026 UTC) ----
// Null's server, 18.600.7 client: the real timelines (each wall piece's hit-point steps, every unit's track) of probe
// battles g2 (a wall maze) and g3 (a TH18 base), replayed in cocsim on the executed commands at their logged ticks.
// Wall Breakers there are rows with PreferedTargetBuildingClass Wall and a WallMovementCost (the Super Wall Breaker
// too); siege machines that prefer walls keep their own rules (SIEGE_WALL_MOVEMENT_COST_IS_FREE).

/// A Wall Breaker heads for a building it has to break in to and attacks the first wall on its route there: of the
/// standing, visible non-wall buildings it reaches more cheaply by breaking walls (each at its WallMovementCost: 128
/// for the Wall Breaker, 1.28 tiles of walking, rules::STEP_COST) than by walking around them, the TARGET_LIST_SIZE
/// nearest, then the one cheapest to reach. When a wall on the way falls it keeps that building and routes again
/// (REMEMBER_ORIGINAL_TARGET), through the gap if that is cheaper; once nothing stands between them it takes the next
/// such building. Only when there is none does it target walls themselves (the nearest, compared by route cost, as
/// before). Seen in the game: three dropped at (45.4, 5.6) in g2 walked 7 tiles past the Hero Hall and the nearest
/// wall pieces (39, 5-6) to blow (39, 11-13) on the straight line to the Dark Barracks (33, 15) inside the maze, and
/// the third then went through that gap and blew (37, 13-15) on the same line; seven dropped at (-1.6, 24.6) blew
/// (6, 23-25) in front of an Elixir Storage, not the nearer (4, 19) at the mouth of an empty corridor, then
/// (10, 19-21) towards a Builder's Hut and (13, 19-21) towards an Army Camp; in g3, seven dropped behind Giants walked
/// through the Giants' gap at (12, 43) and blew the inner row (16-19, 37) in front of a Bomb Tower, and the rest
/// headed for the far wall towards a Dark Elixir Storage. The client's own WALL_BREAKER_SMART_* globals (CNT_LIMIT 30,
/// RADIUS 2500, RETARGET_LIMIT 2000; USE_ROOMS false) are not read: what they bound is not known. Not explained yet:
/// g3's three at (-1.5, 0.5) walked 3 tiles along the single outer row to blow (2, 0), where this rule (walls at the
/// row's WallMovementCost) takes them through the double column at (0-1, 3); routing them at the globals'
/// WALL_COST_BASE instead sent them to (3, 0), but sent g3's later seven along the inner row (11 pieces the game left
/// standing) and failed two tests in tests/wall_breakers.rs, so it was not taken. g5's three at (45.4, 4.6)
/// walked to the open side of a Laboratory and blew the corner (35, 8) beside it, where this rule sends them to
/// (39, 12) towards an Elixir Storage (a building they could walk to is never a candidate here), and g5's second
/// three died walking along a 14000 hit-point row the rule has them blow. These misses cost g3 about 9 pieces: its
/// replay destroys 46% against the game's 30% (39% with this switch false), though walls in common with the probes
/// rise from 14 to 28 of 45. False: a Wall Breaker targets the nearest wall pieces, as every row with a
/// PreferedTargetBuildingClass targets its class. Hypothesis.
pub const WALL_BREAKER_BREAKS_INTO_BUILDINGS: bool = true;

/// Where its route meets a wall line, a Wall Breaker heading for a building (WALL_BREAKER_BREAKS_INTO_BUILDINGS) hits,
/// of the wall pieces within its reach of the last open cell before the line or of one cell (half a tile) further,
/// the one whose centre is nearest the building's centre, and walks on along the line until that piece is in reach:
/// the piece facing the building, not the first one the half-tile route steps into. Seen in the game, every time: at
/// (40.2, 11.6) the g2 group hit (39, 12) on the Dark Barracks' side, not (39, 11); the third, at (38.2, 13.6), hit
/// (37, 14), not (37, 13); at (9.8, 21.2) and (12.6, 21.2) the second group hit (10, 20) and (13, 20), not (10, 21)
/// and (13, 21); at (1.6, -0.2) the g3 corner group hit (2, 0), not (1, 0) (which piece took the hit shows in the
/// hit-point steps: only the hit's DamageRadius pieces lose 5040 at once). Each stood 0.2 to 0.4 tiles off the piece
/// it hit, one piece along the line from where it met the line; no shift of more than one piece was seen, so the
/// search goes no further. That one-cell bound is read off these probes, not a table column. False: the first wall
/// piece on the route. Hypothesis.
pub const WALL_BREAKER_HITS_WALL_FACING_TARGET: bool = true;

/// A Wall Breaker spent by its hit (AttackCount 1) still sets off its death blast: DieDamage on every building within
/// DieDamageRadius of where it stands (DEATH_BLAST_TAKES_PREFERRED_DAMAGE_MOD), as well as its hit's
/// DPS on those within DamageRadius of the wall's centre. Seen in the game: each hitting Wall Breaker took 5040 off the
/// three pieces around its wall (126 DPS x 40) and 3120 (78 DieDamage x 40) off every piece within 1.5 tiles of
/// itself, the pieces beside the hit's radius included (g2: (39, 10) lost 3120 to each of two Wall Breakers that hit
/// (39, 12)); so one Wall Breaker breaks an 8000 hit-point piece (8160) and two break a 13000 one. The Super Wall
/// Breaker's rows take the same path by the table alone (at its top level DieDamage 413 x 40 = 16520 on walls within
/// 1.6 tiles, besides its hit): no probe has used one, so that part is unmeasured. False: a spent Wall Breaker leaves
/// without a blast. Siege machines keep SIEGE_SPENT_AFTER_ATTACK_COUNT. Hypothesis.
pub const SPENT_WALL_BREAKER_BLASTS: bool = true;

/// A unit's death blast (DieDamage) is multiplied by its PreferedTargetDamageMod on buildings of its
/// PreferedTargetBuildingClass, as its hits are: a Wall Breaker's 78 is 3120 on a wall and stays 78 on other
/// buildings. Seen in the game: a g3 Wall Breaker shot down on its way took 3120 off each of two 5000 hit-point
/// pieces near it; ones that died beside other buildings dealt 78 a building. Only the Wall Breakers' rows (Wall
/// Breaker and Super Wall Breaker, the latter unmeasured) have a PreferedTargetDamageMod above 1 among the rows with
/// DieDamage. False: the blast is the bare DieDamage. Hypothesis.
pub const DEATH_BLAST_TAKES_PREFERRED_DAMAGE_MOD: bool = true;

/// A Wall Breaker waiting within reach to hit a wall that falls before its hit (another one's hit broke it) does
/// nothing more until its hit was due, and only then routes on; a group that bunched up at one wall leaves it one by
/// one and does not hit the next wall all at once. Seen in the game, every time: the Wall Breakers left 22 to 58 ticks
/// after their hit was due (one interval, 62 ticks, after each reached the wall), so those that came later left
/// later; the extra 22-58 ticks are not modelled. False: it routes on at once. Hypothesis.
pub const WALL_BREAKER_WAITS_OUT_ITS_HIT: bool = true;

/// A trained or Clan Castle unit whose row names a PreferedTargetBuilding (Lava Hound, Ice Hound: Air Defense) goes
/// for the nearest standing building of that name while any is left, before its PreferedTargetBuildingClass, and does
/// not turn to fight defending units meanwhile; once none is left it targets and fights as its row says (the summons'
/// reading, PREFERRED_BUILDING_BY_NAME). Hypothesis.
pub const TRAINED_PREFERRED_BUILDING_BY_NAME: bool = true;

/// A troop's damage ramp (IncreasingDamage) counts the ticks since its first hit on what it attacks now, like a
/// defense's (Lv2SwitchTime, Lv3SwitchTime), and starts again at DPS whenever it hits something else (a new building,
/// a wall, a defending unit); the alternative (false) keeps the stage reached across targets. Hypothesis.
pub const TROOP_RAMP_RESETS_ON_NEW_TARGET: bool = true;

/// A troop row's burst (BurstCount shots BurstDelay ms apart: the Super Dragon's 10 x 192 ms in 1800 ms) splits
/// DPS x AttackSpeed evenly over its shots, and the shots fall inside the AttackSpeed cycle, start to start, so the
/// row's DPS holds; later shots land on the first shot's target, or where it stood once it has fallen. The
/// alternative (false) reads AttackSpeed as the reload after the last shot (the defenses' BURST_RELOAD_AFTER_LAST_
/// SHOT), which would cut the Super Dragon's damage almost in half. Hypothesis.
pub const TROOP_BURST_INSIDE_CYCLE: bool = true;

/// A trained or Clan Castle unit's row summons (SummonTroop: Witch, Super Witch, Ruin Witch) come SummonDelay after
/// it is deployed and then every SummonCooldown, whether it is fighting or not, SummonTroopCount at a time up to
/// SummonLimit of its own alive (and SummonLifetimeLimit in all, after which DiesWhenSpawnLimitReached ends it). The
/// summoner stands still for SummonTime while it summons, the units come at the end of it, and the cooldown runs from
/// then; with no room under its limits it skips the summon, with no pause, and looks again a cooldown later. They
/// stand around it at SecondarySpawnDist, or by SummonPattern. The alternative (false) brings them at once
/// with no pause. Hypothesis.
pub const SUMMON_TIME_HOLDS_SUMMONER: bool = true;

/// A summoner whose row has ConsumeDebrisOnSummon (the Ruin Witch) summons only while the rubble of a destroyed
/// building (one per building but walls) is left unused somewhere on the field; each summon uses up the nearest, and
/// its units come by the row's SummonPattern by the summoner. How near the rubble must be, and the summoner walking
/// to it, are not in the tables (a warning says so). This reading applies only with DEBRIS_SUMMONER_WALKS_TO_RUBBLE
/// switched off; with it on (the default) the summoner walks to the rubble as measured there. The alternative (false)
/// summons on the row's clock without rubble. Hypothesis.
pub const DEBRIS_SUMMONS_NEED_RUBBLE: bool = true;

/// A debris summoner (ConsumeDebrisOnSummon: the Ruin Witch) never attacks. Until a building that is not a wall is
/// destroyed, and whenever no unused rubble is left that she can walk to (without crossing a wall), she stands where
/// she is; otherwise she walks to the nearest such rubble (by its footprint), keeping to it until it is used up even
/// when nearer rubble appears, and, within DEBRIS_SUMMON_REACH of its edge, raises one knight from it: she stands
/// DebrisSummonCompletionTime (4000 ms, 250 ticks, for the Ruin Witch), the knight comes on the rubble's footprint in
/// front of her and the rubble is used up, then she stands SummonTime (4000 ms) more before her SummonCooldown runs;
/// the first raise waits SummonDelay from her deployment. Each rubble yields one knight. Rubble another summoner is
/// raising from is not taken: witches that chose it wait by it until it is used up, so a group shares it and raises
/// one knight between them. Measured on 18.600.7 friendly battles (190 knights, 96 witches): the raiser stands a
/// median 258 ticks before her knight and 261 after, 0.1 tiles from the rubble's edge (p90 0.3), the knight 0.6 tiles
/// in front of her and inside the footprint; no witch dealt damage; witches with no rubble stood at their drop point
/// until killed. Without this rule cocsim raised about 3x the game's knights and let the witches attack. Checked with
/// TARGET_ALWAYS_VALID_COMMITS_ATTACK on 16 executed friendly-battle plans (seeds 0-2): mean absolute error of the
/// final destruction % 21.4 without both rules, 7.4 with them; 22.3 and 6.3 on the 4 battles not used to read the
/// mechanism. Overrides DEBRIS_SUMMONS_NEED_RUBBLE's summon-from-anywhere. The alternative (false) is that.
pub const DEBRIS_SUMMONER_WALKS_TO_RUBBLE: bool = true;

/// How near a debris summoner stands to the rubble's edge to raise from it, hundredths of a tile (measured median
/// 0.1, p90 0.3 tiles).
pub const DEBRIS_SUMMON_REACH: i64 = 30;

/// A debris summoner that can reach no unused rubble looks again after this many ticks (a cost bound, 1/4 s).
pub const DEBRIS_LOOK_AGAIN_TICKS: i64 = 16;

/// A healer (global USE_SMARTER_HEALER) chooses the unit it keeps to by HealerWeight: the highest weight among the
/// units it can heal, the nearest of those, a Clone copy's weight cut to CLONE_HEALER_WEIGHT_PERCENT
/// (CLONE_HEALER_WEIGHT_IS_PATIENT_WEIGHT); a row without the column weighs DEFAULT_HEALER_WEIGHT (heroes weigh 15 to
/// 25, a Golem 5, Wall Breakers and Skeletons 0). It keeps to that unit until it falls. The alternative (false) takes
/// the nearest. Hypothesis.
pub const HEALER_PICKS_HIGHEST_WEIGHT: bool = true;

/// HealerWeight of a unit whose row does not set it: above the 0 of Wall Breakers and Skeletons. Hypothesis.
pub const DEFAULT_HEALER_WEIGHT: i64 = 1;

/// A troop row's ProjectileBounces counts every landing of its projectile, the first included: a Bowler's boulder
/// (2) hits its target and then once more, ChainShootingDistance past it along the throw, splashing DamageRadius each
/// time at full damage; a Super Bowler's (3) lands three times; a Druid's heal (3) reaches its patient and two more
/// units, each the nearest not yet healed within the projectile's MaxBounceDistance of the last. The alternative
/// (false) counts the bounces after the first landing (the activation projectiles' reading). Hypothesis.
pub const TROOP_PROJECTILE_BOUNCES_COUNT_IMPACTS: bool = true;

// TROOP_PIERCE_PAST_TARGET (descriptive: the code follows it, with no switch to flip).
// A troop row's PenetratingProjectile (the Super Archer's arrow) hits its target and flies on through it, out to
// PenetratingExtraRange past the target's centre, hitting once every building but walls (PIERCE_SKIPS_WALLS) whose
// solid base, and every defending unit, lies within PenetratingRadius of its line. Hypothesis.

/// A unit whose row has EvolveToCharacter (the Druid) becomes that unit (the Bear, at the Druid's level and full hit
/// points) EvolveTime after it is deployed, if it is still alive; the change is no death, so its SecondaryTroop is not
/// left. Hypothesis.
pub const EVOLVE_AFTER_EVOLVE_TIME: bool = true;

/// A trained or Clan Castle unit with PreferHeroes (the Headhunter) turns to the nearest defending hero within the
/// retaliation radius before any other defending unit or building (the pets' PET_PREFER_HEROES_IN_RETALIATION_RADIUS).
/// Hypothesis.
pub const TROOP_PREFER_HEROES_IN_RETALIATION_RADIUS: bool = true;

/// A trained or Clan Castle unit whose row has FightWithGroups (the Apprentice Warden) follows groups as the Grand
/// Warden does (the WARDEN_* rules, its own TargetGroups* columns). Hypothesis.
pub const TROOP_FIGHTS_WITH_GROUPS: bool = true;

/// Hits of trained, Clan Castle and summoned units whose row has a Projectile fly at its Speed (or take its
/// FixedTravelTime) to the target, as heroes' do (HERO_HITS_TRAVEL): the damage is fixed at launch and lands even if
/// the unit has fallen; a hit on what has already fallen is lost. Units without a Projectile (Barbarian, Dragon,
/// Balloon) and healers' heals stay instant. Hypothesis.
pub const TROOP_HITS_TRAVEL: bool = true;

// ---- spells_heroes_levels hypotheses ----

/// A spell's first pulse comes DeployTimeMS + HitTimeMS after its cast (rules::attack_spell_first_hit, for spells of
/// either side). The rows read as two phases: DeployTimeMS is 800 on every spell a player casts and 0 on the Spell
/// Tower's, the traps' and most abilities' spells, which appear where they act; it is also 800 on the Meteor Staff's
/// meteor and the Electro Dragon's death bolts and 1999 on the Cake Thrower's blast, whose HitTimeMS is 0, so with the
/// deploy time as animation only a falling meteor would land the tick it is called. The rows give each phase its own
/// effect (PreDeployEffect, DeployEffect). ChargingTimeMS is not added: wherever it and HitTimeMS are both set it is
/// the smaller (Rage 300 of 400, ElectroDragonDie 1000 of 1100), a charging effect just before the hit. False takes
/// the deploy time as animation only (the first pulse HitTimeMS after the cast).
/// Open decision, unmeasured as of 2026-12-12: only the rows support this, and it times every spell a player casts.
/// Rage, Freeze, Poison and Earthquake first pulse 75 ticks (1.2 s) after the tap against 25 (0.4 s); Lightning and
/// Recall 56 ticks (0.9 s) against 6 (0.1 s). Before planners tune spell timing to it, time one recorded attack from
/// the tap to the Lightning strike or the Freeze taking hold and write the measurement and its date here; if it comes
/// out near HitTimeMS alone, flip this. Hypothesis.
pub const SPELL_DEPLOY_TIME_DELAYS_FIRST_HIT: bool = true;

// Clone counts every unit, healers too, at its full housing against DuplicateHousing: the global
// CLONE_HEALER_WEIGHT_PERCENT is read as a healer's choice of patient (CLONE_HEALER_WEIGHT_IS_PATIENT_WEIGHT,
// review_fixes section), whose alternative is Clone weighing healers at 40 percent of their housing.

// ACTIVE_SPELLS_PULSE_ON_DEPLOY (descriptive: the code follows it, with no switch to flip).
// With the global APPLY_ACTIVE_SPELLS_FOR_DEPLOYED_TROOPS (true in the export), an attacking unit that comes onto the
// field (a deploy, a hero, Clan Castle troops, a summon, a recalled unit put down again) inside an attacking spell
// that has pulsed and has pulses left, and is not due to pulse this tick, gets one pulse of it at once, on itself
// alone (Rage, Haste, Healing, Jump, Invisibility, auras); a one-pulse spell (Freeze, Ice Block) has none left by then.
// Without the global it waits for the spell's next pulse. Hypothesis.

/// Recall takes heroes (HousingSpace 25) and pets (20) too, as the spell's text says ("troops, Heroes and Pets"), each
/// counted at its housing. A pet whose row has RecallWithMaster (Sneezy, the Phoenix Egg) is never taken on its own:
/// it goes back with its hero, wherever it stands and without using housing, and comes down with it again; any other
/// pet is taken like a troop when it is inside, and a pet left on the field while its hero is held fights on as a
/// troop until the hero is back. A recalled hero is put down again (deploy_recalled, by its name) through its slot,
/// with its hit points and its ability button still used. False leaves heroes and pets on the field. Hypothesis.
pub const RECALL_TAKES_HEROES_AND_PETS: bool = true;

/// An active ability with NotPausedWhileRecalled (IceBlockSpell) keeps its clock while its unit is held by a recall:
/// put down again before that time is up, the unit has it for the rest of it. The unit's other abilities end at the
/// recall; the column's name says the client pauses them instead, which is not modelled (a warning says so for a timed
/// one that ends this way). False ends every ability at the recall. Hypothesis.
pub const RECALL_KEEPS_UNPAUSED_ABILITIES: bool = true;

/// A summoned unit with CanAttackWhileMoving (GW Equipment Lavaloon) flies on to its target and attacks on a clock of
/// its own: the first attack rules::windup(AttackSpeed, CoolDownOverride) after it comes (2500 - 1000 ms), then one
/// every AttackSpeed, each a bomb on the nearest standing non-wall building within its reach (as
/// rules::BLIMP_BOMBS_NEAREST_IN_RANGE: nothing in reach, no bomb, and the clock waits), its DamageRadius splash
/// centred on itself when SelfAsAoeCenter; its Projectile's HitSpell (GWLavaloonSpawnPup, one pup) is cast where the
/// bomb falls, owned by the unit ("When its bombs explode they also spawn Lavaloon Pups"). It never makes the troop
/// attack of its target. False leaves it a troop that bombs only its target. Hypothesis.
pub const MOVING_SUMMON_BOMBS_ON_ITS_CLOCK: bool = true;

// A pet's WallMovementCost (the Mighty Yak's 64) is its own wall cost on its routes to buildings
// (PET_WALL_MOVEMENT_COST_REPLACES_WALL_COST, placeholder_pets section); this track read it as walls costing nothing,
// and its test (a pet with WallMovementCost breaks into a wall line on its straight route) holds under that reading.

// HERO_BANNER_BLOCKS_NOTHING (descriptive: the code follows it, with no switch to flip).
// The client's hero_flags table (not in the export) has one row, EmptyHeroFlag: Width 2, Height 2,
// PassableSubtilesAtEdge 2, IsFadedAndPassableInCombat FALSE. It stays drawn in combat, but two passable half-tile
// subtiles at each edge of a 2-tile square leave no subtile solid (an obstacle's 1 leaves a solid core; a mountain's 0
// leaves all of it), so the banner blocks no route and no deployment, and the battle places nothing for it: only its
// hero, at its centre (rules::HERO_BANNER_TILES). Hypothesis.

// SUPER_TROOP_LEVEL_IS_ITS_OWN (descriptive: the code follows it, with no switch to flip).
// A super troop's level (a deploy's `level`, default its highest) is a row of its own table, not derived from the
// original troop's: the export has no super_licences table, and its MinOriginalLevel is the original level needed to
// unlock the super troop (Barbarian 7 for Super Barbarian), which does not fix a level mapping (Super Barbarian has
// 9 levels, Barbarian 13). A loadout carries no troop levels to map from either.

// PLACEMENT_LEVEL_FROM_LAYOUT (descriptive: the code follows it, with no switch to flip).
// A layout object is built at its placement's level (Placement::level, or the layout's levels map keyed
// "defId@x,y"; null entries are unknown), the export's level rows counted from 1; without one, or with one the export
// does not have (a warning), at the highest level the export keeps for this Town Hall. Hypothesis.

// ---- placeholder_pets hypotheses ----
// Sources, all checked 2026-12-12: the client's own texts (texts.csv of 18.600.7, the abilities' InfoTID and the pets'
// TID_PET_*_INFO), and Supercell's posts: "Meet the Hero Pets" (2021-04-10,
// https://supercell.com/en/games/clashofclans/blog/game-updates/meet-the-hero-pets-1-2), the Electro Dragon's launch
// (2018-06-08, https://supercell.com/en/games/clashofclans/blog/news/the-electro-dragon-is-here-to-wreak-devastation),
// the September 2021 balance changes (2021-09-24,
// https://supercell.com/en/games/clashofclans/blog/news/new-levels-balance-changes-sept21), the Town Hall 15 release
// notes (2022-10-10, https://supercell.com/en/games/clashofclans/blog/release-notes/full-release-notes-2) and the
// February 2026 update (2026-02-23,
// https://supercell.com/en/games/clashofclans/blog/release-notes/the-february-update-has-escaped).

/// The IsPlaceholder pet abilities (each one row: ActiveAfterPlaceCommand for 1 ms, MaxActivations 1, nothing else) only
/// name and describe on the pet's info screen what the pet's own row does, and the battle simulates those columns:
/// ElectrowlPlaceholderAbility "Electro Owl's attack bounces to a nearby target" (ChainAttack*,
/// SINGLE_FILE_CHAIN_DEPTH_COUNTS_FIRST_TARGET); BarkyPlaceholderAbility "L.A.S.S.I can jump over walls to attack
/// targets on the other side" (IsJumper); BulldozerPlaceholderAbility "Mighty Yak deals extra damage to walls"
/// (DamageMultiplierPercent 2000 against Wall, PET_WALL_MOVEMENT_COST_REPLACES_WALL_COST); UniponyPlaceholderAbility
/// "Unicorn follows and heals the Hero it is paired with" (negative DPS, rules::PET_HEALS_AT_ONCE);
/// FrostyPlaceholderAbility "Periodically spawns Frostmites against nearby defenses" (SummonTroop Icemite with
/// SummonCooldown, SummonTroopCount and SummonLimit; the Icemite's PreferedTargetBuildingClass Defense and its
/// FrostOnHit*); CrowAbility "Targets and deals extra damage to resource buildings" (PreferedTargetBuildingClass
/// Resource, PreferedTargetDamageMod 5: "Prioritizes resource buildings near its Hero & deals 5x damage to them" in the
/// February 2026 notes). One troop placeholder is carried the same way: InfernoDragonPlaceholderAbility "Inferno
/// Dragon's attack becomes stronger over time when attacking a single target" is the row's IncreasingDamage ramp (DPS,
/// DPSLv2, DPSLv3, Lv2SwitchTime, Lv3SwitchTime), which attacking troops apply (TROOP_RAMP_RESETS_ON_NEW_TARGET). With
/// this true those seven do nothing themselves and are not warned about; false warns about them as about every other
/// placeholder. The Super Miner's placeholder is not its ramp: its text is "Drops an exploding barrel when defeated"
/// (texts.csv), so it still warns, as do the other troop placeholders. Hypothesis.
pub const PET_PLACEHOLDERS_CARRIED_BY_ROW: bool = true;
/// The placeholder abilities PET_PLACEHOLDERS_CARRIED_BY_ROW covers.
pub const ROW_CARRIED_PLACEHOLDERS: [&str; 7] = [
    "ElectrowlPlaceholderAbility",
    "BarkyPlaceholderAbility",
    "BulldozerPlaceholderAbility",
    "UniponyPlaceholderAbility",
    "FrostyPlaceholderAbility",
    "CrowAbility",
    "InfernoDragonPlaceholderAbility",
];

/// An attacking unit's chain that hops to one object at a time (ChainAttackFactor 1: Electro Owl depth 2, Electro Dragon
/// 5, the Electromite 3, the Dragon Duke's Electro Attack 2..5) hits ChainAttackDepth objects in all, its first target
/// included: Supercell gives the Electro Dragon a lightning "chain-linking up to 5 different targets" (depth 5) and the
/// Electro Owl an attack that "bounces once to a nearby target" (depth 2), and no factor-1 row has depth 1, which would
/// be no chain at all under this reading. A fanning chain (the Super Wizard's depth 1, factor 10) keeps
/// rules::ATTACK_CHAIN_DEPTH_IS_HOPS, under which it hops once. False: every chain counts hops, so the Owl hits three
/// objects an attack and the Electro Dragon six. Hypothesis.
pub const SINGLE_FILE_CHAIN_DEPTH_COUNTS_FIRST_TARGET: bool = true;

/// A pet with LeashLength 0 and no PreferedTargetBuildingClass (the Electro Owl; the Unicorn heals instead) attacks its
/// master's target, and joins the fight with a defending unit its master is in, before anything else, as
/// PreferMasterTarget makes Diggy and the Phoenix (also LeashLength 0) do. Supercell lists the Owl's favourite target as
/// "Hero's target", as it lists Diggy's, while for pets with a LeashLength above 0 it gives a distance from the Hero that
/// is LeashLength plus AttackRange (L.A.S.S.I "within 2.5 tiles", 200 + 60; Mighty Yak "within 7 tiles", 581 + 120;
/// Frosty "within 4.5 tiles", 100 + 350): rules::pet_leash_reach. False: the Owl takes the nearest building within its
/// 5.5-tile reach of its master. Hypothesis.
pub const PET_ZERO_LEASH_TAKES_MASTERS_TARGET: bool = true;

/// A pet's WallMovementCost (the Mighty Yak's 64) is what crossing a wall adds to its routes to buildings, in place of
/// the globals' WALL_COST_BASE (1000) and in the same unit (rules::STEP_COST): the Yak would rather break a wall than
/// walk more than 0.64 tiles around it, and it breaks each wall on such a route in turn, as it breaks a wall in its
/// master's way (rules::PET_BREAKS_MASTERS_WALL). Its texts: it "has a knack for knocking down any walls it comes in
/// contact with" (TID_PET_WALLBUSTER_INFO) and uses its horns to "batter a path for its Hero companion" (2021-04-10).
/// Following its master it still keeps off walls, as every follower does. Its attacks hit one object: splash was
/// removed (2021-09-24) and the row has no DamageRadius. The cost is read from the row rather than as walls costing
/// nothing, as siege machines read theirs (SIEGE_WALL_MOVEMENT_COST_IS_FREE), so a short detour still beats a wall.
/// False: it routes with the usual wall cost. Hypothesis.
pub const PET_WALL_MOVEMENT_COST_REPLACES_WALL_COST: bool = true;

// ---- review_fixes hypotheses ----

/// WakeUpSpace counts housing as the globals' housing-cost multipliers weigh it: troops and siege machines the plan
/// deploys at UNIT_HOUSING_COST_MULTIPLIER (100) percent, heroes at HERO_HOUSING_COST_MULTIPLIER (100: 25 each), pets
/// at PET_HOUSING_COST_MULTIPLIER (0), Clan Castle troops at ALLIANCE_UNIT_HOUSING_COST_MULTIPLIER (0), and each spell
/// the player casts, from the camps or the castle, at SPELL_HOUSING_COST_MULTIPLIER (500: a 1-housing Lightning counts
/// 5, a 2-housing Rage 10). Units summoned in battle and spells from abilities, deaths or defenses never count; nor
/// does a recalled unit put down again. The tables do not name the counter the Eagle reads; the weights are tied to
/// it by a fan wiki's Eagle Artillery page (https://clash-of-clans.1337wiki.com/?p=147, read 2026-12-12), whose table
/// gives each hero 25, pets 0, each siege machine 1 (its HousingSpace), 5 per spell housing space, Clan Castle troops 0
/// and castle spells their normal count. A multiplier the export lacks takes the earlier reading's value. False is that
/// earlier reading: plan deploys, heroes and Clan Castle troops at their housing, spells and pets not at all.
/// Hypothesis.
pub const WAKE_UP_SPACE_BY_HOUSING_COST: bool = true;

/// A defending unit whose row has WakeUpSpace and WakeUpSpeed (of the export's rows only the Grand Warden's: 1 and
/// 792 ms) is held as a building with them is (WAKE_UP_SPACE_BY_HOUSING_COST): on the field and open to attack, it
/// neither moves nor attacks until that much attacking housing has come onto the field and WakeUpSpeed has passed
/// since. False ignores both columns on defense. Hypothesis.
pub const DEFENDER_WAKE_UP_SPACE_HOLDS: bool = true;

/// The global CLONE_HEALER_WEIGHT_PERCENT (40) is read as a healer's choice of patient: a Clone copy's HealerWeight
/// counts at 40 percent (HEALER_PICKS_HIGHEST_WEIGHT), and Clone counts every unit at its full housing against
/// DuplicateHousing. The name reads as Clone + HealerWeight (the column only a healer's choice uses), and a copy lasts
/// only DuplicateLifetime (Clone's 30000 ms), so a healer would rather keep to a unit that stays. False is the other
/// reading: Clone counts a healer (negative DPS: Healers, the Druid) at 40 percent of its housing, compared exactly
/// (a 48-housing Clone copies eight 14-housing Healers, not three), and copies weigh what their originals do. One
/// switch, so the two cannot both be on. Open decision, unmeasured as of 2026-12-12: settled by cloning Healers once in
/// a recorded attack (three copied or eight). Hypothesis.
pub const CLONE_HEALER_WEIGHT_IS_PATIENT_WEIGHT: bool = true;

// PIERCE_BAND_IS_PENETRATING_RADIUS (descriptive: the code follows it, with no switch to flip).
// A piercing shot hits what lies within its shooter row's PenetratingRadius of its line, centres measured: the
// Logger's 180, a band 3.6 tiles wide, out to AttackRange 7 plus PenetratingExtraRange 6 tiles (5 below level 4).
// The projectile row's PenetratingHitBoxWidth is not read. Only three rows set it (LoggerProjectile 30, the Log
// Launcher's RollingLog 30, the Firespitter's GatlingGunAmmo 40), while the Super Archer's and Azure Dragon's
// projectiles pierce without it, so it is not taken for the band; read as the drawn log's width. Were it the band, the
// Logger's would be 0.3 tiles wide (or that plus each troop's own size), and a log would hit, and push 1.5 tiles
// (PUSHBACK_WITHOUT_LIMIT_PUSHES_ALL), far fewer of a Dragon line. Hypothesis.
