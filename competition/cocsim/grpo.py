"""Answers sampled by a vLLM server, for offline GRPO, expert iteration and a quick eval. ``requests`` writes each
drawn training row's prompt, each training base's under a drawn symmetry, or each row of a suite set, as offline GRPO
tokenizes it; ``competition/cocsim/sample.py`` gets the row's answers from the server; ``groups`` keeps each answer
whose stored form renders back to the text sampled, scores it with cocsim and writes prompt / completions / rewards
rows; ``best`` plays every answer and writes each row's best ones as SFT rows in the model's own words; ``score`` plays
every answer as the eval plays one and writes the eval's summary of them."""

import argparse
import json
import logging
import multiprocessing
import statistics
from collections import Counter
from concurrent.futures import ProcessPoolExecutor
from functools import partial
from pathlib import Path

from transformers import AutoConfig, AutoTokenizer, GenerationConfig

from halo.data.chat_render import render_chat_template
from halo.data.conversation import chat_template_kwargs
from halo.data.pipeline.prompt_completion import render_prompt_completions, tokenize_prompt_completions
from halo.data.turn_markers import resolve_eos_token_ids
from halo.environments.rollouts.eval_runner import resolve_request_seed
from halo.log import configure_cli_logging

from .environment import CocsimEnvironment
from .evaluate import score_answer, summarize
from .generation import BASE_MODEL, resolve_revision, split_turn
from .menu import read_menu, reject_placeholder
from .prompt import THINK, messages, resolve_answer_mode
from .rows import episode_context, pool_rows, scouted_base, scouted_training_base, set_rows, training_rows
from .sample import prompt_digest
from .scorer import LIBRARY
from .tables import Tables, read_suite, require_outside_repository

logger = logging.getLogger(__name__)

PENALTY_HELP = "reward points (of 400) off an answer's grade per violation, down to 0 (default 0, as the eval gives)"

# The environment and renderer a ``best`` worker process plays its rows with, set when the process starts.
scoring = {}


class Renderer:
    """Token ids as offline GRPO makes them from a group row: rendered at the answer mode's reasoning effort, each
    completion split off ``prompt + completion`` and tokenized alone, closed by an end-of-turn token. A request's
    prompt ends in the mode's prefix, which each answer continues."""

    def __init__(self, tokenizer, eos_ids, mode=THINK):
        self.tokenizer, self.eos_ids, self.mode = tokenizer, eos_ids, mode
        level = {"reasoning_effort": mode.reasoning_effort}
        kwargs = chat_template_kwargs(level, False, tools_field=None, reasoning_effort_field="reasoning_effort")
        self.render = partial(render_chat_template, tokenizer, **kwargs)
        self.prefix_ids = tokenizer(mode.prefix, add_special_tokens=False)["input_ids"]

    @classmethod
    def load(cls, model, revision, mode=THINK):
        """The renderer of ``model`` at ``revision`` in answer mode ``mode``, ended by the terminators offline GRPO
        resolves for it."""
        tokenizer = AutoTokenizer.from_pretrained(model, revision=revision)
        config = AutoConfig.from_pretrained(model, revision=revision)
        generation = GenerationConfig.from_pretrained(model, revision=revision)
        return cls(tokenizer, resolve_eos_token_ids(tokenizer, config, generation), mode)

    def ids(self, prompt, completions=()):
        """(prompt ids, each completion's ids)."""
        prompt_text, texts = render_prompt_completions(self.render, prompt, [("completions", c) for c in completions])
        return tokenize_prompt_completions(
            prompt_text,
            texts,
            self.tokenizer,
            max_prompt_length=None,
            max_completion_length=None,
            truncation_mode="keep_end",
            joint_boundary=False,
            eos_token_ids=self.eos_ids,
        )

    def request_ids(self, prompt):
        """The ids a request asks the server to continue: the prompt's, then the mode's prefix."""
        return [*self.ids(prompt)[0], *self.prefix_ids]

    def decode(self, token_ids):
        return self.tokenizer.decode(token_ids, skip_special_tokens=False)

    def answer(self, token_ids):
        """(text, reasoning, the turn's ids closed by an end-of-turn token) of one sampled answer, the mode's prefix
        and then the ids sampled; the server may leave out the end-of-turn token it stopped at."""
        ids = [*self.prefix_ids, *token_ids]
        text, reasoning = split_turn(self.decode(ids))
        ended = bool(token_ids) and token_ids[-1] in self.eos_ids
        return text, reasoning, ids if ended else [*ids, self.tokenizer.eos_token_id]


def conversation(env, renderer, request):
    """The episode's opening conversation for ``request``, refused when the request's prompt ids are not it."""
    context = episode_context(request["base"], request["sym"])
    ids, steps = env.reset([env.task(context)], [context])
    env.cleanup(ids)
    prompt = [{"role": m["role"], "content": m["content"]} for m in steps[0].observation]
    if renderer.request_ids(prompt) != request["prompt_token_ids"]:
        raise ValueError(f"row {request['row']}: the request's prompt is not this conversation under this tokenizer")
    return context, prompt


def stored_completion(renderer, prompt, token_ids):
    """(completion, how it stored, its stored ids) of one sampled answer: its assistant turn as a row stores it, "kept"
    when that renders back to the ids sampled, "resplit" when to another split of the same text, "unmatched" when to
    other text, and the ids the turn tokenizes to after the prompt."""
    text, reasoning, sampled = renderer.answer(token_ids)
    # Every answer carries reasoning_content, "" when it has none (rendered alike), so all rows share one schema.
    completion = [{"role": "assistant", "content": text, "reasoning_content": reasoning}]
    stored = renderer.ids(prompt, [completion])[1][0]
    if stored == sampled:
        return completion, "kept", stored
    return completion, "resplit" if renderer.decode(stored) == renderer.decode(sampled) else "unmatched", stored


def build_group(env, renderer, request, answers):
    """One group (the row's conversation, its kept answers and their scores) and a count of answers by what happened
    to them. Left out: "cut" at the token cap (as a whole turn it would train an ending the policy never wrote),
    "unmatched" when the stored answer renders to other text than the one sampled, "unplayed" by cocsim. Kept and
    counted: "resplit", whose text tokenizes to other ids than the sampler's split of it (offline GRPO trains the
    tokenizer's split). A thinking-only answer stays, scored 0."""
    context, prompt = conversation(env, renderer, request)
    completions, rewards, counts = [], [], Counter()
    for answer in answers:
        if answer["finish_reason"] != "stop":
            counts["cut"] += 1
            continue
        completion, stored, _ = stored_completion(renderer, prompt, answer["token_ids"])
        if stored == "unmatched":
            counts["unmatched"] += 1
            continue
        if stored == "resplit":
            counts["resplit"] += 1
        text, reasoning = completion[0]["content"], completion[0]["reasoning_content"]
        ids, _ = env.reset([env.task(context)], [context])
        try:
            step = env.step(ids, [text], [{"finish_reason": "stop", "reasoning": reasoning}])[0]
        finally:
            env.cleanup(ids)
        if step.trajectory.episode_invalid:
            counts["unplayed"] += 1
            continue
        completions.append(completion)
        rewards.append(step.trajectory.total_reward)
    return {
        "prompt": prompt,
        "completions": completions,
        "rewards": rewards,
        "reasoning_effort": renderer.mode.reasoning_effort,
    }, counts


def read_answer_mode(requests):
    """The answer mode (prompt.AnswerMode) every row of ``requests`` was written for, think where a row names none;
    refused when the rows differ or a row's thinking budget is not its mode's."""
    rows = [json.loads(line) for line in Path(requests).read_text().splitlines()]
    names = {row.get("answer_mode", THINK.name) for row in rows}
    if len(names) != 1:
        raise ValueError(f"{requests} holds rows of the answer modes {sorted(names)}; write one mode's rows per file")
    mode = resolve_answer_mode(names.pop())
    if any(row.get("thinking_token_budget") != mode.thinking_budget for row in rows):
        raise ValueError(f"{requests} holds a row whose thinking budget is not {mode.name}'s; write it again")
    return mode


def drawn_rows(args):
    """(request, its answers) of every request, refused when the samples were drawn for other prompts or under
    another thinking budget."""
    samples = {s["row"]: s for s in map(json.loads, args.samples.read_text().splitlines())}
    for request in map(json.loads, args.requests.read_text().splitlines()):
        drawn = samples[request["row"]]
        if drawn["prompt"] != prompt_digest(request["prompt_token_ids"]):
            raise ValueError(
                f"row {request['row']}: {args.samples} was sampled for another prompt than {args.requests}"
            )
        if drawn.get("thinking_token_budget") != request.get("thinking_token_budget"):
            raise ValueError(
                f"row {request['row']}: {args.samples} was sampled under another thinking budget than {args.requests}"
            )
        yield request, drawn["answers"]


def write_requests(args, renderer):
    tables = Tables()
    suite = read_suite(tables)
    menu = read_menu(args.menu, tables, suite)
    if args.set:
        rows = list(enumerate(set_rows(suite, args.set)))
        scout = scouted_base
    elif args.bases:
        rows = list(enumerate(pool_rows(suite, args.seed)))
        scout = scouted_training_base
    else:
        rows = list(enumerate(training_rows(suite, args.rows, args.seed, args.start), start=args.start))
        scout = scouted_training_base
    mode = renderer.mode
    with args.out.open("w") as f:
        for row, (base, sym) in rows:
            request = {
                "row": row,
                "base": base,
                "sym": sym,
                "prompt_token_ids": renderer.request_ids(messages(tables, menu, scout(tables, suite, base, sym))),
                "seed": resolve_request_seed(args.seed, row, 0, 0),
                "stop_token_ids": sorted(renderer.eos_ids),
                "answer_mode": mode.name,
            }
            if mode.thinking_budget is not None:
                request["thinking_token_budget"] = mode.thinking_budget
            f.write(json.dumps(request) + "\n")
    logger.info("%s requests written to %s", len(rows), args.out)


def write_groups(args, renderer):
    env = CocsimEnvironment(
        cocsim=str(args.cocsim),
        menu=str(args.menu),
        battle_seeds=args.battle_seeds,
        violation_penalty=args.violation_penalty,
    )
    kept, spread, counts = 0, 0, Counter()
    with args.out.open("w") as f:
        for request, answers in drawn_rows(args):
            group, row_counts = build_group(env, renderer, request, answers)
            counts += row_counts
            if len(group["completions"]) < 2:
                logger.info("row %s: fewer than 2 answers kept (%s), skipped", request["row"], dict(row_counts))
                continue
            f.write(json.dumps(group) + "\n")
            kept += 1
            spread += max(group["rewards"]) > min(group["rewards"])
            logger.info("row %s: rewards %s", request["row"], [round(r, 3) for r in group["rewards"]])
    logger.info("%s groups written to %s; answers by what happened to them: %s", kept, args.out, dict(counts))
    if not spread:
        raise ValueError(
            f"{args.out}: no group's answers scored apart ({kept} groups, answers {dict(counts)}), so offline GRPO's "
            "drop_degenerate_groups would refuse the round after loading the model; sample more answers or rows"
        )


def best_of_row(env, renderer, request, answers, keep):
    """(SFT rows, record) of one row: every answer played as the eval plays one, and the best ``keep`` legal ones that
    scored above 0, in the model's own words (reasoning and answer), as SFT rows. A kept answer stopped on its own,
    renders back to its text, broke no rule (an answer the rules repaired would teach the violation it holds) and was
    played; ties go to the earlier answer."""
    context, prompt = conversation(env, renderer, request)
    rewards, candidates, legal = [], [], 0
    for index, answer in enumerate(answers):
        completion, stored, ids = stored_completion(renderer, prompt, answer["token_ids"])
        turn = completion[0]
        verdict = score_answer(env, context, turn["content"], turn["reasoning_content"], answer["finish_reason"])
        rewards.append(verdict["reward"])
        legal += verdict["legal"] > 0
        played = not verdict["unplayed"] and verdict["legal"] > 0
        if answer["finish_reason"] == "stop" and stored != "unmatched" and played:
            candidates.append((verdict["reward"], index, completion, len(ids)))
    best = sorted((c for c in candidates if c[0] > 0), key=lambda c: (-c[0], c[1]))[:keep]
    # A kept row's tokens as the fine-tune tokenizes it: the prompt, then the turn as stored.
    prompt_length = len(renderer.ids(prompt)[0])
    effort = renderer.mode.reasoning_effort
    rows = [{"messages": [*prompt, *completion], "reasoning_effort": effort} for _, _, completion, _ in best]
    record = {
        "row": request["row"],
        "base": request["base"],
        "sym": request["sym"],
        "answers": len(answers),
        "legal": legal,
        "cut": sum(answer["finish_reason"] != "stop" for answer in answers),
        "reward": sum(rewards),
        "best": max(rewards, default=0.0),
        "kept": [index for _, index, _, _ in best],
        "tokens": sum(len(answer["token_ids"]) for answer in answers),
        "longest": max((prompt_length + length for *_, length in best), default=0),
    }
    return rows, record


def start_scoring(cocsim, menu, battle_seeds, renderer):
    """Set up a ``best`` worker process: its own environment (a cocsim build per process) and the renderer."""
    env = CocsimEnvironment(cocsim=str(cocsim), menu=str(menu), battle_seeds=battle_seeds)
    scoring.update(env=env, renderer=renderer)


def best_of_drawn(drawn, keep):
    """best_of_row on a worker process's environment for one (request, answers) pair."""
    return best_of_row(scoring["env"], scoring["renderer"], *drawn, keep)


def write_best(args, renderer):
    """Each row's best legal answers as SFT rows, and a summary beside them: the shares of answers that are legal plans
    and that hit the token cap, the mean reward (100 * stars + percent over the battle seeds, of the plan as the rules
    repaired it, as the eval gives it; 0 for a cut answer or one that plays nothing) over every answer and over each
    row's best, over ``--workers`` processes."""
    start_scoring(args.cocsim, args.menu, args.battle_seeds, renderer)
    drawn = list(drawn_rows(args))
    if args.workers == 1:
        results = [best_of_drawn(pair, args.keep) for pair in drawn]
    else:
        # Forked, each worker starts from this process's imports instead of importing Halo again.
        fork = multiprocessing.get_context("fork")
        setup = (args.cocsim, args.menu, args.battle_seeds, renderer)
        with ProcessPoolExecutor(args.workers, fork, initializer=start_scoring, initargs=setup) as pool:
            results = list(pool.map(best_of_drawn, drawn, [args.keep] * len(drawn)))
    rows = [row for kept, _ in results for row in kept]
    args.out.write_text("".join(json.dumps(row) + "\n" for row in rows))
    records = [record for _, record in results]
    answers = sum(r["answers"] for r in records)
    env = scoring["env"]
    summary = {
        "model": args.model,
        "answer_mode": renderer.mode.name,
        "cocsim": {"path": str(args.cocsim), "sha256": env.simulator.sha256},
        "menu": env.menu.pin(),
        "battle_seeds": env.battle_seeds,
        "rows": len(records),
        "answers": answers,
        "legal": sum(r["legal"] for r in records) / answers,
        "cut": sum(r["cut"] for r in records) / answers,
        "reward": sum(r["reward"] for r in records) / answers,
        "best": statistics.fmean(r["best"] for r in records),
        "kept": len(rows),
        "rows_kept": sum(bool(r["kept"]) for r in records),
        "tokens": sum(r["tokens"] for r in records),
        "longest": max((r["longest"] for r in records), default=0),
        "by_row": records,
    }
    args.summary.write_text(json.dumps(summary, indent=1))
    logger.info("summary: %s", json.dumps({k: v for k, v in summary.items() if k != "by_row"}))


def write_scores(args, renderer):
    """Every answer played as the eval plays one (a cut one grades 0, one cocsim could not play scores 0 and is
    counted), summarized as the eval summarizes its rows, with the answers' lengths. A placeholder menu is refused."""
    env = CocsimEnvironment(cocsim=str(args.cocsim), menu=str(args.menu), battle_seeds=args.battle_seeds)
    reject_placeholder(env.menu)
    records = []
    for request, answers in drawn_rows(args):
        context, _ = conversation(env, renderer, request)
        for index, answer in enumerate(answers):
            text, reasoning, _ = renderer.answer(answer["token_ids"])
            verdict = score_answer(env, context, text, reasoning, answer["finish_reason"])
            where = {"base": request["base"], "sym": request["sym"], "row": request["row"], "sample": index}
            drawn = {"tokens": len(answer["token_ids"]), "finish_reason": answer["finish_reason"]}
            records.append({**where, **drawn, **verdict, "answer": text})
    lengths = [r["tokens"] for r in records]
    result = {
        "model": args.model,
        "answer_mode": renderer.mode.name,
        "cocsim": {"path": str(args.cocsim), "sha256": env.simulator.sha256},
        "menu": env.menu.pin(),
        "battle_seeds": env.battle_seeds,
        "summary": summarize(records),
        "answers": len(records),
        "cut": sum(r["finish_reason"] != "stop" for r in records) / len(records),
        "tokens": {"mean": sum(lengths) / len(lengths), "max": max(lengths)},
        "rows": records,
    }
    args.out.write_text(json.dumps(result, indent=1))
    logger.info("summary: %s", json.dumps({k: v for k, v in result.items() if k != "rows"}))


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--model", default=BASE_MODEL, help="the policy sampled, for its tokenizer and end-of-turn tokens")
    p.add_argument("--revision", help="the Hub model's commit (Inkling-2-Mini's pinned one for it); none for a folder")
    p.add_argument("--out", type=Path, required=True, help="the JSONL written, outside the repository")
    p.add_argument(
        "--menu", type=Path, required=True, help="the loadout menu (menu.py); `score` refuses a placeholder"
    )
    steps = p.add_subparsers(dest="step", required=True)
    requests = steps.add_parser("requests", help="the drawn rows' prompts as token ids, and their seeds")
    drawn = requests.add_mutually_exclusive_group(required=True)
    drawn.add_argument("--rows", type=int, help="training rows to draw, one group each")
    drawn.add_argument("--set", help="every row of this suite set instead, such as dev")
    drawn.add_argument("--bases", action="store_true", help="every training base once, at a symmetry --seed draws")
    requests.add_argument("--start", type=int, default=0, help="where in the seeded training order the rows start")
    requests.add_argument("--seed", type=int, default=0, help="draws the rows and seeds every request")
    requests.add_argument(
        "--answer_mode",
        default=THINK.name,
        help="how the model answers (prompt.resolve_answer_mode): think, plan (no reasoning) or capB (reasoning ended "
        "after B tokens); the other steps read it from the requests",
    )
    groups = steps.add_parser("groups", help="the sampled answers scored by cocsim, as offline GRPO rows")
    groups.add_argument("--requests", type=Path, required=True, help="what `requests` wrote")
    groups.add_argument("--samples", type=Path, required=True, help="what sample.py wrote for those requests")
    groups.add_argument("--cocsim", type=Path, default=LIBRARY, help="the cocsim library or executable")
    groups.add_argument("--battle_seeds", type=int, nargs="+", help="cocsim battle seeds (default: the suite's)")
    groups.add_argument("--violation_penalty", type=float, default=0.0, help=PENALTY_HELP)
    best = steps.add_parser("best", help="every sampled answer played, each row's best ones as SFT rows")
    best.add_argument("--requests", type=Path, required=True, help="what `requests` wrote")
    best.add_argument("--samples", type=Path, required=True, help="what sample.py wrote for those requests")
    best.add_argument("--cocsim", type=Path, default=LIBRARY, help="the cocsim library or executable")
    best.add_argument("--battle_seeds", type=int, nargs="+", help="cocsim battle seeds (default: the suite's)")
    best.add_argument("--keep", type=int, default=2, help="the most answers kept per row, each legal and above 0")
    best.add_argument("--summary", type=Path, required=True, help="the round's summary (JSON)")
    best.add_argument("--workers", type=int, default=1, help="processes playing the rows")
    score = steps.add_parser("score", help="every sampled answer played as the eval plays it, and the eval's summary")
    score.add_argument("--requests", type=Path, required=True, help="what `requests --set` wrote")
    score.add_argument("--samples", type=Path, required=True, help="what sample.py wrote for those requests")
    score.add_argument("--cocsim", type=Path, default=LIBRARY, help="the cocsim library or executable")
    score.add_argument("--battle_seeds", type=int, nargs="+", help="cocsim battle seeds (default: the suite's)")
    args = p.parse_args()
    configure_cli_logging()
    args.out = require_outside_repository(args.out, "--out")
    args.out.parent.mkdir(parents=True, exist_ok=True)
    mode = resolve_answer_mode(args.answer_mode) if args.step == "requests" else read_answer_mode(args.requests)
    renderer = Renderer.load(args.model, resolve_revision(args.model, args.revision), mode)
    steps = {"requests": write_requests, "groups": write_groups, "best": write_best, "score": write_scores}
    steps[args.step](args, renderer)


if __name__ == "__main__":
    main()
