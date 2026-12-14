import contextlib
import hashlib
import io
import json
import random
import sys
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest import mock

from . import evaluate
from .evaluate import METRICS, bootstrap, resolve_adapter, resolve_model_pin, summarize
from .generation import Turn
from .menu import Menu
from .rows import set_rows
from .scorer import LIBRARY
from .tables import Tables, read_suite
from .test_plan import LOADOUTS

SUITE = read_suite(Tables())


def record(base, score, loadout="A", violations=None, dropped=0, unread=False):
    """An answer on ``base`` scoring ``score`` in every metric, on ``loadout`` with ``violations`` and ``dropped``
    actions, or one the rules never read."""
    read = {"loadout": loadout, "violations": violations or {}, "dropped": dropped, "unread": unread}
    return {"base": base, **dict.fromkeys(METRICS, score), **read}


class SummaryTest(unittest.TestCase):
    def test_bases_weigh_equally(self):
        records = [record("a", 1.0)] * 7 + [record("b", 0.0)]
        summary = summarize(records)
        self.assertEqual((summary["bases"], summary["rows"], summary["unplayed"]), (2, 8, 0))
        self.assertEqual(summarize([*records, {**record("b", 0.0), "unplayed": "panic"}])["unplayed"], 1)
        self.assertEqual(summary["score"]["mean"], 0.5)
        lo, hi = summary["score"]["ci95"]
        self.assertTrue(0.0 <= lo <= 0.5 <= hi <= 1.0)

    def test_violations_count_the_answers_holding_each_kind_and_loadouts_split_the_reward(self):
        records = [
            record("a", 300.0, violations={"count": 2, "unsorted": 1}, dropped=3),
            record("a", 100.0),
            record("b", 0.0, loadout=None, violations={"unparseable": 1}),
            record("b", 50.0, loadout="S", violations={"count": 1}, dropped=1),
            record("b", 0.0, loadout=None, unread=True),
        ]
        summary = summarize(records)
        # An answer cut at the token cap holds no violation: it counts as unread, apart from the violation rate.
        self.assertEqual((summary["unread"], summary["violation_rate"]), (0.2, 0.6))
        self.assertEqual(summary["violations"], {"count": 0.4, "unparseable": 0.2, "unsorted": 0.2})
        self.assertEqual(summary["violation_counts"], {"count": 3, "unparseable": 1, "unsorted": 1})
        self.assertEqual(summary["dropped"], 0.8)
        self.assertEqual(
            summary["by_loadout"],
            {
                "A": {"answers": 2, "share": 0.4, "reward": 200.0},
                "S": {"answers": 1, "share": 0.2, "reward": 50.0},
                "none": {"answers": 2, "share": 0.4, "reward": 0.0},
            },
        )

    def test_each_base_counts_once_for_the_loadout_picked_most_on_it(self):
        records = [
            *[record("a", 1.0, loadout="C")] * 2,
            record("a", 1.0, loadout="A"),
            record("b", 1.0, loadout=None),
            record("b", 1.0, loadout="S"),
            record("c", 1.0, loadout="C"),
        ]
        # On b, S and no loadout tie: the first in name order ("S" before "none") counts.
        self.assertEqual(summarize(records)["bases_by_top_pick"], {"C": 2, "S": 1})

    def test_bootstrap_is_the_95_percent_interval(self):
        # The mean of 40 draws from twenty 0s and twenty 1s is Binomial(40, 1/2) / 40: P(X <= 13) = 0.019 and
        # P(X <= 14) = 0.040, so the 2.5th percentile is 14/40, the 97.5th 26/40 (a 90% interval: 15/40, 25/40).
        self.assertEqual(bootstrap([0.0] * 20 + [1.0] * 20, random.Random(0)), (0.35, 0.65))

    def test_bootstrap_of_one_value_is_that_value(self):
        self.assertEqual(bootstrap([0.25, 0.25, 0.25], random.Random(0)), (0.25, 0.25))

    def test_a_local_adapter_is_pinned_by_its_weights(self):
        folder = Path(tempfile.mkdtemp())
        (folder / "adapter_model.safetensors").write_bytes(b"weights")
        self.assertEqual(
            resolve_adapter(str(folder), None), (str(folder), {"sha256": hashlib.sha256(b"weights").hexdigest()})
        )

    def test_a_hub_adapter_is_read_at_its_revision_and_pinned_by_the_commit_read(self):
        commit = "c" * 40
        snapshot = Path(tempfile.mkdtemp()) / "snapshots" / commit
        with mock.patch.object(evaluate, "snapshot_download", return_value=str(snapshot)) as download:
            self.assertEqual(resolve_adapter("someone/adapter", "v2"), (str(snapshot), {"commit": commit}))
            self.assertEqual(resolve_adapter("someone/adapter", None), (str(snapshot), {"commit": commit}))
        self.assertEqual(download.call_args_list, [mock.call("someone/adapter", revision=r) for r in ("v2", None)])

    def test_a_local_model_folder_is_pinned_until_a_file_is_rewritten(self):
        folder = Path(tempfile.mkdtemp())
        (folder / "tiktoken").mkdir()
        (folder / "tiktoken" / "vocab").write_text("v")
        (folder / "model-00001.safetensors").write_bytes(b"weights")
        pin = resolve_model_pin(str(folder))
        self.assertEqual(resolve_model_pin(str(folder)), pin)
        (folder / "model-00001.safetensors").write_bytes(b"other!!")
        self.assertNotEqual(resolve_model_pin(str(folder)), pin)
        self.assertIsNone(resolve_model_pin("thinkingmachines/Inkling-2-Mini"))

    def test_rows_cover_every_base_and_symmetry(self):
        rows = set_rows(SUITE, "heldout_sym")
        self.assertEqual(len(rows), len(SUITE["sets"]["heldout_sym"]["bases"]) * 8)
        self.assertEqual(len(set(rows)), len(rows))


class ResumeTest(unittest.TestCase):
    def test_a_rerun_samples_again_only_the_batches_a_killed_run_left_incomplete(self):
        sidecar = Path(tempfile.mkdtemp()) / "base-dev.json.rows.jsonl"
        run = {"model": "m", "battle_seeds": (0, 1, 2)}
        self.assertEqual(evaluate.resume_rows(sidecar, run), {})

        def record(seed, row, score):
            return {"base": "abcde"[row], "sym": 0, "seed": seed, "row": row, "score": score, "tokens": 9}

        with sidecar.open("a") as f:
            f.write("".join(json.dumps(record(0, row, 0.5)) + "\n" for row in (0, 1, 2)) + '{"base": "d", "sym"')
        scored = evaluate.resume_rows(sidecar, run)
        self.assertEqual(sorted(scored), [(0, 0), (0, 1), (0, 2)])

        class Sampler:
            batches = []

            def sample(self, conversations, run_seed, rows):
                self.batches.append((run_seed, rows, conversations))
                return [Turn("", "", 9, "stop", f"{run_seed}:{row}") for row in rows]

        def play_turn(env, base, sym, seed, row, turn):
            drawn = {"digest": turn.digest, "finish_reason": "stop"}
            return {**record(seed, row, 0.25), **drawn, "plan_error": None, "unplayed": None}

        rows = [(base, 0) for base in "abcde"]
        with (
            mock.patch.object(evaluate, "observe", lambda env, base, sym: base),
            mock.patch.object(evaluate, "play_turn", play_turn),
            sidecar.open("a") as f,
        ):
            records = evaluate.evaluate(None, Sampler(), rows, [0], 2, scored, f)
        self.assertEqual(Sampler.batches, [(0, [2, 3], ["c", "d"]), (0, [4], ["e"])])
        self.assertEqual(
            [(r["row"], r["score"]) for r in records], [(0, 0.5), (1, 0.5), (2, 0.25), (3, 0.25), (4, 0.25)]
        )
        self.assertEqual(sorted(evaluate.resume_rows(sidecar, run)), [(0, row) for row in range(5)])

    def test_a_scored_row_keeps_the_answer_and_the_reasoning_before_it(self):
        turn = Turn('{"loadout": "T1"}', "loadout: T1\nloadout: T1", 8192, "length", "d")
        with (
            mock.patch.object(evaluate, "episode_context", return_value="context"),
            mock.patch.object(evaluate, "score_answer", return_value={"score": 0.0}) as scored,
        ):
            row = evaluate.play_turn(None, "b", 3, 1, 7, turn)
        scored.assert_called_once_with(None, "context", turn.text, turn.reasoning, "length")
        self.assertEqual(
            (row["answer"], row["reasoning"], row["tokens"], row["row"]), (turn.text, turn.reasoning, 8192, 7)
        )

    def test_a_sidecar_of_another_eval_is_refused(self):
        sidecar = Path(tempfile.mkdtemp()) / "out.json.rows.jsonl"
        evaluate.resume_rows(sidecar, {"model": "m", "adapter": None})
        with self.assertRaisesRegex(ValueError, "rows of another eval"):
            evaluate.resume_rows(sidecar, {"model": "m", "adapter": "/vol/cocsim/sft-prelim/train/checkpoint-138"})


class MainTest(unittest.TestCase):
    """The eval command up to loading the model, on a stand-in environment: no cocsim build and no weights."""

    def setUp(self):
        folder = Path(tempfile.mkdtemp())
        self.menu, self.output = folder / "menu.json", folder / "base-dev.json"
        self.sidecar = folder / "base-dev.json.rows.jsonl"
        self.built = []

    def main(self, menu, *flags, policy=None):
        """evaluate.main with ``flags`` on an environment holding ``menu``; loading the model gives ``policy``, or
        raises without one."""

        def environment(**kwargs):
            self.built.append(kwargs)
            build = SimpleNamespace(sha256="c" * 64)
            return SimpleNamespace(menu=menu, suite=SUITE, battle_seeds=[0], simulator=build, tables=build)

        argv = ["evaluate.py", "--set", "dev", "--seed", "0", "--output", str(self.output), *flags]
        failed = RuntimeError("no model in tests")
        with (
            mock.patch.object(sys, "argv", argv),
            mock.patch.object(evaluate, "configure_cli_logging"),
            mock.patch.object(evaluate, "CocsimEnvironment", environment),
            mock.patch.object(evaluate, "load_policy", return_value=policy, side_effect=None if policy else failed),
        ):
            evaluate.main()

    def test_an_eval_names_its_menu_and_refuses_a_placeholder_before_sampling(self):
        placeholder = Menu("test", True, "0" * 64, "d" * 64, LOADOUTS, None)
        with contextlib.redirect_stderr(io.StringIO()) as usage, self.assertRaises(SystemExit):
            self.main(placeholder)
        self.assertIn("required: --menu", usage.getvalue())
        self.assertEqual(self.built, [])
        with self.assertRaisesRegex(ValueError, "'test' is a placeholder"):
            self.main(placeholder, "--menu", str(self.menu))
        self.assertEqual(self.built, [{"cocsim": str(LIBRARY), "menu": str(self.menu), "battle_seeds": None}])
        self.assertFalse(self.sidecar.exists())

    def test_rows_scored_on_one_menu_are_never_resumed_on_another(self):
        menu = Menu("search", False, "1" * 64, "d" * 64, LOADOUTS, None)
        for _ in range(2):
            with self.assertRaisesRegex(RuntimeError, "no model in tests"):
                self.main(menu, "--menu", str(self.menu))
        header = json.loads(self.sidecar.read_text().splitlines()[0])
        self.assertEqual((header["menu"], header["sampling"]["max_new_tokens"]), (menu.pin(), 8192))
        with self.assertRaisesRegex(ValueError, "rows of another eval"):
            self.main(Menu("search", False, "2" * 64, "d" * 64, LOADOUTS, None), "--menu", str(self.menu))

    def test_a_dry_run_takes_a_placeholder_menu_and_its_rows_never_count_toward_a_score(self):
        placeholder = Menu("test", True, "0" * 64, "d" * 64, LOADOUTS, None)
        with self.assertRaisesRegex(RuntimeError, "no model in tests"):
            self.main(placeholder, "--menu", str(self.menu), "--dry_run")
        self.assertTrue(json.loads(self.sidecar.read_text().splitlines()[0])["dry"])
        self.sidecar.unlink()
        menu = Menu("search", False, "1" * 64, "d" * 64, LOADOUTS, None)
        with self.assertRaisesRegex(RuntimeError, "no model in tests"):
            self.main(menu, "--menu", str(self.menu), "--dry_run")
        with self.assertRaisesRegex(ValueError, "rows of another eval"):
            self.main(menu, "--menu", str(self.menu))

    def test_the_rows_of_every_set_are_sampled_in_one_sequence_of_batches_and_summarized_set_by_set(self):
        batches = []

        class Sampler:
            def __init__(self, *args, **kwargs):
                pass

            def sample(self, conversations, seed, rows):
                batches.append((seed, rows, conversations))
                return [Turn("", "", 9, "stop", f"{seed}:{row}") for row in rows]

        def play_turn(env, base, sym, seed, row, turn):
            drawn = {"seed": seed, "row": row, "sym": sym, "tokens": 9, "finish_reason": "stop"}
            return {**record(base, row / 10), **drawn, "plan_error": None, "unplayed": None}

        real, dev = (set_rows(SUITE, name)[:2] for name in ("real", "dev"))
        flags = ("--menu", str(self.menu), "--set", "real", "dev", "--limit", "2", "--batch_size", "3")
        with (
            mock.patch.object(evaluate, "Sampler", Sampler),
            mock.patch.object(evaluate, "observe", lambda env, base, sym: base),
            mock.patch.object(evaluate, "play_turn", play_turn),
        ):
            self.main(Menu("search", False, "1" * 64, "d" * 64, LOADOUTS, None), *flags, policy=(None, None))
        bases = [base for base, _ in (*real, *dev)]
        self.assertEqual(batches, [(0, [0, 1, 2], bases[:3]), (0, [3], bases[3:])])
        result = json.loads(self.output.read_text())
        self.assertEqual(result["sets"], ["real", "dev"])
        self.assertEqual([r["set"] for r in result["rows"]], ["real", "real", "dev", "dev"])
        self.assertEqual(list(result["by_set"]), ["real", "dev"])
        self.assertAlmostEqual(result["by_set"]["real"]["score"]["mean"], 0.05)
        self.assertAlmostEqual(result["by_set"]["dev"]["score"]["mean"], 0.25)
        self.assertEqual(result["by_set"]["dev"]["rows"], 2)
        with contextlib.redirect_stderr(io.StringIO()) as usage, self.assertRaises(SystemExit):
            self.main(
                Menu("search", False, "1" * 64, "d" * 64, LOADOUTS, None), *flags[:2], "--set", "dev", "real", "dev"
            )
        self.assertIn("repeats a set", usage.getvalue())
        with contextlib.redirect_stderr(io.StringIO()) as usage, self.assertRaises(SystemExit):
            self.main(Menu("search", False, "1" * 64, "d" * 64, LOADOUTS, None), *flags[:2], "--limit", "0")
        self.assertIn("keeps no row", usage.getvalue())


if __name__ == "__main__":
    unittest.main()
