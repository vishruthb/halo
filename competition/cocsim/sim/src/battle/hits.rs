//! Hits track: how extended units attack. Changes to each hit (Status::on_hit, ability HitMods), projectiles
//! (Missile, launched with `launch`), activation projectiles, dashes, penetration, chains, reflect.
//!
//! Every hit of an extended unit passes `outgoing_damage` (damage boosts, DPS override, unit damage multipliers,
//! ExtraDamageFlat, ExtraDamagePercentageAgainstTarget, DamagePermilHp). `attack_override` takes the attack over when
//! it needs more than the core's instant hit: a splash override (Giant Gauntlet, Rocket Spear), a chain (Electro
//! Dragon, Electro Owl, Dragon Duke's Electro Attack) or a projectile in flight (heroes, Projectile overrides).
//! `on_hit` applies what a hit does besides damage (frost, stun, poison, lifesteal). Abilities that fire projectiles
//! (Fireball, Seeking Shield, Spiky Ball, Piercing Arrow, Dark Orb, Frost Charm), dash (Rocket Backpack) or reflect
//! damage (Draconic Counter) start in `hits_effect`; their projectiles land in `land_missile`. The rules behind each
//! reading are the "hits hypotheses" in rules.rs.

use super::*;
use crate::ability::{AbilitySpec, Duration, Trigger};
use crate::rules::{damage_per_hit, hp, hundredths, ms_to_ticks};

/// Missile codes of this track (Missile::code); other codes get the default landing.
const HITS: u32 = 0x4849_0000;
/// A unit's own hit in flight: its final damage to its target.
const SHOT: u32 = HITS | 1;
/// Starts a chain where a hit in flight lands; `damage` is the chain's base, `bounces_left` its hops.
const SEED: u32 = HITS | 2;
/// One chain hop; `bounces_left` hops follow it.
const HOP: u32 = HITS | 3;
/// An activation projectile that hits its target, or splashes where it lands (Fireball, Frost Charm).
const ORB: u32 = HITS | 4;
/// A bouncing activation projectile (Seeking Shield, Spiky Ball).
const BOUNCE: u32 = HITS | 5;
/// One hit of a piercing activation projectile (Piercing Arrow, Dark Orb).
const PIERCE: u32 = HITS | 6;
/// One hit of a penetrating dash (Rocket Backpack); dropped if the unit died first.
const DASH_HIT: u32 = HITS | 7;
/// Reflected damage (Draconic Counter).
const REFLECT: u32 = HITS | 8;

/// Timer codes of this track (Timer::code).
const DASH_STEP: u32 = 1;
const REFLECT_CHECK: u32 = 2;
/// Ends an open-ended ability that only casts a spell (Meteor Staff), so its cooldown can fire it again.
const END: u32 = 3;

/// Status tags of this track: a dash's destination, the end of a reflect cooldown.
const DASH_X: &str = "hits.dash_x";
const DASH_Y: &str = "hits.dash_y";
const REFLECT_READY: &str = "hits.reflect_ready";

/// How a projectile travels: at `speed` (position units a second), or in `fixed` ticks.
#[derive(Clone, Copy, Debug)]
struct Flight {
    speed: i64,
    fixed: i64,
    tracks: bool,
}

impl Flight {
    fn of(row: crate::data::Row<'_>) -> Option<Self> {
        let f =
            Flight { speed: rules::speed(row.int("Speed")), fixed: ms_to_ticks(row.int("FixedTravelTime")), tracks: !row.flag("DontTrackTarget") };
        (f.speed > 0 || f.fixed > 0).then_some(f)
    }

    /// Ticks to cover `distance` position units.
    fn ticks(&self, distance: i64) -> i64 {
        if self.fixed > 0 {
            self.fixed
        } else if self.speed > 0 {
            rules::travel_ticks(distance, self.speed)
        } else {
            0
        }
    }
}

/// What an attack needs beyond the core's instant hit.
struct HitPlan {
    /// Splash radius override, position units (0: the unit's own).
    splash: i64,
    /// The chain and the ability it comes from (None: the unit's own ChainAttack* columns).
    chain: Option<(Chain, Option<usize>)>,
    flight: Option<Flight>,
}

/// The ChainAttack* columns of a unit row (Electro Dragon, Electro Owl, Super Wizard).
fn spec_chain(spec: &TroopSpec) -> Option<Chain> {
    let row = spec.columns.row();
    (row.int("ChainAttackDepth") > 0).then(|| Chain {
        depth: row.int("ChainAttackDepth"),
        factor: row.int("ChainAttackFactor").max(1) as usize,
        distance: hundredths(row.int("ChainAttackDistance")),
        reduction_pct: row.int("ChainAttackDamageReductionPercent"),
        delay: ms_to_ticks(row.int("ChainAttackDelay")),
        speed: 0,
    })
}

/// Whether nothing but its effects would end an ability: "until criteria" with no criterion.
fn open_ended(spec: &AbilitySpec) -> bool {
    spec.duration == Duration::UntilCriteria
        && spec.end_after_hits == 0
        && spec.end_after_received_hits == 0
        && spec.end_after_housing_deployed == 0
        && !spec.end_when_master_dies
        && !spec.end_on_player_input
        && spec.trigger != Trigger::WhileAlone
        && spec.movement.is_none()
}

/// Whether an on-hit change still applies.
fn live(h: &OnHit, now: i64) -> bool {
    now < h.until && h.hits_left != 0
}

/// Make `t` a slow of `pct` percent (positive slows) until `until`, unless a stronger one holds
/// (rules::SLOWS_KEEP_STRONGEST).
fn slow_by(t: &mut Timed, pct: i64, until: i64, now: i64) {
    let v = -pct;
    if !rules::SLOWS_KEEP_STRONGEST || !t.active(now) || v < t.value || (v == t.value && until > t.until) {
        *t = Timed { value: v, until };
    }
}

/// Distance along the ray from `from` in direction `u` (a unit vector) to the edge of the deployable map.
fn exit_length(from: Pos, u: (f64, f64)) -> f64 {
    let (lo, hi) = ((-rules::MAP_BORDER_TILES * TILE) as f64, ((crate::layout::GRID + rules::MAP_BORDER_TILES) * TILE) as f64);
    let axis = |p: f64, d: f64| {
        if d > 0.0 {
            (hi - p) / d
        } else if d < 0.0 {
            (lo - p) / d
        } else {
            f64::INFINITY
        }
    };
    axis(from.x as f64, u.0).min(axis(from.y as f64, u.1)).max(0.0)
}

impl Battle {
    /// Unit `i` is due to attack `target` (its building, wall or defending unit). Return true to replace the
    /// default attack entirely (the core still counts the attack: after_attack, AttackCount). Taken over when the
    /// attack has a splash override, a chain or a projectile in flight.
    pub(super) fn attack_override(&mut self, i: usize, target: Target) -> bool {
        let Some(plan) = self.hit_plan(i) else { return false };
        self.attack_with(i, target, plan);
        true
    }

    /// Damage unit `i` deals to `target` with one hit whose spec damage is `base` (hundredths, the preferred-target
    /// and DamageMultiplierPercent multipliers included: TroopSpec::damage_on): the DPS override, damage boosts, then
    /// the on-hit extras (rules::HIT_EXTRAS_AFTER_BOOSTS). A negative (healing) hit is left alone.
    pub(super) fn outgoing_damage(&mut self, i: usize, base: i64, target: Target) -> i64 {
        let now = self.tick;
        let Some(ext) = self.troops[i].ext.as_ref() else { return base };
        if base < 0 {
            return base;
        }
        let spec = &self.troops[i].spec;
        let st = &ext.status;
        let mut damage = base;
        let dps = st.dps.at(now);
        if dps > 0 {
            let per_hit = damage_per_hit(dps, self.dps_attack_ms(i));
            damage = if spec.damage > 0 { base * per_hit / spec.damage } else { per_hit };
        }
        let (spell, ability) = (st.spell_damage_pct.at(now), st.ability_damage_pct.at(now));
        let boosted = |d: i64| {
            if spell == 0 && ability == 0 {
                d
            } else if rules::DAMAGE_BOOSTS_ADD {
                (d * (100 + spell + ability) / 100).max(0)
            } else {
                (d * (100 + spell) / 100 * (100 + ability) / 100).max(0)
            }
        };
        damage = boosted(damage);
        let (mut flat, mut pct, mut permil) = (0, 0, 0);
        for h in st.on_hit.iter().filter(|h| live(h, now)) {
            flat += h.extra_flat;
            if h.extra_pct != 0 && (h.extra_vs.is_none() || self.of_class(target, h.extra_vs.as_deref())) {
                pct += h.extra_pct;
            }
            permil = if rules::PERMIL_HP_TAKES_HIGHEST { permil.max(h.permil_hp) } else { permil + h.permil_hp };
        }
        let extras = flat + self.max_hp_of(target) * permil / 1000;
        damage + damage * pct / 100 + if rules::HIT_EXTRAS_AFTER_BOOSTS { extras } else { boosted(extras) }
    }

    /// After unit `i` attacked `target` and the core counted it: frost, stun and poison on the target, lifesteal or
    /// self damage, RetargetAfterHit; limited on-hit changes use up one hit (rules::ON_HIT_EFFECTS_AT_ATTACK).
    pub(super) fn on_hit(&mut self, i: usize, target: Target) {
        let now = self.tick;
        let Some(ext) = self.troops[i].ext.as_mut() else { return };
        let mut frost: Option<(i64, i64)> = None;
        let (mut stun, mut lifesteal) = (0, 0);
        for h in ext.status.on_hit.iter_mut().filter(|h| live(h, now)) {
            if h.frost_pct > 0 && h.frost_time > 0 && frost.is_none_or(|f| h.frost_pct > f.0) {
                frost = Some((h.frost_pct, h.frost_time));
            }
            stun = stun.max(h.stun_time);
            lifesteal += h.lifesteal;
            if h.hits_left > 0 {
                h.hits_left -= 1;
            }
        }
        ext.status.on_hit.retain(|h| live(h, now));
        let mut poisons = Vec::new();
        let mut retarget = false;
        for a in ext.abilities.iter().filter(|a| a.active) {
            if let Some(p) = &a.spec.hit.poison {
                poisons.push(p.clone());
            }
            retarget |= a.spec.hit.retarget_after_hit;
        }
        if let Some((pct, time)) = frost {
            self.frost(target, pct, pct, time);
        }
        if stun > 0 {
            self.stun(target, stun);
        }
        for (spell, level, ticks) in poisons {
            self.poison_hit(target, &spell, level, ticks);
        }
        if lifesteal > 0 {
            self.heal_troop(i, lifesteal);
        } else if lifesteal < 0 {
            self.damage_troop(i, -lifesteal, Source::Own);
        }
        if retarget && self.troops[i].alive {
            self.troops[i].target = None;
        }
    }

    /// Damage the death blast (DieDamage) of extended unit `i` deals to `target`, from the spec's `base` (hundredths).
    /// The unit is already dead; a blast is not an attack, so no on_hit follows. Default: base.
    pub(super) fn death_damage(&mut self, _i: usize, base: i64, _target: Target) -> i64 {
        base
    }

    /// Ability `k` of unit `i` changes attacks or fires something (AbilitySpec::has_hits): at its start, on-hit
    /// changes go onto the unit (the core takes them off when the ability ends), activation projectiles fly, a dash
    /// begins, a reflect starts watching.
    pub(super) fn hits_effect(&mut self, i: usize, k: usize, phase: Phase) {
        if phase != Phase::Start {
            return;
        }
        let spec = self.ability_spec(i, k);
        if spec.delivery.projectile.is_some() {
            self.fire_projectiles(i, k);
        } else if spec.movement.is_some() {
            self.start_dash(i, k);
        } else {
            if spec.delivery.penetrate.is_some() {
                self.not_simulated(format!("ability {} penetrating hits without a dash (hits track)", spec.name));
            }
            if spec.hit.damage != 0 && spec.hit.chain.is_none() {
                self.not_simulated(format!("ability {} Damage without a projectile (hits track)", spec.name));
            }
            self.install_on_hit(i, k, &spec);
        }
        if spec.delivery.cast_spell.is_some() && rules::CAST_SPELL_ABILITY_ENDS_AFTER_CAST && open_ended(&spec) {
            self.after(1, Timer { track: Track::Hits, unit: Some(i), ability: Some(k), code: END, value: 0 });
        }
        if spec.reflect.is_some() {
            let total = self.state(i, k).total_received;
            self.state(i, k).counter = total;
            self.after(1, Timer { track: Track::Hits, unit: Some(i), ability: Some(k), code: REFLECT_CHECK, value: 0 });
        }
        if spec.hit.pushback != 0 {
            self.not_simulated(format!("ability {} Pushback (hits track)", spec.name));
        }
    }

    /// A projectile of the attacking side lands. This track's codes are handled here; any other code gets the
    /// default: its damage to the target (or, with splash, to every building within it), then its spell where it
    /// lands. `m.damage` is final.
    pub(super) fn land_missile(&mut self, m: Missile) {
        match m.code {
            SHOT | REFLECT => self.deal(m.target, m.damage),
            SEED => {
                if let Some(i) = m.owner {
                    self.chain_hops(i, m.ability, m.target, m.damage, m.bounces_left, m.hit);
                }
            }
            HOP => self.land_hop(m),
            ORB | BOUNCE | PIERCE => self.land_ability_projectile(m),
            c if super::troops::is_troop_row_missile(c) => self.land_troop_row(m),
            DASH_HIT => {
                if m.owner.is_some_and(|i| self.troops[i].alive) {
                    self.land_ability_projectile(m);
                }
            }
            _ => self.land_default(m),
        }
    }

    /// Where ability `k` of unit `i` casts its CastSpell: the nearest standing, revealed, targetable building of
    /// class CastSpellTarget (BuildingSpec::has_class, so ParentClass counts; any non-wall building without one),
    /// rules::CAST_SPELL_TARGET_NEAREST.
    pub(super) fn cast_spell_target(&self, i: usize, k: usize) -> Option<Pos> {
        let spec = self.ability_spec(i, k);
        let pos = self.troops[i].pos;
        self.nearest_buildings(pos, spec.delivery.cast_target.as_deref(), &[], 1).first().map(|&b| self.buildings[b].center)
    }

    pub(super) fn hits_timer(&mut self, t: Timer) {
        let (Some(i), Some(k)) = (t.unit, t.ability) else { return };
        match t.code {
            DASH_STEP => self.dash_step(i, k),
            REFLECT_CHECK => self.reflect_check(i, k),
            END => self.end_ability(i, k),
            _ => {}
        }
    }

    // ---- hits on targets ----

    /// Whether `target` counts as a building of `class` (None: any target). Defending units match no class.
    fn of_class(&self, target: Target, class: Option<&str>) -> bool {
        match (target, class) {
            (_, None) => true,
            (Target::Building(b), Some(c)) => self.building_of_class(b, Some(c)),
            _ => false,
        }
    }

    /// Whether building `b` counts as `class`: BuildingClass, SecondaryTargetingClass or a ParentClass of either
    /// (BuildingSpec::has_class); "Any Building" and None are every building but walls
    /// (rules::ANY_BUILDING_SKIPS_WALLS).
    fn building_of_class(&self, b: usize, class: Option<&str>) -> bool {
        let s = &self.buildings[b].spec;
        match class {
            None | Some("Any Building") => !(rules::ANY_BUILDING_SKIPS_WALLS && s.is_wall()),
            Some(c) => s.has_class(c),
        }
    }

    /// The `n` nearest standing, revealed, targetable buildings of `class` to `from` (to their solid base), not in
    /// `skip`.
    fn nearest_buildings(&self, from: Pos, class: Option<&str>, skip: &[Target], n: usize) -> Vec<usize> {
        let now = self.tick;
        let mut v: Vec<(i64, usize)> = (0..self.buildings.len())
            .filter(|&b| {
                let s = &self.buildings[b];
                s.alive && s.revealed && s.targetable(now) && self.building_of_class(b, class) && !skip.contains(&Target::Building(b))
            })
            .map(|b| (self.buildings[b].solid.dist2_to(from), b))
            .collect();
        v.sort_unstable();
        v.into_iter().take(n).map(|(_, b)| b).collect()
    }

    pub(super) fn target_pos(&self, t: Target) -> Pos {
        match t {
            Target::Building(b) => self.buildings[b].center,
            Target::Defender(d) => self.defenders[d].pos,
            Target::Troop(u) => self.troops[u].pos,
        }
    }

    fn max_hp_of(&self, t: Target) -> i64 {
        match t {
            Target::Building(b) => self.buildings[b].spec.hp,
            Target::Defender(d) => self.defenders[d].spec.hp,
            Target::Troop(u) => self.troops[u].spec.hp,
        }
    }

    fn standing(&self, t: Target) -> bool {
        match t {
            Target::Building(b) => self.buildings[b].alive,
            Target::Defender(d) => self.defenders[d].alive,
            Target::Troop(u) => self.troops[u].alive,
        }
    }

    /// Damage a building or defending unit (dead ones and invulnerable ones take nothing).
    pub(super) fn deal(&mut self, t: Target, damage: i64) {
        if damage <= 0 {
            return;
        }
        match t {
            Target::Building(b) => self.damage_building(b, damage),
            Target::Defender(d) => self.damage_defender(d, damage),
            Target::Troop(u) => self.damage_troop(u, damage, Source::Own),
        }
    }

    /// Slow `t` by `pct` (a defending unit's moves and attacks) or `defense_pct` (a defense's attacks) for `ticks`
    /// (rules::FROST_ON_HIT_SLOWS); a full frost freezes it instead (rules::FULL_FROST_FREEZES).
    fn frost(&mut self, t: Target, pct: i64, defense_pct: i64, ticks: i64) {
        let (now, until) = (self.tick, self.tick + ticks);
        let full = |p: i64| rules::FULL_FROST_FREEZES && p >= 100;
        match t {
            Target::Building(b) if self.buildings[b].alive && defense_pct > 0 => {
                let fx = &mut self.buildings[b].fx;
                if full(defense_pct) {
                    fx.frozen_until = fx.frozen_until.max(until);
                } else {
                    slow_by(&mut fx.attack_slow, defense_pct, until, now);
                }
            }
            Target::Defender(d) if self.defenders[d].alive && pct > 0 => {
                let fx = &mut self.defenders[d].fx;
                if full(pct) {
                    fx.frozen_until = fx.frozen_until.max(until);
                } else {
                    slow_by(&mut fx.attack_slow, pct, until, now);
                    slow_by(&mut fx.slow, pct, until, now);
                }
            }
            _ => {}
        }
    }

    fn stun(&mut self, t: Target, ticks: i64) {
        let until = self.tick + ticks;
        match t {
            Target::Building(b) => self.buildings[b].fx.stunned_until = self.buildings[b].fx.stunned_until.max(until),
            Target::Defender(d) => self.defenders[d].fx.stunned_until = self.defenders[d].fx.stunned_until.max(until),
            Target::Troop(_) => {}
        }
    }

    /// A poison-on-hit (PoisonOnHitSpell for `ticks`) acts as its spell would (rules::POISON_ON_HIT_AS_ITS_SPELL): a
    /// defending unit takes the spell's PoisonDPS every tick (times HeroDamageMultiplier or GuardianDamageMultiplier
    /// percent) and its slows; a building has its attacks slowed by the spell's AttackSpeedBoost. Objects in an
    /// Immunity* group of the spell are spared.
    fn poison_hit(&mut self, t: Target, spell: &str, level: usize, ticks: i64) {
        let Some(s) = self.armory.spell(spell, level).cloned() else { return };
        let (now, until) = (self.tick, self.tick + ticks);
        let im = &s.immunity;
        match t {
            Target::Defender(d) if self.defenders[d].alive => {
                let (immune, pct) = match self.defenders[d].role {
                    DefenderRole::Hero => (im.heroes, if s.hero_damage_pct > 0 { s.hero_damage_pct } else { 100 }),
                    DefenderRole::Guardian => (im.guardians, if s.guardian_damage_pct > 0 { s.guardian_damage_pct } else { 100 }),
                    _ => (im.other_characters, 100),
                };
                if rules::POISON_ON_HIT_AS_ITS_SPELL && immune {
                    return;
                }
                let per_tick = damage_per_hit(s.columns.row().int("PoisonDPS"), rules::TICK_MS) * pct / 100;
                if per_tick > 0 {
                    self.poison_defender(d, per_tick, until);
                }
                // A guardian takes part of a poison's slows (the GUARDIAN_POISON_*_MULTIPLIER globals).
                let guardian = self.defenders[d].role == DefenderRole::Guardian && per_tick > 0;
                let share = |name: &str| if guardian { self.globals.int(name).unwrap_or(rules::DEFAULT_GUARDIAN_POISON_SLOW_PCT) } else { 100 };
                let (speed, attack) = (
                    -s.speed_pct * share("GUARDIAN_POISON_SPEED_MULTIPLIER") / 100,
                    -s.attack_speed_pct * share("GUARDIAN_POISON_ATTACK_SPEED_MULTIPLIER") / 100,
                );
                let fx = &mut self.defenders[d].fx;
                if speed > 0 {
                    slow_by(&mut fx.slow, speed, until, now);
                }
                if attack > 0 {
                    slow_by(&mut fx.attack_slow, attack, until, now);
                }
            }
            Target::Building(b) if self.buildings[b].alive && s.attack_speed_pct < 0 => {
                let immune = super::strike::spares_building(&self.buildings[b].spec, im);
                if !(rules::POISON_ON_HIT_AS_ITS_SPELL && immune) {
                    slow_by(&mut self.buildings[b].fx.attack_slow, -s.attack_speed_pct, until, now);
                }
            }
            _ => {}
        }
    }

    // ---- the unit's own attack ----

    /// The attack interval in ms that a DPS override is spread over (rules::DPS_OVERRIDE_USES_ABILITY_ATTACK_SPEED).
    fn dps_attack_ms(&self, i: usize) -> i64 {
        let t = &self.troops[i];
        let own = t.spec.columns.row().int("AttackSpeed").max(rules::TICK_MS);
        if !rules::DPS_OVERRIDE_USES_ABILITY_ATTACK_SPEED {
            return own;
        }
        t.ext
            .as_ref()
            .and_then(|e| e.abilities.iter().find(|a| a.active && a.spec.stats.dps > 0 && a.spec.stats.attack_ms > 0))
            .map_or(own, |a| a.spec.stats.attack_ms)
    }

    /// How unit `i`'s hits fly: an active ability's Projectile override (one that fires no activation projectile),
    /// else a hero's own Projectile (rules::HERO_HITS_TRAVEL). None: instant.
    fn flight_of(&self, i: usize) -> Option<Flight> {
        let t = &self.troops[i];
        let ext = t.ext.as_ref()?;
        // A trained, Clan Castle or summoned unit's own Projectile (rules::TROOP_HITS_TRAVEL), unless an ability's
        // overrides it.
        let own = t.spec.travel.filter(|_| rules::TROOP_HITS_TRAVEL && matches!(ext.kind, UnitKind::Troop | UnitKind::Cc | UnitKind::Summon { .. }));
        let overridden = ext.abilities.iter().any(|a| a.active && a.spec.delivery.projectile.is_none() && a.spec.stats.projectile.is_some());
        if let (Some(f), false) = (own, overridden) {
            return Some(Flight { speed: f.speed, fixed: f.fixed, tracks: f.tracks });
        }
        let name = ext
            .abilities
            .iter()
            .filter(|a| a.active && a.spec.delivery.projectile.is_none())
            .find_map(|a| a.spec.stats.projectile.as_deref())
            .or_else(|| {
                let hero = rules::HERO_HITS_TRAVEL && matches!(ext.kind, UnitKind::Hero { .. });
                hero.then(|| t.spec.columns.row().text("Projectile").and_then(|p| p.split(';').next()).map(str::trim)).flatten()
            })?;
        Flight::of(self.armory.projectile(name)?)
    }

    fn hit_plan(&self, i: usize) -> Option<HitPlan> {
        let now = self.tick;
        let t = &self.troops[i];
        let ext = t.ext.as_ref()?;
        let mut plan = HitPlan { splash: 0, chain: None, flight: self.flight_of(i) };
        for h in ext.status.on_hit.iter().filter(|h| live(h, now)) {
            plan.splash = plan.splash.max(h.splash);
            if plan.chain.is_none() {
                plan.chain = h.chain.map(|c| (c, h.ability));
            }
        }
        if plan.chain.is_none() {
            plan.chain = spec_chain(&t.spec).map(|c| (c, None));
        }
        (plan.splash > 0 || plan.chain.is_some() || plan.flight.is_some()).then_some(plan)
    }

    /// Whether unit `i` can hit defending unit `d` (as troop_fights picks them).
    fn can_hit_defender(&self, i: usize, d: usize) -> bool {
        let (spec, df) = (&self.troops[i].spec, &self.defenders[d]);
        df.targetable(self.tick) && df.spec.repair == 0 && if df.spec.flying { spec.air_targets } else { spec.ground_targets }
    }

    /// The core's attack (the same splash and preferred-target damage), with this track's splash override, chain
    /// and projectile flight.
    fn attack_with(&mut self, i: usize, target: Target, plan: HitPlan) {
        let now = self.tick;
        let spec = self.troops[i].spec.clone();
        let from = self.troops[i].pos;
        let at = self.target_pos(target);
        let center = if spec.splash_on_self { from } else { at };
        let radius = if plan.splash > 0 { plan.splash } else { spec.splash };
        let hit: Vec<Target> = match target {
            Target::Building(_) if radius > 0 => self.buildings_within(center, radius).into_iter().map(Target::Building).collect(),
            Target::Defender(_) if radius > 0 => (0..self.defenders.len())
                .filter(|&d| self.can_hit_defender(i, d) && dist2(center, self.defenders[d].pos) <= radius * radius)
                .map(Target::Defender)
                .collect(),
            t => vec![t],
        };
        let chain_ability = plan.chain.and_then(|(_, k)| k).map(|k| self.ability_spec(i, k));
        let replaced = chain_ability.as_ref().filter(|a| a.hit.damage > 0 && !a.hit.chain_keep_first).map(|a| a.hit.damage);
        let lands = now + plan.flight.map_or(0, |f| f.ticks(isqrt(dist2(from, at))));
        let mut main = None;
        // The unit's own hit: its ramp's stage (troop-rows track), less on storages, more on defending heroes.
        let own = replaced.unwrap_or_else(|| self.own_damage(i));
        for t in hit {
            let base = match t {
                Target::Building(b) => {
                    let s = &self.buildings[b].spec;
                    let d = spec.damage_on(own, s);
                    if spec.storage_damage_pct < 100 && s.is_storage() {
                        d * spec.storage_damage_pct / 100
                    } else {
                        d
                    }
                }
                Target::Defender(d) if self.defenders[d].role == DefenderRole::Hero => own * spec.hero_damage_pct / 100,
                _ => own,
            };
            let damage = self.outgoing_damage(i, base, t);
            if damage < 0 && rules::NEGATIVE_DAMAGE_SPARES_TARGETS {
                continue;
            }
            if t == target {
                main = Some(damage);
            }
            match plan.flight {
                Some(f) => {
                    let to = self.target_pos(t);
                    self.launch(Missile {
                        lands,
                        owner: Some(i),
                        ability: None,
                        target: t,
                        at: to,
                        origin: from,
                        tracks: f.tracks,
                        damage,
                        splash: 0,
                        bounces_left: 0,
                        hit: Vec::new(),
                        spell: None,
                        code: SHOT,
                    });
                }
                None => self.deal(t, damage),
            }
        }
        let Some((chain, k)) = plan.chain else { return };
        let base = match &chain_ability {
            Some(a) if a.hit.damage > 0 && rules::CHAIN_DAMAGE_FROM_ABILITY => self.outgoing_damage(i, a.hit.damage, target),
            _ => main.unwrap_or(0),
        };
        // ChainAttackDepth counts every target, the first included, of a single-file chain
        // (rules::SINGLE_FILE_CHAIN_DEPTH_COUNTS_FIRST_TARGET); of a fanning one, hops after the first target, or (false)
        // every target including it.
        let single_file = chain.factor == 1 && rules::SINGLE_FILE_CHAIN_DEPTH_COUNTS_FIRST_TARGET;
        let hops = if rules::ATTACK_CHAIN_DEPTH_IS_HOPS && !single_file { chain.depth } else { chain.depth - 1 };
        if base <= 0 || hops <= 0 {
            return;
        }
        if plan.flight.is_some() {
            self.launch(Missile {
                lands,
                owner: Some(i),
                ability: k,
                target,
                at,
                origin: from,
                tracks: true,
                damage: base,
                splash: 0,
                bounces_left: hops,
                hit: vec![target],
                spell: None,
                code: SEED,
            });
        } else {
            self.chain_hops(i, k, target, base, hops, vec![target]);
        }
    }

    /// The chain unit `i` attacks with: ability `k`'s, else its own columns'.
    fn chain_of(&self, i: usize, k: Option<usize>) -> Option<Chain> {
        match k {
            Some(k) => self.ability_spec(i, k).hit.chain,
            None => spec_chain(&self.troops[i].spec),
        }
    }

    /// The next hop of a chain from `from`, whose last damage was `last`: the factor nearest objects of the same kind
    /// within reach not yet in the chain (walls only with rules::CHAIN_HITS_WALLS), `left` hops still to go
    /// (rules::SINGLE_FILE_CHAIN_DEPTH_COUNTS_FIRST_TARGET, rules::ATTACK_CHAIN_DEPTH_IS_HOPS).
    fn chain_hops(&mut self, i: usize, k: Option<usize>, from: Target, last: i64, left: i64, mut hit: Vec<Target>) {
        let Some(c) = self.chain_of(i, k) else { return };
        let damage = last * (100 - c.reduction_pct) / 100;
        if damage <= 0 || left <= 0 {
            return;
        }
        let now = self.tick;
        let at = self.target_pos(from);
        let r2 = c.distance * c.distance;
        let mut near: Vec<(i64, Target)> = match from {
            Target::Building(_) => (0..self.buildings.len())
                .filter(|&b| {
                    let s = &self.buildings[b];
                    s.alive
                        && s.revealed
                        && s.targetable(now)
                        && (rules::CHAIN_HITS_WALLS || !s.spec.is_wall())
                        && !hit.contains(&Target::Building(b))
                })
                .map(|b| (self.buildings[b].solid.dist2_to(at), Target::Building(b)))
                .filter(|&(d, _)| d <= r2)
                .collect(),
            Target::Defender(_) => (0..self.defenders.len())
                .filter(|&d| self.defenders[d].alive && self.can_hit_defender(i, d) && !hit.contains(&Target::Defender(d)))
                .map(|d| (dist2(at, self.defenders[d].pos), Target::Defender(d)))
                .filter(|&(d, _)| d <= r2)
                .collect(),
            Target::Troop(_) => Vec::new(),
        };
        near.sort_by_key(|&(d, t)| {
            (
                d,
                match t {
                    Target::Building(b) | Target::Defender(b) | Target::Troop(b) => b,
                },
            )
        });
        near.truncate(c.factor);
        hit.extend(near.iter().map(|&(_, t)| t));
        for (_, t) in near {
            let to = self.target_pos(t);
            self.launch(Missile {
                lands: now + c.delay,
                owner: Some(i),
                ability: k,
                target: t,
                at: to,
                origin: at,
                tracks: true,
                damage,
                splash: 0,
                bounces_left: left - 1,
                hit: hit.clone(),
                spell: None,
                code: HOP,
            });
        }
    }

    fn land_hop(&mut self, m: Missile) {
        let Some(i) = m.owner else { return };
        self.deal(m.target, m.damage);
        // ChainAttackFrostOrStunEnabled: each hop carries the ability's frost and stun.
        if let Some(k) = m.ability {
            let spec = self.ability_spec(i, k);
            if spec.hit.chain_frost_or_stun {
                if spec.hit.frost_pct > 0 && spec.hit.frost_time > 0 {
                    self.frost(m.target, spec.hit.frost_pct, spec.hit.frost_pct, spec.hit.frost_time);
                }
                if spec.hit.stun_time > 0 {
                    self.stun(m.target, spec.hit.stun_time);
                }
            }
        }
        if m.bounces_left > 0 {
            self.chain_hops(i, m.ability, m.target, m.damage, m.bounces_left, m.hit);
        }
    }

    /// An ability whose HitMods change the unit's own hits puts them on the unit while it lasts. An instant ability
    /// cannot change later hits; its changes belong to the spell it delivers (Earthquake Boots: x5 against walls).
    fn install_on_hit(&mut self, i: usize, k: usize, spec: &AbilitySpec) {
        let h = &spec.hit;
        let changes = h.extra_flat != 0
            || h.extra_pct != 0
            || h.permil_hp != 0
            || h.splash != 0
            || h.frost_pct != 0
            || h.stun_time != 0
            || h.self_damage != 0
            || h.chain.is_some();
        if !changes {
            return;
        }
        if spec.duration == Duration::Instant {
            self.not_simulated(format!("ability {} hit changes on the spell it delivers (hits track)", spec.name));
            return;
        }
        let extra_vs = h.extra_target.clone().or_else(|| {
            if rules::EXTRA_PCT_DEFAULT_TARGET_IS_PREFERRED_CLASS {
                spec.stats.preferred_class.clone()
            } else {
                None
            }
        });
        let entry = OnHit {
            ability: Some(k),
            until: i64::MAX,
            hits_left: -1,
            extra_flat: h.extra_flat,
            extra_pct: h.extra_pct,
            extra_vs,
            permil_hp: h.permil_hp,
            splash: h.splash,
            frost_pct: h.frost_pct,
            frost_time: h.frost_time,
            stun_time: h.stun_time,
            lifesteal: -h.self_damage,
            chain: h.chain,
        };
        self.ensure_ext(i).status.on_hit.push(entry);
    }

    // ---- activation projectiles ----

    /// What unit `i` attacks now: its defending unit, else the wall in its way or its building.
    fn attacked_now(&self, i: usize) -> Option<Target> {
        let t = &self.troops[i];
        if let Some(d) = t.foe.filter(|&d| self.defenders[d].in_play(self.tick)) {
            return Some(Target::Defender(d));
        }
        t.wall.or(t.target).filter(|&b| self.buildings[b].alive).map(Target::Building)
    }

    /// Where an activation projectile goes first (rules::ACTIVATION_PROJECTILE_TARGETS_NEAREST).
    fn aim_of(&self, i: usize, copy_target: bool, class: Option<&str>) -> Option<Target> {
        let pos = self.troops[i].pos;
        let nearest = || self.nearest_buildings(pos, class, &[], 1).first().copied().map(Target::Building);
        if copy_target {
            self.attacked_now(i).or_else(nearest)
        } else {
            nearest().or_else(|| self.attacked_now(i))
        }
    }

    /// Ability `k` of unit `i` fires its ProjectileOnActivation: one or more at targets, bouncing, or piercing.
    fn fire_projectiles(&mut self, i: usize, k: usize) {
        let spec = self.ability_spec(i, k);
        let p = spec.delivery.projectile.clone().expect("an activation projectile");
        let Some(row) = self.armory.projectile(&p.name) else {
            self.not_simulated(format!("projectile {} of ability {} (not resolved)", p.name, spec.name));
            return self.projectiles_done(i, k, 0);
        };
        let (flight, max_travel, ground_air) = (Flight::of(row), ms_to_ticks(row.int("MaxTravelTime")), row.flag("HitsGroundAndAir"));
        // The projectile's HitSpell goes off where each one lands (a Super Hog Rider's jumping rider).
        let spell = row.text("HitSpell").and_then(|s| self.armory.spell(s, row.int("HitSpellLevel").max(1) as usize)).cloned();
        let flight = flight.unwrap_or(Flight { speed: 0, fixed: 0, tracks: true });
        let now = self.tick;
        let from = self.troops[i].pos;
        let class = p.seeks.as_deref();
        let mut launched = 0;
        if p.direction != 0 {
            // Thrown at an angle to the unit's facing, which the simulation does not keep: it lands where the unit is.
            self.not_simulated(format!("ability {} ProjectileOnActivationDirection (hits track)", spec.name));
            let lands = now + flight.ticks(0);
            let target = Target::Troop(i);
            self.launch(Missile {
                lands,
                owner: Some(i),
                ability: Some(k),
                target,
                at: from,
                origin: from,
                tracks: false,
                damage: spec.hit.damage,
                splash: spec.hit.splash,
                bounces_left: 0,
                hit: Vec::new(),
                spell,
                code: ORB,
            });
            launched = 1;
        } else if p.penetrating_radius > 0 {
            if let Some(aim) = self.aim_of(i, p.copy_target, class) {
                let to = self.target_pos(aim);
                let (dx, dy) = ((to.x - from.x) as f64, (to.y - from.y) as f64);
                let len = dx.hypot(dy);
                let u = if len > 0.0 { (dx / len, dy / len) } else { (0.0, -1.0) };
                let mut reach = (len + p.penetrating_extra_range as f64).min(exit_length(from, u));
                if max_travel > 0 && flight.speed > 0 {
                    reach = reach.min(rules::distance_in(flight.speed, max_travel) as f64);
                }
                let air = ground_air;
                for (along, t) in self.line_hits(from, u, reach, p.penetrating_radius, true, air) {
                    let lands = now + flight.ticks(along);
                    self.launch(Missile {
                        lands,
                        owner: Some(i),
                        ability: Some(k),
                        target: t,
                        at: self.target_pos(t),
                        origin: from,
                        tracks: false,
                        damage: spec.hit.damage,
                        splash: 0,
                        bounces_left: 0,
                        hit: Vec::new(),
                        spell: None,
                        code: PIERCE,
                    });
                    launched += 1;
                }
            }
        } else {
            let targets: Vec<Target> = if p.count > 1 && p.different_targets {
                self.nearest_buildings(from, class, &[], p.count as usize).into_iter().map(Target::Building).collect()
            } else {
                self.aim_of(i, p.copy_target, class).into_iter().flat_map(|t| std::iter::repeat_n(t, p.count.max(1) as usize)).collect()
            };
            let code = if p.bounces > 0 { BOUNCE } else { ORB };
            for t in targets {
                let to = self.target_pos(t);
                let lands = now + flight.ticks(isqrt(dist2(from, to)));
                let splash = if ground_air { -spec.hit.splash } else { spec.hit.splash };
                self.launch(Missile {
                    lands,
                    owner: Some(i),
                    ability: Some(k),
                    target: t,
                    at: to,
                    origin: from,
                    tracks: flight.tracks,
                    damage: spec.hit.damage,
                    splash,
                    bounces_left: p.bounces,
                    hit: vec![t],
                    spell: spell.clone(),
                    code,
                });
                launched += 1;
            }
        }
        self.projectiles_done(i, k, -launched);
    }

    /// Track ability `k`'s projectiles in flight (AbilityState::counter); `landed` counts down, a negative value adds.
    /// The ability ends with its last one when nothing else would end it (rules::ABILITY_ENDS_WITH_ITS_PROJECTILES).
    /// A dead unit's ability (one its death started) also ends with them: no hit of its own will end it.
    fn projectiles_done(&mut self, i: usize, k: usize, landed: i64) {
        let alive = self.troops[i].alive;
        let a = self.state(i, k);
        a.counter = (a.counter - landed).max(0);
        let spec = a.spec.clone();
        if rules::ABILITY_ENDS_WITH_ITS_PROJECTILES && a.counter == 0 && (open_ended(&spec) || !alive) {
            self.end_ability(i, k);
        }
    }

    /// Buildings but walls (rules::PIERCE_SKIPS_WALLS) whose solid base, and defending units in play, lie within
    /// `radius` of the segment from `from` along `u` for `reach`; with their distance along it, nearest first.
    pub(super) fn line_hits(&self, from: Pos, u: (f64, f64), reach: f64, radius: i64, ground: bool, air: bool) -> Vec<(i64, Target)> {
        let now = self.tick;
        let along = |p: Pos| ((p.x - from.x) as f64 * u.0 + (p.y - from.y) as f64 * u.1).clamp(0.0, reach.max(0.0));
        let point = |a: f64| Pos { x: from.x + (u.0 * a).round() as i64, y: from.y + (u.1 * a).round() as i64 };
        let mut v: Vec<(i64, Target)> = Vec::new();
        for b in 0..self.buildings.len() {
            let s = &self.buildings[b];
            if !s.alive || !s.revealed || (rules::PIERCE_SKIPS_WALLS && s.spec.is_wall()) {
                continue;
            }
            let a = along(s.center);
            if s.solid.dist2_to(point(a)) <= radius * radius {
                v.push((a as i64, Target::Building(b)));
            }
        }
        for d in 0..self.defenders.len() {
            let df = &self.defenders[d];
            if !df.in_play(now) || !(if df.spec.flying { air } else { ground }) {
                continue;
            }
            let a = along(df.pos);
            if dist2(df.pos, point(a)) <= radius * radius {
                v.push((a as i64, Target::Defender(d)));
            }
        }
        v.sort_by_key(|&(a, t)| {
            (
                a,
                matches!(t, Target::Defender(_)),
                match t {
                    Target::Building(b) | Target::Defender(b) | Target::Troop(b) => b,
                },
            )
        });
        v
    }

    /// An activation projectile (or one hit of a pierce or dash) lands: its Damage (with the ability's extra percent
    /// against its class), splash, frost and stun; a bounce goes on to its next building.
    fn land_ability_projectile(&mut self, m: Missile) {
        let (Some(i), Some(k)) = (m.owner, m.ability) else { return };
        let spec = self.ability_spec(i, k);
        let h = &spec.hit;
        let at = if m.tracks { self.target_pos(m.target) } else { m.at };
        let ground_air = m.splash < 0;
        let radius = m.splash.abs();
        let hit: Vec<Target> = if radius > 0 && m.code == ORB {
            let mut v: Vec<Target> = self
                .buildings_within(at, radius)
                .into_iter()
                .filter(|&b| rules::ABILITY_SPLASH_HITS_WALLS || !self.buildings[b].spec.is_wall())
                .map(Target::Building)
                .collect();
            v.extend(self.defenders_within(at, radius, true, ground_air).into_iter().map(Target::Defender));
            v
        } else {
            vec![m.target]
        };
        let (pen, dash) = (spec.delivery.penetrate, m.code == DASH_HIT);
        let class = h.extra_target.clone().or_else(|| spec.delivery.projectile.as_ref().and_then(|p| p.seeks.clone()));
        let defense_slow =
            spec.delivery.projectile.as_ref().and_then(|p| self.armory.projectile(&p.name)).map_or(0, |r| r.int("SlowdownDefencePercent"));
        for t in hit {
            // Ability projectiles hit buildings and defending units, never the attacker's own units.
            if matches!(t, Target::Troop(_)) || !self.standing(t) {
                continue;
            }
            let mut damage = if dash { pen.map_or(0, |p| p.damage) } else { m.damage };
            if h.extra_pct != 0 && self.of_class(t, class.as_deref()) {
                damage += damage * h.extra_pct / 100;
            }
            if rules::ABILITY_PROJECTILES_BOOSTED && !dash {
                damage = self.outgoing_damage(i, damage, t);
            }
            self.deal(t, damage);
            if h.frost_pct > 0 && h.frost_time > 0 {
                let on_defense = if defense_slow > 0 { defense_slow } else { h.frost_pct };
                self.frost(t, h.frost_pct, on_defense, h.frost_time);
            }
            if h.stun_time > 0 {
                self.stun(t, h.stun_time);
            }
        }
        if dash {
            return;
        }
        if let Some(spell) = m.spell.clone() {
            let now = self.tick;
            self.cast_attack(spell, at, now, None);
            if let Some(a) = self.areas.last_mut() {
                a.owner = Some(i);
            }
        }
        if m.code == BOUNCE && m.bounces_left > 0 {
            if let Some(next) = self.next_bounce(i, k, at, &m.hit) {
                let row = spec.delivery.projectile.as_ref().and_then(|p| self.armory.projectile(&p.name));
                let flight = row.and_then(Flight::of).unwrap_or(Flight { speed: 0, fixed: 0, tracks: true });
                let cut = row.map_or(0, |r| r.int("BounceDamageReductionPercent"));
                let to = self.buildings[next].center;
                let mut hit = m.hit.clone();
                hit.push(Target::Building(next));
                let lands = self.tick + flight.ticks(isqrt(dist2(at, to)));
                let damage = m.damage * (100 - cut) / 100;
                self.launch(Missile {
                    lands,
                    target: Target::Building(next),
                    at: to,
                    origin: at,
                    damage,
                    bounces_left: m.bounces_left - 1,
                    hit,
                    ..m
                });
                return;
            }
        }
        self.projectiles_done(i, k, 1);
    }

    /// The building a bouncing projectile goes to next: the nearest of the ability's class not yet hit, within the
    /// projectile's MaxBounceDistance (rules::BOUNCES_SEEK_THE_CLASS).
    fn next_bounce(&self, i: usize, k: usize, at: Pos, hit: &[Target]) -> Option<usize> {
        let spec = self.ability_spec(i, k);
        let p = spec.delivery.projectile.as_ref()?;
        let max = self.armory.projectile(&p.name).map_or(0, |r| hundredths(r.int("MaxBounceDistance")));
        let b = *self.nearest_buildings(at, p.seeks.as_deref(), hit, 1).first()?;
        (max == 0 || self.buildings[b].solid.dist2_to(at) <= max * max).then_some(b)
    }

    /// The default landing for missiles of other tracks.
    fn land_default(&mut self, m: Missile) {
        let at = match (m.tracks, m.target) {
            (true, Target::Building(b)) => self.buildings[b].center,
            (true, Target::Defender(d)) => self.defenders[d].pos,
            (true, Target::Troop(t)) => self.troops[t].pos,
            (false, _) => m.at,
        };
        if m.splash > 0 {
            for b in self.buildings_within(at, m.splash) {
                self.damage_building(b, m.damage);
            }
        } else {
            match m.target {
                Target::Building(b) => self.damage_building(b, m.damage),
                Target::Defender(d) => self.damage_defender(d, m.damage),
                Target::Troop(t) => self.damage_troop(t, m.damage, Source::Own),
            }
        }
        if let Some(spell) = m.spell {
            let now = self.tick;
            self.cast_attack(spell, at, now, None);
        }
    }

    // ---- dashes ----

    /// Ability `k` of unit `i` sends it on a dash (MovementOverrideTarget), with penetrating hits along the way
    /// (rules::DASH_TAKES_THE_TURN).
    fn start_dash(&mut self, i: usize, k: usize) {
        if rules::DEAD_UNITS_DO_NOT_DASH && !self.troops[i].alive {
            // Nothing else would end it: dash_step stops at once for a dead unit.
            return self.end_ability(i, k);
        }
        let spec = self.ability_spec(i, k);
        let m = spec.movement.clone().expect("a movement override");
        let centre = Pos { x: crate::layout::GRID * TILE / 2, y: crate::layout::GRID * TILE / 2 };
        let goal = match m.target.as_str() {
            "MapCenter" => centre,
            "TownHall" => self.town_hall.filter(|&b| self.buildings[b].alive).map_or(centre, |b| self.buildings[b].center),
            other => {
                self.not_simulated(format!("ability {} movement toward {other} (hits track)", spec.name));
                return self.end_ability(i, k);
            }
        };
        let from = self.troops[i].pos;
        let dest = step_toward(from, goal, rules::dash_distance(m.distance));
        let per_tick = rules::distance_in(if m.speed > 0 { m.speed } else { self.troops[i].spec.speed }, 1).max(1);
        let st = &mut self.ensure_ext(i).status;
        st.set_tag(DASH_X, Timed::new(dest.x, i64::MAX));
        st.set_tag(DASH_Y, Timed::new(dest.y, i64::MAX));
        if let Some(p) = spec.delivery.penetrate {
            let (dx, dy) = ((dest.x - from.x) as f64, (dest.y - from.y) as f64);
            let len = dx.hypot(dy);
            if len > 0.0 {
                let now = self.tick;
                for (along, t) in self.line_hits(from, (dx / len, dy / len), len, p.radius, p.ground, p.air) {
                    // The step on tick now + n leaves the unit (n + 1) * per_tick along the path.
                    let lands = now + ((along + per_tick - 1) / per_tick - 1).max(0);
                    self.launch(Missile {
                        lands,
                        owner: Some(i),
                        ability: Some(k),
                        target: t,
                        at: self.target_pos(t),
                        origin: from,
                        tracks: false,
                        damage: p.damage,
                        splash: 0,
                        bounces_left: 0,
                        hit: Vec::new(),
                        spell: None,
                        code: DASH_HIT,
                    });
                }
            }
        }
        self.dash_step(i, k);
    }

    /// One tick of a dash, before units act: the unit moves on and sits out its turn; at the end it picks a new
    /// target.
    fn dash_step(&mut self, i: usize, k: usize) {
        if !self.troops[i].alive {
            return self.end_ability(i, k);
        }
        if !self.ability_active(i, k) {
            return;
        }
        let now = self.tick;
        let spec = self.ability_spec(i, k);
        let m = spec.movement.as_ref().expect("a movement override");
        let per_tick = rules::distance_in(if m.speed > 0 { m.speed } else { self.troops[i].spec.speed }, 1).max(1);
        let st = &self.troops[i].ext.as_ref().expect("an extended unit").status;
        let dest = Pos { x: st.tag(DASH_X, now), y: st.tag(DASH_Y, now) };
        let to = step_toward(self.troops[i].pos, dest, per_tick);
        let troop = &mut self.troops[i];
        troop.pos = to;
        let st = &mut troop.ext.as_mut().expect("an extended unit").status;
        st.frozen_until = st.frozen_until.max(now + 1);
        if to == dest {
            troop.target = None;
            troop.foe = None;
            troop.wall = None;
            troop.in_range = false;
            troop.path.clear();
            self.end_ability(i, k);
        } else {
            self.after(1, Timer { track: Track::Hits, unit: Some(i), ability: Some(k), code: DASH_STEP, value: 0 });
        }
    }

    // ---- reflect ----

    /// Once a tick while a reflect ability lasts: a hit taken since the last check, out of cooldown, goes back to the
    /// nearest attacker (rules::REFLECT_TO_NEAREST_ATTACKER).
    fn reflect_check(&mut self, i: usize, k: usize) {
        if !self.troops[i].alive || !self.ability_active(i, k) {
            return;
        }
        let now = self.tick;
        let spec = self.ability_spec(i, k);
        let a = self.state(i, k);
        let fresh = a.total_received > a.counter;
        a.counter = a.total_received;
        let ready = self.troops[i].ext.as_ref().is_none_or(|e| now >= e.status.tag(REFLECT_READY, now));
        if let (true, true, Some(r)) = (fresh, ready, spec.reflect.as_ref()) {
            if let Some(t) = self.attacker_of(i, r.range) {
                let (from, to) = (self.troops[i].pos, self.target_pos(t));
                let flight = r.projectile.as_deref().and_then(|p| self.armory.projectile(p)).and_then(Flight::of);
                let lands = now + flight.map_or(0, |f| f.ticks(isqrt(dist2(from, to))));
                self.launch(Missile {
                    lands,
                    owner: Some(i),
                    ability: Some(k),
                    target: t,
                    at: to,
                    origin: from,
                    tracks: true,
                    damage: hp(r.damage),
                    splash: 0,
                    bounces_left: 0,
                    hit: Vec::new(),
                    spell: None,
                    code: REFLECT,
                });
                if spec.heal.on_reflect > 0 {
                    self.heal_troop(i, hp(spec.heal.on_reflect));
                }
                self.ensure_ext(i).status.set_tag(REFLECT_READY, Timed::new(now + r.cooldown, i64::MAX));
            }
        }
        self.after(1, Timer { track: Track::Hits, unit: Some(i), ability: Some(k), code: REFLECT_CHECK, value: 0 });
    }

    /// The nearest defense or defending unit targeting unit `i` within `range` (0: any distance).
    fn attacker_of(&self, i: usize, range: i64) -> Option<Target> {
        let pos = self.troops[i].pos;
        let defenses = (0..self.buildings.len())
            .filter(|&b| self.buildings[b].alive && self.buildings[b].targets.contains(&i))
            .map(|b| (dist2(pos, self.buildings[b].center), Target::Building(b)));
        let units = (0..self.defenders.len())
            .filter(|&d| {
                let df = &self.defenders[d];
                df.alive && df.spec.repair == 0 && df.target == Some(i)
            })
            .map(|d| (dist2(pos, self.defenders[d].pos), Target::Defender(d)));
        defenses
            .chain(units)
            .filter(|&(d, _)| range == 0 || d <= range * range)
            .min_by_key(|&(d, t)| (d, matches!(t, Target::Defender(_))))
            .map(|(_, t)| t)
    }
}
