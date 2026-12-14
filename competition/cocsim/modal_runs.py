"""cocsim's runs on Modal, on one Volume of the workspace that runs them: ``COCSIM_VOLUME``, by default
raidbench-inkling-cache, created when missing. Halo 1.3.1's Hopper image trains on H200s and plays, merges and moves
models on CPU; its Inkling 2 vLLM image samples on B200s (Python 3.14 there needs a Modal client of 1.7 or later). This
file imports with Modal alone, and each entry point runs detached, so it outlives the laptop. Every run that asks the
model names the loadout menu (menu.py) its prompts list, M below; R is a rows file ``rows`` built on M:
    MODAL_PROFILE=workbench modal run competition/cocsim/modal_runs.py::setup
    MODAL_PROFILE=workbench modal run competition/cocsim/modal_runs.py::rows --teacher T --menu M --out R
    MODAL_PROFILE=workbench modal run --detach competition/cocsim/modal_runs.py::sft \
        --work /vol/cocsim/menu/warm-start --rows R --menu M --epochs 1 --split '' --dev-answers 8 --train-gpus 4
    MODAL_PROFILE=workbench modal run --detach competition/cocsim/modal_runs.py::conduct \
        --folder /vol/cocsim/menu/pass2 --wait /vol/cocsim/menu/pass2/DONE
    MODAL_PROFILE=workbench modal run --detach competition/cocsim/modal_runs.py::score \
        --output /vol/cocsim/menu/eval/base-dev.json --menu M
    MODAL_PROFILE=workbench modal run --detach competition/cocsim/modal_runs.py::compare \
        --folder /vol/cocsim/menu/compare/expert-a --menu M --model /vol/cocsim/menu/expert-a/round-3/merged
    MODAL_PROFILE=workbench modal run --detach competition/cocsim/modal_runs.py::floor --menu M \
        --out /vol/cocsim/menu/floor/dev.json
    MODAL_PROFILE=workbench modal run --detach competition/cocsim/modal_runs.py::rounds \
        --start /vol/cocsim/menu/warm-start/merged --work /vol/cocsim/menu/rounds-a --rounds 3 --rows 64 --menu M \
        --dev-answers 8
    MODAL_PROFILE=workbench modal run --detach competition/cocsim/modal_runs.py::expert \
        --start /vol/cocsim/menu/warm-start/merged --work /vol/cocsim/menu/expert-a --rounds 3 --menu M
    MODAL_PROFILE=workbench modal run --detach competition/cocsim/modal_runs.py::pool \
        --model /vol/cocsim/menu/warm-start/merged --folder /vol/cocsim/menu/pool-probe --menu M --answers 4
    MODAL_PROFILE=workbench modal run --detach competition/cocsim/modal_runs.py::vllm_score \
        --model /vol/cocsim/menu/warm-start/merged --folder /vol/cocsim/menu/warm-start/vllm --menu M
    MODAL_PROFILE=workbench modal run --detach competition/cocsim/modal_runs.py::rescore \
        --model /vol/cocsim/menu/warm-start/merged --folder /vol/cocsim/menu/warm-start/vllm --name 8f5277f --menu M \
        --cocsim /vol/cocsim-8f5277f/libcocsim.so
    MODAL_PROFILE=workbench modal run --detach competition/cocsim/modal_runs.py::merge \
        --adapter /vol/cocsim/menu/warm-start/train/checkpoint-150 --partial
    modal run --detach competition/cocsim/modal_runs.py::export --model /vol/cocsim/menu/expert-a/round-3/merged
    modal run --detach competition/cocsim/modal_runs.py::import_adapter \
        --folder /vol/cocsim/imports/menu-expert-a-round-3
``setup`` caches the release. ``rows`` builds SFT rows with a report naming their menu, which ``sft`` checks.
``conduct`` waits on the volume for a teacher pass's files and runs everything after them on Modal: the base's evals
beside rows and ``sft``, then at once ``compare``, the dev score and ``expert``. ``score``
is the judged eval (transformers generate on batches of 16 rows), and ``compare`` runs it on Inkling-2-Mini and a
trained model at once, one H200 each, through compare.py, which prints them side by side; ``vllm_score`` samples the
set's answers from vLLM instead and plays them the same way, a quick read for choosing between models; ``rescore`` plays
a ``vllm_score`` folder's answers again under another cocsim build, on CPU. ``floor`` checks each loadout of a menu for
what it leaves out of a full army and scores it on the dev bases with plans no model wrote, on CPU. ``export`` writes
the LoRA adapters behind a merged model, with a manifest, for another workspace, and ``import_adapter`` merges them
there again. ``--cocsim`` defaults to the build the image ships (lib/libcocsim.so), ``--cap`` to an answer of
ANSWER_TOKENS tokens. ``--answer-mode`` (think, plan or capB; prompt.resolve_answer_mode) sets how the model answers in
score, compare, vllm_score, rescore, pool and expert. Building a prompt or playing a battle reads the client's table
export, which only the workspaces of EXPORT_PROFILES receive: under any other profile, setup, export, merge,
import_adapter and an ``sft`` with no eval or dev answers run.
"""

import json
import logging
import os
import subprocess
import time
from pathlib import Path

import modal

logger = logging.getLogger(__name__)

VOLUME = "/vol"
# The Volume every run reads and writes, named per workspace; the images carry the name, so containers mount the same.
VOLUME_NAME = os.environ.get("COCSIM_VOLUME", "raidbench-inkling-cache")
HALO_IMAGE = "public.ecr.aws/whitecircle/halo:hopper-1.3.1"
VLLM_IMAGE = "public.ecr.aws/whitecircle/halo:vllm-0.34.0rc1.dev1133-1.3.1"
HERE = Path(__file__).resolve().parent
# Where the images run commands from: Halo's checkout, which every command names its scripts against.
WORKSPACE = "/workspace"
RECIPES = f"{WORKSPACE}/competition/cocsim/recipes"
# The cocsim build the image ships (lib/README.md): the one every run plays battles with unless --cocsim names another.
IMAGE_COCSIM = f"{WORKSPACE}/competition/cocsim/lib/libcocsim.so"
# An answer's token budget, reasoning included: evaluate.MAX_NEW_TOKENS, which this file cannot import without Halo.
ANSWER_TOKENS = 8192
# The volume's Hub cache holds Inkling-2-Mini's release at the pinned commit.
CACHE = {"HF_HUB_CACHE": f"{VOLUME}/hf", "HF_DATASETS_CACHE": f"{VOLUME}/hf-datasets"}
# The Modal profiles whose workspace may hold the client's table export (data/, tables.EXPORT), workbench the main one:
# a run launched under another, or under the active profile with MODAL_PROFILE unset, builds images without it and is
# refused every step that builds a prompt or plays a battle, since both read it.
EXPORT_PROFILES = ("rltesting", "workbench")
SHIPS_EXPORT = os.environ.get("MODAL_PROFILE") in EXPORT_PROFILES
# What only the steps that build prompts or play battles read, left out of an image without the export: the export, the
# layouts and suite checked against it, the cocsim build and its records, the teacher records and the test fixtures.
SCORING_DATA = ["data", "layouts", "evalsets", "lib", "teacher", "fixtures"]
# The CPU function's cores, one battle-playing process each in expert iteration's ``best`` step.
CPUS = 8
# The H200s of the "gpus" function, one node, on which an expert round's fine-tune runs data parallel.
TRAIN_GPUS = 4

app = modal.App("cocsim-runs")
volume = modal.Volume.from_name(VOLUME_NAME, create_if_missing=True)
halo_image = (
    modal.Image.from_registry(HALO_IMAGE)
    .entrypoint([])
    .env(
        {
            **CACHE,
            "COCSIM_VOLUME": VOLUME_NAME,
            "PYTHONPATH": WORKSPACE,
            "PYTORCH_CUDA_ALLOC_CONF": "expandable_segments:True",
        }
    )
    # The images play battles through lib/libcocsim.so: cocsim's source (sim/) and its training pool stay out of them.
    .add_local_dir(
        HERE,
        f"{WORKSPACE}/competition/cocsim",
        ignore=["__pycache__", "test_*.py", "sim", "pools", *([] if SHIPS_EXPORT else SCORING_DATA)],
    )
)
# The image's PYTHONPATH stays as it is: it loads Halo's vLLM patches. Its development routes stay off.
vllm_image = (
    modal.Image.from_registry(VLLM_IMAGE)
    .entrypoint([])
    .env({**CACHE, "COCSIM_VOLUME": VOLUME_NAME, "VLLM_SERVER_DEV_MODE": "0"})
    .add_local_file(HERE / "sample.py", f"{WORKSPACE}/competition/cocsim/sample.py")
)

with halo_image.imports():
    from huggingface_hub import snapshot_download

    from competition.cocsim.compare import resolve_cut_share
    from competition.cocsim.generation import BASE_MODEL, BASE_REVISION
    from competition.cocsim.menu import read_menu, reject_placeholder
    from competition.cocsim.prompt import resolve_answer_mode
    from competition.cocsim.rounds import (
        best_of_pool,
        latest_checkpoint,
        pin_folder,
        pin_start,
        reject_other_epochs,
        rescore_set,
        resolve_data_parallel,
        run_expert_rounds,
        run_once,
        run_rounds,
        score_set,
        write_recipe,
    )
    from competition.cocsim.sft import rows_report, verify_rows
    from competition.cocsim.tables import Tables, read_suite
    from competition.cocsim.transfer import export_chain, import_chain, merge_partial
    from halo.checkpoint.format import MERGED_ADAPTER_CONFIG_DIR


def run_on_volume(argv):
    volume.reload()
    try:
        subprocess.run(argv, cwd=WORKSPACE, check=True)
    finally:
        volume.commit()


def eval_argv(output, cocsim, menu, split, seeds, adapter=None, model=None, answer_mode=None):
    """The eval command on ``model`` (a folder on the volume), else Inkling-2-Mini at its pinned commit, with
    ``adapter`` on it when given, in ``answer_mode`` (the eval's default when None), on ``menu``'s loadouts."""
    argv = ["python", "-m", "competition.cocsim.evaluate", "--cocsim", cocsim, "--menu", menu, "--set", split]
    argv += ["--seed", *seeds]
    chosen = [*(["--model", model] if model else []), *(["--adapter", adapter] if adapter else [])]
    chosen += ["--answer_mode", answer_mode] if answer_mode else []
    return [*argv, *chosen, "--output", output]


def compare_argv(
    folder,
    menu,
    cocsim,
    answer_mode,
    adapter="",
    model="",
    sets="",
    seeds="",
    limit=0,
    dry_run=False,
    base="",
    step="run",
):
    """compare.py's ``step`` command: ``run`` scores Inkling-2-Mini (the eval saved at ``base`` when there, and saved
    there otherwise) and the trained model (``adapter`` on the release or on ``model``, or ``model`` alone) side by
    side into ``folder``; ``base`` saves the base's eval at ``folder``. Sets and seeds are space-separated, empty for
    compare's."""
    argv = [
        "python",
        "-m",
        "competition.cocsim.compare",
        step,
        "--menu",
        menu,
        "--cocsim",
        cocsim,
        "--output",
        folder,
    ]
    argv += ["--answer_mode", answer_mode, *(["--adapter", adapter] if adapter else [])]
    argv += [*(["--model", model] if model else []), *(["--set", *sets.split()] if sets else [])]
    argv += [*(["--seed", *seeds.split()] if seeds else []), *(["--limit", str(limit)] if limit else [])]
    return argv + (["--base", base] if base else []) + (["--dry_run"] if dry_run else [])


def get_flag(argv, flag):
    """The value ``argv`` gives ``flag``."""
    return argv[argv.index(flag) + 1]


def dev_settings(menu, answers, cap, cocsim):
    """score_set's settings for a merged model's dev score: ``answers`` vLLM answers a dev row, sampling seed 0, the
    suite's battle seeds."""
    return {
        "menu": menu,
        "split": "dev",
        "answers": answers,
        "cap": cap,
        "seed": 0,
        "cocsim": cocsim,
        "battle_seeds": [],
    }


def expert_settings(
    start,
    work,
    rounds,
    menu,
    *,
    cocsim=IMAGE_COCSIM,
    first=1,
    answers=32,
    keep=2,
    cap=ANSWER_TOKENS,
    in_flight=8,
    shards=4,
    train_gpus=TRAIN_GPUS,
    seed=0,
    battle_seeds=(),
    dev_answers=8,
    answer_mode="think",
    from_release=False,
):
    """rounds.run_expert_rounds' settings for rounds ``first`` to ``rounds`` from ``start`` into ``work``; the defaults
    are the ``expert`` entry point's."""
    return {
        "start": start,
        "recipe": f"{RECIPES}/sft-inkling2-mini.yaml",
        "work": work,
        "menu": menu,
        "first": first,
        "rounds": rounds,
        "answers": answers,
        "keep": keep,
        "cap": cap,
        "in_flight": in_flight,
        "shards": shards,
        "workers": CPUS,
        "train_gpus": train_gpus,
        "seed": seed,
        "cocsim": cocsim,
        "battle_seeds": list(battle_seeds),
        "dev_answers": dev_answers,
        "answer_mode": answer_mode,
        "from_release": from_release,
    }


@app.function(image=halo_image, cpu=CPUS, memory=65536, volumes={VOLUME: volume}, timeout=6 * 3600)
def cpu(argv: list[str]):
    run_on_volume(argv)


@app.function(image=halo_image, gpu="H200", volumes={VOLUME: volume}, timeout=12 * 3600)
def gpu(argv: list[str]):
    run_on_volume(argv)


# Four cores per rank: every rank compiles its attention kernels at load.
@app.function(
    image=halo_image,
    gpu=f"H200:{TRAIN_GPUS}",
    cpu=4 * TRAIN_GPUS,
    memory=65536,
    volumes={VOLUME: volume},
    timeout=12 * 3600,
)
def gpus(argv: list[str]):
    run_on_volume(argv)


# compare.py scores the two models it compares at once, one H200 each.
@app.function(image=halo_image, gpu="H200:2", volumes={VOLUME: volume}, timeout=12 * 3600)
def gpu_pair(argv: list[str]):
    run_on_volume(argv)


@app.function(image=vllm_image, gpu="B200", volumes={VOLUME: volume}, timeout=4 * 3600)
def sample(argv: list[str]):
    run_on_volume(argv)


def drive():
    """Log a driver's steps: importing Halo left the root logger at WARNING."""
    logging.basicConfig(level=logging.INFO, format="%(asctime)s %(name)s: %(message)s", force=True)


def reject_placeholder_run(menu):
    """Refuse a run that scores on the menu at ``menu`` when it is a placeholder, before it spends anything."""
    tables = Tables()
    reject_placeholder(read_menu(menu, tables, read_suite(tables)))


def run_step(kind, *argvs):
    """Run one step, each argv in its own container and all at once, the volume committed before and reloaded after;
    the first failure raises."""
    volume.commit()
    list({"cpu": cpu, "gpu": gpu, "gpus": gpus, "sample": sample}[kind].map(argvs))
    volume.reload()


# Drivers run nonpreemptible: a preempted one restarts its input and sends again the step it was waiting on.
@app.function(image=halo_image, cpu=2, nonpreemptible=True, volumes={VOLUME: volume}, timeout=24 * 3600)
def drive_sft(
    recipe: str,
    rows: str,
    work: str,
    epochs: float,
    cocsim: str,
    menu: str,
    split: str,
    seeds: list[str],
    dev: dict,
    train_gpus: int = 1,
    start: str = "",
) -> dict:
    """SFT on ``rows``, which must have been built on ``menu`` and fit ``recipe``, in a ``work`` folder pinned to them:
    a LoRA on ``start``, a merged fine-tune on the volume (the release when empty), trained for ``epochs`` epochs (the
    recipe's when 0) into ``work``/train, data parallel on ``train_gpus`` GPUs as an expert round's fine-tune, resuming
    from its newest complete checkpoint. Then at once the adapter's eval on ``split`` (H200; none when empty) and its
    streaming merge into ``start`` (CPU), the model the rounds start from. The merge is awaited even when the eval
    fails, so it is never cut off. With ``dev`` settings (rounds.score_set's), the merged model is then scored through
    vLLM into ``work``/vllm. The training and the merge each leave a ``.done`` marker in ``work``, and a rerun skips a
    step that left one; a rerun for other epochs than the fine-tune ``work`` finished or began is refused, and a
    finished one keeps the recipe.yaml it trained on."""
    drive()
    verify_rows(rows, menu, recipe)
    if split or dev:
        reject_placeholder_run(menu)
    if start and not (Path(start) / MERGED_ADAPTER_CONFIG_DIR).is_dir():
        raise ValueError(
            f"{start} holds no {MERGED_ADAPTER_CONFIG_DIR}/, so no merge of a fine-tune wrote it: start from a merged "
            "fine-tune, whose adapter an export follows, or from the release (no start)"
        )
    pin_folder(work, "rows", rows)
    pin_start(work, start or None)
    reject_other_epochs(work, recipe, epochs)
    out, train = Path(work), Path(work) / "train"
    launch, accumulation = resolve_data_parallel(recipe, train_gpus)
    # Halo refuses an output folder holding anything else, the recipe included.
    fields = {"dataset": [rows], "output_dir": str(train), "resume_from_checkpoint": True}
    fields |= {"gradient_accumulation_steps": accumulation, **({"num_train_epochs": epochs} if epochs else {})}
    fields |= {"model_name_or_path": start, "model_revision": None} if start else {}
    out.mkdir(parents=True, exist_ok=True)
    # A finished fine-tune keeps the recipe it trained on, which its export copies.
    if not (out / "train.done").is_file():
        write_recipe(recipe, out / "recipe.yaml", **fields)
    run_once(
        out,
        "train",
        run_step,
        "gpu" if train_gpus == 1 else "gpus",
        [*launch, "scripts/training/sft.py", out / "recipe.yaml"],
    )
    final = str(latest_checkpoint(train))
    merge = ["python", "scripts/after_training/merge_peft_adapters.py", "--streaming", "--adapter_dir", final]
    revision = [] if start else ["--base_revision", BASE_REVISION]
    merge_done = out / "merge.done"
    merged = None if merge_done.is_file() else cpu.spawn([*merge, "--output_dir", str(out / "merged"), *revision])
    try:
        if split:
            model = start or None
            gpu.remote(
                eval_argv(str(out / f"eval-{split}.json"), cocsim, menu, split, seeds, adapter=final, model=model)
            )
    finally:
        if merged:
            merged.get()
            volume.reload()
            merge_done.touch()
            volume.commit()
    report = {
        "adapter": final,
        "eval": str(out / f"eval-{split}.json") if split else None,
        "merged": str(out / "merged"),
    }
    if dev:
        report["dev"] = str(score_set(run_step, str(out / "merged"), out / "vllm", **dev))
    return report


@app.function(image=halo_image, cpu=2, nonpreemptible=True, volumes={VOLUME: volume}, timeout=24 * 3600)
def drive_rounds(method: str, settings: dict) -> str:
    """Run offline GRPO ("grpo") or expert iteration ("expert") in rounds; returns the last model."""
    drive()
    if settings["dev_answers"]:
        reject_placeholder_run(settings["menu"])
    try:
        return str({"grpo": run_rounds, "expert": run_expert_rounds}[method](run_step, **settings))
    finally:
        volume.commit()


@app.function(image=halo_image, cpu=2, nonpreemptible=True, volumes={VOLUME: volume}, timeout=6 * 3600)
def drive_set(step: str, model: str, folder: str, settings: dict) -> str:
    """Run ``score_set`` ("score"), ``rescore_set`` ("rescore") or ``best_of_pool`` ("pool") on ``model``'s
    folder."""
    drive()
    if step != "pool":
        reject_placeholder_run(settings["menu"])
    try:
        steps = {"score": score_set, "rescore": rescore_set, "pool": best_of_pool}
        return str(steps[step](run_step, model, folder, **settings))
    finally:
        volume.commit()


def wait_for(paths, settle):
    """Poll the volume each minute until every one of ``paths`` is on it and none has changed size or modification time
    for ``settle`` seconds, so a set of files written in no fixed order is read only once all are whole."""
    volume.reload()
    reported, seen, since = None, None, None
    while True:
        if missing := [path for path in paths if not Path(path).exists()]:
            if missing != reported:
                logger.info("waiting for %s", ", ".join(missing))
                reported, seen = missing, None
        else:
            stats = [(Path(path).stat().st_size, Path(path).stat().st_mtime) for path in paths]
            if stats != seen:
                seen, since = stats, time.monotonic()
                logger.info("all of %s are on the volume; waiting until none changes for %s s", paths, settle)
            if time.monotonic() - since >= settle:
                return
        time.sleep(60)
        volume.reload()


@app.function(image=halo_image, cpu=2, nonpreemptible=True, volumes={VOLUME: volume}, timeout=24 * 3600)
def drive_pass(
    waits: list[str],
    settle: int,
    teacher: str,
    symmetries: list[int],
    fine_tune: dict,
    bases: list[list[str]],
    compares: list[list[str]],
    dev: dict,
    expert: dict,
    cut_limit: float = 1.0,
) -> dict:
    """A teacher pass's chain, each step started once its input is on the volume and skipped once its output is: wait
    for every path of ``waits``, unchanged for ``settle`` seconds; save the base evals of ``bases`` (compare.py's base
    commands, one H200 each) while building ``fine_tune``'s rows from ``teacher`` at ``symmetries`` unless their report
    is there, then fine-tuning and merging (drive_sft with ``fine_tune``'s arguments); once the base evals end, at once
    the adapter's ``compares`` commands (each skipped once its table, compare.py's comparison.txt, is written; on one
    H200 when its --base eval is saved, else on two), the merged model's dev score with ``dev`` (none when empty) and
    expert rounds from it with ``expert`` (none when empty), which first wait for the compare in their answer mode and
    are held when more than ``cut_limit`` of the adapter's answers there ran past the answer budget, or when that
    compare left no answers. Each command's answer mode is checked before the wait.
    Every started step is awaited, and the failures are raised together; returns the fine-tune's report with each
    step's result."""
    drive()
    for argv in [*bases, *compares]:
        resolve_answer_mode(get_flag(argv, "--answer_mode"))
    wait_for(waits, settle)
    menu, rows, work = fine_tune["menu"], fine_tune["rows"], Path(fine_tune["work"])
    reject_placeholder_run(menu)
    saving = {
        Path(get_flag(argv, "--output")).parent.name: gpu.spawn(argv)
        for argv in bases
        if not Path(get_flag(argv, "--output")).is_file()
    }
    failed = {}
    try:
        if not rows_report(rows).is_file():
            logger.info("rows: %s", build_rows.remote(teacher, menu, rows, symmetries))
        report = drive_sft.remote(**fine_tune)
        logger.info("fine-tune: %s", report)
    finally:
        # A base eval left running would stop with the app when this function raises.
        for name, call in saving.items():
            try:
                call.get()
            except Exception as error:
                failed[f"base {name}"] = repr(error)
                logger.error("base eval %s failed: %r", name, error)
    volume.reload()
    calls = {}
    for compare in compares:
        folder = Path(get_flag(compare, "--output"))
        if not (folder / "comparison.txt").is_file():
            saved = "--base" in compare and Path(get_flag(compare, "--base")).is_file()
            calls[folder.name] = (gpu if saved else gpu_pair).spawn([*compare, "--adapter", report["adapter"]])
    if dev:
        calls["dev"] = drive_set.spawn("score", report["merged"], str(work / "vllm"), dev)
    if expert:
        # A round samples many answers a row: one that loses most of them to the budget keeps few rows for its cost.
        mode = expert["answer_mode"]
        gate = next((Path(get_flag(c, "--output")) for c in compares if get_flag(c, "--answer_mode") == mode), None)
        if gate is not None and gate.name in calls:
            try:
                report[gate.name] = calls.pop(gate.name).get()
            except Exception as error:
                failed[gate.name] = repr(error)
        volume.reload()
        if gate is None or not (gate / "trained.json").is_file():
            failed["expert"] = f"held: no {mode} compare left the fine-tune's answers to check their cut share on"
        elif (cut := resolve_cut_share(gate)) > cut_limit:
            failed["expert"] = (
                f"held: {cut:.0%} of the fine-tune's answers in {gate} ran past the answer budget, more than "
                f"--cut-limit {cut_limit:.0%}"
            )
        else:
            calls["expert"] = drive_rounds.spawn("expert", expert | {"start": report["merged"]})
    for name, call in calls.items():
        try:
            report[name] = call.get()
        except Exception as error:
            failed[name] = repr(error)
    if failed:
        raise RuntimeError(f"steps of the pass failed after its fine-tune {report}: {failed}")
    return report


@app.function(image=halo_image, cpu=4, memory=32768, volumes={VOLUME: volume}, timeout=2 * 3600)
def stage() -> str:
    """Cache Inkling-2-Mini at its pinned commit in the volume's Hub cache (the release is public: no token); returns
    its folder."""
    volume.reload()
    try:
        return snapshot_download(BASE_MODEL, revision=BASE_REVISION)
    finally:
        volume.commit()


@app.function(image=halo_image, cpu=4, memory=32768, volumes={VOLUME: volume}, timeout=2 * 3600)
def build_rows(teacher: str, menu: str, out: str, symmetries: list[int]) -> dict:
    """``sft rows`` on the volume: the SFT rows of ``teacher`` on ``menu`` into ``out``, with their report (lengths in
    the cached release's tokens included) beside them; returns the report."""
    volume.reload()
    try:
        tokenizer = snapshot_download(BASE_MODEL, revision=BASE_REVISION, local_files_only=True)
        argv = ["python", "-m", "competition.cocsim.sft", "rows", teacher, "--menu", menu, "--out", out]
        argv += ["--tokenizer", tokenizer, *(["--symmetries", *map(str, symmetries)] if symmetries else [])]
        subprocess.run(argv, cwd=WORKSPACE, check=True)
    finally:
        volume.commit()
    return json.loads(rows_report(out).read_text())


@app.function(image=halo_image, cpu=CPUS, memory=65536, volumes={VOLUME: volume}, timeout=6 * 3600)
def export_model(model: str, out: str, harness: dict) -> dict:
    """transfer.export_chain of the merged ``model`` into ``out``; returns the manifest."""
    volume.reload()
    try:
        return export_chain(model, out, release=BASE_MODEL, revision=BASE_REVISION, harness=harness)
    finally:
        volume.commit()


def merge_adapter(adapter, output, revision):
    """Halo's streaming merge of ``adapter`` into ``output``, its base read at ``revision`` when that is set."""
    argv = ["python", "scripts/after_training/merge_peft_adapters.py", "--streaming", "--adapter_dir", str(adapter)]
    argv += ["--output_dir", str(output), *(["--base_revision", revision] if revision else [])]
    subprocess.run(argv, cwd=WORKSPACE, check=True)


# The cores and memory of the cpu function, where every merge the source made ran.
@app.function(image=halo_image, cpu=CPUS, memory=65536, volumes={VOLUME: volume}, timeout=6 * 3600)
def import_model(folder: str) -> str:
    """transfer.import_chain of the export ``folder`` onto the release ``setup`` cached; returns the merged path."""
    volume.reload()
    try:
        snapshot = snapshot_download(BASE_MODEL, revision=BASE_REVISION, local_files_only=True)
        merged = import_chain(
            folder, release=BASE_MODEL, revision=BASE_REVISION, snapshot=snapshot, merge=merge_adapter
        )
    finally:
        volume.commit()
    return str(merged)


@app.function(image=halo_image, cpu=CPUS, memory=65536, volumes={VOLUME: volume}, timeout=6 * 3600)
def merge_partial_model(adapter: str) -> str:
    """transfer.merge_partial of the checkpoint ``adapter``; returns the merged folder."""
    volume.reload()
    try:
        return str(merge_partial(adapter, release=BASE_MODEL, revision=BASE_REVISION, merge=merge_adapter))
    finally:
        volume.commit()


def reject_export_read(step):
    """Refuse ``step``, which builds prompts or plays battles from the table export, in a workspace the export may not
    reach (EXPORT_PROFILES)."""
    if not SHIPS_EXPORT:
        raise ValueError(
            f"{step} reads the client's table export, which only the workspaces of the Modal profiles {EXPORT_PROFILES}"
            " receive: launch it with MODAL_PROFILE set to one of them"
        )


def reject_train_gpus(train_gpus):
    """Refuse a fine-tune on ``train_gpus`` GPUs unless one of the gpu and gpus functions has that many H200s."""
    if train_gpus not in (1, TRAIN_GPUS):
        raise ValueError(f"--train-gpus is 1 or {TRAIN_GPUS}, the H200s of the gpu and gpus functions")


def checkout_state():
    """The local checkout's commit and whether competition/cocsim differs from it; both None without git."""
    git = ["git", "-C", str(HERE)]
    try:
        sha = subprocess.run([*git, "rev-parse", "HEAD"], capture_output=True, text=True, check=True).stdout
        status = subprocess.run([*git, "status", "--porcelain", "--", "."], capture_output=True, text=True, check=True)
    except (OSError, subprocess.CalledProcessError):
        return {"git_sha": None, "dirty": None}
    return {"git_sha": sha.strip(), "dirty": bool(status.stdout.strip())}


@app.local_entrypoint()
def setup():
    """Prepare a workspace for every other entry point: the Volume and Inkling-2-Mini's release in its Hub cache."""
    logging.basicConfig(level=logging.INFO)
    logger.info("volume %s: %s", VOLUME_NAME, stage.remote())


@app.local_entrypoint()
def rows(teacher: str, menu: str, out: str, symmetries: str = ""):
    """Build the SFT rows of ``teacher`` (records on the volume or in the image) on ``menu`` into ``out`` on the volume,
    and beside them the report ``sft`` checks them against; symmetries are a space-separated list of turns for records
    stored at sym 0, none when empty."""
    reject_export_read("rows")
    logging.basicConfig(level=logging.INFO)
    logger.info("%s", build_rows.remote(teacher, menu, out, [int(sym) for sym in symmetries.split()]))


@app.local_entrypoint()
def sft(
    work: str,
    rows: str,
    menu: str,
    cocsim: str = IMAGE_COCSIM,
    epochs: float = 0.0,
    split: str = "dev",
    seeds: str = "0",
    dev_answers: int = 0,
    cap: int = ANSWER_TOKENS,
    train_gpus: int = 1,
    start: str = "",
):
    """Fine-tune Inkling-2-Mini, or the merged fine-tune ``start`` on the volume, on ``rows`` (``sft rows`` on
    ``menu``) into ``work``, on one H200 or data parallel on TRAIN_GPUS. Epochs 0 keep the recipe's; an empty split
    skips the adapter's eval; seeds are a space-separated list of the eval's sampling seeds. Dev answers per dev row
    also score the merged model through vLLM (as vllm_score and each expert round do, sampling seed 0, the suite's
    battle seeds), none when 0. With neither the eval nor dev answers it reads no table export, so it runs in any
    workspace."""
    reject_train_gpus(train_gpus)
    if split or dev_answers:
        reject_export_read("sft's eval or dev answers")
    logging.basicConfig(level=logging.INFO)
    recipe = f"{RECIPES}/sft-inkling2-mini.yaml"
    dev = dev_settings(menu, dev_answers, cap, cocsim) if dev_answers else {}
    report = drive_sft.remote(recipe, rows, work, epochs, cocsim, menu, split, seeds.split(), dev, train_gpus, start)
    logger.info("%s", report)


@app.local_entrypoint()
def score(
    output: str,
    menu: str,
    cocsim: str = IMAGE_COCSIM,
    split: str = "dev",
    seeds: str = "0",
    adapter: str = "",
    model: str = "",
    answer_mode: str = "think",
):
    """Score Inkling-2-Mini, an adapter on it, or a merged model folder on the volume, on one suite set."""
    reject_export_read("score")
    chosen = {"adapter": adapter or None, "model": model or None, "answer_mode": answer_mode}
    gpu.remote(eval_argv(output, cocsim, menu, split, seeds.split(), **chosen))


@app.local_entrypoint()
def compare(
    folder: str,
    menu: str,
    adapter: str = "",
    model: str = "",
    sets: str = "",
    seeds: str = "",
    cocsim: str = IMAGE_COCSIM,
    answer_mode: str = "think",
    limit: int = 0,
    dry_run: bool = False,
    base: str = "",
):
    """Score Inkling-2-Mini and a trained model (an adapter on it, a merged model folder on the volume, or both) side
    by side into ``folder`` with compare.py; sets and seeds are space-separated, empty for compare's. ``--dry-run``
    takes a placeholder menu and marks the table no score. ``--base`` names the base's eval under the same flags on
    the volume: reused when it is there, leaving one of the two H200s idle, and saved there otherwise."""
    reject_export_read("compare")
    if not (adapter or model):
        raise ValueError("compare needs the trained model: --adapter, --model or both")
    gpu_pair.remote(compare_argv(folder, menu, cocsim, answer_mode, adapter, model, sets, seeds, limit, dry_run, base))


@app.local_entrypoint()
def floor(menu: str, out: str, split: str = "dev", draws: int = 4, seed: int = 0, cocsim: str = IMAGE_COCSIM):
    """Check each loadout of ``menu`` for what it leaves out of a full army and score it on ``split``'s bases with
    plans no model wrote (floor.py), over CPUS processes, into ``out`` on the volume; a placeholder menu is taken."""
    reject_export_read("floor")
    argv = ["python", "-m", "competition.cocsim.floor", "--menu", menu, "--out", out, "--set", split]
    cpu.remote([*argv, "--draws", str(draws), "--seed", str(seed), "--cocsim", cocsim, "--workers", str(CPUS)])


@app.local_entrypoint()
def vllm_score(
    model: str,
    folder: str,
    menu: str,
    cocsim: str = IMAGE_COCSIM,
    split: str = "dev",
    answers: int = 8,
    cap: int = ANSWER_TOKENS,
    seed: int = 0,
    battle_seeds: str = "",
    answer_mode: str = "think",
):
    """Score a checkpoint folder on the volume from vLLM answers; battle seeds are a space-separated list, empty for the
    suite's."""
    reject_export_read("vllm_score")
    logging.basicConfig(level=logging.INFO)
    battle = [int(s) for s in battle_seeds.split()]
    settings = {"split": split, "answers": answers, "cap": cap, "seed": seed, "cocsim": cocsim, "battle_seeds": battle}
    settings |= {"menu": menu, "answer_mode": answer_mode}
    logger.info("summary: %s", drive_set.remote("score", model, folder, settings))


@app.local_entrypoint()
def rescore(
    model: str,
    folder: str,
    name: str,
    menu: str,
    cocsim: str = IMAGE_COCSIM,
    split: str = "dev",
    battle_seeds: str = "",
    answer_mode: str = "think",
):
    """Play ``folder``'s vLLM answers from ``model`` in ``answer_mode`` again under ``cocsim``, into
    ``{stem}-score-{name}.json``; battle seeds are a space-separated list, empty for the suite's."""
    reject_export_read("rescore")
    logging.basicConfig(level=logging.INFO)
    battle = [int(s) for s in battle_seeds.split()]
    settings = {"split": split, "cocsim": cocsim, "battle_seeds": battle, "name": name, "answer_mode": answer_mode}
    settings["menu"] = menu
    logger.info("summary: %s", drive_set.remote("rescore", model, folder, settings))


@app.local_entrypoint()
def pool(
    model: str,
    folder: str,
    menu: str,
    cocsim: str = IMAGE_COCSIM,
    answers: int = 4,
    keep: int = 2,
    cap: int = ANSWER_TOKENS,
    in_flight: int = 64,
    shards: int = 1,
    seed: int = 1,
    battle_seeds: str = "",
    answer_mode: str = "think",
):
    """One expert-iteration draw without the fine-tune (rounds.best_of_pool): its legality, scores, kept rows,
    throughput and step times, as a round from ``model`` with seed ``seed`` would draw them on ``shards`` B200s; battle
    seeds are a space-separated list, empty for the suite's."""
    reject_export_read("pool")
    logging.basicConfig(level=logging.INFO)
    settings = {"answers": answers, "keep": keep, "cap": cap, "in_flight": in_flight, "shards": shards}
    settings |= {"workers": CPUS, "seed": seed, "menu": menu, "answer_mode": answer_mode}
    settings |= {"cocsim": cocsim, "battle_seeds": [int(s) for s in battle_seeds.split()]}
    logger.info("%s", drive_set.remote("pool", model, folder, settings))


@app.local_entrypoint()
def rounds(
    start: str,
    work: str,
    rounds: int,
    rows: int,
    menu: str,
    cocsim: str = IMAGE_COCSIM,
    recipe: str = f"{RECIPES}/offline-grpo-inkling2-mini.yaml",
    group: int = 8,
    seed: int = 0,
    battle_seeds: str = "",
    dev_answers: int = 0,
    violation_penalty: float = 0.0,
    from_release: bool = False,
):
    """Battle seeds are a space-separated list, empty for the suite's; dev answers per dev row score each round's
    model through vLLM, none when 0. ``start`` is a merged fine-tune unless ``from_release``."""
    reject_export_read("rounds")
    settings = {
        "start": start,
        "recipe": recipe,
        "work": work,
        "menu": menu,
        "rounds": rounds,
        "rows": rows,
        "group": group,
        "seed": seed,
        "cocsim": cocsim,
        "battle_seeds": [int(s) for s in battle_seeds.split()],
        "dev_answers": dev_answers,
        "violation_penalty": violation_penalty,
        "from_release": from_release,
    }
    logging.basicConfig(level=logging.INFO)
    logger.info("the last round's model: %s", drive_rounds.remote("grpo", settings))


@app.local_entrypoint()
def expert(
    start: str,
    work: str,
    rounds: int,
    menu: str,
    cocsim: str = IMAGE_COCSIM,
    first: int = 1,
    answers: int = 32,
    keep: int = 2,
    cap: int = ANSWER_TOKENS,
    in_flight: int = 8,
    shards: int = 4,
    train_gpus: int = TRAIN_GPUS,
    seed: int = 0,
    battle_seeds: str = "",
    dev_answers: int = 8,
    answer_mode: str = "think",
    from_release: bool = False,
):
    """Expert iteration from a merged fine-tune on the volume, or another model with ``from_release``
    (rounds.run_expert_rounds), rounds ``first`` to ``rounds``, each round's answers drawn on ``shards`` B200s at once
    and its fine-tune run on one H200 or on TRAIN_GPUS; battle seeds are a space-separated list, empty for the
    suite's."""
    reject_export_read("expert")
    reject_train_gpus(train_gpus)
    settings = expert_settings(
        start,
        work,
        rounds,
        menu,
        cocsim=cocsim,
        first=first,
        answers=answers,
        keep=keep,
        cap=cap,
        in_flight=in_flight,
        shards=shards,
        train_gpus=train_gpus,
        seed=seed,
        battle_seeds=[int(s) for s in battle_seeds.split()],
        dev_answers=dev_answers,
        answer_mode=answer_mode,
        from_release=from_release,
    )
    logging.basicConfig(level=logging.INFO)
    logger.info("the last round's model: %s", drive_rounds.remote("expert", settings))


@app.local_entrypoint()
def conduct(
    folder: str,
    wait: str,
    settle: int = 0,
    work: str = "",
    start: str = "",
    symmetries: str = "0 1 2 3 4 5 6 7",
    epochs: float = 1.0,
    train_gpus: int = TRAIN_GPUS,
    sets: str = "heldout",
    seeds: str = "0",
    answer_modes: str = "think plan cap1024",
    cut_limit: float = 0.1,
    dev_answers: int = 8,
    rounds: int = 1,
    cap: int = ANSWER_TOKENS,
    cocsim: str = IMAGE_COCSIM,
):
    """Run a teacher pass's chain on Modal alone (drive_pass), so it needs no laptop: once every path of ``wait``
    (space-separated, such as the pass's DONE marker, or the merge.done of the run ``start`` names) is on the volume
    and none has changed for ``settle`` seconds (for files written in no fixed order, name them all), the SFT rows of
    ``folder``/teacher.jsonl on ``folder``/menu.json at ``symmetries`` into ``work``/rows.jsonl, the fine-tune on them
    (on the release, or on the merged fine-tune ``start``) into ``work`` (``folder``/warm-start when empty), then at
    once its adapter's compare on ``sets`` at sampling ``seeds`` in each of ``answer_modes``
    (prompt.resolve_answer_mode's names) into ``work``/compare (think) or ``work``/compare-MODE, against the base's
    eval saved once for all of ``folder``'s runs in ``folder``/base/SETS-MODE-seedSEEDS, started after the wait; the
    merged model's dev score from ``dev_answers`` answers a row (none when 0) and ``rounds`` expert rounds from it into
    ``work``-expert (none when 0). The rounds start once the think compare ends, and are held when more than
    ``cut_limit`` of the fine-tune's think answers there ran past the answer budget. A rerun with the same arguments
    picks up from what the volume holds."""
    reject_export_read("conduct")
    reject_train_gpus(train_gpus)
    if not wait.split():
        raise ValueError(
            "--wait names no path: name the file the pass writes last, so nothing starts on partial files"
        )
    if start and not work:
        raise ValueError(
            "--start needs its own --work: the run from the release trains in --folder's warm-start, and two "
            "fine-tunes of other models cannot share one folder"
        )
    modes = answer_modes.split()
    if len(set(modes)) != len(modes):
        raise ValueError(f"--answer-modes {answer_modes!r} names a mode twice: its compares would share one folder")
    if rounds and "think" not in modes:
        raise ValueError("expert rounds sample in think and wait for its compare: --answer-modes must name think")
    menu, work = f"{folder}/menu.json", work or f"{folder}/warm-start"
    fine_tune = {"recipe": f"{RECIPES}/sft-inkling2-mini.yaml", "rows": f"{work}/rows.jsonl", "work": work}
    fine_tune |= {"epochs": epochs, "cocsim": cocsim, "menu": menu, "split": "", "seeds": [], "dev": {}}
    fine_tune |= {"train_gpus": train_gpus, "start": start}
    asked = {"sets": sets, "seeds": seeds}
    saved = {
        mode: f"{folder}/base/{'-'.join(sets.split())}-{mode}-seed{'-'.join(seeds.split())}/base.json"
        for mode in modes
    }
    bases = [compare_argv(saved[mode], menu, cocsim, mode, step="base", **asked) for mode in modes]
    compares = [
        compare_argv(
            f"{work}/compare{'' if mode == 'think' else f'-{mode}'}",
            menu,
            cocsim,
            mode,
            model=start,
            base=saved[mode],
            **asked,
        )
        for mode in modes
    ]
    dev = dev_settings(menu, dev_answers, cap, cocsim) if dev_answers else {}
    expert = {}
    if rounds:
        expert = expert_settings(
            "", f"{work}-expert", rounds, menu, cocsim=cocsim, cap=cap, train_gpus=train_gpus, dev_answers=dev_answers
        )
    logging.basicConfig(level=logging.INFO)
    symmetries = [int(sym) for sym in symmetries.split()]
    logger.info(
        "%s",
        drive_pass.remote(
            wait.split(),
            settle,
            f"{folder}/teacher.jsonl",
            symmetries,
            fine_tune,
            bases,
            compares,
            dev,
            expert,
            cut_limit,
        ),
    )


@app.local_entrypoint()
def export(model: str, out: str = ""):
    """Export the merged ``model`` as the adapters that made it (transfer.export_chain) into ``out``, by default
    /vol/cocsim/exports/ and the model's run folder under /vol/cocsim, with the model's folder name when it is not
    ``merged`` (a partial merge's), and print the command that downloads it."""
    logging.basicConfig(level=logging.INFO)
    run, root = Path(model).parent, Path(VOLUME) / "cocsim"
    parts = list(run.relative_to(root).parts if run.is_relative_to(root) else [run.name])
    parts += [] if Path(model).name == "merged" else [Path(model).name]
    out = os.path.normpath(out or root / "exports" / "-".join(parts))
    if not Path(out).is_relative_to(VOLUME):
        raise ValueError(f"--out {out} is not on the volume, which is mounted at {VOLUME}: the export would be lost")
    manifest = export_model.remote(model, out, checkout_state())
    logger.info("exported %s adapters of round %s, dev %s", len(manifest["chain"]), manifest["round"], manifest["dev"])
    print(f"modal volume get {VOLUME_NAME} {Path(out).relative_to(VOLUME)} .")  # noqa: T201 - the next command


@app.local_entrypoint()
def merge(adapter: str, partial: bool = False):
    """Merge ``adapter``, a checkpoint of a fine-tune that stopped short, into merged-step<N> beside its train folder,
    marked partial with its step and the run's max_steps, which ``export`` carries; ``--partial`` says the run is
    unfinished. A finished run merges in its own sft step."""
    if not partial:
        raise ValueError(
            "merge takes a checkpoint of a run that stopped short, with --partial; a finished run merges in sft"
        )
    logging.basicConfig(level=logging.INFO)
    print(merge_partial_model.remote(adapter))  # noqa: T201 - the merged model's path


@app.local_entrypoint()
def import_adapter(folder: str):
    """Merge the export ``folder`` (``modal volume put`` onto this workspace's volume) onto the release ``setup``
    cached, checked against its manifest, and print the merged model's path."""
    logging.basicConfig(level=logging.INFO)
    print(import_model.remote(folder))  # noqa: T201 - the merged model's path
