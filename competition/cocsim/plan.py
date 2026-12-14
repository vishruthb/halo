"""The answer: a loadout of the menu, by its id, and the timed actions it plays, as one JSON object.

An answer plays the way the game takes taps: an action the loadout or the base cannot take is dropped, a deploy past
the troops left is cut to them, and the actions play in time order. Each such repair is counted by kind (VIOLATIONS).
Only an answer that is not one JSON object, names no loadout of the menu or keeps no action plays nothing. A drop
names one of the base's numbered deploy spots, which :meth:`Rules.compiled` turns into the point cocsim reads; a
spell's point is in tiles, as in a cocsim layout. Time is in ticks.
"""

import json
from collections import Counter
from dataclasses import dataclass

from .scouting import DeployZone, point_cell
from .spots import N_SPOTS, spots

# cocsim's tick (rules::TICK_MS), at which it also reads a condition's milliseconds: 16 ms, so 62.5 ticks a second.
TICK_MS = 16
TICKS_PER_SECOND = 1000 / TICK_MS


def seconds_to_ticks(seconds):
    """The whole ticks ``seconds`` of battle last, truncated as cocsim's rules::secs_to_ticks truncates."""
    return seconds * 1000 // TICK_MS


# The battle after scouting, 180 s (rules::BATTLE_TICKS): 11,250 ticks.
BATTLE_TICKS = seconds_to_ticks(180)
# A full army's casts, hero actions and siege take at most 25 actions, the rest are troop drops, and teacher plans hold
# at most 30; a 48-action plan of the longest drops (Super Hog Rider, count 99, five-digit ticks) is 2,025 tokens.
MAX_ACTIONS = 48
ARMY_KEYS = frozenset({"troops", "spells", "heroes", "siege", "cc_troops", "cc_spells"})
HERO_KEYS = frozenset({"name", "level", "equipment", "equipment_levels", "pet", "pet_level", "mode"})
ANSWER_KEYS = frozenset({"loadout", "actions"})
# Each action type's required and optional keys besides "type" (the subset of cocsim's army::Action an answer uses).
ACTIONS = {
    "deploy": ({"tick", "troop", "count", "spot"}, set()),
    "deploy_hero": ({"tick", "hero", "spot"}, set()),
    "ability": ({"hero"}, {"tick", "when"}),
    "cast": ({"tick", "spell", "x", "y"}, {"source"}),
    "deploy_siege": ({"tick", "spot"}, set()),
    "open_siege": ({"tick"}, set()),
    "deploy_cc": ({"tick", "spot"}, set()),
    "deploy_recalled": ({"tick", "spot"}, {"troop", "count"}),
}
# The actions that put units down, each at a deploy spot.
DROPS = frozenset(kind for kind, (required, _) in ACTIONS.items() if "spot" in required)
# A hero ability's conditions (cocsim's army::When) and the values each takes.
CONDITIONS = {
    "hp_below_pct": range(1, 100),
    "percent_at_least": range(1, 101),
    "after_deploy_ms": range(0, BATTLE_TICKS * TICK_MS),
    "army_hp_below_pct": range(1, 100),
}
SOURCES = ("camp", "cc")
MODES = ("ground", "air")
# What an answer can break, and what reading it does about each.
VIOLATIONS = {
    "unparseable": "not one JSON object: nothing plays",
    "loadout": "no loadout of the menu named: nothing plays",
    "empty": "no action left to play: nothing plays",
    "malformed": "an action that is no object, of no known type, missing a key or holding a value of the wrong kind",
    "tick": "an action past the battle's end, dropped, or before its start, played at tick 0",
    "spot": "a drop at no deploy spot, dropped",
    "unit": "a troop, hero, spell, siege machine or Clan Castle troop the loadout lacks, dropped",
    "count": "a deploy past the troops left, cut to them or dropped, or a recall past a camp's housing, cut to it",
    "spell": "a cast with none of the spell left, dropped",
    "sequence": "a hero, ability, siege machine or Clan Castle action out of turn, dropped",
    "point": "a cast off the map, dropped",
    "excess": f"an action past the first {MAX_ACTIONS} in time order, dropped",
    "unknown_key": "a key the format does not hold, ignored",
    "unsorted": "an action written before one with a later tick, played in time order",
}


class PlanError(ValueError):
    """Why a JSON object is not a plan, or a loadout not an army."""


def _unique_keys(pairs):
    keys = [k for k, _ in pairs]
    if len(set(keys)) != len(keys):
        raise PlanError(f"a JSON object repeats a key: {sorted(k for k in set(keys) if keys.count(k) > 1)}")
    return dict(pairs)


def _no_constant(name):
    raise PlanError(f"{name} is not a number")


def parse(text):
    """The JSON object an answer holds: the whole text, whitespace aside, is one object with no repeated key."""
    try:
        value = json.loads(text, object_pairs_hook=_unique_keys, parse_constant=_no_constant)
    except PlanError:
        raise
    except (ValueError, RecursionError) as exc:
        # ValueError covers malformed JSON and an integer literal too long to read; RecursionError, deep nesting.
        raise PlanError(f"not one JSON object: {exc}") from exc
    if not isinstance(value, dict):
        raise PlanError("the answer must be one JSON object")
    return value


def dumps(value):
    """An answer's text: compact JSON."""
    return json.dumps(value, separators=(",", ":"), ensure_ascii=False)


def _keys(obj, required, optional, where):
    if not isinstance(obj, dict):
        raise PlanError(f"{where} must be a JSON object")
    missing, extra = set(required) - obj.keys(), obj.keys() - set(required) - set(optional)
    if missing:
        raise PlanError(f"{where} lacks {sorted(missing)}")
    if extra:
        raise PlanError(f"{where} has unknown keys {sorted(extra)}")


def _is_integer(value):
    return isinstance(value, int) and not isinstance(value, bool)


def _is_coordinate(value):
    """A number within a million tiles of the map, so no later arithmetic overflows."""
    return isinstance(value, int | float) and not isinstance(value, bool) and -1e6 <= value <= 1e6


def _integer(value, where, allowed):
    if not _is_integer(value) or value not in allowed:
        raise PlanError(f"{where} is {value!r}; it must be an integer in {allowed.start}..{allowed.stop - 1}")
    return value


def _name(value, where):
    if not isinstance(value, str):
        raise PlanError(f"{where} is {value!r}; it must be a name")
    return value


def _housing_used(chosen, menu):
    """The housing space ``chosen`` (names mapped to counts, every name on ``menu``) takes."""
    return sum(count * menu[name].housing for name, count in chosen.items())


def _first_seen(used, held):
    """The keys of ``used`` in the order it was filled (the order the actions first use them), then the keys of
    ``held`` that ``used`` lacks."""
    return [*used, *(key for key in held if key not in used)]


def _ledger(army, actions):
    """The tally's lines: what each kind of action spends of ``army``, in the order the actions spend it."""
    drops, casts, heroes, abilities = {}, {}, [], []
    for action in actions:
        kind = action["type"]
        if kind == "deploy":
            drops.setdefault(action["troop"], []).append(action["count"])
        elif kind == "cast":
            key = (action.get("source", "camp"), action["spell"])
            casts[key] = casts.get(key, 0) + 1
        elif kind == "deploy_hero":
            heroes.append(action["hero"])
        elif kind == "ability":
            abilities.append(action["hero"])
    kinds = {action["type"] for action in actions}
    held = {("camp", name): count for name, count in army.get("spells", {}).items()}
    held |= {("cc", name): count for name, count in army.get("cc_spells", {}).items()}
    siege = "none" if army.get("siege") is None else "kept"
    if "deploy_siege" in kinds:
        siege = "deployed, opened" if "open_siege" in kinds else "deployed"
    # With a siege machine the Clan Castle troops ride in it, and deploy_cc is refused.
    castle = "none" if not army.get("cc_troops") else "kept"
    if army.get("cc_troops") and "deploy_siege" in kinds:
        castle = "in the siege machine"
    elif army.get("cc_troops") and "deploy_cc" in kinds:
        castle = "deployed"
    return [
        "deploys:",
        *(
            f"- {name}: {'+'.join(map(str, drops.get(name, []))) or 'none'} = {sum(drops.get(name, []))} "
            f"of {army['troops'][name]}"
            for name in _first_seen(drops, army["troops"])
        ),
        "casts:",
        *(
            f"- {name}{' (cc)' if source == 'cc' else ''}: {casts.get((source, name), 0)} of {held[source, name]}"
            for source, name in _first_seen(casts, held)
        ),
        f"heroes deployed: {', '.join(heroes) or 'none'} = {len(heroes)} of {len(army.get('heroes', []))}",
        f"abilities used: {', '.join(abilities) or 'none'}",
        f"siege machine: {siege}",
        f"clan castle: {castle}",
    ]


class Roster:
    """The export's attackers and army caps, which a loadout's army is held to."""

    def __init__(self, tables):
        self.tables = tables
        self.troops = {f.name: f for f in tables.troops if f.housing > 0}
        self.sieges = {f.name for f in tables.sieges}
        self.spells = {s.name: s for s in tables.spells if s.housing > 0}
        self.heroes = {h.fighter.name: h for h in tables.heroes}
        self.pets = {p.name for p in tables.pets}

    def validate_army(self, army, where="army"):
        """Raise PlanError naming the first cap or roster rule ``army`` (cocsim's Loadout) breaks: housing, super troop
        types, hero slots, equipment its hero carries, one pet per hero, levels within the caps, an air mode only on a
        hero that has one."""
        _keys(army, {"troops"}, ARMY_KEYS - {"troops"}, where)
        (_, chosen, camp), *others = self._housing_caps()
        if not self._housing(army["troops"], chosen, camp, f"{where}.troops"):
            raise PlanError(f"{where}.troops is empty")
        if len(supers := self.super_troops(army["troops"])) > (cap := self.tables.caps.super_troops):
            raise PlanError(f"{where}.troops has {len(supers)} super troop types; at most {cap}")
        for section, chosen, cap in others:
            self._housing(army.get(section, {}), chosen, cap, f"{where}.{section}")
        siege = army.get("siege")
        if siege is not None and _name(siege, f"{where}.siege") not in self.sieges:
            raise PlanError(f"{where}.siege: {siege!r} is not a siege machine")
        self._heroes(army.get("heroes", []), where)

    def gaps(self, army):
        """What a valid ``army`` leaves unused of the caps, each as a phrase: hero slots, a hero's equipment slots or
        pet, the siege machine, and housing in the camps, the spell factories and the Clan Castle; none when full."""
        heroes, slots = army.get("heroes", []), self.tables.caps.heroes
        gaps = [f"{len(heroes)} of {slots} heroes"] if len(heroes) < slots else []
        for entry in heroes:
            if (worn := len(entry.get("equipment", []))) < (pieces := self.heroes[entry["name"]].slots):
                gaps.append(f"{entry['name']} wears {worn} of {pieces} equipment")
            if entry.get("pet") is None:
                gaps.append(f"{entry['name']} has no pet")
        if army.get("siege") is None:
            gaps.append("no siege machine")
        for section, chosen, cap in self._housing_caps():
            if (used := _housing_used(army.get(section, {}), chosen)) < cap:
                gaps.append(f"{section} take {used} of {cap} housing")
        return gaps

    def super_troops(self, troops):
        return [name for name in troops if self.troops[name].super]

    def top_level(self, section, name):
        """The highest level of ``name`` a battle allows (its caps' gate)."""
        return self.tables.top(section, name) + 1

    def _housing_caps(self):
        """(section, the units it chooses from, its housing cap) of each housing section of an army, troops first."""
        caps = self.tables.caps
        return (
            ("troops", self.troops, caps.camp),
            ("spells", self.spells, caps.spells),
            ("cc_troops", self.troops, caps.cc_troops),
            ("cc_spells", self.spells, caps.cc_spells),
        )

    @staticmethod
    def _housing(chosen, menu, cap, where):
        if not isinstance(chosen, dict):
            raise PlanError(f"{where} must map names to counts")
        for name, count in chosen.items():
            if name not in menu:
                raise PlanError(f"{where}: {name!r} is not one to choose")
            _integer(count, f"{where}.{name}", range(1, cap + 1))
        used = _housing_used(chosen, menu)
        if used > cap:
            raise PlanError(f"{where} take {used} housing; at most {cap}")
        return chosen

    def _level(self, value, section, name, where):
        _integer(value, where, range(1, self.top_level(section, name) + 1))

    def _heroes(self, heroes, where):
        if not isinstance(heroes, list):
            raise PlanError(f"{where}.heroes must be a list")
        if len(heroes) > self.tables.caps.heroes:
            raise PlanError(f"{where}.heroes has {len(heroes)} heroes; at most {self.tables.caps.heroes}")
        names, pets = set(), set()
        for i, entry in enumerate(heroes):
            at = f"{where}.heroes[{i}]"
            _keys(entry, {"name"}, HERO_KEYS - {"name"}, at)
            name = _name(entry["name"], f"{at}.name")
            hero = self.heroes.get(name)
            if hero is None or name in names:
                raise PlanError(f"{at}: {name!r} is not a hero to choose, or is chosen twice")
            names.add(name)
            if "level" in entry:
                self._level(entry["level"], "heroes", name, f"{at}.level")
            items = entry.get("equipment", [])
            if not isinstance(items, list) or len(items) > hero.slots:
                raise PlanError(f"{at}.equipment must list at most {hero.slots} pieces")
            for j, item in enumerate(items):
                if _name(item, f"{at}.equipment[{j}]") not in hero.equipment or item in items[:j]:
                    raise PlanError(f"{at}.equipment: {item!r} is not equipment {name} carries, or is listed twice")
            levels = entry.get("equipment_levels", {})
            if not isinstance(levels, dict) or set(levels) - set(items):
                raise PlanError(f"{at}.equipment_levels must map pieces the hero carries to levels")
            for item, level in levels.items():
                self._level(level, "equipment", item, f"{at}.equipment_levels.{item}")
            pet = entry.get("pet")
            if pet is not None and (_name(pet, f"{at}.pet") not in self.pets or pet in pets):
                raise PlanError(f"{at}.pet: {pet!r} is not a pet to choose, or goes with another hero")
            pets.add(pet)
            if "pet_level" in entry:
                if pet is None:
                    raise PlanError(f"{at}.pet_level needs a pet")
                self._level(entry["pet_level"], "pets", pet, f"{at}.pet_level")
            mode = entry.get("mode")
            if mode is not None and (_name(mode, f"{at}.mode") not in MODES or not hero.alt_mode):
                raise PlanError(f"{at}.mode: {mode!r}; only a hero with an air mode takes 'ground' or 'air'")


@dataclass(frozen=True)
class Reading:
    """What an answer plays: the loadout it names and ``plan``, its army and actions as played, in time order (None
    when nothing plays), with each repair counted by kind (VIOLATIONS) and the actions it listed."""

    loadout: str | None
    plan: dict | None
    violations: dict
    written: int

    def __post_init__(self):
        if undocumented := self.violations.keys() - VIOLATIONS.keys():
            raise ValueError(f"violation kinds {sorted(undocumented)} are not in VIOLATIONS: describe them there")

    @property
    def legal(self):
        """Whether the answer plays as written: no violation of any kind, an unknown key or an unsorted action
        included."""
        return not self.violations

    @property
    def dropped(self):
        """Actions listed and not played."""
        return self.written - (len(self.plan["actions"]) if self.plan else 0)


def _is_malformed(action, kind):
    """Whether a value of ``action`` is of the wrong kind for its type."""
    names = [action[k] for k in ("troop", "hero", "spell") if k in action]
    if any(not isinstance(name, str) for name in names) or ("tick" in action and not _is_integer(action["tick"])):
        return True
    if "count" in action and not (_is_integer(action["count"]) and action["count"] >= 1):
        return True
    if kind == "cast":
        return action.get("source", "camp") not in SOURCES or not all(_is_coordinate(action[k]) for k in ("x", "y"))
    if kind == "ability":
        when = action.get("when")
        if when is None:
            return "tick" not in action
        if not isinstance(when, dict) or len(when) != 1 or next(iter(when)) not in CONDITIONS:
            return True
        ((name, value),) = when.items()
        return not _is_integer(value) or value not in CONDITIONS[name]
    return False


def _lacks_unit(action, kind, roster, army):
    """Whether ``action`` names a unit the army lacks (or, recalling troops, names no troop)."""
    if kind == "deploy":
        return action["troop"] not in army["troops"]
    if kind in ("deploy_hero", "ability"):
        return action["hero"] not in {entry["name"] for entry in army.get("heroes", [])}
    if kind == "cast":
        return action["spell"] not in army.get("cc_spells" if action.get("source") == "cc" else "spells", {})
    if kind in ("deploy_siege", "open_siege"):
        return army.get("siege") is None
    if kind == "deploy_cc":
        return not army.get("cc_troops")
    return "troop" in action and action["troop"] not in roster.troops


def _shape(action, roster, army):
    """(the action with unknown keys taken out and its tick moved into the battle, or None when dropped; the kinds of
    violation it holds)."""
    if not isinstance(action, dict) or not isinstance(action.get("type"), str) or action["type"] not in ACTIONS:
        return None, ["malformed"]
    required, optional = ACTIONS[action["type"]]
    if required - action.keys():
        return None, ["malformed"]
    extra = action.keys() - required - optional - {"type"}
    found = ["unknown_key"] * len(extra)
    action = {k: v for k, v in action.items() if k not in extra}
    kind = action["type"]
    if _is_malformed(action, kind):
        return None, [*found, "malformed"]
    if "tick" in action:
        if action["tick"] >= BATTLE_TICKS:
            return None, [*found, "tick"]
        if action["tick"] < 0:
            action["tick"] = 0
            found.append("tick")
    if _lacks_unit(action, kind, roster, army):
        return None, [*found, "unit"]
    if kind == "deploy_recalled" and action.get("count", 0) > roster.tables.caps.camp:
        # No army holds a recall's count down, and cocsim reads it as a machine integer: it is cut to a camp's housing.
        action = {**action, "count": roster.tables.caps.camp}
        found.append("count")
    if kind in DROPS and not (_is_integer(action["spot"]) and 0 <= action["spot"] < N_SPOTS):
        return None, [*found, "spot"]
    if kind == "cast" and (point_cell(action["x"]) is None or point_cell(action["y"]) is None):
        return None, [*found, "point"]
    return action, found


def in_time_order(actions):
    """``actions`` stably sorted by tick, an ability with no tick right after its hero's first deploy (last, when the
    hero is never deployed), and whether the written order went back: a tick before the one written above it, or an
    ability with no tick above its hero's first deploy."""
    deployed, first = {}, {}
    for i, action in enumerate(actions):
        if action["type"] == "deploy_hero":
            deployed.setdefault(action["hero"], action["tick"])
            first.setdefault(action["hero"], i)

    def when(action):
        if "tick" in action:
            return action["tick"], 0
        return deployed.get(action["hero"], BATTLE_TICKS), 1

    ticks = [action["tick"] for action in actions if "tick" in action]
    early = any("tick" not in a and i < first.get(a["hero"], -1) for i, a in enumerate(actions))
    return sorted(actions, key=when), early or any(b < a for a, b in zip(ticks, ticks[1:], strict=False))


def _spend(actions, army):
    """(the actions the army can pay for, in order, with each deploy cut to the troops left; the kinds of violation
    the others hold)."""
    left = dict(army["troops"])
    held = {"camp": dict(army.get("spells", {})), "cc": dict(army.get("cc_spells", {}))}
    deployed, pressed, used = set(), set(), set()
    kept, found = [], []
    for action in actions:
        kind = action["type"]
        if kind == "deploy":
            if left[action["troop"]] == 0:
                found.append("count")
                continue
            if action["count"] > left[action["troop"]]:
                action = {**action, "count": left[action["troop"]]}
                found.append("count")
            left[action["troop"]] -= action["count"]
        elif kind == "deploy_hero":
            if action["hero"] in deployed:
                found.append("sequence")
                continue
            deployed.add(action["hero"])
        elif kind == "ability":
            if action["hero"] not in deployed or action["hero"] in pressed:
                found.append("sequence")
                continue
            pressed.add(action["hero"])
        elif kind == "cast":
            source = action.get("source", "camp")
            if held[source].get(action["spell"], 0) < 1:
                found.append("spell")
                continue
            held[source][action["spell"]] -= 1
        elif kind in ("deploy_siege", "open_siege", "deploy_cc"):
            # The siege machine and the Clan Castle troops each come out once, the siege opened once it is out; with
            # a siege machine the Clan Castle troops ride in it.
            out_of_turn = kind in used or (kind == "open_siege" and "deploy_siege" not in used)
            if out_of_turn or (kind == "deploy_cc" and army.get("siege") is not None):
                found.append("sequence")
                continue
            used.add(kind)
        kept.append(action)
    return kept, found


class Rules:
    """What one scouted base allows: the export's roster and army caps, and the deploy spots units are dropped at."""

    def __init__(self, tables, scouted):
        self.tables = tables
        self.roster = Roster(tables)
        self.spots = spots(tables, scouted)
        zone = DeployZone(tables, scouted)
        if illegal := [k for k, point in enumerate(self.spots) if not zone.is_legal(*point)]:
            raise ValueError(f"deploy spots {illegal} of base {scouted.get('name')!r} are not legal drop points")

    def read(self, text, loadouts):
        """The Reading of an answer's text, ``loadouts`` mapping each menu id to its army."""
        try:
            answer = parse(text)
        except PlanError:
            return Reading(None, None, {"unparseable": 1}, 0)
        return self.play(answer, loadouts)

    def play(self, answer, loadouts):
        """The Reading of ``answer``, a JSON object, ``loadouts`` mapping each menu id to its army."""
        found = ["unknown_key"] * len(answer.keys() - ANSWER_KEYS)
        actions = answer.get("actions")
        if not isinstance(actions, list):
            found.append("malformed")
            actions = []
        loadout = answer.get("loadout")
        if not isinstance(loadout, str) or loadout not in loadouts:
            return Reading(None, None, dict(Counter([*found, "loadout"])), len(actions))
        army = loadouts[loadout]
        shaped = []
        for action in actions:
            action, kinds = _shape(action, self.roster, army)
            found += kinds
            if action is not None:
                shaped.append(action)
        ordered, went_back = in_time_order(shaped)
        found += ["unsorted"] * went_back
        kept, spent = _spend(ordered, army)
        found += spent
        found += ["excess"] * max(len(kept) - MAX_ACTIONS, 0)
        kept = kept[:MAX_ACTIONS]
        if not kept:
            return Reading(loadout, None, dict(Counter([*found, "empty"])), len(actions))
        return Reading(loadout, {"army": army, "actions": kept}, dict(Counter(found)), len(actions))

    def require_legal(self, answer, loadouts):
        """The Reading of ``answer`` when it plays as written; PlanError names its violations otherwise."""
        reading = self.play(answer, loadouts)
        if reading.violations:
            raise PlanError(f"the answer does not play as written: {reading.violations}")
        return reading

    def compiled(self, plan):
        """``plan`` (a Reading's) as cocsim reads it: each drop at its spot's point."""
        actions = []
        for action in plan["actions"]:
            if action["type"] in DROPS:
                x, y = self.spots[action["spot"]]
                action = {**{k: v for k, v in action.items() if k != "spot"}, "x": x, "y": y}
            actions.append(action)
        return {**plan, "actions": actions}

    @staticmethod
    def tally(reading):
        """A legal Reading as the lines it is checked by: the loadout, then what the actions spend of its army, in the
        order they spend it."""
        return "\n".join([f"loadout: {reading.loadout}", *_ledger(reading.plan["army"], reading.plan["actions"])])
