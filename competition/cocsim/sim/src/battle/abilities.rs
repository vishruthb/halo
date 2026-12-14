//! The trigger engine (core): when abilities start and end, and which track gets each effect. Abilities live on
//! extended units (UnitExt::abilities); the engine runs only for them, so plain troops cost nothing here.
//!
//! Starts: PlayerInput by the hero's button (command.rs press); FromDeploy and AfterPlaceCommand when the unit comes;
//! WhileAlive at once, or with an ActivationCooldown every cooldown, the first one cooldown after it comes; WhileAlone
//! while no other attacking unit is within the radius; AfterTime after the delay; AfterTakingDamage, AfterNumHits,
//! AfterReceivedHits and AfterFriendlyHousingDied each time the count is reached; OnDeath and OnMasterDeath at those
//! deaths; OnBecomingTargetable when a track calls fire_on_becoming_targetable; GameSystem never. A start waits out
//! PreActivationDelayTime (Phase::Windup), needs a charge (MaxActivations, 0 = unlimited) and a finished cooldown.
//!
//! Ends: Duration (Instant ends on the start tick), DeactivateAfterNumberOfHits, DeactivateAfterNumReceivedHits,
//! DeactivateAfterHousingSpaceDeployed, DeactivateWhileNotAloneRadius, DeactivateAfterMasterDies,
//! DeactivateAfterPlayerInput (the hero's button), death; the first
//! criterion met ends it (rules::DEACTIVATE_ON_FIRST_CRITERION).
//!
//! Effects: at Start the core casts SelfSpell (at the unit), AuraSpell (bound to the ability, following the unit) and
//! CastSpell (at hits::cast_spell_target); then each family present goes to its track: status_effect (stats,
//! healing), hits_effect (attack changes, projectiles, dashes, reflect), strike_effect (StunTargetOnActivate),
//! summons_effect (spawns, recall, abilities given to spawned units), pets_effect (abilities given to the master).
//! Each is called with Phase::Windup, Start and End.

use super::*;
use crate::ability::{AbilitySpec, Duration, Trigger};

impl Battle {
    pub(super) fn ability_count(&self, i: usize) -> usize {
        self.troops[i].ext.as_ref().map_or(0, |e| e.abilities.len())
    }

    /// The spec of ability `k` of unit `i`.
    pub(super) fn ability_spec(&self, i: usize, k: usize) -> Arc<AbilitySpec> {
        self.troops[i].ext.as_ref().expect("an extended unit").abilities[k].spec.clone()
    }

    /// Ability `k` of unit `i`, to change (AbilityState::counter is free for the tracks).
    pub(super) fn state(&mut self, i: usize, k: usize) -> &mut AbilityState {
        &mut self.troops[i].ext.as_mut().expect("an extended unit").abilities[k]
    }

    pub(super) fn ability_active(&self, i: usize, k: usize) -> bool {
        self.troops[i].ext.as_ref().and_then(|e| e.abilities.get(k)).is_some_and(|a| a.active)
    }

    /// The first extended unit after troop index `after` (None: the first of all) and below `end`. Loops over extended
    /// units walk with it, `end` being troops.len() when the loop starts, so units that gain an extension (ensure_ext)
    /// or come onto the field while the loop runs neither shift nor repeat it.
    pub(super) fn next_ext(&self, after: Option<usize>, end: usize) -> Option<usize> {
        let k = after.map_or(0, |a| self.ext_units.partition_point(|&u| u <= a));
        self.ext_units.get(k).copied().filter(|&u| u < end)
    }

    /// The unit's extension, created (as UnitKind::Troop) for a plain troop: use it to give a plain troop a status.
    pub(super) fn ensure_ext(&mut self, i: usize) -> &mut UnitExt {
        if self.troops[i].ext.is_none() {
            self.troops[i].ext = Some(Box::new(UnitExt::new(UnitKind::Troop, self.tick)));
            let k = self.ext_units.partition_point(|&u| u < i);
            self.ext_units.insert(k, i);
        }
        self.troops[i].ext.as_mut().unwrap()
    }

    /// Give unit `i` an ability (its own at deploy, or one given later); deploy-time triggers run now. Returns its
    /// index in the unit's abilities.
    pub(super) fn give_ability(&mut self, i: usize, spec: Arc<AbilitySpec>) -> usize {
        let now = self.tick;
        let mut state = AbilityState::new(spec.clone());
        state.housing_died_base = self.housing_died;
        match spec.trigger {
            Trigger::WhileAlive if spec.cooldown > 0 && rules::WHILE_ALIVE_COOLDOWN_REFIRES => state.ready_at = now + spec.cooldown,
            Trigger::AfterTime(t) => state.ready_at = now + t,
            _ => {}
        }
        let ext = self.ensure_ext(i);
        ext.abilities.push(state);
        let k = ext.abilities.len() - 1;
        let at_deploy = match spec.trigger {
            Trigger::FromDeploy => true,
            Trigger::AfterPlaceCommand => rules::PLACE_COMMAND_IS_DEPLOY,
            Trigger::WhileAlive => spec.cooldown == 0 || !rules::WHILE_ALIVE_COOLDOWN_REFIRES,
            _ => false,
        };
        if at_deploy {
            self.try_start(i, k);
        }
        k
    }

    /// Start ability `k` of unit `i` if it may start now: not active or winding up, a charge left, cooled down, and
    /// the unit alive (dead units only start OnDeath abilities, and SimulatePlayerInputOnDeath ones while
    /// rules::SIMULATE_PLAYER_INPUT_ON_DEATH holds). With a PreActivationDelayTime it winds up first. Returns whether
    /// it started or began winding up.
    pub(super) fn try_start(&mut self, i: usize, k: usize) -> bool {
        let now = self.tick;
        let alive = self.troops[i].alive;
        let a = self.state(i, k);
        let spec = a.spec.clone();
        if a.active || a.starts_at.is_some() || !a.has_charges() || now < a.ready_at {
            return false;
        }
        let dead_ok = spec.trigger == Trigger::OnDeath
            || (rules::SIMULATE_PLAYER_INPUT_ON_DEATH && spec.input_on_death && spec.trigger == Trigger::PlayerInput);
        if !alive && (!dead_ok || spec.dont_activate_when_dead) {
            return false;
        }
        if spec.pre_delay > 0 {
            a.starts_at = Some(now + spec.pre_delay);
            self.dispatch(i, k, Phase::Windup);
        } else {
            self.start_ability(i, k);
        }
        true
    }

    /// Start it now, whatever its trigger (charges are still counted).
    pub(super) fn start_ability(&mut self, i: usize, k: usize) {
        let (now, deployed) = (self.tick, self.housing_deployed);
        let a = self.state(i, k);
        let spec = a.spec.clone();
        a.active = true;
        a.starts_at = None;
        a.activations += 1;
        a.since = now;
        a.ends_at = match spec.duration {
            Duration::Instant => now,
            Duration::For(t) => now + t,
            Duration::UntilCriteria | Duration::Unlimited => i64::MAX,
        };
        a.ready_at = now + spec.cooldown;
        a.hits = 0;
        a.received = 0;
        a.deployed_base = deployed;
        let unit = self.troops[i].spec.name.clone();
        self.events.push(Event::Ability { tick: now, unit, ability: spec.name.clone(), id: i, ended: false });
        self.dispatch(i, k, Phase::Start);
        if spec.duration == Duration::Instant {
            self.end_ability(i, k);
        }
    }

    /// End it now (a no-op when it is not active): End effects, then spells bound to it and its on-hit changes go.
    pub(super) fn end_ability(&mut self, i: usize, k: usize) {
        let now = self.tick;
        let a = self.state(i, k);
        if !a.active {
            return;
        }
        a.active = false;
        let name = a.spec.name.clone();
        let unit = self.troops[i].spec.name.clone();
        self.events.push(Event::Ability { tick: now, unit, ability: name, id: i, ended: true });
        self.dispatch(i, k, Phase::End);
        self.areas.retain(|a| a.bound != Some((i, k)));
        if let Some(e) = self.troops[i].ext.as_mut() {
            e.status.on_hit.retain(|h| h.ability != Some(k));
        }
    }

    /// Start every ability of unit `i` whose trigger matches (for triggers a track detects).
    #[allow(dead_code)] // for the track files
    pub(super) fn fire_where(&mut self, i: usize, matches: impl Fn(&Trigger) -> bool) {
        for k in 0..self.ability_count(i) {
            if matches(&self.ability_spec(i, k).trigger) {
                self.try_start(i, k);
            }
        }
    }

    /// The unit became targetable (a Battle Drill surfacing): ActiveOnBecomingTargetable abilities start.
    #[allow(dead_code)] // for the track files
    pub(super) fn fire_on_becoming_targetable(&mut self, i: usize) {
        self.fire_where(i, |t| *t == Trigger::OnBecomingTargetable);
    }

    /// Whether no other attacking unit stands within `radius` of unit `i`; its own followers do not count unless
    /// rules::ALONE_COUNTS_ALL_ATTACKERS.
    pub(super) fn alone(&self, i: usize, radius: i64) -> bool {
        let pos = self.troops[i].pos;
        !self
            .troops
            .iter()
            .enumerate()
            .any(|(u, t)| u != i && t.alive && dist2(pos, t.pos) <= radius * radius && (rules::ALONE_COUNTS_ALL_ATTACKERS || !self.follows(u, i)))
    }

    /// Whether unit `u` follows unit `i`: its pet, a unit it summoned, or (two steps at most) a unit its pet or summon
    /// brought (the Phoenix's egg).
    pub(super) fn follows(&self, u: usize, i: usize) -> bool {
        let up = |x: usize| self.troops[x].ext.as_ref().and_then(|e| e.master());
        match up(u) {
            Some(m) if m == i => true,
            Some(m) => up(m) == Some(i),
            None => false,
        }
    }

    /// Once a tick, before units act: wind-ups that finish, time and housing ends, alone checks, and the triggers
    /// polled by time (WhileAlive with a cooldown, AfterTime, AfterFriendlyHousingDied).
    pub(super) fn abilities_tick(&mut self) {
        let (now, end) = (self.tick, self.troops.len());
        let mut at = None;
        while let Some(i) = self.next_ext(at, end) {
            at = Some(i);
            let alive = self.troops[i].alive;
            for k in 0..self.ability_count(i) {
                let a = &self.troops[i].ext.as_ref().unwrap().abilities[k];
                if let Some(t) = a.starts_at {
                    if now >= t {
                        self.start_ability(i, k);
                    }
                    continue;
                }
                let (spec, active, ends_at, ready_at, activations, base, deployed_base) =
                    (a.spec.clone(), a.active, a.ends_at, a.ready_at, a.activations, a.housing_died_base, a.deployed_base);
                if active {
                    let housing = spec.end_after_housing_deployed > 0 && self.housing_deployed - deployed_base >= spec.end_after_housing_deployed;
                    let crowded = spec.trigger == Trigger::WhileAlone && alive && {
                        let r = if spec.not_alone_radius > 0 { spec.not_alone_radius } else { spec.alone_radius };
                        !self.alone(i, r)
                    };
                    if now >= ends_at || housing || crowded {
                        self.end_ability(i, k);
                    }
                    continue;
                }
                if !alive {
                    continue;
                }
                match spec.trigger {
                    Trigger::WhileAlive if spec.cooldown > 0 && rules::WHILE_ALIVE_COOLDOWN_REFIRES && now >= ready_at => {
                        self.try_start(i, k);
                    }
                    Trigger::WhileAlone if self.alone(i, spec.alone_radius) => {
                        self.try_start(i, k);
                    }
                    Trigger::AfterTime(_) if activations == 0 && now >= ready_at => {
                        self.try_start(i, k);
                    }
                    Trigger::AfterFriendlyHousingDied(h) if self.housing_died - base >= h => {
                        self.state(i, k).housing_died_base += h;
                        self.try_start(i, k);
                    }
                    _ => {}
                }
            }
        }
    }

    /// After unit `i` attacked `target` (core counters, then the hits track's on_hit).
    pub(super) fn after_attack(&mut self, i: usize, target: Target) {
        for k in 0..self.ability_count(i) {
            let a = self.state(i, k);
            a.total_hits += 1;
            let spec = a.spec.clone();
            if a.active {
                a.hits += 1;
                if spec.end_after_hits > 0 && a.hits >= spec.end_after_hits {
                    self.end_ability(i, k);
                    continue;
                }
            }
            let total = self.state(i, k).total_hits;
            if let Trigger::AfterNumHits(n) = spec.trigger {
                if total % n == 0 {
                    self.try_start(i, k);
                }
            }
        }
        self.on_hit(i, target);
    }

    /// Unit `i` took `damage` (after shields) and lived: AfterTakingDamage (a start for each full amount taken, while
    /// starts succeed, so one big hit can start an instant ability several times; the remainder carries over),
    /// received-hit counts (rules::RECEIVED_HITS_SKIP_POISON) for AfterReceivedHits and DeactivateAfterNumReceivedHits.
    pub(super) fn took_damage(&mut self, i: usize, damage: i64, source: Source) {
        let counts = !(rules::RECEIVED_HITS_SKIP_POISON && matches!(source, Source::Poison | Source::Own));
        for k in 0..self.ability_count(i) {
            let a = self.state(i, k);
            let spec = a.spec.clone();
            if counts {
                a.total_received += 1;
                if a.active {
                    a.received += 1;
                    if spec.end_after_received_hits > 0 && a.received >= spec.end_after_received_hits {
                        self.end_ability(i, k);
                        continue;
                    }
                }
            }
            match spec.trigger {
                Trigger::AfterTakingDamage(x) => {
                    self.state(i, k).damage_taken += damage.max(0);
                    while self.state(i, k).damage_taken >= x {
                        self.state(i, k).damage_taken -= x;
                        if !self.try_start(i, k) {
                            break;
                        }
                    }
                }
                Trigger::AfterReceivedHits(n) if counts && self.state(i, k).total_received % n == 0 => {
                    self.try_start(i, k);
                }
                _ => {}
            }
        }
    }

    /// Unit `t` died (any attacking unit, while extended units exist): its active abilities end
    /// (rules::ABILITIES_END_AT_DEATH or DeactivateOnDeath), OnDeath abilities start (and unused
    /// SimulatePlayerInputOnDeath ones, only under rules::SIMULATE_PLAYER_INPUT_ON_DEATH), auras of abilities started by
    /// the death stay where it fell; units it was master or owner of get OnMasterDeath / DeactivateAfterMasterDies and
    /// the pets track's master_died; then the siege, hero and summons tracks hear of it.
    pub(super) fn on_death(&mut self, t: usize) {
        let kind = self.troops[t].kind().cloned();
        if kind.is_some() {
            for k in 0..self.ability_count(t) {
                let spec = self.ability_spec(t, k);
                if rules::ABILITIES_END_AT_DEATH || spec.end_on_death {
                    self.state(t, k).starts_at = None;
                    self.end_ability(t, k);
                }
            }
            for k in 0..self.ability_count(t) {
                let spec = self.ability_spec(t, k);
                let unused = self.state(t, k).activations == 0;
                let input = rules::SIMULATE_PLAYER_INPUT_ON_DEATH && spec.input_on_death && spec.trigger == Trigger::PlayerInput && unused;
                if spec.trigger == Trigger::OnDeath || input {
                    self.try_start(t, k);
                }
            }
        }
        let (end, mut at) = (self.troops.len(), None);
        while let Some(u) = self.next_ext(at, end) {
            at = Some(u);
            if u == t || !self.troops[u].alive || self.troops[u].ext.as_ref().and_then(|e| e.master()) != Some(t) {
                continue;
            }
            for k in 0..self.ability_count(u) {
                let spec = self.ability_spec(u, k);
                if spec.trigger == Trigger::OnMasterDeath {
                    self.try_start(u, k);
                } else if spec.end_when_master_dies {
                    self.end_ability(u, k);
                }
            }
            if matches!(self.troops[u].kind(), Some(UnitKind::Pet { .. })) {
                self.master_died(u, t);
            }
        }
        match kind {
            Some(UnitKind::Siege { .. }) => self.siege_destroyed(t),
            Some(UnitKind::Hero { .. }) => self.hero_died(t),
            _ => {}
        }
        if kind.is_some() {
            self.unit_died(t);
        }
    }

    /// Hand an ability's effects to the core and the tracks (see the module doc).
    fn dispatch(&mut self, i: usize, k: usize, phase: Phase) {
        let spec = self.ability_spec(i, k);
        if phase == Phase::Start {
            for column in spec.unmodelled() {
                self.not_simulated(format!("ability {} {column}", spec.name));
            }
            let d = &spec.delivery;
            if let Some((name, level)) = &d.self_spell {
                match self.armory.spell(name, *level).cloned() {
                    Some(s) => self.cast_owned(s, i, None, false),
                    None => self.not_simulated(format!("spell {name} of ability {} (not resolved)", spec.name)),
                }
            }
            if let Some((name, level)) = &d.aura_spell {
                match self.armory.spell(name, *level).cloned() {
                    Some(s) => self.cast_owned(s, i, Some(k), true),
                    None => self.not_simulated(format!("aura {name} of ability {} (not resolved)", spec.name)),
                }
            }
            if let Some((name, level)) = &d.cast_spell {
                match (self.armory.spell(name, *level).cloned(), self.cast_spell_target(i, k)) {
                    (Some(s), Some(at)) => {
                        let now = self.tick;
                        self.cast_attack(s, at, now, None);
                        if let Some(a) = self.areas.last_mut() {
                            a.owner = Some(i);
                        }
                    }
                    (None, _) => self.not_simulated(format!("spell {name} of ability {} (not resolved)", spec.name)),
                    (_, None) => {}
                }
            }
        }
        // Pet placeholders whose behaviour is the pet's own columns (rules::PET_PLACEHOLDERS_CARRIED_BY_ROW) are simulated,
        // and the Lavaloon's ("When its bombs explode they also spawn Lavaloon Pups") is the summons track's
        // bomb_on_the_move.
        let carried = rules::PET_PLACEHOLDERS_CARRIED_BY_ROW && rules::ROW_CARRIED_PLACEHOLDERS.contains(&spec.name.as_str());
        if spec.placeholder && phase == Phase::Start && !carried && !self.bombs_on_the_move(i) {
            let unit = self.troops[i].spec.name.clone();
            self.not_simulated(format!("{unit} ability {} (IsPlaceholder: behaviour in client code)", spec.name));
        }
        if spec.has_status() {
            self.status_effect(i, k, phase);
        }
        if spec.has_hits() {
            self.hits_effect(i, k, phase);
        }
        if spec.has_strike() {
            self.strike_effect(i, k, phase);
        }
        if spec.has_summons() {
            self.summons_effect(i, k, phase);
        }
        if spec.has_master_effect() {
            self.pets_effect(i, k, phase);
        }
    }

    /// Whether an extended unit may attack now (Status::no_attack_until).
    pub(super) fn can_attack(&self, i: usize) -> bool {
        self.troops[i].ext.as_ref().is_none_or(|e| self.tick >= e.status.no_attack_until)
    }

    /// Whether an extended unit may turn to fight defending units (rules::DISABLE_RETARGETING_SKIPS_DEFENDERS).
    pub(super) fn may_fight_defenders(&self, i: usize) -> bool {
        !rules::DISABLE_RETARGETING_SKIPS_DEFENDERS || self.troops[i].ext.as_ref().is_none_or(|e| self.tick >= e.status.no_retarget_until)
    }

    /// An extended unit's turn before the usual troop logic: frozen units do nothing; otherwise its kind's track may
    /// take the turn (returns true when it did).
    pub(super) fn special_behaviour(&mut self, i: usize) -> bool {
        let ext = self.troops[i].ext.as_ref().unwrap();
        if self.tick < ext.status.frozen_until {
            return true;
        }
        if self.troops[i].spec.bunker && !matches!(ext.kind, UnitKind::Siege { .. }) {
            return self.bunker_behaviour(i);
        }
        match ext.kind {
            UnitKind::Hero { .. } => self.hero_behaviour(i),
            UnitKind::Pet { .. } => self.pet_behaviour(i),
            UnitKind::Siege { .. } => self.siege_behaviour(i),
            UnitKind::Summon { .. } => self.summon_behaviour(i),
            UnitKind::Troop | UnitKind::Cc => self.troop_row_turn(i),
        }
    }

    /// Per-tick upkeep the core owns: summons whose time is up go, and poison on defending units ticks.
    pub(super) fn periodic_tick(&mut self) {
        let (now, end) = (self.tick, self.troops.len());
        let mut at = None;
        while let Some(i) = self.next_ext(at, end) {
            at = Some(i);
            if let Some(UnitKind::Summon { expires: Some(t), .. }) = self.troops[i].kind() {
                if now >= *t && self.troops[i].alive {
                    self.kill_troop(i, false);
                }
            }
        }
        if self.fx_until > now {
            for d in 0..self.defenders.len() {
                let p = self.defenders[d].fx.poison.at(now);
                if p > 0 && self.defenders[d].alive {
                    self.damage_defender(d, p);
                }
            }
        }
    }

    /// Poison a defending unit: `per_tick` hundredths every tick until `until` (the stronger poison wins).
    #[allow(dead_code)] // for the track files
    pub(super) fn poison_defender(&mut self, d: usize, per_tick: i64, until: i64) {
        let now = self.tick;
        self.defenders[d].fx.poison.raise(per_tick, until, now);
        self.fx_until = self.fx_until.max(until);
    }

    /// Auras move with their owner. One whose ability ended goes; one whose owner died stays where it fell while its
    /// ability lasts (an ability started by the death), and goes when it has no ability.
    pub(super) fn move_auras(&mut self) {
        let mut areas = std::mem::take(&mut self.areas);
        areas.retain_mut(|a| {
            let Some(o) = a.owner.filter(|_| a.follow) else { return true };
            match a.bound {
                Some((u, k)) if !self.ability_active(u, k) => return false,
                None if !self.troops[o].alive => return false,
                _ => {}
            }
            if rules::AURA_FOLLOWS_OWNER && self.troops[o].alive {
                a.center = self.troops[o].pos;
            }
            true
        });
        areas.append(&mut self.areas);
        self.areas = areas;
    }

    /// One pulse of an attacking spell, handed to the tracks by what the spell does.
    pub(super) fn pulse_attack(&mut self, area: &Area) {
        let s = area.spell.clone();
        if s.hits_buildings() {
            self.spell_on_buildings(area);
        }
        if s.hits_defenders() {
            self.spell_on_defenders(area);
        }
        if s.helps_attackers() {
            self.spell_on_troops(area);
        }
        if s.moves_units() {
            self.spell_summons(area);
        }
        if !(s.hits_buildings() || s.hits_defenders() || s.helps_attackers() || s.moves_units()) {
            self.not_simulated(format!("spell {} (no effect the tracks know)", s.name));
        }
    }

    /// Attacking projectiles that are due land through the hits track.
    pub(super) fn land_missiles(&mut self) {
        let now = self.tick;
        let (due, rest): (Vec<Missile>, Vec<Missile>) = std::mem::take(&mut self.missiles).into_iter().partition(|m| m.lands <= now);
        self.missiles = rest;
        for m in due {
            self.land_missile(m);
        }
    }

    /// Fire an attacking projectile.
    #[allow(dead_code)] // for the track files
    pub(super) fn launch(&mut self, m: Missile) {
        self.missiles.push(m);
    }

    /// Standing, revealed buildings whose solid base is within `radius` of `at` (walls included).
    pub(super) fn buildings_within(&self, at: Pos, radius: i64) -> Vec<usize> {
        (0..self.buildings.len())
            .filter(|&k| {
                let b = &self.buildings[k];
                b.alive && b.revealed && b.solid.dist2_to(at) <= radius * radius
            })
            .collect()
    }

    /// Defending units in play within `radius` of `at`, flyers when `air`, walkers when `ground`.
    #[allow(dead_code)] // for the track files
    pub(super) fn defenders_within(&self, at: Pos, radius: i64, ground: bool, air: bool) -> Vec<usize> {
        let now = self.tick;
        (0..self.defenders.len())
            .filter(|&d| {
                let df = &self.defenders[d];
                df.in_play(now) && (if df.spec.flying { air } else { ground }) && dist2(at, df.pos) <= radius * radius
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A loop over extended units visits each unit that existed when it started once, in index order, even when units
    /// gain an extension (before or after the current one) or come onto the field meanwhile.
    #[test]
    fn the_extended_unit_walk_survives_units_joining() {
        let data = GameData::from_value(json!({
            "buildings": {}, "traps": {},
            "troops": { "T": { "levels": [{ "Hitpoints": 100, "HousingSpace": 1, "Speed": 100 }] } }
        }))
        .unwrap();
        let layout: Layout = serde_json::from_value(json!({ "name": "t", "buildings": [] })).unwrap();
        let mut b = Battle::new(&data, &layout).unwrap();
        b.schedule(&data, &Plan { deploys: vec![Deploy { tick: 0, troop: "T".into(), level: None, count: 4, x: 1.0, y: 1.0 }], ..Plan::default() })
            .unwrap();
        b.step();
        b.ensure_ext(2);
        let (end, mut at, mut seen) = (b.troops.len(), None, Vec::new());
        while let Some(i) = b.next_ext(at, end) {
            at = Some(i);
            seen.push(i);
            if i == 2 {
                // A unit before (skipped this time), one after (visited), and a new one (index 4, not visited).
                b.ensure_ext(0);
                b.ensure_ext(3);
                let spec = b.troops[0].spec.clone();
                b.spawn_unit(spec, Pos { x: 0, y: 0 }, Some(UnitKind::Cc), &[]);
            }
        }
        assert_eq!(seen, vec![2, 3]);
        assert_eq!(b.ext_units(), &[0, 2, 3, 4]);
    }
}
