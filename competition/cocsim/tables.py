"""The game2sim export as cocsim reads it: the TH18 attacker roster, army limits and building facts."""

import hashlib
import json
from dataclasses import dataclass
from functools import cached_property
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]
EXPORT = HERE / "data" / "coc-18.600.7-th18.json"
LAYOUTS = HERE / "layouts"
SUITE = HERE / "evalsets" / "th18-v2.json"

# The Phoenix's respawned form: the export lists it beside the pets, but no hero can take it into a battle.
UNPICKABLE_PETS = ("Phoenix Egg",)
# Level columns gated by a building of the export's caps block (cocsim's Section::gate); other sections were cut to
# the Town Hall's maximum by the exporter, so their last level is the maximum.
GATES = {
    "heroes": ("RequiredHeroTavernLevel", "Hero Hall"),
    "equipment": ("RequiredBlacksmithLevel", "Blacksmith"),
    "pets": ("LaboratoryLevel", "Pet House"),
}
# Spell columns shown to the planner, with the words that say what each one does.
SPELL_EFFECTS = (
    ("Damage", "damage per pulse (negative heals)"),
    ("PoisonDPS", "poison dps"),
    ("DamageBoostPercent", "damage boost %"),
    ("SpeedBoost", "speed boost"),
    ("AttackSpeedBoost", "attack speed change %"),
    ("FreezeTimeMS", "freeze ms"),
    ("InvisibilityTime", "invisible ms"),
    ("BuildingDamagePermil", "building damage per mille"),
    ("UnitsToSpawn", "units spawned"),
    ("DuplicateHousing", "clones up to housing"),
    ("RecallHousing", "recalls up to housing"),
    ("ResurrectHitpointPercentage", "revives a hero at hp %"),
    ("ShieldTime", "shields ms"),
)


def column(levels, index, name):
    """A column at a level; a column filled only on the first level applies to every level (cocsim's Row::get)."""
    value = levels[index].get(name)
    if value is not None:
        return value
    if all(level.get(name) is None for level in levels[1:]):
        return levels[0].get(name)
    return None


def normalize(name):
    return "".join(c.lower() for c in name if c.isascii() and c.isalnum())


def tiles(hundredths):
    """Ranges, radii and speeds are hundredths of a tile (per second) in the tables."""
    return round((hundredths or 0) / 100, 2)


@dataclass(frozen=True)
class Fighter:
    """An attacking unit at its maximum level: distances in tiles, speed in tiles per second."""

    name: str
    housing: int
    hp: int
    dps: int
    range: float
    speed: float
    flying: bool
    air: bool
    ground: bool
    favourite: str
    splash: float
    super: bool


@dataclass(frozen=True)
class Spell:
    name: str
    housing: int
    radius: float
    pulses: int
    pulse_ms: int
    effects: tuple


@dataclass(frozen=True)
class Hero:
    fighter: Fighter
    slots: int
    alt_mode: bool
    equipment: tuple


@dataclass(frozen=True)
class Caps:
    camp: int
    spells: int
    cc_troops: int
    cc_spells: int
    heroes: int
    super_troops: int
    sieges: int


def read_suite(tables, path=SUITE):
    """The eval suite, refused when its canonical checksum or the export it was built on differ (Suite::load)."""
    suite = json.loads(Path(path).read_text())
    canonical = json.dumps({**suite, "checksum": ""}, sort_keys=True, separators=(",", ":"), ensure_ascii=False)
    if hashlib.sha256(canonical.encode()).hexdigest() != suite["checksum"]:
        raise ValueError(f"{path}: the checksum does not match the contents; restore the suite")
    if suite["data_sha256"] != tables.sha256:
        raise ValueError(f"{path} was built on another table export than the one loaded")
    return suite


def require_outside_repository(path, flag):
    """``path`` resolved, when no folder holding it is a git checkout or this repository; SystemExit names ``flag``
    otherwise. The folders themselves are checked, not a path prefix, so a case variant or a second mount is caught."""
    path = Path(path).resolve()
    for folder in (path, *path.parents):
        if folder.exists() and ((folder / ".git").exists() or folder.samefile(REPO)):
            raise SystemExit(f"{flag} {path} is inside the git checkout {folder}; write it outside any checkout")
    return path


def read_layout(suite, path, layouts=LAYOUTS):
    """A base layout by its path under the layouts root, refused unless it is the copy the suite pins."""
    raw = (Path(layouts) / path).read_bytes()
    if hashlib.sha256(raw).hexdigest() != suite["files"][path]:
        raise ValueError(f"{path} differs from the copy the suite pins; restore it")
    return json.loads(raw)


class Tables:
    """One export, read once. Menus are sorted by name, so an entry's place in a menu never depends on a base."""

    def __init__(self, path=EXPORT):
        raw = Path(path).read_bytes()
        self.sha256 = hashlib.sha256(raw).hexdigest()
        self.raw = json.loads(raw)
        self._widths = {}

    def levels(self, section, name):
        return self.raw[section][name]["levels"]

    def top(self, section, name):
        """Index of the highest level a battle uses (cocsim's GameData::max_level, minus one)."""
        levels = self.levels(section, name)
        if section not in GATES:
            return len(levels) - 1
        gate, building = GATES[section]
        cap = self.raw["caps"][building]
        allowed = 0
        for level in levels:
            value = level.get(gate)
            if isinstance(value, int) and value > cap:
                break
            allowed += 1
        return max(allowed, 1) - 1

    def value(self, section, name, name_of_column):
        return column(self.levels(section, name), self.top(section, name), name_of_column)

    def fighter(self, section, name):
        def get(c):
            return self.value(section, name, c)

        return Fighter(
            name=name,
            housing=get("HousingSpace") or 0,
            hp=get("Hitpoints") or 0,
            dps=get("DPS") or 0,
            range=tiles(get("AttackRange")),
            speed=tiles(get("Speed")),
            flying=bool(get("IsFlying")),
            air=bool(get("AirTargets")),
            ground=bool(get("GroundTargets")) or not get("AirTargets"),
            favourite=get("PreferedTargetBuildingClass") or "",
            splash=tiles(get("DamageRadius")),
            super=bool(get("EnabledBySuperLicence")),
        )

    def is_siege(self, troop):
        return self.value("troops", troop, "ProductionBuilding") == "Siege Workshop"

    @cached_property
    def troops(self):
        return tuple(self.fighter("troops", n) for n in sorted(self.raw["troops"]) if not self.is_siege(n))

    @cached_property
    def sieges(self):
        return tuple(self.fighter("troops", n) for n in sorted(self.raw["troops"]) if self.is_siege(n))

    @cached_property
    def spells(self):
        out = []
        for name in sorted(self.raw["spells"]):

            def get(c, name=name):
                return self.value("spells", name, c)

            effects = tuple((label, get(c)) for c, label in SPELL_EFFECTS if get(c) not in (None, 0, "0", False))
            out.append(
                Spell(
                    name,
                    get("HousingSpace") or 0,
                    tiles(get("Radius")),
                    get("NumberOfHits") or 0,
                    get("TimeBetweenHitsMS") or 0,
                    effects,
                )
            )
        return tuple(out)

    @cached_property
    def equipment(self):
        """Usable equipment by name: the heroes allowed to carry it."""
        out = {}
        for name in sorted(self.raw["equipment"]):
            if self.value("equipment", name, "Deprecated"):
                continue
            allowed = self.value("equipment", name, "AllowedCharacters") or ""
            out[name] = tuple(h for h in allowed.split(";") if h)
        return out

    @cached_property
    def heroes(self):
        out = []
        for name in sorted(self.raw["heroes"]):
            slots = self.value("heroes", name, "ItemSlotCount") or 2
            items = tuple(e for e, allowed in self.equipment.items() if name in allowed)
            out.append(
                Hero(self.fighter("heroes", name), slots, bool(self.value("heroes", name, "HasAltMode")), items)
            )
        return tuple(out)

    @cached_property
    def pets(self):
        return tuple(self.fighter("pets", n) for n in sorted(self.raw["pets"]) if n not in UNPICKABLE_PETS)

    @cached_property
    def caps(self):
        army, caps, g = self.raw["army"], self.raw["caps"], self.raw["globals"]
        pairs = [(lv["NumberArray"], lv["AltNumberArray"]) for lv in g["TAVERN_LEVEL_TO_HERO_SLOT_COUNT"]["levels"]]
        return Caps(
            camp=army["camp_housing"],
            spells=army["spell_housing"],
            cc_troops=army["clan_castle"]["troops"],
            cc_spells=army["clan_castle"]["spells"],
            heroes=max(slots for level, slots in pairs if level <= caps["Hero Hall"]),
            super_troops=g["MAX_ACTIVE_SUPER_LICENCES"]["levels"][0]["NumberValue"],
            sieges=1,
        )

    @cached_property
    def _names(self):
        return {s: {normalize(n): n for n in self.raw[s]} for s in ("buildings", "traps")}

    def resolve(self, layout_id):
        """(section, name) of a layout id, buildings before traps (cocsim's GameData::resolve)."""
        wanted = "siegeworkshop" if layout_id == "workshop" else normalize(layout_id)
        for section in ("buildings", "traps"):
            name = self._names[section].get(wanted)
            if name is not None:
                return section, name
        return None

    def width(self, layout_id):
        """Footprint side in tiles, or None for an id the export does not hold (hero banners, squad barracks)."""
        if layout_id not in self._widths:
            found = self.resolve(layout_id)
            self._widths[layout_id] = None if found is None else max(self.value(*found, "Width") or 0, 1)
        return self._widths[layout_id]

    def visible(self, layout_id):
        """Whether an attacker sees it while scouting: a building that is not hidden (cocsim's plan::scouted)."""
        found = self.resolve(layout_id)
        return found is not None and found[0] == "buildings" and not self.value(*found, "Hidden")

    def building(self, layout_id):
        return self.resolve(layout_id)[1]
