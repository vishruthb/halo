//! Pets track: a hero's pet (UnitKind::Pet { master }) following and helping its hero.
//!
//! Every pet is driven by its row's columns (rules::PET_* say how each is read):
//! - leash: with a living master it attacks only buildings within LeashLength plus its reach of the master (its
//!   PreferedTargetBuildingClass first), else it moves back to the master; a negative leash shortens the reach
//!   (rules::PET_NEGATIVE_LEASH_IS_FREE false);
//! - PreferMasterTarget, or LeashLength 0 with no favourite class (the Electro Owl): the master's target and fight
//!   first; PreferHeroes: defending heroes first; DamageMultiplierTarget (Wall): the wall blocking the master first;
//! - WallMovementCost (Mighty Yak): its own cost of crossing a wall on its routes to buildings (Battle::walls_of);
//! - negative DPS: it heals its master instead of attacking (the Unicorn);
//! - IsUnderground: untargetable while it travels, surfacing (ActiveOnBecomingTargetable) at its target (Diggy);
//! - SummonTroop / SummonTroopCount / SummonCooldown / SummonLimit: units it brings over time (Frosty, Sneezy);
//! - FrostOnHit*, StunOnHitTime: permanent on-hit entries for the hits track (ChainAttack* and DamageMultiplier*
//!   stay on the row, which the hits track reads for every extended unit);
//! - abilities with GiveAbilityToMaster hand their GivenAbility to the master, AttachToMaster makes the pet ride on
//!   it (Angry Jelly), and from-deploy abilities with a cooldown repeat (Spirit Fox);
//! - DeactivateAfterPlayerInput abilities end with the master's ability button (Sneezy);
//! - HeroDeathAbilityType when the master falls: SwitchHero (Diggy), BoostSelf with HeroDeathAbilitySpell (Mighty
//!   Yak, Sneezy), and ResurrectHero on a summon the pet hands its master to (SummonsInheritMaster: the Phoenix Egg).
//!
//! With its master dead (and no hero to switch to) a pet fights on as a troop.

use super::*;
use crate::ability::Trigger;
use crate::rules::{hundredths, ms_to_ticks};

/// Status tags on a pet: the tick of its next row summon, 1 while an underground pet is below ground, and the
/// master's ability presses it has seen.
const NEXT_SUMMON: &str = "pet_next_summon";
const BURROWED: &str = "pet_burrowed";
const PRESSES: &str = "pet_master_presses";
/// The tick a pet's SpawnIdle ends, and 1 while a placed pet waits out its SpawnDelay off the field.
const IDLE_UNTIL: &str = "pet_idle_until";
const HELD: &str = "pet_held";

/// Timer codes: start ability (unit, ability) again; resurrect the hero whose troop index is `value` (unit: the egg).
const RESTART: u32 = 1;
const RESURRECT: u32 = 2;
/// A held pet's SpawnDelay is over: it comes onto the field (unit: the pet).
const ARRIVE: u32 = 3;

/// Status::untargetable_until of a pet below ground, so that surfacing leaves another track's value alone.
const BURROW_UNTIL: i64 = i64::MAX - 1;

impl Battle {
    /// A pet's turn. Return true when it took the turn; false lets it act as a troop on the target set here.
    pub(super) fn pet_behaviour(&mut self, i: usize) -> bool {
        if self.tick < self.tag_of(i, IDLE_UNTIL) {
            return true;
        }
        let Some(m) = self.troops[i].ext.as_ref().and_then(|e| e.master()) else {
            return false;
        };
        self.end_on_masters_press(i, m);
        self.row_summons(i);
        self.burrow(i);
        let spec = self.troops[i].spec.clone();
        if spec.damage < 0 {
            return self.heal_turn(i, m);
        }
        let row = spec.columns.row();
        let leash = row.int("LeashLength");
        if !self.troops[m].alive || (leash < 0 && rules::PET_NEGATIVE_LEASH_IS_FREE) {
            // On its own it targets as a troop does; a WallMovementCost pet routes at its own wall cost (Battle::walls_of).
            return false;
        }
        if self.attached(i) {
            return self.ride(i, m);
        }
        // LeashLength 0 with no favourite class reads as PreferMasterTarget (rules::PET_ZERO_LEASH_TAKES_MASTERS_TARGET).
        let zero_leash = leash == 0 && spec.preferred_class.is_none() && rules::PET_ZERO_LEASH_TAKES_MASTERS_TARGET;
        let prefer_master = (row.flag("PreferMasterTarget") || zero_leash) && rules::PET_PREFERS_MASTER_TARGET_AND_FOE;
        if spec.retaliates {
            if row.flag("PreferHeroes") && rules::PET_PREFER_HEROES_IN_RETALIATION_RADIUS {
                self.seek_hero(i);
            }
            if prefer_master {
                self.join_masters_fight(i, m);
            }
            if self.may_fight_defenders(i) && self.troop_fights(i) {
                return true;
            }
        }
        let wall_class = row.text("DamageMultiplierTarget").filter(|_| row.int("DamageMultiplierPercent") > 0);
        match self.pet_target(i, m, hundredths(leash), prefer_master, wall_class) {
            Some(k) => {
                self.aim_at(i, k);
                false
            }
            None => {
                self.clear_target(i);
                let goal = self.troops[m].pos;
                self.walk_to(i, goal, rules::pet_follow_reach(hundredths(leash)));
                true
            }
        }
    }

    /// Pet `entry` placed with its hero `master` at `pos` (rules::PET_SPAWN_DELAY_HOLDS): with no SpawnDelay it comes
    /// down at once; otherwise it is held off the field (not alive, so nothing sees it) and comes to its master
    /// SpawnDelay later, unless that is past the time limit (the Phoenix, 400 s). Its AfterPlaceCommand abilities start
    /// at placement either way (the Phoenix's egg). Returns its troop index.
    pub(super) fn place_pet(&mut self, entry: crate::armory::UnitEntry, pos: Pos, master: usize) -> usize {
        let now = self.tick;
        let delay = if rules::PET_SPAWN_DELAY_HOLDS { ms_to_ticks(entry.spec.columns.row().int("SpawnDelay")) } else { 0 };
        if delay <= 0 {
            let p = self.spawn_unit(entry.spec, pos, Some(UnitKind::Pet { master }), &entry.abilities);
            self.active_spells_on_deployed(p);
            self.pet_deployed(p, master);
            return p;
        }
        let p = self.spawn_unit(entry.spec, pos, Some(UnitKind::Pet { master }), &[]);
        // Its Deployed event comes when it arrives.
        if matches!(self.events.last(), Some(Event::Deployed { id, .. }) if *id == p) {
            self.events.pop();
        }
        self.troops[p].alive = false;
        self.put_tag(p, HELD, 1);
        for a in &entry.abilities {
            let k = self.give_ability(p, a.clone());
            if a.trigger == Trigger::AfterPlaceCommand {
                self.troops[p].alive = true;
                self.try_start(p, k);
                self.troops[p].alive = false;
            }
        }
        if now + delay < BATTLE_TICKS {
            self.after(delay, Timer { track: Track::Pets, unit: Some(p), ability: None, code: ARRIVE, value: 0 });
        }
        p
    }

    /// Whether pet `p` is placed but still held off the field by its SpawnDelay.
    pub(super) fn pet_held(&self, p: usize) -> bool {
        self.tag_of(p, HELD) != 0
    }

    /// A held pet's SpawnDelay is over: it comes onto the field where its master is now (where it fell, if it fell),
    /// its from-deploy abilities start, and pet_deployed runs.
    fn pet_arrives(&mut self, p: usize) {
        let now = self.tick;
        let Some(UnitKind::Pet { master }) = self.troops[p].kind().cloned() else { return };
        if !self.pet_held(p) {
            return;
        }
        self.put_tag(p, HELD, 0);
        self.troops[p].alive = true;
        self.troops[p].pos = self.troops[master].pos;
        self.ensure_ext(p).deployed = now;
        let name = self.troops[p].spec.name.clone();
        self.events.push(Event::Deployed { tick: now, troop: name, id: p });
        self.active_spells_on_deployed(p);
        for k in 0..self.ability_count(p) {
            let spec = self.ability_spec(p, k);
            let at_deploy = match spec.trigger {
                Trigger::FromDeploy => true,
                Trigger::WhileAlive => spec.cooldown == 0 || !rules::WHILE_ALIVE_COOLDOWN_REFIRES,
                _ => false,
            };
            if at_deploy {
                self.try_start(p, k);
            }
        }
        self.pet_deployed(p, master);
    }

    /// Pet unit `pet` came onto the field with (or after) its hero `master`: SpawnIdle (rules::SPAWN_IDLE_HOLDS), its
    /// row's on-hit columns, row summons, burrowing.
    pub(super) fn pet_deployed(&mut self, pet: usize, _master: usize) {
        self.install_row_on_hit(pet);
        let spec = self.troops[pet].spec.clone();
        let row = spec.columns.row();
        let idle = ms_to_ticks(row.int("SpawnIdle"));
        if idle > 0 && rules::SPAWN_IDLE_HOLDS {
            self.put_tag(pet, IDLE_UNTIL, self.tick + idle);
        }
        if row.text("SummonTroop").is_some() {
            let first = self.tick + ms_to_ticks(row.int("SummonDelay"));
            self.put_tag(pet, NEXT_SUMMON, first);
        }
        if spec.underground && rules::UNDERGROUND_SURFACES_IN_REACH {
            self.go_under(pet);
        }
        if row.int("WallMovementCost") > 0 && !rules::PET_WALL_MOVEMENT_COST_REPLACES_WALL_COST {
            self.not_simulated(format!("pet {} WallMovementCost (it paths with the usual wall cost)", spec.name));
        }
    }

    /// Ability `k` of unit `i` hands something to its master (AbilitySpec::has_master_effect): at its start the
    /// GivenAbility goes to the master (and ends with it, rules::PET_GIVEN_ABILITY_ENDS_WITH_GIVER); AttachToMaster is
    /// read in pet_behaviour while it is active. A from-deploy one with a cooldown starts again when it is over.
    pub(super) fn pets_effect(&mut self, i: usize, k: usize, phase: Phase) {
        let spec = self.ability_spec(i, k);
        let Some(g) = spec.given.as_ref() else { return };
        let master = self.troops[i].ext.as_ref().and_then(|e| e.master());
        match phase {
            Phase::Windup => {}
            Phase::Start => {
                let Some(m) = master.filter(|&m| self.troops[m].alive && g.to_master) else { return };
                match self.armory.ability(&g.name, g.level).cloned() {
                    Some(given) => {
                        let at = self.give_ability(m, given);
                        self.state(i, k).given = Some((m, at));
                    }
                    None => self.not_simulated(format!("ability {} given to the master by {} (not resolved)", g.name, spec.name)),
                }
            }
            Phase::End => {
                // The unit that got it, which need not be the pet's master any more.
                if let (Some((m, at)), true) = (self.state(i, k).given.take(), rules::PET_GIVEN_ABILITY_ENDS_WITH_GIVER) {
                    self.end_ability(m, at);
                }
                let state = self.state(i, k);
                let again = spec.trigger == Trigger::FromDeploy && spec.cooldown > 0 && state.has_charges();
                let wait = state.ready_at - self.tick;
                if again && self.troops[i].alive && rules::PET_COOLDOWN_ABILITY_REPEATS {
                    self.after(wait, Timer { track: Track::Pets, unit: Some(i), ability: Some(k), code: RESTART, value: 0 });
                }
            }
        }
    }

    /// The pet's hero died (after the pet's OnMasterDeath abilities started): its HeroDeathAbilityType, and that of
    /// the summons it hands its master to (SummonsInheritMaster).
    pub(super) fn master_died(&mut self, pet: usize, master: usize) {
        self.hero_death_ability(pet, master);
        let spec = self.troops[pet].spec.clone();
        if !spec.columns.row().flag("SummonsInheritMaster") {
            return;
        }
        let (end, mut at, mut heirs) = (self.troops.len(), None, Vec::new());
        while let Some(u) = self.next_ext(at, end) {
            at = Some(u);
            let owned = matches!(self.troops[u].kind(), Some(UnitKind::Summon { owner: Some(o), .. }) if *o == pet);
            if owned && self.troops[u].alive && self.troops[u].spec.columns.row().text("HeroDeathAbilityType").is_some() {
                heirs.push(u);
            }
        }
        // The summons track spawns these (the Phoenix's egg at placement); with none left on the field (the egg was
        // spent on an earlier resurrection) nothing happens.
        for &u in &heirs {
            self.hero_death_ability(u, master);
        }
    }

    /// Hero `hero` died: summons with a HeroDeathAbilityType left on the field by a pet of its that already fell
    /// (SummonsInheritMaster) act on it, as they would through master_died had the pet lived.
    pub(super) fn orphans_act(&mut self, hero: usize) {
        let (end, mut at, mut heirs) = (self.troops.len(), None, Vec::new());
        while let Some(u) = self.next_ext(at, end) {
            at = Some(u);
            let Some(UnitKind::Summon { owner: Some(o), .. }) = self.troops[u].kind() else { continue };
            let o = &self.troops[*o];
            let orphan = !o.alive
                && matches!(o.kind(), Some(UnitKind::Pet { master }) if *master == hero)
                && o.spec.columns.row().flag("SummonsInheritMaster");
            if orphan && self.troops[u].alive && self.troops[u].spec.columns.row().text("HeroDeathAbilityType").is_some() {
                heirs.push(u);
            }
        }
        for u in heirs {
            self.hero_death_ability(u, hero);
        }
    }

    pub(super) fn pets_timer(&mut self, t: Timer) {
        match (t.code, t.unit, t.ability) {
            (RESTART, Some(i), Some(k)) if self.troops[i].alive => {
                self.try_start(i, k);
            }
            (RESURRECT, Some(egg), _) => self.revive_hero(egg, t.value as usize),
            (ARRIVE, Some(p), _) => self.pet_arrives(p),
            _ => {}
        }
    }

    /// A healer pet's turn (negative DPS): heal the master, or with it dead the nearest wounded attacking unit
    /// (rules::PET_HEALS_AT_ONCE). Always takes the turn.
    fn heal_turn(&mut self, i: usize, m: usize) -> bool {
        let now = self.tick;
        let patient = if self.troops[m].alive {
            Some(m)
        } else {
            let pos = self.troops[i].pos;
            (0..self.troops.len())
                .filter(|&u| u != i && self.troops[u].alive && self.troops[u].hp < self.max_hp(u))
                .min_by_key(|&u| (dist2(pos, self.troops[u].pos), u))
        };
        let Some(p) = patient else {
            self.troops[i].in_range = false;
            return true;
        };
        let reach = self.unit_reach(i);
        let goal = self.troops[p].pos;
        if dist2(self.troops[i].pos, goal) > reach * reach {
            self.troops[i].in_range = false;
            self.walk_to(i, goal, reach);
            return true;
        }
        let t = &mut self.troops[i];
        if !t.in_range {
            t.in_range = true;
            t.next_hit = now + t.spec.first_hit_delay;
        }
        if now < t.next_hit || !self.can_attack(i) {
            return true;
        }
        let interval = self.attack_interval(i);
        let t = &mut self.troops[i];
        t.next_hit = now + interval;
        t.attacks += 1;
        let mut amount = -t.spec.damage;
        if matches!(self.troops[p].kind(), Some(UnitKind::Hero { .. })) {
            let pct = self.troops[i].spec.columns.row().get("HeroDamageMultiplier").and_then(|v| v.as_i64()).unwrap_or(100);
            amount = amount * pct / 100;
        }
        self.heal_troop(p, amount);
        true
    }

    /// The building pet `i` should attack: the wall blocking its master (a wall breaker), the master's target
    /// (PreferMasterTarget), its current target while still within the leash, else the nearest within the leash of
    /// its preferred class, else of any class. None: nothing within the leash.
    fn pet_target(&self, i: usize, m: usize, leash: i64, prefer_master: bool, wall_class: Option<&str>) -> Option<usize> {
        let now = self.tick;
        let master = &self.troops[m];
        if let (Some(class), Some(w), true) = (wall_class, master.wall, rules::PET_BREAKS_MASTERS_WALL) {
            if self.buildings[w].alive && self.buildings[w].spec.has_class(class) {
                return Some(w);
            }
        }
        let standing = |k: usize| {
            let b = &self.buildings[k];
            b.alive && b.revealed && b.targetable(now)
        };
        if prefer_master {
            if let Some(t) = master.target.filter(|&t| standing(t)) {
                return Some(t);
            }
        }
        let reach = rules::pet_leash_reach(leash, self.unit_reach(i));
        let home = master.pos;
        let ok = |k: usize| standing(k) && !self.buildings[k].spec.is_wall() && self.buildings[k].solid.dist2_to(home) <= reach * reach;
        if let Some(t) = self.troops[i].target.filter(|&t| ok(t)) {
            return Some(t);
        }
        let pos = self.troops[i].pos;
        let near = |want: &dyn Fn(&Building) -> bool| {
            (0..self.buildings.len()).filter(|&k| ok(k) && want(&self.buildings[k])).min_by_key(|&k| (self.buildings[k].solid.dist2_to(pos), k))
        };
        let class = self.preferred_class(i);
        class.and_then(|c| near(&|b| b.spec.has_class(&c))).or_else(|| near(&|_| true))
    }

    /// The building class unit `i` prefers now: a status preference while it lasts, else its row's.
    fn preferred_class(&self, i: usize) -> Option<String> {
        let t = &self.troops[i];
        let status = t.ext.as_ref().and_then(|e| e.status.prefer.as_ref().filter(|p| p.1 > self.tick).map(|p| p.0.clone()));
        status.or_else(|| t.spec.preferred_class.clone())
    }

    /// Whether an AttachToMaster ability of pet `i` is active.
    fn attached(&self, i: usize) -> bool {
        rules::PET_ATTACHED_RIDES_MASTER
            && self.troops[i]
                .ext
                .as_ref()
                .is_some_and(|e| e.abilities.iter().any(|a| a.active && a.spec.given.as_ref().is_some_and(|g| g.attach_to_master)))
    }

    /// An attached pet's turn: it stands where its master stands and attacks what it reaches from there.
    fn ride(&mut self, i: usize, m: usize) -> bool {
        let at = self.troops[m].pos;
        self.troops[i].pos = at;
        self.troops[i].path.clear();
        let keep = self.troops[i].target.filter(|&k| self.in_reach(i, k));
        let class = self.preferred_class(i);
        match keep.or_else(|| self.nearest_in_reach(i, class.as_deref())) {
            Some(k) => {
                let t = &mut self.troops[i];
                if t.target != Some(k) {
                    t.target = Some(k);
                    t.wall = None;
                    t.in_range = false;
                }
                false
            }
            None => {
                self.clear_target(i);
                true
            }
        }
    }

    /// Whether defending unit `d` is one pet `i` may fight now.
    fn can_fight(&self, i: usize, d: usize) -> bool {
        let (df, spec) = (&self.defenders[d], &self.troops[i].spec);
        df.targetable(self.tick) && df.spec.repair == 0 && if df.spec.flying { spec.air_targets } else { spec.ground_targets }
    }

    /// Fight defending unit `d` (troop_fights keeps it while it can be hit).
    fn set_foe(&mut self, i: usize, d: usize) {
        let t = &mut self.troops[i];
        if t.foe != Some(d) {
            t.foe = Some(d);
            t.in_range = false;
            t.path.clear();
            t.foe_spot = usize::MAX;
        }
    }

    /// PreferHeroes: the nearest defending hero within the retaliation radius, unless it already fights one.
    pub(super) fn seek_hero(&mut self, i: usize) {
        let hero = |d: usize| self.defenders[d].role == DefenderRole::Hero && self.can_fight(i, d);
        if self.troops[i].foe.is_some_and(hero) {
            return;
        }
        let (pos, r) = (self.troops[i].pos, self.retaliation_radius);
        let pick = (0..self.defenders.len())
            .filter(|&d| hero(d) && dist2(pos, self.defenders[d].pos) <= r * r)
            .min_by_key(|&d| (dist2(pos, self.defenders[d].pos), d));
        if let Some(d) = pick {
            self.set_foe(i, d);
        }
    }

    /// PreferMasterTarget: fight the defending unit the master fights.
    fn join_masters_fight(&mut self, i: usize, m: usize) {
        if let Some(d) = self.troops[m].foe.filter(|&d| self.can_fight(i, d)) {
            if self.troops[i].foe.is_none_or(|f| !self.can_fight(i, f)) {
                self.set_foe(i, d);
            }
        }
    }

    /// An underground pet below ground until what it attacks is in reach (rules::UNDERGROUND_SURFACES_IN_REACH):
    /// surfacing fires its ActiveOnBecomingTargetable abilities; moving on, it burrows again.
    pub(super) fn burrow(&mut self, i: usize) {
        if !self.troops[i].spec.underground || !rules::UNDERGROUND_SURFACES_IN_REACH {
            return;
        }
        let t = &self.troops[i];
        let reach = self.unit_reach(i);
        let up = match (t.foe.filter(|&d| self.defenders[d].alive), t.target) {
            (Some(d), _) => {
                let r = reach.max(hundredths(rules::MELEE_REACH));
                dist2(t.pos, self.defenders[d].pos) <= r * r
            }
            (None, Some(k)) => self.buildings[k].alive && self.gap2(i, k) <= reach * reach,
            (None, None) => false,
        };
        let below = self.tag_of(i, BURROWED) > 0;
        if up && below {
            self.put_tag(i, BURROWED, 0);
            let now = self.tick;
            let s = &mut self.ensure_ext(i).status;
            if s.untargetable_until == BURROW_UNTIL {
                s.untargetable_until = now;
            }
            self.fire_on_becoming_targetable(i);
        } else if !up && !below {
            self.go_under(i);
        }
    }

    pub(super) fn go_under(&mut self, i: usize) {
        self.put_tag(i, BURROWED, 1);
        let s = &mut self.ensure_ext(i).status;
        s.untargetable_until = s.untargetable_until.max(BURROW_UNTIL);
    }

    /// The pet's own row summons (rules::PET_ROW_SUMMONS_ON_COOLDOWN), when due.
    fn row_summons(&mut self, i: usize) {
        let now = self.tick;
        let spec = self.troops[i].spec.clone();
        let row = spec.columns.row();
        let Some(name) = row.text("SummonTroop") else { return };
        if now < self.tag_of(i, NEXT_SUMMON) || !rules::PET_ROW_SUMMONS_ON_COOLDOWN {
            return;
        }
        self.put_tag(i, NEXT_SUMMON, now + ms_to_ticks(row.int("SummonCooldown")).max(1));
        let Some(unit) = self.armory.unit(name, row.int("SummonLevel").max(0) as usize).cloned() else {
            self.not_simulated(format!("pet {} summons {name} (not resolved)", spec.name));
            return;
        };
        let (end, mut at, mut alive) = (self.troops.len(), None, 0);
        while let Some(u) = self.next_ext(at, end) {
            at = Some(u);
            let t = &self.troops[u];
            if t.alive && t.spec.name == name && matches!(t.kind(), Some(UnitKind::Summon { owner: Some(o), .. }) if *o == i) {
                alive += 1;
            }
        }
        let (count, limit) = (row.int("SummonTroopCount").max(1), row.int("SummonLimit"));
        let n = if limit > 0 { count.min(limit - alive) } else { count };
        let (center, r) = (self.troops[i].pos, hundredths(row.int("SecondarySpawnDist")) as f64);
        for k in 0..n.max(0) {
            let angle = std::f64::consts::TAU * k as f64 / n as f64;
            let pos = Pos { x: center.x + (r * angle.cos()).round() as i64, y: center.y + (r * angle.sin()).round() as i64 };
            // Its row's on-hit columns come with it (troop-rows track, at spawn).
            self.spawn_unit(unit.spec.clone(), pos, Some(UnitKind::Summon { owner: Some(i), expires: None }), &unit.abilities);
        }
    }

    /// The row's frost and stun on-hit columns as a permanent Status::on_hit entry (rules::PET_ROW_ON_HIT). The row's
    /// ChainAttack* and DamageMultiplier* columns stay on the row: the hits track reads them for every extended unit,
    /// so an entry here would apply them twice.
    fn install_row_on_hit(&mut self, u: usize) {
        if !rules::PET_ROW_ON_HIT {
            return;
        }
        let spec = self.troops[u].spec.clone();
        let row = spec.columns.row();
        let hit = OnHit {
            ability: None,
            until: i64::MAX,
            hits_left: -1,
            frost_pct: row.int("FrostOnHitPercent"),
            frost_time: ms_to_ticks(row.int("FrostOnHitTime")),
            stun_time: ms_to_ticks(row.int("StunOnHitTime")),
            ..OnHit::default()
        };
        if hit.frost_pct != 0 || hit.stun_time != 0 {
            self.ensure_ext(u).status.on_hit.push(hit);
        }
    }

    /// DeactivateAfterPlayerInput abilities of pet `i` end when its master's ability button has been pressed since
    /// it last looked (rules::PET_INPUT_ENDS_WITH_MASTERS_PRESS).
    fn end_on_masters_press(&mut self, i: usize, m: usize) {
        let Some(UnitKind::Hero { slot, .. }) = self.troops[m].kind() else { return };
        let presses = self.heroes[*slot].presses;
        if presses <= self.tag_of(i, PRESSES) || !rules::PET_INPUT_ENDS_WITH_MASTERS_PRESS {
            return;
        }
        self.put_tag(i, PRESSES, presses);
        for k in 0..self.ability_count(i) {
            if self.ability_spec(i, k).end_on_player_input {
                self.end_ability(i, k);
            }
        }
    }

    /// Unit `u`'s HeroDeathAbilityType, its master `master` having just died.
    fn hero_death_ability(&mut self, u: usize, master: usize) {
        let spec = self.troops[u].spec.clone();
        let row = spec.columns.row();
        let Some(kind) = row.text("HeroDeathAbilityType") else { return };
        let spell = row.text("HeroDeathAbilitySpell").map(|s| (s, self.armory.spell(s, row.int("HeroDeathAbilityLevel").max(1) as usize).cloned()));
        match kind {
            "SwitchHero" if rules::PET_SWITCHES_TO_NEAREST_HERO => {
                let pos = self.troops[u].pos;
                let next = self
                    .heroes
                    .iter()
                    .filter_map(|h| h.unit)
                    .filter(|&h| h != master && self.troops[h].alive)
                    .min_by_key(|&h| (dist2(pos, self.troops[h].pos), h));
                if let (Some(h), Some(e)) = (next, self.troops[u].ext.as_mut()) {
                    e.kind = UnitKind::Pet { master: h };
                }
            }
            "BoostSelf" if rules::PET_BOOST_SELF_CASTS_AT_PET => match spell {
                Some((_, Some(s))) => self.cast_owned(s, u, None, false),
                Some((name, None)) => self.not_simulated(format!("spell {name} of {} on its hero's death (not resolved)", spec.name)),
                None => {}
            },
            "ResurrectHero" if rules::PET_RESURRECTS_AT_FULL_HEALTH => {
                let projectile = row.text("AltProjectile").or(row.text("Projectile")).and_then(|p| self.armory.projectile(p));
                let travel = projectile.map_or(0, |p| {
                    let fixed = p.int("FixedTravelTime");
                    let speed = rules::speed(p.int("Speed"));
                    if fixed > 0 {
                        ms_to_ticks(fixed)
                    } else if speed > 0 {
                        rules::travel_ticks(isqrt(dist2(self.troops[u].pos, self.troops[master].pos)), speed)
                    } else {
                        0
                    }
                });
                self.after(travel, Timer { track: Track::Pets, unit: Some(u), ability: None, code: RESURRECT, value: master as i64 });
            }
            other => self.not_simulated(format!("{} HeroDeathAbilityType {other}", spec.name)),
        }
    }

    /// The egg's projectile reached hero unit `old`: the hero comes back where it fell, as a new unit with its
    /// loadout's abilities, takes over its pets, and gets the egg's HeroDeathAbilitySpell (rules::PET_RESURRECTS_AT_FULL_HEALTH).
    fn revive_hero(&mut self, egg: usize, old: usize) {
        let Some(UnitKind::Hero { name, slot, mode }) = self.troops[old].kind().cloned() else { return };
        if !self.troops[egg].alive || self.troops[old].alive || self.heroes[slot].unit != Some(old) {
            return;
        }
        let (spec, abilities, pos) = (self.heroes[slot].spec.clone(), self.heroes[slot].abilities.clone(), self.troops[old].pos);
        let new = self.spawn_unit(spec, pos, Some(UnitKind::Hero { name, slot, mode }), &abilities);
        self.heroes[slot].unit = Some(new);
        self.hero_windup(new);
        // The loadout's abilities come first on both units, in the same order: starts used before the fall stay used
        // (MaxActivations), including abilities its death started.
        for k in 0..abilities.len().min(self.ability_count(old)) {
            let used = self.state(old, k).activations;
            let a = self.state(new, k);
            a.activations = a.activations.max(used);
        }
        let (end, mut at) = (self.troops.len(), None);
        while let Some(u) = self.next_ext(at, end) {
            at = Some(u);
            if let Some(e) = self.troops[u].ext.as_mut() {
                if matches!(e.kind, UnitKind::Pet { master } if master == old) {
                    e.kind = UnitKind::Pet { master: new };
                }
            }
        }
        let egg_spec = self.troops[egg].spec.clone();
        let row = egg_spec.columns.row();
        if let Some(s) = row.text("HeroDeathAbilitySpell") {
            match self.armory.spell(s, row.int("HeroDeathAbilityLevel").max(1) as usize).cloned() {
                Some(spell) => self.cast_owned(spell, new, None, false),
                None => self.not_simulated(format!("spell {s} of {} on its hero's death (not resolved)", egg_spec.name)),
            }
        }
        self.kill_troop(egg, false);
    }
}
