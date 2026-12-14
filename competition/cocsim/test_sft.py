import hashlib
import json
import statistics
import sys
import tempfile
import unittest
from collections import Counter
from pathlib import Path

from .environment import CocsimEnvironment
from .menu import MENU_FORMAT, canonical_army, find_loadout, menu_digest, read_menu, reject_placeholder
from .plan import BATTLE_TICKS, DROPS, PlanError, Rules, dumps, parse
from .prompt import REASONING_EFFORT, messages
from .rows import episode_context, scouted_training_base, train_bases
from .scorer import LIBRARY
from .scouting import CELL, MATRICES, SIDE, DeployZone, cell_point, grid_point, observe, point_cell, transformed
from .sft import (
    PLACEHOLDER_NAME,
    answer_plan,
    build,
    pick_example,
    placeholder_menu,
    rows_report,
    turned,
    turned_point,
    variety,
    verify_rows,
)
from .spots import N_SPOTS, spot_permutation
from .tables import HERE, Tables, read_layout, read_suite
from .test_menu import TRAIN_BASE, menu_record, write_menu
from .test_plan import ANSWER, ARMY, LOADOUTS

TABLES = Tables()
SUITE = read_suite(TABLES)
# The test menu's example plays on TRAIN_BASE, which build leaves out; the rows come from this base.
BASE = sorted(train_bases(SUITE) - {TRAIN_BASE})[0]
TEACHER = HERE / "teacher" / "teacher-spots.jsonl"
OFF_MENU = {**ARMY, "troops": {"Dragon": 16, "Balloon": 2}}
SIEGE = {"type": "deploy_siege", "tick": 950, "spot": 20}


# The digest the test menu's teacher records carry.
DIGEST = menu_digest(menu_record())


def teacher_record(actions, army=ARMY, base=BASE):
    """A record of the earlier army search playing ``actions`` with ``army`` on ``base`` in its stored orientation."""
    return {"base": base, "sym": 0, "plan": {"army": army, "actions": actions}}


def menu_teacher_record(actions, loadout="A", digest=DIGEST, base=BASE):
    """A menu teacher's record playing ``actions`` with ``loadout`` on ``base``, searched on the menu of ``digest``."""
    return {"base": base, "sym": 0, "loadout": loadout, "actions": actions, "menu": "test", "menu_sha256": digest}


class AnswerPlanTest(unittest.TestCase):
    def test_folds_deploys_writes_defaults_and_orders_by_time(self):
        plan = {
            "deploys": [{"tick": 60, "troop": "Dragon", "spot": 3, "level": None}],
            "army": {"troops": {"Dragon": 2}, "spells": {}, "heroes": [{"name": "Barbarian King"}], "siege": None},
            "actions": [
                {"type": "ability", "hero": "Barbarian King", "when": {"hp_below_pct": 50}},
                {"type": "cast", "tick": 0, "spell": "Rage", "x": 1, "y": 1},
                {"type": "deploy_hero", "tick": 60, "hero": "Barbarian King", "spot": 5},
                {"type": "deploy", "tick": -5, "troop": "Dragon", "count": 1, "spot": 7},
            ],
        }
        out = answer_plan(plan)
        self.assertEqual(out["army"], {"troops": {"Dragon": 2}, "heroes": [{"name": "Barbarian King"}]})
        self.assertEqual(
            [(a["type"], a.get("tick")) for a in out["actions"]],
            [("cast", 0), ("deploy", 0), ("deploy", 60), ("deploy_hero", 60), ("ability", None)],
        )
        self.assertNotIn("source", out["actions"][0])
        self.assertEqual((out["actions"][0]["x"], out["actions"][0]["y"]), (1.25, 1.25))
        self.assertEqual(point_cell(1), point_cell(1.25))
        self.assertEqual(out["actions"][1], {"type": "deploy", "tick": 0, "troop": "Dragon", "count": 1, "spot": 7})
        self.assertEqual(out["actions"][2], {"type": "deploy", "tick": 60, "troop": "Dragon", "spot": 3, "count": 1})
        self.assertEqual(out["actions"][3], {"type": "deploy_hero", "tick": 60, "hero": "Barbarian King", "spot": 5})

    def test_army_from_the_record(self):
        out = answer_plan({"deploys": [{"tick": 0, "troop": "Dragon", "count": 3, "spot": 0}]}, [["Dragon", 3]])
        self.assertEqual(out["army"], {"troops": {"Dragon": 3}})
        late = answer_plan(
            {
                "army": {"troops": {"Dragon": 3}, "heroes": [{"name": "Barbarian King"}]},
                "actions": [
                    {"type": "deploy_hero", "tick": 5000, "hero": "Barbarian King", "spot": 0},
                    {"type": "ability", "hero": "Barbarian King", "tick": BATTLE_TICKS},
                ],
            }
        )
        self.assertEqual([a["type"] for a in late["actions"]], ["deploy_hero"])
        plan = {"army": ARMY, "actions": [*ANSWER["actions"][:-1], dict(ANSWER["actions"][-1], tick=BATTLE_TICKS)]}
        self.assertEqual(answer_plan(plan), {"army": ARMY, "actions": ANSWER["actions"][:-1]})
        plan["actions"][-1]["tick"] = BATTLE_TICKS - 1
        self.assertEqual(answer_plan(plan)["actions"][-1]["tick"], BATTLE_TICKS - 1)
        self.assertRaisesRegex(PlanError, "carries no army", answer_plan, {"deploys": []})
        self.assertRaisesRegex(
            PlanError,
            "an action names a level",
            answer_plan,
            {"deploys": [{"tick": 0, "troop": "Dragon", "level": 3, "spot": 0}]},
            {"Dragon": 1},
        )
        # A level belongs to the loadout: its army keeps one.
        levelled = {"troops": {"Dragon": 3}, "heroes": [{"name": "Barbarian King", "level": 90}]}
        self.assertEqual(answer_plan({"army": levelled, "actions": []})["army"], levelled)

    def test_a_drop_names_a_spot_not_a_point(self):
        army = {"troops": {"Dragon": 1}, "heroes": [{"name": "Barbarian King"}]}
        fields = {"deploy": {"troop": "Dragon", "count": 1}, "deploy_hero": {"hero": "Barbarian King"}}
        for kind in sorted(DROPS):
            drop = {"type": kind, "tick": 0, **fields.get(kind, {})}
            for where in ({"x": -2.25, "y": 20.25}, {"spot": 3, "x": -2.25, "y": 20.25}, {}):
                with self.assertRaisesRegex(PlanError, f"a {kind} names a point, not a deploy spot"):
                    answer_plan({"army": army, "actions": [drop | where]})
            self.assertEqual(
                answer_plan({"army": army, "actions": [drop | {"spot": 3}]})["actions"], [drop | {"spot": 3}]
            )
        with self.assertRaisesRegex(PlanError, "a deploy names a point"):
            answer_plan({"deploys": [{"tick": 0, "troop": "Dragon", "x": -2.25, "y": 20.25}]}, {"Dragon": 1})


class TurnedTest(unittest.TestCase):
    def test_a_legal_answer_stays_legal_on_the_turned_base(self):
        layout = read_layout(SUITE, TRAIN_BASE)
        corner = {"type": "cast", "tick": 901, "spell": "Rage", "x": cell_point(0), "y": cell_point(SIDE - 1)}
        answer = {**ANSWER, "actions": [*ANSWER["actions"], corner]}
        for sym in range(8):
            Rules(TABLES, observe(TABLES, transformed(TABLES, layout, sym))).require_legal(
                turned(answer, sym), LOADOUTS
            )

    def test_a_drop_is_legal_on_the_turned_base_where_it_was_legal_on_the_base(self):
        layout = read_layout(SUITE, TRAIN_BASE)
        zone = DeployZone(TABLES, observe(TABLES, layout))
        points = [cell_point(c) + offset for c in range(SIDE) for offset in (-CELL / 2, 0)]
        for sym in range(1, 8):
            turned_zone = DeployZone(TABLES, observe(TABLES, transformed(TABLES, layout, sym)))
            moved = [
                (x, y)
                for x in points
                for y in points
                if zone.is_legal(x, y) != turned_zone.is_legal(*turned_point(sym, x, y))
            ]
            self.assertEqual(moved, [], f"sym {sym}")
        self.assertEqual(turned_point(2, -3, 20), (46.75, 23.75))

    def test_every_placed_action_moves_with_the_base(self):
        spot_of = {"deploy": 3, "deploy_hero": 17, "deploy_siege": 30, "deploy_cc": 44, "deploy_recalled": 61}
        self.assertEqual(spot_of.keys(), DROPS)
        plan = {"army": {}, "actions": [{"type": kind, "spot": k} for kind, k in spot_of.items()]}
        plan["actions"] += [
            {"type": "cast", "x": 12.3, "y": 22.1},
            {"type": "open_siege", "tick": 5},
            {"type": "ability", "hero": "Barbarian King", "tick": 9},
        ]
        for sym in range(len(MATRICES)):
            out = turned(plan, sym)
            permutation = spot_permutation(sym)
            want = [{"type": kind, "spot": permutation[k]} for kind, k in spot_of.items()]
            self.assertEqual(out["actions"][: len(spot_of)], want, sym)
            self.assertEqual(out["actions"][-2:], plan["actions"][-2:])
        # Symmetry 1 is a quarter turn (x' = 44 - y, y' = x), symmetry 4 a mirror (x' = 44 - x, y' = y).
        for sym, (x, y) in {1: (21.9, 12.3), 4: (31.7, 22.1)}.items():
            cast = turned(plan, sym)["actions"][len(spot_of)]
            self.assertAlmostEqual(cast["x"], x, msg=sym)
            self.assertAlmostEqual(cast["y"], y, msg=sym)

    def test_a_turned_answer_drops_where_the_turned_base_puts_its_points(self):
        troop = min((f for f in TABLES.troops if f.housing > 0 and not f.super), key=lambda f: f.housing)
        rules = [Rules(TABLES, scouted_training_base(TABLES, SUITE, TRAIN_BASE, sym)) for sym in range(len(MATRICES))]
        for ids in (range(N_SPOTS // 2), range(N_SPOTS // 2, N_SPOTS)):
            deploys = [{"type": "deploy", "tick": 0, "troop": troop.name, "count": 1, "spot": k} for k in ids]
            answer, loadouts = {"loadout": "L", "actions": deploys}, {"L": {"troops": {troop.name: len(ids)}}}
            stored = [
                (a["x"], a["y"]) for a in rules[0].compiled(rules[0].require_legal(answer, loadouts).plan)["actions"]
            ]
            for sym, turned_rules in enumerate(rules):
                played = turned_rules.compiled(turned_rules.require_legal(turned(answer, sym), loadouts).plan)
                self.assertEqual([(a["x"], a["y"]) for a in played["actions"]], [grid_point(sym, *p) for p in stored])

    def test_a_half_turn_twice_keeps_every_point_in_its_cell(self):
        # A cast on a cell's lower edge, which a plain reflection would move into the next cell.
        edge = {"type": "cast", "tick": 901, "spell": "Rage", "x": 12.0, "y": 22.5}
        answer = {**ANSWER, "actions": [*ANSWER["actions"], edge]}
        self.assertEqual(turned(answer, 0), answer)
        back = turned(turned(answer, 2), 2)
        for a, b in zip(answer["actions"], back["actions"], strict=True):
            self.assertEqual(
                {k: v for k, v in a.items() if k not in "xy"}, {k: v for k, v in b.items() if k not in "xy"}
            )
            if "x" in a:
                self.assertEqual((point_cell(a["x"]), point_cell(a["y"])), (point_cell(b["x"]), point_cell(b["y"])))


class TeacherTest(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.folder = Path(folder.name)
        self.menu = write_menu(self.folder)

    def write(self, records):
        teacher = self.folder / "teacher.jsonl"
        teacher.write_text("".join(json.dumps(r) + "\n" for r in records))
        return teacher, self.folder / "rows.jsonl"


class BuildTest(TeacherTest):
    def test_rows_are_held_to_their_report_its_menu_file_and_the_recipes_length(self):
        rows, recipe = self.folder / "rows.jsonl", self.folder / "recipe.yaml"
        rows.write_text('{"messages": []}\n')
        recipe.write_text("max_length: 11264\n")
        with self.assertRaisesRegex(FileNotFoundError, r"rows\.report\.json is missing"):
            verify_rows(rows, self.menu, recipe)
        sha = {
            "rows": hashlib.sha256(rows.read_bytes()).hexdigest(),
            "menu": hashlib.sha256(self.menu.read_bytes()).hexdigest(),
        }
        built = {"menu": {"name": "test", "sha256": sha["menu"]}, "sha256": sha["rows"]}
        rows_report(rows).write_text(json.dumps(built))
        with self.assertRaisesRegex(ValueError, "holds no token lengths"):
            verify_rows(rows, self.menu, recipe)
        rows_report(rows).write_text(json.dumps(built | {"tokens": [9000, 11264]}))
        verify_rows(rows, self.menu, recipe)
        rows_report(rows).write_text(json.dumps(built | {"tokens": [9000, 11265]}))
        with self.assertRaisesRegex(ValueError, "a row of 11265 tokens, past the recipe's max_length of 11264"):
            verify_rows(rows, self.menu, recipe)
        rows_report(rows).write_text(json.dumps(built | {"tokens": [1, 2], "sha256": "0" * 64}))
        with self.assertRaisesRegex(ValueError, "are not the rows .* describes"):
            verify_rows(rows, self.menu, recipe)
        # Rows built on a copy of the menu that differs only in its example were prompted with another example.
        other = self.folder / "other-example.json"
        other.write_text(json.dumps(json.loads(self.menu.read_text()) | {"example": {"base": "another"}}))
        menu = {"name": "old", "sha256": hashlib.sha256(other.read_bytes()).hexdigest()}
        rows_report(rows).write_text(json.dumps(built | {"tokens": [1, 2], "menu": menu}))
        with self.assertRaisesRegex(ValueError, "were built on the menu old, not on the file"):
            verify_rows(rows, self.menu, recipe)

    def test_rows_label_each_menu_answer_under_every_symmetry(self):
        actions = ANSWER["actions"]
        first, rest = actions[0], actions[1:]
        on_siege = {"loadout": "S", "actions": [*actions, SIEGE]}
        pointed = {k: v for k, v in first.items() if k != "spot"} | {"x": -2.25, "y": 20.25}
        # Out of range or not an integer, a spot is refused on the stored base before a turn would look it up, which
        # would crash on N_SPOTS or 2.0 and read -1 or True as another spot.
        bad = [teacher_record([dict(first, spot=spot), *rest]) for spot in (N_SPOTS, 2.0, -1, True)]
        records = [
            teacher_record(actions),
            teacher_record(on_siege["actions"], LOADOUTS["S"]),
            teacher_record(actions, OFF_MENU),
            teacher_record(actions, base=TRAIN_BASE),
            teacher_record([dict(first, count=99), *rest]),
            teacher_record([pointed, *rest]),
            *bad,
        ]
        teacher, out = self.write(records)
        report = build(teacher, out, self.menu, symmetries=list(range(8)))
        menu = read_menu(self.menu, TABLES, SUITE)
        self.assertEqual(
            report,
            {
                "rows": 16,
                "bases": 1,
                "skipped": {
                    "army not on the menu": 1,
                    "the base of the prompt's example": 1,
                    "the answer does not play as written: {'count': N}": 1,
                    "a deploy names a point, not a deploy spot": 1,
                    "the answer does not play as written: {'spot': N}": 4,
                },
                "menu": menu.pin(),
                "export_sha256": TABLES.sha256,
                "suite_checksum": SUITE["checksum"],
            },
        )
        rows = [json.loads(line) for line in out.read_text().splitlines()]
        turns = [(answer, sym) for answer in (ANSWER, on_siege) for sym in range(8)]
        for row, (answer, sym) in zip(rows, turns, strict=True):
            self.assertEqual(row["reasoning_effort"], REASONING_EFFORT)
            system, user, label = row["messages"]
            scouted = scouted_training_base(TABLES, SUITE, BASE, sym)
            self.assertEqual([system, user], messages(TABLES, menu, scouted))
            self.assertEqual(label["role"], "assistant")
            self.assertEqual(parse(label["content"]), turned(answer, sym))
            reading = Rules(TABLES, scouted).require_legal(turned(answer, sym), LOADOUTS)
            self.assertEqual(label["reasoning_content"], Rules.tally(reading))
        self.assertEqual(
            rows[0]["messages"][-1]["reasoning_content"].splitlines(),
            [
                "loadout: A",
                "deploys:",
                "- Dragon: 4+13 = 17 of 17",
                "- Balloon: none = 0 of 2",
                "casts:",
                "- Rage: 1 of 5",
                "heroes deployed: Barbarian King = 1 of 1",
                "abilities used: Barbarian King",
                "siege machine: none",
                "clan castle: none",
            ],
        )
        siege_tally = rows[8]["messages"][-1]["reasoning_content"].splitlines()
        self.assertEqual(
            [siege_tally[0], *siege_tally[-2:]],
            ["loadout: S", "siege machine: deployed", "clan castle: in the siege machine"],
        )

    def test_only_a_plan_on_the_stored_orientation_is_turned(self):
        teacher, out = self.write([{**teacher_record(ANSWER["actions"]), "sym": 3}])
        with self.assertRaisesRegex(ValueError, r"line 1: only a plan on the stored orientation \(sym 0\) is turned"):
            build(teacher, out, self.menu, symmetries=[0, 3])

    def test_a_teacher_with_no_row_on_the_menu_writes_nothing(self):
        teacher, out = self.write([teacher_record(ANSWER["actions"], OFF_MENU)])
        with self.assertRaises(ValueError) as caught:
            build(teacher, out, self.menu)
        self.assertIn("gave no row on menu test; skipped: {'army not on the menu': 1}", str(caught.exception))
        self.assertFalse(out.exists())

    def test_eval_bases_and_bases_off_the_training_list_are_refused(self):
        b = SUITE["sets"]["heldout"]["bases"][0]
        held_out = f"{b['source']}/{b['slug']}.json"
        records = [
            teacher_record(ANSWER["actions"], base=held_out),
            menu_teacher_record(ANSWER["actions"], base=held_out),
            teacher_record(ANSWER["actions"], base="nowhere/base.json"),
        ]
        teacher, out = self.write(records)
        with self.assertRaises(ValueError) as caught:
            build(teacher, out, self.menu)
        self.assertIn("skipped: {'an eval base': 2, 'not a training base': 1}", str(caught.exception))
        with self.assertRaisesRegex(ValueError, "holds no answer on a loadout of the menu"):
            pick_example(teacher, LOADOUTS, DIGEST, TABLES, SUITE)

    def test_a_menu_teachers_records_label_as_an_army_searchs_and_another_menus_are_refused(self):
        on_siege = [*ANSWER["actions"], SIEGE]
        records = [
            menu_teacher_record(ANSWER["actions"]),
            menu_teacher_record(on_siege, "S"),
            menu_teacher_record(ANSWER["actions"], digest=menu_digest(menu_record(name="old"))),
            {**menu_teacher_record(ANSWER["actions"]), "menu_sha256": None},
            menu_teacher_record(ANSWER["actions"], "Z"),
            menu_teacher_record([dict(ANSWER["actions"][0], count=99), *ANSWER["actions"][1:]]),
        ]
        # Into a folder no step has made yet, as a pass's first rows are.
        teacher, out = self.write(records)[0], self.folder / "warm-start" / "rows.jsonl"
        report = build(teacher, out, self.menu, symmetries=[0, 5])
        self.assertEqual(
            (report["rows"], report["skipped"]),
            (
                4,
                {
                    "searched on another menu": 2,
                    "loadout not on the menu": 1,
                    "the answer does not play as written: {'count': N}": 1,
                },
            ),
        )
        searched = out.read_text()
        teacher, out = self.write([teacher_record(ANSWER["actions"]), teacher_record(on_siege, LOADOUTS["S"])])
        build(teacher, out, self.menu, symmetries=[0, 5])
        self.assertEqual(searched, out.read_text())


class ExampleTest(TeacherTest):
    def test_variety_counts_action_types_spots_heroes_and_casts(self):
        self.assertEqual(variety(ANSWER), (4, 3, 1, 1))
        recast = {**ANSWER, "actions": [*ANSWER["actions"], dict(ANSWER["actions"][-1], tick=901), SIEGE]}
        self.assertEqual(variety(recast), (5, 4, 1, 2))

    def test_the_example_is_the_most_varied_answer_that_plays_as_written_the_first_among_equals(self):
        actions = ANSWER["actions"]
        recast = [*actions, dict(actions[-1], tick=901)]
        respotted = [dict(a, spot=a["spot"] + 20) if "spot" in a else a for a in actions]
        self.assertEqual(variety({"actions": respotted}), variety(ANSWER))
        records = [
            teacher_record(recast, OFF_MENU),
            teacher_record([a for a in actions if a["type"] != "ability"]),
            teacher_record([dict(recast[0], count=99), *recast[1:]]),
            teacher_record(actions),
            teacher_record(respotted),
        ]
        teacher, _ = self.write(records)
        source = {"teacher": "teacher.jsonl", "sha256": hashlib.sha256(teacher.read_bytes()).hexdigest(), "line": 4}
        self.assertEqual(
            pick_example(teacher, LOADOUTS, DIGEST, TABLES, SUITE),
            {"base": BASE, "sym": 0, "answer": ANSWER, "source": source},
        )
        teacher, _ = self.write([*records, teacher_record(recast)])
        example = pick_example(teacher, LOADOUTS, DIGEST, TABLES, SUITE)
        self.assertEqual((example["answer"], example["source"]["line"]), ({"loadout": "A", "actions": recast}, 6))

    def test_a_teacher_with_no_answer_on_the_menu_gives_no_example(self):
        teacher, _ = self.write([teacher_record(ANSWER["actions"], OFF_MENU)])
        with self.assertRaisesRegex(ValueError, "holds no answer on a loadout of the menu that plays as written"):
            pick_example(teacher, LOADOUTS, DIGEST, TABLES, SUITE)


class PlaceholderTest(unittest.TestCase):
    """The placeholder menu built from the committed teacher file."""

    @classmethod
    def setUpClass(cls):
        cls.records = [json.loads(line) for line in TEACHER.read_text().splitlines()]
        cls.menu = placeholder_menu(TEACHER, TABLES, SUITE)

    def test_one_loadout_per_troop_list_the_army_most_records_with_it_carry(self):
        def troops(army):
            return json.dumps(army["troops"], sort_keys=True)

        entries = self.menu["loadouts"]
        armies = [canonical_army(record["plan"]["army"]) for record in self.records]
        self.assertEqual(len(entries), len({troops(army) for army in armies}))
        self.assertEqual({troops(entry["army"]) for entry in entries}, {troops(army) for army in armies})
        self.assertEqual([entry["id"] for entry in entries], [f"T{i}" for i in range(1, len(entries) + 1)])
        for entry in entries:
            carried = Counter(json.dumps(a, sort_keys=True) for a in armies if troops(a) == troops(entry["army"]))
            self.assertIn(entry["army"], armies)
            self.assertEqual(carried[json.dumps(entry["army"], sort_keys=True)], max(carried.values()))

    def test_a_placeholder_menu_reads_and_is_refused_by_scored_runs(self):
        self.assertEqual(
            {k: v for k, v in self.menu.items() if k not in ("loadouts", "example")},
            {
                "format": MENU_FORMAT,
                "name": PLACEHOLDER_NAME,
                "placeholder": True,
                "export_sha256": TABLES.sha256,
                "searched_on": [],
            },
        )
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "placeholder.json"
            path.write_text(json.dumps(self.menu))
            menu = read_menu(path, TABLES, SUITE)
        self.assertEqual((menu.name, menu.placeholder), (PLACEHOLDER_NAME, True))
        self.assertEqual(list(menu.loadouts), [entry["id"] for entry in self.menu["loadouts"]])
        with self.assertRaisesRegex(ValueError, "is a placeholder"):
            reject_placeholder(menu)
        example = menu.example
        source = example["source"]
        self.assertEqual(
            (source["teacher"], source["sha256"]), (TEACHER.name, hashlib.sha256(TEACHER.read_bytes()).hexdigest())
        )
        record = self.records[source["line"] - 1]
        self.assertEqual((example["base"], example["sym"]), (record["base"], record["sym"]))
        self.assertEqual(example["answer"]["loadout"], find_loadout(menu.loadouts, record["plan"]["army"]))


@unittest.skipUnless(sys.platform == "linux", "lib/libcocsim.so is a Linux build")
class TeacherGradeTest(unittest.TestCase):
    """Teacher answers graded by the environment on the checked-in cocsim build."""

    def test_a_teacher_answer_scores_the_mean_the_teacher_recorded_over_the_suites_battle_seeds(self):
        lines = TEACHER.read_text().splitlines()
        # Line 1 scored 400 under every battle seed, line 73 400, 400 and 185: each seed plays its own battle.
        records = [json.loads(lines[i]) for i in (0, 72)]
        answers = [answer_plan(record["plan"], record.get("army")) for record in records]
        loadouts = [
            {"id": f"T{i}", "army": canonical_army(answer["army"]), "stats": {"mean_reward": 1.0}}
            for i, answer in enumerate(answers)
        ]
        with tempfile.TemporaryDirectory() as folder:
            menu = write_menu(folder, loadouts=[*menu_record()["loadouts"], *loadouts])
            env = CocsimEnvironment(cocsim=str(LIBRARY), menu=str(menu))
        self.assertEqual(env.battle_seeds, SUITE["seeds"])
        for i, (record, answer) in enumerate(zip(records, answers, strict=True)):
            context = episode_context(record["base"], record["sym"])
            ids, _ = env.reset([env.task(context)], [context])
            try:
                text = dumps({"loadout": f"T{i}", "actions": answer["actions"]})
                metrics = env.rollout_metrics(env.step(ids, [text], [{"finish_reason": "stop"}])[0].trajectory)
            finally:
                env.cleanup(ids)
            self.assertEqual(metrics["outcome/legal_plan"], 1.0)
            self.assertAlmostEqual(metrics["outcome/reward"], statistics.fmean(record["score_seeds"]))


if __name__ == "__main__":
    unittest.main()
