import copy
import json
import re
import stat
import sys
import tempfile
import unittest
from pathlib import Path

from halo.environments.registry import build_environment

from .environment import PLAN_ERROR_KEY, READING_KEY
from .plan import Rules, dumps
from .prompt import messages, system_text
from .rows import episode_context, train_bases
from .scorer import SimulatorError, Verdict
from .scouting import observe, transformed
from .spots import N_SPOTS, spots
from .tables import read_layout
from .test_menu import TRAIN_BASE, menu_record, write_menu
from .test_plan import ANSWER, LOADOUTS

# A stand-in for the cocsim executable: the verdict comes from the plan's first deploy count, or it fails.
STUB = """#!{python}
import json, sys
args = dict(zip(sys.argv[1::2], sys.argv[2::2]))
plan = json.load(open(args["--plan"]))
count = plan["actions"][0]["count"]
if count == 13:
    sys.exit("cocsim: the battle broke")
print(json.dumps({{"layout": "x", "warnings": ["w"], "outcome": {{"stars": count % 4, "percent": 10 * count,
                  "ticks": 600, "town_hall_destroyed": False, "events": []}}}}))
"""
# A stand-in that logs each battle's layout and plan to battles.jsonl beside itself and scores it 0.
LOGGING_STUB = """#!{python}
import json, os, sys
args = dict(zip(sys.argv[1::2], sys.argv[2::2]))
battle = {{"layout": json.load(open(args["--layout"])), "plan": json.load(open(args["--plan"]))}}
with open(os.path.join(os.path.dirname(sys.argv[0]), "battles.jsonl"), "a") as log:
    log.write(json.dumps(battle) + "\\n")
print(json.dumps({{"layout": "x", "warnings": [], "outcome": {{"stars": 0, "percent": 0, "ticks": 600,
                  "town_hall_destroyed": False, "events": []}}}}))
"""
OUTCOME = ("outcome/stars", "outcome/percent", "outcome/reward", "outcome/solve_rate")
PLAY = ("outcome/legal_plan", "outcome/played_plan", "outcome/dropped_actions")


def stub_cocsim(script=STUB):
    path = Path(tempfile.mkdtemp()) / "cocsim"
    path.write_text(script.format(python=sys.executable))
    path.chmod(path.stat().st_mode | stat.S_IXUSR)
    return path


def cocsim_environment(cocsim=None, **changes):
    """The environment on ``cocsim`` (default: a new stub_cocsim) and the test menu (test_menu.write_menu, ``changes``
    to its record), playing battle seed 0."""
    with tempfile.TemporaryDirectory() as folder:
        config = {
            "cocsim": str(cocsim or stub_cocsim()),
            "menu": str(write_menu(folder, **changes)),
            "battle_seeds": [0],
        }
        return build_environment("cocsim", config)


def first_count(count):
    """ANSWER's text with ``count`` dragons in its first deploy, which the stub scores, and one in its second."""
    answer = copy.deepcopy(ANSWER)
    answer["actions"][0]["count"] = count
    answer["actions"][1]["count"] = 1
    return dumps(answer)


def as_json(value):
    """``value`` as cocsim reads it back from JSON."""
    return json.loads(json.dumps(value))


class SeededSimulator:
    """A cocsim that plays every seed: three stars on seed 2, one on the others, 50% plus 10 per seed."""

    def __init__(self):
        self.played = []

    def reject_seeds(self, seeds):
        pass

    def play(self, layout, plan, seed=0):
        self.played.append(seed)
        return Verdict(3 if seed == 2 else 1, 50 + 10 * seed, 600, (f"w{seed}",))


class RecordingSimulator(SeededSimulator):
    """Records the layout each battle is played on and the plan it plays."""

    def __init__(self):
        super().__init__()
        self.layouts, self.plans = [], []

    def play(self, layout, plan, seed=0):
        self.layouts.append(layout)
        self.plans.append(plan)
        return super().play(layout, plan, seed)


class EnvironmentTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.env = cocsim_environment()
        b = cls.env.suite["sets"]["heldout"]["bases"][0]
        cls.context = episode_context(f"{b['source']}/{b['slug']}.json", 3)

    def play(self, action, finish_reason="stop", env=None):
        env = env or self.env
        ids, steps = env.reset([env.task(self.context)], [self.context])
        try:
            step = env.step(ids, [action], [{"finish_reason": finish_reason}])[0]
            return step, env.rollout_metrics(step.trajectory)
        finally:
            env.cleanup(ids)

    def test_the_environment_reads_its_menu(self):
        self.assertEqual(self.env.menu.loadouts, LOADOUTS)
        self.assertEqual(self.env.menu.example["answer"], ANSWER)
        with self.assertRaisesRegex(ValueError, "no example"):
            cocsim_environment(example=None)

    def test_a_legal_plan_grades_coceval_reward_over_its_maximum(self):
        step, metrics = self.play(first_count(6))
        self.assertTrue(step.done and not step.truncated)
        self.assertAlmostEqual(step.trajectory.total_reward, (100 * 2 + 60) / 400)
        self.assertEqual(tuple(metrics[k] for k in OUTCOME + PLAY), (2, 60, 260, 0, 1, 1, 0))
        reading = {"loadout": "A", "violations": {}, "written": 5, "dropped": 0}
        self.assertEqual(step.trajectory.info[READING_KEY], reading)
        self.assertNotIn(PLAN_ERROR_KEY, step.trajectory.info)

    def test_an_unsorted_answer_with_an_unknown_key_plays_in_full_and_is_not_legal(self):
        answer = json.loads(first_count(6))
        answer["actions"].reverse()
        answer["army"] = LOADOUTS["A"]
        step, metrics = self.play(dumps(answer))
        self.assertEqual(step.trajectory.info[READING_KEY]["violations"], {"unknown_key": 1, "unsorted": 1})
        self.assertEqual(step.trajectory.info[PLAN_ERROR_KEY], "unknown_key x1, unsorted x1")
        self.assertEqual(tuple(metrics[k] for k in PLAY), (0, 1, 0))
        self.assertEqual((metrics["outcome/reward"], metrics["outcome/strict_reward"]), (260, 0))
        self.assertAlmostEqual(step.trajectory.total_reward, (100 * 2 + 60) / 400)

    def test_a_penalty_takes_reward_points_off_per_violation_down_to_0_and_is_off_by_default(self):
        self.assertEqual(self.env.violation_penalty, 0.0)
        with tempfile.TemporaryDirectory() as folder:
            config = {"cocsim": str(stub_cocsim()), "menu": str(write_menu(folder)), "battle_seeds": [0]}
            env = build_environment("cocsim", {**config, "violation_penalty": 10.0})
            harsh = build_environment("cocsim", {**config, "violation_penalty": 100.0})
            for refused in (-1.0, float("inf"), float("nan")):
                with self.assertRaisesRegex(ValueError, f"violation_penalty {refused} must be 0 or more"):
                    build_environment("cocsim", {**config, "violation_penalty": refused})
        clamped = copy.deepcopy(ANSWER)
        clamped["actions"][0]["spot"] = N_SPOTS
        clamped["actions"][1]["count"] = 99
        clamped["note"] = "x"
        step, metrics = self.play(dumps(clamped), env=env)
        self.assertAlmostEqual(step.trajectory.total_reward, (100 * 1 + 170 - 3 * 10) / 400)
        self.assertEqual((metrics["outcome/reward"], metrics["outcome/strict_reward"]), (270, 0))
        self.assertEqual(self.play(dumps(clamped), env=harsh)[0].trajectory.total_reward, 0.0)
        self.assertEqual(self.play("no plan", env=env)[0].trajectory.total_reward, 0.0)
        step, metrics = self.play(first_count(6), env=env)
        self.assertAlmostEqual(step.trajectory.total_reward, (100 * 2 + 60) / 400)
        self.assertEqual(metrics["outcome/strict_reward"], 260)

    def test_a_clamped_answer_plays_what_it_can_and_records_its_violations(self):
        answer = copy.deepcopy(ANSWER)
        answer["actions"][0]["spot"] = N_SPOTS
        answer["actions"][1]["count"] = 99
        answer["note"] = "x"
        step, metrics = self.play(dumps(answer))
        info = step.trajectory.info
        violations = {"spot": 1, "count": 1, "unknown_key": 1}
        self.assertEqual(info[READING_KEY], {"loadout": "A", "violations": violations, "written": 5, "dropped": 1})
        self.assertEqual(info[PLAN_ERROR_KEY], "count x1, spot x1, unknown_key x1")
        # The first deploy is dropped and the stub scores the second, cut to loadout A's 17 dragons.
        self.assertAlmostEqual(step.trajectory.total_reward, (100 * 1 + 170) / 400)
        self.assertEqual(tuple(metrics[k] for k in OUTCOME + PLAY), (1, 170, 270, 0, 0, 1, 1))

    def test_an_answer_that_plays_nothing_grades_zero_and_says_why(self):
        env = cocsim_environment()
        env.simulator = RecordingSimulator()
        unnamed = {k: v for k, v in ANSWER.items() if k != "loadout"}
        for text, loadout, kind, written in [
            ("Dragons from the west.", None, "unparseable", 0),
            ("```json\n" + dumps(ANSWER) + "\n```", None, "unparseable", 0),
            (dumps({**ANSWER, "loadout": "Z"}), None, "loadout", 5),
            (dumps(unnamed), None, "loadout", 5),
            (dumps({"loadout": "A", "actions": [{"type": "jump", "tick": 0}]}), "A", "empty", 1),
        ]:
            with self.subTest(text=text[:40]):
                step, metrics = self.play(text, env=env)
                info = step.trajectory.info
                self.assertTrue(step.done and not step.truncated)
                self.assertEqual(step.trajectory.total_reward, 0.0)
                self.assertEqual((info[READING_KEY]["loadout"], info[READING_KEY]["dropped"]), (loadout, written))
                self.assertEqual(info[READING_KEY]["violations"][kind], 1)
                self.assertIn(f"{kind} x1", info[PLAN_ERROR_KEY])
                self.assertEqual(tuple(metrics[k] for k in OUTCOME + PLAY), (0, 0, 0, 0, 0, 0, written))
        self.assertEqual(env.simulator.plans, [])

    def test_every_battle_seed_is_played_and_averaged(self):
        env = cocsim_environment()
        env.simulator, env.battle_seeds = SeededSimulator(), [0, 1, 2]
        step, metrics = self.play(first_count(6), env=env)
        self.assertEqual(env.simulator.played, [0, 1, 2])
        self.assertAlmostEqual(metrics["outcome/stars"], 5 / 3)
        self.assertAlmostEqual(metrics["outcome/percent"], 60)
        self.assertAlmostEqual(metrics["outcome/reward"], (150 + 160 + 370) / 3)
        self.assertAlmostEqual(metrics["outcome/solve_rate"], 1 / 3)
        self.assertAlmostEqual(step.trajectory.total_reward, (150 + 160 + 370) / 3 / 400)

    def test_cocsim_plays_the_full_base_turned_as_the_scouted_one(self):
        env = cocsim_environment()
        env.simulator = RecordingSimulator()
        context = episode_context(self.context["base"], 5)
        ids, steps = env.reset([env.task(context)], [context])
        env.step(ids, [first_count(6)], [{"finish_reason": "stop"}])
        env.cleanup(ids)
        stored = read_layout(env.suite, context["base"])
        self.assertEqual(env.simulator.layouts, [transformed(env.tables, stored, 5)])
        self.assertNotEqual(transformed(env.tables, stored, 5), stored)
        self.assertGreater(len(stored["buildings"]), len(observe(env.tables, stored)["buildings"]))

    def test_cocsim_plays_the_army_of_the_loadout_the_answer_names(self):
        env = cocsim_environment()
        env.simulator = RecordingSimulator()
        for key in ("S", "C", "A"):
            self.play(dumps({**ANSWER, "loadout": key}), env=env)
        self.assertEqual([plan["army"] for plan in env.simulator.plans], [LOADOUTS[k] for k in ("S", "C", "A")])

    def test_cocsim_plays_each_drop_at_its_spots_point(self):
        env = cocsim_environment()
        env.simulator = RecordingSimulator()
        points = spots(env.tables, env.bases(self.context)[1])
        stored = spots(env.tables, env.bases(dict(self.context, sym=0))[1])
        # Spots whose point differs from the unturned base's, so a drop compiled on the wrong base shows.
        moved = [k for k in range(N_SPOTS) if points[k] != stored[k]]
        answer = copy.deepcopy(ANSWER)
        drops = [a for a in answer["actions"] if "spot" in a]
        self.assertGreaterEqual(len(moved), len(drops))
        for action, spot in zip(drops, moved[:: len(moved) // len(drops)], strict=False):
            action["spot"] = spot
        self.play(dumps(answer), env=env)
        (played,) = env.simulator.plans
        self.assertEqual(played["army"], LOADOUTS["A"])
        self.assertEqual(len(played["actions"]), len(answer["actions"]))
        for action, sent in zip(answer["actions"], played["actions"], strict=True):
            if "spot" in action:
                rest = {k: v for k, v in action.items() if k != "spot"}
                self.assertEqual({k: v for k, v in sent.items() if k not in ("x", "y")}, rest)
                self.assertEqual((sent["x"], sent["y"]), points[action["spot"]])
            else:
                self.assertEqual(sent, action)

    def test_the_command_refuses_battle_seeds_it_cannot_play(self):
        with tempfile.TemporaryDirectory() as folder:
            menu = str(write_menu(folder))
            with self.assertRaisesRegex(ValueError, "plays battle seed 0 only"):
                build_environment("cocsim", {"cocsim": str(stub_cocsim()), "menu": menu})
            with self.assertRaisesRegex(ValueError, "battle_seeds is empty"):
                build_environment("cocsim", {"cocsim": str(stub_cocsim()), "menu": menu, "battle_seeds": []})

    def test_episodes_ask_at_the_shared_effort_level(self):
        self.assertEqual(self.env.reasoning_effort, "low")

    def test_a_cut_or_empty_turn_is_never_graded(self):
        for action, reason in [(first_count(6)[:80], "length"), ("  ", "stop")]:
            step, metrics = self.play(action, reason)
            self.assertTrue(step.done and step.truncated)
            self.assertEqual(step.trajectory.total_reward, 0.0)
            self.assertNotIn(READING_KEY, step.trajectory.info)
            self.assertEqual(tuple(metrics[k] for k in PLAY), (0, 0, 0))

    def test_a_simulator_failure_leaves_the_baseline(self):
        step, _ = self.play(first_count(13))
        self.assertTrue(step.trajectory.episode_invalid)
        self.assertIn("the battle broke", step.trajectory.info["episode_invalid_reason"])

    def test_the_simulator_check_plays_the_menus_example_on_its_own_base(self):
        base = sorted(train_bases(self.env.suite) - {TRAIN_BASE})[0]
        cocsim = stub_cocsim(LOGGING_STUB)
        env = cocsim_environment(cocsim, example={**menu_record()["example"], "base": base, "sym": 6})
        (battle,) = [json.loads(line) for line in (cocsim.parent / "battles.jsonl").read_text().splitlines()]
        full, scouted = env.bases(episode_context(base, 6))
        rules = Rules(env.tables, scouted)
        self.assertEqual(battle["layout"], as_json(full))
        self.assertNotEqual(battle["layout"], as_json(env.bases(episode_context(base, 0))[0]))
        self.assertEqual(battle["plan"], as_json(rules.compiled(rules.require_legal(ANSWER, LOADOUTS).plan)))

    def test_a_build_that_cannot_play_the_example_plan_is_refused_at_once(self):
        broken = stub_cocsim("#!{python}\nimport sys\nsys.exit('config: the export does not parse')\n")
        refusal = f"cannot play the prompt's example plan on {re.escape(TRAIN_BASE)}: .*the export does not parse"
        with self.assertRaisesRegex(SimulatorError, refusal):
            cocsim_environment(broken)

    def test_a_row_must_ask_for_its_own_base(self):
        other = dict(self.context, sym=4)
        with self.assertRaisesRegex(ValueError, "not the scouted base"):
            self.env.reset([self.env.task(other)], [self.context])

    def test_an_episode_renders_the_conversation_sft_rows_hold(self):
        ids, steps = self.env.reset([self.env.task(self.context)], [self.context])
        self.env.cleanup(ids)
        scouted = self.env.bases(self.context)[1]
        self.assertEqual(steps[0].observation, messages(self.env.tables, self.env.menu, scouted))
        self.assertEqual(steps[0].observation[0]["content"], system_text(self.env.tables, self.env.menu))

    def test_a_legal_plan_cocsim_could_not_play_has_no_outcome(self):
        step, metrics = self.play(first_count(13))
        self.assertTrue(step.trajectory.episode_invalid)
        self.assertEqual(tuple(metrics[k] for k in PLAY), (1, 0, 0))
        self.assertFalse({"outcome/stars", "outcome/reward", "outcome/solve_rate"} & metrics.keys())


if __name__ == "__main__":
    unittest.main()
