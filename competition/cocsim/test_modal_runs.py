import ast
import importlib
import inspect
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from ruamel.yaml import YAML

from halo.checkpoint.format import MERGED_ADAPTER_CONFIG_DIR

from . import floor
from .compare import build_parser
from .rounds import best_of_pool, rescore_set, run_expert_rounds, run_rounds, score_set
from .sft import rows_report

MODAL_RUNS = Path(__file__).with_name("modal_runs.py")
RECIPE = Path(__file__).with_name("recipes") / "sft-inkling2-mini.yaml"
# The package modal_runs imports this package's modules from inside its image.
IN_IMAGE = "competition.cocsim"


def image_imports(node):
    """Whether ``node`` is a ``with <image>.imports():`` block, whose imports run only inside that image."""
    return isinstance(node, ast.With) and any(
        isinstance(item.context_expr, ast.Call)
        and isinstance(item.context_expr.func, ast.Attribute)
        and item.context_expr.func.attr == "imports"
        for item in node.items
    )


def remote_function(local):
    """A stand-in for one Modal function: a mock that records its calls, with the function it stands for as
    ``local``."""
    function = mock.MagicMock(name=local.__name__)
    function.local = local
    return function


def launcher(profile="rltesting"):
    """modal_runs launched under the Modal ``profile`` (None: MODAL_PROFILE unset) on a stand-in for the Modal client:
    entry points stay plain functions and remote functions record their calls. Its in-image imports resolve to this
    package's modules, already imported, so none runs twice."""
    modal = mock.MagicMock()
    app = modal.App.return_value
    app.local_entrypoint.return_value = lambda entry: entry
    app.function.return_value = remote_function
    package = {
        IN_IMAGE + name.removeprefix(__package__): module
        for name, module in sys.modules.items()
        if name == __package__ or name.startswith(f"{__package__}.")
    }
    env = {key: value for key, value in os.environ.items() if key != "MODAL_PROFILE"}
    with (
        mock.patch.dict(sys.modules, {**package, "modal": modal}),
        mock.patch.dict(os.environ, env | ({"MODAL_PROFILE": profile} if profile else {}), clear=True),
    ):
        return importlib.import_module(f"{__package__}.modal_runs")


def shipped(runs):
    """What modal_runs' Halo image leaves out of this package's folder."""
    halo_image = runs.modal.Image.from_registry.return_value.entrypoint.return_value.env.return_value
    return halo_image.add_local_dir.call_args.kwargs["ignore"]


class ModalRunsTest(unittest.TestCase):
    def test_the_launcher_imports_modal_and_the_standard_library_alone(self):
        """A laptop with only the Modal client launches every run, so nothing else is imported outside the image."""
        tree = ast.parse(MODAL_RUNS.read_text())
        outside, inside = set(), set()
        for node in tree.body:
            found = outside
            if image_imports(node):
                found, node = inside, ast.Module(body=node.body, type_ignores=[])
            for child in ast.walk(node):
                if isinstance(child, ast.Import):
                    found |= {alias.name.split(".")[0] for alias in child.names}
                elif isinstance(child, ast.ImportFrom):
                    found.add("." if child.level else child.module.split(".")[0])
        self.assertEqual(outside - set(sys.stdlib_module_names), {"modal"})
        self.assertIn("competition", inside)

    def test_every_run_that_asks_the_model_hands_its_menu_and_answer_budget_to_the_step_it_drives(self):
        runs, menu = launcher(), "/vol/cocsim/menu.json"
        runs.score("/vol/cocsim/eval/base-dev.json", menu)
        argv = runs.gpu.remote.call_args.args[0]
        self.assertEqual(argv[argv.index("--menu") + 1], menu)
        # compare's command is one compare.py takes, naming the menu and the trained model.
        runs.compare("/vol/cocsim/compare/a", menu, adapter="/vol/a", sets="heldout real", dry_run=True)
        argv = runs.gpu_pair.remote.call_args.args[0]
        self.assertEqual(argv[:4], ["python", "-m", "competition.cocsim.compare", "run"])
        compared = build_parser().parse_args(argv[3:])
        self.assertEqual((compared.menu, compared.adapter, compared.set), (menu, "/vol/a", ["heldout", "real"]))
        self.assertEqual((list(compared.seed), compared.dry_run, compared.answer_mode), ([0, 1, 2], True, "think"))
        runs.compare("/vol/cocsim/compare/c", menu, adapter="/vol/a", base="/vol/cocsim/base/heldout/base.json")
        self.assertEqual(
            build_parser().parse_args(runs.gpu_pair.remote.call_args.args[0][3:]).base,
            Path("/vol/cocsim/base/heldout/base.json"),
        )
        with self.assertRaisesRegex(ValueError, "compare needs the trained model"):
            runs.compare("/vol/cocsim/compare/b", menu)
        self.assertEqual(runs.gpu_pair.remote.call_count, 2)
        runs.floor(menu, "/vol/cocsim/floor/dev.json", draws=2)
        argv = runs.cpu.remote.call_args.args[0]
        self.assertEqual(argv[:3], ["python", "-m", "competition.cocsim.floor"])
        floored = floor.build_parser().parse_args(argv[3:])
        self.assertEqual((floored.menu, floored.set, floored.draws, floored.workers), (menu, "dev", 2, runs.CPUS))
        runs.vllm_score("/vol/m", "/vol/f", menu)
        runs.rescore("/vol/m", "/vol/f", "new", menu)
        runs.pool("/vol/m", "/vol/f", menu)
        runs.rounds("/vol/s", "/vol/w", 2, 64, menu, violation_penalty=25.0, from_release=True)
        runs.expert("/vol/s", "/vol/w", 2, menu, from_release=True)
        runs.sft("/vol/w", "/vol/rows.jsonl", menu, dev_answers=8)
        # Each driver takes what its entry point sends, and each rounds step what its driver passes on.
        sets = {"score": score_set, "rescore": rescore_set, "pool": best_of_pool}
        methods = {"grpo": run_rounds, "expert": run_expert_rounds}
        driven = []
        for call in runs.drive_set.remote.call_args_list:
            step, model, folder, settings = inspect.signature(runs.drive_set.local).bind(*call.args).args
            driven.append(inspect.signature(sets[step]).bind(None, model, folder, **settings).arguments)
        rounds = []
        for call in runs.drive_rounds.remote.call_args_list:
            method, settings = inspect.signature(runs.drive_rounds.local).bind(*call.args).args
            driven.append(inspect.signature(methods[method]).bind(None, **settings).arguments)
            rounds.append((method, driven[-1].get("violation_penalty"), driven[-1]["from_release"]))
        self.assertEqual(rounds, [("grpo", 25.0, True), ("expert", None, True)])
        sft = inspect.signature(runs.drive_sft.local).bind(*runs.drive_sft.remote.call_args.args).arguments
        driven.append(inspect.signature(score_set).bind(None, "/vol/w/merged", "/vol/w/vllm", **sft["dev"]).arguments)
        self.assertEqual([step["menu"] for step in [sft, *driven]], [menu] * 7)
        self.assertEqual([step["cap"] for step in driven if "cap" in step], [8192] * 4)

    def test_only_an_export_profile_ships_the_table_export_and_runs_the_steps_that_read_it(self):
        runs = launcher()
        scoring = {"data", "layouts", "evalsets", "lib", "teacher", "fixtures"}
        self.assertFalse(scoring & set(shipped(runs)))
        self.assertFalse(scoring & set(shipped(launcher("workbench"))))
        # The active profile is no allowlist entry: a launch that names none counts as another workspace.
        self.assertLessEqual(scoring, set(shipped(launcher(None))))
        elsewhere = launcher("another-workspace")
        self.assertLessEqual(scoring, set(shipped(elsewhere)))
        menu = "/vol/cocsim/menu.json"
        runs.rows("/vol/cocsim/teacher.jsonl", menu, "/vol/cocsim/rows.jsonl", "0 3")
        runs.build_rows.remote.assert_called_once_with(
            "/vol/cocsim/teacher.jsonl", menu, "/vol/cocsim/rows.jsonl", [0, 3]
        )
        refused = [
            lambda: elsewhere.rows("/vol/t.jsonl", menu, "/vol/r.jsonl"),
            lambda: elsewhere.score("/vol/o.json", menu),
            lambda: elsewhere.compare("/vol/f", menu, adapter="/vol/a"),
            lambda: elsewhere.floor(menu, "/vol/cocsim/floor/dev.json"),
            lambda: elsewhere.vllm_score("/vol/m", "/vol/f", menu),
            lambda: elsewhere.rescore("/vol/m", "/vol/f", "new", menu),
            lambda: elsewhere.pool("/vol/m", "/vol/f", menu),
            lambda: elsewhere.rounds("/vol/s", "/vol/w", 2, 64, menu),
            lambda: elsewhere.expert("/vol/s", "/vol/w", 2, menu),
            lambda: elsewhere.sft("/vol/w", "/vol/rows.jsonl", menu),
            lambda: elsewhere.sft("/vol/w", "/vol/rows.jsonl", menu, split="", dev_answers=8),
        ]
        for step in refused:
            with self.assertRaisesRegex(ValueError, "reads the client's table export"):
                step()
        for function in (
            elsewhere.cpu,
            elsewhere.gpu,
            elsewhere.gpu_pair,
            elsewhere.drive_set,
            elsewhere.drive_rounds,
            elsewhere.drive_sft,
            elsewhere.build_rows,
        ):
            function.remote.assert_not_called()
        elsewhere.sft("/vol/w", "/vol/rows.jsonl", menu, split="")
        elsewhere.export("/vol/cocsim/warm-start/merged")
        self.assertEqual(elsewhere.export_model.remote.call_args.args[1], "/vol/cocsim/exports/warm-start")
        # A partial merge's default export folder is its own, never the finished run's.
        elsewhere.export("/vol/cocsim/warm-start/merged-step150")
        self.assertEqual(
            elsewhere.export_model.remote.call_args.args[1], "/vol/cocsim/exports/warm-start-merged-step150"
        )
        for lost in ("/tmp/warm-start", "/vol/../tmp/warm-start"):
            with self.assertRaisesRegex(ValueError, "is not on the volume, which is mounted at /vol"):
                elsewhere.export("/vol/cocsim/warm-start/merged", lost)
        self.assertEqual(elsewhere.export_model.remote.call_count, 2)
        # A partial merge is asked for by name, never by default.
        with self.assertRaisesRegex(ValueError, "a checkpoint of a run that stopped short, with --partial"):
            elsewhere.merge("/vol/cocsim/warm-start/train/checkpoint-150")
        elsewhere.merge_partial_model.remote.assert_not_called()
        elsewhere.merge("/vol/cocsim/warm-start/train/checkpoint-150", partial=True)
        elsewhere.merge_partial_model.remote.assert_called_once_with("/vol/cocsim/warm-start/train/checkpoint-150")
        elsewhere.setup()
        elsewhere.import_adapter("/vol/cocsim/imports/run")
        self.assertEqual(elsewhere.drive_sft.remote.call_count, 1)
        elsewhere.stage.remote.assert_called_once()
        elsewhere.import_model.remote.assert_called_once_with("/vol/cocsim/imports/run")

    def test_a_fine_tunes_folder_holds_its_steps_to_the_rows_they_trained_on(self):
        runs, folder = launcher(), Path(tempfile.mkdtemp())
        rows, other, work = folder / "rows.jsonl", folder / "other.jsonl", folder / "warm-start"
        rows.write_text('{"messages": []}\n')
        other.write_text('{"messages": [], "other": 1}\n')
        fine_tune = {
            "recipe": str(RECIPE),
            "work": str(work),
            "epochs": 1.0,
            "cocsim": "/c",
            "menu": "/vol/menu.json",
        }
        fine_tune |= {"split": "", "seeds": [], "dev": {}}
        final = work / "train" / "checkpoint-9"
        with mock.patch.object(runs, "verify_rows"), mock.patch.object(runs, "latest_checkpoint", return_value=final):
            runs.drive_sft.local(rows=str(rows), **fine_tune)
            self.assertEqual(json.loads((work / "rows-pin.json").read_text())["path"], str(rows))
            with self.assertRaisesRegex(ValueError, r"holds steps run on the rows .*, not on .*other\.jsonl"):
                runs.drive_sft.local(rows=str(other), **fine_tune)
            runs.drive_sft.local(rows=str(rows), **fine_tune)
            # Nor does it return that fine-tune for another number of epochs.
            with self.assertRaisesRegex(ValueError, "holds a fine-tune of 1.0 epochs, not 2.0: use a new folder"):
                runs.drive_sft.local(rows=str(rows), **(fine_tune | {"epochs": 2.0}))
            # Nor does a rerun on four GPUs rewrite the recipe the fine-tune trained on.
            runs.drive_sft.local(rows=str(rows), **(fine_tune | {"train_gpus": 4}))
        runs.gpus.map.assert_not_called()
        # The rerun of a finished fine-tune trains and merges nothing again.
        self.assertEqual((runs.gpu.map.call_count, runs.cpu.spawn.call_count), (1, 1))
        # From the release, on one GPU: the recipe's model and batch, and the merge reads the release's pinned commit.
        self.assertEqual(
            runs.gpu.map.call_args.args[0], (["python", "scripts/training/sft.py", str(work / "recipe.yaml")],)
        )
        recipe = YAML(typ="safe").load(work / "recipe.yaml")
        self.assertEqual((recipe["model_name_or_path"], recipe["gradient_accumulation_steps"]), (runs.BASE_MODEL, 16))
        self.assertIn("--base_revision", runs.cpu.spawn.call_args.args[0])

    def test_a_fine_tune_runs_data_parallel_and_from_a_merged_fine_tune_into_which_it_merges(self):
        runs, folder = launcher(), Path(tempfile.mkdtemp())
        rows, start, work = folder / "rows.jsonl", folder / "pass-1" / "merged", folder / "pass-2"
        rows.write_text('{"messages": []}\n')
        fine_tune = {"recipe": str(RECIPE), "work": str(work), "rows": str(rows), "epochs": 0.5, "cocsim": "/c"}
        fine_tune |= {"menu": "/vol/menu.json", "split": "dev", "seeds": ["0"], "dev": {}, "train_gpus": 4}
        final = work / "train" / "checkpoint-9"
        with (
            mock.patch.object(runs, "verify_rows"),
            mock.patch.object(runs, "reject_placeholder_run"),
            mock.patch.object(runs, "latest_checkpoint", return_value=final),
        ):
            with self.assertRaisesRegex(ValueError, "no merge of a fine-tune wrote it"):
                runs.drive_sft.local(start=str(start), **fine_tune)
            self.assertFalse(work.exists())
            (start / MERGED_ADAPTER_CONFIG_DIR).mkdir(parents=True)
            runs.drive_sft.local(start=str(start), **fine_tune)
        # Four GPUs share the recipe's 16 accumulation steps, so an optimizer step still takes 16 rows.
        launch = ["torchrun", "--nproc_per_node=4", "scripts/training/sft.py", str(work / "recipe.yaml")]
        self.assertEqual(runs.gpus.map.call_args.args[0], (launch,))
        self.assertEqual(runs.gpu.map.call_count, 0)
        recipe = YAML(typ="safe").load(work / "recipe.yaml")
        self.assertEqual((recipe["model_name_or_path"], recipe["gradient_accumulation_steps"]), (str(start), 4))
        self.assertEqual((recipe["num_train_epochs"], recipe["output_dir"]), (0.5, str(work / "train")))
        self.assertNotIn("model_revision", recipe)
        # The adapter merges into the model it trained on, and its eval loads it on that model.
        merge = runs.cpu.spawn.call_args.args[0]
        self.assertEqual(merge[merge.index("--adapter_dir") + 1], str(final))
        self.assertNotIn("--base_revision", merge)
        argv = runs.gpu.remote.call_args.args[0]
        self.assertEqual(
            (argv[argv.index("--model") + 1], argv[argv.index("--adapter") + 1]), (str(start), str(final))
        )
        # A rerun resumes the adapter on the model it began on, or is refused.
        with (
            mock.patch.object(runs, "verify_rows"),
            mock.patch.object(runs, "reject_placeholder_run"),
            mock.patch.object(runs, "latest_checkpoint", return_value=final),
        ):
            runs.drive_sft.local(start=str(start), **fine_tune)
            with self.assertRaisesRegex(ValueError, r"holds a fine-tune trained on .*merged, not the release"):
                runs.drive_sft.local(start="", **fine_tune)
        with self.assertRaisesRegex(ValueError, "--train-gpus is 1 or 4"):
            runs.sft(str(work), str(rows), "/vol/menu.json", split="", train_gpus=2)

    def test_a_pass_runs_on_modal_alone_from_its_files_to_its_compare_dev_score_and_expert_rounds(self):
        runs, pass1 = launcher("workbench"), "/vol/cocsim/menu/pass1"
        menu, work = f"{pass1}/menu.json", f"{pass1}/warm-start"
        runs.conduct(pass1, f"{pass1}/rows.jsonl")
        bound = inspect.signature(runs.drive_pass.local).bind(*runs.drive_pass.remote.call_args.args).arguments
        self.assertEqual((bound["waits"], bound["teacher"]), ([f"{pass1}/rows.jsonl"], f"{pass1}/teacher.jsonl"))
        self.assertEqual((bound["symmetries"], bound["cut_limit"]), (list(range(8)), 0.1))
        sft = inspect.signature(runs.drive_sft.local).bind(**bound["fine_tune"]).arguments
        self.assertEqual((sft["rows"], sft["work"], sft["menu"], sft["start"]), (f"{work}/rows.jsonl", work, menu, ""))
        self.assertEqual((sft["train_gpus"], sft["epochs"], sft["split"], sft["dev"]), (4, 1.0, "", {}))
        # One compare per answer mode at seed 0, think's into compare/ and each other's into compare-MODE/, each
        # against the base's eval in that mode, saved once in the pass folder by a base command of the same flags.
        think, plan, capped = (build_parser().parse_args([*c, "--adapter", "/vol/a"][3:]) for c in bound["compares"])
        self.assertEqual(
            (think.menu, think.set, think.seed, think.adapter, think.model, think.answer_mode),
            (menu, ["heldout"], [0], "/vol/a", None, "think"),
        )
        self.assertEqual((think.output, plan.output), (Path(work) / "compare", Path(work) / "compare-plan"))
        self.assertEqual((plan.answer_mode, capped.answer_mode), ("plan", "cap1024"))
        self.assertEqual(capped.output, Path(work) / "compare-cap1024")
        saved = [Path(pass1) / "base" / f"heldout-{mode}-seed0" / "base.json" for mode in ("think", "plan", "cap1024")]
        self.assertEqual([c.base for c in (think, plan, capped)], saved)
        shared = ("menu", "set", "seed", "cocsim", "answer_mode", "max_new_tokens", "limit", "dry_run")
        for compare, base in zip(bound["compares"], bound["bases"], strict=True):
            run, saving = (build_parser().parse_args(argv[3:]) for argv in (compare, base))
            self.assertEqual((saving.step, saving.output), ("base", run.base))
            self.assertEqual([getattr(saving, key) for key in shared], [getattr(run, key) for key in shared])
        dev = inspect.signature(score_set).bind(None, f"{work}/merged", f"{work}/vllm", **bound["dev"]).arguments
        self.assertEqual((dev["menu"], dev["split"], dev["answers"]), (menu, "dev", 8))
        expert = inspect.signature(run_expert_rounds).bind(None, **bound["expert"]).arguments
        self.assertEqual((expert["work"], expert["rounds"], expert["train_gpus"]), (f"{work}-expert", 1, 4))
        # A run from a merged fine-tune: its compare loads the adapter on that model, and rounds 0 runs none.
        runs.conduct(
            f"{pass1}/../pass2",
            "/vol/DONE /vol/p1/merge.done",
            work="/vol/p2/cont",
            start="/vol/p1",
            rounds=0,
            answer_modes="think",
        )
        bound = inspect.signature(runs.drive_pass.local).bind(*runs.drive_pass.remote.call_args.args).arguments
        self.assertEqual(
            (bound["waits"], bound["fine_tune"]["start"], bound["expert"]),
            (["/vol/DONE", "/vol/p1/merge.done"], "/vol/p1", {}),
        )
        self.assertEqual([build_parser().parse_args(c[3:]).model for c in bound["compares"]], ["/vol/p1"])
        with self.assertRaisesRegex(ValueError, "--wait names no path"):
            runs.conduct(pass1, " ")
        with self.assertRaisesRegex(ValueError, "--start needs its own --work"):
            runs.conduct(f"{pass1}/../pass2", "/vol/DONE", start="/vol/p1")
        with self.assertRaisesRegex(ValueError, "names a mode twice"):
            runs.conduct(pass1, "/vol/DONE", answer_modes="think plan think")
        with self.assertRaisesRegex(ValueError, "--answer-modes must name think"):
            runs.conduct(pass1, "/vol/DONE", answer_modes="plan")
        self.assertEqual(runs.drive_pass.remote.call_count, 2)
        # Expert rounds a pass starts run as the expert entry point's would.
        entry = inspect.signature(runs.expert).parameters
        for name, parameter in inspect.signature(runs.expert_settings).parameters.items():
            if parameter.default is not inspect.Parameter.empty and name != "battle_seeds":
                self.assertEqual(parameter.default, entry[name].default, name)

    def test_a_pass_waits_for_its_files_then_runs_each_step_once_and_awaits_every_step_it_started(self):
        runs, folder = launcher("workbench"), Path(tempfile.mkdtemp())
        done, work = folder / "DONE", folder / "warm-start"
        rows, table = work / "rows.jsonl", work / "compare" / "comparison.txt"
        modes = {"think": "compare", "plan": "compare-plan"}
        saved = {mode: folder / "base" / f"heldout-{mode}-seed0" / "base.json" for mode in modes}
        asked = {"sets": "heldout", "seeds": "0"}
        bases = [
            runs.compare_argv(str(saved[mode]), "/vol/menu.json", "/c", mode, step="base", **asked) for mode in modes
        ]
        compares = [
            runs.compare_argv(str(work / name), "/vol/menu.json", "/c", mode, base=str(saved[mode]), **asked)
            for mode, name in modes.items()
        ]
        fine_tune = {"menu": "/vol/menu.json", "rows": str(rows), "work": str(work)}
        report = {"adapter": str(work / "train" / "checkpoint-9"), "eval": None, "merged": str(work / "merged")}
        failing, events, cut = set(), [], [0]

        def after_the_wait(*_, **__):
            self.assertTrue(done.exists(), "a step of the pass started before the files it waits for were there")
            events.append("step")
            return dict(report)

        def spawn(argv):
            # A base eval saves its file unless its mode is failing.
            self.assertTrue(done.exists(), "a base eval started before the files the pass waits for were there")
            events.append(argv[3])
            call = mock.Mock()
            if argv[3] == "base" and runs.get_flag(argv, "--answer_mode") in failing:
                call.get.side_effect = RuntimeError("the plan base eval failed")
            elif argv[3] == "base":
                Path(runs.get_flag(argv, "--output")).parent.mkdir(parents=True, exist_ok=True)
                Path(runs.get_flag(argv, "--output")).write_text("{}")
            else:
                # A compare leaves the adapter's answers, cut[0] of 10 of them cut by the answer budget.
                answers = [{"finish_reason": "length"}] * cut[0] + [{"finish_reason": "stop"}] * (10 - cut[0])
                Path(runs.get_flag(argv, "--output")).mkdir(parents=True, exist_ok=True)
                (Path(runs.get_flag(argv, "--output")) / "trained.json").write_text(json.dumps({"rows": answers}))
                call.get.side_effect = lambda: events.append(f"{runs.get_flag(argv, '--answer_mode')} ended")
            return call

        def round_after_the_compare(*_):
            events.append("expert")
            return mock.DEFAULT

        runs.build_rows.remote.side_effect = after_the_wait
        runs.drive_sft.remote.side_effect = after_the_wait
        runs.gpu.spawn.side_effect = spawn
        runs.drive_rounds.spawn.side_effect = round_after_the_compare
        expert = {"rounds": 1, "answer_mode": "think"}
        chain = (
            [str(done)],
            0,
            "/vol/teacher.jsonl",
            [0, 1],
            fine_tune,
            bases,
            compares,
            {"answers": 8},
            expert,
            0.1,
        )
        with (
            mock.patch.object(runs.time, "sleep", side_effect=lambda _: done.touch()) as slept,
            mock.patch.object(runs, "reject_placeholder_run"),
        ):
            result = runs.drive_pass.local(*chain)
            self.assertEqual(slept.call_count, 1)
            # The base evals start once the wait ends, before the rows and the fine-tune; the compares after them, and
            # the expert round once the compare in its answer mode has ended.
            self.assertEqual(
                events, ["base", "base", "step", "step", "run", "run", "think ended", "expert", "plan ended"]
            )
            runs.build_rows.remote.assert_called_once_with("/vol/teacher.jsonl", "/vol/menu.json", str(rows), [0, 1])
            runs.drive_sft.remote.assert_called_once_with(**fine_tune)
            # Each compare scores the adapter alone, on one H200, against the base eval saved after the wait.
            self.assertEqual(
                [call.args[0] for call in runs.gpu.spawn.call_args_list],
                [*bases, *([*compare, "--adapter", report["adapter"]] for compare in compares)],
            )
            runs.gpu_pair.spawn.assert_not_called()
            runs.drive_set.spawn.assert_called_once_with("score", report["merged"], str(work / "vllm"), {"answers": 8})
            runs.drive_rounds.spawn.assert_called_once_with("expert", expert | {"start": report["merged"]})
            self.assertEqual(set(result) - set(report), {"compare", "compare-plan", "dev", "expert"})
            # A rerun takes the rows, the base evals and the think table the volume holds, runs again the plan compare
            # whose table is missing, and raises a failed step once every step ends.
            rows.parent.mkdir(parents=True, exist_ok=True)
            rows_report(rows).write_text("{}")
            table.write_text("table")
            runs.drive_set.spawn.return_value.get.side_effect = RuntimeError("dev score failed")
            runs.drive_rounds.spawn.return_value.get.side_effect = RuntimeError("round 1 failed")
            with self.assertRaisesRegex(RuntimeError, r"'dev': .*dev score failed.*'expert': .*round 1 failed"):
                runs.drive_pass.local(*chain)
            self.assertEqual(runs.gpu.spawn.call_args.args[0], [*compares[1], "--adapter", report["adapter"]])
            self.assertEqual(runs.gpu.spawn.call_count, 5)
            # A base eval that fails leaves its compare to score the base beside the adapter, on two H200s.
            saved["plan"].unlink()
            failing.add("plan")
            runs.drive_set.spawn.return_value.get.side_effect = None
            runs.drive_rounds.spawn.return_value.get.side_effect = None
            with self.assertRaisesRegex(RuntimeError, r"'base heldout-plan-seed0': .*the plan base eval failed"):
                runs.drive_pass.local(*chain)
            runs.gpu_pair.spawn.assert_called_once_with([*compares[1], "--adapter", report["adapter"]])
            # A fine-tune whose think answers run past the budget more often than the cut limit holds the round.
            (work / "compare" / "trained.json").write_text(json.dumps({"rows": [{"finish_reason": "length"}] * 2}))
            failing.clear()
            with self.assertRaisesRegex(
                RuntimeError,
                r"'expert': .held: 100% of the fine-tune's answers in .*compare ran past the answer budget, "
                r"more than --cut-limit 10%",
            ):
                runs.drive_pass.local(*chain)
            # So does a missing compare in the round's answer mode.
            (work / "compare" / "trained.json").unlink()
            with self.assertRaisesRegex(RuntimeError, r"'expert': .held: no think compare left"):
                runs.drive_pass.local(*chain)
        self.assertEqual(runs.build_rows.remote.call_count, 1)
        self.assertEqual((runs.drive_sft.remote.call_count, runs.drive_set.spawn.return_value.get.call_count), (5, 5))
        self.assertEqual(
            (runs.drive_rounds.spawn.call_count, runs.drive_rounds.spawn.return_value.get.call_count), (3, 3)
        )
        # A command in an answer mode the eval refuses stops the pass before it waits.
        late, slept = folder / "late", mock.Mock(side_effect=AssertionError("the pass waited"))
        wrong = [runs.compare_argv(str(work / "compare-cap0"), "/vol/menu.json", "/c", "cap0", **asked)]
        with mock.patch.object(runs.time, "sleep", slept), self.assertRaisesRegex(ValueError, "answer mode 'cap0'"):
            runs.drive_pass.local([str(late)], 0, "/vol/teacher.jsonl", [0], fine_tune, [], wrong, {}, {})

    def test_a_pass_starts_only_once_every_file_it_waits_for_has_stopped_changing(self):
        runs, folder = launcher("workbench"), Path(tempfile.mkdtemp())
        menu, rows = folder / "menu.json", folder / "rows.jsonl"
        clock, minute = [0.0], iter(range(10))

        def a_minute_passes(_):
            # Minute 0: the menu lands. Minute 1: the rows land. Minute 2: the menu is uploaded again, larger.
            clock[0] += 60
            step = next(minute)
            if step < 3:
                ((menu, rows, menu)[step]).write_text("x" * (step + 1))

        with (
            mock.patch.object(runs.time, "sleep", side_effect=a_minute_passes) as slept,
            mock.patch.object(runs.time, "monotonic", side_effect=lambda: clock[0]),
        ):
            runs.wait_for([str(menu), str(rows)], 180)
            # Both are whole from minute 3, after the second upload, and unchanged for 180 s from then.
            self.assertEqual((slept.call_count, clock[0]), (6, 360.0))
            runs.wait_for([str(menu), str(rows)], 0)
            self.assertEqual(slept.call_count, 6)


if __name__ == "__main__":
    unittest.main()
