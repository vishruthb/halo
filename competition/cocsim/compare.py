"""Base Inkling-2-Mini and a trained model side by side on the menu task: ``run --adapter REPO --menu MENU --output
FOLDER`` scores both with evaluate.py under the same flags, on a GPU each at once when the node has two, into
FOLDER/base.json and FOLDER/trained.json, the base taken from a saved eval with ``--base``; ``base`` saves one;
``report FOLDER`` prints their table and writes it there as comparison.txt and comparison.json; ``pair`` that of two
saved evals each at its own temperature and top_p. A difference's interval is a bootstrap over bases, paired by row."""

import argparse
import json
import logging
import os
import random
import subprocess
import sys
import time
from pathlib import Path

import torch

from halo.log import configure_cli_logging

from .evaluate import bootstrap, summarize
from .generation import BASE_MODEL, BASE_REVISION
from .tables import require_outside_repository

logger = logging.getLogger(__name__)

# The suite's sets no model is chosen on: heldout_sym, the heldout bases under all 8 symmetries, is 8 times heldout.
EVAL_SETS = ("heldout", "real", "shift")
SEEDS = (0, 1, 2)
MODELS = ("base", "trained")
# A result's fields both models must share for their rows to be the same questions asked the same way.
CONDITIONS = ("suite", "sets", "limit", "battle_seeds", "cocsim", "menu", "dry", "export_sha256", "sampling", "seeds")
# The sampling fields pair lets the two models differ in, each sampled at the setting it does best at; the answer
# budget and mode stay part of the question.
TUNED = ("temperature", "top_p")
# The table's metric rows: (summary metric, label, scale, decimals). Shares and destruction show in percent.
SHOWN = (
    ("score", "clamped score", 1, 3),
    ("strict", "strict score", 1, 3),
    ("protocol", "protocol score", 1, 3),
    ("legal", "legal answers %", 100, 1),
    ("stars", "stars", 1, 3),
    ("percent", "destruction %", 1, 1),
    ("three_stars", "three stars %", 100, 1),
)
# The metrics whose trained-minus-base difference is bootstrapped.
PAIRED = ("score", "strict", "protocol")
# The violation kinds the suite's protocol does not call invalid: the protocol score keeps the clamped score of an answer
# holding only these and scores any other violation 0. A sequence violation counts as invalid, since a hero, siege
# machine or Clan Castle dropped twice brings units beyond the loadout.
PROTOCOL_REPAIRED = ("unsorted", "excess")
# The violations that leave an answer the rules read nothing to play (plan.VIOLATIONS), each a share row.
NOTHING_PLAYS = (("unparseable", "not JSON"), ("loadout", "no loadout"), ("empty", "no action left"))
TOP_PICKS = 3
# A table column's width: the widest cell, a signed difference such as "+0.375 [+0.250, +0.500]", and a gap.
WIDTH = 26


def eval_command(shared, output, trained=()):
    """evaluate.py's command scoring the model the flags ``trained`` name (Inkling-2-Mini at its pinned commit when
    none) under the flags ``shared`` into ``output``."""
    return [sys.executable, "-m", f"{__package__}.evaluate", *shared, *trained, "--output", str(output)]


def eval_commands(folder, trained, shared, base=None):
    """Each model's eval command still to run under the flags ``shared``: Inkling-2-Mini at its pinned commit into
    ``base`` (``folder``/base.json when None), none when that saved eval exists, then the model the flags ``trained``
    name into ``folder``/trained.json."""
    commands = {} if base and Path(base).is_file() else {"base": eval_command(shared, base or folder / "base.json")}
    return commands | {"trained": eval_command(shared, folder / "trained.json", trained)}


def is_base(result):
    """Whether ``result`` scored Inkling-2-Mini at its pinned commit with no adapter."""
    return (result["model"], result["revision"], result["adapter"]) == (BASE_MODEL, BASE_REVISION, None)


def read_base(path):
    """The saved eval at ``path``, refused unless it scored Inkling-2-Mini at its pinned commit with no adapter."""
    result = json.loads(Path(path).read_text())
    if not is_base(result):
        raise ValueError(
            f"{path} scored {described(result)}, not {BASE_MODEL} at {BASE_REVISION}: "
            "name an eval of the base for --base"
        )
    return result


def start_eval(model, argv, folder, device):
    """(log, process) of ``model``'s eval, started with its output in ``folder``/<model>.log, on the visible GPU
    ``device`` when given."""
    log = folder / f"{model}.log"
    logger.info("%s eval%s started; its log is %s", model, "" if device is None else f" on GPU {device}", log)
    env = os.environ | ({} if device is None else {"CUDA_VISIBLE_DEVICES": device})
    with log.open("w") as f:
        return log, subprocess.Popen(argv, stdout=f, stderr=subprocess.STDOUT, env=env)


def wait_evals(running):
    """Wait for every eval of ``running`` ({model: (log, process)}); raises as soon as one fails, stopping the rest."""
    while running:
        for model, (log, process) in list(running.items()):
            if process.poll() is None:
                continue
            del running[model]
            if process.returncode:
                for _, other in running.values():
                    other.terminate()
                raise RuntimeError(f"the {model} eval exited with {process.returncode}: its log is {log}")
        if running:
            time.sleep(10)


def run_evals(commands, folder):
    """Run each model's eval: at once, one visible GPU each, when the node has as many, else one after the other.
    Raises on a node with no GPU, where the evals would sample on the CPU."""
    count = torch.cuda.device_count()
    if not count:
        raise RuntimeError("compare samples on GPUs and this node shows none: run it where CUDA sees a GPU")
    visible = os.environ.get("CUDA_VISIBLE_DEVICES")
    # torch counts only the visible devices that exist, so a listed one past them is never handed out.
    devices = (visible.split(",") if visible else [str(i) for i in range(count)])[:count]
    if len(devices) >= len(commands):
        started = zip(commands.items(), devices, strict=False)
        wait_evals({model: start_eval(model, argv, folder, device) for (model, argv), device in started})
        return
    for model, argv in commands.items():
        wait_evals({model: start_eval(model, argv, folder, None)})


def conditions(result, tuned=()):
    """``result``'s CONDITIONS, its sampling without the fields ``tuned``."""
    sampling = {key: value for key, value in result["sampling"].items() if key not in tuned}
    return {key: result.get(key) for key in CONDITIONS} | {"sampling": sampling}


def require_comparable(results, tuned=()):
    """``results`` ({model: result}), refused when base and trained were scored under different CONDITIONS, the
    sampling fields ``tuned`` aside, or on different rows."""
    held = [conditions(results[model], tuned) for model in MODELS]
    if differ := [key for key in CONDITIONS if held[0][key] != held[1][key]]:
        aside = f" ({' and '.join(tuned)} aside)" if tuned else ""
        remedy = "score both again with one command, or give --base a base eval saved under the trained one's flags"
        # Evals each sampled at its own temperature and top_p, such as a pair's folder, compare only as a pair.
        if not tuned and conditions(results["base"], TUNED) == conditions(results["trained"], TUNED):
            remedy += ", or compare them with pair, which names each one's sampling"
        raise ValueError(f"base and trained were scored under different {differ}{aside}: {remedy}")
    answered = [{(r["seed"], r["row"]) for r in results[model]["rows"]} for model in MODELS]
    if answered[0] != answered[1]:
        raise ValueError("base and trained answered different rows: score both again with one command")
    return results


def read_results(folder):
    """{model: result} of the evals in ``folder``; raises when they were scored under different conditions or on
    different rows."""
    return require_comparable({model: json.loads((Path(folder) / f"{model}.json").read_text()) for model in MODELS})


def read_pair(trained, base):
    """{model: result} of the trained model's saved eval at ``trained`` and the base's at ``base``, each sampled at its
    own temperature and top_p; raises when ``base`` scored another model or ``trained`` the base, or when they differ
    in another condition or in the rows answered."""
    results = {"base": read_base(base), "trained": json.loads(Path(trained).read_text())}
    if is_base(results["trained"]):
        raise ValueError(
            f"{trained} scored the base, {described(results['trained'])}: name the trained model's eval for --trained"
        )
    return require_comparable(results, TUNED)


def resolve_cut_share(folder):
    """The share of the trained model's answers in ``folder`` that the answer budget cut."""
    rows = json.loads((Path(folder) / "trained.json").read_text())["rows"]
    return sum(r["finish_reason"] == "length" for r in rows) / len(rows)


def protocol_score(row):
    """``row``'s clamped score when it holds no violation the suite's protocol calls invalid, else 0."""
    return row["score"] if set(row["violations"]) <= set(PROTOCOL_REPAIRED) else 0.0


def over_bases(rows, value):
    """The mean of ``value`` over the bases of ``rows`` (each base the mean of its rows) and its bootstrap interval over
    bases, drawn from a fixed seed as each summary's are."""
    by_base = {}
    for r in rows:
        by_base.setdefault(r["base"], []).append(value(r))
    means = [sum(values) / len(values) for values in by_base.values()]
    return {"mean": sum(means) / len(means), "ci95": bootstrap(means, random.Random(0))}


def paired_difference(base_rows, trained_rows, metric):
    """Trained minus base on ``metric`` over bases, rows matched by seed and row."""
    trained = {(r["seed"], r["row"]): r[metric] for r in trained_rows}
    return over_bases(base_rows, lambda r: trained[r["seed"], r["row"]] - r[metric])


def compare(results):
    """Per set, each model's summary with its protocol score, its clamped score by seed and its most picked loadouts,
    and the paired differences."""
    out = {}
    for name in results["base"]["sets"]:
        rows = {
            model: [r | {"protocol": protocol_score(r)} for r in results[model]["rows"] if r["set"] == name]
            for model in MODELS
        }
        models = {}
        for model in MODELS:
            summary = results[model]["by_set"][name] | {"protocol": over_bases(rows[model], protocol_score)}
            by_seed = {seed: [r for r in rows[model] if r["seed"] == seed] for seed in results[model]["seeds"]}
            picks = sorted(summary["by_loadout"].items(), key=lambda kv: (-kv[1]["share"], kv[0]))
            models[model] = {
                "summary": summary,
                "score_by_seed": {str(seed): summarize(seeded)["score"]["mean"] for seed, seeded in by_seed.items()},
                "top_picks": picks[:TOP_PICKS],
            }
        differences = {metric: paired_difference(rows["base"], rows["trained"], metric) for metric in PAIRED}
        out[name] = {"models": models, "difference": differences}
    return out


def interval(value, scale=1, decimals=3, signed=False):
    """``value``'s mean and 95% interval times ``scale``, to ``decimals`` places, signed when ``signed``."""
    spec = f"{'+' if signed else ''}.{decimals}f"
    low, high = (scale * x for x in value["ci95"])
    return f"{scale * value['mean']:{spec}} [{low:{spec}}, {high:{spec}}]"


def described(result):
    """The model a result scored, with the adapter on it and the pin it was read at."""
    model = f"{result['model']} at {result['revision'] or 'a local folder'}"
    if not result["adapter"]:
        return model
    pin = ", ".join(f"{key} {value[:12]}" for key, value in result["adapter_pin"].items())
    return f"{model}, adapter {result['adapter']} ({pin})"


def render(results, comparison):
    """The comparison as a plain-text table: what was scored and how, then one block per set."""
    base = results["base"]
    menu, sampling = base["menu"], base["sampling"]
    # A pair's models each sampled at its own temperature and top_p: the header then names both settings.
    settings = {model: ", ".join(f"{key} {results[model]['sampling'][key]}" for key in TUNED) for model in MODELS}
    shared = settings["base"] == settings["trained"]
    sampled = settings["base"] if shared else "; ".join(f"{model}: {setting}" for model, setting in settings.items())
    lines = [
        f"menu {menu['name']} (sha256 {menu['sha256'][:12]}), seeds {' '.join(map(str, base['seeds']))}, answers up "
        f"to {sampling['max_new_tokens']} tokens, mode {sampling.get('answer_mode', 'think')}, {sampled}",
        *(f"{model:9}{described(results[model])}" for model in MODELS),
    ]
    if base.get("dry"):
        lines.append("DRY RUN: the command checked end to end, the menu possibly a placeholder; not a score")
    if base["limit"] is not None:
        lines.append(f"PARTIAL: each set's first {base['limit']} rows only; not a score")

    def row(label, cells, last=""):
        return (f"{label:16}" + "".join(f"{cell:{WIDTH}}" for cell in cells) + last).rstrip()

    for name, figures in comparison.items():
        models = figures["models"]
        summaries = {model: models[model]["summary"] for model in MODELS}
        counts = f"{summaries['base']['bases']} bases, {summaries['base']['rows']} answers a model"
        lines += ["", f"{name}: {counts}", row("", MODELS, "trained - base")]
        for metric, label, scale, decimals in SHOWN:
            last = interval(figures["difference"][metric], scale, decimals, signed=True) if metric in PAIRED else ""
            cells = [interval(summaries[model][metric], scale, decimals) for model in MODELS]
            lines.append(row(label, cells, last))
        for key, label in (("violation_rate", "violation rate"), ("unread", "cut or empty")):
            lines.append(row(label, [f"{100 * summaries[model][key]:.1f}%" for model in MODELS]))
        for kind, label in NOTHING_PLAYS:
            lines.append(row(label, [f"{100 * summaries[model]['violations'].get(kind, 0):.1f}%" for model in MODELS]))
        lines.append("loadout picks, share of answers")
        for model in MODELS:
            picks = ", ".join(f"{pick} {100 * value['share']:.0f}%" for pick, value in models[model]["top_picks"])
            lines.append(f"  {model:14}{picks}")
        lines.append("clamped score by seed")
        for model in MODELS:
            by_seed = "  ".join(f"{seed}: {score:.3f}" for seed, score in models[model]["score_by_seed"].items())
            lines.append(f"  {model:14}{by_seed}")
    return "\n".join(lines) + "\n"


def save_comparison(folder, results, **recorded):
    """Print the comparison of ``results`` and write it in ``folder`` as comparison.txt and comparison.json, the json
    holding ``recorded`` beside the models and sets; returns its text."""
    comparison = compare(results)
    text = render(results, comparison)
    described_models = {model: described(results[model]) for model in MODELS}
    saved = {"models": described_models, **recorded, "sets": comparison}
    (folder / "comparison.json").write_text(json.dumps(saved, indent=1))
    (folder / "comparison.txt").write_text(text)
    print(text, end="")  # noqa: T201 - the comparison is the command's output
    return text


def report(folder):
    """Print ``folder``'s comparison and write it there; returns its text."""
    folder = Path(folder)
    return save_comparison(folder, read_results(folder))


def pair(trained, base, folder):
    """Copy the trained model's saved eval at ``trained`` and the base's at ``base``, each sampled at its own
    temperature and top_p, into ``folder``, then print their comparison and write it there with both samplings;
    returns its text. A ``folder`` that holds another eval as base.json or trained.json is refused and left as it was."""
    results = read_pair(trained, base)
    # A folder that holds other evals, such as a run's, keeps them: pair writes its copies into a new folder or over
    # the same evals.
    for model in MODELS:
        held = folder / f"{model}.json"
        if held.is_file():
            try:
                same = json.loads(held.read_text()) == results[model]
            except json.JSONDecodeError as error:
                raise ValueError(
                    f"{held} is not a readable eval ({error}): give pair a new --output folder"
                ) from error
            if not same:
                raise ValueError(f"{held} holds another eval: give pair a new --output folder")
    folder.mkdir(parents=True, exist_ok=True)
    for model in MODELS:
        (folder / f"{model}.json").write_text(json.dumps(results[model], indent=1))
    return save_comparison(folder, results, sampling={model: results[model]["sampling"] for model in MODELS})


def flags(args, keys):
    """The ``--key value`` flags of each of ``keys`` that ``args`` sets."""
    return [flag for key in keys if getattr(args, key) is not None for flag in (f"--{key}", str(getattr(args, key)))]


def shared_flags(args):
    """The evaluate.py flags both models answer under."""
    shared = ["--menu", args.menu, "--set", *args.set, "--seed", *map(str, args.seed)]
    shared += flags(args, ("cocsim", "answer_mode", "max_new_tokens", "temperature", "top_p", "limit"))
    return shared + (["--dry_run"] if args.dry_run else [])


def build_parser():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    steps = p.add_subparsers(dest="step", required=True)
    asked = argparse.ArgumentParser(add_help=False)
    asked.add_argument("--menu", required=True, help="the loadout menu; a placeholder only with --dry_run")
    asked.add_argument("--set", nargs="+", default=EVAL_SETS, help="the suite sets to score")
    asked.add_argument("--seed", type=int, nargs="+", default=SEEDS, help="sampling seeds")
    asked.add_argument("--cocsim", help="the cocsim build (default: the eval's)")
    asked.add_argument("--answer_mode", help="how both models answer (default: the eval's)")
    asked.add_argument("--max_new_tokens", type=int, help="the answer budget (default: the eval's)")
    asked.add_argument("--temperature", type=float, help="the sampling temperature (default: the eval's)")
    asked.add_argument("--top_p", type=float, help="the sampling top_p (default: the eval's)")
    asked.add_argument("--limit", type=int, help="score only each set's first N rows (a smoke run, not a result)")
    asked.add_argument("--dry_run", action="store_true", help="take a placeholder menu; the table is marked no score")
    run = steps.add_parser("run", parents=[asked], help="score base and trained, then report")
    run.add_argument("--adapter", help="the trained LoRA adapter, on Inkling-2-Mini (directory or Hub repo)")
    run.add_argument("--adapter_revision", help="the Hub adapter's revision")
    run.add_argument("--model", help="the trained model's folder, merged (the adapter's base when both are given)")
    run.add_argument(
        "--base", type=Path, help="the base's eval under the same flags: reused when saved there, else saved there"
    )
    run.add_argument("--output", type=Path, required=True, help="the folder for both results, outside the repository")
    base = steps.add_parser("base", parents=[asked], help="save the base's eval for runs to reuse")
    base.add_argument("--output", type=Path, required=True, help="the eval's JSON, outside the repository")
    shown = steps.add_parser("report", help="print and write the comparison of a folder run left")
    shown.add_argument("folder", type=Path)
    paired = steps.add_parser("pair", help="compare two saved evals, each sampled at its own temperature and top_p")
    paired.add_argument("--trained", type=Path, required=True, help="the trained model's saved eval")
    paired.add_argument(
        "--base",
        type=Path,
        required=True,
        help="the base's saved eval under the trained one's flags, temperature and top_p aside",
    )
    paired.add_argument("--output", type=Path, required=True, help="the folder for both evals and their comparison")
    return p


def main():
    p = build_parser()
    args = p.parse_args()
    configure_cli_logging()
    if args.step == "report":
        report(args.folder)
        return
    if args.step == "pair":
        pair(args.trained, args.base, require_outside_repository(args.output, "--output"))
        return
    if args.step == "base":
        output = require_outside_repository(args.output, "--output")
        output.parent.mkdir(parents=True, exist_ok=True)
        run_evals({"base": eval_command(shared_flags(args), output)}, output.parent)
        return
    if not (args.adapter or args.model):
        p.error("run needs the trained model: --adapter, --model or both")
    folder = require_outside_repository(args.output, "--output")
    folder.mkdir(parents=True, exist_ok=True)
    base = args.base and require_outside_repository(args.base, "--base")
    if base:
        base.parent.mkdir(parents=True, exist_ok=True)
    # A saved eval that is no base is refused before the trained model spends a GPU.
    saved = read_base(base) if base and base.is_file() else None
    trained = flags(args, ("adapter", "adapter_revision", "model"))
    run_evals(eval_commands(folder, trained, shared_flags(args), base), folder)
    if base:
        (folder / "base.json").write_text(json.dumps(saved or read_base(base), indent=1))
    report(folder)


if __name__ == "__main__":
    main()
