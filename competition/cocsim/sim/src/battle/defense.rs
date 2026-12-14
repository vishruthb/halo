//! Defense weapons track: what the core's defense_act and land_shots call for a defense's own columns.
//!
//! - WakeUpSpace / WakeUpSpeed (Eagle Artillery, Builder's Hut, the defending Grand Warden): asleep until enough
//!   attacking housing has come onto the field (`wake_housing`, weighed by came_onto_field), then awake WakeUpSpeed
//!   later (wakes, defender_wakes).
//! - TargetGroups / TargetGroupsRadius (Eagle Artillery) and PreferHeroes (Headhunter Tower): which troop a defense
//!   takes when it needs a new target (choose_target, hero_first).
//! - A projectile with a HitSpell (Eagle Artillery, Cake Thrower, Spell Tower): a shell that lands, deals the
//!   weapon's own damage and casts the spell where it lands (land_defense_shell), with its knockback after the spell's pulse.
//! - HeroDamageMultiplier on the defending side (hero_scaled), Pushback on a piercing log (push_hit), and the Spring
//!   Trap's HeroDamageReductionPercent / PetDamageReductionPercent (spring_damage).
//!
//! The rules behind each reading are in rules.rs under "defense_weapons hypotheses".

use super::*;
use crate::spec::Weapon;

/// What came onto the field, for the weight WakeUpSpace gives its housing (Battle::came_onto_field).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Arrival {
    /// A troop or siege machine the plan deploys from the army camps or workshop.
    Unit,
    Hero,
    /// A hero's pet, coming down with it.
    Pet,
    /// Clan Castle troops, from the castle or a siege machine.
    CastleUnit,
    /// A spell the player casts, from the camps or the castle.
    Spell,
}

impl Battle {
    /// Whether sleeping building `b` is awake now; it starts its WakeUpSpeed once `wake_housing` reaches its
    /// WakeUpSpace (rules::WAKE_UP_SPACE_BY_HOUSING_COST).
    pub(super) fn wakes(&mut self, b: usize) -> bool {
        let now = self.tick;
        let building = &mut self.buildings[b];
        if building.awake_at == i64::MAX && self.wake_housing >= building.spec.wake_space * 100 {
            building.awake_at = now + building.spec.wake_delay;
        }
        now >= building.awake_at
    }

    /// Whether sleeping defending unit `d` is awake now, as `wakes` for a building (rules::DEFENDER_WAKE_UP_SPACE_HOLDS).
    pub(super) fn defender_wakes(&mut self, d: usize) -> bool {
        let now = self.tick;
        let df = &mut self.defenders[d];
        if df.awake_at == i64::MAX && self.wake_housing >= df.spec.wake_space * 100 {
            df.awake_at = now + df.spec.wake_delay;
        }
        now >= df.awake_at
    }

    /// `housing` of attacking `kind` come onto the field, as WakeUpSpace counts it: in hundredths of a housing space,
    /// weighed by the globals' *_HOUSING_COST_MULTIPLIER (rules::WAKE_UP_SPACE_BY_HOUSING_COST).
    pub(super) fn came_onto_field(&mut self, housing: i64, kind: Arrival) {
        // (global, the earlier reading's percent: also used when the export lacks the global)
        let (global, earlier) = match kind {
            Arrival::Unit => ("UNIT_HOUSING_COST_MULTIPLIER", 100),
            Arrival::Hero => ("HERO_HOUSING_COST_MULTIPLIER", 100),
            Arrival::Pet => ("PET_HOUSING_COST_MULTIPLIER", 0),
            Arrival::CastleUnit => ("ALLIANCE_UNIT_HOUSING_COST_MULTIPLIER", 100),
            Arrival::Spell => ("SPELL_HOUSING_COST_MULTIPLIER", 0),
        };
        let pct = if rules::WAKE_UP_SPACE_BY_HOUSING_COST { self.globals.int(global).unwrap_or(earlier) } else { earlier };
        self.wake_housing += housing * pct;
    }

    pub(super) fn is_hero(&self, t: usize) -> bool {
        matches!(self.troops[t].kind(), Some(UnitKind::Hero { .. }))
    }

    /// `damage` as attacking troop `t` takes it from a defense: `pct` percent of it for a hero
    /// (HeroDamageMultiplier, rules::DEFENSE_HERO_DAMAGE_MULTIPLIER).
    pub(super) fn hero_scaled(&self, t: usize, damage: i64, pct: i64) -> i64 {
        if rules::DEFENSE_HERO_DAMAGE_MULTIPLIER && pct != 100 && self.is_hero(t) {
            damage * pct / 100
        } else {
            damage
        }
    }

    /// PreferHeroes: while a valid hero is not among `targets`, the non-hero targets go, so the next pick takes a hero
    /// (rules::PREFER_HEROES_SWITCHES_TARGET).
    pub(super) fn hero_first(&self, targets: &mut Vec<usize>, valid: &dyn Fn(&Troop) -> bool) {
        if !rules::PREFER_HEROES_SWITCHES_TARGET || targets.iter().all(|&t| self.is_hero(t)) {
            return;
        }
        if (0..self.troops.len()).any(|t| !targets.contains(&t) && self.is_hero(t) && valid(&self.troops[t])) {
            targets.retain(|&t| self.is_hero(t));
        }
    }

    /// A new target from `candidates` for a weapon with PreferHeroes (the nearest hero, if any) or TargetGroups (the
    /// most EnemyGroupWeight within TargetGroupsRadius, rules::TARGET_GROUPS_BY_ENEMY_GROUP_WEIGHT); nearest, then
    /// lowest index, breaks ties.
    pub(super) fn choose_target(&self, w: &Weapon, center: Pos, candidates: impl Iterator<Item = usize>) -> Option<usize> {
        let candidates: Vec<usize> = candidates.collect();
        let nearest = |list: &mut dyn Iterator<Item = usize>| list.min_by_key(|&t| (dist2(center, self.troops[t].pos), t));
        if w.prefer_heroes {
            if let Some(h) = nearest(&mut candidates.iter().copied().filter(|&t| self.is_hero(t))) {
                return Some(h);
            }
        }
        if w.group_radius == 0 {
            return nearest(&mut candidates.into_iter());
        }
        // Every troop on a layer the weapon hits counts toward the groups, targetable or not.
        let weighed: Vec<(Pos, i64)> = self
            .troops
            .iter()
            .filter(|t| t.alive && (if t.spec.flying { w.air } else { w.ground }))
            .map(|t| (t.pos, if rules::TARGET_GROUPS_BY_ENEMY_GROUP_WEIGHT { t.spec.columns.row().int("EnemyGroupWeight") } else { t.spec.housing }))
            .collect();
        let r2 = w.group_radius * w.group_radius;
        candidates.into_iter().min_by_key(|&t| {
            let at = self.troops[t].pos;
            let weight: i64 = weighed.iter().filter(|(p, _)| dist2(at, *p) <= r2).map(|(_, g)| g).sum();
            (std::cmp::Reverse(weight), dist2(center, at), t)
        })
    }

    /// A shell landing (rules::SHELL_DAMAGE_WITH_HIT_SPELL): where its homing target is now (or fell,
    /// rules::HOMING_SHELL_LANDS_WHERE_TARGET_FELL), else where it was aimed; the weapon's own damage there, its
    /// HitSpell cast there, and its knockback after the spell's pulse (rules::SHELL_PUSH_AFTER_SPELL_PULSE).
    pub(super) fn land_defense_shell(&mut self, s: &Shot, spell: Arc<SpellSpec>) {
        let target = &self.troops[s.target];
        if s.tracks && !target.alive && !rules::HOMING_SHELL_LANDS_WHERE_TARGET_FELL {
            return;
        }
        let at = if s.tracks { target.pos } else { s.at };
        if rules::SHELL_DAMAGE_WITH_HIT_SPELL && (s.damage > 0 || s.permil_hp > 0) {
            self.hit_at(&Shot { push: None, ..s.clone() }, at);
        }
        let now = self.tick;
        self.cast(spell, at, now);
        if let Some(p) = s.push {
            if rules::SHELL_PUSH_AFTER_SPELL_PULSE {
                self.shell_pushes.push((at, s.origin, p, s.ground, s.air));
            } else {
                self.knock_back(at, s.origin, p, s.ground, s.air);
            }
        }
    }

    /// The knockbacks of the shells that landed this tick, after the spells' pulses.
    pub(super) fn push_after_pulses(&mut self) {
        for (at, from, p, ground, air) in std::mem::take(&mut self.shell_pushes) {
            self.knock_back(at, from, p, ground, air);
        }
    }

    /// A knockback with no radius (the Logger's log): troop `t` moves `p.distance` straight away from `from`
    /// (rules::PUSH_WITHOUT_RADIUS_MOVES_THE_TROOP_HIT).
    pub(super) fn push_hit(&mut self, t: usize, from: Pos, p: Push, ground: bool, air: bool) {
        let tr = &self.troops[t];
        if !tr.alive || tr.spec.housing > p.housing_limit || !(if tr.spec.flying { air } else { ground }) {
            return;
        }
        let away = push_away(tr.pos, from, p.distance);
        self.displace(t, away);
    }

    /// A Spring Trap's Damage on troop `t` it does not throw: less HeroDamageReductionPercent for a hero and
    /// PetDamageReductionPercent for a pet.
    pub(super) fn spring_damage(&self, t: usize, spec: &TrapSpec) -> i64 {
        let cut = match self.troops[t].kind() {
            Some(UnitKind::Hero { .. }) => spec.hero_damage_cut_pct,
            Some(UnitKind::Pet { .. }) => spec.pet_damage_cut_pct,
            _ => 0,
        };
        spec.damage * (100 - cut) / 100
    }
}
