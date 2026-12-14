//! What the attacker brings (a Loadout) and what it does with it (Actions), with the army limits checked against the
//! export's army block and caps. Plans carry both; see battle::Plan.

use crate::ability::{listed, EquipmentSpec};
use crate::data::{GameData, Row, Section};
use crate::rules;
use crate::spec::TroopSpec;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// The Grand Warden's form, for a hero that has an alternate mode (HasAltMode).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum HeroMode {
    #[default]
    Ground,
    /// Alt* columns replace the base ones (AltAttackRange), and AltModeFlying makes it a flyer.
    Air,
}

/// One hero slot: the hero, its level (default: the Hero Hall cap), up to two equipment pieces it may carry (each at
/// the level `equipment_levels` gives it, default the Blacksmith cap), a pet (at `pet_level`, default the Pet House
/// cap), and for the Grand Warden its mode.
#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq)]
pub struct HeroLoadout {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<usize>,
    #[serde(default)]
    pub equipment: Vec<String>,
    /// Levels of some of the pieces in `equipment`, by name: {"Giant Gauntlet": 12}. A piece not named here is at its
    /// Blacksmith-capped maximum.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub equipment_levels: BTreeMap<String, usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pet: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pet_level: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<HeroMode>,
}

/// Everything the attacker brings. Counts are units (troops) or spells; `troops` is optional and only checked for
/// the camp limit and spent by deploys when present.
#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq)]
pub struct Loadout {
    #[serde(default)]
    pub heroes: Vec<HeroLoadout>,
    #[serde(default)]
    pub spells: BTreeMap<String, usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub siege: Option<String>,
    #[serde(default)]
    pub cc_troops: BTreeMap<String, usize>,
    #[serde(default)]
    pub cc_spells: BTreeMap<String, usize>,
    #[serde(default)]
    pub troops: BTreeMap<String, usize>,
}

/// Where a cast spell comes from: the attacker's own spells or the Clan Castle's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SpellSource {
    #[default]
    Camp,
    Cc,
}

/// A condition for a hero ability, checked at the start of every tick once the hero is on the field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum When {
    /// The hero's hit points fall below this percent of its maximum: {"hp_below_pct": 40}.
    HpBelowPct(i64),
    /// The reported destruction percent, the one the player sees (rules::destruction_percent, rounded up), reaches this
    /// percent: {"percent_at_least": 50}. It is the displayed percent on purpose, not the exact fraction the battle's
    /// own thresholds compare (rules::threshold_percent), so it can fire a building before them: 1 of 3 shows 34, and
    /// 47 of 95 shows 50 a building before the star.
    PercentAtLeast(u32),
    /// This many ms after the hero was deployed: {"after_deploy_ms": 3000}.
    AfterDeployMs(i64),
    /// The attacking units on the field (alive, the hero included) hold below this percent of their summed maximum
    /// hit points: {"army_hp_below_pct": 70}. A player's "the army is taking burst damage" cue (Eternal Tome).
    ArmyHpBelowPct(i64),
}

/// A plan step, tagged by "type". Positions are map tiles (layout coordinates, may lie outside 0..44).
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Action {
    /// Troops from the army camps (the same fields as an old plan's `deploys` entry).
    Deploy(crate::battle::Deploy),
    /// A hero from the loadout; its pet comes with it.
    DeployHero { tick: i64, hero: String, x: f64, y: f64 },
    /// Press the hero's ability button at `tick`, or once `when` holds (from `tick` on, when both are given).
    Ability {
        hero: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tick: Option<i64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        when: Option<When>,
    },
    /// Cast a spell from the camp or the Clan Castle; `level` defaults to the maximum.
    Cast {
        tick: i64,
        spell: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        level: Option<usize>,
        x: f64,
        y: f64,
        #[serde(default)]
        source: SpellSource,
    },
    /// The loadout's siege machine, carrying the Clan Castle troops not yet deployed.
    DeploySiege { tick: i64, x: f64, y: f64 },
    /// Release the siege machine's cargo now.
    OpenSiege { tick: i64 },
    /// The Clan Castle troops, when no siege machine carries them.
    DeployCc { tick: i64, x: f64, y: f64 },
    /// Put recalled troops, heroes and pets (Recall spell, Cosmic Portal) down again: those named `troop` (default: every
    /// kind), up to `count` (default: all), in the order they were first deployed; a hero brings the pet that went back
    /// with it. What is held is only known when the tick comes, so nothing is checked or spent when the plan is scheduled.
    DeployRecalled {
        tick: i64,
        x: f64,
        y: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        troop: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        count: Option<usize>,
    },
}

impl Action {
    /// The action's type as plans name it, for warnings.
    pub fn kind_name(&self) -> &'static str {
        match self {
            Action::Deploy(_) => "deploy",
            Action::DeployHero { .. } => "deploy_hero",
            Action::Ability { .. } => "ability",
            Action::Cast { .. } => "cast",
            Action::DeploySiege { .. } => "deploy_siege",
            Action::OpenSiege { .. } => "open_siege",
            Action::DeployCc { .. } => "deploy_cc",
            Action::DeployRecalled { .. } => "deploy_recalled",
        }
    }

    /// The tick the action is scheduled for (an ability with only a condition: its earliest tick, 0).
    pub fn tick(&self) -> i64 {
        match self {
            Action::Deploy(d) => d.tick,
            Action::DeployHero { tick, .. } | Action::Cast { tick, .. } | Action::DeploySiege { tick, .. } => *tick,
            Action::OpenSiege { tick } | Action::DeployCc { tick, .. } | Action::DeployRecalled { tick, .. } => *tick,
            Action::Ability { tick, .. } => tick.unwrap_or(0),
        }
    }
}

/// The army limits at this Town Hall.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArmyCaps {
    pub camp_housing: i64,
    pub spell_housing: i64,
    pub cc_troop_housing: i64,
    pub cc_spell_housing: i64,
    pub hero_slots: usize,
    pub super_troops: usize,
    pub sieges_per_battle: usize,
}

impl ArmyCaps {
    /// From the export's army block (camp_housing, spell_housing, clan_castle troops/spells), hero slots from
    /// TAVERN_LEVEL_TO_HERO_SLOT_COUNT at the Hero Hall cap, MAX_ACTIVE_SUPER_LICENCES, and rules defaults where the
    /// export has none (an export without an army block is not limited).
    pub fn from_data(data: &GameData) -> Self {
        // What a part of the army may hold when the export gives no number for it (rules::ARMY_UNLIMITED_WITHOUT_EXPORT_BLOCK).
        let unlimited = if rules::ARMY_UNLIMITED_WITHOUT_EXPORT_BLOCK { i64::MAX / 4 } else { 0 };
        let hall = data.cap("Hero Hall");
        let pairs = data.global_pairs("TAVERN_LEVEL_TO_HERO_SLOT_COUNT");
        let hero_slots = match hall {
            Some(h) if !pairs.is_empty() => pairs.iter().filter(|(level, _)| *level <= h).map(|(_, slots)| *slots).max().unwrap_or(0) as usize,
            _ => rules::DEFAULT_HERO_SLOTS,
        };
        ArmyCaps {
            camp_housing: data.army(&["camp_housing"]).unwrap_or(unlimited),
            spell_housing: data.army(&["spell_housing"]).unwrap_or(unlimited),
            cc_troop_housing: data.army(&["clan_castle", "troops"]).unwrap_or(unlimited),
            cc_spell_housing: data.army(&["clan_castle", "spells"]).unwrap_or(unlimited),
            hero_slots,
            super_troops: data.global_int("MAX_ACTIVE_SUPER_LICENCES").map_or(rules::DEFAULT_SUPER_TROOP_TYPES, |v| v as usize),
            sieges_per_battle: rules::SIEGES_PER_BATTLE,
        }
    }
}

/// The entries of `wanted` that fit in `cap` housing (HousingSpace each), in name order; counts that do not fit are cut.
fn fit<'d>(
    what: &str,
    wanted: &BTreeMap<String, usize>,
    cap: i64,
    row: &dyn Fn(&str) -> Option<Row<'d>>,
    problems: &mut Vec<String>,
) -> BTreeMap<String, usize> {
    let mut kept = BTreeMap::new();
    let mut used = 0;
    for (name, &count) in wanted {
        let Some(r) = row(name) else {
            problems.push(format!("{what} {name}: not in the export"));
            continue;
        };
        let each = r.int("HousingSpace");
        let room = if each > 0 { ((cap - used) / each).max(0) as usize } else { count };
        let n = count.min(room);
        if n < count {
            problems.push(format!("{what}: {count}x {name} do not fit in {cap} housing, {n} kept"));
        }
        if n > 0 {
            used += each * n as i64;
            kept.insert(name.clone(), n);
        }
    }
    kept
}

impl Loadout {
    /// Problems that make the loadout illegal, in plain words; empty when it is legal.
    pub fn validate(&self, data: &GameData) -> Vec<String> {
        self.check(data).1
    }

    /// The legal part of the loadout and the problems found. Illegal entries are dropped (or counts cut to fit),
    /// in the loadout's order: unknown names, heroes past the slot count or repeated, levels above the cap (lowered;
    /// equipment past the Blacksmith cap and pets past the Pet House cap are put at the cap), equipment the hero may not
    /// carry, deprecated, repeated or past the hero's slots, pets unknown, taken or secondary troops (IsSecondaryTroop),
    /// spells and Clan Castle contents past their housing, a siege that is not a siege machine, troops past the
    /// camp housing and super troop types past the licence count.
    pub fn check(&self, data: &GameData) -> (Loadout, Vec<String>) {
        let caps = ArmyCaps::from_data(data);
        let mut problems = Vec::new();
        let mut out = Loadout::default();
        let mut pets_taken: Vec<String> = Vec::new();
        for h in &self.heroes {
            if !data.has(Section::Heroes, &h.name) {
                problems.push(format!("hero {}: not in the export", h.name));
                continue;
            }
            if out.heroes.iter().any(|o| o.name == h.name) {
                problems.push(format!("hero {}: listed twice", h.name));
                continue;
            }
            if out.heroes.len() >= caps.hero_slots {
                problems.push(format!("hero {}: only {} hero slots", h.name, caps.hero_slots));
                continue;
            }
            let max = data.max_level(Section::Heroes, &h.name).unwrap_or(1);
            let mut hero = HeroLoadout { name: h.name.clone(), level: h.level, mode: h.mode, ..HeroLoadout::default() };
            if let Some(l) = h.level.filter(|&l| l == 0 || l > max) {
                problems.push(format!("hero {}: level {l} is not in 1..={max}, {max} used", h.name));
                hero.level = Some(max);
            }
            let row = data.row(Section::Heroes, &h.name, Some(hero.level.unwrap_or(max))).ok();
            if h.mode == Some(HeroMode::Air) && !row.is_some_and(|r| r.flag("HasAltMode")) {
                problems.push(format!("hero {}: has no air mode", h.name));
                hero.mode = None;
            }
            let slots = row.map(|r| r.int("ItemSlotCount")).filter(|&n| n > 0).map_or(rules::DEFAULT_EQUIPMENT_SLOTS, |n| n as usize);
            for e in &h.equipment {
                let Some(r) = data.equipment(e, None) else {
                    problems.push(format!("hero {}: equipment {e} is not in the export", h.name));
                    continue;
                };
                let spec = EquipmentSpec::from_row(e, r);
                if !spec.allows(&h.name) {
                    problems.push(format!("hero {}: equipment {e} belongs to {}", h.name, spec.allowed.join(", ")));
                } else if spec.deprecated {
                    problems.push(format!("hero {}: equipment {e} is deprecated", h.name));
                } else if hero.equipment.contains(e) {
                    problems.push(format!("hero {}: equipment {e} listed twice", h.name));
                } else if hero.equipment.len() >= slots {
                    problems.push(format!("hero {}: only {slots} equipment slots, {e} dropped", h.name));
                } else {
                    hero.equipment.push(e.clone());
                    if let Some(&l) = h.equipment_levels.get(e) {
                        let cap = data.max_level(Section::Equipment, e).unwrap_or(1);
                        if l == 0 || l > cap {
                            problems.push(format!("hero {}: equipment {e} level {l} is not in 1..={cap} (Blacksmith cap), {cap} used", h.name));
                        } else {
                            hero.equipment_levels.insert(e.clone(), l);
                        }
                    }
                }
            }
            for e in h.equipment_levels.keys().filter(|e| !h.equipment.contains(e)) {
                problems.push(format!("hero {}: equipment_levels names {e}, which it does not carry", h.name));
            }
            if let Some(p) = &h.pet {
                if !data.has(Section::Pets, p) {
                    problems.push(format!("hero {}: pet {p} is not in the export", h.name));
                } else if data.pet(p, None).is_some_and(|r| r.flag("IsSecondaryTroop")) {
                    // The Phoenix Egg: a unit another pet brings, not a pet a hero can take.
                    problems.push(format!("hero {}: pet {p} is a secondary troop (IsSecondaryTroop), not a pet to choose", h.name));
                } else if pets_taken.contains(p) {
                    problems.push(format!("hero {}: pet {p} already goes with another hero", h.name));
                } else {
                    pets_taken.push(p.clone());
                    hero.pet = Some(p.clone());
                    if let Some(l) = h.pet_level {
                        let cap = data.max_level(Section::Pets, p).unwrap_or(1);
                        if l == 0 || l > cap {
                            problems.push(format!("hero {}: pet {p} level {l} is not in 1..={cap} (Pet House cap), {cap} used", h.name));
                        } else {
                            hero.pet_level = Some(l);
                        }
                    }
                }
            } else if h.pet_level.is_some() {
                problems.push(format!("hero {}: pet_level without a pet", h.name));
            }
            out.heroes.push(hero);
        }
        out.spells = fit("spell", &self.spells, caps.spell_housing, &|n| data.attack_spell_row(n), &mut problems);
        out.cc_spells = fit("clan castle spell", &self.cc_spells, caps.cc_spell_housing, &|n| data.attack_spell_row(n), &mut problems);
        let troop_row = |n: &str| data.row(Section::Troops, n, None).ok();
        let not_siege: BTreeMap<String, usize> = self
            .cc_troops
            .iter()
            .filter(|(n, _)| {
                let siege = troop_row(n).is_some_and(|r| TroopSpec::is_siege_row(&r));
                if siege {
                    problems.push(format!("clan castle troop {n}: siege machines go in `siege`"));
                }
                !siege
            })
            .map(|(n, c)| (n.clone(), *c))
            .collect();
        out.cc_troops = fit("clan castle troop", &not_siege, caps.cc_troop_housing, &troop_row, &mut problems);
        if let Some(s) = &self.siege {
            match troop_row(s) {
                Some(r) if TroopSpec::is_siege_row(&r) => out.siege = Some(s.clone()),
                Some(_) => problems.push(format!("siege {s}: not a siege machine")),
                None => problems.push(format!("siege {s}: not in the export")),
            }
        }
        let mut supers: Vec<String> = Vec::new();
        let mut troops = BTreeMap::new();
        for (name, &count) in &self.troops {
            let Some(r) = troop_row(name) else {
                problems.push(format!("troop {name}: not in the export"));
                continue;
            };
            if TroopSpec::is_siege_row(&r) {
                problems.push(format!("troop {name}: siege machines go in `siege`"));
                continue;
            }
            if r.flag("EnabledBySuperLicence") {
                if supers.len() >= caps.super_troops {
                    problems.push(format!("troop {name}: only {} super troop types", caps.super_troops));
                    continue;
                }
                supers.push(name.clone());
            }
            troops.insert(name.clone(), count);
        }
        // Heroes take camp housing only when rules::HEROES_USE_NO_CAMP_HOUSING is false.
        let heroes_housing: i64 = if rules::HEROES_USE_NO_CAMP_HOUSING {
            0
        } else {
            out.heroes.iter().filter_map(|h| data.row(Section::Heroes, &h.name, None).ok()).map(|r| r.int("HousingSpace")).sum()
        };
        out.troops = fit("troop", &troops, caps.camp_housing - heroes_housing, &troop_row, &mut problems);
        (out, problems)
    }
}

impl GameData {
    /// An attacker's spell row at its maximum level, for housing checks.
    pub fn attack_spell_row(&self, name: &str) -> Option<Row<'_>> {
        self.has(Section::Spells, name).then(|| self.attack_spell(name, None)).flatten()
    }
}

/// A hero ready to deploy: its unit spec with equipment stats folded in, and the abilities it brings (its own
/// SpecialAbilities first, then each piece's MainAbilities and ExtraAbilities, in loadout order).
#[derive(Debug, Clone)]
pub struct HeroBuild {
    pub spec: TroopSpec,
    pub equipment: Vec<EquipmentSpec>,
    /// (name, level) of every ability, and whether it is a spell to carry as a permanent aura.
    pub abilities: Vec<(String, usize, bool)>,
    /// Sum of the equipment's HealOnActivation, hundredths.
    pub heal_on_activation: i64,
}

/// Build a hero from its row at the loadout's level (default: the Hero Hall cap), each piece of equipment at its
/// `equipment_levels` entry (default: the Blacksmith cap). In air mode every Alt column
/// replaces its base column and AltModeFlying sets IsFlying. Equipment adds its HitPoints and DPS to the hero's
/// (rules::EQUIPMENT_STATS_ADD), and its AttackSpeedPercentage shortens the attack interval
/// (rules::equipment_attack_ms).
pub fn build_hero(data: &GameData, h: &HeroLoadout) -> Result<HeroBuild, String> {
    let max = data.max_level(Section::Heroes, &h.name).ok_or(format!("no hero '{}'", h.name))?;
    let row = data.row(Section::Heroes, &h.name, Some(h.level.unwrap_or(max).clamp(1, max)))?;
    let mut merged = row.columns();
    let air =
        h.mode.unwrap_or(if rules::DEFAULT_ALT_MODE_IS_AIR { HeroMode::Air } else { HeroMode::Ground }) == HeroMode::Air && row.flag("HasAltMode");
    if air {
        let alts: Vec<(String, serde_json::Value)> =
            merged.iter().filter_map(|(k, v)| Some((k.strip_prefix("Alt")?.to_string(), v.clone()))).collect();
        for (base, v) in alts {
            if base == "ModeFlying" {
                merged.insert("IsFlying".into(), v);
            } else if !base.starts_with("Mode") {
                merged.insert(base, v);
            }
        }
    }
    let mut equipment = Vec::new();
    for e in &h.equipment {
        let r = data.equipment(e, h.equipment_levels.get(e).copied()).ok_or(format!("no equipment '{e}'"))?;
        equipment.push(EquipmentSpec::from_row(e, r));
    }
    let add = |merged: &mut serde_json::Map<String, serde_json::Value>, column: &str, extra: i64| {
        let base = merged.get(column).and_then(|v| v.as_i64()).unwrap_or(0);
        merged.insert(column.into(), (base + extra).into());
    };
    if rules::EQUIPMENT_STATS_ADD {
        add(&mut merged, "Hitpoints", equipment.iter().map(|e| e.hp / 100).sum());
        add(&mut merged, "DPS", equipment.iter().map(|e| e.dps).sum());
    }
    let merged = [serde_json::Value::Object(merged)];
    let mut spec = TroopSpec::from_row(&h.name, Row::of(&merged));
    spec.level = row.level();
    let pct: i64 = equipment.iter().map(|e| e.attack_speed_pct).sum();
    if pct != 0 {
        let base_ms = Row::of(&merged).int("AttackSpeed").max(rules::TICK_MS);
        let interval = rules::ms_to_ticks(rules::equipment_attack_ms(base_ms, pct)).max(1);
        if spec.first_hit_delay == spec.interval && Row::of(&merged).int("NewTargetAttackDelay") == 0 {
            spec.first_hit_delay = interval;
        }
        spec.interval = interval;
    }
    let mut abilities: Vec<(String, usize, bool)> =
        listed(&row, "SpecialAbilities", "SpecialAbilitiesLevel").into_iter().map(|(n, l)| (n, l, false)).collect();
    for e in &equipment {
        for (name, level) in e.main.iter().chain(e.extra.iter()) {
            let spell = data.special_ability(name, Some(*level)).is_none() && data.spell(name, *level).is_some();
            abilities.push((name.clone(), *level, spell));
        }
    }
    Ok(HeroBuild { heal_on_activation: equipment.iter().map(|e| e.heal_on_activation).sum(), spec, equipment, abilities })
}

impl TroopSpec {
    /// Whether a troop row is a siege machine (built in the Siege Workshop).
    pub fn is_siege_row(row: &Row<'_>) -> bool {
        row.text("ProductionBuilding") == Some("Siege Workshop")
    }
}
