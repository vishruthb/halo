import contextlib
import io
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from . import compare
from .compare import read_results, report
from .evaluate import summarize
from .generation import BASE_REVISION
from .plan import VIOLATIONS
from .test_evaluate import record

# heldout's bases a and b, real's base c, each one row; two sampling seeds.
ROWS = [("heldout", "a"), ("heldout", "b"), ("real", "c")]
SEEDS = [0, 1]


def answers(scores, loadout):
    """One answer per (seed, row), scoring ``scores[seed][row]`` with ``loadout`` picked."""
    return [
        {**record(base, scores[seed][row], loadout), "seed": seed, "row": row, "set": name}
        for seed in SEEDS
        for row, (name, base) in enumerate(ROWS)
    ]


def result(rows, **changed):
    """An eval result holding ``rows``, scored under the conditions every test result shares but ``changed``."""
    sets = ["heldout", "real"]
    return {
        "model": "thinkingmachines/Inkling-2-Mini",
        "revision": BASE_REVISION,
        "adapter": None,
        "adapter_pin": None,
        "suite": {"name": "th18", "version": 2, "checksum": "a" * 64},
        "sets": sets,
        "limit": None,
        "battle_seeds": [0, 1, 2],
        "cocsim": {"path": "lib/libcocsim.so", "sha256": "c" * 64},
        "menu": {"name": "search", "sha256": "1" * 64, "digest": "d" * 64, "placeholder": False},
        "export_sha256": "e" * 64,
        "sampling": {"max_new_tokens": 8192, "temperature": 1.0, "top_p": 1.0, "batch_size": 16},
        "seeds": SEEDS,
        "rows": rows,
        "by_set": {name: summarize([r for r in rows if r["set"] == name]) for name in sets},
        **changed,
    }


BASE = answers({0: [0.1, 0.0, 0.2], 1: [0.3, 0.1, 0.0]}, "A")
# Trained beats base by 0.25 on base a, 0.5 on base b and 0.75 on base c, in every seed.
TRAINED = answers({0: [0.35, 0.5, 0.95], 1: [0.55, 0.6, 0.75]}, "B")
ADAPTER = {"adapter": "org/cocsim-lora", "adapter_pin": {"commit": "9" * 40}}


def write(folder, base, trained):
    for name, held in (("base", base), ("trained", trained)):
        (folder / f"{name}.json").write_text(json.dumps(held))


class ReportTest(unittest.TestCase):
    def setUp(self):
        self.folder = Path(tempfile.mkdtemp())

    def report(self):
        with contextlib.redirect_stdout(io.StringIO()) as printed:
            text = report(self.folder)
        self.assertEqual(printed.getvalue(), text)
        self.assertEqual((self.folder / "comparison.txt").read_text(), text)
        return text, json.loads((self.folder / "comparison.json").read_text())

    def test_each_set_shows_both_models_and_the_difference_paired_by_row(self):
        # The trained rows come in another order: a difference pairs them by seed and row, not by position.
        write(self.folder, result(BASE), result(TRAINED[::-1], **ADAPTER))
        text, saved = self.report()
        heldout = saved["sets"]["heldout"]
        real = saved["sets"]["real"]["difference"]["strict"]
        figures = [heldout["difference"]["score"]["mean"], *heldout["difference"]["score"]["ci95"], real["mean"]]
        figures += [*real["ci95"], *heldout["models"]["base"]["score_by_seed"].values()]
        for figure, expected in zip(figures, [0.375, 0.25, 0.5, 0.75, 0.75, 0.75, 0.05, 0.2], strict=True):
            self.assertAlmostEqual(figure, expected)
        self.assertIn("adapter org/cocsim-lora (commit 999999999999)", saved["models"]["trained"])
        lines = text.splitlines()
        heldout_block = lines[lines.index("heldout: 2 bases, 4 answers a model") :]
        self.assertTrue(heldout_block[2].startswith("clamped score   0.125 [0.050, 0.200]"))
        self.assertTrue(heldout_block[2].endswith("+0.375 [+0.250, +0.500]"))
        self.assertIn(f"  {'base':14}A 100%", heldout_block)
        self.assertIn(f"  {'trained':14}B 100%", heldout_block)
        self.assertIn(f"  {'base':14}0: 0.050  1: 0.200", heldout_block)
        self.assertNotIn("DRY RUN", text)
        self.assertIn("real: 1 bases, 2 answers a model", lines)

    def test_each_set_shows_the_share_of_answers_that_play_nothing_by_why(self):
        base = [dict(r) for r in BASE]
        # Heldout's base a in both seeds, heldout's b and real's c in seed 0.
        for i, kind in ((0, "unparseable"), (3, "unparseable"), (1, "loadout"), (2, "empty")):
            base[i]["violations"] = {kind: 1}
        write(self.folder, result(base), result(TRAINED, **ADAPTER))
        lines = self.report()[0].splitlines()
        # The header names how both models sampled, the temperature and top_p included.
        self.assertTrue(lines[0].endswith("tokens, mode think, temperature 1.0, top_p 1.0"), lines[0])
        heldout = lines[
            lines.index("heldout: 2 bases, 4 answers a model") : lines.index("real: 1 bases, 2 answers a model")
        ]
        real = lines[lines.index("real: 1 bases, 2 answers a model") :]
        for block, shares in ((heldout, ("50.0%", "25.0%", "0.0%")), (real, ("0.0%", "0.0%", "50.0%"))):
            for label, share in zip(("not JSON", "no loadout", "no action left"), shares, strict=True):
                self.assertIn(f"{label:16}{share:{compare.WIDTH}}0.0%", block)
        # The rows are the violations that plan.VIOLATIONS says leave nothing to play.
        plays_nothing = {kind for kind, what in VIOLATIONS.items() if what.endswith(": nothing plays")}
        self.assertEqual({kind for kind, _ in compare.NOTHING_PLAYS}, plays_nothing)

    def test_the_protocol_score_zeroes_only_the_answers_the_suite_protocol_calls_invalid(self):
        base = [dict(r) for r in BASE]
        # Heldout's base a: in seed 0 only out of order and too long, in seed 1 also past its troops; heldout's b out
        # of turn in seed 1.
        for i, violations in (
            (0, {"unsorted": 1, "excess": 2}),
            (3, {"count": 1, "unsorted": 1}),
            (4, {"sequence": 1}),
        ):
            base[i]["violations"] = violations
        write(self.folder, result(base), result(TRAINED, **ADAPTER))
        text, saved = self.report()
        heldout = saved["sets"]["heldout"]
        figures = [heldout["models"][model]["summary"]["protocol"]["mean"] for model in compare.MODELS]
        for figure, expected in zip(
            [*figures, heldout["difference"]["protocol"]["mean"]], [0.025, 0.5, 0.475], strict=True
        ):
            self.assertAlmostEqual(figure, expected)
        cells = "".join(f"{cell:{compare.WIDTH}}" for cell in ("0.025 [0.000, 0.050]", "0.500 [0.450, 0.550]"))
        self.assertIn(f"{'protocol score':16}{cells}+0.475 [+0.400, +0.550]", text.splitlines())
        self.assertLess(set(compare.PROTOCOL_REPAIRED), set(VIOLATIONS))

    def test_a_dry_run_or_a_partial_one_is_marked_no_score(self):
        write(self.folder, result(BASE, dry=True, limit=1), result(TRAINED, **ADAPTER, dry=True, limit=1))
        text, _ = self.report()
        self.assertIn("DRY RUN", text)
        self.assertIn("PARTIAL: each set's first 1 rows only", text)

    def test_models_scored_under_different_conditions_or_on_different_rows_are_refused(self):
        changed = {"dry": True, "menu": {**result(BASE)["menu"], "sha256": "2" * 64}, "seeds": [0]}
        # A base sampled at another temperature is not the same question asked the same way.
        changed["sampling"] = {**result(BASE)["sampling"], "temperature": 0.05}
        for key, value in changed.items():
            write(self.folder, result(BASE), result(TRAINED, **{key: value}))
            with self.assertRaisesRegex(ValueError, rf"different \['{key}'\]"):
                read_results(self.folder)
        write(self.folder, result(BASE), result(TRAINED[1:]))
        with self.assertRaisesRegex(ValueError, "answered different rows"):
            read_results(self.folder)


class PairTest(unittest.TestCase):
    """compare pair on two saved evals, ours at temperature 0.05 against the base at 1.0 unless a test says otherwise."""

    def setUp(self):
        self.folder = Path(tempfile.mkdtemp()).resolve()
        self.cold = {**result(BASE)["sampling"], "temperature": 0.05}

    def run_pair(self, trained, base):
        """compare pair on ``trained`` and ``base``, saved as T.json and B.json, into the folder ``fair``; returns what
        it printed."""
        for name, held in (("T", trained), ("B", base)):
            (self.folder / f"{name}.json").write_text(json.dumps(held))
        argv = ["compare.py", "pair", "--trained", str(self.folder / "T.json"), "--base", str(self.folder / "B.json")]
        with (
            mock.patch.object(sys, "argv", [*argv, "--output", str(self.folder / "fair")]),
            mock.patch.object(compare, "configure_cli_logging"),
            contextlib.redirect_stdout(io.StringIO()) as printed,
        ):
            compare.main()
        return printed.getvalue()

    def test_evals_sampled_each_at_its_own_setting_are_compared_with_both_settings_named(self):
        base, trained = result(BASE), result(TRAINED, **ADAPTER, sampling=self.cold)
        text = self.run_pair(trained, base)
        fair = self.folder / "fair"
        self.assertEqual((fair / "comparison.txt").read_text(), text)
        lines = text.splitlines()
        sampled = "mode think, base: temperature 1.0, top_p 1.0; trained: temperature 0.05, top_p 1.0"
        self.assertTrue(lines[0].endswith(sampled), lines[0])
        for model, given in (("base", "B"), ("trained", "T")):
            self.assertEqual(
                json.loads((fair / f"{model}.json").read_text()),
                json.loads((self.folder / f"{given}.json").read_text()),
            )
        saved = json.loads((fair / "comparison.json").read_text())
        self.assertEqual(saved["sampling"], {"base": base["sampling"], "trained": self.cold})
        # The same rows sampled alike give the same figures: the paired differences are compare's, and below the
        # header the table is report's.
        alike = {"base": base, "trained": result(TRAINED, **ADAPTER)}
        self.assertEqual(saved["sets"], json.loads(json.dumps(compare.compare(alike))))
        self.assertAlmostEqual(saved["sets"]["heldout"]["difference"]["score"]["mean"], 0.375)
        (self.folder / "alike").mkdir()
        write(self.folder / "alike", alike["base"], alike["trained"])
        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(report(self.folder / "alike").splitlines()[1:], lines[1:])
        # report takes only evals sampled alike, and sends a pair's folder to pair.
        with self.assertRaisesRegex(ValueError, r"different \['sampling'\]: .*compare them with pair"):
            report(fair)

    def test_evals_that_differ_in_any_other_condition_or_in_rows_are_refused(self):
        changed = [("dry", True), ("menu", {**result(BASE)["menu"], "sha256": "2" * 64}), ("seeds", [0])]
        changed += [
            ("suite", {**result(BASE)["suite"], "checksum": "f" * 64}),
            ("sets", ["heldout"]),
            ("limit", 2),
            ("battle_seeds", [0, 1]),
            ("cocsim", {"path": "lib/libcocsim.so", "sha256": "f" * 64}),
            ("export_sha256", "f" * 64),
            ("sampling", {**self.cold, "batch_size": 8}),
        ]
        # The answer budget and mode are part of the question, not a model's setting.
        changed += [
            ("sampling", {**self.cold, "max_new_tokens": 1024}),
            ("sampling", {**self.cold, "answer_mode": "plan"}),
        ]
        for key, value in changed:
            with self.assertRaisesRegex(ValueError, rf"different \['{key}'\]"):
                self.run_pair(result(TRAINED, **ADAPTER, **{"sampling": self.cold, key: value}), result(BASE))
        with self.assertRaisesRegex(ValueError, "answered different rows"):
            self.run_pair(result(TRAINED[1:], **ADAPTER, sampling=self.cold), result(BASE))
        self.assertFalse((self.folder / "fair").exists())

    def snapshot(self):
        """{name: bytes} of every file in the pair's folder."""
        return {p.name: p.read_bytes() for p in sorted((self.folder / "fair").iterdir())}

    def test_a_folder_holding_other_evals_is_refused_and_kept(self):
        trained = result(TRAINED, **ADAPTER, sampling=self.cold)
        self.run_pair(trained, result(BASE))
        # The same evals again write over themselves.
        self.run_pair(trained, result(BASE))
        held = self.snapshot()
        other = result(TRAINED, adapter="org/other-lora", adapter_pin={"commit": "8" * 40}, sampling=self.cold)
        for name, pair in (
            ("base", (trained, result(BASE, sampling={**self.cold, "temperature": 0.5}))),
            ("trained", (other, result(BASE))),
        ):
            with self.assertRaisesRegex(
                ValueError, f"{name}.json holds another eval: give pair a new --output folder"
            ):
                self.run_pair(*pair)
            self.assertEqual(self.snapshot(), held)
        # A folder holding only another trained eval gets no base.json either.
        for name in ("base.json", "comparison.txt", "comparison.json"):
            (self.folder / "fair" / name).unlink()
        with self.assertRaisesRegex(ValueError, "trained.json holds another eval"):
            self.run_pair(other, result(BASE))
        self.assertEqual(sorted(self.snapshot()), ["trained.json"])
        (self.folder / "fair" / "trained.json").write_text('{"model": "cut')
        with self.assertRaisesRegex(ValueError, "trained.json is not a readable eval"):
            self.run_pair(trained, result(BASE))

    def test_report_names_pair_only_when_the_samplings_alone_differ(self):
        (self.folder / "run").mkdir()
        write(self.folder / "run", result(BASE), result(TRAINED, **ADAPTER, sampling=self.cold))
        with self.assertRaisesRegex(ValueError, "compare them with pair"):
            report(self.folder / "run")
        menu = {**result(BASE)["menu"], "sha256": "2" * 64}
        budget = {**self.cold, "max_new_tokens": 1024}
        for trained in (
            result(TRAINED, **ADAPTER, sampling=self.cold, menu=menu),
            result(TRAINED, **ADAPTER, sampling=budget),
        ):
            write(self.folder / "run", result(BASE), trained)
            with self.assertRaises(ValueError) as refused:
                report(self.folder / "run")
            self.assertNotIn("pair", str(refused.exception))

    def test_a_trained_eval_given_as_base_or_the_base_given_as_trained_is_refused(self):
        with self.assertRaisesRegex(
            ValueError, f"B.json scored .*, not thinkingmachines/Inkling-2-Mini at {BASE_REVISION}"
        ):
            self.run_pair(result(BASE, sampling=self.cold), result(TRAINED, **ADAPTER))
        with self.assertRaisesRegex(ValueError, "T.json scored the base"):
            self.run_pair(result(BASE, sampling=self.cold), result(BASE))
        self.assertFalse((self.folder / "fair").exists())


class FakeEval:
    """A stand-in for one eval process: started, it writes its model's result where its command says, unless it
    exits with ``code``; with ``code`` None it is still running."""

    def __init__(self, argv, code):
        self.argv, self.returncode, self.terminated = argv, code, False
        if code == 0:
            trained = "--adapter" in argv
            held = result(TRAINED, **ADAPTER) if trained else result(BASE)
            Path(argv[argv.index("--output") + 1]).write_text(json.dumps(held | {"dry": "--dry_run" in argv}))

    def poll(self):
        return self.returncode

    def terminate(self):
        self.terminated = True


class RunTest(unittest.TestCase):
    """compare run on stand-ins for the GPUs and the eval processes."""

    def setUp(self):
        self.folder, self.started = Path(tempfile.mkdtemp()).resolve(), []

    def run_compare(self, gpus, codes, *flags, visible=None):
        """compare run with ``flags`` on a node where torch sees ``gpus`` GPUs, CUDA_VISIBLE_DEVICES set to
        ``visible`` when given, whose evals exit with ``codes`` in start order; each started eval lands in ``started``
        with the GPUs it saw."""

        def popen(argv, stdout, stderr, env):
            self.started.append((FakeEval(argv, codes[len(self.started)]), env.get("CUDA_VISIBLE_DEVICES")))
            return self.started[-1][0]

        env = {key: value for key, value in os.environ.items() if key != "CUDA_VISIBLE_DEVICES"}
        env |= {} if visible is None else {"CUDA_VISIBLE_DEVICES": visible}
        argv = ["compare.py", "run", "--adapter", "org/cocsim-lora", "--menu", "m.json", "--output", str(self.folder)]
        with (
            mock.patch.object(sys, "argv", [*argv, *flags]),
            mock.patch.dict(os.environ, env, clear=True),
            mock.patch.object(compare, "configure_cli_logging"),
            mock.patch.object(compare.torch.cuda, "device_count", return_value=gpus),
            mock.patch.object(compare.subprocess, "Popen", popen),
            contextlib.redirect_stdout(io.StringIO()),
        ):
            compare.main()

    def test_both_models_are_scored_under_the_same_flags_at_once_on_two_gpus_then_reported(self):
        self.run_compare(2, [0, 0], "--set", "heldout", "real", "--dry_run")
        (base, base_gpu), (trained, trained_gpu) = self.started
        self.assertEqual((base_gpu, trained_gpu), ("0", "1"))
        shared = ["--menu", "m.json", "--set", "heldout", "real", "--seed", "0", "1", "2", "--dry_run"]
        evaluate = [sys.executable, "-m", f"{compare.__package__}.evaluate"]
        self.assertEqual(base.argv, [*evaluate, *shared, "--output", str(self.folder / "base.json")])
        self.assertEqual(
            trained.argv,
            [*evaluate, *shared, "--adapter", "org/cocsim-lora", "--output", str(self.folder / "trained.json")],
        )
        self.assertIn("DRY RUN", (self.folder / "comparison.txt").read_text())

    def test_each_eval_gets_one_of_the_gpus_the_node_shows_and_only_those_that_exist(self):
        model, budget = ("--model", "/vol/m"), ("--limit", "1", "--max_new_tokens", "64", "--answer_mode", "plan")
        budget += ("--temperature", "0.05", "--top_p", "0.9")
        self.run_compare(2, [0, 0], *model, *budget, visible="4,7")
        (base, base_gpu), (trained, trained_gpu) = self.started
        self.assertEqual((base_gpu, trained_gpu), ("4", "7"))
        forwarded = ["--answer_mode", "plan", "--max_new_tokens", "64", "--temperature", "0.05", "--top_p", "0.9"]
        forwarded += ["--limit", "1"]
        for argv in (base.argv, trained.argv):
            self.assertEqual(argv[argv.index("--answer_mode") : argv.index("--answer_mode") + 10], forwarded)
        self.assertNotIn("--model", base.argv)
        self.assertEqual(trained.argv[-6:-2], ["--adapter", "org/cocsim-lora", *model])
        # A device listed past those that exist is never handed out: one GPU runs the evals in turn, each under the
        # node's own listing.
        self.started = []
        self.run_compare(1, [0, 0], visible="0,1")
        self.assertEqual([gpu for _, gpu in self.started], ["0,1", "0,1"])
        self.started = []
        with self.assertRaisesRegex(RuntimeError, "shows none"):
            self.run_compare(0, [0, 0])
        self.assertEqual(self.started, [])

    def test_on_one_gpu_the_evals_run_one_after_the_other_and_a_failure_ends_the_run(self):
        self.run_compare(1, [0, 0])
        self.assertEqual([gpu for _, gpu in self.started], [None, None])
        self.started = []
        (self.folder / "comparison.txt").unlink()
        with self.assertRaisesRegex(RuntimeError, "the base eval exited with 1: its log is .*base.log"):
            self.run_compare(1, [1, 0])
        self.assertEqual(len(self.started), 1)
        self.assertFalse((self.folder / "comparison.txt").exists())

    def test_a_failed_eval_stops_the_one_running_beside_it(self):
        with self.assertRaisesRegex(RuntimeError, "the base eval exited with 2"):
            self.run_compare(2, [2, None])
        (base, _), (trained, _) = self.started
        self.assertEqual((base.terminated, trained.terminated), (False, True))

    def test_a_saved_base_eval_is_reused_and_otherwise_saved_where_run_names_it(self):
        saved = self.folder / "base" / "heldout-think-seed0" / "base.json"
        argv = ["compare.py", "base", "--menu", "m.json", "--set", "heldout", "--seed", "0", "--output", str(saved)]
        evaluate = [sys.executable, "-m", f"{compare.__package__}.evaluate"]
        shared = ["--menu", "m.json", "--set", "heldout", "--seed", "0"]
        env = {key: value for key, value in os.environ.items() if key != "CUDA_VISIBLE_DEVICES"}
        saving = []
        with (
            mock.patch.object(sys, "argv", argv),
            mock.patch.dict(os.environ, env, clear=True),
            mock.patch.object(compare, "configure_cli_logging"),
            mock.patch.object(compare.torch.cuda, "device_count", return_value=1),
            mock.patch.object(
                compare.subprocess, "Popen", lambda argv, **_: saving.append(FakeEval(argv, 0)) or saving[-1]
            ),
        ):
            compare.main()
        # The base step scores the base under the flags a run sends its trained eval.
        self.assertEqual([e.argv for e in saving], [[*evaluate, *shared, "--output", str(saved)]])
        self.assertEqual(json.loads(saved.read_text())["rows"], result(BASE)["rows"])
        self.assertTrue((saved.parent / "base.log").is_file())
        # A run given the saved eval scores only the trained model, under the same flags, and compares the two.
        self.run_compare(2, [0], "--set", "heldout", "--seed", "0", "--base", str(saved))
        ((trained, gpu),) = self.started
        self.assertEqual(
            trained.argv,
            [*evaluate, *shared, "--adapter", "org/cocsim-lora", "--output", str(self.folder / "trained.json")],
        )
        self.assertEqual(gpu, "0")
        self.assertEqual(json.loads((self.folder / "base.json").read_text()), json.loads(saved.read_text()))
        self.assertTrue((self.folder / "comparison.txt").is_file())
        # Given a path with no eval yet, a run scores the base there beside the trained model.
        fresh, self.started = self.folder / "base" / "other" / "base.json", []
        self.run_compare(2, [0, 0], "--set", "heldout", "--seed", "0", "--base", str(fresh))
        self.assertEqual([gpu for _, gpu in self.started], ["0", "1"])
        self.assertEqual(self.started[0][0].argv, [*evaluate, *shared, "--output", str(fresh)])
        self.assertEqual(json.loads((self.folder / "base.json").read_text()), json.loads(fresh.read_text()))
        # An eval of another model, or of the base at another commit, is no base, refused before any eval starts.
        for other in (result(TRAINED, **ADAPTER), result(BASE, revision="f" * 40)):
            fresh.write_text(json.dumps(other))
            self.started = []
            with self.assertRaisesRegex(ValueError, f"not thinkingmachines/Inkling-2-Mini at {BASE_REVISION}"):
                self.run_compare(2, [], "--base", str(fresh))
            self.assertEqual(self.started, [])

    def test_run_needs_the_trained_model(self):
        argv = ["compare.py", "run", "--menu", "m.json", "--output", str(self.folder)]
        with (
            contextlib.redirect_stderr(io.StringIO()) as usage,
            self.assertRaises(SystemExit),
            mock.patch.object(sys, "argv", argv),
        ):
            compare.main()
        self.assertIn("run needs the trained model", usage.getvalue())


if __name__ == "__main__":
    unittest.main()
