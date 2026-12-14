"""The eval command: a model's attacks on suite sets, played by cocsim through the cocsim environment. A row is one base
under one symmetry; each sampling seed (--seed) draws one answer per row, played once per battle seed (the suite's). The
rows of every --set are sampled in batches of --batch_size by row index, so the same command gives the same batches and
tokens, and each set is summarized on its own. Scores average within a base, bases weigh equally, and the 95% interval
is a percentile bootstrap over bases. ``reward`` is coceval's 100 * stars + percent; ``score`` is reward / 400 with no
penalty for a violation. An answer plays what it can (plan.Rules.read): ``legal`` is the share that play as written,
with no violation, and ``strict`` scores an answer with any violation 0. The summary counts each violation kind, gives
the reward by the loadout each answer picks, and, for each loadout, the bases on which it was picked most. A plan cocsim
cannot play scores 0, is logged with its plan and counted in the summary's ``unplayed``, so a simulator fault costs that
row, not the run. Each batch lands in a sidecar beside the output once scored, so a rerun of the same eval after a kill
samples only the batches still missing. --dry_run takes a placeholder menu to check the command end to end, and marks
the result dry."""

import argparse
import hashlib
import json
import logging
import os
import random
import statistics
import time
from collections import Counter
from pathlib import Path

from huggingface_hub import snapshot_download

from halo.environments.episodes.episode_keys import EPISODE_INVALID_REASON_KEY, SOLVE_RATE_KEY
from halo.log import configure_cli_logging

from .environment import MAX_REWARD, PLAN_ERROR_KEY, READING_KEY, CocsimEnvironment
from .generation import BASE_MODEL, Sampler, load_policy, resolve_revision
from .menu import reject_placeholder
from .prompt import THINK, resolve_answer_mode
from .rows import episode_context, set_rows
from .scorer import LIBRARY
from .tables import REPO, SUITE, require_outside_repository

logger = logging.getLogger(__name__)

METRICS = ("score", "strict", "reward", "stars", "percent", "legal", "played", "three_stars")
# The answer's generation budget, reasoning included.
MAX_NEW_TOKENS = 8192
BOOTSTRAP_DRAWS = 10_000


def score_answer(env, context, text, reasoning, finish_reason):
    """The eval's verdict on one answer to the episode ``context``, with the loadout it picked and its violations, or
    ``unread`` when the rules never read it (cut at the token cap, or empty). A plan cocsim cannot play scores 0 with
    the reason in ``unplayed``, and is logged with its base and plan so the battle can be replayed."""
    ids, _ = env.reset([env.task(context)], [context])
    try:
        step = env.step(ids, [text], [{"finish_reason": finish_reason, "reasoning": reasoning}])[0]
        metrics = env.rollout_metrics(step.trajectory)
    finally:
        env.cleanup(ids)
    info = step.trajectory.info
    reading = info.get(READING_KEY) or {"loadout": None, "violations": {}, "dropped": 0}
    read = {key: reading[key] for key in ("loadout", "violations", "dropped")} | {"unread": READING_KEY not in info}
    if step.trajectory.episode_invalid:
        reason = info.get(EPISODE_INVALID_REASON_KEY) or "cocsim could not play the plan"
        logger.warning("%s: cocsim could not play the plan, scored 0: %s; plan: %s", context, reason, text)
        legal = metrics["outcome/legal_plan"]
        unplayed = {"legal": legal, "played": 0.0, "plan_error": info.get(PLAN_ERROR_KEY), "unplayed": reason}
        return {**dict.fromkeys(METRICS, 0.0), **unplayed, **read}
    return {
        "score": step.trajectory.total_reward,
        "strict": metrics["outcome/strict_reward"] / MAX_REWARD,
        "reward": metrics["outcome/reward"],
        "stars": metrics["outcome/stars"],
        "percent": metrics["outcome/percent"],
        "legal": metrics["outcome/legal_plan"],
        "played": metrics["outcome/played_plan"],
        "three_stars": metrics[SOLVE_RATE_KEY],
        "plan_error": info.get(PLAN_ERROR_KEY),
        "unplayed": None,
        **read,
    }


def observe(env, base, sym):
    """The conversation the eval asks ``base`` under symmetry ``sym`` in."""
    context = episode_context(base, sym)
    ids, steps = env.reset([env.task(context)], [context])
    env.cleanup(ids)
    return steps[0].observation


def play_turn(env, base, sym, seed, row, turn):
    """Cocsim's verdict on ``turn``, the answer to row ``row`` (``base`` under ``sym``) under sampling seed ``seed``,
    with the answer and the reasoning before it, which shows where a long answer spent its tokens."""
    verdict = score_answer(env, episode_context(base, sym), turn.text, turn.reasoning, turn.finish_reason)
    where = {"base": base, "sym": sym, "seed": seed, "row": row}
    drawn = {"tokens": turn.tokens, "finish_reason": turn.finish_reason, "digest": turn.digest}
    return {**where, **drawn, **verdict, "answer": turn.text, "reasoning": turn.reasoning}


def resolve_adapter(adapter, revision):
    """(local folder, pin) for ``adapter``: a Hub adapter is downloaded at ``revision`` and pinned by the commit read,
    a local folder by its weights' sha256, so a result names the adapter it scored."""
    folder = Path(adapter)
    if folder.is_dir():
        return adapter, {"sha256": hashlib.sha256((folder / "adapter_model.safetensors").read_bytes()).hexdigest()}
    folder = Path(snapshot_download(adapter, revision=revision))
    return str(folder), {"commit": folder.name}


def resolve_model_pin(model):
    """A local model folder's pin, the sha256 of each file's name, size and modification time, so a resumed eval
    refuses rows sampled from weights rewritten since; None for a Hub model, which its commit pins."""
    folder = Path(model)
    if not folder.is_dir():
        return None
    files = sorted(f for f in folder.rglob("*") if f.is_file())
    stats = [(str(f.relative_to(folder)), f.stat().st_size, f.stat().st_mtime_ns) for f in files]
    return {"files": hashlib.sha256(json.dumps(stats).encode()).hexdigest()}


def bootstrap(values, rng):
    """95% percentile interval of the mean of ``values`` over resamples."""
    means = sorted(statistics.fmean(rng.choices(values, k=len(values))) for _ in range(BOOTSTRAP_DRAWS))
    return means[int(0.025 * BOOTSTRAP_DRAWS)], means[int(0.975 * BOOTSTRAP_DRAWS) - 1]


def summarize(records):
    """Each metric's mean over bases (each base the mean of its rows) and its bootstrap interval over bases; the share
    of answers the rules never read (cut or empty, so holding no violation), of answers with any violation, and of
    answers holding each kind; each kind's count; the actions dropped per answer; by the loadout picked (no loadout:
    ``none``), its answers, their share and mean reward; and for each loadout the bases on which it was picked most (a
    tie goes to the first loadout in name order)."""
    by_base, by_loadout, kinds, counts = {}, {}, Counter(), Counter()
    for r in records:
        by_base.setdefault(r["base"], []).append(r)
        by_loadout.setdefault(r["loadout"] or "none", []).append(r["reward"])
        kinds.update(r["violations"].keys())
        counts.update(r["violations"])
    out = {"bases": len(by_base), "rows": len(records), "unplayed": sum(bool(r.get("unplayed")) for r in records)}
    rng = random.Random(0)
    for metric in METRICS:
        per_base = [statistics.fmean(r[metric] for r in rows) for rows in by_base.values()]
        out[metric] = {"mean": statistics.fmean(per_base), "ci95": bootstrap(per_base, rng)}
    out["unread"] = sum(r["unread"] for r in records) / len(records)
    out["violation_rate"] = sum(bool(r["violations"]) for r in records) / len(records)
    out["violations"] = {kind: n / len(records) for kind, n in sorted(kinds.items())}
    out["violation_counts"] = dict(sorted(counts.items()))
    out["dropped"] = sum(r["dropped"] for r in records) / len(records)
    out["by_loadout"] = {
        key: {"answers": len(rewards), "share": len(rewards) / len(records), "reward": statistics.fmean(rewards)}
        for key, rewards in sorted(by_loadout.items())
    }
    picked = Counter()
    for rows in by_base.values():
        chosen = Counter(r["loadout"] or "none" for r in rows)
        picked[min(chosen, key=lambda key: (-chosen[key], key))] += 1
    out["bases_by_top_pick"] = dict(sorted(picked.items()))
    return out


def resume_rows(path, header):
    """The rows an earlier run of the eval ``header`` describes left in the sidecar ``path``, keyed by (seed, row); the
    sidecar is rewritten to hold just those, without the line a kill cut short. Raises when it holds another eval's."""
    header = json.loads(json.dumps(header))
    lines = path.read_text().splitlines() if path.is_file() else []
    if lines and json.loads(lines[0]) != header:
        raise ValueError(f"{path} holds the rows of another eval ({lines[0]}); move it away or pick another --output")
    scored = {}
    for line in lines[1:]:
        try:
            record = json.loads(line)
        except json.JSONDecodeError:
            break
        scored[record["seed"], record["row"]] = record
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text("".join(json.dumps(x) + "\n" for x in (header, *scored.values())))
    return scored


def evaluate(env, sampler, rows, seeds, batch_size, scored, sidecar):
    """Every (seed, row)'s record. Each seed's rows are sampled in batches of ``batch_size`` by row index, so a batch
    holds the same rows in every run. A batch ``scored`` holds whole is reused; any other is sampled again whole and
    written to the open ``sidecar``, so a resumed run gives the tokens an unbroken one gives."""
    records = []
    for seed in seeds:
        for first in range(0, len(rows), batch_size):
            batch = list(enumerate(rows))[first : first + batch_size]
            if all((seed, row) in scored for row, _ in batch):
                records += [scored[seed, row] for row, _ in batch]
                continue
            start = time.monotonic()
            conversations = [observe(env, base, sym) for _, (base, sym) in batch]
            turns = sampler.sample(conversations, seed, [row for row, _ in batch])
            sampled = time.monotonic() - start
            played = [
                play_turn(env, base, sym, seed, row, turn)
                for (row, (base, sym)), turn in zip(batch, turns, strict=True)
            ]
            sidecar.write("".join(json.dumps(record) + "\n" for record in played))
            sidecar.flush()
            records += played
            for r in played:
                illegal = f", violations: {r['plan_error']}" if r["plan_error"] else ""
                illegal += ", unplayed by cocsim" if r["unplayed"] else ""
                logger.info(
                    "seed %s row %s %s sym %s: %s tokens, %s, score %.3f%s",
                    *(seed, r["row"], r["base"], r["sym"], r["tokens"], r["finish_reason"], r["score"], illegal),
                )
            logger.info(
                "seed %s rows %s-%s of %s: %s new tokens at most, sampled in %.0f s, played in %.0f s",
                *(seed, first, first + len(batch) - 1, len(rows), max(r["tokens"] for r in played), sampled),
                time.monotonic() - start - sampled,
            )
    return records


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--model", default=BASE_MODEL, help="the model, or an adapter's base")
    p.add_argument("--revision", help="the Hub model's commit (Inkling-2-Mini's pinned one for it); none for a folder")
    p.add_argument("--adapter", help="a LoRA adapter (directory or Hub repo) trained on --model at --revision")
    p.add_argument("--adapter_revision", help="the Hub adapter's revision (default: its default branch)")
    p.add_argument("--cocsim", type=Path, default=LIBRARY, help="the cocsim library or executable")
    p.add_argument("--menu", type=Path, required=True, help="the loadout menu (menu.py); a placeholder only dry")
    p.add_argument("--set", nargs="+", default=["heldout"], help="the suite sets to score, each summarized on its own")
    p.add_argument("--seed", type=int, nargs="+", required=True, help="sampling seeds, one answer per row each")
    p.add_argument("--battle_seeds", type=int, nargs="+", help="cocsim battle seeds (default: the suite's)")
    p.add_argument("--max_new_tokens", type=int, default=MAX_NEW_TOKENS)
    p.add_argument("--temperature", type=float, default=1.0)
    p.add_argument("--top_p", type=float, default=1.0)
    p.add_argument(
        "--batch_size",
        type=int,
        default=16,
        help="rows sampled together, which fixes the tokens drawn (16 fits an H200)",
    )
    p.add_argument(
        "--answer_mode",
        default=THINK.name,
        help="how the model answers (prompt.resolve_answer_mode): think, plan (no reasoning) or capB (reasoning ended "
        "after B tokens); a model compares with another only in one mode",
    )
    p.add_argument("--limit", type=int, help="score only each set's first N rows (a smoke run, not a result)")
    p.add_argument("--dry_run", action="store_true", help="take a placeholder menu; the result is marked no score")
    p.add_argument("--output", type=Path, required=True, help="results JSON, outside the repository")
    args = p.parse_args()
    configure_cli_logging()
    output = require_outside_repository(args.output, "--output")
    if len(set(args.seed)) != len(args.seed):
        p.error(f"--seed {args.seed} repeats a seed, which would score its rows twice")
    if len(set(args.set)) != len(args.set):
        p.error(f"--set {args.set} repeats a set, which would score its rows twice")
    if args.limit is not None and args.limit < 1:
        p.error(f"--limit {args.limit} keeps no row; give 1 or more, or none for every row")
    revision = resolve_revision(args.model, args.revision)
    mode = resolve_answer_mode(args.answer_mode)

    env = CocsimEnvironment(cocsim=str(args.cocsim), menu=str(args.menu), battle_seeds=args.battle_seeds)
    if not args.dry_run:
        reject_placeholder(env.menu)
    # The set each row belongs to, by row index: a base two sets share is a row of each.
    named = [(name, row) for name in args.set for row in set_rows(env.suite, name)[: args.limit]]
    rows = [row for _, row in named]
    seeds = args.seed
    adapter, adapter_pin = resolve_adapter(args.adapter, args.adapter_revision) if args.adapter else (None, None)
    run = {
        "model": args.model,
        "revision": revision,
        "model_pin": resolve_model_pin(args.model),
        "adapter": args.adapter,
        "adapter_pin": adapter_pin,
        "suite": {"name": env.suite["name"], "version": env.suite["version"], "checksum": env.suite["checksum"]},
        "suite_path": str(SUITE.relative_to(REPO)),
        "sets": args.set,
        "limit": args.limit,
        "battle_seeds": env.battle_seeds,
        "cocsim": {"path": str(args.cocsim), "sha256": env.simulator.sha256},
        "menu": env.menu.pin(),
        **({"dry": True} if args.dry_run else {}),
        "export_sha256": env.tables.sha256,
        "sampling": {
            "max_new_tokens": args.max_new_tokens,
            "temperature": args.temperature,
            "top_p": args.top_p,
            "batch_size": args.batch_size,
            # A think header names no mode, so it matches the sidecars of evals that name none.
            **({} if mode == THINK else {"answer_mode": mode.name}),
        },
    }
    sidecar = output.with_name(f"{output.name}.rows.jsonl")
    scored = resume_rows(sidecar, run)
    logger.info("%s: %s rows already scored", sidecar, len(scored))
    tokenizer, model = load_policy(args.model, revision, adapter)
    sampling = {"max_new_tokens": args.max_new_tokens, "temperature": args.temperature, "top_p": args.top_p}
    sampler = Sampler(tokenizer, model, **sampling, mode=mode)
    with sidecar.open("a") as f:
        records = evaluate(env, sampler, rows, seeds, args.batch_size, scored, f)
    for r in records:
        r["set"] = named[r["row"]][0]
    result = {
        **run,
        "partial": args.limit is not None,
        "seeds": seeds,
        "summary": summarize(records),
        "by_set": {name: summarize([r for r in records if r["set"] == name]) for name in args.set},
        "by_seed": {str(s): summarize([r for r in records if r["seed"] == s]) for s in seeds},
        "rows": records,
    }
    # Written whole and then renamed, so a reader that finds the output (compare's saved base) finds it complete.
    partial = output.with_name(f"{output.name}.partial")
    partial.write_text(json.dumps(result, indent=1))
    os.replace(partial, output)
    logger.info("summary: %s", json.dumps(result["summary"]))


if __name__ == "__main__":
    main()
