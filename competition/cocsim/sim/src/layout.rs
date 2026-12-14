//! Base layouts in the goofygoblins placement format: tile anchors on a 44x44 grid, x right and y down. A layout may
//! also say who defends: a hero banner's level, equipment and pet and the Clan Castle's contents, on the placements
//! themselves or, as the real-game runner writes them, in a `defender` record and the banners' `game` fields (read
//! into the placements when the layout loads).

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

pub const GRID: i64 = 44;
/// The placement id of a defending hero on its banner (its `mode` names the hero).
pub const HERO_BANNER: &str = "hero-banner";
/// The placement id of the Clan Castle, whose troops the defender's record (layout["defender"]) may give.
pub const CLAN_CASTLE: &str = "clan-castle";

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Placement {
    #[serde(rename = "defId")]
    pub id: String,
    pub x: i64,
    pub y: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub facing: Option<i64>,
    /// Clan Castle troops as "2x84-2x58": counts and troop ids (GlobalID - 4000000), at the export's highest levels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub troops: Option<String>,
    /// The object's level (1-based, the export's level rows); None: the highest level the export keeps for this Town
    /// Hall. A layout's `levels` map fills it in when the placement itself has none; for a hero banner, then its
    /// `game.hero_level` or its hero's entry in layout["defender"] (rules note DEFENDING_HERO_LOADOUT).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<usize>,
    /// A hero banner's equipment; when the placement has none, its `game.equipment` or its hero's entry in
    /// layout["defender"]. None: the layout does not say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub equipment: Option<Vec<Worn>>,
    /// A hero banner's pet; when the placement has none, its hero's entry in layout["defender"].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pet: Option<Worn>,
    /// A Clan Castle's troops and spells, in place of `troops`; when the placement has none,
    /// layout["defender"]["clan_castle"]. None: the layout does not say (an empty list is an empty castle).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub castle: Option<Vec<CastleUnit>>,
    /// Fields the real-game runner keeps from the client (`game`); only a banner's hero level and equipment (into
    /// `level` and `equipment`) and a Clan Castle's guard/sleep mode (an asleep castle's `castle` becomes empty) are read.
    #[serde(default, skip_serializing)]
    pub game: Option<ClientFields>,
}

/// Client fields the real-game runner puts on a placement (`game`); a hero banner's carry its hero's level and
/// equipment, a Clan Castle's its raw guard/sleep `mode`. Other fields there (attack_mode, aim_angle...) are already
/// mapped to `mode` and `facing`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ClientFields {
    #[serde(default)]
    pub hero_level: Option<usize>,
    #[serde(default)]
    pub equipment: Option<Vec<Worn>>,
    /// A Clan Castle's raw mode: 0 guarding, anything else asleep (rules note DEFENDING_CASTLE_CONTENTS).
    #[serde(default)]
    pub mode: Option<serde_json::Value>,
}

impl ClientFields {
    /// A Clan Castle the client records as asleep (raw mode not 0): its troops stay in for the whole battle.
    pub fn castle_asleep(&self) -> bool {
        self.mode.as_ref().is_some_and(|m| m.as_i64() != Some(0))
    }
}

/// A piece of equipment (or a pet) by its export name, at a level (1-based; None: not given).
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct Worn {
    #[serde(deserialize_with = "name_or_id")]
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<usize>,
}

/// One entry of the defender's Clan Castle (layout["defender"]["clan_castle"]): a troop or spell by its export name,
/// how many, and its level (1-based; None: the highest the export keeps).
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct CastleUnit {
    #[serde(deserialize_with = "name_or_id")]
    pub name: String,
    #[serde(default = "one")]
    pub count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<usize>,
    /// "spell" for a spell; anything else (or nothing) is a troop.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
}

impl CastleUnit {
    pub fn is_spell(&self) -> bool {
        self.kind.as_deref() == Some("spell")
    }
}

fn one() -> usize {
    1
}

/// A name as the real-game runner writes it: the export's, or the client's global id where the runner's names table
/// has none (kept as its digits, so the battle warns of it as missing from the export instead of the layout failing).
fn name_or_id<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum NameOrId {
        Name(String),
        Id(i64),
    }
    Ok(match NameOrId::deserialize(d)? {
        NameOrId::Name(n) => n,
        NameOrId::Id(id) => id.to_string(),
    })
}

/// A base. It serializes in its own format (each placement with what it holds), which loads back unchanged.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(from = "RawLayout")]
pub struct Layout {
    pub name: String,
    pub buildings: Vec<Placement>,
}

/// A layout as stored: the placements, optionally a `levels` map keyed "defId@x,y" (the nulls_real layouts), whose
/// null entries are levels that could not be read, and optionally the defender's record (`defender`, the real-game
/// runner's layouts from probe g3 on).
#[derive(Deserialize)]
struct RawLayout {
    #[serde(default)]
    name: String,
    buildings: Vec<Placement>,
    #[serde(default)]
    levels: BTreeMap<String, Option<usize>>,
    #[serde(default)]
    defender: Option<DefenderRecord>,
}

/// What the real-game runner reads of the defender besides its base: its heroes (those its banners name) with their
/// levels, equipment and pets, and its Clan Castle's contents.
#[derive(Default, Deserialize)]
struct DefenderRecord {
    #[serde(default)]
    heroes: Vec<DefendingHero>,
    #[serde(default)]
    clan_castle: Option<Vec<CastleUnit>>,
}

#[derive(Deserialize)]
struct DefendingHero {
    #[serde(deserialize_with = "name_or_id")]
    name: String,
    /// None: the record has no upgrade entry for the hero, which is level 1 (rules note DEFENDING_HERO_LOADOUT).
    #[serde(default)]
    level: Option<usize>,
    #[serde(default)]
    equipment: Option<Vec<Worn>>,
    #[serde(default)]
    pet: Option<Worn>,
}

impl From<RawLayout> for Layout {
    fn from(raw: RawLayout) -> Self {
        let mut buildings = raw.buildings;
        if !raw.levels.is_empty() {
            for p in buildings.iter_mut().filter(|p| p.level.is_none()) {
                p.level = raw.levels.get(&format!("{}@{},{}", p.id, p.x, p.y)).copied().flatten();
            }
        }
        let defender = raw.defender.unwrap_or_default();
        for p in buildings.iter_mut().filter(|p| p.id == HERO_BANNER) {
            let game = p.game.clone().unwrap_or_default();
            let mode = p.mode.as_deref().map(crate::data::normalize);
            let record = defender.heroes.iter().find(|h| Some(crate::data::normalize(&h.name)) == mode);
            p.level = p.level.or(game.hero_level).or(record.map(|h| h.level.unwrap_or(1)));
            p.equipment = p.equipment.take().or(game.equipment).or_else(|| record.and_then(|h| h.equipment.clone()));
            p.pet = p.pet.take().or_else(|| record.and_then(|h| h.pet.clone()));
        }
        if let Some(castle) = defender.clan_castle {
            if let Some(p) = buildings.iter_mut().find(|p| p.id == CLAN_CASTLE && p.castle.is_none()) {
                p.castle = Some(castle);
            }
        }
        // Rules note DEFENDING_CASTLE_CONTENTS: an asleep castle releases nothing, whatever the record or the troops
        // string says it holds.
        for p in buildings.iter_mut().filter(|p| p.id == CLAN_CASTLE && p.game.as_ref().is_some_and(ClientFields::castle_asleep)) {
            p.castle = Some(Vec::new());
        }
        Layout { name: raw.name, buildings }
    }
}

/// Layout mode names that select a building's alternate attack mode (the table's Alt* columns), by layout id.
const ALTERNATE_MODES: &[(&str, &str)] = &[
    ("x-bow", "ground-air"),
    ("inferno-tower", "multi"),
    ("mortar", "burst"),
    ("multi-gear-tower", "fast-attack"),
    ("archer-tower", "fast-attack"),
    ("cannon", "burst"),
];

/// Layout mode names that are the building's normal mode, by layout id.
const NORMAL_MODES: &[(&str, &str)] =
    &[("x-bow", "ground"), ("inferno-tower", "single"), ("mortar", "mortar"), ("multi-gear-tower", "long-range"), ("archer-tower", "long-range")];

impl Placement {
    /// Whether the placement's mode is the building's alternate attack mode: `Ok(false)` without a mode or with a
    /// normal-mode name, `Err` with a mode name the simulator does not know (the caller falls back to normal mode).
    pub fn alternate_mode(&self) -> Result<bool, String> {
        let Some(mode) = self.mode.as_deref() else { return Ok(false) };
        let key = (self.id.as_str(), mode);
        if ALTERNATE_MODES.contains(&key) {
            Ok(true)
        } else if NORMAL_MODES.contains(&key) {
            Ok(false)
        } else {
            Err(format!("mode '{mode}' not simulated, default mode used"))
        }
    }
}

impl Layout {
    pub fn load(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
    }
}

impl Layout {
    /// The base under one of the eight symmetries of the grid. Each footprint is a square (the export's Width, see
    /// [`crate::eval::footprint`]) that keeps its size and lands where its moved square does; walls stay 1x1; facings
    /// turn with the grid. Order, ids, modes and troops are kept.
    pub fn transformed(&self, data: &crate::data::GameData, sym: crate::eval::Sym) -> Layout {
        let mut widths: std::collections::HashMap<String, i64> = std::collections::HashMap::new();
        let mut out = self.clone();
        for p in &mut out.buildings {
            let w = *widths.entry(p.id.clone()).or_insert_with(|| crate::eval::footprint(data, &p.id));
            (p.x, p.y) = sym.tile(p.x, p.y, w);
            p.facing = p.facing.map(|f| sym.facing(f));
        }
        out
    }
}
