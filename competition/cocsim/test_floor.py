import contextlib
import io
import json
import random
import statistics
import sys
import tempfile
import unittest
from collections import Counter
from pathlib import Path
from unittest import mock

from . import floor
from .plan import MAX_ACTIONS, Roster, Rules, dumps
from .rows import episode_context, set_rows
from .scorer import SimulatorError
from .test_environment import SeededSimulator, cocsim_environment, stub_cocsim
from .test_menu import write_menu
from .test_plan import FULL_ARMY, LOADOUTS

# SeededSimulator's battles: one star and 50% on seed 0, one and 60% on seed 1, three and 70% on seed 2.
SEEDED_REWARD = statistics.fmean([150, 160, 370])


def played(reading):
    """What a read plan puts down: each troop kind's count, the heroes deployed and those whose ability fires, each
    (source, spell) cast, the action types, and the spots it drops at."""
    plays = {
        "troops": Counter(),
        "heroes": set(),
        "abilities": set(),
        "casts": Counter(),
        "types": set(),
        "spots": set(),
    }
    for action in reading.plan["actions"]:
        plays["types"].add(action["type"])
        if action["type"] == "deploy":
            plays["troops"][action["troop"]] += action["count"]
        if action["type"] == "deploy_hero":
            plays["heroes"].add(action["hero"])
        if action["type"] == "ability":
            plays["abilities"].add(action["hero"])
        if action["type"] == "cast":
            plays["casts"][action.get("source", "camp"), action["spell"]] += 1
        if "spot" in action:
            plays["spots"].add(action["spot"])
    return plays


class PlanTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.loadouts = {**LOADOUTS, "F": FULL_ARMY}
        menu = [{"id": key, "army": army, "stats": {"mean_reward": 1.0}} for key, army in cls.loadouts.items()]
        cls.env = cocsim_environment(loadouts=menu)
        cls.rows = set_rows(cls.env.suite, "dev")[:3]

    def test_both_plans_play_the_whole_army_as_written(self):
        for key, army in self.loadouts.items():
            heroes = {hero["name"] for hero in army["heroes"]}
            spells = Counter(("camp", name) for name, n in army.get("spells", {}).items() for _ in range(n))
            spells += Counter(("cc", name) for name, n in army.get("cc_spells", {}).items() for _ in range(n))
            for base, sym in self.rows:
                rules = Rules(self.env.tables, self.env.bases(episode_context(base, sym))[1])
                for strategy in floor.STRATEGIES:
                    text = floor.answer(self.env, key, base, sym, strategy, 0, 0)
                    reading = rules.read(text, self.env.menu.loadouts)
                    self.assertEqual((reading.loadout, reading.violations), (key, {}), (key, base, strategy))
                    plays = played(reading)
                    self.assertEqual(dict(plays["troops"]), army["troops"])
                    self.assertEqual((plays["heroes"], plays["abilities"]), (heroes, heroes))
                    self.assertEqual(plays["casts"], spells)
                    self.assertEqual("deploy_siege" in plays["types"], bool(army.get("siege")))
                    self.assertEqual("open_siege" in plays["types"], bool(army.get("siege")) and strategy == "random")
                    self.assertEqual(
                        "deploy_cc" in plays["types"], bool(army.get("cc_troops") and not army.get("siege"))
                    )
                    if strategy == "one_spot":
                        self.assertEqual(len(plays["spots"]), 1)
                    self.assertEqual(text, floor.answer(self.env, key, base, sym, strategy, 0, 0))
                    self.assertNotEqual(text, floor.answer(self.env, key, base, sym, strategy, 0, 1))

    def test_a_random_plan_groups_troops_more_widely_until_it_fits_the_action_cap(self):
        # FULL_ARMY's 24 troops fit the cap in groups of up to 3.
        actions = floor.random_actions(random.Random(0), FULL_ARMY, [(10.0, 12.0)])
        counts = [a["count"] for a in actions if a["type"] == "deploy"]
        self.assertLessEqual(max(counts), 3)
        self.assertEqual(sum(counts), sum(FULL_ARMY["troops"].values()))
        army = {"troops": {"Archer": 200, "Barbarian": 100}, "spells": {"Rage": 2}}
        actions = floor.random_actions(random.Random(0), army, [(10.0, 12.0)])
        self.assertLessEqual(len(actions), MAX_ACTIONS)
        deployed = Counter()
        for action in actions:
            deployed[action.get("troop")] += action.get("count", 0)
        self.assertEqual({k: v for k, v in deployed.items() if k}, army["troops"])
        # Widened past groups of 3, yet still split rather than one drop a troop.
        self.assertGreater(max(a["count"] for a in actions if a["type"] == "deploy"), 3)
        self.assertGreater(len([a for a in actions if a["type"] == "deploy"]), len(army["troops"]))
        self.assertEqual([a["tick"] for a in actions], sorted(a["tick"] for a in actions))
        self.assertTrue(all(a["tick"] < floor.RANDOM_TICKS for a in actions if a["type"] == "deploy"))

    def test_a_random_plan_drops_each_troop_at_once_when_only_that_fits(self):
        # 16 troops in one drop each, 4 heroes and their abilities, a siege machine and its opening and 15 spells
        # make 41 actions: 7 short of MAX_ACTIONS, so a plan splitting troops 8 times does not fit.
        army = {
            "troops": {f"troop {i}": 10 for i in range(16)},
            "heroes": FULL_ARMY["heroes"],
            "siege": "Wall Wrecker",
        }
        army |= {"spells": {"Lightning": 11}, "cc_spells": {"Freeze": 4}}
        actions = floor.random_actions(random.Random(0), army, [(10.0, 12.0)])
        self.assertEqual(len(actions), 41)
        deploys = [(a["troop"], a["count"]) for a in actions if a["type"] == "deploy"]
        self.assertEqual(sorted(deploys), sorted(army["troops"].items()))
        # An army the menu accepts whose one-drop plan still takes MAX_ACTIONS + 1: the rules cut the last action.
        tables = self.env.tables
        cheapest = sorted((f for f in tables.troops if not f.super and f.housing), key=lambda f: (f.housing, f.name))
        crowded = {
            "troops": {f.name: 1 for f in cheapest[:24]},
            "heroes": FULL_ARMY["heroes"],
            "siege": "Wall Wrecker",
        }
        crowded |= {"spells": {"Lightning": 11}, "cc_troops": {"Balloon": 1}, "cc_spells": {"Freeze": 4}}
        Roster(tables).validate_army(crowded)
        actions = floor.random_actions(random.Random(0), crowded, [(10.0, 12.0)])
        self.assertEqual(len(actions), MAX_ACTIONS + 1)
        rules = Rules(tables, self.env.bases(episode_context(*self.rows[0]))[1])
        reading = rules.read(dumps({"loadout": "X", "actions": actions}), {"X": crowded})
        self.assertEqual(reading.violations, {"excess": 1})


class FloorTest(unittest.TestCase):
    def test_each_loadout_gets_its_gaps_and_its_mean_reward_by_plan_over_bases(self):
        folder = Path(tempfile.mkdtemp())
        menu, out = write_menu(folder), folder / "floor" / "dev.json"
        start = floor.start_grading

        def seeded(cocsim, menu, battle_seeds):
            env = start(cocsim, menu, battle_seeds)
            seeded = SeededSimulator()
            seeded.sha256 = env.simulator.sha256
            env.simulator, env.battle_seeds = seeded, [0, 1, 2]
            return env

        argv = ["floor", "--menu", str(menu), "--out", str(out), "--cocsim", str(stub_cocsim()), "--battle_seeds", "0"]
        with (
            mock.patch.object(sys, "argv", [*argv, "--draws", "1"]),
            mock.patch.object(floor, "start_grading", seeded),
            contextlib.redirect_stdout(io.StringIO()) as printed,
        ):
            floor.main()
        result = json.loads(out.read_text())
        self.assertEqual(result["cocsim"]["sha256"], floor.grading["env"].simulator.sha256)
        self.assertEqual((result["set"], result["bases"], result["battle_seeds"]), ("dev", 15, [0, 1, 2]))
        self.assertEqual(list(result["loadouts"]), list(LOADOUTS))
        self.assertNotIn("% legal, ", printed.getvalue())
        roster = Roster(floor.grading["env"].tables)
        for key, figures in result["loadouts"].items():
            self.assertEqual(figures["gaps"], roster.gaps(LOADOUTS[key]))
            for strategy in floor.STRATEGIES:
                self.assertAlmostEqual(figures[strategy]["mean"], SEEDED_REWARD)
                self.assertEqual((figures[strategy]["legal"], figures[strategy]["unplayed"]), (1.0, 0))
        row = next(line for line in printed.getvalue().splitlines() if line.startswith("S "))
        self.assertIn(f"{SEEDED_REWARD:.1f} [{SEEDED_REWARD:.1f}, {SEEDED_REWARD:.1f}]", row)
        self.assertIn(
            "no siege machine", next(line for line in printed.getvalue().splitlines() if line.startswith("A "))
        )

    def test_a_loadouts_mean_weighs_bases_equally_and_scores_an_unplayed_answer_0(self):
        jobs = [("A", "b1", 0, "random", 0, draw) for draw in range(3)] + [("A", "b2", 0, "random", 0, 0)]
        grades = [(120.0, 1.0, True), (210.0, 1.0, True), (0.0, 1.0, False), (300.0, 1.0, True)]
        figures = floor.summarize(jobs, grades)["A"]["random"]
        # b1's draws average 110 and b2's 300; a mean over answers would give 157.5, one without the unplayed 232.5.
        self.assertEqual((figures["mean"], figures["legal"], figures["unplayed"]), (205.0, 1.0, 1))
        # Below the table, a line for each loadout and plan kind with an illegal or an unplayed plan, and only those.
        clean = {**figures, "unplayed": 0}
        loadouts = {"A": {"gaps": [], "one_spot": clean, "random": figures}}
        loadouts["B"] = {"gaps": [], "one_spot": {**clean, "unplayed": 2}, "random": {**clean, "legal": 0.5}}
        loadouts["C"] = {"gaps": [], "one_spot": clean, "random": clean}
        result = {"menu": {"name": "m", "placeholder": False, "sha256": "0" * 64}, "set": "dev", "bases": 2}
        result |= {"draws": 2, "battle_seeds": [0], "loadouts": loadouts}
        self.assertEqual(
            floor.render(result).splitlines()[2 + len(loadouts) :],
            [
                "A random: 100.0% legal, 1 unplayed (scored 0)",
                "B one_spot: 100.0% legal, 2 unplayed (scored 0)",
                "B random: 50.0% legal, 0 unplayed (scored 0)",
            ],
        )

    def test_an_answer_cocsim_cannot_play_grades_0_as_in_the_eval(self):
        class Broken(SeededSimulator):
            def play(self, layout, plan, seed=0):
                raise SimulatorError("the battle broke")

        env = cocsim_environment()
        env.simulator = Broken()
        base, sym = set_rows(env.suite, "dev")[0]
        with mock.patch.dict(floor.grading, env=env), self.assertLogs(floor.score_answer.__module__, "WARNING"):
            self.assertEqual(floor.grade(("A", base, sym, "random", 0, 0)), (0.0, 1.0, False))


if __name__ == "__main__":
    unittest.main()
