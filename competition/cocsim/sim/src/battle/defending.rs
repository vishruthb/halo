//! Defending track: what defending units (Clan Castle troops, heroes on their banners, Town Hall guardians, and the
//! units they put down) do besides walking and hitting, from the same columns the attacking side reads:
//!
//! - SpecialAbilities (DefenderSpec::ability_support says which run): from the moment the unit comes, while alone,
//!   on death and after the home building falls; their damage, attack speed, speed, range and projectile boosts,
//!   on-hit poison, SelfSpell (cast as a defensive area: the Ice Golem's freeze, the Smasher's rage) and ends.
//! - PreferHeroes and HeroDamageMultiplier (the Headhunter), FrostOnHit (Ice Golem, Ice Hound and its pups).
//! - Units put down: SummonTroop (a Witch's skeletons), BunkerTroops (a Furnace's firemites, with its wear),
//!   SecondaryTroop where it falls (hound pups) or, with SpawnOnAttack, when its last attack is made (Meteor Golem),
//!   AttackCount (a spent Firemite goes), SpawnIdle.
//! - Defensive areas that freeze attacking units and rage defending ones (pulse_areas calls area_on_units).
//! - Clan Castle troops jumping walls (ENABLE_DEFENDING_ALLIANCE_TROOP_JUMP).
//!
//! The readings behind each are in rules.rs under "defending_units hypotheses".

use super::*;
use crate::ability::{Duration, Trigger};
use crate::spec::DefenderAbility;

/// Defender tags (Defender::tags) for a defensive Rage's boosts: extra damage percent (heroes' share applied), the
/// spell's SpeedBoost (raw, rules::spell_speed_boost) and its AttackSpeedBoost percent.
const RAGE_DAMAGE: &str = "defending.rage_damage";
const RAGE_SPEED: &str = "defending.rage_speed";
const RAGE_ATTACK_SPEED: &str = "defending.rage_attack_speed";

/// One ability on a defending unit.
#[derive(Clone, Debug)]
pub(super) struct DefAbility {
    pub spec: DefenderAbility,
    pub active: bool,
    /// First tick it is over by time (i64::MAX: not by time).
    pub ends_at: i64,
    pub activations: i64,
    /// Attacks made while active (DeactivateAfterNumberOfHits).
    pub hits: i64,
}

/// Defending-track state of a defending unit whose spec needs it (DefenderSpec::extended).
#[derive(Clone, Debug, Default)]
pub(super) struct DefenderExt {
    pub abilities: Vec<DefAbility>,
    /// Attacks it has made (AttackCount).
    pub attacks: i64,
    /// Tick of its next row summon; None until it comes.
    pub next_summon: Option<i64>,
    /// Bunker troops it has put down.
    pub bunkered: i64,
    /// The building it lives in (a guardian's Town Hall, a Clan Castle troop's castle), and whether it has fallen.
    pub home: Option<usize>,
    pub home_fell: bool,
}

impl DefenderExt {
    pub(super) fn new(spec: &DefenderSpec) -> Self {
        DefenderExt {
            abilities: spec.abilities.iter().map(|a| DefAbility { spec: a.clone(), active: false, ends_at: 0, activations: 0, hits: 0 }).collect(),
            ..DefenderExt::default()
        }
    }
}

/// Stat changes a defending unit's active abilities and the defensive Rage on it make now.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Boosts {
    /// Extra damage percent (abilities' BoostDamagePercentage plus Rage, rules::DAMAGE_BOOSTS_ADD).
    pub damage_pct: i64,
    /// Attack speed change percent (positive faster).
    pub attack_speed_pct: i64,
    /// Attack range override in position units (0: none).
    pub range: i64,
    /// Projectile speed override (None: the weapon's).
    pub projectile_speed: Option<i64>,
}

impl Battle {
    fn def_ext(&mut self, d: usize) -> &mut DefenderExt {
        self.defenders[d].ext.as_mut().expect("a defending unit with the defending track's state")
    }

    /// Once a tick for an extended defending unit in play, before it acts: abilities that end by time or by company,
    /// and those that start when it comes, while alone or after its home building fell.
    pub(super) fn defender_upkeep(&mut self, d: usize) {
        let now = self.tick;
        for k in 0..self.def_ext(d).abilities.len() {
            let a = &self.def_ext(d).abilities[k];
            let (spec, active, ends_at, activations) = (a.spec.spec.clone(), a.active, a.ends_at, a.activations);
            if active {
                let crowded = spec.trigger == Trigger::WhileAlone && {
                    let r = if spec.not_alone_radius > 0 { spec.not_alone_radius } else { spec.alone_radius };
                    !self.defender_alone(d, r)
                };
                if now >= ends_at || crowded {
                    self.def_ext(d).abilities[k].active = false;
                }
                continue;
            }
            let start = match spec.trigger {
                Trigger::FromDeploy | Trigger::WhileAlive => activations == 0,
                Trigger::WhileAlone => self.defender_alone(d, spec.alone_radius),
                Trigger::AfterHomeBuildingDies => activations == 0 && self.def_ext(d).home_fell,
                _ => false,
            };
            if start {
                self.start_defender_ability(d, k);
            }
        }
    }

    /// No other defending unit in play within `radius` of unit `d`; units it put down do not count unless
    /// rules::ALONE_COUNTS_ALL_ATTACKERS (read for both sides).
    fn defender_alone(&self, d: usize, radius: i64) -> bool {
        let (now, pos) = (self.tick, self.defenders[d].pos);
        !self.defenders.iter().enumerate().any(|(u, o)| {
            u != d && o.alive && o.in_play(now) && dist2(pos, o.pos) <= radius * radius && (rules::ALONE_COUNTS_ALL_ATTACKERS || o.owner != Some(d))
        })
    }

    fn start_defender_ability(&mut self, d: usize, k: usize) {
        let now = self.tick;
        let a = &mut self.def_ext(d).abilities[k];
        let spec = a.spec.clone();
        if spec.spec.max_activations > 0 && a.activations >= spec.spec.max_activations {
            return;
        }
        a.activations += 1;
        a.hits = 0;
        a.ends_at = match spec.spec.duration {
            Duration::Instant => now,
            Duration::For(t) => now + t,
            Duration::UntilCriteria | Duration::Unlimited => i64::MAX,
        };
        a.active = a.ends_at > now;
        let ends_at = a.ends_at;
        let pos = self.defenders[d].pos;
        if let Some(spell) = spec.self_spell {
            self.cast(spell, pos, now);
        }
        let df = &mut self.defenders[d];
        if spec.spec.heal.on_activation > 0 && df.alive {
            df.hp = (df.hp + spec.spec.heal.on_activation).min(df.spec.hp);
        }
        if spec.spec.stats.invisible || spec.spec.stats.untargetable {
            df.fx.untargetable_until = df.fx.untargetable_until.max(ends_at);
        }
    }

    /// What its active abilities and a defensive Rage add to defending unit `d` now.
    pub(super) fn defender_boosts(&self, d: usize) -> Boosts {
        let df = &self.defenders[d];
        let now = self.tick;
        let tag = |key: &str| df.tags.iter().find(|(k, _)| *k == key).map_or(0, |(_, t)| t.at(now));
        let mut b = Boosts { damage_pct: tag(RAGE_DAMAGE), attack_speed_pct: tag(RAGE_ATTACK_SPEED), ..Boosts::default() };
        let Some(e) = df.ext.as_ref() else { return b };
        let (mut damage, mut attack_speed) = (0, 0);
        for a in e.abilities.iter().filter(|a| a.active) {
            let s = &a.spec.spec.stats;
            damage = damage.max(s.damage_pct);
            attack_speed = attack_speed.max(s.attack_speed_pct);
            b.range = b.range.max(s.range);
            if b.projectile_speed.is_none() {
                b.projectile_speed = a.spec.projectile_speed;
            }
        }
        b.damage_pct = if rules::DAMAGE_BOOSTS_ADD { b.damage_pct + damage } else { (100 + b.damage_pct) * (100 + damage) / 100 - 100 };
        b.attack_speed_pct += attack_speed;
        b
    }

    /// Movement speed of defending unit `d` now: its Speed, plus the larger of its abilities' SpeedBoost
    /// (rules::ability_speed_boost) and a defensive Rage's (rules::spell_speed_boost), as for an attacking unit
    /// (rules::movement_boost), then slows.
    pub(super) fn defender_speed(&self, d: usize) -> i64 {
        let (df, now) = (&self.defenders[d], self.tick);
        let mut v = df.spec.speed;
        if v > 0 && (df.ext.is_some() || !df.tags.is_empty()) {
            let ability =
                df.ext.as_ref().map_or(0, |e| e.abilities.iter().filter(|a| a.active).map(|a| a.spec.spec.stats.speed_boost).max().unwrap_or(0));
            let spell = df.tags.iter().find(|(k, _)| *k == RAGE_SPEED).map_or(0, |(_, t)| t.at(now));
            v += rules::speed(rules::movement_boost(rules::spell_speed_boost(spell), rules::ability_speed_boost(ability)));
        }
        slowed(v.max(0), df.fx.slow.at(now))
    }

    /// Damage a defending unit's shot does to attacking unit `t`: HeroDamageMultiplier percent on a hero
    /// (rules::DEFENSE_HERO_DAMAGE_MULTIPLIER).
    pub(super) fn defender_hit_damage(&self, d: usize, t: usize, damage: i64) -> i64 {
        self.hero_scaled(t, damage, self.defenders[d].spec.hero_damage_pct)
    }

    /// What a defending unit's hit does to attacking unit `t` besides damage: its row's frost, its abilities' poison.
    pub(super) fn defender_on_hit(&mut self, d: usize, t: usize) {
        if !self.troops[t].alive {
            return;
        }
        let now = self.tick;
        if let Some((pct, ticks)) = self.defenders[d].spec.frost {
            self.frost_troop(t, pct, now + ticks);
        }
        let poison = self.defenders[d].ext.as_ref().and_then(|e| e.abilities.iter().filter(|a| a.active).find_map(|a| a.spec.poison));
        if let Some(p) = poison.filter(|_| rules::POISON_ON_HIT_AS_ITS_SPELL) {
            let per_tick = self.hero_scaled(t, p.per_tick, p.hero_pct);
            let tr = &mut self.troops[t];
            tr.poison_until = now + p.duration;
            tr.poison_per_tick = per_tick;
            tr.slow_until = now + p.duration;
            tr.speed_pct = p.speed_pct.min(0);
            tr.attack_speed_pct = p.attack_speed_pct.min(0);
        }
    }

    /// Slow attacking unit `t` by `pct` percent until `until`, keeping a stronger frost (Status::frost); a full frost
    /// freezes it instead (rules::FULL_FROST_FREEZES).
    fn frost_troop(&mut self, t: usize, pct: i64, until: i64) {
        let now = self.tick;
        let st = &mut self.ensure_ext(t).status;
        if rules::FULL_FROST_FREEZES && pct >= 100 {
            st.frozen_until = st.frozen_until.max(until);
        } else {
            st.frost.raise(pct, until, now);
        }
    }

    /// Unit `d` attacked: abilities that end after a number of hits, then AttackCount.
    pub(super) fn defender_attacked(&mut self, d: usize) {
        let e = self.def_ext(d);
        e.attacks += 1;
        for a in e.abilities.iter_mut().filter(|a| a.active) {
            a.hits += 1;
            if a.spec.spec.end_after_hits > 0 && a.hits >= a.spec.spec.end_after_hits {
                a.active = false;
            }
        }
        let n = self.defenders[d].spec.attack_count;
        if n > 0 && self.def_ext(d).attacks >= n {
            self.spend_defender(d);
        }
    }

    /// A defending unit has made its last attack (AttackCount): with SpawnOnAttack its SecondaryTroop takes its place
    /// with its share of hit points (rules::SPAWN_ON_ATTACK_REPLACES); it leaves the field.
    fn spend_defender(&mut self, d: usize) {
        let spec = self.defenders[d].spec.clone();
        match spec.spawns.secondary.as_ref() {
            Some(s) if s.on_attack && rules::SPAWN_ON_ATTACK_REPLACES => {
                let (hp, pos) = (self.defenders[d].hp.max(0), self.defenders[d].pos);
                for k in 0..s.count {
                    let at = Self::spawn_spot(pos, k, s.count, s.dist, s.scatter);
                    let u = self.put_defender(s.unit.clone(), at, d);
                    if s.unit.inherit_health {
                        let full = self.defenders[u].spec.hp;
                        self.defenders[u].hp = (full * hp / spec.hp.max(1)).max(1);
                    }
                }
                let df = &mut self.defenders[d];
                df.alive = false;
                self.events.push(Event::DefenderDied { tick: self.tick, unit: spec.name.clone(), id: d });
            }
            _ => {
                let hp = self.defenders[d].hp;
                self.damage_defender(d, hp.max(1));
            }
        }
    }

    /// Defending unit `d` has fallen at `pos`: its OnDeath abilities, its SecondaryTroop.
    pub(super) fn defender_fell(&mut self, d: usize, pos: Pos) {
        for k in 0..self.def_ext(d).abilities.len() {
            let a = &mut self.def_ext(d).abilities[k];
            a.active = false;
            if a.spec.spec.trigger == Trigger::OnDeath {
                self.start_defender_ability(d, k);
            }
        }
        let spec = self.defenders[d].spec.clone();
        if let Some(s) =
            spec.spawns.secondary.as_ref().filter(|s| rules::SECONDARY_TROOPS_ON_DEATH && !(s.on_attack && rules::SPAWN_ON_ATTACK_REPLACES))
        {
            for k in 0..s.count {
                self.put_defender(s.unit.clone(), Self::spawn_spot(pos, k, s.count, s.dist, s.scatter), d);
            }
        }
    }

    /// Where the `k`-th of `n` units put down `dist` from `pos` goes: evenly on a ring, or scattered
    /// (rules::scatter_offset) when RandomizeSecSpawnDist.
    fn spawn_spot(pos: Pos, k: usize, n: usize, dist: i64, scatter: bool) -> Pos {
        let (dx, dy) = if scatter {
            rules::scatter_offset(k, n, dist)
        } else {
            let a = std::f64::consts::TAU * k as f64 / n.max(1) as f64;
            ((dist as f64 * a.cos()).round() as i64, (dist as f64 * a.sin()).round() as i64)
        };
        Pos { x: pos.x + dx, y: pos.y + dy }
    }

    /// Put down a defending unit for defending unit `owner`, in play at once. Units a Clan Castle troop puts down are
    /// Clan Castle troops too and jump walls as it does (rules::DEFENDING_SPAWNS_ARE_ALLIANCE_TROOPS).
    fn put_defender(&mut self, spec: Arc<DefenderSpec>, pos: Pos, owner: usize) -> usize {
        let mut df = Defender::new(spec, pos, Some(self.tick));
        df.owner = Some(owner);
        if rules::DEFENDING_SPAWNS_ARE_ALLIANCE_TROOPS {
            df.role = self.defenders[owner].role;
            df.jumps = self.defenders[owner].jumps;
        }
        self.defenders.push(df);
        self.defenders.len() - 1
    }

    /// An extended defending unit's turn before it fights: a bunker wears down and puts its troops down (and does
    /// nothing else); a summoner puts its row's summons down when due. True when the turn is taken.
    pub(super) fn defender_turn(&mut self, d: usize) -> bool {
        let spec = self.defenders[d].spec.clone();
        let came = self.defenders[d].appears.unwrap_or(self.tick);
        let since = self.tick - came;
        if !spec.spawns.bunker.is_empty() && rules::BUNKERS_ARE_ANY_UNIT {
            let s = &spec.spawns;
            if rules::LOSE_HP_OVER_TIME {
                let wear = rules::bunker_wear(spec.hp, s.bunker_wear, since);
                if wear > 0 {
                    self.damage_defender(d, wear);
                }
            }
            if self.defenders[d].alive && since >= s.bunker_idle + self.def_ext(d).bunkered * s.bunker_every {
                let mut k = self.def_ext(d).bunkered;
                let next = s.bunker.iter().find_map(|(u, n)| {
                    if k < *n {
                        Some(u.clone())
                    } else {
                        k -= n;
                        None
                    }
                });
                if let Some(u) = next {
                    self.def_ext(d).bunkered += 1;
                    let pos = self.defenders[d].pos;
                    self.put_defender(u, pos, d);
                }
            }
            return true;
        }
        if let Some(s) = spec.spawns.summon.as_ref().filter(|_| rules::PET_ROW_SUMMONS_ON_COOLDOWN) {
            let due = *self.def_ext(d).next_summon.get_or_insert(came + s.delay);
            if self.tick >= due {
                self.def_ext(d).next_summon = Some(self.tick + s.cooldown);
                let alive = self.defenders.iter().filter(|o| o.alive && o.owner == Some(d) && Arc::ptr_eq(&o.spec, &s.unit)).count() as i64;
                let n = if s.limit > 0 { s.count.min(s.limit - alive) } else { s.count };
                let pos = self.defenders[d].pos;
                for k in 0..n.max(0) {
                    self.put_defender(s.unit.clone(), Self::spawn_spot(pos, k as usize, n as usize, s.dist, false), d);
                }
            }
        }
        false
    }

    /// A defensive area's pulse on the attacking units inside it (freeze) and on the defending units inside it (Rage).
    /// `troops` are the attacking units the pulse reaches.
    pub(super) fn area_on_units(&mut self, s: &SpellSpec, center: Pos, troops: &[usize]) {
        let now = self.tick;
        if s.freeze > 0 {
            for &t in troops {
                let until = now + rules::freeze_ticks(s.freeze, s.freeze_outer, isqrt(dist2(center, self.troops[t].pos)), s.radius);
                if s.freeze_pct > 0 && rules::FREEZE_PERCENT_SLOWS {
                    self.frost_troop(t, s.freeze_pct, until);
                } else {
                    let st = &mut self.ensure_ext(t).status;
                    st.frozen_until = st.frozen_until.max(until);
                }
            }
        }
        let speed_up = s.speed_pct > 0 || s.speed_pct2 > 0;
        if !rules::DEFENSIVE_RAGE_BOOSTS_DEFENDING_UNITS || !(s.damage_boost_pct > 0 || speed_up || s.attack_speed_pct > 0) {
            return;
        }
        let globals = self.globals();
        let hero_damage = globals.int("HERO_RAGE_MULTIPLIER").unwrap_or(rules::DEFAULT_HERO_RAGE_MULTIPLIER);
        let hero_speed = globals.int("HERO_RAGE_SPEED_MULTIPLIER").unwrap_or(rules::DEFAULT_HERO_RAGE_SPEED_MULTIPLIER);
        let until = now + rules::spell_hold(s.linger, s.interval);
        for df in self.defenders.iter_mut() {
            if !df.alive || !df.in_play(now) || dist2(center, df.pos) > s.radius * s.radius || !(if df.spec.flying { s.air } else { s.ground }) {
                continue;
            }
            let hero = df.role == DefenderRole::Hero;
            if s.damage_boost_pct > 0 {
                raise(&mut df.tags, RAGE_DAMAGE, if hero { s.damage_boost_pct * hero_damage / 100 } else { s.damage_boost_pct }, until, now);
            }
            let speed = if hero { rules::hero_spell_speed(s.speed_pct, s.speed_pct2, hero_speed) } else { s.speed_pct };
            if speed > 0 {
                raise(&mut df.tags, RAGE_SPEED, speed, until, now);
            }
            if s.attack_speed_pct > 0 {
                raise(&mut df.tags, RAGE_ATTACK_SPEED, s.attack_speed_pct, until, now);
            }
        }
    }

    /// Building `k` fell: the defending units living in it may start their AfterHomeBuildingDies abilities.
    pub(super) fn home_fell(&mut self, k: usize) {
        for df in self.defenders.iter_mut() {
            if let Some(e) = df.ext.as_mut().filter(|e| e.home == Some(k)) {
                e.home_fell = true;
            }
        }
    }
}

/// Timed::raise on a defender tag.
fn raise(tags: &mut Vec<(&'static str, Timed)>, key: &'static str, value: i64, until: i64, now: i64) {
    match tags.iter_mut().find(|(k, _)| *k == key) {
        Some((_, t)) => t.raise(value, until, now),
        None => tags.push((key, Timed::new(value, until))),
    }
}
