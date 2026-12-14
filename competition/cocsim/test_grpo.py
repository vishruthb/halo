import argparse
import copy
import hashlib
import json
import tempfile
import unittest
from pathlib import Path

from huggingface_hub import try_to_load_from_cache
from transformers import AutoTokenizer

from halo.environments.registry import build_environment

from .evaluate import METRICS, play_turn
from .generation import BASE_MODEL, BASE_REVISION, Turn
from .grpo import (
    Renderer,
    best_of_row,
    build_group,
    conversation,
    read_answer_mode,
    stored_completion,
    write_best,
    write_groups,
    write_requests,
    write_scores,
)
from .menu import menu_digest
from .plan import dumps
from .prompt import PLAN, REASONING_EFFORT, TEXT_OPENER, THINK, messages, resolve_answer_mode
from .rows import scouted_base, scouted_training_base, train_bases
from .sample import prompt_digest
from .spots import N_SPOTS
from .test_environment import stub_cocsim
from .test_menu import menu_record, write_menu
from .test_plan import ANSWER

EOS = 9
# A scripted id that decodes to no text, and one standing for a mode's prefix.
SILENT, PREFIX = 200, 300


class ScriptedRenderer:
    """Answer i is the ids [i] (the server may leave out the end of turn), decoding to ``turns[i]``; its stored form
    tokenizes back to [i, EOS] ([i] repeated ``widths[i]`` times, then EOS), to another split of the same text, one
    token longer, when i is in ``resplit``, and to other text when i is in ``drifting``. Id 100 + i decodes as i does,
    and SILENT as nothing. A request continues the prompt's ids with ``prefix``, as a mode's prefix does."""

    mode = THINK
    eos_ids = frozenset({EOS})

    def __init__(self, turns, drifting=(), resplit=(), widths=None, prefix=()):
        self.turns, self.drifting, self.resplit = turns, set(drifting), set(resplit)
        self.widths, self.prefix_ids = widths or {}, list(prefix)

    def request_ids(self, prompt):
        return [*self.ids(prompt)[0], *self.prefix_ids]

    def ids(self, prompt, completions=()):
        prompt_ids = [len(m["content"]) for m in prompt]
        stored = [self.turns.index((c[0]["content"], c[0]["reasoning_content"])) for c in completions]
        return prompt_ids, [[] if i in self.drifting else self.stored(i, i in self.resplit) for i in stored]

    def stored(self, i, resplit=False):
        if resplit:
            return [100 + i] * self.widths.get(i, 1) + [SILENT, EOS]
        return [i] * self.widths.get(i, 1) + [EOS]

    def decode(self, token_ids):
        return " ".join(str(i % 100) for i in token_ids if i != SILENT)

    def answer(self, token_ids):
        return *self.turns[token_ids[0]], self.stored(token_ids[0])


class TurnRenderer(ScriptedRenderer):
    """A ScriptedRenderer whose answer ids decode to the Inkling turn holding their text and reasoning."""

    def decode(self, token_ids):
        text, reasoning = self.turns[token_ids[0]]
        thinking = f"<|message_model|><|content_thinking|>{reasoning}<|end_message|>" if reasoning else ""
        return f"{thinking}<|message_model|><|content_text|>{text}<|end_message|><|content_model_end_sampling|>"


def answer(first_count, loadout="A", **first):
    """ANSWER on ``loadout`` with ``first_count`` dragons first (its other fields changed by ``first``) and one next:
    the stub cocsim's verdict reads the count of the first deploy played."""
    played = copy.deepcopy(ANSWER) | {"loadout": loadout}
    played["actions"][0] |= {"count": first_count, **first}
    played["actions"][1]["count"] = 1
    return dumps(played)


# An answer naming no loadout of the menu: it plays nothing and grades 0.
UNPLAYABLE = answer(6, loadout="Z")


class GroupTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.menu = write_menu(tempfile.mkdtemp())
        config = {"cocsim": str(stub_cocsim()), "menu": str(cls.menu), "battle_seeds": [0]}
        cls.env = build_environment("cocsim", config)
        cls.base = sorted(train_bases(cls.env.suite))[0]

    def prompt(self):
        scouted = scouted_training_base(self.env.tables, self.env.suite, self.base, 3)
        return messages(self.env.tables, self.env.menu, scouted)

    def request(self, row=2):
        prompt = self.prompt()
        return {"row": row, "base": self.base, "sym": 3, "prompt_token_ids": [len(m["content"]) for m in prompt]}

    def test_a_group_keeps_whole_played_answers_that_render_back_with_their_scores(self):
        turns = [
            (answer(6), ""),
            (answer(6)[:40], ""),
            (answer(13), ""),
            (UNPLAYABLE, "drop it"),
            ("", "only thinking"),
            ("a\nb", ""),
        ]
        renderer = ScriptedRenderer(turns, drifting=[5], resplit=[0])
        answers = [{"token_ids": [i, EOS], "finish_reason": "stop"} for i in range(6)]
        answers[1] = {"token_ids": [1], "finish_reason": "length"}
        answers[3]["token_ids"] = [3]
        group, counts = build_group(self.env, renderer, self.request(), answers)
        self.assertEqual(dict(counts), {"resplit": 1, "cut": 1, "unplayed": 1, "unmatched": 1})
        self.assertEqual([m["role"] for m in group["prompt"]], ["system", "user"])
        self.assertEqual(group["rewards"], [(2 + 0.6) / 4, 0.0, 0.0])
        self.assertEqual(
            group["completions"],
            [
                [{"role": "assistant", "content": answer(6), "reasoning_content": ""}],
                [{"role": "assistant", "content": UNPLAYABLE, "reasoning_content": "drop it"}],
                [{"role": "assistant", "content": "", "reasoning_content": "only thinking"}],
            ],
        )
        self.assertEqual(group["reasoning_effort"], REASONING_EFFORT)
        renderer.mode = PLAN
        self.assertEqual(build_group(self.env, renderer, self.request(), answers)[0]["reasoning_effort"], "none")

    def test_answers_sampled_for_another_prompt_are_refused(self):
        folder = Path(tempfile.mkdtemp())
        request = self.request()
        drawn = {"row": request["row"], "prompt": prompt_digest(request["prompt_token_ids"][1:]), "answers": []}
        (folder / "requests.jsonl").write_text(json.dumps(request) + "\n")
        (folder / "samples.jsonl").write_text(json.dumps(drawn) + "\n")
        args = argparse.Namespace(
            requests=folder / "requests.jsonl",
            samples=folder / "samples.jsonl",
            out=folder / "groups.jsonl",
            cocsim=stub_cocsim(),
            menu=self.menu,
            battle_seeds=[0],
            violation_penalty=0.0,
        )
        with self.assertRaisesRegex(ValueError, "row 2: .* was sampled for another prompt"):
            write_groups(args, ScriptedRenderer([]))

    def test_answers_drawn_under_another_thinking_budget_are_refused(self):
        folder = Path(tempfile.mkdtemp())
        request = {**self.request(), "answer_mode": "cap64", "thinking_token_budget": 64}
        drawn = {"row": request["row"], "prompt": prompt_digest(request["prompt_token_ids"]), "answers": []}
        (folder / "requests.jsonl").write_text(json.dumps(request) + "\n")
        args = argparse.Namespace(
            requests=folder / "requests.jsonl",
            samples=folder / "samples.jsonl",
            out=folder / "score.json",
            cocsim=stub_cocsim(),
            menu=self.menu,
            battle_seeds=[0],
        )
        for budget in (None, 32):
            args.samples.write_text(json.dumps({**drawn, "thinking_token_budget": budget}) + "\n")
            with self.assertRaisesRegex(ValueError, "row 2: .* was sampled under another thinking budget"):
                write_scores(args, ScriptedRenderer([]))

    def test_the_answer_mode_is_read_from_the_requests_and_one_mode_per_file(self):
        path = Path(tempfile.mkdtemp()) / "requests.jsonl"
        path.write_text(json.dumps({"row": 0}) + "\n" + json.dumps({"row": 1}) + "\n")
        self.assertEqual(read_answer_mode(path), THINK)
        path.write_text(
            "".join(
                json.dumps({"row": i, "answer_mode": "cap64", "thinking_token_budget": 64}) + "\n" for i in range(2)
            )
        )
        self.assertEqual(read_answer_mode(path), resolve_answer_mode("cap64"))
        path.write_text(json.dumps({"row": 0, "answer_mode": "plan"}) + "\n" + json.dumps({"row": 1}) + "\n")
        with self.assertRaisesRegex(ValueError, r"the answer modes \['plan', 'think'\]"):
            read_answer_mode(path)
        for row in (
            {"answer_mode": "cap64"},
            {"answer_mode": "cap64", "thinking_token_budget": 32},
            {"thinking_token_budget": 8},
        ):
            path.write_text(json.dumps({"row": 0, **row}) + "\n")
            with self.assertRaisesRegex(ValueError, "holds a row whose thinking budget is not"):
                read_answer_mode(path)

    def test_a_round_whose_groups_all_score_alike_fails_before_training(self):
        folder = Path(tempfile.mkdtemp())
        request = self.request()
        args = argparse.Namespace(
            requests=folder / "requests.jsonl",
            samples=folder / "samples.jsonl",
            out=folder / "groups.jsonl",
            cocsim=stub_cocsim(),
            menu=self.menu,
            battle_seeds=[0],
            violation_penalty=0.0,
        )
        args.requests.write_text(json.dumps(request) + "\n")
        answers = [{"token_ids": [i, EOS], "finish_reason": "stop"} for i in range(2)]
        drawn = {"row": request["row"], "prompt": prompt_digest(request["prompt_token_ids"]), "answers": answers}
        args.samples.write_text(json.dumps(drawn) + "\n")
        write_groups(args, ScriptedRenderer([(answer(6), ""), (UNPLAYABLE, "")]))
        self.assertEqual(len(args.out.read_text().splitlines()), 1)
        with self.assertRaisesRegex(ValueError, "no group's answers scored apart"):
            write_groups(args, ScriptedRenderer([(UNPLAYABLE, ""), ("", "only thinking")]))

    def best_turns(self):
        """Answers to self.request() scoring 260, cut, 370 unmatched, 0 (no loadout), unplayed, 260, 370 (stub: first
        count 6 is 2 stars 60%, 7 is 3 stars 70%, 13 breaks the battle)."""
        turns = [
            (answer(6), "a"),
            (answer(7), ""),
            (answer(7), ""),
            (UNPLAYABLE, ""),
            (answer(13), ""),
            (answer(6), "b"),
            (answer(7), "c"),
        ]
        answers = [{"token_ids": [i, EOS], "finish_reason": "stop"} for i in range(len(turns))]
        answers[1]["finish_reason"] = "length"
        return turns, answers

    def test_a_row_keeps_its_best_legal_answers_in_the_models_own_words(self):
        turns, answers = self.best_turns()
        # Answer 0 stores as another split, one token longer than sampled; the request carries a mode's prefix.
        widths, request = {6: 3, 0: 4, 5: 9}, self.request()
        request["prompt_token_ids"] = [*request["prompt_token_ids"], PREFIX]
        sized = ScriptedRenderer(turns, [2], resplit=[0], widths=widths, prefix=[PREFIX])
        rows, record = best_of_row(self.env, sized, request, answers, 2)
        prompt = self.prompt()
        self.assertEqual(
            [row["messages"] for row in rows],
            [
                [*prompt, {"role": "assistant", "content": turns[6][0], "reasoning_content": "c"}],
                [*prompt, {"role": "assistant", "content": turns[0][0], "reasoning_content": "a"}],
            ],
        )
        self.assertEqual({row["reasoning_effort"] for row in rows}, {REASONING_EFFORT})
        planned = ScriptedRenderer(turns, drifting=[2])
        planned.mode = PLAN
        rows_in_plan, _ = best_of_row(self.env, planned, self.request(), answers, 2)
        self.assertEqual({row["reasoning_effort"] for row in rows_in_plan}, {"none"})
        expected = {"row": 2, "base": self.base, "sym": 3, "answers": 7, "legal": 5, "cut": 1, "reward": 1260}
        expected |= {"best": 370, "kept": [6, 0]}
        # A row is the prompt, without the prefix its turn holds, and the turn as stored: kept answer 0's four ids, the
        # resplit's extra id and its end of turn make the longer kept turn; answer 5, longer still, is not kept.
        longest = len(self.request()["prompt_token_ids"]) + 4 + 1 + 1
        self.assertEqual(record, {**expected, "tokens": 14, "longest": longest})
        rows, record = best_of_row(self.env, ScriptedRenderer(turns, drifting=[2]), self.request(), answers, 3)
        self.assertEqual(record["kept"], [6, 0, 5])
        nothing = [(answer(13), ""), (turns[3][0], "")]
        answers = [{"token_ids": [i, EOS], "finish_reason": "stop"} for i in range(2)]
        rows, record = best_of_row(self.env, ScriptedRenderer(nothing), self.request(), answers, 2)
        self.assertEqual((rows, record["kept"], record["best"], record["longest"]), ([], [], 0.0, 0))
        # The rules repair an unknown key and the answer plays for 370; it is not kept, or it would teach the key.
        repaired = [(answer(7, mode="air"), "x"), (answer(6), "y")]
        rows, record = best_of_row(self.env, ScriptedRenderer(repaired), self.request(), answers, 2)
        self.assertEqual((record["kept"], record["best"], record["legal"], len(rows)), ([1], 370, 1, 1))

    def test_best_writes_the_kept_rows_and_the_rounds_summary_alike_on_any_number_of_workers(self):
        turns, answers = self.best_turns()
        folder = Path(tempfile.mkdtemp())
        request = self.request()
        (folder / "requests.jsonl").write_text(json.dumps(request) + "\n")
        drawn = {"row": request["row"], "prompt": prompt_digest(request["prompt_token_ids"]), "answers": answers}
        (folder / "samples.jsonl").write_text(json.dumps(drawn) + "\n")
        written = []
        for workers in (1, 2):
            args = argparse.Namespace(
                model="m",
                requests=folder / "requests.jsonl",
                samples=folder / "samples.jsonl",
                out=folder / f"best-{workers}.jsonl",
                summary=folder / f"summary-{workers}.json",
                cocsim=stub_cocsim(),
                menu=self.menu,
                battle_seeds=[0],
                keep=2,
                workers=workers,
            )
            write_best(args, ScriptedRenderer(turns, drifting=[2]))
            summary = json.loads(args.summary.read_text())
            del summary["cocsim"]
            written.append(([json.loads(line) for line in args.out.read_text().splitlines()], summary))
        self.assertEqual(written[0], written[1])
        rows, summary = written[0]
        self.assertEqual([row["messages"][-1]["reasoning_content"] for row in rows], ["c", "a"])
        counts = {k: summary[k] for k in ("rows", "answers", "legal", "cut", "reward", "best", "kept", "rows_kept")}
        expected = {"rows": 1, "answers": 7, "legal": 5 / 7, "cut": 1 / 7, "reward": 180, "best": 370, "kept": 2}
        self.assertEqual(counts, {**expected, "rows_kept": 1})
        self.assertEqual((summary["tokens"], summary["longest"]), (14, len(request["prompt_token_ids"]) + 2))
        self.assertEqual(summary["battle_seeds"], [0])
        pin = {"name": "test", "sha256": hashlib.sha256(self.menu.read_bytes()).hexdigest(), "placeholder": False}
        pin["digest"] = menu_digest(json.loads(self.menu.read_text()))
        self.assertEqual(summary["menu"], pin)

    def test_requests_ask_in_the_menus_conversation(self):
        folder, renderer = Path(tempfile.mkdtemp()), ScriptedRenderer([])
        args = argparse.Namespace(
            set=None, bases=False, rows=2, seed=0, start=0, menu=self.menu, out=folder / "r.jsonl"
        )
        write_requests(args, renderer)
        rows = [json.loads(line) for line in args.out.read_text().splitlines()]
        self.assertEqual([row["row"] for row in rows], [0, 1])
        for row in rows:
            scouted = scouted_training_base(self.env.tables, self.env.suite, row["base"], row["sym"])
            prompt = messages(self.env.tables, self.env.menu, scouted)
            self.assertEqual(row["prompt_token_ids"], renderer.request_ids(prompt))
            self.assertEqual(conversation(self.env, renderer, row), ({"base": row["base"], "sym": row["sym"]}, prompt))
        # A menu of fewer loadouts lists fewer in its system turn: its requests are not this environment's prompts.
        args.menu = write_menu(folder, loadouts=menu_record()["loadouts"][:1])
        write_requests(args, renderer)
        with self.assertRaisesRegex(ValueError, "row 0: the request's prompt is not this conversation"):
            conversation(self.env, renderer, json.loads(args.out.read_text().splitlines()[0]))

    def test_a_quick_score_plays_every_answer_as_the_eval_does_and_refuses_a_placeholder_menu(self):
        t, folder = self.env.tables, Path(tempfile.mkdtemp())
        b = self.env.suite["sets"]["dev"]["bases"][0]
        base = f"{b['source']}/{b['slug']}.json"
        prompt = messages(t, self.env.menu, scouted_base(t, self.env.suite, base, 0))
        request = {"row": 0, "base": base, "sym": 0, "prompt_token_ids": [len(m["content"]) for m in prompt]}
        turns = [
            (answer(6), "dragons"),
            (answer(6)[:40], ""),
            (answer(13), ""),
            ("not a plan", ""),
            # Its first deploy is at no spot, so it plays from the second, of one dragon.
            (answer(6, spot=N_SPOTS), ""),
        ]
        finish = ["stop", "length", "stop", "stop", "stop"]
        answers = [{"token_ids": [i, EOS], "finish_reason": f} for i, f in enumerate(finish)]
        drawn = {"row": 0, "prompt": prompt_digest(request["prompt_token_ids"]), "answers": answers}
        (folder / "requests.jsonl").write_text(json.dumps(request) + "\n")
        (folder / "samples.jsonl").write_text(json.dumps(drawn) + "\n")
        args = argparse.Namespace(
            model="m",
            requests=folder / "requests.jsonl",
            samples=folder / "samples.jsonl",
            out=folder / "score.json",
            cocsim=stub_cocsim(),
            menu=self.menu,
            battle_seeds=[0],
        )
        write_scores(args, TurnRenderer(turns))
        result = json.loads(args.out.read_text())
        self.assertEqual((result["answers"], result["summary"]["unplayed"], result["cut"]), (5, 1, 1 / 5))
        build = {"path": str(args.cocsim), "sha256": hashlib.sha256(args.cocsim.read_bytes()).hexdigest()}
        self.assertEqual(result["cocsim"], build)
        pin = {"name": "test", "sha256": hashlib.sha256(self.menu.read_bytes()).hexdigest(), "placeholder": False}
        pin["digest"] = menu_digest(json.loads(self.menu.read_text()))
        self.assertEqual(result["menu"], pin)
        rows = result["rows"]
        self.assertEqual([r["sample"] for r in rows], [0, 1, 2, 3, 4])
        self.assertEqual([r["stars"] for r in rows], [2, 0, 0, 0, 1])
        self.assertEqual([r["legal"] for r in rows], [1.0, 0.0, 1.0, 0.0, 0.0])
        self.assertEqual([r["played"] for r in rows], [1.0, 0.0, 0.0, 0.0, 1.0])
        self.assertEqual([bool(r["unplayed"]) for r in rows], [False, False, True, False, False])
        self.assertEqual([r["loadout"] for r in rows], ["A", None, "A", None, "A"])
        self.assertEqual([r["violations"] for r in rows], [{}, {}, {}, {"unparseable": 1}, {"spot": 1}])
        # The strict score keeps a legal answer's score and gives one with any violation 0.
        self.assertEqual([r["strict"] for r in rows], [rows[0]["score"], 0.0, 0.0, 0.0, 0.0])
        self.assertEqual((rows[0]["score"] > 0, rows[4]["score"] > 0), (True, True))
        self.assertEqual(rows[0]["answer"], answer(6))
        self.assertEqual(result["summary"]["bases"], 1)
        self.assertAlmostEqual(result["summary"]["stars"]["mean"], 3 / 5)
        self.assertEqual(result["tokens"], {"mean": 2, "max": 2})
        # The same answers on a placeholder menu, whose prompt is this one's, are not scored.
        args.menu, args.out = write_menu(folder, placeholder=True), folder / "placeholder.json"
        with self.assertRaisesRegex(ValueError, "menu 'test' is a placeholder"):
            write_scores(args, TurnRenderer(turns))
        self.assertFalse(args.out.exists())

    def test_a_request_for_another_conversation_is_refused(self):
        request = self.request()
        request["prompt_token_ids"] = request["prompt_token_ids"][:1]
        with self.assertRaisesRegex(ValueError, "row 2: the request's prompt is not this conversation"):
            build_group(self.env, ScriptedRenderer([]), request, [])

    def test_the_eval_scores_0_a_legal_plan_cocsim_could_not_play_and_logs_it(self):
        b = self.env.suite["sets"]["heldout"]["bases"][0]
        base = f"{b['source']}/{b['slug']}.json"
        plan = answer(6)
        played = play_turn(self.env, base, 0, 17, 3, Turn(plan, "", 300, "stop", "d"))
        self.assertEqual((played["stars"], played["percent"], played["legal"], played["reward"]), (2, 60, 1.0, 260))
        drawn = {"base": base, "sym": 0, "seed": 17, "row": 3, "tokens": 300, "finish_reason": "stop", "digest": "d"}
        self.assertEqual({k: played[k] for k in [*drawn, "answer"]}, {**drawn, "answer": plan})
        cut = play_turn(self.env, base, 0, 17, 3, Turn(plan, "", 3072, "length"))
        self.assertEqual((cut["finish_reason"], cut["legal"], cut["reward"]), ("length", 0.0, 0))
        self.assertEqual(
            (cut["unread"], cut["violations"], played["unread"], played["played"]), (True, {}, False, 1.0)
        )
        broken = answer(13)
        with self.assertLogs(play_turn.__module__, "WARNING") as logged:
            unplayed = play_turn(self.env, base, 0, 17, 3, Turn(broken, "", 300, "stop", "e"))
        self.assertIn("the battle broke", unplayed["unplayed"])
        self.assertEqual({k: unplayed[k] for k in METRICS}, {**dict.fromkeys(METRICS, 0.0), "legal": 1.0})
        self.assertEqual((unplayed["answer"], unplayed["plan_error"], played["unplayed"]), (broken, None, None))
        self.assertFalse(unplayed["unread"])
        self.assertIn(f"{{'base': '{base}', 'sym': 0}}: cocsim could not play the plan, scored 0", logged.output[0])
        self.assertIn(broken, logged.output[0])


class InklingRendererTest(unittest.TestCase):
    """On Inkling-2-Mini's own tokenizer, when it is in the Hub cache."""

    @classmethod
    def setUpClass(cls):
        cached = try_to_load_from_cache(BASE_MODEL, "tokenizer.json", revision=BASE_REVISION)
        if not isinstance(cached, str):
            raise unittest.SkipTest(f"{BASE_MODEL}'s tokenizer is not in the Hub cache")
        folder = Path(cached).parent
        tokenizer = AutoTokenizer.from_pretrained(folder)
        cls.renderer = Renderer(tokenizer, frozenset({tokenizer.eos_token_id}))
        cls.menu = write_menu(tempfile.mkdtemp())
        env = build_environment("cocsim", {"cocsim": str(stub_cocsim()), "menu": str(cls.menu), "battle_seeds": [0]})
        base = sorted(train_bases(env.suite))[0]
        cls.prompt = messages(env.tables, env.menu, scouted_training_base(env.tables, env.suite, base, 0))

    def stored(self, text, reasoning):
        completion = [{"role": "assistant", "content": text, "reasoning_content": reasoning}]
        return self.renderer.ids(self.prompt, [completion])[1][0]

    def test_a_sampled_answer_reads_back_to_the_ids_offline_grpo_stores(self):
        for text, reasoning in [('{"army": []}', ""), ('{"army": []}', "dragons first")]:
            ids = self.stored(text, reasoning)
            self.assertEqual(ids[-1], self.renderer.tokenizer.eos_token_id)
            self.assertEqual(self.renderer.answer(ids), (text, reasoning, ids))
            self.assertEqual(self.renderer.answer(ids[:-1]), (text, reasoning, ids))

    def test_a_plan_request_opens_the_text_part_and_its_answer_stores_back(self):
        tokenizer = self.renderer.tokenizer
        plan = Renderer(tokenizer, self.renderer.eos_ids, PLAN)
        opener = tokenizer(TEXT_OPENER, add_special_tokens=False)["input_ids"]
        self.assertEqual(len(opener), 2)
        asked = plan.request_ids(self.prompt)
        self.assertEqual(asked, [*plan.ids(self.prompt)[0], *opener])
        self.assertEqual(self.renderer.request_ids(self.prompt), self.renderer.ids(self.prompt)[0])
        self.assertIn(
            "Thinking effort level: 0.2<|end_message|>", self.renderer.decode(self.renderer.request_ids(self.prompt))
        )
        self.assertIn("Thinking effort level: 0<|end_message|>", plan.decode(asked))
        text = '{"army": []}'
        stored = plan.ids(self.prompt, [[{"role": "assistant", "content": text, "reasoning_content": ""}]])[1][0]
        self.assertEqual(stored[:2], opener)
        # The server returns what follows the request's prefix.
        sampled = stored[2:]
        for ids in (sampled, sampled[:-1]):
            completion, how, held = stored_completion(plan, self.prompt, ids)
            self.assertEqual((completion[0]["content"], completion[0]["reasoning_content"], how), (text, "", "kept"))
            self.assertEqual(held, stored)
        self.assertEqual(stored_completion(self.renderer, self.prompt, sampled)[1], "unmatched")

    def test_a_capped_answer_stores_its_cut_reasoning_and_plan(self):
        tokenizer = self.renderer.tokenizer
        capped = Renderer(tokenizer, self.renderer.eos_ids, resolve_answer_mode("cap4"))
        self.assertEqual(capped.request_ids(self.prompt), capped.ids(self.prompt)[0])
        self.assertNotEqual(capped.ids(self.prompt)[0], self.renderer.ids(self.prompt)[0])
        head = "<|message_model|><|content_thinking|>dragons from the"
        tail = '<|end_message|><|message_model|><|content_text|>{"army": []}<|end_message|>'
        sampled = tokenizer(head + tail, add_special_tokens=False)["input_ids"]
        completion, how, _ = stored_completion(capped, self.prompt, sampled)
        self.assertEqual(how, "kept")
        self.assertEqual(
            (completion[0]["content"], completion[0]["reasoning_content"]), ('{"army": []}', "dragons from the")
        )

    def test_requests_carry_their_mode_its_prompt_and_its_budget(self):
        tokenizer, folder = self.renderer.tokenizer, Path(tempfile.mkdtemp())
        for mode in (THINK, PLAN, resolve_answer_mode("cap64")):
            with self.subTest(mode=mode.name):
                renderer = Renderer(tokenizer, self.renderer.eos_ids, mode)
                out = folder / f"{mode.name}.jsonl"
                args = argparse.Namespace(set="dev", bases=False, rows=None, seed=3, menu=self.menu, out=out)
                write_requests(args, renderer)
                rows = [json.loads(line) for line in args.out.read_text().splitlines()]
                self.assertEqual({row["answer_mode"] for row in rows}, {mode.name})
                self.assertEqual({row.get("thinking_token_budget") for row in rows}, {mode.thinking_budget})
                self.assertEqual(read_answer_mode(args.out), mode)
                config = {"cocsim": str(stub_cocsim()), "menu": str(self.menu), "battle_seeds": [0]}
                env = build_environment("cocsim", config)
                for row in rows:
                    _, prompt = conversation(env, renderer, row)
                    self.assertEqual(row["prompt_token_ids"], renderer.request_ids(prompt))
                ends = (
                    rows[0]["prompt_token_ids"][-2:] == tokenizer(TEXT_OPENER, add_special_tokens=False)["input_ids"]
                )
                self.assertEqual(ends, mode == PLAN)

    def test_two_text_parts_do_not_tokenize_back(self):
        part = "<|message_model|><|content_text|>{}<|end_message|>"
        turn = part.format("a") + part.format("b") + "<|content_model_end_sampling|>"
        ids = self.renderer.tokenizer(turn, add_special_tokens=False)["input_ids"]
        text, reasoning, sampled = self.renderer.answer(ids)
        self.assertEqual((text, reasoning), ("a\nb", ""))
        self.assertNotEqual(self.stored(text, reasoning), sampled)


if __name__ == "__main__":
    unittest.main()
