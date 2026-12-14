"""The conversation for one scouted base: the rules, the plan format, the loadout menu and its units' stats as the
system turn, the base as the user turn. Every position and length is in tiles, as cocsim reads a plan."""

from collections import defaultdict
from dataclasses import dataclass

from .plan import BATTLE_TICKS, CONDITIONS, MAX_ACTIONS, TICK_MS, TICKS_PER_SECOND, Roster, dumps
from .scouting import BORDER, GRID
from .spots import CORNER_SPOTS, N_SPOTS, PER_SIDE, far_end
from .spots import spots as deploy_spots

EQUIPMENT_COLUMNS = (
    ("HitPoints", "hp+"),
    ("DPS", "dps+"),
    ("AttackSpeedPercentage", "attack speed+%"),
    ("HealOnActivation", "heal"),
    ("MainAbilities", "ability"),
)
# (layout id, mode) pairs cocsim plays with a building's Alt* columns (layout::ALTERNATE_MODES).
ALTERNATE_MODES = frozenset(
    {
        ("x-bow", "ground-air"),
        ("inferno-tower", "multi"),
        ("mortar", "burst"),
        ("multi-gear-tower", "fast-attack"),
        ("archer-tower", "fast-attack"),
        ("cannon", "burst"),
    }
)
# Crafting Station modes and the defense each builds (rules::SEASONAL_MODES).
CRAFTED = {"cake-a-pult": "Cake Thrower", "hero-hunter": "Headhunter Tower", "hot-candle": "Inferno Candle"}
# The map's sides in the order the deploy spots walk them, each PER_SIDE spots long.
SIDES = ("north", "east", "south", "west")
UNIT_COLUMNS = "hp dps range speed flying or ground targets"
TASK = "Write the attack."
# The thinking-effort level of the think answer mode (Inkling's template maps "low" to 0.2): the lowest one an
# environmental GRPO episode can carry, so every stage asks a think answer at one effort.
REASONING_EFFORT = "low"
# Inkling 2's part markers: a text part opens with TEXT_OPENER, reasoning with THINKING_START, and THINKING_CLOSE ends
# the reasoning and opens the text.
TEXT_OPENER = "<|message_model|><|content_text|>"
THINKING_START = "<|content_thinking|>"
THINKING_CLOSE = "<|end_message|>" + TEXT_OPENER


@dataclass(frozen=True)
class AnswerMode:
    """How the model is asked to answer: the thinking effort its conversation renders at, the text its turn opens with
    before it samples, and the most reasoning tokens it may write (None: no cap)."""

    name: str
    reasoning_effort: str
    prefix: str = ""
    thinking_budget: int | None = None


# "plan" writes the plan at once: its turn opens on the text part, at effort 0.
THINK = AnswerMode("think", REASONING_EFFORT)
PLAN = AnswerMode("plan", "none", TEXT_OPENER)
ANSWER_MODES = {mode.name: mode for mode in (THINK, PLAN)}


def resolve_answer_mode(name):
    """The answer mode ``name``: one of ANSWER_MODES, or "capB", reasoning ended after B >= 1 tokens, asked at the
    "minimal" effort so its rows train apart from think's."""
    if name in ANSWER_MODES:
        return ANSWER_MODES[name]
    budget = name.removeprefix("cap")
    if budget.isdigit() and budget == str(int(budget)) and int(budget) >= 1:
        return AnswerMode(name, "minimal", thinking_budget=int(budget))
    raise ValueError(
        f"answer mode {name!r} is none of {sorted(ANSWER_MODES)} or capB with B >= 1; plan answers with no reasoning"
    )


def targets(f):
    return {(True, True): "ground+air", (True, False): "ground", (False, True): "air"}[(f.ground, f.air)]


def unit_fields(f, moves=True):
    """A unit's columns after its name, in UNIT_COLUMNS order (without flying or ground when ``moves`` is off, for a
    table of one kind), then its labelled extras."""
    fields = [f.hp, f.dps, f"{f.range:g}", f"{f.speed:g}", *(["flying" if f.flying else "ground"] if moves else [])]
    fields += [targets(f)]
    fields += [f"favourite {f.favourite}"] if f.favourite else []
    fields += [f"splash {f.splash:g}"] if f.splash else []
    return [str(x) for x in fields]


def loadout_line(roster, key, army):
    """One loadout as the menu lists it, on one line: its id, then what it brings, each hero's air mode, equipment and
    pet in parentheses after it, and a level only where the loadout sets one below the top level of ``roster``."""

    def counts(chosen):
        return ", ".join(f"{name} {count}" for name, count in chosen.items())

    def leveled(section, name, level):
        return name if level is None or level == roster.top_level(section, name) else f"{name} lv{level}"

    def hero(entry):
        levels = entry.get("equipment_levels", {})
        gear = ["air"] if entry.get("mode") == "air" else []
        gear += [leveled("equipment", piece, levels.get(piece)) for piece in entry.get("equipment", [])]
        gear += [f"pet {leveled('pets', entry['pet'], entry.get('pet_level'))}"] if entry.get("pet") else []
        name = leveled("heroes", entry["name"], entry.get("level"))
        return f"{name}({', '.join(gear)})" if gear else name

    parts = [f"troops {counts(army['troops'])}"]
    parts += [f"spells {counts(army['spells'])}"] if army.get("spells") else []
    parts += [f"siege {army['siege']}"] if army.get("siege") else []
    parts += [f"heroes {', '.join(hero(entry) for entry in army['heroes'])}"] if army.get("heroes") else []
    parts += [f"cc troops {counts(army['cc_troops'])}"] if army.get("cc_troops") else []
    parts += [f"cc spells {counts(army['cc_spells'])}"] if army.get("cc_spells") else []
    return f"{key}: " + " | ".join(parts)


def menu_units(loadouts):
    """The names each unit table lists: every troop, spell, siege machine, hero, piece of equipment and pet of the
    loadouts."""
    units = {kind: set() for kind in ("troops", "spells", "sieges", "heroes", "equipment", "pets")}
    for army in loadouts.values():
        units["troops"] |= {*army["troops"], *army.get("cc_troops", {})}
        units["spells"] |= {*army.get("spells", {}), *army.get("cc_spells", {})}
        units["sieges"] |= {army["siege"]} if army.get("siege") else set()
        for entry in army.get("heroes", []):
            units["heroes"].add(entry["name"])
            units["equipment"] |= set(entry.get("equipment", []))
            units["pets"] |= {entry["pet"]} if entry.get("pet") else set()
    return units


def system_text(tables, menu):
    """The system turn: the rules, the answer's format, ``menu``'s loadouts and example, then the stats of every unit
    the loadouts hold."""
    lo, hi = -BORDER, GRID + BORDER
    conditions = ", ".join(f"{name} ({r.start}..{r.stop - 1})" for name, r in CONDITIONS.items())
    roster = Roster(tables)
    loadouts = "\n".join(loadout_line(roster, key, army) for key, army in menu.loadouts.items())
    rules = [
        "Plan a Clash of Clans attack on the scouted Town Hall 18 base, played by the cocsim simulator: pick one "
        "loadout below and write every timed action. Answer with one JSON object, the plan, and nothing else.",
        f"Positions are tiles: x runs east, y south; the base spans 0..{GRID} on both axes and the map with its border "
        f"{lo}..{hi}. Ranges, radii and splash are in tiles, speeds in tiles per second. Time is in ticks, "
        f"{TICKS_PER_SECOND} per second; the battle lasts ticks 0..{BATTLE_TICKS - 1}.",
        'The plan is {"loadout": ID, "actions": [ACTION, ...]}, ID one of these loadouts (cc: Clan Castle; each unit '
        "at its top level unless a level is given; a hero's air mode, equipment and pet in parentheses):\n" + loadouts,
        f"ACTIONS: 1..{MAX_ACTIONS} of these, in time order:\n"
        '  {"type": "deploy", "tick", "troop", "count", "spot"}: troops of the loadout, at most the count left.\n'
        '  {"type": "deploy_hero", "tick", "hero", "spot"}: a hero of the loadout with its pet, once.\n'
        '  {"type": "ability", "hero", "tick"} or {"type": "ability", "hero", "when": {condition: value}}: the hero\'s '
        f"ability, once, after its deploy_hero; the conditions are {conditions}; after_deploy_ms counts {TICK_MS} ms "
        "per tick.\n"
        '  {"type": "cast", "tick", "spell", "x", "y", "source"}: a spell of the loadout ("camp", the default) or of '
        f'its Clan Castle spells ("cc"), on any point in {lo}..{hi}.\n'
        '  {"type": "deploy_siege", "tick", "spot"} and later {"type": "open_siege", "tick"}: the loadout\'s siege '
        "machine; the Clan Castle troops ride in it and come out when it is opened or destroyed.\n"
        '  {"type": "deploy_cc", "tick", "spot"}: the Clan Castle troops, when there is no siege machine.\n'
        '  {"type": "deploy_recalled", "tick", "spot", "troop", "count"}: troops a Recall spell or the Cosmic '
        "Portal took off the field, put down again (troop and count optional: every recalled troop); recalled "
        "troops never come back without it.\n"
        f'A drop (deploy, deploy_hero, deploy_siege, deploy_cc, deploy_recalled) lands at a "spot", 0..{N_SPOTS - 1}: '
        "one of the base's numbered deploy spots, listed with the base, which walk the map's edge clockwise from "
        "the north-west corner, each as close to the buildings as a drop may land. The exception is a spot whose line "
        "no building stands near: a drop there lands at the line's far end, in another corner of the map, which the "
        "listing names. The corner spots, the first and last of each side "
        f"({', '.join(map(str, CORNER_SPOTS))}), always land so.",
        "As the game ignores a tap it cannot act on, an action the loadout or the base cannot take is skipped and a "
        "deploy past the troops left puts down what is left. A plan that is not one JSON object, or names no loadout "
        "above, plays nothing.",
        f"Example plan, written for one of the training bases: {dumps(menu.example['answer'])}",
    ]
    units = menu_units(menu.loadouts)
    tables_shown = [
        troop_menu(tables, units["troops"]),
        spell_menu(tables, units["spells"]),
        hero_menu(tables, units["heroes"]),
        equipment_menu(tables, units["equipment"]),
        pet_menu(tables, units["pets"]),
        siege_menu(tables, units["sieges"]),
    ]
    return "\n\n".join(rules + [table for table in tables_shown if table])


def troop_menu(tables, names):
    """The troops ``names`` in up to four tables, plain and super, each ground then flying."""
    blocks = []
    for super_ in (False, True):
        for flying in (False, True):
            chosen = [f for f in tables.troops if f.name in names and f.super == super_ and f.flying == flying]
            if not chosen:
                continue
            kind = "Super troops" if super_ else "Troops"
            head = f"{kind}, {'flying' if flying else 'ground'} (name hp dps range speed targets):"
            lines = [" ".join([f.name, *unit_fields(f, moves=False)]) for f in chosen]
            blocks.append(head + "\n" + "\n".join(lines))
    return "\n".join(blocks)


def spell_menu(tables, names):
    lines = []
    for s in tables.spells:
        if s.name in names:
            lasts = f"{s.pulses} pulses {s.pulse_ms} ms apart" if s.pulses > 1 else "one pulse"
            lines.append(" ".join([s.name, f"{s.radius:g}", lasts, *(f"{k} {v}" for k, v in s.effects)]))
    return "Spells (name radius duration effects):\n" + "\n".join(lines) if lines else ""


def hero_menu(tables, names):
    """The heroes ``names``, each at its top level in its ground mode, a hero with an air mode saying so."""
    lines = [
        " ".join([h.fighter.name, *unit_fields(h.fighter), *(["(flies in air mode)"] if h.alt_mode else [])])
        for h in tables.heroes
        if h.fighter.name in names
    ]
    return f"Heroes (name {UNIT_COLUMNS}):\n" + "\n".join(lines) if lines else ""


def equipment_menu(tables, names):
    by_hero = defaultdict(list)
    for name, allowed in tables.equipment.items():
        if name not in names:
            continue
        if len(allowed) != 1:
            raise ValueError(f"{name} goes on {allowed}; the equipment table lists each piece under one hero")
        stats = [f"{label} {v}" for c, label in EQUIPMENT_COLUMNS if (v := tables.value("equipment", name, c))]
        by_hero[allowed[0]].append(" ".join([name, *stats]))
    groups = (f"{hero}:\n" + "\n".join(pieces) for hero, pieces in sorted(by_hero.items()))
    return "Equipment by hero (name bonuses ability):\n" + "\n".join(groups) if by_hero else ""


def pet_menu(tables, names):
    lines = []
    for p in tables.pets:
        if p.name in names:
            ability = tables.value("pets", p.name, "SpecialAbilities")
            lines.append(" ".join([p.name, *unit_fields(p), *([f"ability {ability}"] if ability else [])]))
    return f"Pets (name {UNIT_COLUMNS} ability):\n" + "\n".join(lines) if lines else ""


def siege_menu(tables, names):
    lines = [" ".join([f.name, *unit_fields(f)]) for f in tables.sieges if f.name in names]
    return f"Siege machines (name {UNIT_COLUMNS}):\n" + "\n".join(lines) if lines else ""


def runs(values):
    """The runs of consecutive integers in ``values``, as [first, last] pairs."""
    spans = []
    for v in sorted(values):
        if spans and spans[-1][1] == v - 1:
            spans[-1][1] = v
        else:
            spans.append([v, v])
    return spans


def run_line(key, spans):
    return f"{key}:" + " ".join(f"{a}-{b}" if b > a else f"{a}" for a, b in spans)


def wall_lines(tiles, rows_first):
    """(row lines, column lines) spelling the wall tiles: every run of two or more along rows (along columns when
    ``rows_first`` is off) on its line, then every tile left over, lone ones included, along the other axis."""
    along = defaultdict(set)
    for x, y in tiles:
        line, at = (y, x) if rows_first else (x, y)
        along[line].add(at)
    first, taken = {}, set()
    for line, spots in along.items():
        if long := [r for r in runs(spots) if r[1] > r[0]]:
            first[line] = long
            taken |= {(line, at) for a, b in long for at in range(a, b + 1)}
    across = defaultdict(set)
    for x, y in tiles:
        line, at = (y, x) if rows_first else (x, y)
        if (line, at) not in taken:
            across[at].add(line)
    first_lines = [run_line(k, v) for k, v in sorted(first.items())]
    other_lines = [run_line(k, runs(v)) for k, v in sorted(across.items())]
    return (first_lines, other_lines) if rows_first else (other_lines, first_lines)


def attack_mode(tables, kind, mode):
    """The mode that changes a building's attack in cocsim (an alternate mode, a crafted defense, a spell tower's
    spell), or None when the building has one attack."""
    section, name = tables.resolve(kind)
    if tables.value(section, name, "SeasonalDefense"):
        return mode
    if tables.levels(section, name)[0].get("UnlockWeaponMode"):
        return mode or tables.levels(section, name)[0]["UnlockWeaponMode"].removeprefix(name.replace(" ", ""))
    return mode if (kind, mode) in ALTERNATE_MODES else None


def attack_fields(tables, kind, mode):
    """A building's attack as cocsim arms it (spec::Weapon::build): none when it has no damage or push in range."""
    section, name = tables.resolve(kind)
    if tables.value(section, name, "SeasonalDefense"):
        return [f"crafted {CRAFTED[mode]}" if mode in CRAFTED else "crafted defense not simulated"]
    if tables.levels(section, name)[0].get("UnlockWeaponMode"):
        return [f"casts a {mode} spell", f"range {(tables.value(section, name, 'AttackRange') or 0) / 100:g}"]
    alt = (kind, mode) in ALTERNATE_MODES

    def col(c):
        value = tables.value(section, name, f"Alt{c}") if alt else None
        return tables.value(section, name, c) if value is None else value

    dps, per_hit, push, reach = (col(c) or 0 for c in ("DPS", "Damage", "ShockwavePushStrength", "AttackRange"))
    if not ((dps > 0 or per_hit > 0 or push > 0) and reach > 0):
        return []
    interval = max(col("AttackSpeed") or 0, 16)
    if dps > 0:
        ramp = [tables.value(section, name, c) for c in ("DPSLv2", "DPSLv3")]
        rising = not alt and tables.value(section, name, "IncreasingDamage") and all(ramp)
        fields = [f"dps {dps}" + (f" rising to {ramp[0]} then {ramp[1]}" if rising else "")]
    elif per_hit > 0:
        fields = [f"hits for {per_hit} every {interval / 1000:g} s"]
    else:
        fields = ["pushes troops back"]
    if col("MultiTargets") and (col("NumMultiTargets") or 0) > 1:
        fields.append(f"{col('NumMultiTargets')} targets at once")
    if col("DamageRadius"):
        fields.append(f"splash {col('DamageRadius') / 100:g}")
    if col("MinAttackRange"):
        fields.append(f"min range {col('MinAttackRange') / 100:g}")
    if col("TargetingConeAngle"):
        fields.append(f"cone {col('TargetingConeAngle')}")
    air, ground = bool(col("AirTargets")), bool(col("GroundTargets"))
    fields += [f"range {reach / 100:g}", "targets " + ("ground+air" if air and ground else "air" if air else "ground")]
    return fields


def base_text(tables, scouted):
    groups, banners, walls = defaultdict(list), [], []
    for p in scouted["buildings"]:
        if p["defId"] == "hero-banner":
            banners.append(f"{p.get('mode', '?')} {p['x']},{p['y']}")
        elif p["defId"] == "wall":
            walls.append((p["x"], p["y"]))
        else:
            groups[p["defId"], attack_mode(tables, p["defId"], p.get("mode"))].append(p)
    defenses, others = [], []
    for (kind, variant), placed in sorted(groups.items(), key=lambda g: (g[0][0], g[0][1] or "")):
        section, name = tables.resolve(kind)
        attack = attack_fields(tables, kind, variant)
        coned = any(field.startswith("cone ") for field in attack)
        spots = []
        for p in placed:
            shown = p.get("mode") if variant is None else None
            spot = f"{p['x']},{p['y']}" + (f" {shown}" if shown else "")
            if coned:
                # cocsim ignores the cone of a placement whose layout gives no facing.
                spot += f" facing {p['facing']}" if p.get("facing") is not None else " all round"
            spots.append(spot)
        cells = [kind + (f" ({variant})" if variant else ""), str(tables.width(kind))]
        cells += [str(tables.value(section, name, "Hitpoints") or 0)]
        if attack and attack[-1].startswith("targets "):
            *what, reach, aim = attack
            cells += [*what, reach.removeprefix("range "), aim.removeprefix("targets ")]
            defenses.append("|".join(cells) + ":" + " ".join(spots))
        else:
            others.append("|".join([*cells, *attack]) + ":" + " ".join(spots))
    text = [
        "Scouted base. Each line: the building (its mode)|size in tiles|hp|..., then the top-left tile x,y of each "
        "one (its mode, its facing).",
        "Defenses (building|size|hp|attack|range|targets). A defense with a cone N fires only at troops within N/2 "
        "degrees of its facing, given in degrees clockwise from north (0 points toward y=0, 90 toward +x), or all "
        "round where its facing is unknown; one with a min range never fires closer than that:",
        *defenses,
        "Other buildings (building|size|hp|what it does, if anything):",
        *others,
    ]
    if banners:
        text.append("Defending heroes (banners, 2x2 tiles, top-left x,y): " + " ".join(banners))
    rows, columns = min((wall_lines(walls, r) for r in (True, False)), key=lambda w: len("".join(w[0] + w[1])))
    text.append(f"Walls, one tile each, {len(walls)} in all. By row, y: the x of each run (first-last):")
    text += [*rows, "By column, x: the y of each run:", *columns]
    return "\n".join(text)


def nearest_building(tables, scouted, x, y):
    """The layout id of the building (not a wall or a banner) whose footprint lies nearest the point x, y."""

    def gap(p):
        width = tables.width(p["defId"])
        dx = max(p["x"] - x, 0, x - p["x"] - width)
        dy = max(p["y"] - y, 0, y - p["y"] - width)
        return dx * dx + dy * dy

    placed = [
        p for p in scouted["buildings"] if p["defId"] not in ("wall", "hero-banner") and tables.width(p["defId"])
    ]
    return min(placed, key=gap)["defId"] if placed else "none"


def spot_text(tables, scouted):
    """The base's deploy spots by side: each spot's id, its point and the building nearest it, and for a spot that
    lands at its line's far end the corner of the map it lands in."""
    points = deploy_spots(tables, scouted)
    lines = [
        "Deploy spots, by side as they walk the edge clockwise from the north-west corner (id x,y nearest building; a "
        "spot that lands at its line's far end also names the corner it lands in):"
    ]

    def cell(k):
        x, y = points[k]
        text = f"{k} {x:g},{y:g} {nearest_building(tables, scouted, x, y)}"
        if points[k] == far_end(k):
            text += f", {'north' if y < GRID / 2 else 'south'}-{'west' if x < GRID / 2 else 'east'} corner"
        return text

    for side, name in enumerate(SIDES):
        lines.append(f"{name}: " + "; ".join(cell(k) for k in range(side * PER_SIDE, (side + 1) * PER_SIDE)))
    return "\n".join(lines)


def task_text(tables, scouted):
    """The user turn: the scouted base and the request for the attack."""
    return base_text(tables, scouted) + "\n" + spot_text(tables, scouted) + "\n\n" + TASK


def messages(tables, menu, scouted):
    return [
        {"role": "system", "content": system_text(tables, menu)},
        {"role": "user", "content": task_text(tables, scouted)},
    ]
