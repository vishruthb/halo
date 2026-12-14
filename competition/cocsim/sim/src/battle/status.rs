//! Status track: timed stat changes on attacking units (Status), health, shields and healing, and attacking spells
//! that act on the attacker's own units (Rage, Heal, Haste, Invisibility, Jump, Life Gem auras...).
//!
//! The core calls these for extended units only (plain troops keep the plain path), so the defaults below must equal
//! plain behaviour. Write fields of `self.troops[i].ext` (`ensure_ext(i)` gives a plain troop one).
//!
//! Spells: each pulse raises the values of the units inside (Timed::raise, for rules::spell_hold ticks). Abilities:
//! at every start and end of an ability with stats, the unit's ability values are worked out again from all its
//! active abilities (refresh_abilities), so one ending never cuts another's. How they stack is in rules.rs under
//! "status hypotheses". Where both sources change one stat, Status fields hold one and tags the other:
//! - Status::attack_speed_pct is the abilities' BoostAttackSpeedPercentage; tag "spell.attack_speed" a spell's
//!   AttackSpeedBoost.
//! - Status::shield_pct is the spells' ShieldProtectionPercent; tag "ability.shield" the abilities'.
//! - tag "ability.health_override": HealthOverride, hundredths.
//! - tags "spell.<gate>" and "ability.<gate>": this track's share of a gate field (invisible_until,
//!   untargetable_until, immune_until, no_attack_until, no_retarget_until, frozen_until, jumper_until), as the tick
//!   it ends, so the field falls back when an ability ends early without cutting another track's share.
//! - tag "heal.window": heal pulses taken in the current stacking window (HEAL_STACK_PERCENT).

use super::*;

/// The gate fields of Status this track writes, with the tags holding its spell and ability shares.
#[derive(Clone, Copy)]
enum Gate {
    Invisible,
    Untargetable,
    Immune,
    NoAttack,
    NoRetarget,
    Frozen,
    Jumper,
}

impl Gate {
    fn keys(self) -> (&'static str, &'static str) {
        match self {
            Gate::Invisible => ("spell.invisible", "ability.invisible"),
            Gate::Untargetable => ("spell.untargetable", "ability.untargetable"),
            Gate::Immune => ("spell.immune", "ability.immune"),
            Gate::NoAttack => ("spell.no_attack", "ability.no_attack"),
            Gate::NoRetarget => ("spell.no_retarget", "ability.no_retarget"),
            Gate::Frozen => ("spell.frozen", "ability.frozen"),
            Gate::Jumper => ("spell.jumper", "ability.jumper"),
        }
    }

    fn field(self, st: &mut Status) -> &mut i64 {
        match self {
            Gate::Invisible => &mut st.invisible_until,
            Gate::Untargetable => &mut st.untargetable_until,
            Gate::Immune => &mut st.immune_until,
            Gate::NoAttack => &mut st.no_attack_until,
            Gate::NoRetarget => &mut st.no_retarget_until,
            Gate::Frozen => &mut st.frozen_until,
            Gate::Jumper => &mut st.jumper_until,
        }
    }
}

/// The gates an ability's stats can close, in refresh_abilities' order.
const ABILITY_GATES: [Gate; 6] = [Gate::Invisible, Gate::Untargetable, Gate::Immune, Gate::NoAttack, Gate::NoRetarget, Gate::Jumper];

/// A tag's stored value whatever its expiry (gate shares are kept with no expiry).
fn share(st: &Status, key: &str) -> i64 {
    st.tags.iter().find(|(k, _)| *k == key).map_or(0, |(_, t)| t.value)
}

/// Set a tag that holds while set (value 0 drops it to nothing, without adding an entry that was never there).
fn put(st: &mut Status, key: &'static str, value: i64) {
    if value != 0 || st.tags.iter().any(|(k, _)| *k == key) {
        st.set_tag(key, if value != 0 { Timed::new(value, i64::MAX) } else { Timed::NONE });
    }
}

/// Timed::raise on a tag.
fn raise_tag(st: &mut Status, key: &'static str, value: i64, until: i64, now: i64) {
    let mut t = st.tags.iter().find(|(k, _)| *k == key).map_or(Timed::NONE, |(_, t)| *t);
    t.raise(value, until, now);
    st.set_tag(key, t);
}

/// Move this track's share of gate `g`: the spell share is raised to `spell`, the ability share replaced by
/// `ability`. The field follows this track's share, unless another track holds it longer.
fn set_gate(st: &mut Status, g: Gate, spell: Option<i64>, ability: Option<i64>) {
    let (sk, ak) = g.keys();
    let (s_old, a_old) = (share(st, sk), share(st, ak));
    let s_new = spell.map_or(s_old, |v| v.max(s_old));
    let a_new = ability.unwrap_or(a_old);
    if s_new != s_old {
        put(st, sk, s_new);
    }
    if a_new != a_old {
        put(st, ak, a_new);
    }
    let (old, mine) = (s_old.max(a_old), s_new.max(a_new));
    let f = g.field(st);
    *f = if *f > old { (*f).max(mine) } else { mine };
}

/// Timed value that holds until changed (0: none).
fn held(v: i64) -> Timed {
    if v != 0 {
        Timed::new(v, i64::MAX)
    } else {
        Timed::NONE
    }
}

impl Battle {
    /// Once a tick before units act, while any extended unit exists: regeneration, extra health running out (health
    /// is capped at the lower maximum) and the end of a jump (the unit routes around walls again).
    pub(super) fn status_tick(&mut self) {
        let now = self.tick;
        let (end, mut at) = (self.troops.len(), None);
        while let Some(i) = self.next_ext(at, end) {
            at = Some(i);
            if !self.troops[i].alive {
                continue;
            }
            let st = &self.troops[i].ext.as_ref().unwrap().status;
            let (regen, extra_ends, jump_ends) = (st.regen, st.extra_hp.until == now && st.extra_hp.value > 0, st.jumper_until == now);
            if regen.amount > 0 && now < regen.until && now >= regen.next {
                self.troops[i].ext.as_mut().unwrap().status.regen.next = now + regen.every;
                self.heal_troop(i, regen.amount);
            }
            if extra_ends {
                let max = self.max_hp(i);
                let t = &mut self.troops[i];
                t.hp = t.hp.min(max);
            }
            if jump_ends && rules::JUMP_REROUTES && !self.walls_ignored(i) {
                // The global RETARGET_WHEN_EXITING_JUMP_SPELL (false in the export): pick a target afresh, or keep it.
                if self.globals.flag("RETARGET_WHEN_EXITING_JUMP_SPELL") == Some(true) && !self.troops[i].spec.flying {
                    self.retarget(i);
                } else {
                    self.route_again(i);
                }
            }
        }
    }

    /// Route unit `i` to its target again after its wall crossing or reach changed, unless it already stands in reach
    /// of a standing target with no wall in the way: a new route clears in_range, so the unit would wait out its
    /// first-hit delay again although nothing about its attack changed.
    fn route_again(&mut self, i: usize) {
        let t = &self.troops[i];
        if let (Some(b), None, true) = (t.target, t.wall, t.in_range) {
            let building = &self.buildings[b];
            let gap = if rules::RANGE_TO_SOLID_EDGE { building.solid.dist2_to(t.pos) } else { dist2(building.center, t.pos) };
            let reach = self.reach_of(i);
            if building.alive && gap <= reach * reach {
                return;
            }
        }
        self.reroute(i);
    }

    /// How close unit `i` must get to its target (position units): an AttackRange override while one holds, else the
    /// spec's reach.
    pub(super) fn reach_of(&self, i: usize) -> i64 {
        let t = &self.troops[i];
        match t.ext.as_ref().map(|e| e.status.range.at(self.tick)) {
            Some(r) if r > 0 => r.max(path::CELL / 2),
            _ => Self::reach(&t.spec),
        }
    }

    /// Movement speed of unit `i` now, position units a second: a speed override as it is; else the spec's speed plus
    /// the larger of the spell boost (rules::spell_speed_boost) and the ability boost (rules::ability_speed_boost),
    /// rules::movement_boost, when it moves at all, then poison and frost slows.
    pub(super) fn move_speed(&self, i: usize) -> i64 {
        let (t, now) = (&self.troops[i], self.tick);
        let Some(e) = t.ext.as_ref() else { return t.speed(now) };
        let st = &e.status;
        let over = st.speed_override.at(now);
        if over > 0 {
            return over;
        }
        // A unit that cannot move (Speed 0) is not set moving by a boost.
        let mut v = t.spec.speed;
        if v > 0 {
            let (spell, ability) = (rules::spell_speed_boost(st.speed_pct.at(now)), rules::ability_speed_boost(st.speed_boost.at(now)));
            v += rules::speed(rules::movement_boost(spell, ability));
        }
        if now < t.slow_until {
            v = slowed(v, t.speed_pct);
        }
        slowed(v.max(0), -st.frost.at(now))
    }

    /// Ticks from this attack of unit `i` to its next: an AttackSpeed override or the spec's interval, shortened by
    /// the ability and spell attack speed boosts, then stretched by poison and frost.
    pub(super) fn attack_interval(&self, i: usize) -> i64 {
        let (t, now) = (&self.troops[i], self.tick);
        let Some(e) = t.ext.as_ref() else { return t.interval(now) };
        let st = &e.status;
        let over = st.interval.at(now);
        let mut v = if over > 0 { over } else { t.spec.interval };
        let pct = st.attack_speed_pct.at(now) + st.tag("spell.attack_speed", now);
        if pct != 0 {
            v = stretched(v, pct).max(1);
        }
        if now < t.slow_until {
            v = stretched(v, t.attack_speed_pct);
        }
        stretched(v, -st.frost.at(now))
    }

    /// Damage unit `i` actually takes from `damage` (hundredths) by `source`: the stronger of its spell and ability
    /// shields takes its share, then a trap shield of trap damage (rules::SHIELDS_TAKE_STRONGEST). Damage it does to
    /// itself is not shielded.
    pub(super) fn incoming_damage(&mut self, i: usize, damage: i64, source: Source) -> i64 {
        let now = self.tick;
        let Some(e) = self.troops[i].ext.as_ref().filter(|_| damage > 0 && source != Source::Own) else { return damage };
        let st = &e.status;
        let (spell, ability) = (st.shield_pct.at(now), st.tag("ability.shield", now));
        let shield = if rules::SHIELDS_TAKE_STRONGEST { spell.max(ability) } else { 100 - (100 - spell) * (100 - ability) / 100 };
        let mut d = damage;
        if shield > 0 {
            d = d * (100 - shield.min(100)) / 100;
        }
        let trap = if source == Source::Trap { st.trap_shield_pct.at(now) } else { 0 };
        if trap > 0 {
            d = d * (100 - trap.min(100)) / 100;
        }
        d
    }

    /// Maximum hit points of unit `i` now, hundredths: a HealthOverride or the spec's, raised by PercentHealthIncrease,
    /// plus extra health (Life Gem).
    pub(super) fn max_hp(&self, i: usize) -> i64 {
        let t = &self.troops[i];
        let Some(e) = t.ext.as_ref() else { return t.spec.hp };
        let (st, now) = (&e.status, self.tick);
        let over = st.tag("ability.health_override", now);
        let base = if over > 0 { over } else { t.spec.hp };
        let pct = st.health_pct.at(now);
        let base = if pct != 0 { base * (100 + pct) / 100 } else { base };
        base + st.extra_hp.at(now)
    }

    /// Heal unit `i` by `amount` hundredths, up to max_hp.
    pub(super) fn heal_troop(&mut self, i: usize, amount: i64) {
        if self.troops[i].alive {
            let max = self.max_hp(i);
            let t = &mut self.troops[i];
            t.hp = (t.hp + amount).min(max).max(t.hp.min(max));
        }
    }

    /// The equipment's HealOnActivation when a hero uses its ability (rules::HEAL_ON_ACTIVATION_AT_ONCE).
    pub(super) fn equipment_heal(&mut self, i: usize, amount: i64) {
        self.heal_troop(i, amount);
    }

    /// Ability `k` of unit `i` changes the unit's own stats or health (AbilitySpec::has_status). At its start and end
    /// the unit's ability values are worked out again; the start also heals (HealOnActivation) and may drop the
    /// target (ForceRetargetOnActivation); the end of a SelfDestruct ability kills the unit.
    pub(super) fn status_effect(&mut self, i: usize, k: usize, phase: Phase) {
        if phase == Phase::Windup && !rules::ABILITY_STATS_DURING_WINDUP {
            return;
        }
        let spec = self.ability_spec(i, k);
        self.refresh_abilities(i);
        let alive = self.troops[i].alive;
        if phase == Phase::Start {
            if spec.heal.on_activation > 0 {
                self.heal_troop(i, spec.heal.on_activation);
            }
            if spec.stats.force_retarget && alive {
                let t = &mut self.troops[i];
                (t.target, t.wall, t.foe, t.in_range) = (None, None, None, false);
                t.path.clear();
            }
            let s = &spec.stats;
            if s.speed > 0 && spec.movement.is_none() {
                self.not_simulated(format!("ability {} Speed without a movement (status track)", spec.name));
            }
            if s.target_killed_cooldown > 0 {
                self.not_simulated(format!("ability {} TargetKilledCooldownTimer (status track)", spec.name));
            }
            if s.disable_default_equipment {
                self.not_simulated(format!("ability {} DisableDefaultEquipment (status track)", spec.name));
            }
        } else if phase == Phase::End
            && spec.stats.self_destruct
            && rules::SELF_DESTRUCT_AT_END
            && alive
            && !matches!(self.troops[i].kind(), Some(UnitKind::Siege { .. }))
        {
            self.kill_troop(i, false);
        }
    }

    /// Work out unit `i`'s ability values from all its active abilities (the strongest of each,
    /// rules::STATUS_STRONGEST_WINS). A higher maximum health adds the difference to its health, a lower one caps it;
    /// a changed reach or wall crossing routes it again.
    fn refresh_abilities(&mut self, i: usize) {
        let (old_max, old_reach, old_walls) = (self.max_hp(i), self.reach_of(i), self.walls_ignored(i));
        let (mut damage, mut attack_speed, mut interval, mut range, mut dps, mut health_override) = (0, 0, 0, 0, 0, 0);
        let (mut speed, mut shield, mut trap_shield, mut health_pct) = (0, 0, 0, 0);
        let mut regen: Option<(i64, i64, i64)> = None;
        let mut gates = [0i64; ABILITY_GATES.len()];
        let mut prefer: Option<(String, i64)> = None;
        let mut traps = 0;
        let ext = self.troops[i].ext.as_ref().expect("an extended unit");
        let on = |a: &AbilityState| a.active || (rules::ABILITY_STATS_DURING_WINDUP && a.starts_at.is_some());
        for a in ext.abilities.iter().filter(|a| on(a)) {
            let (s, until) = (&a.spec.stats, if a.active { a.ends_at } else { i64::MAX });
            damage = damage.max(s.damage_pct);
            attack_speed = attack_speed.max(s.attack_speed_pct);
            if s.attack_interval > 0 && (interval == 0 || s.attack_interval < interval) {
                interval = s.attack_interval;
            }
            range = range.max(s.range);
            dps = dps.max(s.dps);
            health_override = health_override.max(s.health_override);
            speed = speed.max(s.speed_boost);
            shield = shield.max(s.shield_pct);
            trap_shield = trap_shield.max(s.trap_shield_pct);
            health_pct = health_pct.max(s.health_pct);
            let h = &a.spec.heal;
            if h.regen > 0 && regen.is_none_or(|r| h.regen > r.0) {
                regen = Some((h.regen, h.regen_every.max(1), until));
            }
            for (g, closed) in [s.invisible, s.untargetable, s.immune_to_friendly_spells, s.disable_attacking, s.disable_retargeting, s.jumper]
                .into_iter()
                .enumerate()
            {
                if closed {
                    gates[g] = gates[g].max(until);
                }
            }
            // An ability that fires a projectile names the class the projectile seeks, not the unit's next target.
            if let (Some(c), None) = (&s.preferred_class, &a.spec.delivery.projectile) {
                if prefer.as_ref().is_none_or(|p| until > p.1) {
                    prefer = Some((c.clone(), until));
                }
            }
            if let Some(b) = s.triggers_traps {
                traps = if b { 1 } else { -1 };
            }
        }
        let now = self.tick;
        let st = &mut self.troops[i].ext.as_mut().unwrap().status;
        st.ability_damage_pct = held(damage);
        st.attack_speed_pct = held(attack_speed);
        st.interval = held(interval);
        st.range = held(range);
        st.dps = held(dps);
        st.speed_boost = held(speed);
        st.trap_shield_pct = held(trap_shield);
        st.health_pct = held(health_pct);
        st.triggers_traps = held(traps);
        st.prefer = prefer;
        put(st, "ability.shield", shield);
        put(st, "ability.health_override", health_override);
        st.regen = match regen {
            Some((amount, every, until)) if st.regen.amount == amount && st.regen.every == every && st.regen.until > now => {
                Regen { until, ..st.regen }
            }
            Some((amount, every, until)) => Regen { amount, every, next: now + every, until },
            None => Regen::default(),
        };
        for (g, until) in ABILITY_GATES.into_iter().zip(gates) {
            set_gate(st, g, None, Some(until));
        }
        let new_max = self.max_hp(i);
        if self.troops[i].alive {
            let t = &mut self.troops[i];
            t.hp = if new_max > old_max { t.hp + new_max - old_max } else { t.hp.min(new_max) };
            let rejump = rules::JUMP_REROUTES && self.walls_ignored(i) != old_walls;
            if self.reach_of(i) != old_reach || rejump {
                self.route_again(i);
            }
        }
    }

    /// A pulse of an attacking spell that helps the attacker's units (SpellSpec::helps_attackers), on every unit
    /// inside it that the spell may touch (not the owner of a DoesNotAffectOwner aura, not siege machines, heroes or
    /// totems (IsTotem) the spell is immune to, not units immune to friendly spells).
    pub(super) fn spell_on_troops(&mut self, area: &Area) {
        self.spell_on_troops_for(area, None);
    }

    /// spell_on_troops on unit `only` alone when given (a unit coming onto the field inside an active spell: the
    /// global APPLY_ACTIVE_SPELLS_FOR_DEPLOYED_TROOPS).
    fn spell_on_troops_for(&mut self, area: &Area, only: Option<usize>) {
        let s = area.spell.clone();
        // Overgrowth's shield, invisibility and freeze are for the buildings it covers (the strike track).
        if s.overgrowth {
            return;
        }
        let now = self.tick;
        let mut targets: Vec<usize> = if s.radius == 0 && rules::ZERO_RADIUS_SPELL_IS_SELF {
            area.owner.filter(|&o| self.troops[o].alive).into_iter().collect()
        } else {
            self.troops_within(area.center, s.radius, s.ground, s.air)
        };
        if let Some(u) = only {
            targets.retain(|&t| t == u);
        }
        if targets.is_empty() {
            return;
        }
        if s.execute_health_permil != 0 {
            self.not_simulated(format!("spell {} ExecuteHealthPermil (status track)", s.name));
        }
        let globals = self.globals();
        let hero_damage = globals.int("HERO_RAGE_MULTIPLIER").unwrap_or(rules::DEFAULT_HERO_RAGE_MULTIPLIER);
        let hero_speed = globals.int("HERO_RAGE_SPEED_MULTIPLIER").unwrap_or(rules::DEFAULT_HERO_RAGE_SPEED_MULTIPLIER);
        let stacks = s.damage < 0 && (rules::HEAL_STACK_COUNTS_AURAS || !area.follow);
        let stack = if stacks { globals.numbers("HEAL_STACK_PERCENT") } else { Vec::new() };
        let gift = match &s.give_ability {
            Some((name, level)) => {
                let a = self.armory.ability(name, *level).cloned();
                if a.is_none() {
                    self.not_simulated(format!("ability {name} given by spell {} (not resolved)", s.name));
                }
                a
            }
            None => None,
        };
        let hold = |t: i64| now + rules::spell_hold(t, s.interval);
        for t in targets {
            let spec = self.troops[t].spec.clone();
            let hero = matches!(self.troops[t].kind(), Some(UnitKind::Hero { .. }));
            let siege = spec.siege || matches!(self.troops[t].kind(), Some(UnitKind::Siege { .. }));
            // ImmunityTotems: the Totem Spell's Totem character carries IsTotem.
            let totem = s.immunity.totems && spec.columns.row().flag("IsTotem");
            if (s.not_owner && area.owner == Some(t)) || (siege && s.immunity.siege_machines) || (hero && s.immunity.heroes) || totem {
                continue;
            }
            if self.troops[t].status().is_some_and(|st| now < st.immune_until) {
                continue;
            }
            let walls_before = self.walls_ignored(t);
            let old_max = self.max_hp(t);
            let st = &mut self.ensure_ext(t).status;
            if s.damage_boost_pct > 0 {
                let v = if hero { s.damage_boost_pct * hero_damage / 100 } else { s.damage_boost_pct };
                st.spell_damage_pct.raise(v, hold(s.linger), now);
            }
            let speed = if hero { rules::hero_spell_speed(s.speed_pct, s.speed_pct2, hero_speed) } else { s.speed_pct };
            if speed > 0 {
                st.speed_pct.raise(speed, hold(s.linger), now);
            }
            if s.attack_speed_pct > 0 {
                raise_tag(st, "spell.attack_speed", s.attack_speed_pct, hold(s.linger), now);
            }
            if s.shield_pct > 0 {
                let time = if s.shield_time > 0 { s.shield_time } else { s.linger };
                st.shield_pct.raise(s.shield_pct, hold(time), now);
            }
            if s.invisibility > 0 {
                set_gate(st, Gate::Invisible, Some(hold(s.invisibility)), None);
            }
            if s.jump > 0 && !spec.flying {
                set_gate(st, Gate::Jumper, Some(hold(s.jump)), None);
            }
            if s.freeze > 0 && rules::HELPING_FREEZE_HOLDS_OWN_UNITS {
                set_gate(st, Gate::Frozen, Some(now + s.freeze), None);
            }
            if s.extra_health_permil > 0 {
                let before = st.extra_hp.at(now);
                let extra = rules::extra_health(old_max - before, s.extra_health_permil, s.extra_health_min, s.extra_health_max);
                st.extra_hp.raise(extra, hold(s.linger), now);
                let gained = st.extra_hp.at(now) - before;
                if gained > 0 {
                    self.troops[t].hp += gained;
                }
            }
            if s.damage < 0 && !spec.columns.row().flag("ImmuneToHealing") {
                let mut heal = -s.damage;
                if hero && s.hero_damage_pct > 0 {
                    heal = heal * s.hero_damage_pct / 100;
                }
                if !stack.is_empty() {
                    let st = &mut self.troops[t].ext.as_mut().unwrap().status;
                    let n = st.tag("heal.window", now);
                    let window = st.tags.iter().find(|(k, _)| *k == "heal.window").map_or(0, |(_, w)| w.until);
                    let until = if n > 0 { window } else { now + s.interval.max(1) };
                    st.set_tag("heal.window", Timed::new(n + 1, until));
                    heal = heal * stack.get(n as usize).or(stack.last()).copied().unwrap_or(100) / 100;
                }
                self.heal_troop(t, heal);
            }
            if let Some(a) = &gift {
                let busy = self.troops[t].ext.as_ref().is_some_and(|e| {
                    rules::GIVEN_SPELL_ABILITY_ONCE
                        && e.abilities.iter().any(|h| h.spec.name == a.name && (h.active || h.starts_at.is_some() || h.activations == 0))
                });
                if !busy {
                    self.give_ability(t, a.clone());
                }
            }
            if rules::JUMP_REROUTES && !walls_before && self.walls_ignored(t) {
                self.route_again(t);
            }
        }
    }

    /// Unit `u` has just come onto the field: with the global APPLY_ACTIVE_SPELLS_FOR_DEPLOYED_TROOPS it gets one pulse
    /// of each attacking spell that helps attackers, has pulsed before this tick and has pulses left (the
    /// ACTIVE_SPELLS_PULSE_ON_DEPLOY note in rules). A spell due this tick reaches it in pulse_areas.
    pub(super) fn active_spells_on_deployed(&mut self, u: usize) {
        let now = self.tick;
        let live: Vec<Area> = self
            .areas
            .iter()
            .filter(|a| {
                let s = &a.spell;
                a.side == Side::Attack && s.helps_attackers() && a.hits_left > 0 && a.hits_left < s.hits && a.next > now && a.next - s.interval < now
            })
            .cloned()
            .collect();
        if live.is_empty() || self.globals.flag("APPLY_ACTIVE_SPELLS_FOR_DEPLOYED_TROOPS") != Some(true) {
            return;
        }
        for area in live {
            if area.bound.is_none_or(|(o, k)| self.ability_active(o, k)) && self.troops[u].alive {
                self.spell_on_troops_for(&area, Some(u));
            }
        }
    }

    pub(super) fn status_timer(&mut self, _t: Timer) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// One troop on an empty map, extended with an empty status at tick 1: Speed 200 (1024 units a second),
    /// AttackSpeed 1000 ms (62 ticks), AttackRange 100 (512 units), 1000 HP (100000).
    fn one() -> Battle {
        let data = GameData::from_value(json!({
            "buildings": {}, "traps": {},
            "troops": { "T": { "levels": [{ "Hitpoints": 1000, "HousingSpace": 1, "Speed": 200, "AttackSpeed": 1000, "AttackRange": 100 }] } }
        }))
        .unwrap();
        let layout: Layout = serde_json::from_value(json!({ "name": "t", "buildings": [] })).unwrap();
        let mut b = Battle::new(&data, &layout).unwrap();
        b.schedule(&data, &Plan { deploys: vec![Deploy { tick: 0, troop: "T".into(), level: None, count: 1, x: 1.0, y: 1.0 }], ..Plan::default() })
            .unwrap();
        b.step();
        b.ensure_ext(0);
        b
    }

    fn st(b: &mut Battle) -> &mut Status {
        &mut b.troops[0].ext.as_mut().unwrap().status
    }

    #[test]
    fn an_empty_status_keeps_the_plain_values() {
        let mut b = one();
        assert_eq!((b.move_speed(0), b.attack_interval(0), b.reach_of(0), b.max_hp(0)), (1024, 62, 512, 100_000));
        assert_eq!(b.incoming_damage(0, 1000, Source::Defense), 1000);
    }

    #[test]
    fn the_larger_speed_boost_holds_then_slows_scale() {
        let mut b = one();
        // Spell SpeedBoost 20 = 250 table Speed = 1280 units a second: 1024 + 1280 = 2304.
        st(&mut b).speed_pct = Timed::new(20, i64::MAX);
        assert_eq!(b.move_speed(0), 2304);
        // Ability SpeedBoost 300 table Speed beats the spell's 250 and replaces it: 1024 + 1536 = 2560.
        st(&mut b).speed_boost = Timed::new(300, i64::MAX);
        assert_eq!(b.move_speed(0), 2560);
        // A poison slow of 50% halves it (1280), a frost of 25% takes a quarter of that: 960.
        (b.troops[0].slow_until, b.troops[0].speed_pct) = (100, -50);
        st(&mut b).frost = Timed::new(25, i64::MAX);
        assert_eq!(b.move_speed(0), 960);
        // A dash's speed override is the speed.
        st(&mut b).speed_override = Timed::new(3000, i64::MAX);
        assert_eq!(b.move_speed(0), 3000);
    }

    #[test]
    fn attack_speed_boosts_and_overrides_shorten_the_interval() {
        let mut b = one();
        // BoostAttackSpeedPercentage 50: 62 x 100 / 150 = 41.
        st(&mut b).attack_speed_pct = Timed::new(50, i64::MAX);
        assert_eq!(b.attack_interval(0), 41);
        // An AttackSpeed override of 37 ticks, boosted: 37 x 100 / 150 = 24.
        st(&mut b).interval = Timed::new(37, i64::MAX);
        assert_eq!(b.attack_interval(0), 24);
        // A spell's AttackSpeedBoost 25 adds: 37 x 100 / 175 = 21; poison -50% and frost 25% stretch it: 42, then 56.
        st(&mut b).set_tag("spell.attack_speed", Timed::new(25, i64::MAX));
        assert_eq!(b.attack_interval(0), 21);
        (b.troops[0].slow_until, b.troops[0].attack_speed_pct) = (100, -50);
        st(&mut b).frost = Timed::new(25, i64::MAX);
        assert_eq!(b.attack_interval(0), 56);
    }

    #[test]
    fn a_range_override_sets_the_reach() {
        let mut b = one();
        st(&mut b).range = Timed::new(1024, i64::MAX);
        assert_eq!(b.reach_of(0), 1024);
        // Never under half a cell (128).
        st(&mut b).range = Timed::new(100, i64::MAX);
        assert_eq!(b.reach_of(0), 128);
    }

    #[test]
    fn the_stronger_shield_holds_and_a_trap_shield_comes_on_top() {
        let mut b = one();
        st(&mut b).shield_pct = Timed::new(60, i64::MAX);
        st(&mut b).set_tag("ability.shield", Timed::new(70, i64::MAX));
        st(&mut b).trap_shield_pct = Timed::new(20, i64::MAX);
        // 70% off: 300; a trap's damage then loses 20% more: 240. Damage the unit does to itself is not shielded.
        assert_eq!(b.incoming_damage(0, 1000, Source::Defense), 300);
        assert_eq!(b.incoming_damage(0, 1000, Source::Trap), 240);
        assert_eq!(b.incoming_damage(0, 1000, Source::Own), 1000);
        st(&mut b).shield_pct = Timed::new(100, i64::MAX);
        assert_eq!(b.incoming_damage(0, 1000, Source::Defense), 0);
    }

    #[test]
    fn maximum_health_takes_override_then_percent_then_extra() {
        let mut b = one();
        st(&mut b).set_tag("ability.health_override", Timed::new(50_000, i64::MAX));
        st(&mut b).health_pct = Timed::new(30, i64::MAX);
        st(&mut b).extra_hp = Timed::new(5_000, i64::MAX);
        // 50000 x 130 / 100 + 5000.
        assert_eq!(b.max_hp(0), 70_000);
    }

    #[test]
    fn a_gate_follows_this_tracks_share_unless_another_track_holds_it_longer() {
        let mut s = Status::default();
        set_gate(&mut s, Gate::Invisible, Some(50), None);
        assert_eq!(s.invisible_until, 50);
        set_gate(&mut s, Gate::Invisible, None, Some(200));
        assert_eq!(s.invisible_until, 200);
        // The ability ends early: back to the spell's share.
        set_gate(&mut s, Gate::Invisible, None, Some(0));
        assert_eq!(s.invisible_until, 50);
        // Another track holds it to 300: an ability starting and ending leaves that alone.
        s.invisible_until = 300;
        set_gate(&mut s, Gate::Invisible, None, Some(100));
        set_gate(&mut s, Gate::Invisible, None, Some(0));
        assert_eq!(s.invisible_until, 300);
    }
}
