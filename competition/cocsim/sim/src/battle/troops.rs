//! Troop rows track: what a unit's own row asks for beyond the core troop, read for trained, Clan Castle and summoned
//! units (heroes and pets have their own tracks; siege machines the siege track). TroopSpec::row_track marks the rows
//! that need it, which makes their units extended. The rules are the "attacking_troops hypotheses" in rules.rs.
//!
//! - AuraSpell: cast where the unit is when it comes down and carried for its life (the Electro Titan's damage aura,
//!   the Apprentice Warden's extra health, the Root Rider's wall damage); a hero row's is its range ring only
//!   (rules::HERO_ROW_AURA_IS_VISUAL);
//! - FrostOnHit* and StunOnHitTime: permanent on-hit entries for the hits track (Ice Golem, Ice Hound and its pups,
//!   Icemites);
//! - IncreasingDamage: the damage ramp on one target (Inferno Dragon, Super Miner; rules::TROOP_RAMP_RESETS_ON_NEW_TARGET);
//! - BurstCount and BurstDelay: the rest of a burst after the core's first shot (Super Dragon; rules::TROOP_BURST_INSIDE_CYCLE);
//! - ProjectileBounces with ChainShootingDistance: a boulder's further landings past its target (Bowler, Super
//!   Bowler; rules::TROOP_PROJECTILE_BOUNCES_COUNT_IMPACTS);
//! - PenetratingProjectile: an arrow on through its target (Super Archer; TROOP_PIERCE_PAST_TARGET);
//! - IsUnderground: below ground, untargetable, until what it attacks is in reach (Miner, Super Miner; the pets'
//!   burrow, rules::UNDERGROUND_SURFACES_IN_REACH);
//! - SummonTroop: summons on the row's clock (Witch, Super Witch; rules::SUMMON_TIME_HOLDS_SUMMONER);
//! - SummonTroop with ConsumeDebrisOnSummon: the Ruin Witch attacks nothing, walks to rubble and raises one knight from
//!   each (debris_turn; rules::DEBRIS_SUMMONER_WALKS_TO_RUBBLE);
//! - PreferHeroes (Headhunter) and FightWithGroups (Apprentice Warden);
//! - EvolveToCharacter after EvolveTime (the Druid's Bear; rules::EVOLVE_AFTER_EVOLVE_TIME).
//!
//! PreferedTargetBuilding, HeroDamageMultiplier against defending heroes and projectile travel are read in the core
//! (and the hits track for units whose attacks it takes over); HealerWeight and the Druid's bouncing heal in the
//! summons track's healer_turn.

use super::*;
use crate::rules::{hundredths, ms_to_ticks};

/// Status tags: the target the ramp counts on (building + 1, or -(defender + 1)) and the tick of its first hit there;
/// the tick of the next row summon, the end of the summoner's SummonTime, and its summons so far.
const RAMP_ON: &str = "troops.ramp_on";
const RAMP_SINCE: &str = "troops.ramp_since";
const NEXT_SUMMON: &str = "troops.next_summon";
const SUMMONING: &str = "troops.summoning";
const SUMMONED: &str = "troops.summoned";
/// The rubble a debris summoner is raising a knight from, and the rubble she keeps to: building + 1 (0: none); the
/// tick she may look for rubble again after finding none she can reach.
const RUBBLE: &str = "troops.rubble";
const AIM: &str = "troops.rubble_aim";
const NEXT_LOOK: &str = "troops.rubble_look";

/// Timer codes: the unit evolves (EvolveToCharacter); its summons come (SummonTime over).
const EVOLVE: u32 = 1;
const SUMMON: u32 = 2;

/// Missile codes of this track (Missile::code): a boulder's later landing, splashing where it lands; one hit of a
/// penetrating arrow; a later shot of a burst, splashing at its target. `damage` is the unit's base hit.
const TROOPS: u32 = 0x5452_0000;
const BOULDER: u32 = TROOPS | 1;
const ARROW: u32 = TROOPS | 2;
const SHOT: u32 = TROOPS | 3;

/// Whether a missile belongs to this track (hits track's land_missile hands it to land_troop_row).
pub(super) fn is_troop_row_missile(code: u32) -> bool {
    code & 0xFFFF_0000 == TROOPS
}

/// The ramp's key for a target.
fn ramp_key(t: Target) -> i64 {
    match t {
        Target::Building(b) => b as i64 + 1,
        Target::Defender(d) => -(d as i64 + 1),
        Target::Troop(u) => i64::MIN + u as i64,
    }
}

impl Battle {
    /// Unit `i` came onto the field (spawn_unit, after its extension): its row's aura, on-hit columns, summon clock,
    /// burrowing and evolution.
    pub(super) fn troop_row_deployed(&mut self, i: usize) {
        let spec = self.troops[i].spec.clone();
        if !spec.row_track {
            return;
        }
        let row = spec.columns.row();
        let kind = self.troops[i].kind().cloned();
        let hero = matches!(kind, Some(UnitKind::Hero { .. }));
        if let Some(name) = row.text("AuraSpell") {
            if !(hero && rules::HERO_ROW_AURA_IS_VISUAL) {
                match self.armory.spell(name, row.int("AuraSpellLevel").max(1) as usize).cloned() {
                    Some(s) => self.cast_owned(s, i, None, true),
                    None => self.not_simulated(format!("aura {name} of {} (not resolved)", spec.name)),
                }
            }
        }
        if hero || matches!(kind, Some(UnitKind::Pet { .. } | UnitKind::Siege { .. })) {
            return;
        }
        self.install_row_hits(i);
        if !matches!(kind, Some(UnitKind::Troop | UnitKind::Cc)) {
            return;
        }
        let now = self.tick;
        if row.text("SummonTroop").is_some() {
            self.put_tag(i, NEXT_SUMMON, now + ms_to_ticks(row.int("SummonDelay")));
        }
        if spec.underground && rules::UNDERGROUND_SURFACES_IN_REACH {
            self.go_under(i);
            for global in ["MINER_HIDE_TIME", "UNDERGROUND_UNIT_GROUND_SPEED_PERCENTAGE"] {
                if self.globals.int(global).is_some_and(|v| v > 0) {
                    self.not_simulated(format!("global {global} (an underground unit burrows and moves at its row's Speed)"));
                }
            }
        }
        if row.text("EvolveToCharacter").is_some() {
            if rules::EVOLVE_AFTER_EVOLVE_TIME {
                let delay = ms_to_ticks(row.int("EvolveTime"));
                self.after(delay, Timer { track: Track::Troops, unit: Some(i), ability: None, code: EVOLVE, value: 0 });
            } else {
                self.not_simulated(format!("{} EvolveToCharacter", spec.name));
            }
        }
    }

    /// The row's FrostOnHit* and StunOnHitTime as a permanent on-hit entry (the hits track applies it on each hit).
    fn install_row_hits(&mut self, i: usize) {
        let spec = self.troops[i].spec.clone();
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
            self.ensure_ext(i).status.on_hit.push(hit);
        }
    }

    /// A trained or Clan Castle unit's turn before the core's. Returns true when it took the turn (summoning,
    /// following a group).
    pub(super) fn troop_row_turn(&mut self, i: usize) -> bool {
        let spec = self.troops[i].spec.clone();
        if !spec.row_track {
            return false;
        }
        let now = self.tick;
        if now < self.tag_of(i, SUMMONING) {
            return true;
        }
        let row = spec.columns.row();
        if row.text("SummonTroop").is_some() && row.flag("ConsumeDebrisOnSummon") && rules::DEBRIS_SUMMONER_WALKS_TO_RUBBLE {
            return self.debris_turn(i);
        }
        if row.text("SummonTroop").is_some() && now >= self.tag_of(i, NEXT_SUMMON) && self.row_summon(i) {
            return true;
        }
        if spec.underground && rules::UNDERGROUND_SURFACES_IN_REACH {
            self.burrow(i);
        }
        if spec.retaliates && row.flag("PreferHeroes") && rules::TROOP_PREFER_HEROES_IN_RETALIATION_RADIUS && self.may_fight_defenders(i) {
            self.seek_hero(i);
        }
        if row.flag("FightWithGroups") && rules::TROOP_FIGHTS_WITH_GROUPS {
            return self.hero_behaviour(i);
        }
        false
    }

    /// A debris summoner's whole turn (rules::DEBRIS_SUMMONER_WALKS_TO_RUBBLE): she never attacks. She keeps to the
    /// rubble she chose until it is used up, then chooses again: the nearest unused rubble (a destroyed building but
    /// a wall) she can walk to without crossing a wall; with none she stands. At its edge, when no other summoner is
    /// raising from it and her clock allows, she raises a knight from it for DebrisSummonCompletionTime (summon_now
    /// ends it). Always takes the turn.
    fn debris_turn(&mut self, i: usize) -> bool {
        let now = self.tick;
        self.clear_target(i);
        if self.summon_room(i) == 0 {
            return true;
        }
        let pos = self.troops[i].pos;
        let aim = self.tag_of(i, AIM) - 1;
        let k = if aim >= 0 && !self.rubble_used.contains(&(aim as usize)) {
            aim as usize
        } else {
            self.put_tag(i, AIM, 0);
            if now < self.tag_of(i, NEXT_LOOK) {
                return true;
            }
            let mut rubble: Vec<usize> = (0..self.buildings.len())
                .filter(|&k| !self.buildings[k].alive && !self.buildings[k].spec.is_wall() && !self.rubble_used.contains(&k))
                .collect();
            rubble.sort_by_key(|&k| (self.buildings[k].footprint().dist2_to(pos), k));
            let (flying, ignore) = (self.troops[i].spec.flying, self.walls_ignored(i));
            let mut found = None;
            for k in rubble {
                let (center, reach) = self.rubble_reach(k);
                if dist2(pos, center) <= reach * reach || self.chase_route(pos, center, reach, flying, ignore).is_some() {
                    found = Some(k);
                    break;
                }
            }
            let Some(k) = found else {
                // Nothing she can reach: she stands, and looks again a little later.
                self.put_tag(i, NEXT_LOOK, now + rules::DEBRIS_LOOK_AGAIN_TICKS);
                return true;
            };
            self.put_tag(i, AIM, k as i64 + 1);
            self.troops[i].path.clear();
            k
        };
        let (center, reach) = self.rubble_reach(k);
        if dist2(pos, center) > reach * reach {
            self.walk_to(i, center, reach);
            if self.troops[i].pos == pos {
                // No way there now (walls closed it off): choose again next turn.
                self.put_tag(i, AIM, 0);
            }
            return true;
        }
        if now < self.tag_of(i, NEXT_SUMMON) || self.rubble_claimed(k) {
            return true;
        }
        let row = self.troops[i].spec.columns.row();
        let raise = ms_to_ticks(row.int("DebrisSummonCompletionTime")).max(1);
        self.put_tag(i, RUBBLE, k as i64 + 1);
        self.put_tag(i, SUMMONING, now + raise);
        self.after(raise, Timer { track: Track::Troops, unit: Some(i), ability: None, code: SUMMON, value: 0 });
        true
    }

    /// Rubble `k`'s centre and how near a debris summoner must come to it: half its footprint plus DEBRIS_SUMMON_REACH.
    fn rubble_reach(&self, k: usize) -> (Pos, i64) {
        (self.buildings[k].center, self.buildings[k].spec.size * TILE / 2 + hundredths(rules::DEBRIS_SUMMON_REACH))
    }

    /// Whether a live summoner is raising a knight from rubble `k` now.
    fn rubble_claimed(&self, k: usize) -> bool {
        let (now, end, mut at) = (self.tick, self.troops.len(), None);
        while let Some(u) = self.next_ext(at, end) {
            at = Some(u);
            if self.troops[u].alive && self.tag_of(u, RUBBLE) == k as i64 + 1 && now < self.tag_of(u, SUMMONING) {
                return true;
            }
        }
        false
    }

    /// Unit `i` starts a row summon now, if it has room for one and its rubble is there (rules::DEBRIS_SUMMONS_NEED_
    /// RUBBLE). Returns true when it stands still for SummonTime.
    fn row_summon(&mut self, i: usize) -> bool {
        let now = self.tick;
        let spec = self.troops[i].spec.clone();
        let row = spec.columns.row();
        let cooldown = ms_to_ticks(row.int("SummonCooldown")).max(1);
        if self.summon_room(i) == 0 {
            // Its limit is reached: no summon, no pause; it looks again a cooldown later.
            self.put_tag(i, NEXT_SUMMON, now + cooldown);
            return false;
        }
        if row.flag("ConsumeDebrisOnSummon") {
            if rules::DEBRIS_SUMMONS_NEED_RUBBLE {
                self.not_simulated(format!("{} walking to rubble (she uses the nearest rubble wherever it is)", spec.name));
                let pos = self.troops[i].pos;
                let rubble = (0..self.buildings.len())
                    .filter(|&k| !self.buildings[k].alive && !self.buildings[k].spec.is_wall() && !self.rubble_used.contains(&k))
                    .min_by_key(|&k| (dist2(pos, self.buildings[k].center), k));
                // No rubble yet: she tries again next tick.
                let Some(k) = rubble else { return false };
                self.rubble_used.push(k);
            } else {
                self.not_simulated(format!("{} ConsumeDebrisOnSummon (she summons without rubble)", spec.name));
            }
        }
        let hold = if rules::SUMMON_TIME_HOLDS_SUMMONER { ms_to_ticks(row.int("SummonTime")) } else { 0 };
        self.put_tag(i, NEXT_SUMMON, now + hold + cooldown);
        if hold > 0 {
            self.put_tag(i, SUMMONING, now + hold);
            self.troops[i].in_range = false;
            self.after(hold, Timer { track: Track::Troops, unit: Some(i), ability: None, code: SUMMON, value: 0 });
            true
        } else {
            self.summon_now(i);
            false
        }
    }

    /// How many of its row summons unit `i` may bring now: SummonTroopCount, up to SummonLimit of its own alive and
    /// SummonLifetimeLimit in all.
    fn summon_room(&self, i: usize) -> i64 {
        let row = self.troops[i].spec.columns.row();
        let Some(name) = row.text("SummonTroop") else { return 0 };
        let (end, mut at, mut alive) = (self.troops.len(), None, 0);
        while let Some(u) = self.next_ext(at, end) {
            at = Some(u);
            let t = &self.troops[u];
            if t.alive && t.spec.name == name && matches!(t.kind(), Some(UnitKind::Summon { owner: Some(o), .. }) if *o == i) {
                alive += 1;
            }
        }
        let (count, limit, lifetime) = (row.int("SummonTroopCount").max(1), row.int("SummonLimit"), row.int("SummonLifetimeLimit"));
        let mut n = if limit > 0 { count.min(limit - alive) } else { count };
        if lifetime > 0 {
            n = n.min(lifetime - self.tag_of(i, SUMMONED));
        }
        n.max(0)
    }

    /// Unit `i`'s row summons come: SummonTroop at SummonLevel, as many as summon_room allows; with SummonLifetimeLimit
    /// reached, DiesWhenSpawnLimitReached ends it.
    fn summon_now(&mut self, i: usize) {
        if !self.troops[i].alive {
            return;
        }
        let spec = self.troops[i].spec.clone();
        let row = spec.columns.row();
        let Some(name) = row.text("SummonTroop") else { return };
        let Some(unit) = self.armory.unit(name, row.int("SummonLevel").max(0) as usize).cloned() else {
            self.not_simulated(format!("{} summons {name} (not resolved)", spec.name));
            return;
        };
        let lifetime = row.int("SummonLifetimeLimit");
        let so_far = self.tag_of(i, SUMMONED);
        let n = self.summon_room(i) as usize;
        let claimed = self.tag_of(i, RUBBLE) - 1;
        if claimed >= 0 && rules::DEBRIS_SUMMONER_WALKS_TO_RUBBLE {
            // Her knights come on the rubble, SPAWN_PATTERN_DISTANCE in front of her toward its centre; the rubble is
            // used up, and she stands on for SummonTime before her cooldown runs.
            let k = claimed as usize;
            self.put_tag(i, RUBBLE, 0);
            self.rubble_used.push(k);
            let (me, c) = (self.troops[i].pos, self.buildings[k].center);
            let (dx, dy) = ((c.x - me.x) as f64, (c.y - me.y) as f64);
            let (len, d) = (dx.hypot(dy), hundredths(rules::SPAWN_PATTERN_DISTANCE) as f64);
            let spot = if len <= d { c } else { Pos { x: me.x + (dx / len * d).round() as i64, y: me.y + (dy / len * d).round() as i64 } };
            for _ in 0..n {
                self.put_summon(&unit, spot, Some(i), None, None);
            }
            self.put_tag(i, SUMMONED, so_far + n as i64);
            let (now, hold, cooldown) = (self.tick, ms_to_ticks(row.int("SummonTime")), ms_to_ticks(row.int("SummonCooldown")).max(1));
            self.put_tag(i, SUMMONING, now + hold);
            self.put_tag(i, NEXT_SUMMON, now + hold + cooldown);
            if lifetime > 0 && so_far + n as i64 >= lifetime && row.flag("DiesWhenSpawnLimitReached") {
                self.kill_troop(i, false);
            }
            return;
        }
        let spots = match row.text("SummonPattern") {
            Some(p) => self.pattern(i, Some(p), n),
            None => {
                let (center, r) = (self.troops[i].pos, hundredths(row.int("SecondarySpawnDist")) as f64);
                (0..n)
                    .map(|k| {
                        let angle = std::f64::consts::TAU * k as f64 / n as f64;
                        Pos { x: center.x + (r * angle.cos()).round() as i64, y: center.y + (r * angle.sin()).round() as i64 }
                    })
                    .collect()
            }
        };
        for pos in spots {
            self.put_summon(&unit, pos, Some(i), None, None);
        }
        self.put_tag(i, SUMMONED, so_far + n as i64);
        if lifetime > 0 && so_far + n as i64 >= lifetime && row.flag("DiesWhenSpawnLimitReached") {
            self.kill_troop(i, false);
        }
    }

    pub(super) fn troops_timer(&mut self, t: Timer) {
        let Some(i) = t.unit else { return };
        match t.code {
            EVOLVE => self.evolve(i),
            SUMMON => self.summon_now(i),
            _ => {}
        }
    }

    /// Unit `i` becomes its EvolveToCharacter (at its level, full hit points) where it stands, if still alive.
    fn evolve(&mut self, i: usize) {
        if !self.troops[i].alive {
            return;
        }
        let spec = self.troops[i].spec.clone();
        let Some(name) = spec.columns.row().text("EvolveToCharacter").map(str::to_string) else { return };
        let Some(unit) = self.armory.unit(&name, spec.level).cloned() else {
            self.not_simulated(format!("{} evolving into {name} (not resolved)", spec.name));
            return;
        };
        let (pos, kind) = (self.troops[i].pos, self.troops[i].kind().cloned());
        self.troops[i].alive = false;
        let kind = kind.filter(|k| matches!(k, UnitKind::Cc)).or(Some(UnitKind::Troop));
        self.spawn_unit(unit.spec, pos, kind, &unit.abilities);
    }

    /// Unit `i` is about to attack `target`: the ramp's bookkeeping (rules::TROOP_RAMP_RESETS_ON_NEW_TARGET).
    pub(super) fn note_target(&mut self, i: usize, target: Target) {
        if self.troops[i].spec.ramp.is_none() {
            return;
        }
        let key = ramp_key(target);
        let on = self.tag_of(i, RAMP_ON);
        if on == 0 || (on != key && rules::TROOP_RAMP_RESETS_ON_NEW_TARGET) {
            let now = self.tick;
            self.put_tag(i, RAMP_SINCE, now);
        }
        self.put_tag(i, RAMP_ON, key);
    }

    /// The damage of one hit of unit `i` now (hundredths), before multipliers: its spec's, or its ramp's stage.
    pub(super) fn own_damage(&self, i: usize) -> i64 {
        let spec = &self.troops[i].spec;
        match &spec.ramp {
            Some(r) => {
                let on = self.tick - self.tag_of(i, RAMP_SINCE);
                r.damage[if on >= r.switch[1] {
                    2
                } else if on >= r.switch[0] {
                    1
                } else {
                    0
                }]
            }
            None => spec.damage,
        }
    }

    /// One hit worth `base` from unit `i` on `t`, as the core reckons it: the preferred-target and class multipliers
    /// and the storage reduction on a building, HeroDamageMultiplier on a defending hero, then the unit's boosts.
    pub(super) fn row_damage(&mut self, i: usize, base: i64, t: Target) -> i64 {
        let spec = self.troops[i].spec.clone();
        let damage = match t {
            Target::Building(b) => {
                let s = &self.buildings[b].spec;
                let d = spec.damage_on(base, s);
                if spec.storage_damage_pct < 100 && s.is_storage() {
                    d * spec.storage_damage_pct / 100
                } else {
                    d
                }
            }
            Target::Defender(d) if self.defenders[d].role == DefenderRole::Hero => base * spec.hero_damage_pct / 100,
            _ => base,
        };
        self.outgoing_damage(i, damage, t)
    }

    /// Unit `i` attacked `target` (after the core's or the hits track's hit): the rest of a burst, a boulder's
    /// further landings, an arrow's flight on through its target.
    pub(super) fn troop_row_hit(&mut self, i: usize, target: Target) {
        let spec = self.troops[i].spec.clone();
        if !spec.row_track || !matches!(self.troops[i].kind(), Some(UnitKind::Troop | UnitKind::Cc | UnitKind::Summon { .. })) {
            return;
        }
        let now = self.tick;
        let base = self.own_damage(i);
        let from = self.troops[i].pos;
        let at = self.target_pos(target);
        let dist = isqrt(dist2(from, at));
        let flight = spec.travel.filter(|_| rules::TROOP_HITS_TRAVEL);
        let travel = |d: i64| flight.map_or(0, |f| f.ticks(d));
        let tracks = flight.is_none_or(|f| f.tracks);
        let missile = |lands: i64, target: Target, at: Pos, code: u32| Missile {
            lands,
            owner: Some(i),
            ability: None,
            target,
            at,
            origin: from,
            tracks,
            damage: base,
            splash: spec.splash,
            bounces_left: 0,
            hit: Vec::new(),
            spell: None,
            code,
        };
        if let Some((count, delay)) = spec.burst {
            for k in 1..count {
                self.launch(missile(now + k * delay + travel(dist), target, at, SHOT));
            }
            if !rules::TROOP_BURST_INSIDE_CYCLE {
                self.troops[i].next_hit += (count - 1) * delay;
            }
        }
        let row = spec.columns.row();
        let u = if dist > 0 { ((at.x - from.x) as f64 / dist as f64, (at.y - from.y) as f64 / dist as f64) } else { (1.0, 0.0) };
        let bounces = row.int("ProjectileBounces");
        let hop = hundredths(row.int("ChainShootingDistance"));
        if bounces > 0 && hop > 0 && spec.damage > 0 {
            let landings = if rules::TROOP_PROJECTILE_BOUNCES_COUNT_IMPACTS { bounces } else { bounces + 1 };
            for k in 1..landings {
                let along = hop as f64 * k as f64;
                let p = Pos { x: at.x + (u.0 * along).round() as i64, y: at.y + (u.1 * along).round() as i64 };
                self.launch(missile(now + travel(dist) + travel(hop * k), target, p, BOULDER));
            }
        }
        if row.flag("PenetratingProjectile") && spec.damage > 0 {
            let reach = (dist + hundredths(row.int("PenetratingExtraRange"))) as f64;
            for (along, t) in self.line_hits(from, u, reach, hundredths(row.int("PenetratingRadius")), spec.ground_targets, spec.air_targets) {
                if t != target {
                    self.launch(missile(now + travel(along), t, self.target_pos(t), ARROW));
                }
            }
        }
    }

    /// A missile of this track lands.
    pub(super) fn land_troop_row(&mut self, m: Missile) {
        let Some(i) = m.owner else { return };
        let on_defenders = matches!(m.target, Target::Defender(_));
        let center = match (m.code, m.target) {
            (BOULDER, _) => m.at,
            (_, Target::Building(b)) => self.buildings[b].center,
            (_, Target::Defender(d)) if m.tracks && self.defenders[d].alive => self.defenders[d].pos,
            _ => m.at,
        };
        let hit: Vec<Target> = match m.code {
            ARROW => vec![m.target],
            _ if m.splash > 0 && on_defenders => {
                let spec = &self.troops[i].spec;
                self.defenders_within(center, m.splash, spec.ground_targets, spec.air_targets).into_iter().map(Target::Defender).collect()
            }
            _ if m.splash > 0 => self.buildings_within(center, m.splash).into_iter().map(Target::Building).collect(),
            BOULDER => Vec::new(),
            _ => vec![m.target],
        };
        for t in hit {
            let alive = match t {
                Target::Building(b) => self.buildings[b].alive,
                Target::Defender(d) => self.defenders[d].alive,
                Target::Troop(u) => self.troops[u].alive,
            };
            if alive {
                let damage = self.row_damage(i, m.damage, t);
                self.deal(t, damage);
            }
        }
    }

    /// Whether unit `i` keeps to its PreferedTargetBuilding now (rules::TRAINED_PREFERRED_BUILDING_BY_NAME): one stands
    /// and the unit is not a summon (the summons track reads theirs).
    pub(super) fn keeps_to_named_building(&self, i: usize) -> bool {
        let t = &self.troops[i];
        let Some(name) = t.spec.preferred_building.as_deref() else { return false };
        if !rules::TRAINED_PREFERRED_BUILDING_BY_NAME || matches!(t.kind(), Some(UnitKind::Summon { .. })) {
            return false;
        }
        let now = self.tick;
        self.buildings.iter().any(|b| b.alive && b.revealed && b.targetable(now) && b.spec.name == name)
    }
}
