//! Read access to the game2sim export (`game2sim coc-export`).

use serde_json::Value;
use std::path::Path;
use std::sync::Arc;

pub struct GameData {
    root: Value,
    /// The globals table, shared with every battle built from this export (Battle::globals).
    globals: Globals,
}

/// One level of one entity. A column filled only on the first level applies to every level (export convention).
#[derive(Clone, Copy)]
pub struct Row<'a> {
    levels: &'a [Value],
    index: usize,
}

impl<'a> Row<'a> {
    pub fn get(&self, column: &str) -> Option<&'a Value> {
        let here = self.levels[self.index].get(column).filter(|v| !v.is_null());
        if here.is_some() {
            return here;
        }
        let constant = self.levels[1..].iter().all(|l| l.get(column).is_none_or(Value::is_null));
        if constant {
            self.levels[0].get(column).filter(|v| !v.is_null())
        } else {
            None
        }
    }

    pub fn int(&self, column: &str) -> i64 {
        self.get(column).and_then(Value::as_i64).unwrap_or(0)
    }

    pub fn flag(&self, column: &str) -> bool {
        self.get(column).and_then(Value::as_bool).unwrap_or(false)
    }

    pub fn text(&self, column: &str) -> Option<&'a str> {
        self.get(column).and_then(Value::as_str)
    }

    pub fn level(&self) -> usize {
        self.index + 1
    }

    /// The distinct text values a column holds over all levels, in level order. A list column can come out of the
    /// export spread over the level rows (a bunker's BunkerTroops: one name on each of the first levels, nothing on the
    /// rest), so no single level holds the whole list.
    pub fn spread(&self, column: &str) -> Vec<&'a str> {
        let mut out: Vec<&'a str> = Vec::new();
        for v in self.levels.iter().filter_map(|l| l.get(column).and_then(Value::as_str)) {
            if !out.contains(&v) {
                out.push(v);
            }
        }
        out
    }

    /// A one-level row over owned values, such as several table rows merged into one.
    pub fn of(levels: &'a [Value]) -> Self {
        Row { levels, index: 0 }
    }

    /// Every column with a value at this level, inherited ones included.
    pub fn columns(&self) -> serde_json::Map<String, Value> {
        let mut out = serde_json::Map::new();
        for level in [&self.levels[0], &self.levels[self.index]] {
            for key in level.as_object().into_iter().flat_map(|o| o.keys()) {
                if let Some(v) = self.get(key) {
                    out.insert(key.clone(), v.clone());
                }
            }
        }
        out
    }
}

/// Every column of one row, owned, so a spec can carry columns it has no typed field for: `spec.columns.row().int("X")`.
#[derive(Clone, Debug)]
pub struct Columns(Arc<Vec<Value>>);

impl Columns {
    pub fn of(row: &Row<'_>) -> Self {
        Columns(Arc::new(vec![Value::Object(row.columns())]))
    }

    /// The columns as a one-level row, read with the usual int/flag/text accessors.
    pub fn row(&self) -> Row<'_> {
        Row::of(&self.0)
    }
}

impl Default for Columns {
    fn default() -> Self {
        Columns(Arc::new(vec![Value::Object(serde_json::Map::new())]))
    }
}

/// The export's globals table, shared (an Arc), so a battle that no longer sees the export can still read a global
/// by name: `battle.globals().int("HERO_RAGE_MULTIPLIER")`. Each global's first level holds its value.
#[derive(Clone, Debug, Default)]
pub struct Globals(Arc<Value>);

impl Globals {
    /// A global's first level as a row (NumberValue, BooleanValue, TextValue...).
    pub fn row(&self, name: &str) -> Option<Row<'_>> {
        let levels = self.0.get(name)?["levels"].as_array()?;
        (!levels.is_empty()).then_some(Row { levels, index: 0 })
    }

    /// A numeric global (NumberValue), e.g. HIDDEN_BUILDING_APPEAR_DESTRUCTION_PERCENTAGE.
    pub fn int(&self, name: &str) -> Option<i64> {
        self.0.get(name)?["levels"].get(0)?.get("NumberValue")?.as_i64()
    }

    /// A true/false global (BooleanValue), e.g. SIEGE_MACHINE_SELF_DESTRUCT_ON_REACHING_TARGET.
    pub fn flag(&self, name: &str) -> Option<bool> {
        self.0.get(name)?["levels"].get(0)?.get("BooleanValue")?.as_bool()
    }

    /// The (NumberArray, AltNumberArray) pair of every level of an array global, e.g. TAVERN_LEVEL_TO_HERO_SLOT_COUNT
    /// (Hero Hall level, hero slots). Levels missing either value are skipped.
    pub fn pairs(&self, name: &str) -> Vec<(i64, i64)> {
        let Some(levels) = self.0.get(name).and_then(|g| g["levels"].as_array()) else { return Vec::new() };
        levels.iter().filter_map(|l| Some((l.get("NumberArray")?.as_i64()?, l.get("AltNumberArray")?.as_i64()?))).collect()
    }

    /// The NumberArray of every level of an array global, in order, e.g. HEAL_STACK_PERCENT. Levels without one are
    /// skipped.
    pub fn numbers(&self, name: &str) -> Vec<i64> {
        let Some(levels) = self.0.get(name).and_then(|g| g["levels"].as_array()) else { return Vec::new() };
        levels.iter().filter_map(|l| l.get("NumberArray")?.as_i64()).collect()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    Buildings,
    Traps,
    Troops,
    Heroes,
    /// Hero pets (the pets table).
    Pets,
    /// Hero equipment (the equipment table).
    Equipment,
    /// Spells the attacker trains (the top-level spells table; referenced.spells holds the others).
    Spells,
}

impl Section {
    fn key(self) -> &'static str {
        match self {
            Section::Buildings => "buildings",
            Section::Traps => "traps",
            Section::Troops => "troops",
            Section::Heroes => "heroes",
            Section::Pets => "pets",
            Section::Equipment => "equipment",
            Section::Spells => "spells",
        }
    }

    /// The column that gates a level and the building in the export's caps whose level it is compared with: hero
    /// levels need a Hero Hall, equipment levels a Blacksmith, pet levels a Pet House. Other sections are capped by
    /// the exporter itself (Laboratory), so their last row is the maximum.
    fn gate(self) -> Option<(&'static str, &'static str)> {
        match self {
            Section::Heroes => Some(("RequiredHeroTavernLevel", "Hero Hall")),
            Section::Equipment => Some(("RequiredBlacksmithLevel", "Blacksmith")),
            Section::Pets => Some(("LaboratoryLevel", "Pet House")),
            _ => None,
        }
    }
}

/// A name with punctuation and case dropped, so a layout id matches an export name ("archer-queen", "Archer Queen").
pub(crate) fn normalize(name: &str) -> String {
    name.chars().filter(char::is_ascii_alphanumeric).flat_map(char::to_lowercase).collect()
}

impl GameData {
    pub fn load(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        Self::from_value(serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?)
    }

    pub fn from_value(root: Value) -> Result<Self, String> {
        for key in ["buildings", "traps", "troops"] {
            if !root.get(key).is_some_and(Value::is_object) {
                return Err(format!("export has no '{key}' section"));
            }
        }
        let mut root = root;
        let globals = Globals(Arc::new(root.get_mut("globals").map(Value::take).unwrap_or(Value::Null)));
        Ok(Self { root, globals })
    }

    /// Row of `name` at `level` (1-based); `None` means the highest level the export kept (the Town Hall cap).
    pub fn row(&self, section: Section, name: &str, level: Option<usize>) -> Result<Row<'_>, String> {
        let entity = self.root[section.key()].get(name).ok_or_else(|| format!("no {} entry '{name}'", section.key()))?;
        let levels = entity["levels"].as_array().map(Vec::as_slice).unwrap_or(&[]);
        if levels.is_empty() {
            return Err(format!("'{name}' has no levels"));
        }
        let index = match level {
            None => levels.len() - 1,
            Some(l) if (1..=levels.len()).contains(&l) => l - 1,
            Some(l) => return Err(format!("'{name}' has no level {l} (max {})", levels.len())),
        };
        Ok(Row { levels, index })
    }

    pub fn projectile(&self, name: &str) -> Option<Row<'_>> {
        let levels = self.root["referenced"]["projectiles"].get(name)?["levels"].as_array()?;
        (!levels.is_empty()).then_some(Row { levels, index: 0 })
    }

    /// A spell's row at a level (1-based), e.g. a projectile's HitSpell at its HitSpellLevel; the last level if past it.
    pub fn spell(&self, name: &str, level: usize) -> Option<Row<'_>> {
        let entry = self.root["referenced"]["spells"].get(name).or_else(|| self.root.get("spells")?.get(name))?;
        let levels = entry["levels"].as_array()?;
        (!levels.is_empty()).then(|| Row { levels, index: level.clamp(1, levels.len()) - 1 })
    }

    /// A weapons-table entry at a level (1-based), the last level if past it: a Spell Tower's mode, a Town Hall's weapon.
    pub fn weapon(&self, name: &str, level: usize) -> Option<Row<'_>> {
        let levels = self.root["referenced"]["weapons"].get(name)?["levels"].as_array()?;
        (!levels.is_empty()).then(|| Row { levels, index: level.clamp(1, levels.len()) - 1 })
    }

    /// The weapons-table entry for a building's mode: "Spell Tower" in mode "poison" -> "SpellTowerPoison".
    pub fn weapon_for_mode(&self, building: &str, mode: &str) -> Option<String> {
        let wanted = normalize(&format!("{building}{mode}"));
        self.root["referenced"]["weapons"].as_object()?.keys().find(|k| normalize(k) == wanted).cloned()
    }

    /// A character the game spawns rather than trains (a skeleton, a guardian, a builder, a defensive variant of a
    /// troop), at a level (1-based); the last level when `None` or past it.
    pub fn character(&self, name: &str, level: Option<usize>) -> Option<Row<'_>> {
        let levels = self.root["referenced"]["characters"].get(name)?["levels"].as_array()?;
        (!levels.is_empty()).then(|| Row { levels, index: level.unwrap_or(levels.len()).clamp(1, levels.len()) - 1 })
    }

    /// The ParentClass of a building class in the building_classes table ("Air Defense" -> "Defense").
    pub fn class_parent(&self, class: &str) -> Option<&str> {
        self.root.get("building_classes")?.get(class)?["levels"].get(0)?.get("ParentClass")?.as_str()
    }

    /// A special ability's row at a level (1-based); the last level when `None` or past it.
    pub fn special_ability(&self, name: &str, level: Option<usize>) -> Option<Row<'_>> {
        let levels = self.root["referenced"]["special_abilities"].get(name)?["levels"].as_array()?;
        (!levels.is_empty()).then(|| Row { levels, index: level.unwrap_or(levels.len()).clamp(1, levels.len()) - 1 })
    }

    /// The last level of a seasonal defense archetype or module (Crafting Station tables).
    pub fn seasonal(&self, table: &str, name: &str) -> Option<Row<'_>> {
        let levels = self.root.get(table)?.get(name)?["levels"].as_array()?;
        (!levels.is_empty()).then(|| Row { levels, index: levels.len() - 1 })
    }

    /// The last level of a Town Hall guardian entry (the guardians table): which character it is and how it wakes.
    pub fn guardian(&self, name: &str) -> Option<Row<'_>> {
        let levels = self.root["guardians"].get(name)?["levels"].as_array()?;
        (!levels.is_empty()).then(|| Row { levels, index: levels.len() - 1 })
    }

    /// Names of the guardians table's entries.
    pub fn guardian_names(&self) -> Vec<String> {
        self.root["guardians"].as_object().map(|o| o.keys().cloned().collect()).unwrap_or_default()
    }

    /// The guardians table entry a Town Hall's layout mode names: by the entry's name (InfernoArtillery, Logger,
    /// MeleeAreaaaa), its character (Longshot, Guardian Logger, Smasher), its DisplaySkin (RangedGuardian,
    /// LoggerGuardian, MeleeGuardian) or its banner (longshot_portrait), ignoring case, punctuation and the word
    /// "guardian": "longshot", "logger", "smasher", "guardian-logger" and "melee" all name one.
    pub fn guardian_named(&self, mode: &str) -> Option<String> {
        let key = |name: &str| normalize(name.trim_end_matches("_portrait")).replace("guardian", "");
        let wanted = key(mode);
        if wanted.is_empty() {
            return None;
        }
        self.guardian_names().into_iter().find(|g| {
            let Some(row) = self.guardian(g) else { return false };
            let names = ["CharacterDatas", "DisplaySkin", "BannerExportName"].map(|c| row.text(c));
            std::iter::once(Some(g.as_str())).chain(names).flatten().any(|n| key(n) == wanted)
        })
    }

    /// The guardians table's isDefault entry: the guardian a Town Hall houses when its layout names none.
    pub fn default_guardian(&self) -> Option<String> {
        self.guardian_names().into_iter().find(|g| self.guardian(g).is_some_and(|r| r.flag("isDefault")))
    }

    /// The troop whose GlobalID is 4000000 + `id`, the numbering layouts use for Clan Castle troops.
    pub fn troop_by_id(&self, id: i64) -> Option<String> {
        let troops = self.root["troops"].as_object()?;
        troops.iter().find(|(_, e)| e["levels"][0]["GlobalID"].as_i64() == Some(4_000_000 + id)).map(|(n, _)| n.clone())
    }

    /// A hero whose name matches a layout id once punctuation is dropped ("archer-queen" -> "Archer Queen").
    pub fn hero_named(&self, id: &str) -> Option<String> {
        let wanted = normalize(id);
        self.root["heroes"].as_object()?.keys().find(|k| normalize(k) == wanted).cloned()
    }

    /// A numeric entry of the globals table, e.g. HIDDEN_BUILDING_APPEAR_DESTRUCTION_PERCENTAGE.
    pub fn global_int(&self, name: &str) -> Option<i64> {
        self.globals.int(name)
    }

    /// A true/false entry of the globals table (BooleanValue), e.g. SIEGE_MACHINE_SELF_DESTRUCT_ON_REACHING_TARGET.
    pub fn global_bool(&self, name: &str) -> Option<bool> {
        self.globals.flag(name)
    }

    /// The (NumberArray, AltNumberArray) pair of every level of an array global, e.g. TAVERN_LEVEL_TO_HERO_SLOT_COUNT
    /// (Hero Hall level, hero slots). Levels missing either value are skipped.
    pub fn global_pairs(&self, name: &str) -> Vec<(i64, i64)> {
        self.globals.pairs(name)
    }

    /// The globals table, cheap to clone: a running battle keeps it to read globals by name.
    pub fn globals(&self) -> Globals {
        self.globals.clone()
    }

    /// The level the export caps a building at for this Town Hall (its `caps` block), e.g. cap("Hero Hall").
    pub fn cap(&self, building: &str) -> Option<i64> {
        self.root.get("caps")?.get(building)?.as_i64()
    }

    /// The Town Hall level the export was made for (its `town_hall` entry), if it names one.
    pub fn town_hall_level(&self) -> Option<i64> {
        self.root.get("town_hall")?.as_i64()
    }

    /// A number from the export's army block by path, e.g. army(&["clan_castle", "troops"]) or army(&["camp_housing"]).
    pub fn army(&self, path: &[&str]) -> Option<i64> {
        let mut v = self.root.get("army")?;
        for key in path {
            v = v.get(key)?;
        }
        v.as_i64()
    }

    /// Whether a section has an entry of that name.
    pub fn has(&self, section: Section, name: &str) -> bool {
        self.root[section.key()].get(name).is_some()
    }

    /// Entry names of a section, in the export's order.
    pub fn names(&self, section: Section) -> Vec<String> {
        self.root[section.key()].as_object().map(|o| o.keys().cloned().collect()).unwrap_or_default()
    }

    /// The highest level (1-based) of an entry this Town Hall allows: the last level whose gate column (see
    /// Section::gate) is within the export's cap for its building, or the last level when nothing gates it.
    pub fn max_level(&self, section: Section, name: &str) -> Option<usize> {
        let levels = self.root[section.key()].get(name)?["levels"].as_array()?;
        if levels.is_empty() {
            return None;
        }
        let Some(cap) = section.gate().and_then(|(column, building)| Some((column, self.cap(building)?))) else {
            return Some(levels.len());
        };
        let (column, cap) = cap;
        let allowed = levels.iter().take_while(|l| l.get(column).and_then(Value::as_i64).is_none_or(|v| v <= cap)).count();
        Some(allowed.max(1))
    }

    /// An equipment piece's row at a level (1-based); its Blacksmith-capped maximum when `None`.
    pub fn equipment(&self, name: &str, level: Option<usize>) -> Option<Row<'_>> {
        let level = level.or_else(|| self.max_level(Section::Equipment, name))?;
        self.row(Section::Equipment, name, Some(level)).ok()
    }

    /// A pet's row at a level (1-based); its Pet House-capped maximum when `None`.
    pub fn pet(&self, name: &str, level: Option<usize>) -> Option<Row<'_>> {
        let level = level.or_else(|| self.max_level(Section::Pets, name))?;
        self.row(Section::Pets, name, Some(level)).ok()
    }

    /// A unit an ability, spell or siege can put on the field, looked up in troops, referenced characters, heroes
    /// and pets in that order, at a level (1-based; past the last level means the last); the maximum when `None`.
    pub fn unit(&self, name: &str, level: Option<usize>) -> Option<Row<'_>> {
        for section in [Section::Troops, Section::Heroes, Section::Pets] {
            if self.has(section, name) {
                let max = self.max_level(section, name)?;
                return self.row(section, name, Some(level.unwrap_or(max).clamp(1, max))).ok();
            }
            if section == Section::Troops {
                if let Some(r) = self.character(name, level) {
                    return Some(r);
                }
            }
        }
        None
    }

    /// An attacker's spell (the top-level spells table first, then referenced.spells) at a level (1-based; past the
    /// last level means the last); the maximum when `None`.
    pub fn attack_spell(&self, name: &str, level: Option<usize>) -> Option<Row<'_>> {
        let entry = self.root.get("spells").and_then(|s| s.get(name)).or_else(|| self.root["referenced"]["spells"].get(name))?;
        let levels = entry["levels"].as_array()?;
        (!levels.is_empty()).then(|| Row { levels, index: level.unwrap_or(levels.len()).clamp(1, levels.len()) - 1 })
    }

    /// Building or trap whose name matches a layout id once punctuation is dropped ("b-o-b-s-hut" -> "BOBs Hut").
    pub fn resolve(&self, id: &str) -> Option<(Section, String)> {
        let wanted = match id {
            "workshop" => "siegeworkshop".to_string(),
            other => normalize(other),
        };
        [Section::Buildings, Section::Traps]
            .into_iter()
            .find_map(|s| self.root[s.key()].as_object()?.keys().find(|n| normalize(n) == wanted).map(|n| (s, n.clone())))
    }
}
