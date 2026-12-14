//! Siege track: siege machines (UnitKind::Siege { cargo, opened }), what they do on the field, and how their Clan
//! Castle troops get out. A machine takes its whole turn here (siege_behaviour), and what it does comes from its
//! columns, not its name:
//!
//! - PreferredMovementTarget (Wall Wrecker, Battle Blimp, Log Launcher, Siege Barracks): head for that building
//!   class; on reaching it, let the cargo out and (global SIEGE_MACHINE_SELF_DESTRUCT_ON_REACHING_TARGET) self-destruct.
//! - WallMovementCost: route as if walls were free and break each wall on the way.
//! - CanAttackWhileMoving: attack on a clock while moving, bombs on the nearest building in range (Battle Blimp) or
//!   logs rolled ahead (PenetratingProjectile: Log Launcher).
//! - Damage2 with falloff columns (Stone Slammer), DamageMultiplierPercent against DamageMultiplierTarget (walls).
//! - A Projectile with HasBunkerTroops (launchers): barrels that land, cast their HitSpell and drop a share of the
//!   cargo. A Projectile with a HitSpell (Flame Flinger): shells in bursts that fly, splash and cast the spell.
//! - BunkerTroops (Siege Barracks, and through bunker_behaviour any unit with the column, such as the Furnace): troops
//!   put down over time; BunkerDegenerationTime and LoseHpPerTick wear it down.
//! - IsUnderground (Battle Drill): untargetable while it digs to each target, surfacing (its stun ability) there.
//! - SpawnIdle, AttackCount (spent after that many attacks), Speed 0 (stationary: nearest building).
//! - TargetAlwaysValidDuringAttack (Air Troop Launcher): a shot whose windup has begun goes on, at the place the
//!   target stood, when the target falls first; between shots it retargets (rules::TARGET_ALWAYS_VALID_COMMITS_ATTACK).
//!
//! The rules behind each reading are in rules.rs under "siege_cc hypotheses". Damage goes through the hits track's
//! outgoing_damage and every attack through after_attack, so spells and abilities on a machine still count.

use super::*;
use crate::data::Columns;
use crate::rules::{hp, hundredths, ms_to_ticks};

/// Timer codes (Timer::code) of the siege track; Timer::value is a building index (with a passenger count above bit
/// 32 for barrels).
const FIRE_SHELL: u32 = 1;
const LAND_SHELL: u32 = 2;
const LAND_BARREL: u32 = 3;
const LOG_HIT: u32 = 4;

/// Status tag: the tick of a moving attacker's next attack (CanAttackWhileMoving).
const NEXT_ATTACK: &str = "siege_next_attack";
/// Status tag: 1 while an underground machine is dug in, until it surfaces (rules::UNDERGROUND_SURFACES_IN_REACH).
const DUG_IN: &str = "siege_dug_in";
/// Status tag: turns the machine has taken since it landed (siege_age).
const AGE: &str = "siege_age";
/// Status tag: the building + 1 an attack has begun on (TargetAlwaysValidDuringAttack), until the attack goes.
const COMMITTED: &str = "siege_committed";

/// Where a siege machine stands this tick relative to what it is heading for.
#[derive(Clone, Copy)]
struct Approach {
    /// The building it attacks: a wall in its way, else its target.
    object: usize,
    /// Within attack reach of `object` (it did not move this tick).
    in_reach: bool,
    /// In reach and its attack is due.
    due: bool,
}

impl Battle {
    fn siege_columns(&self, i: usize) -> Columns {
        self.troops[i].spec.columns.clone()
    }

    /// A siege machine's turn: wear, idling, then its bunker, its attacks while moving, or move-and-attack.
    pub(super) fn siege_behaviour(&mut self, i: usize) -> bool {
        let since = self.siege_age(i);
        let columns = self.siege_columns(i);
        let c = columns.row();
        self.siege_wear(i, since, &c);
        if !self.troops[i].alive {
            return true;
        }
        if rules::SPAWN_IDLE_HOLDS && since < ms_to_ticks(c.int("SpawnIdle")) {
            return true;
        }
        if c.text("BunkerTroops").is_some() {
            self.bunker_spawn(i, since, &c);
            return true;
        }
        if !rules::SIEGES_IGNORE_DEFENDERS && self.troops[i].spec.retaliates && self.troop_fights(i) {
            return true;
        }
        if c.flag("CanAttackWhileMoving") {
            self.siege_cruise(i, &c);
        } else {
            self.siege_turn(i, &c);
        }
        true
    }

    /// A bunker that is not a siege machine (the Furnace, trained or from the Clan Castle): it wears down over
    /// BunkerDegenerationTime and puts its BunkerTroops down as a Siege Barracks does, and does nothing else
    /// (rules::BUNKERS_ARE_ANY_UNIT). Always takes the turn.
    pub(super) fn bunker_behaviour(&mut self, i: usize) -> bool {
        if !rules::BUNKERS_ARE_ANY_UNIT {
            return false;
        }
        let since = self.siege_age(i);
        let columns = self.siege_columns(i);
        let c = columns.row();
        self.siege_wear(i, since, &c);
        if self.troops[i].alive {
            self.bunker_spawn(i, since, &c);
        }
        true
    }

    /// Siege machine `i` came onto the field: its movement target, digging in, its attack clock.
    pub(super) fn siege_deployed(&mut self, i: usize) {
        let now = self.tick;
        let columns = self.siege_columns(i);
        let c = columns.row();
        let movement = c.text("PreferredMovementTarget").filter(|_| rules::SIEGE_MOVEMENT_TARGET_OVERRIDES_PREFERRED);
        let first = now + if rules::SPAWN_IDLE_HOLDS { ms_to_ticks(c.int("SpawnIdle")) } else { 0 } + self.siege_first_hit(i);
        let underground = self.troops[i].spec.underground;
        let status = &mut self.ensure_ext(i).status;
        if let Some(class) = movement {
            status.prefer = Some((class.to_string(), i64::MAX));
        }
        if underground {
            status.untargetable_until = i64::MAX;
            status.set_tag(DUG_IN, Timed::new(1, i64::MAX));
        }
        if c.flag("CanAttackWhileMoving") {
            status.set_tag(NEXT_ATTACK, Timed::new(first, i64::MAX));
        }
        if c.int("Damage2") > 0 && c.int("Damage2FalloffEnd") == 0 {
            let name = self.troops[i].spec.name.clone();
            self.not_simulated(format!("siege machine {name} Damage2 without falloff columns (meaning unknown)"));
        }
    }

    /// The plan's open_siege for machine `i`: the cargo comes out, then the machine destroys itself.
    pub(super) fn open_siege(&mut self, i: usize) {
        self.release_cargo(i);
        if rules::OPEN_SIEGE_SELF_DESTRUCTS && self.troops[i].alive {
            self.kill_troop(i, rules::SIEGE_SELF_DESTRUCT_BLASTS);
        }
    }

    /// Siege machine `i` was destroyed: the cargo still aboard comes out where it was; a bunker's unspawned troops
    /// too unless they are lost (rules::BUNKER_TROOPS_LOST_ON_DEATH).
    pub(super) fn siege_destroyed(&mut self, i: usize) {
        self.release_cargo(i);
        if !rules::BUNKER_TROOPS_LOST_ON_DEATH {
            let columns = self.siege_columns(i);
            let c = columns.row();
            while c.text("BunkerTroops").is_some() && self.spawn_bunker_troop(i, &c) {}
        }
    }

    pub(super) fn siege_timer(&mut self, t: Timer) {
        let Some(i) = t.unit else { return };
        let b = (t.value & 0xffff_ffff) as usize;
        match t.code {
            FIRE_SHELL if self.troops[i].alive => self.fire_shell(i, b),
            LAND_SHELL => self.land_shell(i, b),
            LAND_BARREL => self.land_barrel(i, b, (t.value >> 32) as usize),
            LOG_HIT => self.log_hit(i, b),
            _ => {}
        }
    }

    /// Ticks machine `i` has been on the field (0 on its landing tick), for its idling, wear and bunker spawns. With
    /// rules::SIEGE_CLOCK_PAUSES_WHILE_FROZEN it counts the turns it took, so ticks it spends frozen (special_behaviour
    /// skips them) do not count.
    fn siege_age(&mut self, i: usize) -> i64 {
        let now = self.tick;
        let ext = self.ensure_ext(i);
        if !rules::SIEGE_CLOCK_PAUSES_WHILE_FROZEN {
            return now - ext.deployed;
        }
        let age = ext.status.tag(AGE, now);
        ext.status.set_tag(AGE, Timed::new(age + 1, i64::MAX));
        age
    }

    /// Hit points lost over time: LoseHpPerTick every LoseHpInterval, and a bunker's BunkerDegenerationTime.
    fn siege_wear(&mut self, i: usize, since: i64, c: &crate::data::Row<'_>) {
        if !rules::LOSE_HP_OVER_TIME || since <= 0 {
            return;
        }
        let per = c.int("LoseHpPerTick");
        if per > 0 && since % ms_to_ticks(c.int("LoseHpInterval")).max(1) == 0 {
            self.damage_troop(i, hp(per), Source::Own);
        }
        let wear = rules::bunker_wear(self.troops[i].spec.hp, ms_to_ticks(c.int("BunkerDegenerationTime")), since);
        if wear > 0 && self.troops[i].alive {
            self.damage_troop(i, wear, Source::Own);
        }
    }

    /// A bunker puts its next troop down when it is due (rules::BUNKER_TROOPS_LOST_ON_DEATH).
    fn bunker_spawn(&mut self, i: usize, since: i64, c: &crate::data::Row<'_>) {
        let idle = if rules::SPAWN_IDLE_HOLDS { ms_to_ticks(c.int("SpawnIdle")) } else { 0 };
        if since >= idle + self.troops[i].attacks * self.troops[i].spec.interval {
            self.spawn_bunker_troop(i, c);
        }
    }

    /// Put the bunker's next troop down at its position; false when all are out.
    fn spawn_bunker_troop(&mut self, i: usize, c: &crate::data::Row<'_>) -> bool {
        let mut k = self.troops[i].attacks;
        let names: Vec<&str> = c.text("BunkerTroops").map(|t| t.split(';').map(str::trim).collect()).unwrap_or_default();
        let name = names.iter().enumerate().find_map(|(n, name)| {
            let count = c.int(&format!("BunkerTroopCount{}", n + 1));
            if k < count {
                Some(*name)
            } else {
                k -= count;
                None
            }
        });
        let Some(name) = name else { return false };
        self.troops[i].attacks += 1;
        match self.armory.unit(name, 0).cloned() {
            Some(u) => {
                let pos = self.troops[i].pos;
                self.spawn_unit(u.spec, pos, None, &u.abilities);
            }
            None => self.not_simulated(format!("bunker troop {name} of {} (not resolved)", self.troops[i].spec.name)),
        }
        true
    }

    /// Ticks from coming within reach to the first attack (rules::SIEGE_COOLDOWN_OVERRIDE_IS_WINDUP).
    fn siege_first_hit(&self, i: usize) -> i64 {
        let spec = &self.troops[i].spec;
        let c = spec.columns.row();
        let cooldown = c.int("CoolDownOverride");
        if rules::SIEGE_COOLDOWN_OVERRIDE_IS_WINDUP && c.int("NewTargetAttackDelay") == 0 && cooldown > 0 {
            rules::windup(c.int("AttackSpeed"), cooldown, spec.interval)
        } else {
            spec.first_hit_delay
        }
    }

    /// Keep or choose a target, then move toward it or report it in reach. None when nothing is left to attack.
    fn siege_approach(&mut self, i: usize) -> Option<Approach> {
        let now = self.tick;
        let standing = |b: &Building| b.alive && b.targetable(now);
        // TargetAlwaysValidDuringAttack: an attack begun on a target (rules::TARGET_ALWAYS_VALID_COMMITS_ATTACK) goes on
        // when the target falls, at the place it stood.
        if let Some(t) = self.troops[i].target.filter(|&b| self.troops[i].in_range && self.tag_of(i, COMMITTED) == b as i64 + 1) {
            if !standing(&self.buildings[t]) {
                let due = self.troops[i].alive && now >= self.troops[i].next_hit && self.can_attack(i);
                return Some(Approach { object: t, in_reach: true, due });
            }
        }
        if !self.troops[i].target.is_some_and(|b| standing(&self.buildings[b])) {
            self.siege_retarget(i);
        } else if let Some(w) = self.troops[i].wall {
            if !self.buildings[w].alive {
                self.siege_reroute(i);
            }
        }
        let target = self.troops[i].target?;
        let object = self.troops[i].wall.unwrap_or(target);
        let (goal, solid) = (self.buildings[object].center, self.buildings[object].solid);
        let reach = self.unit_reach(i);
        let speed = self.unit_speed(i, now);
        let troop = &mut self.troops[i];
        let gap = if rules::RANGE_TO_SOLID_EDGE { solid.dist2_to(troop.pos) } else { dist2(goal, troop.pos) };
        if gap > reach * reach {
            troop.in_range = false;
            advance(&mut troop.pos, &mut troop.carry, speed, &mut troop.path, goal);
            return Some(Approach { object, in_reach: false, due: false });
        }
        if !troop.in_range {
            troop.in_range = true;
            let first = self.siege_first_hit(i);
            let troop = &mut self.troops[i];
            let keeps_clock = rules::STATIONARY_SIEGE_KEEPS_ITS_CLOCK && troop.spec.speed == 0 && troop.next_hit > 0;
            if !keeps_clock {
                troop.next_hit = troop.next_hit.max(now + first);
            }
            // Surfacing is a change of state: a machine already up that was pushed and came back into reach stays up.
            let dug_in = self.troops[i].ext.as_ref().is_some_and(|e| e.status.tag(DUG_IN, now) == 1);
            if self.troops[i].spec.underground && rules::UNDERGROUND_SURFACES_IN_REACH && dug_in {
                let status = &mut self.ensure_ext(i).status;
                status.untargetable_until = now;
                status.set_tag(DUG_IN, Timed::NONE);
                self.fire_on_becoming_targetable(i);
            }
        }
        let due = self.troops[i].alive && now >= self.troops[i].next_hit && self.can_attack(i);
        if rules::TARGET_ALWAYS_VALID_COMMITS_ATTACK && self.troops[i].spec.columns.row().flag("TargetAlwaysValidDuringAttack") {
            // Committed only once the shot's windup has begun: between shots the launcher retargets when its target
            // falls, as the game's fc11 timeline shows (barrel 2 on the Firespitter).
            let windup = self.siege_first_hit(i);
            if now + windup >= self.troops[i].next_hit {
                self.put_tag(i, COMMITTED, object as i64 + 1);
            }
        }
        Some(Approach { object, in_reach: true, due })
    }

    /// A new target: the nearest building for a stationary machine, the usual choice otherwise (its movement target
    /// through Status::prefer), routed through walls when walls cost it nothing. A digger goes underground.
    fn siege_retarget(&mut self, i: usize) {
        if self.troops[i].spec.speed == 0 && rules::STATIONARY_SIEGE_TAKES_NEAREST {
            let now = self.tick;
            let prefer = self.troops[i].ext.as_ref().and_then(|e| e.status.prefer.clone().filter(|p| p.1 > now).map(|p| p.0));
            let class = prefer.or_else(|| self.troops[i].spec.preferred_class.clone());
            let pick =
                class.as_deref().and_then(|c| self.nearest_building(i, Some(c), i64::MAX)).or_else(|| self.nearest_building(i, None, i64::MAX));
            let t = &mut self.troops[i];
            (t.target, t.wall, t.in_range) = (pick, None, false);
            t.path.clear();
        } else {
            self.retarget(i);
            if self.walls_free(i) {
                self.walls_free_route(i);
            }
        }
        if self.troops[i].spec.underground && rules::UNDERGROUND_SURFACES_IN_REACH {
            let status = &mut self.ensure_ext(i).status;
            status.untargetable_until = i64::MAX;
            status.set_tag(DUG_IN, Timed::new(1, i64::MAX));
        }
    }

    /// The wall in the way fell: route on to the target.
    fn siege_reroute(&mut self, i: usize) {
        if self.walls_free(i) {
            self.walls_free_route(i);
        } else {
            self.reroute(i);
        }
    }

    /// A walker whose WallMovementCost makes walls free (rules::SIEGE_WALL_MOVEMENT_COST_IS_FREE).
    fn walls_free(&self, i: usize) -> bool {
        let spec = &self.troops[i].spec;
        rules::SIEGE_WALL_MOVEMENT_COST_IS_FREE && !spec.flying && !spec.underground && spec.columns.row().get("WallMovementCost").is_some()
    }

    /// The route to the target with walls costing nothing, cut at the first wall on it, which is attacked first.
    fn walls_free_route(&mut self, i: usize) {
        let Some(target) = self.troops[i].target else { return };
        let reach = self.unit_reach(i);
        let field = self.field(target, reach, path::Walls::Ignore);
        let pos = self.troops[i].pos;
        let toward = self.buildings[target].center;
        let start = path::start_cell(pos, &field, toward);
        let mut cells = if field[start] == UNREACHABLE { Vec::new() } else { self.grid.descend(&field, start, true, pos, toward) };
        let mut wall = None;
        if let Some(at) = cells.iter().position(|&c| matches!(self.grid.at(c), Terrain::Wall(_))) {
            if let Terrain::Wall(w) = self.grid.at(cells[at]) {
                wall = Some(w);
            }
            cells.truncate(at);
        }
        let mut cells = self.grid.smooth(pos, &cells, false);
        cells.reverse();
        let t = &mut self.troops[i];
        (t.path, t.wall, t.in_range) = (cells, wall, false);
    }

    /// The nearest standing, revealed, targetable non-wall building (of `class` when given) whose solid base is within
    /// `within` of unit `i`.
    fn nearest_building(&self, i: usize, class: Option<&str>, within: i64) -> Option<usize> {
        let (pos, now) = (self.troops[i].pos, self.tick);
        (0..self.buildings.len())
            .filter(|&k| {
                let b = &self.buildings[k];
                b.alive && b.revealed && b.targetable(now) && !b.spec.is_wall() && class.is_none_or(|c| b.spec.has_class(c))
            })
            .map(|k| (self.buildings[k].solid.dist2_to(pos), k))
            .filter(|&(d, _)| within == i64::MAX || d <= within * within)
            .min()
            .map(|(_, k)| k)
    }

    /// Whether `object` is the building of its movement-target class it was heading for.
    fn reached_goal(&self, i: usize, object: usize, c: &crate::data::Row<'_>) -> bool {
        let Some(class) = c.text("PreferredMovementTarget") else { return false };
        self.troops[i].target == Some(object) && self.buildings[object].spec.has_class(class)
    }

    /// The machine reached its movement target: the cargo comes out and, by the global, it destroys itself (true).
    fn siege_arrives(&mut self, i: usize) -> bool {
        self.release_cargo(i);
        let destruct =
            self.globals.flag("SIEGE_MACHINE_SELF_DESTRUCT_ON_REACHING_TARGET").unwrap_or(rules::DEFAULT_SIEGE_SELF_DESTRUCT_ON_REACHING_TARGET);
        if destruct {
            self.kill_troop(i, rules::SIEGE_SELF_DESTRUCT_BLASTS);
        }
        destruct
    }

    /// Move, then attack what is in reach when due: a strike, a barrel, or a burst of shells.
    fn siege_turn(&mut self, i: usize, c: &crate::data::Row<'_>) {
        let Some(a) = self.siege_approach(i) else { return };
        if a.in_reach && self.reached_goal(i, a.object, c) && self.siege_arrives(i) {
            return;
        }
        if !a.due {
            return;
        }
        let now = self.tick;
        let interval = self.unit_interval(i, now);
        self.troops[i].next_hit = now + interval;
        self.troops[i].attacks += 1;
        self.put_tag(i, COMMITTED, 0);
        let projectile =
            c.text("Projectile").and_then(|p| self.armory.projectile(p).map(|r| (r.flag("HasBunkerTroops"), r.text("HitSpell").is_some())));
        match projectile {
            Some((true, _)) => self.fire_barrel(i, a.object),
            Some((false, true)) if rules::SIEGE_SHELLS_FLY => {
                let (burst, gap) = (c.int("BurstCount").max(1), ms_to_ticks(c.int("BurstDelay")).max(1));
                self.fire_shell(i, a.object);
                for k in 1..burst {
                    let timer = Timer { track: Track::Siege, unit: Some(i), ability: None, code: FIRE_SHELL, value: a.object as i64 };
                    self.after(k * gap, timer);
                }
                self.troops[i].next_hit += (burst - 1) * gap;
            }
            _ => {
                let (center, damage) = (self.buildings[a.object].center, self.troops[i].spec.damage);
                self.siege_strike(i, center, a.object, damage);
            }
        }
        self.siege_attacked(i, a.object);
    }

    /// After an attack: the core's counters and on-hit effects, then AttackCount.
    fn siege_attacked(&mut self, i: usize, object: usize) {
        if self.troops[i].alive {
            self.after_attack(i, Target::Building(object));
        }
        let n = self.troops[i].spec.attack_count;
        if rules::SIEGE_SPENT_AFTER_ATTACK_COUNT && n > 0 && self.troops[i].attacks >= n && self.troops[i].alive {
            self.kill_troop(i, false);
        }
    }

    /// CanAttackWhileMoving: move on, and on its clock bomb the nearest building in range or roll a log ahead.
    fn siege_cruise(&mut self, i: usize, c: &crate::data::Row<'_>) {
        let a = self.siege_approach(i);
        if let Some(a) = a {
            if a.in_reach && self.reached_goal(i, a.object, c) && self.siege_arrives(i) {
                return;
            }
        }
        let now = self.tick;
        let next = self.troops[i].ext.as_ref().map_or(0, |e| e.status.tag(NEXT_ATTACK, now));
        if now < next || !self.troops[i].alive || !self.can_attack(i) {
            return;
        }
        let logs = c.flag("PenetratingProjectile");
        let aim = if logs || !rules::BLIMP_BOMBS_NEAREST_IN_RANGE {
            a.filter(|a| logs || a.in_reach).map(|a| a.object)
        } else {
            self.nearest_building(i, None, self.unit_reach(i))
        };
        let Some(aim) = aim else { return };
        if logs {
            self.roll_log(i, aim, c);
        } else {
            let (center, damage) = (self.buildings[aim].center, self.troops[i].spec.damage);
            self.siege_strike(i, center, aim, damage);
        }
        let interval = self.unit_interval(i, now);
        self.ensure_ext(i).status.set_tag(NEXT_ATTACK, Timed::new(now + interval, i64::MAX));
        self.troops[i].attacks += 1;
        self.siege_attacked(i, aim);
    }

    /// Damage of one hit worth `base` (hundredths) on building `k`: PreferedTargetDamageMod against the preferred
    /// class when `primary`, then DamageMultiplierPercent against its class, Damage2 and splash included
    /// (TroopSpec::damage_on, rules::UNIT_DAMAGE_MULTIPLIER_VS_CLASS).
    fn siege_base(&self, i: usize, k: usize, base: i64, primary: bool) -> i64 {
        let (spec, b) = (&self.troops[i].spec, &self.buildings[k].spec);
        if primary {
            spec.damage_on(base, b)
        } else {
            spec.class_damage_on(base, b)
        }
    }

    /// A hit of `damage` at `center` aimed at `object`: the object, or every building (walls too) within the
    /// machine's splash, plus the Damage2 ring (rules::falloff_damage). Each through outgoing_damage.
    fn siege_strike(&mut self, i: usize, center: Pos, object: usize, damage: i64) {
        let spec = self.troops[i].spec.clone();
        let c = spec.columns.row();
        let ring = (c.int("Damage2FalloffEnd") > 0).then(|| {
            (
                hp(c.int("Damage2")),
                hp(c.int("Damage2Min")),
                hundredths(c.int("Damage2FalloffStart")),
                hundredths(c.int("Damage2FalloffEnd")),
                hundredths(c.int("Damage2Radius")),
            )
        });
        let reach = spec.splash.max(ring.map_or(0, |r| r.4));
        let mut hit = if reach > 0 { self.buildings_within(center, reach) } else { Vec::new() };
        if !hit.contains(&object) && self.buildings[object].alive {
            hit.push(object);
            hit.sort_unstable();
        }
        for k in hit {
            let d2 = self.buildings[k].solid.dist2_to(center);
            let mut base = 0;
            if k == object || (spec.splash > 0 && d2 <= spec.splash * spec.splash) {
                base += self.siege_base(i, k, damage, true);
            }
            if let Some((full, min, start, end, radius)) = ring {
                base += self.siege_base(i, k, rules::falloff_damage(full, min, start, end, radius, isqrt(d2)), false);
            }
            if base == 0 {
                continue;
            }
            let out = self.outgoing_damage(i, base, Target::Building(k));
            if out >= 0 || !rules::NEGATIVE_DAMAGE_SPARES_TARGETS {
                self.damage_building(k, out);
            }
        }
    }

    /// Ticks a projectile of machine `i` takes from it to `to`: FixedTravelTime, else distance over Speed.
    fn flight(&self, i: usize, to: Pos, p: &crate::data::Row<'_>) -> i64 {
        let fixed = p.int("FixedTravelTime");
        if fixed > 0 {
            return ms_to_ticks(fixed);
        }
        let speed = rules::speed(p.int("Speed"));
        if speed <= 0 {
            0
        } else {
            rules::travel_ticks(isqrt(dist2(self.troops[i].pos, to)), speed)
        }
    }

    /// The machine's projectile row.
    fn siege_projectile(&self, i: usize) -> Option<Columns> {
        let name = self.troops[i].spec.columns.row().text("Projectile")?.to_string();
        let row = self.armory.projectile(&name)?;
        Some(Columns::of(&row))
    }

    /// A launcher barrel at `object`: it lands with its share of the cargo (rules::barrel_passengers).
    fn fire_barrel(&mut self, i: usize, object: usize) {
        let Some(p) = self.siege_projectile(i) else { return };
        let p = p.row();
        let at = self.buildings[object].center;
        let (now, travel) = (self.tick, self.flight(i, at, &p).max(1));
        let barrels_left = (self.troops[i].spec.attack_count - self.troops[i].attacks + 1).max(1);
        let mut passengers = Vec::new();
        if p.flag("HasBunkerTroops") {
            if let Some(UnitKind::Siege { cargo, .. }) = self.troops[i].ext.as_mut().map(|e| &mut e.kind) {
                let n = rules::barrel_passengers(cargo.len(), barrels_left);
                passengers = cargo.drain(..n).collect();
            }
        }
        let value = object as i64 | ((passengers.len() as i64) << 32);
        self.after(travel, Timer { track: Track::Siege, unit: Some(i), ability: None, code: LAND_BARREL, value });
        for spec in passengers {
            let abilities = self.armory.unit(&spec.name, spec.level).map(|u| u.abilities.clone()).unwrap_or_default();
            let unit = crate::armory::UnitEntry { level: spec.level, spec, abilities };
            self.spawn_later(now + travel, unit, at, Some(UnitKind::Cc));
        }
    }

    /// A barrel lands: its passengers (spawned right after, in the queue) and its HitSpell.
    fn land_barrel(&mut self, i: usize, object: usize, passengers: usize) {
        let now = self.tick;
        let at = self.buildings[object].center;
        if passengers > 0 {
            self.events.push(Event::CcReleased { tick: now, count: passengers });
        }
        if !rules::LAUNCHER_BARRELS_DEAL_NO_DAMAGE {
            let damage = self.troops[i].spec.damage;
            self.siege_strike(i, at, object, damage);
        }
        self.cast_hit_spell(i, at);
    }

    /// The projectile's HitSpell at `at`, owned by machine `i`.
    fn cast_hit_spell(&mut self, i: usize, at: Pos) {
        let Some(p) = self.siege_projectile(i) else { return };
        let p = p.row();
        let Some(name) = p.text("HitSpell") else { return };
        match self.armory.spell(name, p.int("HitSpellLevel").max(1) as usize).cloned() {
            Some(spell) => {
                let now = self.tick;
                self.cast_attack(spell, at, now, None);
                if let Some(area) = self.areas.last_mut() {
                    area.owner = Some(i);
                }
            }
            None => self.not_simulated(format!("spell {name} of {} (not resolved)", self.troops[i].spec.name)),
        }
    }

    /// One shell of a burst at `object`, landing after its flight.
    fn fire_shell(&mut self, i: usize, object: usize) {
        let Some(p) = self.siege_projectile(i) else { return };
        let travel = self.flight(i, self.buildings[object].center, &p.row()).max(1);
        self.after(travel, Timer { track: Track::Siege, unit: Some(i), ability: None, code: LAND_SHELL, value: object as i64 });
    }

    /// A shell lands on `object`'s centre: its share of the burst's damage as splash, then its HitSpell.
    fn land_shell(&mut self, i: usize, object: usize) {
        let spec = self.troops[i].spec.clone();
        let burst = spec.columns.row().int("BurstCount").max(1);
        let at = self.buildings[object].center;
        self.siege_strike(i, at, object, spec.damage / burst);
        self.cast_hit_spell(i, at);
    }

    /// A log rolled from machine `i` toward `aim`'s centre (rules::LOGS_SKIP_WALLS_IN_HIT_COUNT).
    fn roll_log(&mut self, i: usize, aim: usize, c: &crate::data::Row<'_>) {
        let Some(p) = self.siege_projectile(i) else { return };
        let p = p.row();
        let (from, to) = (self.troops[i].pos, self.buildings[aim].center);
        let (dx, dy) = ((to.x - from.x) as f64, (to.y - from.y) as f64);
        let len = dx.hypot(dy);
        let speed = rules::speed(p.int("Speed"));
        if len == 0.0 || speed <= 0 {
            return;
        }
        let (ux, uy) = (dx / len, dy / len);
        let length = (self.troops[i].spec.range + hundredths(c.int("PenetratingExtraRange"))) as f64;
        let radius = hundredths(c.int("PenetratingRadius"));
        let mut hits: Vec<(i64, usize)> = (0..self.buildings.len())
            .filter_map(|k| {
                let b = &self.buildings[k];
                if !b.alive || !b.revealed {
                    return None;
                }
                let along = (b.center.x - from.x) as f64 * ux + (b.center.y - from.y) as f64 * uy;
                if !(0.0..=length).contains(&along) {
                    return None;
                }
                let on_line = Pos { x: from.x + (ux * along).round() as i64, y: from.y + (uy * along).round() as i64 };
                (b.solid.dist2_to(on_line) <= radius * radius).then_some((along as i64, k))
            })
            .collect();
        hits.sort_unstable();
        let max = p.int("MaxHitBuildings");
        let mut counted = 0;
        for (along, k) in hits {
            let wall = self.buildings[k].spec.is_wall();
            if max > 0 && counted >= max && !(wall && rules::LOGS_SKIP_WALLS_IN_HIT_COUNT) {
                continue;
            }
            if !(wall && rules::LOGS_SKIP_WALLS_IN_HIT_COUNT) {
                counted += 1;
            }
            let delay = rules::travel_ticks(along, speed).max(1);
            self.after(delay, Timer { track: Track::Siege, unit: Some(i), ability: None, code: LOG_HIT, value: k as i64 });
        }
    }

    /// A log reaches building `k`.
    fn log_hit(&mut self, i: usize, k: usize) {
        let base = self.siege_base(i, k, self.troops[i].spec.damage, true);
        let out = self.outgoing_damage(i, base, Target::Building(k));
        if out >= 0 || !rules::NEGATIVE_DAMAGE_SPARES_TARGETS {
            self.damage_building(k, out);
        }
    }
}
