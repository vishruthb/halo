"""The loadout menu an answer picks its army from: a JSON file of cocsim armies by id, built on one table export by a
search over training bases, with the example answer the prompt shows (``sft example`` attaches one from teacher
plans). A placeholder menu stands in for testing and is refused by every scored run."""

import hashlib
import json
import re
from dataclasses import dataclass
from pathlib import Path

from .plan import PlanError, Roster, Rules
from .rows import eval_bases, scouted_training_base, train_bases
from .tables import LAYOUTS

MENU_FORMAT = 1
# The menu is listed in every prompt: 16 of the teacher's longest armies make prompts of up to 9,274 tokens.
MAX_LOADOUTS = 16
LOADOUT_ID = re.compile(r"[A-Za-z0-9_-]{1,12}")
MENU_KEYS = frozenset({"format", "name", "placeholder", "export_sha256", "cocsim_sha256", "searched_on", "loadouts"})
LOADOUT_KEYS = frozenset({"id", "army", "stats"})
EXAMPLE_KEYS = frozenset({"base", "sym", "answer", "source"})


def menu_digest(menu):
    """The sha256 a teacher row records of the menu it was searched on: of the menu's JSON without its example, keys
    sorted, written compactly (separators "," and ":") with non-ASCII kept, in UTF-8. Attaching an example leaves it
    unchanged."""
    body = {key: value for key, value in menu.items() if key != "example"}
    text = json.dumps(body, sort_keys=True, separators=(",", ":"), ensure_ascii=False)
    return hashlib.sha256(text.encode()).hexdigest()


@dataclass(frozen=True)
class Menu:
    """A read menu: its name, whether it is a placeholder, its file's sha256, its digest (menu_digest), each
    loadout's army by id in the file's order, and the example answer the prompt shows with the training base it was
    written for."""

    name: str
    placeholder: bool
    sha256: str
    digest: str
    loadouts: dict
    example: dict

    def pin(self):
        """What a result records of the menu it ran on."""
        return {"name": self.name, "sha256": self.sha256, "digest": self.digest, "placeholder": self.placeholder}


def canonical_army(army):
    """``army`` with unset fields and the default ground mode left out, heroes in name order and each hero's equipment
    sorted, so two spellings of one army compare equal."""

    def kept(entry):
        return {k: v for k, v in entry.items() if v not in (None, {}, [])}

    heroes = [
        kept(
            {
                **hero,
                "equipment": sorted(hero.get("equipment", [])),
                "mode": None if hero.get("mode") == "ground" else hero.get("mode"),
            }
        )
        for hero in army.get("heroes", [])
    ]
    return kept({**army, "heroes": sorted(heroes, key=lambda hero: hero["name"])})


def find_loadout(loadouts, army):
    """The id of the loadout whose army is ``army``, or None."""
    wanted = canonical_army(army)
    return next((key for key, held in loadouts.items() if canonical_army(held) == wanted), None)


def _require(condition, path, why):
    if not condition:
        raise ValueError(f"{path}: {why}")


def read_menu(path, tables, suite, layouts=LAYOUTS, *, example=True):
    """The menu at ``path``, refused when it was built on another export, searched a base of an eval set or outside the
    suite's training list, holds an army past the caps, repeats an id or an army, or (with ``example``) carries no
    example answer that plays as written on a training base of no eval set."""
    raw = Path(path).read_bytes()
    menu = json.loads(raw)
    _require(isinstance(menu, dict) and menu.get("format") == MENU_FORMAT, path, f"not a menu of format {MENU_FORMAT}")
    extra = menu.keys() - MENU_KEYS - {"example"}
    _require(not extra and not MENU_KEYS - {"cocsim_sha256"} - menu.keys(), path, f"keys must be {sorted(MENU_KEYS)}")
    _require(isinstance(menu["name"], str) and menu["name"], path, "name must be a non-empty string")
    _require(isinstance(menu["placeholder"], bool), path, "placeholder must be true or false")
    _require(menu["export_sha256"] == tables.sha256, path, "it was built on another table export than the one loaded")
    searched = menu["searched_on"]
    _require(isinstance(searched, list) and all(isinstance(b, str) for b in searched), path, "searched_on lists bases")
    held_out = sorted(set(searched) & eval_bases(suite))
    _require(not held_out, path, f"its search played bases of the suite's eval sets: {held_out[:5]}")
    off = sorted(set(searched) - train_bases(suite))
    _require(not off, path, f"its search played bases outside the suite's training list: {off[:5]}")
    entries = menu["loadouts"]
    _require(isinstance(entries, list) and 0 < len(entries) <= MAX_LOADOUTS, path, f"1..{MAX_LOADOUTS} loadouts")
    roster, loadouts = Roster(tables), {}
    for entry in entries:
        _require(
            isinstance(entry, dict) and {"id", "army"} <= entry.keys() <= LOADOUT_KEYS,
            path,
            "a loadout is {id, army, stats}",
        )
        key = entry["id"]
        _require(
            isinstance(key, str) and LOADOUT_ID.fullmatch(key), path, f"loadout id {key!r} is not {LOADOUT_ID.pattern}"
        )
        _require(key != "none", path, "loadout id 'none' is kept for answers that name no loadout")
        _require(key not in loadouts, path, f"loadout id {key!r} is repeated")
        try:
            roster.validate_army(entry["army"], f"loadout {key}")
        except PlanError as exc:
            raise ValueError(f"{path}: {exc}") from exc
        _require(find_loadout(loadouts, entry["army"]) is None, path, f"loadout {key} repeats another's army")
        loadouts[key] = entry["army"]
    shown = menu.get("example")
    if example:
        _require(
            isinstance(shown, dict) and shown.keys() == EXAMPLE_KEYS, path, "no example: attach one (sft example)"
        )
        _require(shown["base"] not in eval_bases(suite), path, f"the example's base {shown['base']} is an eval base")
        rules = Rules(tables, scouted_training_base(tables, suite, shown["base"], shown["sym"], layouts))
        try:
            rules.require_legal(shown["answer"], loadouts)
        except PlanError as exc:
            raise ValueError(f"{path}: the example on {shown['base']} does not play as written: {exc}") from exc
    sha256 = hashlib.sha256(raw).hexdigest()
    return Menu(menu["name"], menu["placeholder"], sha256, menu_digest(menu), loadouts, shown)


def reject_placeholder(menu):
    """Refuse a placeholder menu: a score on it is not a result."""
    if menu.placeholder:
        raise ValueError(f"menu {menu.name!r} is a placeholder, which no scored run takes; pass the search's menu")
