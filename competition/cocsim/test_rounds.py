import json
import tempfile
import unittest
from pathlib import Path

from ruamel.yaml import YAML

from halo.checkpoint.format import MERGED_ADAPTER_CONFIG_DIR

from .rounds import (
    PROMPT_TOKENS,
    Round,
    latest_checkpoint,
    merge_samples,
    pin_folder,
    reject_other_epochs,
    rescore_set,
    round_recipe,
    run_expert_rounds,
    run_rounds,
    score_set,
    set_stem,
    split_requests,
    verify_prompt_lengths,
)
from .tables import HERE


def menu_file(name):
    """A menu file named ``name``: the rounds read nothing of it but its sha256."""
    path = Path(tempfile.mkdtemp()) / "menu.json"
    path.write_text(json.dumps({"format": 1, "name": name, "loadouts": []}))
    return str(path)


MENU = menu_file("test")


def checkpoint(folder, step, max_steps, state=True):
    path = Path(folder) / f"checkpoint-{step}"
    path.mkdir(parents=True)
    if state:
        (path / "trainer_state.json").write_text(json.dumps({"global_step": step, "max_steps": max_steps}))
    return path


def merged_model(folder):
    """``folder`` as Halo's merge leaves a model: with the adapter config it folded in."""
    (Path(folder) / MERGED_ADAPTER_CONFIG_DIR).mkdir(parents=True)
    return folder


def requested(rows, answer_mode="think", tokens=100):
    request = {"answer_mode": answer_mode, "prompt_token_ids": [0] * tokens}
    return "".join(json.dumps({"row": row, **request}) + "\n" for row in rows)


def writing_requests(run, tokens=100):
    """``run`` that also writes what a ``grpo requests`` step would: three requests of ``tokens`` prompt tokens."""

    def step(kind, argv):
        if argv[2:3] == ["competition.cocsim.grpo"] and "requests" in argv:
            Path(argv[argv.index("--out") + 1]).write_text(requested(range(3), tokens=tokens))
        return run(kind, argv)

    return step


def drawn(path, rows):
    """What sample.py writes for ``rows``: one line of answers each, and stats of 120 tokens a row at a row a
    second."""
    Path(path).write_text("".join(json.dumps({"row": row, "answers": []}) + "\n" for row in rows))
    stats = {"rows": len(rows), "tokens": 120 * len(rows), "seconds": len(rows), "in_flight": 64}
    Path(path).with_suffix(".stats.json").write_text(json.dumps(stats))


def grpo_menus(argvs):
    """What each grpo step in ``argvs`` holds around its model: ``--model`` before it, ``--menu`` and the menu after."""
    return {(argv[3], *argv[5:7]) for argv in argvs if argv[2:3] == ["competition.cocsim.grpo"]}


def expert_steps(ran, kept, longest=9000):
    """A ``run`` for expert rounds that records each step and writes what it would: five requests (the pool's or a
    set's), answers to a shard's requests, a final checkpoint, round k's ``kept[k]`` rows with a summary (its longest
    kept row ``longest`` tokens), a dev score."""

    def out(argv):
        return Path(argv[argv.index("--out") + 1])

    def run(kind, *argvs):
        for argv in argvs:
            ran.append((kind, argv))
            if argv[-2] == "scripts/training/sft.py":
                checkpoint(YAML(typ="safe").load(Path(argv[-1]))["output_dir"], 2, 2)
            elif argv[1] == "competition/cocsim/sample.py":
                lines = Path(argv[argv.index("--requests") + 1]).read_text().splitlines()
                drawn(out(argv), [json.loads(line)["row"] for line in lines])
            elif "requests" in argv:
                out(argv).write_text(requested(range(5), argv[argv.index("--answer_mode") + 1]))
            elif "best" in argv:
                k = int(out(argv).parent.name.removeprefix("round-"))
                out(argv).write_text("".join(kept[k]))
                summary = {"answers": 4, "legal": 0.5, "tokens": 400, "longest": longest, "by_row": []}
                Path(argv[argv.index("--summary") + 1]).write_text(json.dumps(summary))
            elif argv[2] == "competition.cocsim.grpo" and "score" in argv:
                out(argv).write_text(json.dumps({"summary": {"legal": 0.25}}))

    return run


class RoundsTest(unittest.TestCase):
    def test_the_final_adapter_is_the_newest_complete_checkpoint(self):
        folder = tempfile.mkdtemp()
        checkpoint(folder, 9, 20)
        final = checkpoint(folder, 20, 20)
        checkpoint(folder, 25, 20, state=False)
        self.assertEqual(latest_checkpoint(folder), final)

    def test_a_run_that_ended_short_is_refused(self):
        folder = tempfile.mkdtemp()
        checkpoint(folder, 10, 20)
        with self.assertRaisesRegex(RuntimeError, "ended short"):
            latest_checkpoint(folder)
        with self.assertRaisesRegex(FileNotFoundError, "no complete checkpoint"):
            latest_checkpoint(tempfile.mkdtemp())

    def test_a_fine_tune_begun_or_finished_is_refused_another_number_of_epochs(self):
        folder = Path(tempfile.mkdtemp())
        asked = folder / "asked.yaml"
        asked.write_text("num_train_epochs: 2.0\n")
        reject_other_epochs(folder, asked, 1.0)
        (folder / "recipe.yaml").write_text("num_train_epochs: 2.0\n")
        (folder / "train" / "checkpoint-3").mkdir(parents=True)
        # Epochs 0 asks for the recipe's.
        reject_other_epochs(folder, asked, 0)
        with self.assertRaisesRegex(ValueError, "holds a fine-tune of 2.0 epochs, not 1.0: use a new folder"):
            reject_other_epochs(folder, asked, 1.0)
        (folder / "train" / "checkpoint-3").rmdir()
        (folder / "train.done").touch()
        (folder / "recipe.yaml").write_text("num_train_epochs: 1.0\n")
        reject_other_epochs(folder, asked, 1)
        with self.assertRaisesRegex(ValueError, "holds a fine-tune of 1.0 epochs, not 2.0"):
            reject_other_epochs(folder, asked, 0)

    def test_a_round_recipe_retargets_the_shipped_one(self):
        out = Path(tempfile.mkdtemp()) / "recipe.yaml"
        recipe = HERE / "recipes" / "offline-grpo-inkling2-mini.yaml"
        round_recipe(recipe, "/data/round-1/merged", "/data/round-2/groups.jsonl", "/data/round-2/train", 2, out)
        config, shipped = YAML(typ="safe").load(out), YAML(typ="safe").load(recipe)
        self.assertEqual(
            {k: config[k] for k in ("model_name_or_path", "dataset", "output_dir", "seed")},
            {
                "model_name_or_path": "/data/round-1/merged",
                "dataset": ["/data/round-2/groups.jsonl"],
                "output_dir": "/data/round-2/train",
                "seed": 2,
            },
        )
        self.assertNotIn("model_revision", config)
        self.assertIs(config["resume_from_checkpoint"], True)
        changed = {"model_name_or_path", "dataset", "output_dir", "seed", "resume_from_checkpoint"}
        self.assertEqual(
            {k: v for k, v in config.items() if k not in changed},
            {k: v for k, v in shipped.items() if k not in changed},
        )

    def test_rounds_chain_each_model_into_the_next_and_a_rerun_redoes_only_unfinished_steps(self):
        work = Path(tempfile.mkdtemp())
        start = work / "sft-merged"
        merged_model(start)
        ran = []

        def run(kind, argv):
            ran.append((kind, argv))
            if argv[1] == "scripts/training/grpo/offline.py":
                train = YAML(typ="safe").load(Path(argv[2]))["output_dir"]
                checkpoint(train, 4, 4)

        settings = {
            "start": str(start),
            "recipe": HERE / "recipes" / "offline-grpo-inkling2-mini.yaml",
            "work": work,
            "menu": MENU,
            "rounds": 2,
            "rows": 3,
            "group": 8,
            "seed": 5,
            "cocsim": "/data/cocsim",
            "battle_seeds": [0],
            "dev_answers": 0,
        }
        self.assertEqual(run_rounds(writing_requests(run), **settings), Round(work, 2).merged)
        steps = [(kind, argv[2] if argv[1] == "-m" else argv[1]) for kind, argv in ran]
        one = [
            ("cpu", "competition.cocsim.grpo"),
            ("sample", "competition/cocsim/sample.py"),
            ("cpu", "competition.cocsim.grpo"),
            ("gpu", "scripts/training/grpo/offline.py"),
            ("cpu", "scripts/after_training/merge_peft_adapters.py"),
        ]
        self.assertEqual(steps, one + one)
        self.assertEqual(grpo_menus(argv for _, argv in ran), {("--model", "--menu", MENU)})
        r1, r2 = Round(work, 1), Round(work, 2)
        self.assertEqual(ran[5][1][4], str(r1.merged))
        self.assertEqual(ran[6][1][2:4], ["--serve", str(r1.merged)])
        cap = YAML(typ="safe").load(settings["recipe"])["max_completion_length"]
        self.assertEqual(ran[1][1][-2:], ["--max_tokens", str(cap)])
        self.assertIn("--start 3 --seed 5", " ".join(ran[5][1]))
        self.assertEqual(YAML(typ="safe").load(r2.recipe)["model_name_or_path"], str(r1.merged))
        merge = ran[4][1]
        self.assertEqual(
            merge[2:], ["--streaming", "--adapter_dir", str(r1.train / "checkpoint-4"), "--output_dir", str(r1.merged)]
        )
        ran.clear()
        (r2.dir / "merge.done").unlink()
        run_rounds(writing_requests(run), **settings)
        self.assertEqual([argv[1] for _, argv in ran], ["scripts/after_training/merge_peft_adapters.py"])

    def test_a_rescore_plays_the_drawn_answers_again_under_another_cocsim_once(self):
        folder = Path(tempfile.mkdtemp())
        ran = []
        drawn = {"split": "dev", "answers": 8, "cap": 3072, "seed": 0, "cocsim": "/old/cocsim", "battle_seeds": []}
        score_set(lambda kind, argv: ran.append(argv), "/m", folder, menu=MENU, **drawn)
        self.assertEqual(grpo_menus(ran), {("--model", "--menu", MENU)})
        again = {"split": "dev", "cocsim": "/new/cocsim", "battle_seeds": [0, 1], "name": "new"}
        out = rescore_set(lambda kind, argv: ran.append((kind, argv)), "/m", folder, menu=MENU, **again)
        self.assertEqual(out, folder / "dev-score-new.json")
        kind, argv = ran[3]
        self.assertEqual(kind, "cpu")
        grpo = ["python", "-m", "competition.cocsim.grpo", "--model", "/m", "--menu", MENU, "--out"]
        self.assertEqual(argv[:8], grpo)
        self.assertEqual(argv[8:], [str(out), *ran[2][9:-1], "/new/cocsim", "--battle_seeds", "0", "1"])
        self.assertEqual(ran[2][-1], "/old/cocsim")
        rescore_set(lambda kind, argv: ran.append((kind, argv)), "/m", folder, menu=MENU, **again)
        self.assertEqual(len(ran), 4)
        self.assertTrue((folder / "dev-score-new.done").is_file())

    def test_a_folder_holds_its_steps_to_the_menu_file_they_ran_on(self):
        folder, ran = Path(tempfile.mkdtemp()) / "vllm", []
        drawn = {"split": "dev", "answers": 8, "cap": 3072, "seed": 0, "cocsim": "/c", "battle_seeds": []}
        score_set(lambda kind, argv: ran.append(argv), "/m", folder, menu=MENU, **drawn)
        self.assertEqual(json.loads((folder / "menu-pin.json").read_text())["path"], MENU)
        other = menu_file("other")
        with self.assertRaisesRegex(ValueError, "holds steps run on the menu .*: use a new folder"):
            score_set(lambda kind, argv: ran.append(argv), "/m", folder, menu=other, **drawn)
        with self.assertRaisesRegex(ValueError, "holds steps run on the menu"):
            rescore_set(
                lambda *_: ran.append(_), "/m", folder, menu=other, split="dev", cocsim="/c", battle_seeds=[], name="n"
            )
        # The same bytes under another path are the same menu; one whose prompt shows another example is not.
        again = Path(tempfile.mkdtemp()) / "copy.json"
        again.write_text(Path(MENU).read_text())
        score_set(lambda kind, argv: ran.append(argv), "/m", folder, menu=str(again), **drawn)
        self.assertEqual(len(ran), 3)
        again.write_text(json.dumps(json.loads(Path(MENU).read_text()) | {"example": {"base": "b"}}))
        with self.assertRaisesRegex(ValueError, "holds steps run on the menu"):
            score_set(lambda kind, argv: ran.append(argv), "/m", folder, menu=str(again), **drawn)
        # A folder whose steps ran before it recorded its input is refused, not adopted.
        old = Path(tempfile.mkdtemp())
        (old / "round-1").mkdir()
        (old / "round-1" / "best.done").write_text("")
        with self.assertRaisesRegex(ValueError, r"holds round-1/best\.done of a run that recorded no menu"):
            score_set(lambda kind, argv: ran.append(argv), "/m", old, menu=MENU, **drawn)
        checkpoint(old / "sft" / "train", 3, 3)
        with self.assertRaisesRegex(ValueError, r"holds train/checkpoint-3 of a run that recorded no rows"):
            pin_folder(old / "sft", "rows", MENU)
        self.assertEqual((len(ran), list(old.rglob("*-pin.json"))), (3, []))
        # A pin an earlier harness wrote held only the menu's digest, which leaves the example out.
        earlier = Path(tempfile.mkdtemp())
        (earlier / "menu-pin.json").write_text(json.dumps({"menu": MENU, "digest": "0" * 64}))
        with self.assertRaisesRegex(
            ValueError, "pinned by an earlier harness, to a menu digest only: use a new folder"
        ):
            score_set(lambda kind, argv: ran.append(argv), "/m", earlier, menu=MENU, **drawn)
        self.assertEqual(len(ran), 3)

    def test_a_round_refuses_prompts_past_the_recipes_max_prompt_length_before_sampling(self):
        work = Path(tempfile.mkdtemp())
        start = work / "sft-merged"
        merged_model(start)
        ran = []
        recipe = HERE / "recipes" / "offline-grpo-inkling2-mini.yaml"
        limit = YAML(typ="safe").load(recipe)["max_prompt_length"]
        settings = {"start": str(start), "recipe": recipe, "work": work, "rounds": 1, "rows": 3, "group": 8, "seed": 5}
        settings |= {"menu": MENU, "cocsim": "/c", "battle_seeds": [], "dev_answers": 0}
        run = writing_requests(lambda kind, argv: ran.append(argv), tokens=limit + 1)
        with self.assertRaisesRegex(
            ValueError, f"a prompt of {limit + 1} tokens, past the recipe's max_prompt_length"
        ):
            run_rounds(run, **settings)
        self.assertEqual(len(ran), 1)
        requests = work / "at-the-limit.jsonl"
        requests.write_text(requested(range(3), tokens=limit))
        verify_prompt_lengths(requests, limit)

    def test_a_round_rewrites_its_recipe_until_it_has_trained(self):
        work = Path(tempfile.mkdtemp())
        start = work / "sft-merged"
        merged_model(start)
        fail = [True]

        def run(kind, argv):
            if argv[1] == "scripts/training/grpo/offline.py":
                if fail[0]:
                    raise RuntimeError("the train step failed")
                checkpoint(YAML(typ="safe").load(Path(argv[2]))["output_dir"], 4, 4)

        def edited(rate):
            config = YAML(typ="safe").load(HERE / "recipes" / "offline-grpo-inkling2-mini.yaml")
            config["learning_rate"] = rate
            path = work / f"recipe-{rate}.yaml"
            YAML(typ="safe").dump(config, path)
            return path

        settings = {"start": str(start), "work": work, "rounds": 1, "rows": 3, "group": 8, "seed": 5}
        settings |= {"menu": MENU, "cocsim": "/c", "battle_seeds": [], "dev_answers": 0}
        r = Round(work, 1)
        with self.assertRaisesRegex(RuntimeError, "train step failed"):
            run_rounds(writing_requests(run), recipe=edited(1e-6), **settings)
        fail[0] = False
        run_rounds(writing_requests(run), recipe=edited(2e-6), **settings)
        self.assertEqual(YAML(typ="safe").load(r.recipe)["learning_rate"], 2e-6)
        (r.dir / "merge.done").unlink()
        run_rounds(writing_requests(run), recipe=edited(3e-6), **settings)
        self.assertEqual(YAML(typ="safe").load(r.recipe)["learning_rate"], 2e-6)

    def test_a_round_scores_its_model_on_dev_through_vllm(self):
        work = Path(tempfile.mkdtemp())
        start = work / "sft-merged"
        merged_model(start)
        ran = []

        def run(kind, argv):
            ran.append((kind, argv))
            if argv[1] == "scripts/training/grpo/offline.py":
                checkpoint(YAML(typ="safe").load(Path(argv[2]))["output_dir"], 4, 4)

        recipe = HERE / "recipes" / "offline-grpo-inkling2-mini.yaml"
        settings = {"recipe": recipe, "work": work, "rounds": 1, "rows": 3, "group": 8, "seed": 5}
        played = {"cocsim": "/c", "battle_seeds": [0], "dev_answers": 4}
        run_rounds(writing_requests(run), start=str(start), menu=MENU, **played, **settings)
        r, cap = Round(work, 1), str(YAML(typ="safe").load(recipe)["max_completion_length"])
        requests, sampled, scored = (argv for _, argv in ran[-3:])
        self.assertEqual([kind for kind, _ in ran[-3:]], ["cpu", "sample", "cpu"])
        self.assertEqual(requests[3:7], ["--model", str(r.merged), "--menu", MENU])
        dev_requests = ["--out", str(r.dir / "dev-requests.jsonl"), "requests", "--set", "dev", "--seed", "5"]
        dev_requests += ["--answer_mode", "think"]
        self.assertEqual(requests[7:], dev_requests)
        self.assertEqual(sampled[3], str(r.merged))
        self.assertEqual(sampled[-4:], ["--n", "4", "--max_tokens", cap])
        self.assertEqual(
            scored[3:10], ["--model", str(r.merged), "--menu", MENU, "--out", str(r.dir / "dev-score.json"), "score"]
        )
        self.assertEqual(scored[-2:], ["--battle_seeds", "0"])

    def test_expert_rounds_fine_tune_each_model_on_every_rounds_best_answers_so_far(self):
        work = Path(tempfile.mkdtemp())
        start = work / "base"
        merged_model(start)
        ran = []
        run = expert_steps(ran, {1: ['{"r": 1}\n'], 2: [], 3: ['{"r": 3}\n', '{"r": 3.5}\n']})

        recipe = HERE / "recipes" / "sft-inkling2-mini.yaml"
        settings = {"recipe": recipe, "work": work, "first": 1, "rounds": 3, "answers": 32, "keep": 2, "cap": 3072}
        settings |= {"in_flight": 16, "shards": 2, "workers": 8, "train_gpus": 4, "seed": 5, "cocsim": "/c"}
        settings |= {"menu": MENU, "battle_seeds": [0, 1], "dev_answers": 8}
        self.assertEqual(run_expert_rounds(run, start=str(start), **settings), Round(work, 3).merged)
        rounds = [Round(work, k) for k in (1, 2, 3)]
        self.assertEqual(
            [r.training.read_text() for r in rounds], ['{"r": 1}\n', '{"r": 1}\n', '{"r": 1}\n{"r": 3}\n{"r": 3.5}\n']
        )
        for k, r in enumerate(rounds, 1):
            config = YAML(typ="safe").load(r.recipe)
            sampled_from = start if k == 1 else rounds[k - 2].merged
            self.assertEqual(config["model_name_or_path"], str(sampled_from))
            self.assertNotIn("model_revision", config)
            fields = (
                "dataset",
                "output_dir",
                "seed",
                "num_train_epochs",
                "eval_strategy",
                "gradient_accumulation_steps",
                "max_length",
            )
            expected = [[str(r.training)], str(r.train), 5 + k, 1.0, "no", 4, PROMPT_TOKENS + 3072]
            self.assertEqual([config[f] for f in fields], expected)
            self.assertNotIn("test_size", config)
            report = json.loads(r.report.read_text())
            self.assertEqual((report["round"], report["sampled_from"], report["legal"]), (k, str(sampled_from), 0.5))
            self.assertEqual((report["dev"], report["trained_rows"]), ({"legal": 0.25}, [1, 1, 3][k - 1]))
            # Two shards of two and three rows ran at once: the step took the slower one's 3 s for all 600 tokens.
            self.assertEqual((report["tokens_per_second"], report["decode_seconds"]), (200, 3))
            self.assertEqual(report["shard_seconds"], [2, 3])
            self.assertEqual([json.loads(line)["row"] for line in r.samples.read_text().splitlines()], list(range(5)))
            self.assertEqual(set(report["seconds"]), {"requests", "samples", "best"})
        argvs = [argv for _, argv in ran]
        self.assertEqual(grpo_menus(argvs), {("--model", "--menu", MENU)})
        requests = [a for a in argvs if "requests" in a and "--bases" in a]
        self.assertEqual([a[a.index("--seed") + 1] for a in requests], ["6", "7", "8"])
        sampled = [(kind, a) for kind, a in ran if a[1] == "competition/cocsim/sample.py" and "--bases" not in a]
        pool = [a for kind, a in sampled if a[a.index("--n") + 1] == "32"]
        self.assertEqual(len(pool), 6)
        self.assertEqual({kind for kind, _ in sampled}, {"sample"})
        self.assertEqual(
            [a[3] for a in pool], [str(start)] * 2 + [str(rounds[0].merged)] * 2 + [str(rounds[1].merged)] * 2
        )
        shards = [
            (rounds[0].dir / f"requests-{i}-of-2.jsonl", rounds[0].dir / f"samples-{i}-of-2.jsonl") for i in (0, 1)
        ]
        for argv, (part, out) in zip(pool[:2], shards, strict=True):
            self.assertEqual(argv[4:], ["--requests", str(part), "--out", str(out), "--n", "32", "--max_tokens", "3072"]
                             + ["--workers", "16"])  # fmt: skip
        self.assertEqual([part.read_text() for part, _ in shards], [requested(range(2)), requested(range(2, 5))])
        trained = [(kind, a) for kind, a in ran if "scripts/training/sft.py" in a]
        self.assertEqual(
            trained,
            [("gpus", ["torchrun", "--nproc_per_node=4", "scripts/training/sft.py", str(r.recipe)]) for r in rounds],
        )
        best = next(a for a in argvs if "best" in a)
        self.assertEqual(
            best[best.index("--keep") :],
            ["--keep", "2", "--summary", str(rounds[0].dir / "best-summary.json"), "--workers", "8"]
            + ["--battle_seeds", "0", "1"],
        )
        dev = [a for a in argvs if "--set" in a]
        self.assertEqual([a[a.index("--seed") + 1] for a in dev], ["5", "5", "5"])
        ran.clear()
        (rounds[2].dir / "merge.done").unlink()
        rounds[2].report.unlink()
        run_expert_rounds(run, start=str(start), **settings)
        self.assertEqual([argv[1] for _, argv in ran], ["scripts/after_training/merge_peft_adapters.py"])
        self.assertEqual(set(json.loads(rounds[2].report.read_text())["seconds"]), {"requests", "samples", "best"})

    def test_expert_rounds_continue_from_another_model_on_the_earlier_rounds_rows(self):
        work = Path(tempfile.mkdtemp())
        base, warm = work / "base", work / "warm"
        merged_model(base)
        merged_model(warm)
        ran = []
        run = expert_steps(ran, {1: ['{"r": 1}\n'], 2: ['{"r": 2}\n'], 3: ['{"r": 3}\n']})
        settings = {"recipe": HERE / "recipes" / "sft-inkling2-mini.yaml", "work": work, "answers": 32, "keep": 2}
        settings |= {
            "cap": 3072,
            "in_flight": 8,
            "shards": 1,
            "workers": 8,
            "train_gpus": 1,
            "seed": 5,
            "cocsim": "/c",
        }
        settings |= {"menu": MENU, "battle_seeds": [], "dev_answers": 8}
        with self.assertRaisesRegex(FileNotFoundError, "round 2 trains on the rows rounds 1-1 kept, missing"):
            run_expert_rounds(run, start=str(warm), first=2, rounds=3, **settings)
        self.assertEqual(ran, [])
        run_expert_rounds(run, start=str(base), first=1, rounds=1, **settings)
        ran.clear()
        self.assertEqual(run_expert_rounds(run, start=str(warm), first=2, rounds=3, **settings), Round(work, 3).merged)
        r1, r2, r3 = (Round(work, k) for k in (1, 2, 3))
        self.assertEqual(
            [(kind, argv[:2]) for kind, argv in ran if "scripts/training/sft.py" in argv],
            [("gpu", ["python", "scripts/training/sft.py"])] * 2,
        )
        self.assertEqual(YAML(typ="safe").load(r2.recipe)["gradient_accumulation_steps"], 16)
        with self.assertRaisesRegex(ValueError, "3 GPUs cannot share the recipe's 16 accumulation steps evenly"):
            run_expert_rounds(run, start=str(warm), first=2, rounds=3, **(settings | {"train_gpus": 3}))
        first_sample = next(argv for _, argv in ran if argv[1] == "competition/cocsim/sample.py")
        self.assertEqual(first_sample[2:4], ["--serve", str(warm)])
        self.assertEqual(YAML(typ="safe").load(r2.recipe)["model_name_or_path"], str(warm))
        self.assertEqual(YAML(typ="safe").load(r3.recipe)["model_name_or_path"], str(r2.merged))
        self.assertEqual(r2.training.read_text(), '{"r": 1}\n{"r": 2}\n')
        self.assertEqual(r3.training.read_text(), '{"r": 1}\n{"r": 2}\n{"r": 3}\n')
        self.assertFalse(any(str(r1.dir) in " ".join(argv) for _, argv in ran))
        self.assertEqual(json.loads(r2.report.read_text())["sampled_from"], str(warm))

    def test_a_round_draws_and_scores_in_its_answer_mode_and_refuses_another_on_rerun(self):
        work = Path(tempfile.mkdtemp())
        base, warm = work / "base", work / "warm"
        merged_model(base)
        merged_model(warm)
        ran = []
        run = expert_steps(ran, {1: ['{"r": 1}\n'], 2: ['{"r": 2}\n']})
        settings = {"recipe": HERE / "recipes" / "sft-inkling2-mini.yaml", "work": work, "answers": 32, "keep": 2}
        settings |= {
            "cap": 3072,
            "in_flight": 8,
            "shards": 2,
            "workers": 8,
            "train_gpus": 1,
            "seed": 5,
            "cocsim": "/c",
        }
        settings |= {"menu": MENU, "battle_seeds": [], "dev_answers": 8}
        run_expert_rounds(run, start=str(base), first=1, rounds=1, **settings)
        ran.clear()
        run_expert_rounds(run, start=str(warm), first=2, rounds=2, answer_mode="plan", **settings)
        r2 = Round(work, 2)
        grpo = [argv for _, argv in ran if argv[2] == "competition.cocsim.grpo"]
        asked = [argv[argv.index("--answer_mode") + 1] for argv in grpo if "requests" in argv]
        self.assertEqual(asked, ["plan", "plan"])
        self.assertEqual(
            sorted(p.name for p in r2.dir.glob("dev*.jsonl")), ["dev-plan-requests.jsonl", "dev-plan-samples.jsonl"]
        )
        report = json.loads(r2.report.read_text())
        self.assertEqual((report["answer_mode"], report["dev"]), ("plan", {"legal": 0.25}))
        self.assertTrue((r2.dir / "dev-plan-score.done").is_file())
        self.assertEqual(r2.training.read_text(), '{"r": 1}\n{"r": 2}\n')
        (r2.dir / "samples.done").unlink()
        ran.clear()
        with self.assertRaisesRegex(ValueError, "asks for plan answers, not think"):
            run_expert_rounds(run, start=str(warm), first=2, rounds=2, **settings)
        self.assertEqual(ran, [])

    def test_each_answer_mode_keeps_its_set_files_apart(self):
        self.assertEqual((set_stem("dev", "think"), set_stem("dev", "cap256")), ("dev", "dev-cap256"))
        folder = Path(tempfile.mkdtemp())
        ran = []
        drawn = {"split": "dev", "answers": 8, "cap": 3072, "seed": 0, "cocsim": "/c", "battle_seeds": []}
        out = score_set(lambda kind, argv: ran.append(argv), "/m", folder, menu=MENU, **drawn, answer_mode="plan")
        self.assertEqual(out, folder / "dev-plan-score.json")
        self.assertEqual(ran[0][3:7], ["--model", "/m", "--menu", MENU])
        self.assertEqual(ran[0][7:], ["--out", str(folder / "dev-plan-requests.jsonl"), "requests", "--set", "dev"]
                         + ["--seed", "0", "--answer_mode", "plan"])  # fmt: skip
        self.assertEqual(ran[1][4:6], ["--requests", str(folder / "dev-plan-requests.jsonl")])
        self.assertEqual(
            sorted(p.name for p in folder.glob("*.done")),
            [f"dev-plan-{s}.done" for s in ("requests", "samples", "score")],
        )
        again = {"split": "dev", "cocsim": "/c2", "battle_seeds": [], "name": "c2", "answer_mode": "plan"}
        self.assertEqual(
            rescore_set(lambda kind, argv: ran.append(argv), "/m", folder, menu=MENU, **again),
            folder / "dev-plan-score-c2.json",
        )
        self.assertEqual(ran[3][ran[3].index("--requests") + 1], str(folder / "dev-plan-requests.jsonl"))

    def test_expert_rounds_with_nothing_kept_stop_before_training(self):
        work = Path(tempfile.mkdtemp())
        start = work / "base"
        merged_model(start)
        ran = []
        settings = {"recipe": HERE / "recipes" / "sft-inkling2-mini.yaml", "work": work, "first": 1, "rounds": 1}
        settings["answers"] = 4
        settings |= {"keep": 2, "cap": 3072, "in_flight": 8, "shards": 1, "workers": 1, "train_gpus": 1, "seed": 0}
        settings |= {"menu": MENU, "cocsim": "/c", "battle_seeds": [], "dev_answers": 0}
        with self.assertRaisesRegex(ValueError, "no legal answer of rounds 1-1 scored above 0"):
            run_expert_rounds(expert_steps(ran, {1: []}), start=str(start), **settings)
        self.assertFalse(any("scripts/training/sft.py" in argv for _, argv in ran))

    def test_expert_rounds_refuse_a_kept_row_past_the_fine_tunes_max_length_before_sampling_for_it(self):
        start = Path(tempfile.mkdtemp()) / "base"
        merged_model(start)
        settings = {"recipe": HERE / "recipes" / "sft-inkling2-mini.yaml", "first": 1, "rounds": 1, "answers": 4}
        settings |= {"keep": 2, "in_flight": 8, "shards": 1, "workers": 1, "train_gpus": 1, "seed": 0}
        settings |= {"menu": MENU, "cocsim": "/c", "battle_seeds": [], "dev_answers": 0}
        kept, cap = {1: ['{"r": 1}\n'], 2: ['{"r": 2}\n']}, 3072
        # A row of max_length tokens trains; one token more, which Halo would drop, stops the round before training.
        for longest in (PROMPT_TOKENS + cap, PROMPT_TOKENS + cap + 1):
            ran, work = [], Path(tempfile.mkdtemp())
            run = expert_steps(ran, kept, longest=longest)
            if longest > PROMPT_TOKENS + cap:
                with self.assertRaisesRegex(ValueError, f"a row of {longest} tokens, past max_length {longest - 1}"):
                    run_expert_rounds(run, start=str(start), work=work, cap=cap, **settings)
            else:
                run_expert_rounds(run, start=str(start), work=work, cap=cap, **settings)
            trained = [argv for _, argv in ran if "scripts/training/sft.py" in argv]
            self.assertEqual(len(trained), int(longest == PROMPT_TOKENS + cap))
        # Round 1, drawn at an 8,192-token cap, does not fit round 2's fine-tune at 3,072: refused before it samples.
        ran, work, drawn = [], Path(tempfile.mkdtemp()), PROMPT_TOKENS + 8192
        run_expert_rounds(expert_steps(ran, kept, longest=drawn), start=str(start), work=work, cap=8192, **settings)
        ran.clear()
        later = settings | {"first": 2, "rounds": 2}
        with self.assertRaisesRegex(ValueError, rf"round-1/best\.jsonl holds a row of {drawn} tokens"):
            run_expert_rounds(expert_steps(ran, kept, longest=drawn), start=str(start), work=work, cap=cap, **later)
        self.assertEqual(ran, [])
        # Rerun from round 1 at the shorter cap: round 1 has trained, and round 2 still refuses its rows.
        resumed = settings | {"rounds": 2}
        with self.assertRaisesRegex(ValueError, rf"round-1/best\.jsonl holds a row of {drawn} tokens"):
            run_expert_rounds(expert_steps(ran, kept, longest=9000), start=str(start), work=work, cap=cap, **resumed)
        self.assertFalse(any("scripts/training/sft.py" in argv for _, argv in ran))

    def test_requests_split_into_ordered_shards_and_their_answers_merge_back(self):
        folder = Path(tempfile.mkdtemp())
        requests, samples = folder / "requests.jsonl", folder / "samples.jsonl"
        requests.write_text(requested(range(10, 17)))
        parts = split_requests(requests, 3)
        self.assertEqual([p.name for p in parts], [f"requests-{i}-of-3.jsonl" for i in range(3)])
        rows = [[json.loads(line)["row"] for line in p.read_text().splitlines()] for p in parts]
        self.assertEqual(rows, [[10, 11], [12, 13], [14, 15, 16]])
        outs = [folder / f"samples-{i}.jsonl" for i in range(3)]
        for out, shard in zip(outs, rows, strict=True):
            drawn(out, shard)
        merge_samples(requests, outs, samples)
        self.assertEqual([json.loads(line)["row"] for line in samples.read_text().splitlines()], list(range(10, 17)))
        stats = json.loads(samples.with_suffix(".stats.json").read_text())
        self.assertEqual(stats, {"rows": 7, "tokens": 840, "in_flight": 64, "seconds": 3, "shard_seconds": [2, 2, 3]})
        with self.assertRaisesRegex(ValueError, "cannot be cut into 8 shards"):
            split_requests(requests, 8)

    def test_answers_that_miss_or_reorder_a_requested_row_are_refused(self):
        folder = Path(tempfile.mkdtemp())
        requests, samples = folder / "requests.jsonl", folder / "samples.jsonl"
        requests.write_text(requested(range(4)))
        outs = [folder / "a.jsonl", folder / "b.jsonl"]
        for order in ([[0, 1], [3]], [[2, 3], [0, 1]]):
            for out, shard in zip(outs, order, strict=True):
                drawn(out, shard)
            with self.assertRaisesRegex(ValueError, "not the 4 .* asked for in order"):
                merge_samples(requests, outs, samples)
            self.assertFalse(samples.exists())

    def test_a_start_that_is_not_a_local_checkpoint_is_refused(self):
        with self.assertRaisesRegex(ValueError, "not a local checkpoint: merge the SFT adapter"):
            run_rounds(
                None,
                start="thinkingmachines/Inkling-2-Mini",
                recipe=None,
                work=None,
                menu=MENU,
                rounds=1,
                rows=1,
                group=8,
                seed=0,
                cocsim=None,
                battle_seeds=[],
                dev_answers=0,
            )

    def test_rounds_start_from_a_merged_fine_tune_unless_asked_for_another_model(self):
        work = Path(tempfile.mkdtemp())
        release = work / "release"
        release.mkdir()
        ran = []
        settings = {"recipe": HERE / "recipes" / "sft-inkling2-mini.yaml", "work": work / "expert", "first": 1}
        settings |= {"rounds": 1, "answers": 4, "keep": 2, "cap": 3072, "in_flight": 8, "shards": 1, "workers": 1}
        settings |= {"train_gpus": 1, "seed": 0, "menu": MENU, "cocsim": "/c", "battle_seeds": [], "dev_answers": 0}
        run = expert_steps(ran, {1: ['{"r": 1}\n']})
        with self.assertRaisesRegex(ValueError, f"holds no {MERGED_ADAPTER_CONFIG_DIR}/.*pass from_release"):
            run_expert_rounds(run, start=str(release), **settings)
        grpo = {"recipe": HERE / "recipes" / "offline-grpo-inkling2-mini.yaml", "work": work / "grpo", "menu": MENU}
        grpo |= {"rounds": 1, "rows": 3, "group": 8, "seed": 0, "cocsim": "/c", "battle_seeds": [], "dev_answers": 0}
        with self.assertRaisesRegex(ValueError, f"holds no {MERGED_ADAPTER_CONFIG_DIR}/"):
            run_rounds(run, start=str(release), **grpo)
        self.assertEqual(ran, [])
        self.assertFalse((work / "expert").exists() or (work / "grpo").exists())
        run_expert_rounds(run, start=str(release), from_release=True, **settings)
        self.assertEqual(json.loads(Round(work / "expert", 1).report.read_text())["sampled_from"], str(release))

    def test_grpo_rounds_grade_with_the_penalty_their_folder_was_begun_with(self):
        work = Path(tempfile.mkdtemp())
        ran = []

        def run(kind, argv):
            ran.append((kind, argv))
            if argv[1] == "scripts/training/grpo/offline.py":
                checkpoint(YAML(typ="safe").load(Path(argv[2]))["output_dir"], 4, 4)

        start = str(merged_model(work / "sft-merged"))
        settings = {"start": start, "recipe": HERE / "recipes" / "offline-grpo-inkling2-mini.yaml", "menu": MENU}
        settings |= {
            "rounds": 1,
            "rows": 3,
            "group": 8,
            "seed": 5,
            "cocsim": "/c",
            "battle_seeds": [],
            "dev_answers": 0,
        }
        run_rounds(writing_requests(run), work=work / "a", violation_penalty=25.0, **settings)
        self.assertEqual(next(argv for _, argv in ran if "groups" in argv)[-2:], ["--violation_penalty", "25.0"])
        with self.assertRaisesRegex(ValueError, "graded with violation_penalty 25.0, not 0.0: use a new folder"):
            run_rounds(writing_requests(run), work=work / "a", **settings)
        # Rounds run before the pin graded with no penalty.
        (work / "a" / "penalty-pin.json").unlink()
        with self.assertRaisesRegex(ValueError, "graded with violation_penalty 0.0, not 25.0"):
            run_rounds(writing_requests(run), work=work / "a", violation_penalty=25.0, **settings)
        ran.clear()
        run_rounds(writing_requests(run), work=work / "b", **settings)
        self.assertNotIn("--violation_penalty", next(argv for _, argv in ran if "groups" in argv))
        with self.assertRaisesRegex(ValueError, "must be 0 or more reward points"):
            run_rounds(writing_requests(run), work=work / "c", violation_penalty=-1.0, **settings)
        self.assertFalse((work / "c").exists())


if __name__ == "__main__":
    unittest.main()
