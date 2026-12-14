"""Offline GRPO and expert iteration in rounds, each on-policy for the model it trains: round k samples model k-1 on a
vLLM server, scores the answers with cocsim, trains a fresh LoRA on model k-1 (GRPO on the scored groups, or SFT on the
best answers) and folds it into model k with Halo's streaming merge, which copies the packed experts, so model k serves
on vLLM as the release does. Halo starts no LoRA from a saved one, so the merge is how a round starts where the last
one ended. Each step leaves a ``.done`` marker: a rerun redoes only the unfinished ones. ``run(kind, *argvs)`` runs a
step in its image, each argv in its own container and all at once: "cpu", "gpu" (one GPU) and "gpus" (several, one
node) Halo's, "sample" its vLLM one."""

import hashlib
import json
import logging
import time
from itertools import chain
from pathlib import Path

from ruamel.yaml import YAML

from halo.checkpoint.format import MERGED_ADAPTER_CONFIG_DIR

from .environment import validate_violation_penalty
from .grpo import read_answer_mode
from .prompt import THINK

logger = logging.getLogger(__name__)

# Above every prompt (16 loadouts make up to 9,237 tokens on the eval bases, 9,274 on the training rows): an expert
# round trains prompt and answer.
PROMPT_TOKENS = 10176
BEST_SUMMARY = "best-summary.json"


def pin_folder(folder, kind, path):
    """Record in ``folder``'s ``{kind}-pin.json`` the sha256 of the file at ``path``, the ``kind`` of input its steps
    run on (the menu, or an SFT run's rows); raise when it holds steps run on another file, or steps of a run that
    recorded none, which a rerun would reuse."""
    folder, digest = Path(folder), hashlib.sha256(Path(path).read_bytes()).hexdigest()
    pin = folder / f"{kind}-pin.json"
    if pin.is_file():
        held = json.loads(pin.read_text())
        if "sha256" not in held:
            raise ValueError(f"{folder} was pinned by an earlier harness, to a menu digest only: use a new folder")
        if held["sha256"] != digest:
            raise ValueError(f"{folder} holds steps run on the {kind} {held['path']}, not on {path}: use a new folder")
        return
    if folder.is_dir() and (step := next(chain(folder.rglob("*.done"), folder.rglob("checkpoint-*")), None)):
        raise ValueError(
            f"{folder} holds {step.relative_to(folder)} of a run that recorded no {kind}: use a new folder"
        )
    folder.mkdir(parents=True, exist_ok=True)
    pin.write_text(json.dumps({"path": str(path), "sha256": digest}) + "\n")


def pin_penalty(folder, penalty):
    """Record in ``folder``'s ``penalty-pin.json`` the violation penalty its rounds grade with; raise when it holds
    steps graded under another, 0 for steps run before rounds took a penalty."""
    folder = Path(folder)
    pin = folder / "penalty-pin.json"
    if pin.is_file():
        held = json.loads(pin.read_text())["violation_penalty"]
    elif folder.is_dir() and next(folder.rglob("*.done"), None):
        held = 0.0
    else:
        folder.mkdir(parents=True, exist_ok=True)
        pin.write_text(json.dumps({"violation_penalty": penalty}) + "\n")
        return
    if held != penalty:
        raise ValueError(
            f"{folder} holds rounds graded with violation_penalty {held}, not {penalty}: use a new folder"
        )


def pin_start(folder, start):
    """Record in ``folder``'s ``start-pin.json`` the model a fine-tune there trains on (None: the release); raise when
    it holds checkpoints trained on another (the release for one begun before fine-tunes took a start), which a rerun
    would resume on this one."""
    folder = Path(folder)
    pin = folder / "start-pin.json"
    if pin.is_file():
        held = json.loads(pin.read_text())["start"]
    elif folder.is_dir() and next(folder.rglob("checkpoint-*"), None):
        held = None
    else:
        folder.mkdir(parents=True, exist_ok=True)
        pin.write_text(json.dumps({"start": start}) + "\n")
        return
    if held != start:
        raise ValueError(
            f"{folder} holds a fine-tune trained on {held or 'the release'}, not {start or 'the release'}: "
            "use a new folder"
        )


def reject_release_start(start, from_release):
    """Refuse rounds from ``start`` unless Halo's merge wrote it (its ``original_adapter_config/``) or ``from_release``
    asks for another model, such as the release: a round trains on the best answers of the model it samples."""
    if not (from_release or (Path(start) / MERGED_ADAPTER_CONFIG_DIR).is_dir()):
        raise ValueError(
            f"{start} holds no {MERGED_ADAPTER_CONFIG_DIR}/, so no merge of a fine-tune wrote it: start from the "
            "merged menu warm start, or pass from_release to start from a model no merge wrote, such as the release"
        )


def verify_kept_lengths(kept, max_length):
    """Raise when a round whose kept rows are at a path of ``kept`` kept one longer than ``max_length`` tokens, by its
    best summary: the fine-tune would drop it."""
    for path in kept:
        if (longest := json.loads((Path(path).parent / BEST_SUMMARY).read_text())["longest"]) > max_length:
            raise ValueError(f"{path} holds a row of {longest} tokens, past max_length {max_length}: raise --cap")


def verify_prompt_lengths(requests, limit):
    """Raise when a prompt in ``requests`` is longer than ``limit`` tokens, the recipe's max_prompt_length: offline GRPO
    would cut it from the left, its system turn first."""
    longest = max(len(json.loads(line)["prompt_token_ids"]) for line in Path(requests).read_text().splitlines())
    if longest > limit:
        raise ValueError(f"{requests} holds a prompt of {longest} tokens, past the recipe's max_prompt_length {limit}")


def resolve_data_parallel(recipe, train_gpus):
    """(the launcher that runs a fine-tune on ``train_gpus`` GPUs, the accumulation steps each GPU takes so an optimizer
    step takes as many rows as ``recipe`` on one); raises when the GPUs cannot share the recipe's steps evenly."""
    accumulation = YAML(typ="safe").load(Path(recipe))["gradient_accumulation_steps"]
    if accumulation % train_gpus:
        raise ValueError(f"{train_gpus} GPUs cannot share the recipe's {accumulation} accumulation steps evenly")
    launch = ["python"] if train_gpus == 1 else ["torchrun", f"--nproc_per_node={train_gpus}"]
    return launch, accumulation // train_gpus


def reject_other_epochs(folder, recipe, epochs):
    """Refuse a fine-tune of ``epochs`` (``recipe``'s when 0) in ``folder`` once it holds one finished or begun for
    another number, which a rerun would return or resume in its place."""
    if not ((Path(folder) / "train.done").is_file() or next(Path(folder).glob("train/checkpoint-*"), None)):
        return
    held = YAML(typ="safe").load(Path(folder) / "recipe.yaml")["num_train_epochs"]
    wanted = epochs or YAML(typ="safe").load(Path(recipe))["num_train_epochs"]
    if held != wanted:
        raise ValueError(f"{folder} holds a fine-tune of {held} epochs, not {wanted}: use a new folder")


def latest_checkpoint(output_dir):
    """The run's final adapter: its newest ``checkpoint-N`` holding ``trainer_state.json`` (written last), which
    must show the run reached its last step."""
    complete = [p for p in Path(output_dir).glob("checkpoint-*") if (p / "trainer_state.json").is_file()]
    if not complete:
        raise FileNotFoundError(f"{output_dir} holds no complete checkpoint; the training step saved none")
    newest = max(complete, key=lambda p: int(p.name.removeprefix("checkpoint-")))
    state = json.loads((newest / "trainer_state.json").read_text())
    if state["global_step"] < state["max_steps"]:
        raise RuntimeError(f"{newest} is step {state['global_step']} of {state['max_steps']}: the run ended short")
    return newest


def write_recipe(recipe, path, **fields):
    """Write ``recipe`` to ``path`` with ``fields`` set; a field given as None is removed."""
    yaml = YAML()
    config = yaml.load(Path(recipe))
    for key, value in fields.items():
        if value is None:
            config.pop(key, None)
        else:
            config[key] = value
    with Path(path).open("w") as f:
        yaml.dump(config, f)


def round_recipe(recipe, model, groups, output_dir, seed, path):
    """Write the recipe for one round: ``recipe`` training the local checkpoint ``model`` on ``groups`` into
    ``output_dir``. A rerun after a crash picks up the newest complete checkpoint; with none it starts fresh."""
    write_recipe(
        recipe,
        path,
        model_name_or_path=str(model),
        model_revision=None,
        dataset=[str(groups)],
        output_dir=str(output_dir),
        seed=seed,
        resume_from_checkpoint=True,
    )


def run_once(folder, name, run, kind, *argvs):
    """Run one step (each argv at once) unless ``folder`` holds its ``.done`` marker, then leave the marker; True when
    it ran."""
    marker = Path(folder) / f"{name}.done"
    if marker.is_file():
        logger.info("%s: %s done, skipped", folder, name)
        return False
    argvs = [[str(a) for a in argv] for argv in argvs]
    for argv in argvs:
        logger.info("%s: %s: %s", folder, name, " ".join(argv))
    run(kind, *argvs)
    marker.touch()
    return True


def set_stem(split, answer_mode):
    """The file stem of ``split``'s answers in ``answer_mode``: the split for think, the split and the mode
    otherwise, so one folder keeps each mode's answers apart."""
    return split if answer_mode == THINK.name else f"{split}-{answer_mode}"


def verify_answer_mode(requests, answer_mode):
    """Raise when ``requests`` was written for another answer mode than ``answer_mode``: the steps after it, run or
    skipped by their markers, would carry that mode's answers."""
    if (written := read_answer_mode(requests).name) != answer_mode:
        folder = Path(requests).parent
        raise ValueError(
            f"{requests} asks for {written} answers, not {answer_mode}: rerun in {written}, or move {folder} away to "
            f"draw it again in {answer_mode} (its step markers name no mode)"
        )


def grpo_argv(model, menu, out):
    """The grpo command's start, for ``model``'s answers on ``menu``'s loadouts, writing ``out``."""
    return ["python", "-m", "competition.cocsim.grpo", "--model", model, "--menu", menu, "--out", out]


def score_argv(model, menu, requests, samples, out, cocsim, battle_seeds):
    """The step that plays ``samples``, ``model``'s vLLM answers to ``requests``, with ``cocsim`` into ``out``."""
    battle = ["--battle_seeds", *battle_seeds] if battle_seeds else []
    grpo = grpo_argv(model, menu, out)
    return [*grpo, "score", "--requests", requests, "--samples", samples, "--cocsim", cocsim, *battle]


def score_set(run, model, folder, *, menu, split, answers, cap, seed, cocsim, battle_seeds, answer_mode=THINK.name):
    """Score the local checkpoint ``model`` on the suite set ``split`` from ``answers`` vLLM answers per row in
    ``answer_mode`` on ``menu``'s loadouts, each capped at ``cap`` tokens, into ``folder``; returns the summary's
    path."""
    folder = Path(folder)
    pin_folder(folder, "menu", menu)
    stem = set_stem(split, answer_mode)
    requests, samples, out = (folder / f"{stem}-{name}" for name in ("requests.jsonl", "samples.jsonl", "score.json"))
    ask = ["requests", "--set", split, "--seed", seed, "--answer_mode", answer_mode]
    run_once(folder, f"{stem}-requests", run, "cpu", [*grpo_argv(model, menu, requests), *ask])
    serve = ["python3", "competition/cocsim/sample.py", "--serve", model, "--requests", requests]
    run_once(folder, f"{stem}-samples", run, "sample", [*serve, "--out", samples, "--n", answers, "--max_tokens", cap])
    argv = score_argv(model, menu, requests, samples, out, cocsim, battle_seeds)
    run_once(folder, f"{stem}-score", run, "cpu", argv)
    return out


def rescore_set(run, model, folder, *, menu, split, cocsim, battle_seeds, name, answer_mode=THINK.name):
    """Play again under ``cocsim`` the answers ``score_set`` drew from ``model`` into ``folder`` in ``answer_mode``,
    into ``{stem}-score-{name}.json``, so models scored under different cocsim builds compare on one; returns its
    path."""
    folder = Path(folder)
    pin_folder(folder, "menu", menu)
    stem = set_stem(split, answer_mode)
    requests, samples = (folder / f"{stem}-{part}.jsonl" for part in ("requests", "samples"))
    out = folder / f"{stem}-score-{name}.json"
    run_once(
        folder,
        f"{stem}-score-{name}",
        run,
        "cpu",
        score_argv(model, menu, requests, samples, out, cocsim, battle_seeds),
    )
    return out


class Round:
    """Round ``k``'s files under ``work``/round-k and its steps, each run once."""

    def __init__(self, work, k):
        self.k = k
        self.dir = Path(work) / f"round-{k}"
        self.requests = self.dir / "requests.jsonl"
        self.samples = self.dir / "samples.jsonl"
        self.groups = self.dir / "groups.jsonl"
        self.training = self.dir / "training.jsonl"
        self.recipe = self.dir / "recipe.yaml"
        self.train = self.dir / "train"
        self.merged = self.dir / "merged"
        self.report = self.dir / "round.json"

    def step(self, name, run, kind, *argvs):
        return run_once(self.dir, name, run, kind, *argvs)


def run_rounds(
    run,
    *,
    start,
    recipe,
    work,
    menu,
    rounds,
    rows,
    group,
    seed,
    cocsim,
    battle_seeds,
    dev_answers,
    violation_penalty=0.0,
    from_release=False,
):
    """Rounds 1 to ``rounds`` from the local checkpoint ``start`` (the merged SFT model; another only with
    ``from_release``), each answer capped at the recipe's ``max_completion_length`` and graded less
    ``violation_penalty`` reward points per violation, each round's model scored on the dev set from ``dev_answers``
    answers per row (none when 0); returns the last model."""
    if not Path(start).is_dir():
        raise ValueError(f"{start} is not a local checkpoint: merge the SFT adapter into the release first")
    reject_release_start(start, from_release)
    validate_violation_penalty(violation_penalty)
    config = YAML(typ="safe").load(Path(recipe))
    cap = config["max_completion_length"]
    battle = ["--battle_seeds", *battle_seeds] if battle_seeds else []
    penalty = ["--violation_penalty", violation_penalty] if violation_penalty else []
    pin_folder(work, "menu", menu)
    pin_penalty(work, violation_penalty)
    model = Path(start)
    for k in range(1, rounds + 1):
        r = Round(work, k)
        pin_folder(r.dir, "menu", menu)
        draw = ["requests", "--rows", rows, "--start", (k - 1) * rows, "--seed", seed]
        r.step("requests", run, "cpu", [*grpo_argv(model, menu, r.requests), *draw])
        verify_prompt_lengths(r.requests, config["max_prompt_length"])
        serve = ["python3", "competition/cocsim/sample.py", "--serve", model, "--requests", r.requests]
        r.step("samples", run, "sample", [*serve, "--out", r.samples, "--n", group, "--max_tokens", cap])
        score = ["groups", "--requests", r.requests, "--samples", r.samples, "--cocsim", cocsim, *battle, *penalty]
        r.step("groups", run, "cpu", [*grpo_argv(model, menu, r.groups), *score])
        if not (r.dir / "train.done").is_file():
            round_recipe(recipe, model, r.groups, r.train, seed + k, r.recipe)
        r.step("train", run, "gpu", ["python", "scripts/training/grpo/offline.py", r.recipe])
        merge = ["python", "scripts/after_training/merge_peft_adapters.py", "--streaming"]
        r.step("merge", run, "cpu", [*merge, "--adapter_dir", latest_checkpoint(r.train), "--output_dir", r.merged])
        model = r.merged
        if dev_answers:
            dev = {"answers": dev_answers, "cap": cap, "seed": seed, "cocsim": cocsim, "battle_seeds": battle_seeds}
            score_set(run, model, r.dir, menu=menu, split="dev", **dev)
    logger.info("the last round's model: %s", model)
    return model


def kept_rows(folder):
    """The SFT rows :func:`best_of_pool` keeps in ``folder``."""
    return Path(folder) / "best.jsonl"


def split_requests(requests, shards):
    """Cut ``requests`` (what ``grpo requests`` wrote) into ``shards`` files of whole rows beside it, in order, their
    sizes at most one row apart; returns their paths."""
    requests = Path(requests)
    lines = requests.read_text().splitlines(keepends=True)
    if not 1 <= shards <= len(lines):
        raise ValueError(f"{requests} holds {len(lines)} rows: it cannot be cut into {shards} shards")
    parts = []
    for i in range(shards):
        part = requests.with_name(f"{requests.stem}-{i}-of-{shards}.jsonl")
        part.write_text("".join(lines[i * len(lines) // shards : (i + 1) * len(lines) // shards]))
        parts.append(part)
    return parts


def merge_samples(requests, parts, samples):
    """Join the answers ``sample.py`` drew for each shard of ``requests`` into ``samples`` in request order, and their
    stats beside it: the shards ran at once, so the step took the slowest shard's seconds."""
    lines = [line for part in parts for line in part.read_text().splitlines()]
    rows = [json.loads(line)["row"] for line in lines]
    if rows != (asked := [json.loads(line)["row"] for line in Path(requests).read_text().splitlines()]):
        raise ValueError(
            f"the shards' answers cover {len(rows)} rows, not the {len(asked)} {requests} asked for in order"
        )
    stats = [json.loads(part.with_suffix(".stats.json").read_text()) for part in parts]
    partial = samples.with_suffix(".partial")
    partial.write_text("".join(f"{line}\n" for line in lines))
    partial.replace(samples)
    merged = {"rows": len(rows), "tokens": sum(s["tokens"] for s in stats), "in_flight": stats[0]["in_flight"]}
    merged |= {"seconds": max(s["seconds"] for s in stats), "shard_seconds": [s["seconds"] for s in stats]}
    samples.with_suffix(".stats.json").write_text(json.dumps(merged))


def best_of_pool(
    run,
    model,
    folder,
    *,
    answers,
    keep,
    cap,
    in_flight,
    shards,
    workers,
    seed,
    menu,
    cocsim,
    battle_seeds,
    answer_mode=THINK.name,
):
    """Every training base once, under a symmetry ``seed`` draws: ``answers`` vLLM answers on ``menu``'s loadouts to
    each from the local checkpoint ``model`` in ``answer_mode`` (at most ``cap`` tokens), on ``shards`` servers at once
    with ``in_flight`` requests each, played with cocsim on ``workers`` processes, and each base's best ``keep`` legal
    answers that scored above 0 kept as SFT rows (grpo best), into ``folder``. Returns (the kept rows' path, the summary
    without its rows plus each step's seconds and the decode throughput summed over the servers)."""
    folder = Path(folder)
    pin_folder(folder, "menu", menu)
    requests, samples, best = folder / "requests.jsonl", folder / "samples.jsonl", kept_rows(folder)
    summary, timing = folder / BEST_SUMMARY, folder / "timing.json"
    seconds = json.loads(timing.read_text()) if timing.is_file() else {}

    def timed(name, kind, *argvs):
        started = time.monotonic()
        if run_once(folder, name, run, kind, *argvs):
            seconds[name] = time.monotonic() - started
            timing.write_text(json.dumps(seconds))

    ask = ["requests", "--bases", "--seed", seed, "--answer_mode", answer_mode]
    timed("requests", "cpu", [*grpo_argv(model, menu, requests), *ask])
    verify_answer_mode(requests, answer_mode)
    parts = split_requests(requests, shards)
    drawn = [part.with_name(part.name.replace("requests", "samples", 1)) for part in parts]
    serve = ["python3", "competition/cocsim/sample.py", "--serve", model]
    draw = ["--n", answers, "--max_tokens", cap, "--workers", in_flight]
    timed(
        "samples", "sample", *([*serve, "--requests", p, "--out", d, *draw] for p, d in zip(parts, drawn, strict=True))
    )
    if not samples.is_file():
        merge_samples(requests, drawn, samples)
    battle = ["--battle_seeds", *battle_seeds] if battle_seeds else []
    played = ["best", "--requests", requests, "--samples", samples, "--cocsim", cocsim, "--keep", keep]
    timed("best", "cpu", [*grpo_argv(model, menu, best), *played, "--summary", summary, "--workers", workers, *battle])
    report = {key: value for key, value in json.loads(summary.read_text()).items() if key != "by_row"}
    report["seconds"] = seconds
    if (stats := samples.with_suffix(".stats.json")).is_file():
        decode = json.loads(stats.read_text())
        report |= {"decode_seconds": decode["seconds"], "tokens_per_second": decode["tokens"] / decode["seconds"]}
        report["shard_seconds"] = decode.get("shard_seconds")
    return best, report


def run_expert_rounds(
    run,
    *,
    start,
    recipe,
    work,
    first,
    rounds,
    answers,
    keep,
    cap,
    in_flight,
    shards,
    workers,
    train_gpus,
    seed,
    menu,
    cocsim,
    battle_seeds,
    dev_answers,
    answer_mode=THINK.name,
    from_release=False,
):
    """Expert iteration, rounds ``first`` to ``rounds`` in ``work``, from the local checkpoint ``start`` (a merged
    fine-tune such as the menu warm start; another only with ``from_release``): round ``first`` samples ``start``,
    and round k after it model k-1. Round k runs :func:`best_of_pool` with seed ``seed`` +
    k in ``answer_mode``, then fine-tunes the model it sampled one epoch with the SFT ``recipe`` on every row kept by
    rounds 1 to k (no test split, no eval; rounds before ``first`` are read from ``work``, each row at its own mode's
    effort) into model k, scored on the dev set from ``dev_answers`` answers per row in ``answer_mode`` (none when 0).
    The fine-tune runs data parallel on ``train_gpus`` GPUs, each accumulating its share of the recipe's batch, so an
    optimizer step takes as many rows as on one. A round's figures land in its ``round.json``; returns the last
    model."""
    if not Path(start).is_dir():
        raise ValueError(f"{start} is not a local checkpoint: pass a model folder on the volume")
    reject_release_start(start, from_release)
    launch, accumulation = resolve_data_parallel(recipe, train_gpus)
    kept = [kept_rows(Round(work, j).dir) for j in range(1, first)]
    if missing := [str(path) for path in kept if not path.is_file()]:
        raise FileNotFoundError(f"round {first} trains on the rows rounds 1-{first - 1} kept, missing: {missing}")
    pin_folder(work, "menu", menu)
    # Halo drops a row past max_length: one drawn under a longer cap, or on a prompt past PROMPT_TOKENS.
    max_length = PROMPT_TOKENS + cap
    verify_kept_lengths(kept, max_length)
    pool = {"answers": answers, "keep": keep, "cap": cap, "in_flight": in_flight, "shards": shards, "workers": workers}
    pool |= {"menu": menu, "cocsim": cocsim, "battle_seeds": battle_seeds, "answer_mode": answer_mode}
    model = Path(start)
    for k in range(first, rounds + 1):
        r = Round(work, k)
        best, report = best_of_pool(run, model, r.dir, seed=seed + k, **pool)
        kept.append(best)
        if not (r.dir / "train.done").is_file():
            rows = "".join(path.read_text() for path in kept)
            if not rows:
                raise ValueError(f"no legal answer of rounds 1-{k} scored above 0: there is nothing to fine-tune on")
            verify_kept_lengths(kept, max_length)
            r.training.write_text(rows)
            fields = {"model_name_or_path": str(model), "model_revision": None, "dataset": [str(r.training)]}
            fields |= {"output_dir": str(r.train), "seed": seed + k, "num_train_epochs": 1.0}
            fields |= {"gradient_accumulation_steps": accumulation, "max_length": max_length}
            # The dev score is the round's eval: every kept row trains.
            fields |= {"test_size": None, "eval_strategy": "no"}
            write_recipe(recipe, r.recipe, **fields, resume_from_checkpoint=True)
        r.step("train", run, "gpu" if train_gpus == 1 else "gpus", [*launch, "scripts/training/sft.py", r.recipe])
        merge = ["python", "scripts/after_training/merge_peft_adapters.py", "--streaming"]
        r.step("merge", run, "cpu", [*merge, "--adapter_dir", latest_checkpoint(r.train), "--output_dir", r.merged])
        report = {
            "round": k,
            "answer_mode": answer_mode,
            "sampled_from": str(model),
            "trained_rows": len(r.training.read_text().splitlines()),
        } | report
        model = r.merged
        if dev_answers:
            dev = {"answers": dev_answers, "cap": cap, "seed": seed, "cocsim": cocsim, "battle_seeds": battle_seeds}
            dev |= {"menu": menu, "answer_mode": answer_mode}
            report["dev"] = json.loads(score_set(run, model, r.dir, split="dev", **dev).read_text())["summary"]
        r.report.write_text(json.dumps(report, indent=1))
        logger.info("round %s: %s", k, json.dumps(report))
    return model
