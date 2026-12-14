import hashlib
import json
import tempfile
import types
import unittest
from pathlib import Path

import torch
from huggingface_hub import try_to_load_from_cache
from transformers import AutoTokenizer, GenerationConfig
from transformers.models.inkling2_loop import Inkling2LoopConfig, Inkling2LoopForConditionalGeneration

from halo.model_loading.model_preparation import apply_family_patches

from .generation import (
    BASE_MODEL,
    BASE_REVISION,
    RowSampler,
    Sampler,
    ThinkingCap,
    load_policy,
    reject_logit_rules,
    resolve_revision,
    split_turn,
)
from .grpo import Renderer
from .prompt import PLAN, THINK, resolve_answer_mode


def adapter_on(base, revision):
    folder = Path(tempfile.mkdtemp())
    config = {"peft_type": "LORA", "task_type": "CAUSAL_LM", "r": 16, "lora_alpha": 32, "target_modules": ["q_proj"]}
    (folder / "adapter_config.json").write_text(
        json.dumps({**config, "base_model_name_or_path": base, "revision": revision})
    )
    return str(folder)


class SplitTurnTest(unittest.TestCase):
    def test_text_turn(self):
        decoded = '<|message_model|><|content_text|>{"a":1}<|end_message|><|content_model_end_sampling|>'
        self.assertEqual(split_turn(decoded), ('{"a":1}', ""))

    def test_reasoning_then_text(self):
        decoded = (
            "<|message_model|><|content_thinking|>plan the drop<|end_message|>"
            '<|message_model|><|content_text|>{"a":1}<|end_message|><|content_model_end_sampling|>'
        )
        self.assertEqual(split_turn(decoded), ('{"a":1}', "plan the drop"))

    def test_a_cut_turn_keeps_its_fragment(self):
        self.assertEqual(split_turn('<|message_model|><|content_text|>{"a":'), ('{"a":', ""))

    def test_no_text_part_is_an_empty_answer(self):
        self.assertEqual(split_turn("<|message_model|><|content_thinking|>hmm"), ("", "hmm"))
        self.assertEqual(split_turn("plain words"), ("", ""))


class LoadPolicyTest(unittest.TestCase):
    def test_a_revision_pins_a_hub_model_and_never_a_folder(self):
        folder = tempfile.mkdtemp()
        self.assertIsNone(resolve_revision(folder, None))
        self.assertIsNone(resolve_revision(folder, ""))
        with self.assertRaisesRegex(ValueError, "local folder"):
            resolve_revision(folder, BASE_REVISION)
        self.assertEqual(resolve_revision(BASE_MODEL, None), BASE_REVISION)
        self.assertEqual(resolve_revision(BASE_MODEL, "abc"), "abc")
        self.assertEqual(resolve_revision("someone/cocsim", "abc"), "abc")
        with self.assertRaisesRegex(ValueError, "pin the commit"):
            resolve_revision("someone/cocsim", None)

    def test_an_adapter_is_scored_only_on_its_own_base(self):
        for base, revision in [("someone/merged-sft", BASE_REVISION), (BASE_MODEL, "0" * 40), (BASE_MODEL, None)]:
            with self.assertRaisesRegex(ValueError, f"was trained on {base} at {revision}"):
                load_policy(BASE_MODEL, BASE_REVISION, adapter_on(base, revision), device="cpu")


def drawn(seeds, scores, steps, **sampling):
    """Each row's tokens over ``steps`` draws, row i sampled from a generator seeded ``seeds[i]``."""
    sampler = RowSampler([torch.Generator().manual_seed(s) for s in seeds], **sampling)
    out = [sampler(None, scores) for _ in range(steps)]
    for step in out:
        if not ((step == 0).sum(-1) == 1).all() or not ((step == 0) | (step == float("-inf"))).all():
            raise AssertionError("a row kept other than exactly one token")
    return torch.stack([step.argmax(-1) for step in out], dim=1).tolist()


class RowSamplerTest(unittest.TestCase):
    def test_settings_or_logits_no_token_can_be_drawn_from_are_refused(self):
        for temperature, top_p in ((0.0, 1.0), (-1.0, 1.0), (1.0, 0.0), (1.0, 1.5)):
            with self.assertRaisesRegex(ValueError, "temperature > 0 and top_p in"):
                RowSampler([torch.Generator()], temperature=temperature, top_p=top_p)
        scores = torch.zeros(2, 5)
        scores[1, 3] = float("nan")
        with self.assertRaisesRegex(RuntimeError, "NaN or inf"):
            RowSampler([torch.Generator(), torch.Generator()], temperature=1.0, top_p=0.9)(None, scores)

    def test_a_rows_tokens_do_not_depend_on_its_batch_mates(self):
        torch.manual_seed(0)
        scores = torch.randn(4, 50)
        alone = drawn([7], scores[1:2], 40, temperature=1.0, top_p=1.0)[0]
        mates = drawn([3, 7, 11, 5], scores, 40, temperature=1.0, top_p=1.0)
        self.assertEqual(mates[1], alone)
        shuffled = drawn([7, 5], torch.stack([scores[1], torch.randn(50)]), 40, temperature=1.0, top_p=1.0)
        self.assertEqual(shuffled[0], alone)
        self.assertNotEqual(mates[0], alone)

    def test_tokens_follow_the_tempered_distribution(self):
        logits = torch.log(torch.tensor([[0.6, 0.3, 0.1]]))
        tokens = torch.tensor(drawn([1], logits, 20_000, temperature=1.0, top_p=1.0)[0])
        self.assertTrue(
            torch.allclose(torch.bincount(tokens, minlength=3) / 20_000, torch.tensor([0.6, 0.3, 0.1]), atol=0.015)
        )
        hot = torch.tensor(drawn([1], logits, 20_000, temperature=2.0, top_p=1.0)[0])
        expected = torch.tensor([0.6, 0.3, 0.1]).sqrt() / torch.tensor([0.6, 0.3, 0.1]).sqrt().sum()
        self.assertTrue(torch.allclose(torch.bincount(hot, minlength=3) / 20_000, expected, atol=0.015))

    def test_top_p_keeps_the_smallest_nucleus_holding_p(self):
        logits = torch.log(torch.tensor([[0.1, 0.5, 0.15, 0.25]]))
        tokens = set(drawn([2], logits, 2_000, temperature=1.0, top_p=0.7)[0])
        self.assertEqual(tokens, {1, 3})
        self.assertEqual(set(drawn([2], logits, 200, temperature=1.0, top_p=0.4)[0]), {1})


class ThinkingCapTest(unittest.TestCase):
    """Start 8, close 10 1 4, a budget of 3; a prompt of 5s."""

    cap = ThinkingCap(3, [8], [10, 1, 4])

    def forced(self, *rows):
        """The token forced after each row, None where the cap leaves its scores alone."""
        width = max(map(len, rows))
        ids = torch.tensor([[0] * (width - len(row)) + list(row) for row in rows])
        scores = torch.zeros(len(rows), 16)
        out = self.cap(ids, scores.clone())
        return [None if torch.equal(row, torch.zeros(16)) else int(row.argmax()) for row in out]

    def test_reasoning_is_closed_once_it_holds_the_budget(self):
        self.assertEqual(self.forced([5, 5, 1, 8, 6, 6]), [None])
        self.assertEqual(self.forced([5, 5, 1, 8, 6, 6, 6]), [10])
        self.assertEqual(self.forced([5, 5, 1, 8, 6, 6, 6, 10]), [1])
        self.assertEqual(self.forced([5, 5, 1, 8, 6, 6, 6, 10, 1]), [4])
        self.assertEqual(self.forced([5, 5, 1, 8, 6, 6, 6, 10, 1, 4]), [None])
        self.assertEqual(self.forced([5, 5, 1, 8, 6, 6, 6, 10, 1, 4, 7, 7, 7, 7]), [None])

    def test_a_forced_token_takes_every_draw(self):
        out = self.cap(torch.tensor([[5, 1, 8, 6, 6, 6]]), torch.randn(1, 16))
        self.assertEqual(out[0].isfinite().nonzero().flatten().tolist(), [10])
        self.assertEqual(out[0, 10].item(), 0.0)

    def test_a_natural_close_ends_the_cap_and_a_new_start_counts_again(self):
        self.assertEqual(self.forced([5, 1, 8, 6, 10, 1, 4, 7, 7, 7]), [None])
        self.assertEqual(self.forced([5, 1, 8, 6, 10, 1, 4, 7, 10, 1, 8, 6, 6]), [None])
        self.assertEqual(self.forced([5, 1, 8, 6, 10, 1, 4, 7, 10, 1, 8, 6, 6, 6]), [10])
        self.assertEqual(self.forced([5, 7, 7, 7, 7]), [None])

    def test_an_end_the_row_wrote_at_the_budget_is_finished(self):
        self.assertEqual(self.forced([5, 1, 8, 6, 6, 10]), [1])
        self.assertEqual(self.forced([5, 1, 8, 6, 6, 10, 1]), [4])

    def test_each_row_is_capped_on_its_own(self):
        rows = ([5, 1, 8, 6, 6, 6], [5, 5, 5, 1, 8, 6], [5, 1, 8, 6, 6, 6, 10])
        self.assertEqual(self.forced(*rows), [10, None, 1])


class Recorder:
    """A model whose ``generate`` records its inputs and answers every row with ``answer``."""

    def __init__(self, generation_config, answer):
        self.generation_config, self.answer, self.device, self.calls = (
            generation_config,
            answer,
            torch.device("cpu"),
            [],
        )

    def generate(self, input_ids, attention_mask, position_ids, generation_config, logits_processor):
        self.calls.append((input_ids, attention_mask, position_ids, list(logits_processor)))
        return torch.cat([input_ids, input_ids.new_tensor([self.answer] * len(input_ids))], -1)


class AnswerModeSamplerTest(unittest.TestCase):
    """On Inkling-2-Mini's tokenizer and generation config, when they are in the Hub cache: the eval asks each row
    with the ids a vLLM request of the same mode holds."""

    @classmethod
    def setUpClass(cls):
        cached = try_to_load_from_cache(BASE_MODEL, "tokenizer.json", revision=BASE_REVISION)
        if not isinstance(cached, str):
            raise unittest.SkipTest(f"{BASE_MODEL}'s tokenizer is not in the Hub cache")
        cls.tokenizer = AutoTokenizer.from_pretrained(BASE_MODEL, revision=BASE_REVISION)
        cls.config = GenerationConfig.from_pretrained(BASE_MODEL, revision=BASE_REVISION)
        cls.conversations = [
            [{"role": "system", "content": "plan the attack"}, {"role": "user", "content": "attack " * n}]
            for n in (40, 3)
        ]

    def sampled(self, mode, answer):
        model = Recorder(self.config, answer)
        sampler = Sampler(self.tokenizer, model, max_new_tokens=16, temperature=0.7, top_p=1.0, mode=mode)
        return sampler.sample(self.conversations, 7, [0, 1]), model.calls[0]

    def test_each_mode_asks_as_its_vllm_requests_do(self):
        eos = frozenset({self.tokenizer.eos_token_id})
        for mode in (THINK, PLAN, resolve_answer_mode("cap64")):
            with self.subTest(mode=mode.name):
                _, (ids, mask, positions, processors) = self.sampled(mode, [self.tokenizer.eos_token_id])
                asked = [Renderer(self.tokenizer, eos, mode).request_ids(c) for c in self.conversations]
                self.assertEqual([row[m.bool()].tolist() for row, m in zip(ids, mask, strict=True)], asked)
                for row, m in zip(positions, mask, strict=True):
                    self.assertEqual(row[m.bool()].tolist(), list(range(int(m.sum()))))
                kinds = [type(p) for p in processors]
                self.assertEqual(kinds, [ThinkingCap, RowSampler] if mode.thinking_budget else [RowSampler])

    def test_a_plan_turn_reads_its_text_after_the_prefix(self):
        plan = self.tokenizer('{"a":1}<|end_message|>', add_special_tokens=False)["input_ids"]
        turns, _ = self.sampled(PLAN, [*plan, self.tokenizer.eos_token_id])
        drawn = [(t.text, t.reasoning, t.tokens, t.finish_reason) for t in turns]
        self.assertEqual(drawn, [('{"a":1}', "", len(plan) + 1, "stop")] * 2)

    def test_a_capped_sampler_closes_reasoning_with_the_servers_close(self):
        cap = self.sampled(resolve_answer_mode("cap64"), [self.tokenizer.eos_token_id])[1][3][0]
        ids = {
            s: self.tokenizer(s, add_special_tokens=False)["input_ids"]
            for s in ("<|content_thinking|>", "<|end_message|><|message_model|><|content_text|>")
        }
        self.assertEqual((cap.budget, cap.start, cap.close), (64, *ids.values()))


def tiny_mini(config_path):
    """A random Inkling-2-Mini shrunk to eight small layers on Mini's vocabulary, keeping its loop, short
    convolutions, sliding and full layers, relative bias and block residuals; log scaling starts at position 4, so a
    row whose positions counted its pads would draw other tokens."""
    config = json.loads(Path(config_path).read_text())
    config.pop("quantization_config", None)
    config.pop("mtp_config", None)
    config["text_config"].pop("local_layer_ids", None)
    config["text_config"].update(
        hidden_size=64,
        num_hidden_layers=8,
        layer_types=["hybrid_sliding", "hybrid", *["hybrid_sliding"] * 3, "hybrid", "hybrid_sliding", "hybrid"],
        num_attention_heads=4,
        num_key_value_heads=2,
        head_dim=16,
        swa_head_dim=16,
        swa_num_attention_heads=4,
        swa_num_key_value_heads=2,
        d_rel=4,
        rel_extent=12,
        sliding_window_size=8,
        log_scaling_n_floor=4,
        n_layers_per_attn_res_block=2,
        n_routed_experts=8,
        num_experts_per_tok=2,
        intermediate_size=32,
        loop_config={"core_start": 2, "core_end": 6, "num_passes": 3, "gate_rank": 8, "is_varloop": False},
        initializer_range=0.1,
    )
    config["vision_config"] = {
        "model_type": "inkling2_vision",
        "text_hidden_size": 64,
        "hidden_size": 32,
        "num_hidden_layers": 1,
        "num_attention_heads": 2,
        "mlp_ratio": 4.0,
        "posemb_grid_size": 32,
        "projection_hidden_dim": 32,
        "temporal_patch_size": 2,
        "native_patch_size": 20,
        "adapter_merge_size": 2,
    }
    config = Inkling2LoopConfig.from_dict(config)
    attn = apply_family_patches(config, "eager")
    config._attn_implementation = config.text_config._attn_implementation = attn
    torch.manual_seed(0)
    return Inkling2LoopForConditionalGeneration(config).eval()


class BatchedSamplerTest(unittest.TestCase):
    """On a tiny random Mini with Inkling-2-Mini's tokenizer and generation config, when they are in the Hub cache."""

    @classmethod
    def setUpClass(cls):
        cached = [
            try_to_load_from_cache(BASE_MODEL, f, revision=BASE_REVISION) for f in ("config.json", "tokenizer.json")
        ]
        if not all(isinstance(path, str) for path in cached):
            raise unittest.SkipTest(f"{BASE_MODEL} is not in the Hub cache")
        model = tiny_mini(cached[0])
        model.generation_config = GenerationConfig.from_pretrained(BASE_MODEL, revision=BASE_REVISION)
        tokenizer = AutoTokenizer.from_pretrained(BASE_MODEL, revision=BASE_REVISION)
        cls.sampler = Sampler(tokenizer, model, max_new_tokens=16, temperature=0.7, top_p=1.0)
        cls.conversations = [[{"role": "user", "content": "attack " * n}] for n in (40, 3, 17)]

    def test_a_padded_row_draws_the_tokens_it_draws_alone(self):
        batched = self.sampler.sample(self.conversations, 7, [0, 1, 2])
        alone = [self.sampler.sample([c], 7, [row])[0] for row, c in enumerate(self.conversations)]
        self.assertEqual([t.digest for t in batched], [t.digest for t in alone])
        self.assertEqual(len({t.digest for t in batched}), 3)
        self.assertEqual(self.sampler.sample(self.conversations, 7, [0, 1, 2]), batched)
        self.assertNotEqual(self.sampler.sample(self.conversations, 8, [0, 1, 2])[0].digest, batched[0].digest)

    def test_a_row_ends_at_its_first_end_of_turn_token(self):
        eos, pad = 200006, 199999
        turn = self.sampler.turn([5, pad, eos, 7, eos])
        self.assertEqual((turn.tokens, turn.finish_reason), (3, "stop"))
        self.assertEqual(turn.digest, hashlib.sha256(json.dumps([5, pad, eos]).encode()).hexdigest())
        self.assertEqual(self.sampler.turn([5, pad, eos, pad, pad]), turn)
        self.assertEqual(self.sampler.turn([5, 6]).finish_reason, "length")

    def test_a_checkpoint_that_would_reshape_the_logits_is_refused(self):
        reject_logit_rules(GenerationConfig(do_sample=True, temperature=1.0, eos_token_id=200006, pad_token_id=199999))
        with self.assertRaisesRegex(ValueError, r"sets \['repetition_penalty'\]"):
            reject_logit_rules(GenerationConfig(repetition_penalty=1.3, eos_token_id=200006))
        penalized = types.SimpleNamespace(generation_config=GenerationConfig(min_new_tokens=5, eos_token_id=200006))
        with self.assertRaisesRegex(ValueError, r"sets \['min_new_tokens'\]"):
            Sampler(self.sampler.tokenizer, penalized, max_new_tokens=16, temperature=0.7, top_p=1.0)


if __name__ == "__main__":
    unittest.main()
