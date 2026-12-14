//! Summons track: units that abilities and spells put on the field or take off it, all as troops with
//! UnitKind::Summon (or back as what they were, for recalled units and revived heroes).
//!
//! - Abilities (SpawnedTroop): TroopCount units in waves of SpawnnedTroopsPerHit, SpawnDelayBetweenHitsMS apart, placed by
//!   SpawnPattern around the summoner, at TroopLevel or the summoner's level (CopySpawnnedTroopLevelFromAvatar), each
//!   given GivenAbility (GiveAbilityToSpawnedTroop); SpawnnedTroopsPerDamage spawns as the summoner loses health.
//! - Spells: SummonTroop kinds (UnitsToSpawn, SpawnFirstGroupSize at once, the rest over SpawnDuration), Clone
//!   (DuplicateHousing, DuplicateLifetime), Recall (RecallHousing; ability Recall* columns too), Revive
//!   (ResurrectHitpointPercentage within TargetingRadius), ChainSpell (Totem Spell's TotemSummon).
//! - Summoned units: SpawnIdle, LoseHpPerTick (Totem), TargetableByGroundAndAir, PreferedTargetBuilding (Lavaloon),
//!   CanAttackWhileMoving with a Projectile HitSpell (the Lavaloon's bombs and pups), lifetimes (a given SelfDestruct
//!   ability, DuplicateLifetime).
//! - Every attacking unit: a SecondaryTroop where it dies (Lava Hound pups, Golemites), and healing when its DPS is
//!   negative (Healers, trained or summoned).
//!
//! Every reading the tables leave open is a rules.rs hypothesis in the "summons hypotheses" section (Recall of heroes
//! and pets, Clone's healer weight and the moving bomber: "spells_heroes_levels hypotheses"). Per-unit state
//! lives in Status::tags (keys below) and AbilityState::counter (units spawned so far); delayed work in summons timers.

use super::*;
use crate::ability::{AbilitySpec, AbilitySummon, Duration};
use crate::armory::UnitEntry;
use crate::rules::{hp, hundredths, ms_to_ticks};

/// Timer codes (Timer::code).
/// WAVE: the next wave of ability `ability` of unit `unit`, for its start number `value` (AbilityState::activations):
/// a restart begins a new chain, and the old chain's pending wave is dropped.
const WAVE: u32 = 1;
/// PER_DAMAGE: check whether unit `unit` has lost enough health for more of ability `ability`'s units.
const PER_DAMAGE: u32 = 2;
/// LOSE_HP: unit `unit` loses `value` hundredths; `ability` holds the interval in ticks (not an ability index).
const LOSE_HP: u32 = 3;
/// REVIVE: a Revive lands on fallen hero `unit` with `value` percent of its health.
const REVIVE: u32 = 4;

/// Status tag keys (Status::tags; values hold until i64::MAX unless noted).
/// The unit's row has been read (summon_setup ran).
const INIT: &str = "summons:init";
/// 1 until the unit's SpawnIdle is over (expires then).
const IDLE: &str = "summons:idle";
/// 1: defenses of either layer may target it (TargetableByGroundAndAir).
const BOTH: &str = "summons:both_layers";
/// Present while the unit seeks a PreferedTargetBuilding: the chosen building + 1, 0 before the first choice, -1 once
/// none is left.
const PREFER: &str = "summons:prefer";
/// On a Clone copy: the cast that made it (Area::serial) and the troop index + 1 of the unit copied.
const CLONE_AREA: &str = "summons:clone_area";
const CLONE_OF: &str = "summons:clone_of";
/// On a recalled unit (no longer alive): the hit points it comes back with (0 once put down again), and the speed
/// percent and ticks it gets then.
const RECALLED: &str = "summons:recalled";
const RECALL_BOOST: &str = "summons:recall_boost";
const RECALL_BOOST_TIME: &str = "summons:recall_boost_time";
/// On a unit recalled along with its hero (RecallWithMaster): the hero's troop index + 1. It comes down with the hero.
const RECALLED_WITH: &str = "summons:recalled_with";
/// On a fallen hero: a Revive is on its way.
const REVIVING: &str = "summons:reviving";
/// On a summoned healer: the troop index + 1 of the unit it keeps to.
const PATIENT: &str = "summons:patient";
/// On a summoned unit that attacks while moving (rules::MOVING_SUMMON_BOMBS_ON_ITS_CLOCK): the tick of its next bomb.
const NEXT_BOMB: &str = "summons:next_bomb";

fn forever(value: i64) -> Timed {
    Timed::new(value, i64::MAX)
}

fn has_tag(status: &Status, key: &str) -> bool {
    status.tags.iter().any(|(k, _)| *k == key)
}

/// Whether defenses that hit only one layer may target `t` anyway (rules::BOTH_LAYERS_TARGETABLE; the Totem). Only
/// summoned units carry the tag, so other extended units (a raged Dragon a Cannon looks past) skip the tag scan.
#[inline]
pub(super) fn on_both_layers(t: &Troop, now: i64) -> bool {
    rules::BOTH_LAYERS_TARGETABLE && t.ext.as_ref().is_some_and(|e| matches!(e.kind, UnitKind::Summon { .. }) && e.status.tag(BOTH, now) != 0)
}

/// Units an ability brings in all: TroopCount, else one wave.
fn total_of(s: &AbilitySummon) -> i64 {
    if s.count > 0 {
        s.count
    } else {
        s.per_hit.max(1)
    }
}

impl Battle {
    /// Ability `k` of unit `i` spawns, recalls or gives abilities to spawned units (AbilitySpec::has_summons).
    pub(super) fn summons_effect(&mut self, i: usize, k: usize, phase: Phase) {
        if phase != Phase::Start {
            return;
        }
        let spec = self.ability_spec(i, k);
        if let Some(s) = &spec.summon {
            // A pet's spawning ability (the Phoenix's SpawnPhoenixEggAbility) spawns like any other: the egg is a
            // summon owned by the pet, which the pets track finds when its hero falls (SummonsInheritMaster).
            if s.per_damage > 0 {
                self.state(i, k).counter = 0;
                self.after(1, Timer { track: Track::Summons, unit: Some(i), ability: Some(k), code: PER_DAMAGE, value: 0 });
            } else {
                self.state(i, k).counter = 0;
                self.spawn_wave(i, k);
            }
        }
        if let Some(r) = spec.recall {
            let center = self.troops[i].pos;
            self.recall(center, r.radius, r.housing, r.heal_pct, (r.speed_boost, r.speed_boost_time), Some(i));
        }
    }

    /// A pulse of an attacking spell that moves units (SpellSpec::moves_units).
    pub(super) fn spell_summons(&mut self, area: &Area) {
        let spell = area.spell.clone();
        let now = self.tick;
        let first = area.hits_left == spell.hits - 1;
        if !spell.summon.is_empty() {
            self.spell_spawns(area);
        }
        if spell.duplicate_housing > 0 {
            self.clone_pulse(area);
        }
        if spell.recall_housing > 0 && first {
            self.recall(area.center, spell.radius, spell.recall_housing, 0, (0, 0), area.owner);
        }
        if spell.resurrect_hp_pct > 0 && first {
            self.revive_cast(area);
        }
        if let Some((name, level)) = &spell.chain_spell {
            match self.armory.spell(name, *level).cloned() {
                Some(chained) if rules::CHAIN_SPELL_EVERY_PULSE => {
                    self.cast_attack(chained, area.center, now, None);
                    if let Some(a) = self.areas.last_mut() {
                        a.owner = area.owner;
                    }
                }
                Some(_) => {}
                None => self.not_simulated(format!("spell {name} chained by {} (not resolved)", spell.name)),
            }
        }
    }

    /// A summoned unit's turn (UnitKind::Summon): it reads its row once, idles through SpawnIdle and goes for its
    /// PreferedTargetBuilding. Returns true when it took the turn (idling); otherwise it acts as a troop (a healer
    /// heals through healer_turn).
    pub(super) fn summon_behaviour(&mut self, i: usize) -> bool {
        let now = self.tick;
        if !has_tag(&self.troops[i].ext.as_ref().unwrap().status, INIT) {
            self.summon_setup(i);
        }
        let status = &self.troops[i].ext.as_ref().unwrap().status;
        if status.tag(IDLE, now) != 0 {
            return true;
        }
        let bomber = has_tag(status, NEXT_BOMB);
        if has_tag(status, PREFER) && status.tag(PREFER, now) >= 0 {
            self.seek_preferred(i);
        }
        if bomber {
            return self.bomb_on_the_move(i);
        }
        if self.troops[i].spec.damage == 0 && !self.troops[i].spec.siege && rules::ZERO_DPS_SUMMON_ESCORTS_ITS_HERO {
            self.escort(i);
            return true;
        }
        false
    }

    /// Whether summoned unit `i` attacks while it moves, on its own clock (rules::MOVING_SUMMON_BOMBS_ON_ITS_CLOCK).
    pub(super) fn bombs_on_the_move(&self, i: usize) -> bool {
        rules::MOVING_SUMMON_BOMBS_ON_ITS_CLOCK
            && matches!(self.troops[i].kind(), Some(UnitKind::Summon { .. }))
            && self.troops[i].spec.columns.row().flag("CanAttackWhileMoving")
    }

    /// A moving bomber's turn (GW Equipment Lavaloon): a bomb when its clock allows and a standing non-wall building is
    /// within its reach, then it hovers over a target in reach (true) or lets the core fly it on (false); the core's
    /// own attack never runs for it.
    fn bomb_on_the_move(&mut self, i: usize) -> bool {
        let now = self.tick;
        let reach = self.unit_reach(i);
        if now >= self.tag_of(i, NEXT_BOMB) && self.can_attack(i) {
            let pos = self.troops[i].pos;
            let under = (0..self.buildings.len())
                .filter(|&k| {
                    let b = &self.buildings[k];
                    b.alive && b.revealed && b.targetable(now) && !b.spec.is_wall()
                })
                .map(|k| (self.buildings[k].solid.dist2_to(pos), k))
                .filter(|&(d, _)| d <= reach * reach)
                .min()
                .map(|(_, k)| k);
            if let Some(aim) = under {
                self.drop_bomb(i, aim);
                let interval = self.unit_interval(i, now);
                self.put_tag(i, NEXT_BOMB, now + interval);
                if !self.troops[i].alive {
                    return true;
                }
            }
        }
        if !self.troops[i].target.is_some_and(|b| self.buildings[b].alive && self.buildings[b].targetable(now)) {
            self.retarget(i);
        }
        let Some(b) = self.troops[i].target else { return true };
        let (pos, building) = (self.troops[i].pos, &self.buildings[b]);
        let gap = if rules::RANGE_TO_SOLID_EDGE { building.solid.dist2_to(pos) } else { dist2(building.center, pos) };
        gap <= reach * reach
    }

    /// One bomb of unit `i` over building `aim`: its DamageRadius splash, centred on itself with SelfAsAoeCenter (else
    /// on `aim`), each building's share through outgoing_damage; then its Projectile's HitSpell where it falls.
    fn drop_bomb(&mut self, i: usize, aim: usize) {
        let now = self.tick;
        let spec = self.troops[i].spec.clone();
        let center = if spec.splash_on_self { self.troops[i].pos } else { self.buildings[aim].center };
        let mut hit: Vec<usize> = if spec.splash > 0 {
            (0..self.buildings.len())
                .filter(|&k| {
                    let b = &self.buildings[k];
                    b.alive && b.revealed && b.solid.dist2_to(center) <= spec.splash * spec.splash
                })
                .collect()
        } else {
            Vec::new()
        };
        if !hit.contains(&aim) {
            hit.push(aim);
            hit.sort_unstable();
        }
        self.troops[i].attacks += 1;
        for k in hit {
            let b = &self.buildings[k].spec;
            let mut damage = spec.damage_on(spec.damage, b);
            if spec.storage_damage_pct < 100 && b.is_storage() {
                damage = damage * spec.storage_damage_pct / 100;
            }
            let damage = self.outgoing_damage(i, damage, Target::Building(k));
            if damage >= 0 || !rules::NEGATIVE_DAMAGE_SPARES_TARGETS {
                self.damage_building(k, damage);
            }
        }
        self.after_attack(i, Target::Building(aim));
        let projectile = spec.columns.row().text("Projectile").and_then(|p| self.armory.projectile(p));
        let Some(p) = projectile else { return };
        let Some(name) = p.text("HitSpell").map(str::to_string) else { return };
        match self.armory.spell(&name, p.int("HitSpellLevel").max(1) as usize).cloned() {
            Some(spell) => {
                self.cast_attack(spell, center, now, None);
                if let Some(area) = self.areas.last_mut() {
                    area.owner = Some(i);
                }
            }
            None => self.not_simulated(format!("spell {name} of {} (not resolved)", spec.name)),
        }
    }

    /// A summoned unit with no DPS (the Phoenix's egg) keeps to the hero it belongs to (its owner, or its owner's
    /// master), within rules::pet_follow_reach, and otherwise stands: it never seeks buildings it cannot damage.
    fn escort(&mut self, i: usize) {
        let up = |x: usize| self.troops[x].ext.as_ref().and_then(|e| e.master());
        let is_hero = |x: usize| matches!(self.troops[x].kind(), Some(UnitKind::Hero { .. }));
        let hero = up(i).and_then(|o| if is_hero(o) { Some(o) } else { up(o).filter(|&m| is_hero(m)) });
        if let Some(h) = hero.filter(|&h| self.troops[h].alive) {
            let leash = hundredths(self.troops[i].spec.columns.row().int("LeashLength"));
            let goal = self.troops[h].pos;
            self.walk_to(i, goal, rules::pet_follow_reach(leash));
        }
    }

    /// An extended unit died (after the core's death handling): it leaves its SecondaryTroop; a per-damage spawner
    /// with SpawnRemainingTroopsOnDeath leaves the rest of its units. A summoned unit whose time ran out
    /// (UnitKind::Summon expires) leaves nothing.
    pub(super) fn unit_died(&mut self, i: usize) {
        let now = self.tick;
        if matches!(self.troops[i].kind(), Some(UnitKind::Summon { expires: Some(t), .. }) if now >= *t) {
            return;
        }
        if rules::SECONDARY_TROOPS_ON_DEATH {
            self.secondary_on_death(i);
        }
        if matches!(self.troops[i].kind(), Some(UnitKind::Pet { .. })) {
            return;
        }
        for k in 0..self.ability_count(i) {
            let spec = self.ability_spec(i, k);
            let Some(s) = spec.summon.as_ref().filter(|s| s.per_damage > 0 && s.remaining_on_death) else { continue };
            let a = self.state(i, k);
            let rest = total_of(s) - a.counter;
            if a.activations > 0 && rest > 0 {
                a.counter += rest;
                self.summon_from_ability(i, &spec, s, rest);
            }
        }
    }

    /// A trained troop without an extension died (core kill_troop): its SecondaryTroop, as for any unit (a trained Lava
    /// Hound's pups). One column read per death; plain troops without the column are left as they were.
    pub(super) fn plain_unit_died(&mut self, i: usize) {
        if rules::SECONDARY_TROOPS_ON_DEATH {
            self.secondary_on_death(i);
        }
    }

    pub(super) fn summons_timer(&mut self, t: Timer) {
        let Some(i) = t.unit else { return };
        match t.code {
            WAVE => {
                let k = t.ability.unwrap_or(0);
                let current = self.troops[i].ext.as_ref().and_then(|e| e.abilities.get(k)).is_some_and(|a| a.activations == t.value);
                if current && (self.troops[i].alive || rules::SPAWN_WAVES_OUTLIVE_SUMMONER) {
                    self.spawn_wave(i, k);
                }
            }
            PER_DAMAGE => self.spawn_per_damage(i, t.ability.unwrap_or(0), t),
            LOSE_HP => {
                if self.troops[i].alive {
                    self.damage_troop(i, t.value, Source::Own);
                }
                if self.troops[i].alive {
                    self.after(t.ability.unwrap_or(1) as i64, t);
                }
            }
            REVIVE => self.revive(i, t.value),
            _ => {}
        }
    }

    /// Units taken back by a recall and not yet put down again: (troop name, hit points in hundredths), in troop order
    /// (not those that come down with their hero).
    pub fn recalled(&self) -> Vec<(String, i64)> {
        let now = self.tick;
        self.ext_units
            .iter()
            .filter_map(|&u| {
                let st = self.troops[u].status()?;
                let hp = st.tag(RECALLED, now);
                (hp > 0 && st.tag(RECALLED_WITH, now) == 0).then(|| (self.troops[u].spec.name.clone(), hp))
            })
            .collect()
    }

    /// The next wave of ability `k` of unit `i` (all the rest at once when SpawnDelayBetweenHitsMS is 0); the wave
    /// after it is a timer. AbilityState::counter holds the units spawned so far (set to 0 before the first wave).
    pub(super) fn spawn_wave(&mut self, i: usize, k: usize) {
        let spec = self.ability_spec(i, k);
        let Some(s) = spec.summon.as_ref() else { return };
        let total = total_of(s);
        loop {
            let done = self.state(i, k).counter;
            if done >= total {
                break;
            }
            let n = if s.per_hit > 0 { s.per_hit.min(total - done) } else { total - done };
            self.state(i, k).counter = done + n;
            self.summon_from_ability(i, &spec, s, n);
            if done + n >= total {
                break;
            }
            if s.gap > 0 {
                let start = self.state(i, k).activations;
                self.after(s.gap, Timer { track: Track::Summons, unit: Some(i), ability: Some(k), code: WAVE, value: start });
                return;
            }
        }
        if spec.end_when_spawns_done {
            self.end_ability(i, k);
        }
    }

    /// SpawnnedTroopsPerDamage: one unit for each `per_damage` hit points lost (rules::SPAWNS_PER_DAMAGE_FROM_LOST_HEALTH),
    /// checked every tick while the unit lives.
    fn spawn_per_damage(&mut self, i: usize, k: usize, t: Timer) {
        if !self.troops[i].alive || !rules::SPAWNS_PER_DAMAGE_FROM_LOST_HEALTH {
            return;
        }
        let spec = self.ability_spec(i, k);
        let Some(s) = spec.summon.as_ref() else { return };
        let total = total_of(s);
        let lost = (self.max_hp(i) - self.troops[i].hp).max(0);
        let due = (lost / hp(s.per_damage).max(1)).min(total);
        let done = self.state(i, k).counter;
        if due > done {
            self.state(i, k).counter = due;
            self.summon_from_ability(i, &spec, s, due - done);
        }
        if due >= total {
            if spec.end_when_spawns_done {
                self.end_ability(i, k);
            }
            return;
        }
        self.after(1, t);
    }

    /// `n` units of ability `spec` around summoner `i`, at their level, by the SpawnPattern, with the given ability.
    fn summon_from_ability(&mut self, i: usize, spec: &AbilitySpec, s: &AbilitySummon, n: i64) {
        let own_kind = s.copy_level && rules::COPY_LEVEL_OF_OWN_KIND_FROM_SUMMONER && self.troops[i].spec.name == s.troop;
        let entry = if own_kind {
            // The summoner itself (its level, and a hero's equipment stats unless the given ability overrides them).
            let spec = self.troops[i].spec.clone();
            let abilities = self.armory.unit(&s.troop, 0).map(|e| e.abilities.clone()).unwrap_or_default();
            Some(UnitEntry { level: spec.level, spec, abilities })
        } else {
            self.armory.unit(&s.troop, if s.copy_level { 0 } else { s.level }).cloned()
        };
        let Some(entry) = entry else {
            self.not_simulated(format!("unit {} spawned by {} (not resolved)", s.troop, spec.name));
            return;
        };
        let given = match spec.given.as_ref().filter(|g| g.to_spawned) {
            Some(g) => match self.armory.ability(&g.name, g.level).cloned() {
                Some(a) => Some(a),
                None => {
                    self.not_simulated(format!("ability {} given by {} (not resolved)", g.name, spec.name));
                    None
                }
            },
            None => None,
        };
        for pos in self.pattern(i, s.pattern.as_deref(), n.max(0) as usize) {
            self.put_summon(&entry, pos, Some(i), None, given.as_ref());
        }
    }

    /// Where `n` units go around summoner `i` by SpawnPattern (rules::SPAWN_PATTERN_DISTANCE).
    pub(super) fn pattern(&mut self, i: usize, pattern: Option<&str>, n: usize) -> Vec<Pos> {
        let me = self.troops[i].pos;
        let d = hundredths(rules::SPAWN_PATTERN_DISTANCE) as f64;
        let (fx, fy) = self.facing(i);
        let at = |dx: f64, dy: f64| Pos { x: me.x + (dx * d).round() as i64, y: me.y + (dy * d).round() as i64 };
        match pattern {
            None => vec![me; n],
            Some("InFront") => vec![at(fx, fy); n],
            Some(p @ ("SemiCircleInFront" | "SemiCircleBehind")) => {
                let (bx, by) = if p == "SemiCircleBehind" { (-fx, -fy) } else { (fx, fy) };
                (0..n)
                    .map(|j| {
                        let a = std::f64::consts::PI * ((j as f64 + 0.5) / n as f64 - 0.5);
                        let (s, c) = a.sin_cos();
                        at(bx * c - by * s, bx * s + by * c)
                    })
                    .collect()
            }
            Some(other) => {
                self.not_simulated(format!("spawn pattern {other}"));
                vec![me; n]
            }
        }
    }

    /// Unit vector of where unit `i` is heading: its building target, else the defending unit it fights, else the map
    /// centre.
    fn facing(&self, i: usize) -> (f64, f64) {
        let t = &self.troops[i];
        let toward = t
            .target
            .filter(|&b| self.buildings[b].alive)
            .map(|b| self.buildings[b].center)
            .or_else(|| t.foe.filter(|&d| self.defenders[d].alive).map(|d| self.defenders[d].pos))
            .unwrap_or(Pos { x: crate::layout::GRID * TILE / 2, y: crate::layout::GRID * TILE / 2 });
        let (dx, dy) = ((toward.x - t.pos.x) as f64, (toward.y - t.pos.y) as f64);
        let len = dx.hypot(dy);
        if len == 0.0 {
            (0.0, 1.0)
        } else {
            (dx / len, dy / len)
        }
    }

    /// Put a summoned unit down now (UnitKind::Summon), with a given ability and its overrides
    /// (rules::SPAWNED_UNIT_TAKES_GIVEN_OVERRIDES). Returns its troop index.
    pub(super) fn put_summon(
        &mut self,
        entry: &UnitEntry,
        pos: Pos,
        owner: Option<usize>,
        expires: Option<i64>,
        given: Option<&Arc<AbilitySpec>>,
    ) -> usize {
        let now = self.tick;
        let mut spec = entry.spec.clone();
        let mut own: &[Arc<AbilitySpec>] = &entry.abilities;
        let mut expires = expires;
        if let (Some(g), true) = (given, rules::SPAWNED_UNIT_TAKES_GIVEN_OVERRIDES) {
            let st = &g.stats;
            if st.health_override > 0 || st.dps > 0 || st.attack_ms > 0 {
                let mut t = (*spec).clone();
                let ms = if st.attack_ms > 0 { st.attack_ms } else { t.columns.row().int("AttackSpeed").max(rules::TICK_MS) };
                if st.health_override > 0 {
                    t.hp = st.health_override;
                }
                if st.attack_ms > 0 {
                    if t.first_hit_delay == t.interval {
                        t.first_hit_delay = st.attack_interval;
                    }
                    t.interval = st.attack_interval;
                }
                let dps = if st.dps > 0 { st.dps } else { t.columns.row().int("DPS") };
                t.damage = rules::damage_per_hit(dps, ms);
                spec = Arc::new(t);
            }
            if st.disable_default_equipment {
                own = &[];
            }
            if let (true, Duration::For(life)) = (st.self_destruct, g.duration) {
                expires = Some(expires.map_or(now + life, |e| e.min(now + life)));
            }
        }
        if spec.columns.row().flag("IsTotem") && self.globals.flag("TOTEM_ALWAYS_PREFERRED_TARGET") == Some(true) {
            self.not_simulated("global TOTEM_ALWAYS_PREFERRED_TARGET (defenses pick a Totem by their usual targeting)");
        }
        let u = self.spawn_unit(spec, pos, Some(UnitKind::Summon { owner, expires }), own);
        if let Some(g) = given {
            self.give_ability(u, g.clone());
        }
        self.summon_setup(u);
        u
    }

    /// Read a summoned unit's row once: SpawnIdle, LoseHpPerTick, TargetableByGroundAndAir, PreferedTargetBuilding.
    fn summon_setup(&mut self, i: usize) {
        let now = self.tick;
        let (idle, lose, every, prefer, both) = {
            let r = self.troops[i].spec.columns.row();
            (
                ms_to_ticks(r.int("SpawnIdle")),
                hp(r.int("LoseHpPerTick")),
                ms_to_ticks(r.int("LoseHpInterval")),
                r.text("PreferedTargetBuilding").is_some(),
                r.flag("TargetableByGroundAndAir"),
            )
        };
        // Its first bomb: the wind-up AttackSpeed less CoolDownOverride after it comes (rules::windup).
        let first_bomb = self.bombs_on_the_move(i).then(|| {
            let spec = &self.troops[i].spec;
            let r = spec.columns.row();
            rules::windup(r.int("AttackSpeed"), r.int("CoolDownOverride"), spec.interval)
        });
        let ext = self.ensure_ext(i);
        let deployed = ext.deployed;
        let st = &mut ext.status;
        st.set_tag(INIT, forever(1));
        if idle > 0 && rules::SPAWN_IDLE_HOLDS {
            st.set_tag(IDLE, Timed::new(1, deployed + idle));
        }
        if both {
            st.set_tag(BOTH, forever(1));
        }
        if let Some(first) = first_bomb {
            let idle = if rules::SPAWN_IDLE_HOLDS { idle } else { 0 };
            st.set_tag(NEXT_BOMB, forever(deployed + idle + first));
        }
        if prefer && rules::PREFERRED_BUILDING_BY_NAME {
            st.set_tag(PREFER, forever(0));
            st.no_retarget_until = i64::MAX;
        }
        if lose > 0 && every > 0 && rules::LOSE_HP_OVER_TIME {
            let timer = Timer { track: Track::Summons, unit: Some(i), ability: Some(every as usize), code: LOSE_HP, value: lose };
            self.after(deployed + every - now, timer);
        }
    }

    /// Keep unit `i` on the nearest standing building its row names as PreferedTargetBuilding; once none is left it
    /// targets as its spec says and may fight defending units again.
    fn seek_preferred(&mut self, i: usize) {
        let now = self.tick;
        let chosen = self.troops[i].status().map_or(0, |s| s.tag(PREFER, now)) - 1;
        let t = &self.troops[i];
        if chosen >= 0 {
            let b = chosen as usize;
            if t.target == Some(b) && self.buildings[b].alive && self.buildings[b].targetable(now) {
                return;
            }
        }
        let want = t.spec.columns.row().text("PreferedTargetBuilding").unwrap_or_default().to_string();
        let pos = t.pos;
        let pick = (0..self.buildings.len())
            .filter(|&k| {
                let b = &self.buildings[k];
                b.alive && b.revealed && b.targetable(now) && b.spec.name == want
            })
            .min_by_key(|&k| (self.buildings[k].solid.dist2_to(pos), k));
        let st = &mut self.troops[i].ext.as_mut().unwrap().status;
        match pick {
            None => {
                st.set_tag(PREFER, forever(-1));
                st.no_retarget_until = now;
            }
            Some(b) => {
                st.set_tag(PREFER, forever(b as i64 + 1));
                let troop = &mut self.troops[i];
                troop.target = Some(b);
                troop.wall = None;
                troop.in_range = false;
                troop.path.clear();
                if !(troop.spec.flying || troop.spec.underground) {
                    self.reroute(i);
                }
            }
        }
    }

    /// A healer's turn (negative DPS: trained Healers, Druids, the Healer Puppet's, Clan Castle ones), called by the
    /// core for any unit whose own track did not take the turn: it keeps to the unit it heals
    /// (rules::HEALERS_HEAL_GROUND_UNITS; its summoner, else by HealerWeight, rules::HEALER_PICKS_HIGHEST_WEIGHT) and
    /// every attack heals the units within its DamageRadius of that unit, heroes by HeroDamageMultiplier; a heal that
    /// bounces (the Druid's ProjectileBounces) goes on to the nearest units not yet healed within its projectile's
    /// MaxBounceDistance (rules::TROOP_PROJECTILE_BOUNCES_COUNT_IMPACTS). Ground units, and flyers when its row has
    /// AirTargets (the Druid). It never attacks buildings or defending units. Returns true when it took the turn; a
    /// siege machine's negative DPS (Troop Launcher) is left to the siege track.
    pub(super) fn healer_turn(&mut self, i: usize) -> bool {
        if !rules::HEALERS_HEAL_GROUND_UNITS || self.troops[i].spec.siege {
            return false;
        }
        let now = self.tick;
        // Other healers are no patients (rules::HEALERS_HEAL_HEALERS).
        let (air, ground) = (self.troops[i].spec.air_targets, self.troops[i].spec.ground_targets);
        let healable = move |t: &Troop| t.alive && (if t.spec.flying { air } else { ground }) && (rules::HEALERS_HEAL_HEALERS || t.spec.damage >= 0);
        let mut patient = self.troops[i].status().map_or(0, |s| s.tag(PATIENT, now)) - 1;
        if patient < 0 || !healable(&self.troops[patient as usize]) {
            let me = self.troops[i].pos;
            let owner = self.troops[i].ext.as_ref().and_then(|e| e.master()).filter(|&o| healable(&self.troops[o]));
            let smarter = self.globals.flag("USE_SMARTER_HEALER") == Some(true) && rules::HEALER_PICKS_HIGHEST_WEIGHT;
            // A Clone copy's HealerWeight at CLONE_HEALER_WEIGHT_PERCENT (rules::CLONE_HEALER_WEIGHT_IS_PATIENT_WEIGHT).
            let clone_pct =
                if rules::CLONE_HEALER_WEIGHT_IS_PATIENT_WEIGHT { self.globals.int("CLONE_HEALER_WEIGHT_PERCENT").unwrap_or(100) } else { 100 };
            let weight = |u: usize| {
                if !smarter {
                    return 0;
                }
                let t = &self.troops[u];
                let row = t.spec.columns.row();
                let w = if row.get("HealerWeight").is_some() { row.int("HealerWeight") } else { rules::DEFAULT_HEALER_WEIGHT };
                let copy = t.status().is_some_and(|s| has_tag(s, CLONE_OF));
                w * if copy { clone_pct } else { 100 }
            };
            let best = || {
                (0..self.troops.len())
                    .filter(|&u| u != i && healable(&self.troops[u]))
                    .min_by_key(|&u| (-weight(u), dist2(me, self.troops[u].pos), u))
            };
            patient = owner.or_else(best).map_or(-1, |p| p as i64);
            self.ensure_ext(i).status.set_tag(PATIENT, forever(patient + 1));
            // A new unit to heal is rare (the first turn, that unit's death), so the warnings go here.
            if patient >= 0 {
                if self.globals.flag("USE_SMARTER_HEALER") == Some(true) && !rules::HEALER_PICKS_HIGHEST_WEIGHT {
                    self.not_simulated("global USE_SMARTER_HEALER (a healer keeps to its summoner or the nearest unit)");
                }
                if !self.troops[i].spec.flying {
                    self.not_simulated(format!("{} finding a path around walls to the unit it heals (it walks straight)", self.troops[i].spec.name));
                }
            }
        }
        if patient < 0 {
            return true;
        }
        let goal = self.troops[patient as usize].pos;
        let (range, speed, interval) = (self.troops[i].spec.range, self.unit_speed(i, now), self.unit_interval(i, now));
        let t = &mut self.troops[i];
        if dist2(t.pos, goal) > range * range {
            t.path.clear();
            advance(&mut t.pos, &mut t.carry, speed, &mut t.path, goal);
            t.in_range = false;
            return true;
        }
        if !t.in_range {
            t.in_range = true;
            t.next_hit = now + t.spec.first_hit_delay;
        }
        if now < t.next_hit {
            return true;
        }
        t.next_hit = now + interval;
        let (amount, radius, hero_pct) = (-t.spec.damage, t.spec.splash.max(1), t.spec.hero_damage_pct);
        let mut healed: Vec<usize> =
            (0..self.troops.len()).filter(|&u| healable(&self.troops[u]) && dist2(goal, self.troops[u].pos) <= radius * radius).collect();
        // A bouncing heal (the Druid's): on from the last unit healed to the nearest not yet healed within reach.
        let row = self.troops[i].spec.columns.row();
        let bounces = row.int("ProjectileBounces");
        if bounces > 0 {
            let reach = row
                .text("Projectile")
                .and_then(|p| self.armory.projectile(p.split(';').next()?.trim()))
                .map_or(0, |p| hundredths(p.int("MaxBounceDistance")));
            let landings = if rules::TROOP_PROJECTILE_BOUNCES_COUNT_IMPACTS { bounces } else { bounces + 1 };
            let mut last = goal;
            for _ in 1..landings {
                let next = (0..self.troops.len())
                    .filter(|&u| u != i && !healed.contains(&u) && healable(&self.troops[u]) && dist2(last, self.troops[u].pos) <= reach * reach)
                    .min_by_key(|&u| (dist2(last, self.troops[u].pos), u));
                let Some(u) = next else { break };
                healed.push(u);
                last = self.troops[u].pos;
            }
        }
        for u in healed {
            let hero = matches!(self.troops[u].kind(), Some(UnitKind::Hero { .. }));
            self.heal_troop(u, if hero { amount * hero_pct / 100 } else { amount });
        }
        true
    }

    /// A unit's SecondaryTroop where it fell (rules::SECONDARY_TROOPS_ON_DEATH); nothing when its row has none.
    fn secondary_on_death(&mut self, i: usize) {
        let (name, count, dist, scatter) = {
            let r = self.troops[i].spec.columns.row();
            let Some(name) = r.text("SecondaryTroop") else { return };
            (name.to_string(), r.int("SecondaryTroopCnt").max(0) as usize, hundredths(r.int("SecondarySpawnDist")), r.flag("RandomizeSecSpawnDist"))
        };
        if count == 0 {
            return;
        }
        let Some(entry) = self.armory.unit(&name, 0).cloned() else {
            self.not_simulated(format!("unit {name} left by {} (not resolved)", self.troops[i].spec.name));
            return;
        };
        let at = self.troops[i].pos;
        for k in 0..count {
            let (dx, dy) = if scatter {
                rules::scatter_offset(k, count, dist)
            } else {
                let a = std::f64::consts::TAU * k as f64 / count as f64;
                ((dist as f64 * a.cos()).round() as i64, (dist as f64 * a.sin()).round() as i64)
            };
            self.put_summon(&entry, Pos { x: at.x + dx, y: at.y + dy }, Some(i), None, None);
        }
    }

    /// A summoning spell's pulse: each SummonTroop kind, its first group now and the rest over SpawnDuration
    /// (rules::spell_summon_delay), scattered within RandomRadius (rules::scatter_offset).
    fn spell_spawns(&mut self, area: &Area) {
        let spell = area.spell.clone();
        let now = self.tick;
        let radius = if spell.random_radius_gfx_only { 0 } else { spell.random_radius };
        for s in &spell.summon {
            let Some(entry) = self.armory.unit(&s.troop, s.level).cloned() else {
                self.not_simulated(format!("unit {} summoned by {} (not resolved)", s.troop, spell.name));
                continue;
            };
            let n = s.units.max(0) as usize;
            let first = if s.duration > 0 { (s.first_group.max(0) as usize).min(n) } else { n };
            let rest = (n - first) as i64;
            for k in 0..n {
                let (dx, dy) = rules::scatter_offset(k, n, radius);
                let pos = Pos { x: area.center.x + dx, y: area.center.y + dy };
                let delay = if k < first { 0 } else { rules::spell_summon_delay((k - first) as i64 + 1, rest, s.duration) };
                if delay == 0 {
                    self.put_summon(&entry, pos, area.owner, None, None);
                } else {
                    self.spawn_later(now + delay, entry.clone(), pos, Some(UnitKind::Summon { owner: area.owner, expires: None }));
                }
            }
        }
    }

    /// One Clone pulse: copy the units inside while the cast's DuplicateHousing lasts (rules::CLONE_NEAREST_FIRST).
    fn clone_pulse(&mut self, area: &Area) {
        let spell = area.spell.clone();
        let (now, key) = (self.tick, area.serial as i64);
        // Housing in hundredths of a slot: a healer weighs its full housing, or CLONE_HEALER_WEIGHT_PERCENT of it under the
        // global's other reading (rules::CLONE_HEALER_WEIGHT_IS_PATIENT_WEIGHT), compared exactly.
        let healer_pct =
            if rules::CLONE_HEALER_WEIGHT_IS_PATIENT_WEIGHT { 100 } else { self.globals.int("CLONE_HEALER_WEIGHT_PERCENT").unwrap_or(100) };
        let weight = |t: &Troop| t.spec.housing * if t.spec.damage < 0 { healer_pct } else { 100 };
        let mut used = 0;
        let mut copied: Vec<usize> = Vec::new();
        for &u in &self.ext_units {
            let st = &self.troops[u].ext.as_ref().unwrap().status;
            if st.tag(CLONE_AREA, now) == key {
                used += weight(&self.troops[u]);
                copied.push((st.tag(CLONE_OF, now) - 1) as usize);
            }
        }
        let mut room = spell.duplicate_housing * 100 - used;
        if room <= 0 {
            return;
        }
        let r2 = spell.radius * spell.radius;
        let mut inside: Vec<usize> = (0..self.troops.len())
            .filter(|&u| {
                let t = &self.troops[u];
                let clonable = match t.kind() {
                    None | Some(UnitKind::Troop | UnitKind::Cc) => true,
                    Some(UnitKind::Siege { .. }) => !spell.immunity.siege_machines,
                    Some(UnitKind::Hero { .. } | UnitKind::Pet { .. } | UnitKind::Summon { .. }) => false,
                };
                t.alive
                    && clonable
                    && (if t.spec.flying { spell.air } else { spell.ground })
                    && dist2(area.center, t.pos) <= r2
                    && t.status().is_none_or(|s| now >= s.immune_until)
                    && !copied.contains(&u)
            })
            .collect();
        if rules::CLONE_NEAREST_FIRST {
            inside.sort_by_key(|&u| (dist2(area.center, self.troops[u].pos), u));
        }
        for u in inside {
            let housing = weight(&self.troops[u]);
            if housing > room {
                continue;
            }
            room -= housing;
            let spec = self.troops[u].spec.clone();
            let abilities = self.armory.unit(&spec.name, spec.level).map(|e| e.abilities.clone()).unwrap_or_default();
            let entry = UnitEntry { level: spec.level, spec, abilities };
            let pos = self.troops[u].pos;
            let c = self.put_summon(&entry, pos, None, Some(now + spell.duplicate_lifetime), None);
            let st = &mut self.troops[c].ext.as_mut().unwrap().status;
            st.set_tag(CLONE_AREA, forever(key));
            st.set_tag(CLONE_OF, forever(u as i64 + 1));
        }
    }

    /// Take back the units within `radius` of `center` while `housing` lasts (rules::RECALL_NEAREST_FIRST), healing
    /// each by `heal_pct` of its maximum and keeping `boost` (speed percent, ticks) for when it comes back. A hero goes
    /// with the units that follow it back (rules::RECALL_TAKES_HEROES_AND_PETS).
    fn recall(&mut self, center: Pos, radius: i64, housing: i64, heal_pct: i64, boost: (i64, i64), except: Option<usize>) {
        let now = self.tick;
        let r2 = radius * radius;
        let heroes_too = rules::RECALL_TAKES_HEROES_AND_PETS;
        let mut inside: Vec<usize> = (0..self.troops.len())
            .filter(|&u| {
                let t = &self.troops[u];
                let kind_ok = match t.kind() {
                    None | Some(UnitKind::Troop | UnitKind::Cc) => true,
                    Some(UnitKind::Hero { .. }) => heroes_too,
                    Some(UnitKind::Pet { .. }) => heroes_too && !t.spec.columns.row().flag("RecallWithMaster"),
                    Some(UnitKind::Siege { .. } | UnitKind::Summon { .. }) => false,
                };
                t.alive && Some(u) != except && kind_ok && dist2(center, t.pos) <= r2 && t.status().is_none_or(|s| now >= s.immune_until)
            })
            .collect();
        if rules::RECALL_NEAREST_FIRST {
            inside.sort_by_key(|&u| (dist2(center, self.troops[u].pos), u));
        }
        let mut room = housing;
        for u in inside {
            let h = self.troops[u].spec.housing;
            if h > room || !self.troops[u].alive {
                continue;
            }
            room -= h;
            self.take_back(u, heal_pct, boost);
            if matches!(self.troops[u].kind(), Some(UnitKind::Hero { .. })) {
                for f in self.followers(u) {
                    self.take_back(f, heal_pct, boost);
                    self.put_tag(f, RECALLED_WITH, u as i64 + 1);
                }
            }
        }
    }

    /// Living units that go back with hero `hero` (RecallWithMaster): its pets with the column, and units with it that
    /// its pets brought (the Phoenix Egg).
    fn followers(&self, hero: usize) -> Vec<usize> {
        let led_by_hero = |m: usize| m == hero || matches!(self.troops[m].kind(), Some(UnitKind::Pet { master }) if *master == hero);
        self.ext_units
            .iter()
            .copied()
            .filter(|&f| {
                let t = &self.troops[f];
                t.alive && t.spec.columns.row().flag("RecallWithMaster") && t.ext.as_ref().and_then(|e| e.master()).is_some_and(led_by_hero)
            })
            .collect()
    }

    /// Recall unit `u`: off the field, healed by `heal_pct`, with `boost` kept for when it comes back. Its abilities end,
    /// but an active NotPausedWhileRecalled one keeps its clock (rules::RECALL_KEEPS_UNPAUSED_ABILITIES).
    fn take_back(&mut self, u: usize, heal_pct: i64, boost: (i64, i64)) {
        let now = self.tick;
        let max = self.troops[u].spec.hp;
        let keep = (self.troops[u].hp + max * heal_pct / 100).min(max).max(1);
        for k in 0..self.ability_count(u) {
            let a = self.state(u, k);
            let spec = a.spec.clone();
            let running = a.active && now < a.ends_at;
            if running && rules::RECALL_KEEPS_UNPAUSED_ABILITIES && spec.columns.row().flag("NotPausedWhileRecalled") {
                continue;
            }
            if running && matches!(spec.duration, Duration::For(_)) {
                self.not_simulated(format!("ability {} paused while recalled (it ends at the recall)", spec.name));
            }
            self.state(u, k).starts_at = None;
            self.end_ability(u, k);
        }
        // Not a death: no TroopDied, no housing died, no death triggers.
        self.troops[u].alive = false;
        let rate = if rules::RECALL_SPEED_BOOST_IS_SPELL_PERCENT { boost.0 } else { 0 };
        let st = &mut self.ensure_ext(u).status;
        st.set_tag(RECALLED, forever(keep));
        st.set_tag(RECALL_BOOST, forever(rate));
        st.set_tag(RECALL_BOOST_TIME, forever(boost.1));
    }

    /// deploy_recalled: put recalled units down at `pos` again (those named `troop`, up to `count`), in troop order. A
    /// hero brings the units that went back with it.
    pub(super) fn deploy_recalled(&mut self, pos: Pos, troop: Option<&str>, count: Option<usize>) {
        let now = self.tick;
        let mut left = count.unwrap_or(usize::MAX);
        let (end, mut at) = (self.troops.len(), None);
        let mut put = 0;
        while let Some(u) = self.next_ext(at, end) {
            at = Some(u);
            if left == 0 {
                break;
            }
            let st = &self.troops[u].ext.as_ref().unwrap().status;
            if st.tag(RECALLED, now) <= 0 || st.tag(RECALLED_WITH, now) > 0 || troop.is_some_and(|n| n != self.troops[u].spec.name) {
                continue;
            }
            let n = self.put_back(u, pos, None);
            if matches!(self.troops[u].kind(), Some(UnitKind::Hero { .. })) {
                self.hero_back(u, n, pos);
            }
            left -= 1;
            put += 1;
        }
        if put == 0 {
            let what = troop.map_or(String::new(), |t| format!(" {t}"));
            self.warnings.push(format!("deploy_recalled at tick {now}: no recalled{what} troops to deploy"));
        }
    }

    /// Recalled unit `u` comes down at `pos` as a new unit with the hit points it kept and its speed boost: a hero
    /// through its slot (its used ability starts stay used), a pet with its master (`master`, else its own), others
    /// as they were.
    fn put_back(&mut self, u: usize, pos: Pos, master: Option<usize>) -> usize {
        let now = self.tick;
        let st = &self.troops[u].ext.as_ref().unwrap().status;
        let (keep, rate, time) = (st.tag(RECALLED, now), st.tag(RECALL_BOOST, now), st.tag(RECALL_BOOST_TIME, now));
        let st = &mut self.ensure_ext(u).status;
        st.set_tag(RECALLED, Timed::NONE);
        st.set_tag(RECALLED_WITH, Timed::NONE);
        let spec = self.troops[u].spec.clone();
        let n = match self.troops[u].kind().cloned() {
            Some(UnitKind::Hero { name, slot, mode }) => {
                let (spec, abilities) = (self.heroes[slot].spec.clone(), self.heroes[slot].abilities.clone());
                let n = self.spawn_unit(spec, pos, Some(UnitKind::Hero { name, slot, mode }), &abilities);
                self.heroes[slot].unit = Some(n);
                for k in 0..abilities.len().min(self.ability_count(u)) {
                    let used = self.state(u, k).activations;
                    let a = self.state(n, k);
                    a.activations = a.activations.max(used);
                }
                n
            }
            Some(UnitKind::Pet { master: own }) => {
                let master = master.unwrap_or(own);
                let abilities = self.armory.unit(&spec.name, spec.level).map(|e| e.abilities.clone()).unwrap_or_default();
                let n = self.spawn_unit(spec, pos, Some(UnitKind::Pet { master }), &abilities);
                if let Some(h) = self.heroes.iter_mut().find(|h| h.pet_unit == Some(u)) {
                    h.pet_unit = Some(n);
                }
                self.active_spells_on_deployed(n);
                self.pet_deployed(n, master);
                n
            }
            kind => {
                let kind = match kind {
                    Some(UnitKind::Cc) => Some(UnitKind::Cc),
                    Some(UnitKind::Summon { owner, expires }) => Some(UnitKind::Summon { owner, expires }),
                    _ => None,
                };
                let abilities = self.armory.unit(&spec.name, spec.level).map(|e| e.abilities.clone()).unwrap_or_default();
                self.spawn_unit(spec, pos, kind, &abilities)
            }
        };
        self.troops[n].hp = keep.min(self.troops[n].spec.hp);
        // A per-damage spawner keeps count of the units it brought, so health it lost before the recall brings no
        // second set (its own ability starts again at deploy, its first check a tick later).
        for k in 0..self.ability_count(u).min(self.ability_count(n)) {
            let (old, new) = (self.ability_spec(u, k), self.ability_spec(n, k));
            if old.name == new.name && new.summon.as_ref().is_some_and(|s| s.per_damage > 0) {
                let done = self.state(u, k).counter;
                self.state(n, k).counter = done;
            }
        }
        // A NotPausedWhileRecalled ability still running goes on for the rest of its time: given again (or the new
        // unit's own of that name), started, and set to end when it would have.
        for k in 0..self.ability_count(u) {
            let a = self.state(u, k);
            if !a.active || a.ends_at <= now {
                continue;
            }
            let (spec, since, ends) = (a.spec.clone(), a.since, a.ends_at);
            self.end_ability(u, k);
            let own = (0..self.ability_count(n)).find(|&j| self.ability_spec(n, j).name == spec.name);
            let j = match own {
                Some(j) => j,
                None => self.give_ability(n, spec),
            };
            if !self.state(n, j).active {
                self.start_ability(n, j);
            }
            let a = self.state(n, j);
            if a.active {
                a.since = since;
                a.ends_at = ends;
            }
        }
        if rate != 0 && time > 0 {
            self.ensure_ext(n).status.speed_pct.raise(rate, now + time, now);
        }
        n
    }

    /// Recalled hero `old` came down again as unit `n` at `pos`: the units that went back with it come down with it,
    /// its pets follow the new unit, and it winds up as a deployed hero does.
    fn hero_back(&mut self, old: usize, n: usize, pos: Pos) {
        let with: Vec<usize> = self.ext_units.iter().copied().filter(|&f| self.tag_of(f, RECALLED_WITH) == old as i64 + 1).collect();
        for f in with {
            let master = matches!(self.troops[f].kind(), Some(UnitKind::Pet { .. })).then_some(n);
            let g = self.put_back(f, pos, master);
            if let Some(UnitKind::Summon { owner, .. }) = self.troops[g].ext.as_mut().map(|e| &mut e.kind) {
                if *owner == Some(old) {
                    *owner = Some(n);
                }
            }
        }
        let (end, mut at) = (self.troops.len(), None);
        while let Some(u) = self.next_ext(at, end) {
            at = Some(u);
            if let Some(e) = self.troops[u].ext.as_mut() {
                if matches!(e.kind, UnitKind::Pet { master } if master == old) {
                    e.kind = UnitKind::Pet { master: n };
                }
            }
        }
        let Some(UnitKind::Hero { slot, .. }) = self.troops[n].kind().cloned() else { return };
        self.hero_deployed(slot, n);
    }

    /// A Revive's first pulse: send it to the nearest fallen hero within TargetingRadius (rules::REVIVE_NEAREST_FALLEN_HERO).
    fn revive_cast(&mut self, area: &Area) {
        let spell = area.spell.clone();
        let now = self.tick;
        let r2 = spell.targeting_radius * spell.targeting_radius;
        let fallen = self
            .heroes
            .iter()
            .filter_map(|h| h.unit)
            .filter(|&u| {
                let t = &self.troops[u];
                !t.alive && t.status().is_some_and(|s| s.tag(REVIVING, now) == 0 && s.tag(RECALLED, now) == 0) && dist2(area.center, t.pos) <= r2
            })
            .min_by_key(|&u| (if rules::REVIVE_NEAREST_FALLEN_HERO { dist2(area.center, self.troops[u].pos) } else { 0 }, u));
        let Some(u) = fallen else {
            self.warnings.push(format!("cast {} at tick {now}: no fallen hero within reach", spell.name));
            return;
        };
        let travel = match spell.targeted_projectile.as_deref().and_then(|p| self.armory.projectile(p)) {
            Some(p) if p.int("FixedTravelTime") > 0 => ms_to_ticks(p.int("FixedTravelTime")),
            Some(p) if p.int("Speed") > 0 => rules::travel_ticks(isqrt(dist2(area.center, self.troops[u].pos)), rules::speed(p.int("Speed"))),
            _ => 0,
        };
        self.ensure_ext(u).status.set_tag(REVIVING, forever(1));
        self.after(travel, Timer { track: Track::Summons, unit: Some(u), ability: None, code: REVIVE, value: spell.resurrect_hp_pct });
    }

    /// Fallen hero `u` comes back where it fell as a new unit with `pct` percent of its health; its slot points at
    /// the new unit, used abilities stay used, and its living pet follows it again.
    fn revive(&mut self, u: usize, pct: i64) {
        let Some(UnitKind::Hero { name, slot, mode }) = self.troops[u].kind().cloned() else { return };
        if self.troops[u].alive || self.heroes[slot].unit != Some(u) {
            return;
        }
        let pos = self.troops[u].pos;
        let (spec, abilities) = (self.heroes[slot].spec.clone(), self.heroes[slot].abilities.clone());
        let n = self.spawn_unit(spec, pos, Some(UnitKind::Hero { name, slot, mode }), &abilities);
        self.heroes[slot].unit = Some(n);
        for k in 0..self.ability_count(u).min(self.ability_count(n)) {
            let used = self.state(u, k).activations;
            let a = self.state(n, k);
            a.activations = a.activations.max(used);
        }
        let mut health = self.max_hp(n) * pct / 100;
        if let Some(cap) = self.globals.int("REVIVE_MAX_HITPOINTS").filter(|&c| c > 0) {
            health = health.min(hp(cap));
        }
        self.troops[n].hp = health.max(1);
        if let Some(p) = self.heroes[slot].pet_unit.filter(|&p| self.troops[p].alive || self.pet_held(p)) {
            if let Some(UnitKind::Pet { master }) = self.troops[p].ext.as_mut().map(|e| &mut e.kind) {
                *master = n;
            }
        }
        self.hero_deployed(slot, n);
    }
}
