//! Every spec a battle may need while it runs, resolved from the export when a plan is scheduled. A running battle
//! keeps no reference to the export, so units, spells, abilities and projectiles that abilities, spells, pets and
//! siege machines name are built here once, following those names through the columns that hold them, and looked up
//! by name and level afterwards (level 0 means the highest level resolved).

use crate::ability::{listed, AbilitySpec};
use crate::data::{Columns, GameData, Row, Section};
use crate::spec::{SpellSpec, Travel, TroopSpec};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// How deep references are followed (an ability naming a spell naming a unit naming an ability...).
const MAX_DEPTH: usize = 8;

#[derive(Clone, Debug)]
pub struct UnitEntry {
    pub level: usize,
    pub spec: Arc<TroopSpec>,
    /// The unit's own SpecialAbilities at their listed levels.
    pub abilities: Vec<Arc<AbilitySpec>>,
}

#[derive(Clone, Debug, Default)]
pub struct Armory {
    units: HashMap<String, Vec<UnitEntry>>,
    spells: HashMap<String, Vec<(usize, Arc<SpellSpec>)>>,
    abilities: HashMap<String, Vec<(usize, Arc<AbilitySpec>)>>,
    projectiles: HashMap<String, Columns>,
    seen: HashSet<(u8, String, usize)>,
    /// References that did not resolve, as "kind name (named by X)"; the battle turns them into warnings.
    pub missing: Vec<String>,
}

/// The entry at `level`; else the highest below it (a level past the export's last resolves to the last); else the
/// lowest. Level 0: the highest.
fn pick<T>(entries: Option<&Vec<T>>, level: usize, level_of: impl Fn(&T) -> usize) -> Option<&T> {
    let entries = entries?;
    if level == 0 {
        return entries.iter().max_by_key(|e| level_of(e));
    }
    entries
        .iter()
        .find(|e| level_of(e) == level)
        .or_else(|| entries.iter().filter(|e| level_of(e) < level).max_by_key(|e| level_of(e)))
        .or_else(|| entries.iter().min_by_key(|e| level_of(e)))
}

impl Armory {
    /// A unit at a level (0: the highest resolved).
    pub fn unit(&self, name: &str, level: usize) -> Option<&UnitEntry> {
        pick(self.units.get(name), level, |e| e.level)
    }

    /// A spell at a level (0: the highest resolved).
    pub fn spell(&self, name: &str, level: usize) -> Option<&Arc<SpellSpec>> {
        pick(self.spells.get(name), level, |e| e.0).map(|e| &e.1)
    }

    /// An ability at a level (0: the highest resolved).
    pub fn ability(&self, name: &str, level: usize) -> Option<&Arc<AbilitySpec>> {
        pick(self.abilities.get(name), level, |e| e.0).map(|e| &e.1)
    }

    /// A projectile's columns (Speed, HitSpell, MaxBounceDistance, DontTrackTarget, FixedTravelTime...).
    pub fn projectile(&self, name: &str) -> Option<Row<'_>> {
        self.projectiles.get(name).map(Columns::row)
    }

    /// A trained troop from the troops table (plan deploys, Clan Castle troops, siege machines), with its abilities.
    pub fn add_troop(&mut self, data: &GameData, name: &str, level: Option<usize>) -> Result<UnitEntry, String> {
        let row = data.row(Section::Troops, name, level)?;
        Ok(self.add_unit_row(data, name, row, 0))
    }

    /// Any unit an ability, spell, pet or siege can bring (troops, referenced characters, heroes, pets).
    pub fn add_unit(&mut self, data: &GameData, name: &str, level: Option<usize>, by: &str) -> Option<UnitEntry> {
        self.unit_at(data, name, level, by, 0)
    }

    /// A unit built elsewhere (a hero with its equipment), so lookups by name find it.
    pub fn insert_unit(&mut self, entry: UnitEntry) {
        let list = self.units.entry(entry.spec.name.clone()).or_default();
        list.retain(|e| e.level != entry.level);
        list.push(entry);
    }

    /// A spell from either spells table at a level (None: the highest), with what it names.
    pub fn add_spell(&mut self, data: &GameData, name: &str, level: Option<usize>, by: &str) -> Option<Arc<SpellSpec>> {
        self.spell_at(data, name, level, by, 0)
    }

    /// A special ability at a level (None: the highest), with what it names.
    pub fn add_ability(&mut self, data: &GameData, name: &str, level: Option<usize>, by: &str) -> Option<Arc<AbilitySpec>> {
        self.ability_at(data, name, level, by, 0)
    }

    /// An ability built elsewhere (an equipment spell carried as a permanent aura), with what it names.
    pub fn insert_ability(&mut self, data: &GameData, spec: AbilitySpec) -> Arc<AbilitySpec> {
        let spec = Arc::new(spec);
        self.follow_ability(data, &spec, 0);
        spec
    }

    /// A projectile by name (a hero's own Projectile column), with the spell it delivers.
    pub fn add_projectile(&mut self, data: &GameData, name: &str, by: &str) {
        self.projectile_at(data, name, by, 0);
    }

    /// A unit already resolved at exactly this level (the cache check while resolving; lookups use `unit`).
    fn unit_exact(&self, name: &str, level: usize) -> Option<&UnitEntry> {
        self.units.get(name)?.iter().find(|e| e.level == level)
    }

    fn unit_at(&mut self, data: &GameData, name: &str, level: Option<usize>, by: &str, depth: usize) -> Option<UnitEntry> {
        let Some(row) = data.unit(name, level) else {
            self.missing.push(format!("unit {name} (named by {by})"));
            return None;
        };
        if let Some(e) = self.unit_exact(name, row.level()) {
            return Some(e.clone());
        }
        Some(self.add_unit_row(data, name, row, depth))
    }

    fn add_unit_row(&mut self, data: &GameData, name: &str, row: Row<'_>, depth: usize) -> UnitEntry {
        if let Some(e) = self.unit_exact(name, row.level()) {
            return e.clone();
        }
        let mut troop = TroopSpec::from_row(name, row);
        troop.travel = row.text("Projectile").and_then(|p| data.projectile(p.split(';').next()?.trim())).and_then(|p| Travel::of(&p));
        let spec = Arc::new(troop);
        // Insert first, so a unit whose ability names the unit again stops here.
        self.insert_unit(UnitEntry { level: row.level(), spec: spec.clone(), abilities: Vec::new() });
        let mut abilities = Vec::new();
        if depth < MAX_DEPTH {
            for (a, l) in listed(&row, "SpecialAbilities", "SpecialAbilitiesLevel") {
                if let Some(spec) = self.ability_at(data, &a, Some(l), name, depth + 1) {
                    abilities.push(spec);
                }
            }
            // From the spec's columns, where BunkerTroops holds its whole list (TroopSpec::columns_of).
            let columns = spec.columns.clone();
            for column in ["SecondaryTroop", "SummonTroop", "BunkerTroops"] {
                for unit in columns.row().text(column).into_iter().flat_map(|t| t.split(';')).map(str::trim).filter(|t| !t.is_empty()) {
                    self.unit_at(data, unit, None, name, depth + 1);
                }
            }
            // A pet's summons come at its row's SummonLevel (Sneezy's Booger follows Sneezy's level).
            if let (Some(unit), level @ 1..) = (row.text("SummonTroop").filter(|t| !t.contains(';')), row.int("SummonLevel")) {
                self.unit_at(data, unit.trim(), Some(level as usize), name, depth + 1);
            }
            for column in ["Projectile", "AltProjectile"] {
                if let Some(p) = row.text(column) {
                    for p in p.split(';').map(str::trim).filter(|p| !p.is_empty()) {
                        self.projectile_at(data, p, name, depth + 1);
                    }
                }
            }
            if let Some(s) = row.text("HeroDeathAbilitySpell") {
                self.spell_at(data, s, Some(row.int("HeroDeathAbilityLevel").max(1) as usize), name, depth + 1);
            }
            // A troop row's aura (the Electro Titan's, the Apprentice Warden's) and what it evolves into (the Druid's
            // Bear, at the Druid's level).
            if let Some(s) = row.text("AuraSpell") {
                self.spell_at(data, s, Some(row.int("AuraSpellLevel").max(1) as usize), name, depth + 1);
            }
            if let Some(u) = row.text("EvolveToCharacter") {
                self.unit_at(data, u.trim(), Some(row.level()), name, depth + 1);
            }
        }
        let entry = UnitEntry { level: row.level(), spec, abilities };
        self.insert_unit(entry.clone());
        entry
    }

    fn spell_at(&mut self, data: &GameData, name: &str, level: Option<usize>, by: &str, depth: usize) -> Option<Arc<SpellSpec>> {
        let Some(row) = data.attack_spell(name, level) else {
            self.missing.push(format!("spell {name} (named by {by})"));
            return None;
        };
        if let Some((_, s)) = self.spells.get(name).and_then(|v| v.iter().find(|e| e.0 == row.level())) {
            return Some(s.clone());
        }
        let mut spell = SpellSpec::from_row(row);
        spell.name = name.to_string();
        let spec = Arc::new(spell);
        self.spells.entry(name.to_string()).or_default().push((row.level(), spec.clone()));
        if depth < MAX_DEPTH && self.seen.insert((1, name.to_string(), row.level())) {
            for s in &spec.summon {
                self.unit_at(data, &s.troop, (s.level > 0).then_some(s.level), name, depth + 1);
            }
            if let Some((a, l)) = &spec.give_ability {
                self.ability_at(data, a, Some(*l), name, depth + 1);
            }
            if let Some((c, l)) = &spec.chain_spell {
                self.spell_at(data, c, Some(*l), name, depth + 1);
            }
            if let Some(p) = &spec.targeted_projectile {
                self.projectile_at(data, p, name, depth + 1);
            }
        }
        Some(spec)
    }

    fn ability_at(&mut self, data: &GameData, name: &str, level: Option<usize>, by: &str, depth: usize) -> Option<Arc<AbilitySpec>> {
        let Some(row) = data.special_ability(name, level) else {
            self.missing.push(format!("ability {name} (named by {by})"));
            return None;
        };
        if let Some((_, a)) = self.abilities.get(name).and_then(|v| v.iter().find(|e| e.0 == row.level())) {
            return Some(a.clone());
        }
        let mut ability = AbilitySpec::from_row(row);
        ability.name = name.to_string();
        let spec = Arc::new(ability);
        self.abilities.entry(name.to_string()).or_default().push((row.level(), spec.clone()));
        if depth < MAX_DEPTH && self.seen.insert((2, name.to_string(), row.level())) {
            self.follow_ability(data, &spec, depth);
        }
        Some(spec)
    }

    fn follow_ability(&mut self, data: &GameData, spec: &AbilitySpec, depth: usize) {
        let by = spec.name.clone();
        let d = &spec.delivery;
        for (s, l) in [&d.self_spell, &d.aura_spell, &d.cast_spell].into_iter().flatten() {
            self.spell_at(data, s, Some(*l), &by, depth + 1);
        }
        if let Some((s, l, _)) = &spec.hit.poison {
            self.spell_at(data, s, Some(*l), &by, depth + 1);
        }
        if let Some(p) = &d.projectile {
            self.projectile_at(data, &p.name, &by, depth + 1);
        }
        if let Some(p) = &spec.stats.projectile {
            self.projectile_at(data, p, &by, depth + 1);
        }
        if let Some(p) = spec.reflect.as_ref().and_then(|r| r.projectile.as_ref()) {
            self.projectile_at(data, p, &by, depth + 1);
        }
        if let Some(s) = &spec.summon {
            let level = if s.copy_level || s.level == 0 { None } else { Some(s.level) };
            self.unit_at(data, &s.troop, level, &by, depth + 1);
        }
        if let Some(g) = &spec.given {
            self.ability_at(data, &g.name, Some(g.level), &by, depth + 1);
        }
        for (a, l) in &spec.extra {
            self.ability_at(data, a, Some(*l), &by, depth + 1);
        }
    }

    fn projectile_at(&mut self, data: &GameData, name: &str, by: &str, depth: usize) {
        if self.projectiles.contains_key(name) {
            return;
        }
        let Some(row) = data.projectile(name) else {
            self.missing.push(format!("projectile {name} (named by {by})"));
            return;
        };
        self.projectiles.insert(name.to_string(), Columns::of(&row));
        if let (Some(s), true) = (row.text("HitSpell"), depth < MAX_DEPTH) {
            self.spell_at(data, s, Some(row.int("HitSpellLevel").max(1) as usize), name, depth + 1);
        }
    }
}
