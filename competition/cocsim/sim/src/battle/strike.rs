//! Strike track: attacking spells and ability effects on buildings and defending units (Lightning, Earthquake,
//! Freeze, Poison on defenders, Overgrowth, Totem and equipment stuns, equipment blasts). Effects go into
//! `Building::fx` / `Defender::fx` (Effects); the core already honours frozen/stunned/inert (they do nothing, and a
//! disabled defense drops its targets and ramp), untargetable, invulnerable and defender slows. Damage goes through
//! `damage_building` and `damage_defender`.
//!
//! Everything is read from the spell's columns, so equipment spells (Earthquake Boots, Fire Heart's explosion,
//! Flame Blower's cone, Stun Blaster, Meteor Staff, Electro Boots' aura) take the same path as the player's spells.

use super::*;
use crate::spec::Immunity;

/// Building tag holding one entry per Earthquake that has reached the building, in the order they first reached it:
/// value is the quake's id, `until` the last tick it reached the building (not an expiry). Two quakes cast on the
/// same tick at the same spot share an id; the last tick tells them apart, since they pulse together in cast order.
const QUAKE_TAG: &str = "strike:quake";

/// The group a spell's Immunity* columns name for an object (rules::SPELL_IMMUNITY_COVERS_ALL_EFFECTS).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Group {
    Wall,
    TownHallOrCastle,
    Storage,
    OtherBuilding,
    Hero,
    Guardian,
    OtherCharacter,
}

impl Group {
    fn of_building(spec: &BuildingSpec) -> Group {
        if spec.is_wall() {
            return Group::Wall;
        }
        if spec.class == "Town Hall" || spec.bunker {
            Group::TownHallOrCastle
        } else if spec.stores_resources {
            Group::Storage
        } else {
            Group::OtherBuilding
        }
    }

    fn of_defender(role: DefenderRole) -> Group {
        match role {
            DefenderRole::Hero => Group::Hero,
            DefenderRole::Guardian => Group::Guardian,
            _ => Group::OtherCharacter,
        }
    }

    fn immune(self, im: &Immunity) -> bool {
        match self {
            Group::Wall => im.walls,
            Group::TownHallOrCastle => im.town_hall_cc,
            Group::Storage => im.storages,
            Group::OtherBuilding => im.other_buildings,
            Group::Hero => im.heroes,
            Group::Guardian => im.guardians,
            Group::OtherCharacter => im.other_characters,
        }
    }
}

/// Whether a spell's Immunity* columns spare this building (rules::SPELL_IMMUNITY_COVERS_ALL_EFFECTS); shared with
/// the hits track's poison on hit, so both read the same groups.
pub(super) fn spares_building(spec: &BuildingSpec, im: &Immunity) -> bool {
    Group::of_building(spec).immune(im)
}

/// One pulse of an attack spell, worked out once for buildings and for defending units.
struct Pulse {
    spell: Arc<SpellSpec>,
    center: Pos,
    /// Identifies the cast (its first pulse tick and where, or whom, it is on), for repeated-quake counting.
    id: i64,
    /// Unit vector and cos(half angle) of a cone spell; None for a full circle.
    cone: Option<((f64, f64), f64)>,
    /// Percent of full strength (a ramping poison).
    strength: i64,
}

/// Keep the stronger slow (rules::SLOWS_KEEP_STRONGEST); `value` is negative for a slow.
fn deepen(t: &mut Timed, value: i64, until: i64, now: i64) {
    if value < 0 && (!rules::SLOWS_KEEP_STRONGEST || !t.active(now) || value < t.value || (value == t.value && until > t.until)) {
        t.set(value, until);
    }
}

/// Damage of one pulse `dist` from the centre: Damage, falling linearly to MinDamage at the radius beyond MinRadius
/// (rules::CONE_SPELL_AIMS_AT_OWNER_TARGET).
fn falloff(s: &SpellSpec, dist: i64) -> i64 {
    if s.min_damage > 0 && s.radius > s.min_radius && dist > s.min_radius {
        s.damage - (s.damage - s.min_damage) * (dist.min(s.radius) - s.min_radius) / (s.radius - s.min_radius)
    } else {
        s.damage
    }
}

/// Freeze, stun and Overgrowth of one pulse on an object's effects; `freeze` is false when the spell's freeze is not
/// for the defending side (rules::FREEZE_WITH_GIVEN_ABILITY_IS_FRIENDLY).
fn control(fx: &mut Effects, s: &SpellSpec, freeze: bool, dist: i64, now: i64) {
    if freeze && s.freeze > 0 {
        let until = now + rules::freeze_ticks(s.freeze, s.freeze_outer, dist, s.radius);
        if s.overgrowth {
            fx.inert_until = fx.inert_until.max(until);
        } else if s.freeze_pct > 0 && rules::FREEZE_PERCENT_SLOWS {
            deepen(&mut fx.slow, -s.freeze_pct, until, now);
            deepen(&mut fx.attack_slow, -s.freeze_pct, until, now);
        } else {
            fx.frozen_until = fx.frozen_until.max(until);
        }
    }
    if s.stun > 0 {
        fx.stunned_until = fx.stunned_until.max(now + s.stun);
    }
    if s.overgrowth && rules::OVERGROWTH_INERT_UNTARGETABLE_INVULNERABLE {
        if s.invisibility > 0 {
            fx.untargetable_until = fx.untargetable_until.max(now + s.invisibility);
        }
        if s.shield_pct >= 100 {
            fx.invulnerable_until = fx.invulnerable_until.max(now + s.shield_time);
        }
    }
}

impl Battle {
    /// A pulse of an attacking spell that can touch buildings (SpellSpec::hits_buildings): Damage and
    /// BuildingDamagePermil (repeated quakes weaker, PreferredTarget multiplied), DestroyWalls, freeze, stun,
    /// Overgrowth; Immunity* groups spared.
    pub(super) fn spell_on_buildings(&mut self, area: &Area) {
        let p = self.pulse(area);
        let (s, now) = (p.spell.clone(), self.tick);
        if s.overgrowth {
            if s.tombstones > 0 {
                self.not_simulated(format!("spell {} tombstones (NumTombStones)", s.name));
            }
            if s.shield_pct > 0 && s.shield_pct < 100 {
                self.not_simulated(format!("spell {} partial shield on buildings (ShieldProtectionPercent below 100)", s.name));
            }
        }
        let hit: Vec<(usize, i64)> = (0..self.buildings.len())
            .filter_map(|k| {
                let b = &self.buildings[k];
                if !b.alive || (!b.revealed && rules::SPELLS_SKIP_HIDDEN_BUILDINGS) {
                    return None;
                }
                let d2 = if rules::SPELL_REACHES_BUILDING_FOOTPRINT { b.footprint().dist2_to(p.center) } else { dist2(p.center, b.center) };
                self.reaches_within(&p, b.center, d2).map(|d| (k, d))
            })
            .collect();
        let freeze = !(rules::FREEZE_WITH_GIVEN_ABILITY_IS_FRIENDLY && s.give_ability.is_some());
        for (k, dist) in hit {
            let spec = self.buildings[k].spec.clone();
            let group = Group::of_building(&spec);
            if group == Group::Wall && s.destroy_walls && rules::DESTROY_WALLS_DESTROYS_IN_RADIUS {
                let hp = self.buildings[k].hp.max(1);
                self.damage_building(k, hp);
                continue;
            }
            if rules::SPELL_IMMUNITY_COVERS_ALL_EFFECTS && group.immune(&s.immunity) {
                continue;
            }
            let preferred = s.preferred_target.as_deref().is_some_and(|c| spec.has_class(c) || spec.name == c);
            let times = if preferred { s.preferred_damage_mod } else { 1 };
            // A wall the quake prefers follows rules::QUAKE_WALL_HIT_PERMIL in place of the multiplier and the series.
            let wall_series = rules::QUAKE_WALLS_HAVE_OWN_SERIES && preferred && group == Group::Wall;
            let quake = if s.building_permil == 0 {
                0
            } else if wall_series {
                let (num, den) = rules::quake_wall_hit_permil(self.quake_ordinal(k, p.id));
                spec.hp * num * s.building_permil / (den * rules::QUAKE_WALL_MEASURED_PERMIL * 1000)
            } else {
                spec.hp * s.building_permil / 1000 / rules::quake_divisor(self.quake_ordinal(k, p.id))
            };
            let damage = if wall_series {
                (falloff(&s, dist) * times + quake) * p.strength / 100
            } else if rules::PREFERRED_TARGET_MULTIPLIES_ALL_DAMAGE {
                (falloff(&s, dist) + quake) * p.strength / 100 * times
            } else {
                (falloff(&s, dist) * times + quake) * p.strength / 100
            };
            if damage > 0 {
                self.damage_building(k, damage);
            }
            if self.buildings[k].alive {
                control(&mut self.buildings[k].fx, &s, freeze, dist, now);
            }
        }
    }

    /// A pulse of an attacking spell that can touch defending units (SpellSpec::hits_defenders): Damage (poison
    /// included, ramping with PoisonIncreaseSlowly) and TroopDamagePermil, scaled for heroes and guardians; slows;
    /// freeze; stun. Immunity* groups spared.
    pub(super) fn spell_on_defenders(&mut self, area: &Area) {
        let p = self.pulse(area);
        let (s, now) = (p.spell.clone(), self.tick);
        let freeze = !(rules::FREEZE_WITH_GIVEN_ABILITY_IS_FRIENDLY && s.give_ability.is_some());
        let poison = s.columns.row().int("PoisonDPS") > 0;
        let linked = s.poison_ramp && s.columns.row().flag("BoostLinkedToPoison");
        let guardian_slow = |name: &str| self.globals.int(name).unwrap_or(rules::DEFAULT_GUARDIAN_POISON_SLOW_PCT);
        let guardian = (guardian_slow("GUARDIAN_POISON_SPEED_MULTIPLIER"), guardian_slow("GUARDIAN_POISON_ATTACK_SPEED_MULTIPLIER"));
        for d in self.defenders_within(p.center, s.radius, s.ground, s.air) {
            let Some(dist) = self.reaches(&p, self.defenders[d].pos) else { continue };
            let role = self.defenders[d].role;
            if rules::SPELL_IMMUNITY_COVERS_ALL_EFFECTS && Group::of_defender(role).immune(&s.immunity) {
                continue;
            }
            let pct = match role {
                DefenderRole::Hero if s.hero_damage_pct > 0 => s.hero_damage_pct,
                DefenderRole::Guardian if s.guardian_damage_pct > 0 => s.guardian_damage_pct,
                _ => 100,
            };
            let permil = self.defenders[d].spec.hp * s.troop_permil / 1000;
            let damage = (falloff(&s, dist) + permil) * p.strength / 100 * pct / 100;
            if damage > 0 {
                self.damage_defender(d, damage);
            }
            if !self.defenders[d].alive {
                continue;
            }
            let fx = &mut self.defenders[d].fx;
            if s.speed_pct < 0 || s.attack_speed_pct < 0 {
                let (mut speed, mut attack) = (s.speed_pct.min(0), s.attack_speed_pct.min(0));
                if poison && role == DefenderRole::Guardian {
                    (speed, attack) = (speed * guardian.0 / 100, attack * guardian.1 / 100);
                }
                if linked {
                    (speed, attack) = (speed * p.strength / 100, attack * p.strength / 100);
                }
                deepen(&mut fx.slow, speed, now + s.linger, now);
                deepen(&mut fx.attack_slow, attack, now + s.linger, now);
            }
            control(fx, &s, freeze, dist, now);
        }
    }

    /// Ability `k` of unit `i` acts on defenses directly (AbilitySpec::has_strike): StunTargetOnActivateTime stuns
    /// the unit's current target when the ability starts (rules::STUN_ON_ACTIVATE_HITS_CURRENT_TARGET).
    pub(super) fn strike_effect(&mut self, i: usize, k: usize, phase: Phase) {
        if phase != Phase::Start {
            return;
        }
        let (stun, now) = (self.ability_spec(i, k).hit.stun_target_on_activate, self.tick);
        if stun <= 0 {
            return;
        }
        let t = &self.troops[i];
        let fx = match (t.foe.filter(|&d| self.defenders[d].in_play(now)), t.target.filter(|&b| self.buildings[b].alive)) {
            (Some(d), _) => &mut self.defenders[d].fx,
            (None, Some(b)) => &mut self.buildings[b].fx,
            (None, None) => return,
        };
        fx.stunned_until = fx.stunned_until.max(now + stun);
    }

    pub(super) fn strike_timer(&mut self, _t: Timer) {}

    /// Work out what this pulse of `area` is: its index since the cast, its id, its cone and its ramp.
    fn pulse(&mut self, area: &Area) -> Pulse {
        let s = area.spell.clone();
        if s.random_radius > 0 && !s.random_radius_gfx_only {
            self.not_simulated(format!("spell {} random landing spots (RandomRadius): every pulse lands at its centre", s.name));
        }
        let index = (s.hits - 1 - area.hits_left).max(0);
        let first = self.tick - index * s.interval;
        let (a, b) = match (area.follow, area.owner) {
            (true, Some(o)) => (o as i64, -1),
            _ => (area.center.x, area.center.y),
        };
        let id = first.wrapping_mul(1_000_003).wrapping_add(a).wrapping_mul(1_000_003).wrapping_add(b);
        let cone = (s.cone_degrees > 0 && rules::CONE_SPELL_AIMS_AT_OWNER_TARGET).then(|| self.owner_aim(area.owner)).flatten().and_then(|aim| {
            let (dx, dy) = ((aim.x - area.center.x) as f64, (aim.y - area.center.y) as f64);
            let len = dx.hypot(dy);
            (len > 0.0).then(|| ((dx / len, dy / len), (s.cone_degrees as f64 / 2.0).to_radians().cos()))
        });
        let strength = if s.poison_ramp { rules::poison_ramp_pct(index) } else { 100 };
        Pulse { spell: s, center: area.center, id, cone, strength }
    }

    /// Where the owner of a cone spell is aiming: the defending unit it fights, else the wall or building it attacks.
    /// A wall or building that has fallen still gives the direction: the pulse's building pass may destroy it before
    /// the defender pass works out the same cone again.
    fn owner_aim(&self, owner: Option<usize>) -> Option<Pos> {
        let t = &self.troops[owner?];
        if let Some(d) = t.foe.filter(|&d| self.defenders[d].alive) {
            return Some(self.defenders[d].pos);
        }
        t.wall.or(t.target).map(|b| self.buildings[b].center)
    }

    /// The distance from the pulse's centre to `at` when the pulse reaches it (radius, and cone when it has one).
    fn reaches(&self, p: &Pulse, at: Pos) -> Option<i64> {
        self.reaches_within(p, at, dist2(p.center, at))
    }

    /// The distance `isqrt(d2)` when the pulse reaches an object `d2` (squared) from its centre: within the radius,
    /// and with `at` inside the cone when it has one. A building's `d2` is to its footprint and its `at` its centre
    /// (rules::SPELL_REACHES_BUILDING_FOOTPRINT).
    fn reaches_within(&self, p: &Pulse, at: Pos, d2: i64) -> Option<i64> {
        let r = p.spell.radius;
        if d2 > r * r {
            return None;
        }
        if let Some(((fx, fy), cos)) = p.cone {
            let (vx, vy) = ((at.x - p.center.x) as f64, (at.y - p.center.y) as f64);
            let len = vx.hypot(vy);
            if len > 0.0 && (vx * fx + vy * fy) / len < cos {
                return None;
            }
        }
        Some(isqrt(d2))
    }

    /// Which Earthquake on building `k` the quake `id` is (1 for the first to reach it), counting it in if new. An
    /// entry with this id that already reached the building this tick belongs to an earlier quake with the same id.
    fn quake_ordinal(&mut self, k: usize, id: i64) -> i64 {
        let now = self.tick;
        let tags = &mut self.buildings[k].tags;
        let mut n = 0;
        for (key, t) in tags.iter_mut() {
            if *key == QUAKE_TAG {
                n += 1;
                if t.value == id && t.until != now {
                    t.until = now;
                    return n;
                }
            }
        }
        tags.push((QUAKE_TAG, Timed::new(id, now)));
        n + 1
    }
}
