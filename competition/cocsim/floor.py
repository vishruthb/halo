"""A menu's floor: what each loadout leaves out of a full army, and its score on a set's bases under plans no model
wrote, every unit dropped at one random spot or each unit at a random spot and tick, graded as the eval grades.
    python -m competition.cocsim.floor --menu MENU --out OUT.json --workers 8"""

import argparse
import json
import logging
import multiprocessing
import random
import statistics
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path

from halo.log import configure_cli_logging

from .environment import CocsimEnvironment
from .evaluate import bootstrap, score_answer
from .plan import MAX_ACTIONS, Roster, dumps, seconds_to_ticks
from .rows import episode_context, set_rows
from .scorer import LIBRARY
from .spots import N_SPOTS
from .tables import require_outside_repository

logger = logging.getLogger(__name__)

STRATEGIES = ("one_spot", "random")
# A random plan drops and casts in the battle's first 30 seconds, and fires an ability up to 30 seconds after its hero.
RANDOM_TICKS = seconds_to_ticks(30)
# The one-spot plan drops troops, siege machine and Clan Castle at once, heroes a second later, spells after five.
HERO_TICK = seconds_to_ticks(1)
SPELL_TICK = seconds_to_ticks(5)

# The environment a worker process grades with, set when the process starts.
grading = {}


def centres(tables, scouted, keep):
    """The centre of each scouted building whose defId ``keep`` accepts."""
    return [
        (p["x"] + width / 2, p["y"] + width / 2)
        for p in scouted["buildings"]
        if keep(p["defId"]) and (width := tables.width(p["defId"]))
    ]


def casts(army):
    """(source, spell) of each spell ``army`` carries, its own and then its Clan Castle's."""
    sections = (("camp", "spells"), ("cc", "cc_spells"))
    return [(source, name) for source, key in sections for name, n in army.get(key, {}).items() for _ in range(n)]


def cast(tick, source, spell, point):
    return {"type": "cast", "tick": tick, "spell": spell, "x": point[0], "y": point[1], "source": source}


def one_spot_actions(rng, army, aims):
    """Every unit at one random spot: troops and the siege machine (or the Clan Castle) at tick 0, each hero at
    HERO_TICK with its ability once it is down to half its hitpoints, each spell at SPELL_TICK on ``aims`` in turn."""
    spot = rng.randrange(N_SPOTS)
    actions = []
    if army.get("siege"):
        actions.append({"type": "deploy_siege", "tick": 0, "spot": spot})
    elif army.get("cc_troops"):
        actions.append({"type": "deploy_cc", "tick": 0, "spot": spot})
    actions += [
        {"type": "deploy", "tick": 0, "troop": troop, "count": count, "spot": spot}
        for troop, count in army["troops"].items()
    ]
    for hero in army.get("heroes", []):
        actions.append({"type": "deploy_hero", "tick": HERO_TICK, "hero": hero["name"], "spot": spot})
        actions.append({"type": "ability", "hero": hero["name"], "when": {"hp_below_pct": 50}})
    actions += [cast(SPELL_TICK, *spell, aims[i % len(aims)]) for i, spell in enumerate(casts(army))]
    return actions


def random_actions(rng, army, aims):
    """Every unit at a random spot and tick of the first RANDOM_TICKS, in time order: troops in random groups (of up to
    3, more when the plan would pass MAX_ACTIONS, and last one drop a troop), each hero's ability and the siege
    machine's opening at a random tick up to RANDOM_TICKS later, each spell on a random one of ``aims``. An army whose
    plan passes MAX_ACTIONS even so gets the one-drop plan, whose excess the rules cut, as for a one-spot plan."""
    for largest in (*range(3, max([3, *army["troops"].values()]) + 1), None):
        actions = []
        for troop, left in army["troops"].items():
            while left:
                count = left if largest is None else rng.randint(1, min(left, largest))
                left -= count
                tick, spot = rng.randrange(RANDOM_TICKS), rng.randrange(N_SPOTS)
                actions.append({"type": "deploy", "tick": tick, "troop": troop, "count": count, "spot": spot})
        for hero in army.get("heroes", []):
            tick = rng.randrange(RANDOM_TICKS)
            actions.append({"type": "deploy_hero", "tick": tick, "hero": hero["name"], "spot": rng.randrange(N_SPOTS)})
            actions.append({"type": "ability", "hero": hero["name"], "tick": rng.randint(tick, tick + RANDOM_TICKS)})
        if army.get("siege"):
            tick = rng.randrange(RANDOM_TICKS)
            actions.append({"type": "deploy_siege", "tick": tick, "spot": rng.randrange(N_SPOTS)})
            actions.append({"type": "open_siege", "tick": rng.randint(tick, tick + RANDOM_TICKS)})
        elif army.get("cc_troops"):
            actions.append({"type": "deploy_cc", "tick": rng.randrange(RANDOM_TICKS), "spot": rng.randrange(N_SPOTS)})
        actions += [cast(rng.randrange(RANDOM_TICKS), *spell, rng.choice(aims)) for spell in casts(army)]
        if len(actions) <= MAX_ACTIONS or largest is None:
            # An ability or the siege machine's opening goes after its deploy when both fall on one tick.
            return sorted(actions, key=lambda a: (a["tick"], a["type"] in ("ability", "open_siege")))


def answer(env, key, base, sym, strategy, seed, draw):
    """The answer a plan no model wrote gives on ``base`` under ``sym`` with loadout ``key``, drawn from a generator
    seeded by every argument but ``env``."""
    rng = random.Random(f"{seed}:{key}:{base}:{sym}:{strategy}:{draw}")
    scouted = env.bases(episode_context(base, sym))[1]
    targets = centres(env.tables, scouted, lambda kind: kind not in ("wall", "hero-banner"))
    army = env.menu.loadouts[key]
    if strategy == "one_spot":
        defenses = centres(env.tables, scouted, lambda kind: kind == "air-defense")
        actions = one_spot_actions(rng, army, defenses or targets)
    else:
        actions = random_actions(rng, army, targets)
    return dumps({"loadout": key, "actions": actions})


def start_grading(cocsim, menu, battle_seeds):
    """Set up a grading process: its own environment, a cocsim build per process."""
    grading["env"] = CocsimEnvironment(cocsim=str(cocsim), menu=str(menu), battle_seeds=battle_seeds)
    return grading["env"]


def grade(job):
    """The eval's reward (of 400; 0 when cocsim could not play it) and legality of one job's answer (answer's
    arguments), and whether cocsim played it."""
    env = grading["env"]
    verdict = score_answer(env, episode_context(job[1], job[2]), answer(env, *job), None, "stop")
    return verdict["reward"], verdict["legal"], verdict["unplayed"] is None


def summarize(jobs, grades):
    """By loadout and strategy: the mean reward over bases (each the mean of its draws, an answer cocsim could not
    play scoring 0 as in the eval) with its bootstrap interval, the legal share and the count of unplayed answers."""
    held = {}
    for (key, base, _, strategy, *_), (reward, legal, played) in zip(jobs, grades, strict=True):
        figures = held.setdefault(key, {}).setdefault(strategy, {"by_base": {}, "legal": [], "unplayed": 0})
        figures["legal"].append(legal)
        figures["unplayed"] += not played
        figures["by_base"].setdefault(base, []).append(reward)
    out = {}
    for key, strategies in held.items():
        for strategy, figures in strategies.items():
            per_base = [statistics.fmean(rewards) for rewards in figures["by_base"].values()]
            out.setdefault(key, {})[strategy] = {
                "mean": statistics.fmean(per_base),
                "ci95": bootstrap(per_base, random.Random(0)),
                "legal": statistics.fmean(figures["legal"]),
                "unplayed": figures["unplayed"],
            }
    return out


def render(result):
    """The floor as a plain-text table: each loadout's mean reward (of 400) by strategy, and what it lacks."""
    menu = result["menu"]
    lines = [
        f"menu {menu['name']}{' (a placeholder)' if menu['placeholder'] else ''} (sha256 {menu['sha256'][:12]}), "
        f"{result['set']}: {result['bases']} bases, {result['draws']} draws a base, battle seeds "
        f"{' '.join(map(str, result['battle_seeds']))}; mean reward of 400 [95% interval over bases]",
        f"{'loadout':14}" + "".join(f"{strategy:24}" for strategy in STRATEGIES) + "short of a full army",
    ]
    for key, figures in result["loadouts"].items():
        cells = "".join(
            f"{figures[s]['mean']:.1f} [{figures[s]['ci95'][0]:.1f}, {figures[s]['ci95'][1]:.1f}]".ljust(24)
            for s in STRATEGIES
        )
        lines.append(f"{key:14}{cells}{'; '.join(figures['gaps']) or 'nothing'}")
    # A plan this module wrote should be legal and playable: say when one was not.
    for key, figures in result["loadouts"].items():
        for strategy in STRATEGIES:
            legal, unplayed = figures[strategy]["legal"], figures[strategy]["unplayed"]
            if legal < 1 or unplayed:
                lines.append(f"{key} {strategy}: {100 * legal:.1f}% legal, {unplayed} unplayed (scored 0)")
    return "\n".join(lines) + "\n"


def build_parser():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--menu", required=True, help="the menu file")
    p.add_argument("--out", type=Path, required=True, help="the floor as JSON, outside any checkout")
    p.add_argument("--cocsim", default=str(LIBRARY), help="the cocsim build (default: the checked-in library)")
    p.add_argument("--set", default="dev", help="the suite's set whose bases the plans play (default dev)")
    p.add_argument("--draws", type=int, default=4, help="plans of each kind per loadout and base")
    p.add_argument("--seed", type=int, default=0, help="seeds every plan's draw")
    p.add_argument("--battle_seeds", type=int, nargs="+", help="default: the suite's")
    p.add_argument("--workers", type=int, default=1, help="grading processes")
    return p


def main():
    configure_cli_logging()
    p = build_parser()
    args = p.parse_args()
    if args.draws < 1 or args.workers < 1:
        p.error("--draws and --workers take 1 or more")
    out = require_outside_repository(args.out, "--out")
    env = start_grading(args.cocsim, args.menu, args.battle_seeds)
    rows = set_rows(env.suite, args.set)
    jobs = [
        (key, base, sym, strategy, args.seed, draw)
        for key in env.menu.loadouts
        for base, sym in rows
        for strategy in STRATEGIES
        for draw in range(args.draws)
    ]
    logger.info("%s plans on %s rows of %s", len(jobs), len(rows), args.set)
    if args.workers == 1:
        grades = [grade(job) for job in jobs]
    else:
        # Forked, each worker starts from this process's imports instead of importing Halo again.
        fork = multiprocessing.get_context("fork")
        setup = (args.cocsim, args.menu, args.battle_seeds)
        with ProcessPoolExecutor(args.workers, fork, initializer=start_grading, initargs=setup) as pool:
            grades = list(pool.map(grade, jobs, chunksize=4))
    roster = Roster(env.tables)
    floors = summarize(jobs, grades)
    result = {
        "menu": env.menu.pin(),
        "cocsim": {"path": str(args.cocsim), "sha256": env.simulator.sha256},
        "set": args.set,
        "bases": len({base for base, _ in rows}),
        "draws": args.draws,
        "seed": args.seed,
        "battle_seeds": env.battle_seeds,
        "loadouts": {key: {"gaps": roster.gaps(army), **floors[key]} for key, army in env.menu.loadouts.items()},
    }
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(json.dumps(result, indent=1))
    print(render(result), end="")  # noqa: T201 - the floor is the command's output


if __name__ == "__main__":
    main()
