//! What an attacker at the export's Town Hall may bring, read from the table and nothing else: the camp troops, siege
//! machines and spells it trains, the heroes, pets and equipment it has unlocked. An entry is on the menu when its
//! first level is open: the level's gate column within the export's cap for the building that makes it
//! (BarrackLevel against the troop's ProductionBuilding, SpellForgeLevel against the spell's, RequiredHeroTavernLevel
//! against the Hero Hall, LaboratoryLevel against the Pet House, RequiredBlacksmithLevel against the Blacksmith), and
//! it is not switched off (DisableProduction) or seasonal (EnabledByCalendar). Super troops also need the Town Hall
//! the export names to reach MIN_TH_LEVEL_FOR_SUPER_LICENCES and at least one licence (MAX_ACTIVE_SUPER_LICENCES).
//! A gate the export does not state (no cap for that building, no gate column) does not close anything.
//!
//! Levels are not on the menu: every unit is brought at the highest level the export keeps for this Town Hall (the
//! plan names no level), as the eval's attacker is.

use crate::army::ArmyCaps;
use crate::data::{GameData, Section};
use crate::spec::TroopSpec;
use serde::Serialize;

/// A troop the army camps may hold.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TroopOption {
    pub name: String,
    pub housing: i64,
    /// Needs a super troop licence (EnabledBySuperLicence).
    pub super_troop: bool,
    pub flies: bool,
}

/// Whether level 1 of an entry is open at this Town Hall: its gate `column` within the export's cap for `building`.
/// Without the entry it is closed; without a cap for the building or a value in the column it is open.
pub fn unlocked(data: &GameData, section: Section, name: &str, column: &str, building: &str) -> bool {
    match (data.row(section, name, Some(1)), data.cap(building)) {
        (Ok(r), Some(c)) => r.get(column).and_then(|v| v.as_i64()).is_none_or(|v| v <= c),
        (Ok(_), None) => true,
        _ => false,
    }
}

/// Whether a troop (siege machines included) or an attack spell is made at this Town Hall (see the module header).
pub fn trainable(data: &GameData, section: Section, name: &str) -> bool {
    let Ok(row) = data.row(section, name, None) else {
        return false;
    };
    if row.flag("DisableProduction") || row.flag("EnabledByCalendar") {
        return false;
    }
    let gate = if section == Section::Spells { "SpellForgeLevel" } else { "BarrackLevel" };
    let open = row.text("ProductionBuilding").is_none_or(|b| unlocked(data, section, name, gate, b));
    if section == Section::Troops && row.flag("EnabledBySuperLicence") {
        let licences = ArmyCaps::from_data(data).super_troops > 0;
        let hall = match (data.town_hall_level(), data.global_int("MIN_TH_LEVEL_FOR_SUPER_LICENCES")) {
            (Some(th), Some(min)) => th >= min,
            _ => true,
        };
        return open && licences && hall;
    }
    open
}

/// The camp troops of the menu, in the export's order: trainable troops that are not siege machines, with a housing
/// of at least 1 that fits the camps on their own.
pub fn camp_troops(data: &GameData, caps: &ArmyCaps) -> Vec<TroopOption> {
    data.names(Section::Troops)
        .into_iter()
        .filter(|n| trainable(data, Section::Troops, n))
        .filter_map(|name| {
            let row = data.row(Section::Troops, &name, None).ok()?;
            let housing = row.int("HousingSpace");
            if TroopSpec::is_siege_row(&row) || housing < 1 || housing > caps.camp_housing {
                return None;
            }
            Some(TroopOption { super_troop: row.flag("EnabledBySuperLicence"), flies: row.flag("IsFlying"), housing, name })
        })
        .collect()
}

/// The siege machines of the menu, in the export's order.
pub fn siege_machines(data: &GameData) -> Vec<String> {
    data.names(Section::Troops)
        .into_iter()
        .filter(|n| data.row(Section::Troops, n, None).is_ok_and(|r| TroopSpec::is_siege_row(&r)) && trainable(data, Section::Troops, n))
        .collect()
}

/// The attack spells of the menu (camp and Clan Castle), in the export's order.
pub fn attack_spells(data: &GameData) -> Vec<String> {
    data.names(Section::Spells).into_iter().filter(|n| data.attack_spell_row(n).is_some() && trainable(data, Section::Spells, n)).collect()
}

/// Clan Castle troops: trainable troops that are not siege machines and fit the Clan Castle on their own, as
/// (name, housing), in the export's order.
pub fn castle_troops(data: &GameData, housing: i64) -> Vec<(String, i64)> {
    data.names(Section::Troops)
        .into_iter()
        .filter(|n| trainable(data, Section::Troops, n))
        .filter_map(|n| {
            let row = data.row(Section::Troops, &n, None).ok()?;
            let h = row.int("HousingSpace");
            (!TroopSpec::is_siege_row(&row) && h > 0 && h <= housing).then_some((n, h))
        })
        .collect()
}

/// A rough strength of a unit at the level the export keeps for this Town Hall: hit points times damage per second
/// (at least 1), read from its row. Templates use it to order heroes, pets and siege machines without naming any.
pub fn strength(data: &GameData, section: Section, name: &str) -> i64 {
    let row = match section {
        Section::Heroes => data.max_level(section, name).and_then(|l| data.row(section, name, Some(l)).ok()),
        Section::Pets => data.pet(name, None),
        _ => data.row(section, name, None).ok(),
    };
    row.map_or(0, |r| r.int("Hitpoints").max(0).saturating_mul(r.int("DPS").max(1)))
}
