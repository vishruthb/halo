//! Heroes track: hero behaviour beyond a troop with abilities (targeting, hero-specific movement, revive rules).
//! A hero is a Troop with UnitKind::Hero { slot } and `self.heroes[slot]` holds its loadout.
//!
//! Most of an attacking hero is a troop: it targets the nearest building (its PreferedTargetBuildingClass first: the
//! Royal Champion's Defense), and ForceRetaliation makes it fight defending units within
//! CHAR_VS_CHAR_RADIUS_FOR_ATTACKER (both in core). This track adds:
//! - the first hit on a new target after a CoolDownOverride wind-up (rules::hero_first_hit_ms);
//! - group following for heroes with FightWithGroups (the Grand Warden in either mode): he follows the nearest
//!   attacking unit whose group (FriendlyGroupWeight within TargetGroupsRadius) reaches TargetGroupsMinWeight, attacks
//!   what is in his reach next to it, and acts as a troop when there is no group. An active ability's FightWithGroups
//!   (Fireball, a pet's Defense preference) overrides the column.
//!
//! Shared movement helpers for units that chase other units (pets use them too) live here.

use super::*;
use crate::rules::{hundredths, ms_to_ticks};

/// Status tags on a group-following hero: the troop index + 1 of the unit it follows, and the tick it chooses again.
const LEADER: &str = "hero_leader";
const REGROUP: &str = "hero_regroup";

impl Battle {
    /// A hero's turn. Return true when it took the turn. A hero that fights with groups follows its group; any other
    /// acts as a troop.
    pub(super) fn hero_behaviour(&mut self, i: usize) -> bool {
        self.fights_with_groups(i) && self.follow_group(i)
    }

    /// Hero `slot` came onto the field as unit `i` (its pet, if any, is already down).
    pub(super) fn hero_deployed(&mut self, _slot: usize, i: usize) {
        self.hero_windup(i);
    }

    /// A hero died (after the core's death handling). Its living pets heard of it through master_died; summons of
    /// its fallen pets act here (pets track).
    pub(super) fn hero_died(&mut self, i: usize) {
        self.orphans_act(i);
    }

    pub(super) fn heroes_timer(&mut self, _t: Timer) {}

    /// The first hit on a new target (TroopSpec::first_hit_delay) after the row's CoolDownOverride wind-up, at most
    /// one attack interval (rules::hero_first_hit_ms). NewTargetAttackDelay is already the first-hit delay (core).
    pub(super) fn hero_windup(&mut self, i: usize) {
        let spec = self.troops[i].spec.clone();
        let row = spec.columns.row();
        let (cooldown, new_target) = (row.int("CoolDownOverride"), row.int("NewTargetAttackDelay"));
        if cooldown <= 0 || new_target > 0 {
            return;
        }
        let first = ms_to_ticks(rules::hero_first_hit_ms(row.int("AttackSpeed"), cooldown, new_target)).min(spec.interval);
        if first != spec.first_hit_delay {
            let mut changed = (*spec).clone();
            changed.first_hit_delay = first;
            self.troops[i].spec = Arc::new(changed);
        }
    }

    /// Whether unit `i` follows groups now: an active ability's FightWithGroups decides (false wins), else the row's.
    fn fights_with_groups(&self, i: usize) -> bool {
        let t = &self.troops[i];
        let mut by_ability = None;
        if let Some(e) = &t.ext {
            for a in e.abilities.iter().filter(|a| a.active) {
                match a.spec.stats.fight_with_groups {
                    Some(false) => return false,
                    Some(true) => by_ability = Some(true),
                    None => {}
                }
            }
        }
        by_ability.unwrap_or_else(|| t.spec.columns.row().flag("FightWithGroups"))
    }

    /// A tag of unit `i` (0 when unset or a plain troop).
    pub(super) fn tag_of(&self, i: usize, key: &str) -> i64 {
        self.troops[i].ext.as_ref().map_or(0, |e| e.status.tag(key, self.tick))
    }

    /// Set a tag of unit `i` with no expiry.
    pub(super) fn put_tag(&mut self, i: usize, key: &'static str, value: i64) {
        self.ensure_ext(i).status.set_tag(key, Timed::new(value, i64::MAX));
    }

    /// Group following (rules::WARDEN_*): fight defending units first (ForceRetaliation), then keep within
    /// rules::warden_follow_reach of the unit followed and attack what is in reach there. Returns false (a troop's
    /// turn) when there is no group or when it should attack the building it now targets.
    fn follow_group(&mut self, i: usize) -> bool {
        if self.troops[i].spec.retaliates && self.may_fight_defenders(i) && self.troop_fights(i) {
            return true;
        }
        let Some(leader) = self.group_leader(i) else {
            return false;
        };
        let row = self.troops[i].spec.columns.row();
        let follow = rules::warden_follow_reach(hundredths(row.int("TargetGroupsRadius")));
        let goal = self.troops[leader].pos;
        if dist2(self.troops[i].pos, goal) > follow * follow {
            self.clear_target(i);
            self.walk_to(i, goal, follow);
            return true;
        }
        let pick = self.troops[leader]
            .target
            .filter(|&k| self.in_reach(i, k))
            .or_else(|| self.troops[i].target.filter(|&k| self.in_reach(i, k)))
            .or_else(|| self.nearest_in_reach(i, None));
        let waits = self.globals.flag("WARDEN_WAITS_FOR_GROUP_RETARGETING").unwrap_or(rules::DEFAULT_WARDEN_WAITS_FOR_GROUP_RETARGETING);
        let pick = pick.or_else(|| if waits { None } else { self.troops[leader].target.filter(|&k| self.buildings[k].alive) });
        match pick {
            Some(k) => {
                self.aim_at(i, k);
                false
            }
            None => {
                self.clear_target(i);
                true
            }
        }
    }

    /// The unit hero `i` follows: the current one while it lives (until the next regroup), else the nearest group unit
    /// other than his own pets (rules::WARDEN_SEEKS_GROUPS_BEYOND_RANGE). None when no group reaches
    /// TargetGroupsMinWeight; that answer also stands until the next regroup.
    fn group_leader(&mut self, i: usize) -> Option<usize> {
        let now = self.tick;
        let current = (self.tag_of(i, LEADER) - 1).max(-1);
        if now < self.tag_of(i, REGROUP) {
            if current < 0 {
                return None;
            }
            if self.troops[current as usize].alive {
                return Some(current as usize);
            }
        }
        let row = self.troops[i].spec.columns.row();
        let (min, radius, range) =
            (row.int("TargetGroupsMinWeight"), hundredths(row.int("TargetGroupsRadius")), hundredths(row.int("TargetGroupsRange")));
        let flying = self.troops[i].spec.flying;
        let units: Vec<(usize, Pos, i64)> = (0..self.troops.len())
            .filter(|&u| u != i && self.troops[u].alive && (rules::WARDEN_FOLLOWS_ANY_LAYER || self.troops[u].spec.flying == flying))
            .map(|u| (u, self.troops[u].pos, self.troops[u].spec.columns.row().int("FriendlyGroupWeight")))
            .filter(|u| u.2 > 0)
            .collect();
        let me = self.troops[i].pos;
        // His own pets follow him, so he does not follow them (they still add their weight to a group).
        let own = |u: usize| self.troops[u].ext.as_ref().is_some_and(|e| e.master() == Some(i));
        let best = units
            .iter()
            .filter(|a| !own(a.0))
            .filter(|a| units.iter().filter(|b| dist2(a.1, b.1) <= radius * radius).map(|b| b.2).sum::<i64>() >= min)
            .map(|a| (dist2(me, a.1) > range * range, dist2(me, a.1), a.0))
            .filter(|c| rules::WARDEN_SEEKS_GROUPS_BEYOND_RANGE || !c.0)
            .min()
            .map(|c| c.2);
        self.put_tag(i, LEADER, best.map_or(0, |b| b as i64 + 1));
        self.put_tag(i, REGROUP, now + ms_to_ticks(rules::WARDEN_REGROUP_MS).max(1));
        best
    }

    /// How far (squared) unit `i` is from building `k` in the sense of its reach (rules::RANGE_TO_SOLID_EDGE).
    pub(super) fn gap2(&self, i: usize, k: usize) -> i64 {
        let (b, pos) = (&self.buildings[k], self.troops[i].pos);
        if rules::RANGE_TO_SOLID_EDGE {
            b.solid.dist2_to(pos)
        } else {
            dist2(b.center, pos)
        }
    }

    /// A standing, visible, targetable non-wall building within unit `i`'s reach.
    pub(super) fn in_reach(&self, i: usize, k: usize) -> bool {
        self.within(i, k, self.unit_reach(i))
    }

    /// A standing, visible, targetable non-wall building within `reach` (position units) of unit `i`.
    fn within(&self, i: usize, k: usize, reach: i64) -> bool {
        let b = &self.buildings[k];
        b.alive && b.revealed && b.targetable(self.tick) && !b.spec.is_wall() && self.gap2(i, k) <= reach * reach
    }

    /// The nearest building in unit `i`'s reach, of `class` when given and any is in reach, else any.
    pub(super) fn nearest_in_reach(&self, i: usize, class: Option<&str>) -> Option<usize> {
        let reach = self.unit_reach(i);
        let near = |want: &dyn Fn(&Building) -> bool| {
            (0..self.buildings.len()).filter(|&k| self.within(i, k, reach) && want(&self.buildings[k])).min_by_key(|&k| (self.gap2(i, k), k))
        };
        class.and_then(|c| near(&|b| b.spec.has_class(c))).or_else(|| near(&|_| true))
    }

    /// Make building `k` unit `i`'s target (routing a walker to it); nothing changes when it already is.
    pub(super) fn aim_at(&mut self, i: usize, k: usize) {
        if self.troops[i].target == Some(k) {
            return;
        }
        let t = &mut self.troops[i];
        t.target = Some(k);
        t.wall = None;
        t.in_range = false;
        t.path.clear();
        if !(t.spec.flying || t.spec.underground) {
            let (reach, walls) = (self.unit_reach(i), self.walls_of(i));
            let f = self.field(k, reach, walls);
            self.route(i, &f);
        }
    }

    /// Drop unit `i`'s building target (it is following someone, not attacking).
    pub(super) fn clear_target(&mut self, i: usize) {
        let t = &mut self.troops[i];
        if t.target.is_some() || t.in_range {
            t.target = None;
            t.wall = None;
            t.in_range = false;
            t.path.clear();
        }
    }

    /// Move unit `i` toward `goal` (another unit's position) until within `reach`: straight when the line is clear or
    /// it flies, else around buildings and walls, rerouting when the goal changes spot. It stays when it cannot get
    /// there.
    pub(super) fn walk_to(&mut self, i: usize, goal: Pos, reach: i64) {
        let pos = self.troops[i].pos;
        if dist2(pos, goal) <= reach * reach {
            return;
        }
        if path::spot_of(goal) != self.troops[i].foe_spot || self.troops[i].path.is_empty() {
            self.troops[i].foe_spot = path::spot_of(goal);
            let (flying, ignore) = (self.troops[i].spec.flying || self.troops[i].spec.underground, self.walls_ignored(i));
            match self.chase_route(pos, goal, reach, flying, ignore) {
                Some(route) => self.troops[i].path = route,
                None => return,
            }
        }
        let speed = self.unit_speed(i, self.tick);
        let t = &mut self.troops[i];
        advance(&mut t.pos, &mut t.carry, speed, &mut t.path, goal);
    }
}
