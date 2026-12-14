//! Plans and the command queue (core). `schedule` checks a plan's army and actions against what the attacker holds,
//! resolves every spec the plan may need into the armory, and queues commands; `apply_due` applies the commands due
//! at the start of each tick and checks conditional hero abilities. Tracks add work with `after` (timers) and
//! `spawn_later`, and put units down at once with `spawn_unit`.

use super::*;
use crate::ability::AbilitySpec;
use crate::armory::UnitEntry;
use crate::army::build_hero;
use crate::rules::ms_to_ticks;
use defense::Arrival;

/// Something the battle does at the start of a tick.
#[derive(Clone, Debug)]
pub(super) enum Command {
    /// Put a unit down. `player`: deployed by the plan (counts toward housing deployed).
    Spawn {
        unit: UnitEntry,
        pos: Pos,
        kind: Option<UnitKind>,
        player: bool,
    },
    Hero {
        slot: usize,
        pos: Pos,
    },
    /// Press a hero's ability button.
    Ability {
        slot: usize,
    },
    Cast {
        spell: Arc<SpellSpec>,
        pos: Pos,
        source: SpellSource,
    },
    Siege {
        unit: UnitEntry,
        pos: Pos,
    },
    OpenSiege,
    Cc {
        pos: Pos,
    },
    /// Put recalled troops down again (the summons track's deploy_recalled).
    Recalled {
        pos: Pos,
        troop: Option<String>,
        count: Option<usize>,
    },
    #[allow(dead_code)] // queued by `after`, for the track files
    Timer(Timer),
}

/// A hero ability waiting for its condition, checked from tick `from` on.
#[derive(Clone, Debug)]
pub(super) struct Watch {
    pub slot: usize,
    pub from: i64,
    pub when: When,
}

/// Map tiles to position units.
pub(super) fn tile_pos(x: f64, y: f64) -> Pos {
    Pos { x: (x * TILE as f64).round() as i64, y: (y * TILE as f64).round() as i64 }
}

/// How far outside the map spells may land, position units: the export's SPELL_CAST_MAX_TILES_OUTSIDE_MAP.
pub(super) fn cast_margin(data: &GameData) -> i64 {
    data.global_int("SPELL_CAST_MAX_TILES_OUTSIDE_MAP").unwrap_or(rules::DEFAULT_SPELL_CAST_MAX_TILES_OUTSIDE_MAP) * TILE
}

fn within_margin(p: Pos, margin: i64) -> bool {
    let (lo, hi) = (-margin, crate::layout::GRID * TILE + margin);
    (lo..=hi).contains(&p.x) && (lo..=hi).contains(&p.y)
}

/// Whether a spell aimed at tile (x, y) lands, as `schedule` checks a cast: finite, and within the export's
/// SPELL_CAST_MAX_TILES_OUTSIDE_MAP of the map at the position unit the aim rounds to. A spell may land anywhere
/// there, red zone included.
pub fn cast_lands(data: &GameData, x: f64, y: f64) -> bool {
    x.is_finite() && y.is_finite() && within_margin(tile_pos(x, y), cast_margin(data))
}

impl Battle {
    /// Queue a plan: its army (the first plan with one sets it), its `deploys`, then its `actions`, in order. Each
    /// action spends from what the attacker holds; an action the army cannot pay for, or that names something the
    /// army lacks, becomes a warning and is skipped. A deploy of a troop the export lacks is an error, as before.
    /// May be called again mid-battle; past ticks apply on the next step.
    pub fn schedule(&mut self, data: &GameData, plan: &Plan) -> Result<(), String> {
        if let Some(seed) = plan.seed {
            self.seed(seed);
        }
        if let Some(army) = &plan.army {
            self.set_army(data, army);
        }
        if let Some(on) = plan.auto_abilities_on_ko {
            self.auto_abilities_on_ko = on;
        }
        let mut batch: Vec<(i64, Command)> = Vec::new();
        for d in &plan.deploys {
            self.plan_deploy(data, d, &mut batch)?;
        }
        for a in &plan.actions {
            self.plan_action(data, a, &mut batch)?;
        }
        self.queue.extend(batch);
        self.queue[self.next_command..].sort_by_key(|c| c.0);
        let missing = std::mem::take(&mut Arc::make_mut(&mut self.armory).missing);
        for m in missing {
            self.warn_once(format!("not simulated: {m}, missing from the export"));
        }
        Ok(())
    }

    fn set_army(&mut self, data: &GameData, army: &Loadout) {
        if self.army_set {
            self.warnings.push("army: already set by an earlier plan; this one is ignored".into());
            return;
        }
        self.army_set = true;
        let (legal, problems) = army.check(data);
        self.warnings.extend(problems.into_iter().map(|p| format!("army: {p}")));
        for h in &legal.heroes {
            match self.build_slot(data, h) {
                Ok(slot) => self.heroes.push(slot),
                Err(e) => self.warnings.push(format!("army: hero {}: {e}", h.name)),
            }
        }
        for name in legal.cc_troops.keys() {
            match Arc::make_mut(&mut self.armory).add_troop(data, name, None) {
                Ok(unit) => self.super_troop_level_warn(&unit),
                Err(e) => self.warnings.push(format!("army: clan castle troop {name}: {e}")),
            }
        }
        self.reserve = Reserve {
            troops: (!legal.troops.is_empty()).then(|| legal.troops.clone()),
            spells: legal.spells.clone(),
            cc_spells: legal.cc_spells.clone(),
            cc: !legal.cc_troops.is_empty(),
            cc_troops: legal.cc_troops.clone(),
            heroes: vec![true; self.heroes.len()],
            siege: legal.siege.clone(),
            sieges_used: 0,
        };
    }

    /// A hero ready to deploy: its spec with equipment, its abilities resolved (an equipment spell becomes a
    /// permanent aura, rules::EQUIPMENT_SPELL_IS_PERMANENT_AURA), and its pet.
    fn build_slot(&mut self, data: &GameData, h: &HeroLoadout) -> Result<HeroSlot, String> {
        let b = build_hero(data, h)?;
        let armory = Arc::make_mut(&mut self.armory);
        let mut abilities = Vec::new();
        for (name, level, spell) in &b.abilities {
            if *spell {
                if rules::EQUIPMENT_SPELL_IS_PERMANENT_AURA {
                    abilities.push(armory.insert_ability(data, AbilitySpec::permanent_aura(name, *level)));
                }
            } else if let Some(a) = armory.add_ability(data, name, Some(*level), &h.name) {
                abilities.push(a);
            }
        }
        // The hero's own attack projectile (its Speed gives the travel time of its hits; hits track).
        for p in b.spec.columns.row().text("Projectile").into_iter().flat_map(|p| p.split(';')).map(str::trim).filter(|p| !p.is_empty()) {
            armory.add_projectile(data, p, &h.name);
        }
        let pet = h.pet.as_ref().and_then(|p| armory.add_unit(data, p, h.pet_level, &h.name));
        let mode = h.mode.unwrap_or(if rules::DEFAULT_ALT_MODE_IS_AIR { HeroMode::Air } else { HeroMode::Ground });
        Ok(HeroSlot {
            name: h.name.clone(),
            mode,
            spec: Arc::new(b.spec),
            abilities,
            equipment: b.equipment,
            heal_on_activation: b.heal_on_activation,
            pet,
            unit: None,
            pet_unit: None,
            deployed_at: None,
            presses: 0,
        })
    }

    fn plan_deploy(&mut self, data: &GameData, d: &Deploy, batch: &mut Vec<(i64, Command)>) -> Result<(), String> {
        let entry = Arc::make_mut(&mut self.armory).add_troop(data, &d.troop, d.level)?;
        if d.level.is_none() {
            self.super_troop_level_warn(&entry);
        }
        if d.tick >= BATTLE_TICKS {
            self.warnings.push(format!("deploy {} at tick {}: after the time limit ({BATTLE_TICKS}), skipped", d.troop, d.tick));
            return Ok(());
        }
        if !self.placeable(&format!("deploy {}", d.troop), d.tick, d.x, d.y) {
            return Ok(());
        }
        let mut count = d.count;
        if let Some(troops) = &mut self.reserve.troops {
            let have = troops.get(&d.troop).copied().unwrap_or(0);
            if have < count {
                self.warnings.push(format!("deploy {count}x {} at tick {}: only {have} left in the army, {have} deployed", d.troop, d.tick));
                count = have;
            }
            if let Some(n) = troops.get_mut(&d.troop) {
                *n -= count;
            }
        }
        let pos = tile_pos(d.x, d.y);
        for _ in 0..count {
            batch.push((d.tick.max(0), Command::Spawn { unit: entry.clone(), pos, kind: None, player: true }));
        }
        Ok(())
    }

    fn plan_action(&mut self, data: &GameData, a: &Action, batch: &mut Vec<(i64, Command)>) -> Result<(), String> {
        let tick = a.tick().max(0);
        if tick >= BATTLE_TICKS {
            self.warnings.push(format!("{} at tick {tick}: after the time limit ({BATTLE_TICKS}), skipped", a.kind_name()));
            return Ok(());
        }
        let place = match a {
            Action::DeployHero { x, y, .. }
            | Action::DeploySiege { x, y, .. }
            | Action::DeployCc { x, y, .. }
            | Action::DeployRecalled { x, y, .. } => Some((*x, *y)),
            _ => None,
        };
        if let Some((x, y)) = place {
            if !self.placeable(a.kind_name(), tick, x, y) {
                return Ok(());
            }
        }
        match a {
            Action::Deploy(d) => return self.plan_deploy(data, d, batch),
            Action::DeployHero { hero, x, y, .. } => match self.slot_of(hero) {
                None => self.warnings.push(format!("deploy_hero {hero} at tick {tick}: not in the army")),
                Some(s) if !self.reserve.heroes[s] => self.warnings.push(format!("deploy_hero {hero} at tick {tick}: already deployed")),
                Some(s) => {
                    self.reserve.heroes[s] = false;
                    batch.push((tick, Command::Hero { slot: s, pos: tile_pos(*x, *y) }));
                }
            },
            Action::Ability { hero, tick: at, when } => match (self.slot_of(hero), at, when) {
                (None, ..) => self.warnings.push(format!("ability for {hero}: not in the army")),
                (Some(s), _, Some(w)) => self.watches.push(Watch { slot: s, from: at.unwrap_or(0), when: *w }),
                (Some(s), Some(t), None) => batch.push(((*t).max(0), Command::Ability { slot: s })),
                (Some(_), None, None) => self.warnings.push(format!("ability for {hero}: needs a tick or a when")),
            },
            Action::Cast { spell, level, x, y, source, .. } => {
                let pos = tile_pos(*x, *y);
                let held = match source {
                    SpellSource::Camp => self.reserve.spells.get(spell).copied(),
                    SpellSource::Cc => self.reserve.cc_spells.get(spell).copied(),
                };
                let from = if *source == SpellSource::Camp { "army" } else { "clan castle" };
                if rules::SPELLS_NEED_LOADOUT && held.unwrap_or(0) == 0 {
                    self.warnings.push(format!("cast {spell} at tick {tick}: none left in the {from}"));
                    return Ok(());
                }
                if !self.castable(pos) {
                    self.warnings.push(format!("cast {spell} at tick {tick}: ({x}, {y}) is too far outside the map"));
                    return Ok(());
                }
                let Some(spec) = Arc::make_mut(&mut self.armory).add_spell(data, spell, *level, "plan") else {
                    self.warnings.push(format!("cast {spell} at tick {tick}: no such spell in the export"));
                    return Ok(());
                };
                let pool = if *source == SpellSource::Camp { &mut self.reserve.spells } else { &mut self.reserve.cc_spells };
                if let Some(n) = pool.get_mut(spell).filter(|n| **n > 0) {
                    *n -= 1;
                }
                batch.push((tick, Command::Cast { spell: spec, pos, source: *source }));
            }
            Action::DeploySiege { x, y, .. } => {
                let Some(name) = self.reserve.siege.clone().filter(|_| self.reserve.sieges_used < rules::SIEGES_PER_BATTLE) else {
                    self.warnings.push(format!("deploy_siege at tick {tick}: no siege machine left in the army"));
                    return Ok(());
                };
                match Arc::make_mut(&mut self.armory).add_troop(data, &name, None) {
                    Ok(unit) => {
                        self.reserve.siege = None;
                        self.reserve.sieges_used += 1;
                        batch.push((tick, Command::Siege { unit, pos: tile_pos(*x, *y) }));
                    }
                    Err(e) => self.warnings.push(format!("deploy_siege at tick {tick}: {e}")),
                }
            }
            Action::OpenSiege { .. } => batch.push((tick, Command::OpenSiege)),
            Action::DeployCc { x, y, .. } => {
                if !self.reserve.cc {
                    self.warnings.push(format!("deploy_cc at tick {tick}: the clan castle is empty or already deployed"));
                    return Ok(());
                }
                self.reserve.cc = false;
                batch.push((tick, Command::Cc { pos: tile_pos(*x, *y) }));
            }
            Action::DeployRecalled { x, y, troop, count, .. } => {
                batch.push((tick, Command::Recalled { pos: tile_pos(*x, *y), troop: troop.clone(), count: *count }));
            }
        }
        Ok(())
    }

    /// Whether a unit may be put down at tile (x, y): finite and within rules::MAP_BORDER_TILES of the map (the ground
    /// the battle models); otherwise a warning says the action is skipped.
    fn placeable(&mut self, what: &str, tick: i64, x: f64, y: f64) -> bool {
        let (lo, hi) = (-rules::MAP_BORDER_TILES as f64, (crate::layout::GRID + rules::MAP_BORDER_TILES) as f64);
        let ok = x.is_finite() && y.is_finite() && (lo..=hi).contains(&x) && (lo..=hi).contains(&y);
        if !ok {
            self.warnings.push(format!("{what} at tick {tick}: ({x}, {y}) is off the deployable ground ({lo}..={hi} tiles), skipped"));
        }
        ok
    }

    /// Whether a spell may land here: within SPELL_CAST_MAX_TILES_OUTSIDE_MAP of the map.
    fn castable(&self, p: Pos) -> bool {
        within_margin(p, self.cast_margin)
    }

    fn slot_of(&self, hero: &str) -> Option<usize> {
        self.heroes.iter().position(|h| h.name == hero)
    }

    /// Apply the commands due now (in the order they were queued within a tick), then conditional hero abilities.
    pub(super) fn apply_due(&mut self, now: i64) {
        while self.next_command < self.queue.len() && self.queue[self.next_command].0 <= now {
            let command = self.queue[self.next_command].1.clone();
            self.next_command += 1;
            self.apply(command);
        }
        if !self.watches.is_empty() {
            self.check_watches(now);
        }
    }

    fn apply(&mut self, command: Command) {
        let now = self.tick;
        match command {
            Command::Spawn { unit, pos, kind, player } => {
                if player {
                    self.housing_deployed += unit.spec.housing;
                    self.came_onto_field(unit.spec.housing, Arrival::Unit);
                }
                self.spawn_unit(unit.spec, pos, kind, &unit.abilities);
            }
            Command::Hero { slot, pos } => self.deploy_hero(slot, pos),
            Command::Ability { slot } => self.press(slot),
            Command::Cast { spell, pos, source } => {
                let (x, y) = (pos.x as f64 / TILE as f64, pos.y as f64 / TILE as f64);
                self.events.push(Event::SpellCast { tick: now, spell: spell.name.clone(), x, y, source });
                self.came_onto_field(spell.housing, Arrival::Spell);
                self.cast_attack(spell, pos, now, Some(source));
            }
            Command::Siege { unit, pos } => {
                let cargo = self.take_cc_troops();
                self.housing_deployed += unit.spec.housing;
                self.came_onto_field(unit.spec.housing, Arrival::Unit);
                let i = self.spawn_unit(unit.spec, pos, Some(UnitKind::Siege { cargo, opened: false }), &unit.abilities);
                self.siege_deployed(i);
            }
            Command::OpenSiege => {
                let siege = self
                    .ext_units
                    .iter()
                    .copied()
                    .find(|&i| self.troops[i].alive && matches!(self.troops[i].kind(), Some(UnitKind::Siege { opened: false, .. })));
                match siege {
                    Some(i) => self.open_siege(i),
                    None => self.warnings.push(format!("open_siege at tick {now}: no unopened siege machine on the field")),
                }
            }
            Command::Cc { pos } => {
                let cargo = self.take_cc_troops();
                if cargo.is_empty() {
                    self.warnings.push(format!("deploy_cc at tick {now}: the clan castle troops are already out"));
                    return;
                }
                self.put_down_cc(cargo, pos);
            }
            Command::Recalled { pos, troop, count } => self.deploy_recalled(pos, troop.as_deref(), count),
            Command::Timer(t) => self.run_timer(t),
        }
    }

    /// The Clan Castle troops still held, as specs in name order; the reserve no longer holds them.
    fn take_cc_troops(&mut self) -> Vec<Arc<TroopSpec>> {
        let troops = std::mem::take(&mut self.reserve.cc_troops);
        let mut out = Vec::new();
        for (name, count) in troops {
            match self.armory.unit(&name, 0) {
                Some(u) => out.extend(std::iter::repeat_n(u.spec.clone(), count)),
                None => self.warnings.push(format!("clan castle troop {name}: not resolved")),
            }
        }
        out
    }

    /// Clan Castle troops onto the field at `pos`, rules::CC_DEPLOY_GAP_MS apart.
    fn put_down_cc(&mut self, cargo: Vec<Arc<TroopSpec>>, pos: Pos) {
        let now = self.tick;
        self.events.push(Event::CcReleased { tick: now, count: cargo.len() });
        self.came_onto_field(cargo.iter().map(|s| s.housing).sum(), Arrival::CastleUnit);
        let gap = ms_to_ticks(rules::CC_DEPLOY_GAP_MS);
        for (k, spec) in cargo.into_iter().enumerate() {
            let abilities = self.armory.unit(&spec.name, spec.level).map(|u| u.abilities.clone()).unwrap_or_default();
            if gap == 0 || k == 0 {
                self.spawn_unit(spec, pos, Some(UnitKind::Cc), &abilities);
            } else {
                let unit = UnitEntry { level: spec.level, spec, abilities };
                self.spawn_later(now + k as i64 * gap, unit, pos, Some(UnitKind::Cc));
            }
        }
    }

    /// Let a siege machine's cargo out where it stands (once): SiegeOpened, then the troops as Clan Castle units.
    pub(super) fn release_cargo(&mut self, i: usize) {
        let Some(ext) = self.troops[i].ext.as_mut() else { return };
        let UnitKind::Siege { cargo, opened } = &mut ext.kind else { return };
        if *opened {
            return;
        }
        *opened = true;
        let cargo = std::mem::take(cargo);
        self.events.push(Event::SiegeOpened { tick: self.tick, siege: self.troops[i].spec.name.clone(), id: i });
        if !cargo.is_empty() {
            self.put_down_cc(cargo, self.troops[i].pos);
        }
    }

    fn deploy_hero(&mut self, slot: usize, pos: Pos) {
        let now = self.tick;
        let h = &self.heroes[slot];
        let (spec, abilities, name, mode, pet) = (h.spec.clone(), h.abilities.clone(), h.name.clone(), h.mode, h.pet.clone());
        self.events.push(Event::HeroDeployed { tick: now, hero: name.clone(), id: self.troops.len() });
        if !rules::DEPLOYED_HOUSING_COUNTS_PLAYER_DEPLOYS {
            self.housing_deployed += spec.housing;
        }
        self.came_onto_field(spec.housing, Arrival::Hero);
        let i = self.spawn_unit(spec, pos, Some(UnitKind::Hero { name, slot, mode }), &abilities);
        self.heroes[slot].unit = Some(i);
        self.heroes[slot].deployed_at = Some(now);
        if let (Some(pet), true) = (pet, rules::PET_DEPLOYS_WITH_HERO) {
            self.came_onto_field(pet.spec.housing, Arrival::Pet);
            let p = self.place_pet(pet, pos, i);
            self.heroes[slot].pet_unit = Some(p);
        }
        self.hero_deployed(slot, i);
    }

    /// The hero's ability button: ends abilities with DeactivateAfterPlayerInput, then starts its player-input abilities
    /// (fire_player_abilities). Pressing when nothing can start, or when the button was used (by an earlier press or a
    /// knock-out, knocked_out), is a warning.
    pub(super) fn press(&mut self, slot: usize) {
        let now = self.tick;
        let name = self.heroes[slot].name.clone();
        let Some(i) = self.heroes[slot].unit.filter(|&i| self.troops[i].alive) else {
            self.warnings.push(format!("ability for {name} at tick {now}: the hero is not on the field"));
            return;
        };
        if rules::HERO_ABILITY_ONCE && self.heroes[slot].presses > 0 {
            self.warnings.push(format!("ability for {name} at tick {now}: already used"));
            return;
        }
        for k in 0..self.ability_count(i) {
            if self.ability_spec(i, k).end_on_player_input {
                self.end_ability(i, k);
            }
        }
        if self.fire_player_abilities(slot, i, false).0 == 0 {
            self.warnings
                .push(format!("ability for {name} at tick {now}: nothing to activate (no charges left, cooling down, or no player ability)"));
        }
    }

    /// Start hero `slot`'s (unit `i`'s) player-input abilities, all of them (rules::PLAYER_INPUT_FIRES_ALL), or only
    /// those with SimulatePlayerInputOnDeath when `ko`. When one starts the button counts as used and the equipment's
    /// HealOnActivation follows through the status track's equipment_heal. Returns how many started, and whether
    /// anything that started heals on activation (one of them, or the equipment).
    fn fire_player_abilities(&mut self, slot: usize, i: usize, ko: bool) -> (usize, bool) {
        let (mut started, mut heals) = (0, false);
        for k in 0..self.ability_count(i) {
            let spec = self.ability_spec(i, k);
            let heal = spec.heal.on_activation > 0;
            if spec.trigger == crate::ability::Trigger::PlayerInput && (!ko || spec.input_on_death) && self.try_start(i, k) {
                started += 1;
                heals |= heal;
                if !rules::PLAYER_INPUT_FIRES_ALL {
                    break;
                }
            }
        }
        if started > 0 {
            self.heroes[slot].presses += 1;
            let heal = self.heroes[slot].heal_on_activation;
            if heal > 0 {
                self.equipment_heal(i, heal);
                heals = true;
            }
        }
        (started, heals)
    }

    /// Attacking unit `t`, standing, is about to take `damage` (after shields) that would knock it out. With the
    /// attacker's "Automatically use Abilities on KO" setting on (Plan::auto_abilities_on_ko, rules::AUTO_ABILITIES_ON_KO)
    /// a hero whose button is unused starts its player abilities that have SimulatePlayerInputOnDeath, as the button
    /// would, before the hit lands, so their heals count; a later press then finds the button used. If one started and
    /// the equipment or one of those abilities heals on activation, the hit leaves the hero at least one hundredth
    /// (rules::KO_ABILITIES_KEEP_HERO_UP). Returns the damage the hit then does. Other units are left to their death (of
    /// the 18.600.7 rows only Sneezy's transform, a pet's ActiveAfterPlaceCommand ability, has the column, and the
    /// client's non-hero path for it is not modelled here).
    pub(super) fn knocked_out(&mut self, t: usize, damage: i64) -> i64 {
        let Some(UnitKind::Hero { slot, .. }) = self.troops[t].kind() else {
            return damage;
        };
        let slot = *slot;
        if !self.auto_abilities_on_ko || self.heroes[slot].unit != Some(t) || (rules::HERO_ABILITY_ONCE && self.heroes[slot].presses > 0) {
            return damage;
        }
        let (started, heals) = self.fire_player_abilities(slot, t, true);
        if rules::KO_ABILITIES_KEEP_HERO_UP && started > 0 && heals {
            damage.min(self.troops[t].hp - 1)
        } else {
            damage
        }
    }

    fn check_watches(&mut self, now: i64) {
        let watches = std::mem::take(&mut self.watches);
        let mut keep = Vec::new();
        for w in watches {
            let slot = &self.heroes[w.slot];
            let Some(i) = slot.unit else {
                keep.push(w);
                continue;
            };
            if !self.troops[i].alive {
                self.warnings.push(format!("ability for {} ({:?}): the hero died first", slot.name, w.when));
                continue;
            }
            if now < w.from {
                keep.push(w);
                continue;
            }
            let due = match w.when {
                When::HpBelowPct(p) => self.troops[i].hp * 100 < self.max_hp(i) * p,
                When::PercentAtLeast(p) => self.percent() >= p,
                When::AfterDeployMs(ms) => now >= slot.deployed_at.unwrap_or(now) + ms_to_ticks(ms),
                When::ArmyHpBelowPct(p) => {
                    let (hp, max) = (0..self.troops.len())
                        .filter(|&t| self.troops[t].alive)
                        .fold((0, 0), |(hp, max), t| (hp + self.troops[t].hp, max + self.max_hp(t)));
                    hp * 100 < max * p
                }
            };
            if due {
                self.press(w.slot);
            } else {
                keep.push(w);
            }
        }
        keep.append(&mut self.watches);
        self.watches = keep;
    }

    /// Put a unit down now: a Deployed event, then the troop. A unit with a kind or abilities gets an extension, and
    /// its deploy-time abilities start (FromDeploy, AfterPlaceCommand). Returns its troop index.
    pub(super) fn spawn_unit(&mut self, spec: Arc<TroopSpec>, pos: Pos, kind: Option<UnitKind>, abilities: &[Arc<AbilitySpec>]) -> usize {
        let i = self.troops.len();
        self.events.push(Event::Deployed { tick: self.tick, troop: spec.name.clone(), id: i });
        for column in spec.unmodelled.clone() {
            self.not_simulated(format!("{} {column}", spec.name));
        }
        // A bunker (the Furnace) needs an extension for its clock (siege track's bunker_behaviour), and a row the
        // troop-rows track reads one for its tags and on-hit entries.
        let extended = spec.bunker || spec.row_track;
        // A pet comes onto the field when its SpawnDelay is over (pets track), active spells reach it then.
        let pet = matches!(kind, Some(UnitKind::Pet { .. }));
        self.troops.push(Troop::new(spec, pos));
        if kind.is_some() || !abilities.is_empty() || extended {
            self.troops[i].ext = Some(Box::new(UnitExt::new(kind.unwrap_or(UnitKind::Troop), self.tick)));
            self.ext_units.push(i);
            for a in abilities {
                self.give_ability(i, a.clone());
            }
            self.troop_row_deployed(i);
        }
        if !pet && !self.areas.is_empty() {
            self.active_spells_on_deployed(i);
        }
        i
    }

    /// Put a unit down at tick `at` (not before the next tick).
    pub(super) fn spawn_later(&mut self, at: i64, unit: UnitEntry, pos: Pos, kind: Option<UnitKind>) {
        self.enqueue(at, Command::Spawn { unit, pos, kind, player: false });
    }

    /// Wake a track at the start of tick now + delay (at least the next tick): its `*_timer` function gets `timer`.
    #[allow(dead_code)] // for the track files
    pub(super) fn after(&mut self, delay: i64, timer: Timer) {
        self.enqueue(self.tick + delay.max(1), Command::Timer(timer));
    }

    fn enqueue(&mut self, at: i64, command: Command) {
        let at = at.max(self.tick + 1);
        let k = self.next_command + self.queue[self.next_command..].partition_point(|c| c.0 <= at);
        self.queue.insert(k, (at, command));
    }

    fn run_timer(&mut self, t: Timer) {
        match t.track {
            Track::Status => self.status_timer(t),
            Track::Strike => self.strike_timer(t),
            Track::Hits => self.hits_timer(t),
            Track::Summons => self.summons_timer(t),
            Track::Heroes => self.heroes_timer(t),
            Track::Pets => self.pets_timer(t),
            Track::Siege => self.siege_timer(t),
            Track::Troops => self.troops_timer(t),
        }
    }

    /// A warning given once per battle however often it comes up.
    pub(super) fn warn_once(&mut self, warning: String) {
        if !self.warned.contains(&warning) {
            self.warned.insert(warning.clone());
            self.warnings.push(warning);
        }
    }

    /// warn_once("not simulated: {what}").
    pub(super) fn not_simulated(&mut self, what: impl std::fmt::Display) {
        self.warn_once(format!("not simulated: {what}"));
    }

    /// A super troop (EnabledBySuperLicence) given no level fights at its own table's highest level, not at one derived
    /// from its original troop's (the SUPER_TROOP_LEVEL_IS_ITS_OWN note in rules).
    fn super_troop_level_warn(&mut self, unit: &UnitEntry) {
        if unit.spec.columns.row().flag("EnabledBySuperLicence") {
            self.not_simulated(format!(
                "super troop level from its original troop's (MinOriginalLevel): {} fights at level {}",
                unit.spec.name, unit.level
            ));
        }
    }

    /// An attacking spell at `center`, its first pulse rules::attack_spell_first_hit after tick `at`.
    pub(super) fn cast_attack(&mut self, spell: Arc<SpellSpec>, center: Pos, at: i64, source: Option<SpellSource>) {
        if spell.boost_defenders {
            self.not_simulated(format!("spell {} BoostDefenders on the attacking side", spell.name));
        }
        self.spell_globals_warn(&spell);
        let next = at + rules::attack_spell_first_hit(&spell);
        self.areas_cast += 1;
        let serial = self.areas_cast;
        self.areas.push(Area {
            next,
            hits_left: spell.hits,
            center,
            spell,
            side: Side::Attack,
            owner: None,
            bound: None,
            follow: false,
            source,
            serial,
        });
    }

    /// Spell globals the battle reads but does not model, warned once when a spell they concern is cast (either side's:
    /// Battle::cast too).
    pub(super) fn spell_globals_warn(&mut self, spell: &SpellSpec) {
        let row = spell.columns.row();
        if row.int("PoisonDPS") > 0 && self.globals.flag("USE_POISON_AVOIDANCE") == Some(true) {
            self.not_simulated("global USE_POISON_AVOIDANCE (units walk into a poison cloud as if it were not there)");
        }
        if spell.jump > 0 && self.globals.flag("USE_WALL_WEIGHTS_FOR_JUMP_SPELL") == Some(true) {
            self.not_simulated("global USE_WALL_WEIGHTS_FOR_JUMP_SPELL (a jumping unit routes as if walls were open ground)");
        }
    }

    /// An attacking spell from unit `i`: at its feet now, bound to ability `k` when given (it ends with it), and
    /// moving with the unit when `follow` (an aura).
    pub(super) fn cast_owned(&mut self, spell: Arc<SpellSpec>, i: usize, k: Option<usize>, follow: bool) {
        let (center, now) = (self.troops[i].pos, self.tick);
        let next = now + rules::attack_spell_first_hit(&spell);
        self.areas_cast += 1;
        let serial = self.areas_cast;
        let area = Area {
            next,
            hits_left: spell.hits,
            center,
            spell,
            side: Side::Attack,
            owner: Some(i),
            bound: k.map(|k| (i, k)),
            follow,
            source: None,
            serial,
        };
        self.areas.push(area);
    }

    /// What the attacker still holds.
    pub fn reserve(&self) -> &Reserve {
        &self.reserve
    }

    /// The loadout's heroes and where they are.
    pub fn heroes(&self) -> &[HeroSlot] {
        &self.heroes
    }

    /// Maximum hit points of attacking unit `i` now, hundredths: its spec's, changed by the status track (a
    /// HealthOverride, PercentHealthIncrease, extra health such as a Life Gem's).
    pub fn troop_max_hp(&self, i: usize) -> i64 {
        self.max_hp(i)
    }

    /// The troop index of a deployed hero.
    pub fn hero_unit(&self, name: &str) -> Option<usize> {
        self.heroes.iter().find(|h| h.name == name).and_then(|h| h.unit)
    }

    /// Specs resolved for this battle (units, spells, abilities, projectiles by name and level).
    pub fn armory(&self) -> &Armory {
        &self.armory
    }

    /// Spells on the ground now, both sides.
    pub fn spells_on_field(&self) -> Vec<SpellView> {
        self.areas
            .iter()
            .map(|a| SpellView {
                name: a.spell.name.clone(),
                side: a.side,
                center: a.center,
                next: a.next,
                hits_left: a.hits_left,
                owner: a.owner,
                source: a.source,
            })
            .collect()
    }

    /// Troop indices of units with an extension (heroes, pets, sieges, Clan Castle troops, summons, units with
    /// abilities or statuses), in troop-index order.
    pub fn ext_units(&self) -> &[usize] {
        &self.ext_units
    }
}
