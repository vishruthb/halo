"""Sampling Inkling-2-Mini's answers with transformers ``generate`` on one device, the model loaded through Halo's own
loaders (family patches, the checkpoint-coverage gate, finalized buffers). Rows are sampled in batches, each row from
its own seeded generator, so a row's draws never depend on its batch-mates; its logits do through rounding, so the same
batches give the same tokens and other batches other ones."""

import hashlib
import json
import re
from dataclasses import dataclass
from pathlib import Path

import torch
from peft import PeftConfig
from transformers import AutoConfig, AutoTokenizer, GenerationConfig, LogitsProcessor, LogitsProcessorList

from halo.checkpoint.tools.bf16_conversion import load_model
from halo.environments.rollouts.eval_runner import resolve_request_seed
from halo.model_loading.model_preparation import apply_family_patches
from halo.models.attention.gpt_oss_sinks import SinksPolicy
from halo.models.attention.selection import resolve_attn_implementation

from .prompt import THINK, THINKING_CLOSE, THINKING_START

BASE_MODEL = "thinkingmachines/Inkling-2-Mini"
BASE_REVISION = "fcd43a4241eb71e9f56f5f4d4bb125438cc613d9"
# Inkling 2's turn layout: <|message_model|>[name]<|content_text|>text<|end_message|>, one or more per turn, the turn
# ended by <|content_model_end_sampling|> (the generation config's eos).
_PART = re.compile(
    r"(?:<\|message_model\|>[^<]*)?<\|content_(text|thinking)\|>(.*?)"
    r"(?=<\|end_message\|>|<\|message_[a-z]+\|>|<\|content_model_end_sampling\|>|\Z)",
    re.S,
)
# Generation-config keys greedy decoding under an explicit config leaves unused or takes as given: the sampling
# warpers it never builds, the token ids and the version stamp. ``generate`` fills every other key an explicit config
# leaves unset from the checkpoint's, and each would add a logits processor or a stopping rule.
_INERT_GENERATION_KEYS = frozenset(
    {
        "do_sample",
        "temperature",
        "top_k",
        "top_p",
        "bos_token_id",
        "eos_token_id",
        "pad_token_id",
        "transformers_version",
    }
)


@dataclass(frozen=True)
class Turn:
    """One sampled turn: its visible text, its reasoning, how many tokens it took, why it stopped ("stop" at the
    end-of-turn token, "length" at the token cap) and the sha256 of its token ids."""

    text: str
    reasoning: str
    tokens: int
    finish_reason: str
    digest: str = ""


def split_turn(decoded):
    """(text, reasoning) of a turn decoded with its special tokens kept."""
    parts = _PART.findall(decoded)
    text = "\n".join(body for kind, body in parts if kind == "text")
    reasoning = "\n".join(body for kind, body in parts if kind == "thinking")
    return text, reasoning


def resolve_revision(model, revision):
    """The commit ``model`` loads at: none for a local folder, which has no revision to pin (one given is refused),
    ``revision`` for a Hub repo, Inkling-2-Mini's pinned commit for it when none is given; another Hub repo needs one."""
    if Path(model).is_dir():
        if revision:
            raise ValueError(f"{model} is a local folder, which loads as it is; pass no revision for it")
        return None
    if revision:
        return revision
    if model == BASE_MODEL:
        return BASE_REVISION
    raise ValueError(f"{model} is a Hub repo; pin the commit to load with --revision")


def load_policy(model, revision=None, adapter=None, device=None):
    """(tokenizer, model) on ``device`` in bf16: ``model`` at ``revision``, with the LoRA ``adapter`` on it when given.
    An adapter must name ``model`` at ``revision`` as its base, so a run never scores an adapter on another base."""
    device = torch.device(device or ("cuda" if torch.cuda.is_available() else "cpu"))
    if adapter is not None:
        recorded = PeftConfig.from_pretrained(adapter)
        if (recorded.base_model_name_or_path, recorded.revision) != (model, revision):
            raise ValueError(
                f"the adapter {adapter} was trained on {recorded.base_model_name_or_path} at {recorded.revision}, not "
                f"{model} at {revision}; pass that base with --model and --revision"
            )
    config = AutoConfig.from_pretrained(model, revision=revision)
    attn = resolve_attn_implementation(config, None, torch.bfloat16, sinks_policy=SinksPolicy.LIVE)
    attn = apply_family_patches(config, attn)
    if adapter is None:
        policy = load_model(model, "causal_lm", revision=revision, attn_implementation=attn, dtype=torch.bfloat16)
    else:
        policy = load_model(adapter, "causal_lm", is_peft=True, attn_implementation=attn, dtype=torch.bfloat16)
    tokenizer = AutoTokenizer.from_pretrained(model, revision=revision)
    return tokenizer, policy.to(device).eval()


class RowSampler(LogitsProcessor):
    """Draws each batch row's next token from that row's own generator, at ``temperature`` within the ``top_p``
    nucleus, and leaves greedy decoding only that token. Each step every row draws one exponential per vocabulary
    entry and takes argmax p / E (an exponential race, which picks a token with probability p), so a row's tokens
    depend on neither its batch-mates nor the batch's size."""

    def __init__(self, generators, *, temperature, top_p):
        if not temperature > 0 or not 0 < top_p <= 1:
            raise ValueError(f"sampling needs temperature > 0 and top_p in (0, 1], not {temperature} and {top_p}")
        self.generators, self.temperature, self.top_p = generators, temperature, top_p

    def __call__(self, input_ids, scores):
        probs = (scores.float() / self.temperature).softmax(-1)
        if not probs.isfinite().all():
            raise RuntimeError("the model's logits hold NaN or inf, so no token can be drawn; check the checkpoint")
        if self.top_p < 1:
            ordered, order = probs.sort(dim=-1, descending=True, stable=True)
            outside = ordered.cumsum(-1) - ordered >= self.top_p
            probs = probs.scatter(-1, order, ordered.masked_fill(outside, 0.0))
        tiny = torch.finfo(probs.dtype).tiny
        race = torch.stack(
            [
                torch.empty_like(row).exponential_(generator=g).clamp_min_(tiny)
                for row, g in zip(probs, self.generators, strict=True)
            ]
        )
        drawn = (probs / race).argmax(-1, keepdim=True)
        return torch.full_like(scores, float("-inf")).scatter_(-1, drawn, 0.0)


def last_match(ids, sequence):
    """Each row's last position in ``ids`` (batch, length) where ``sequence`` starts, -1 in a row without it."""
    if ids.shape[1] < len(sequence):
        return torch.full(ids.shape[:1], -1, device=ids.device)
    found = (ids.unfold(1, len(sequence), 1) == torch.tensor(sequence, device=ids.device)).all(-1)
    return torch.where(found, torch.arange(found.shape[1], device=ids.device), -1).max(-1).values


class ThinkingCap(LogitsProcessor):
    """vLLM's thinking budget: once a row holds ``budget`` tokens after its last ``start`` with no ``close`` after
    it, each step forces the token of ``close`` that follows the longest start of it the row ends with, until
    ``close`` is whole. Runs before :class:`RowSampler`, which then draws the forced token."""

    def __init__(self, budget, start, close):
        self.budget, self.start, self.close = budget, list(start), list(close)

    def __call__(self, input_ids, scores):
        start, end = last_match(input_ids, self.start), last_match(input_ids, self.close)
        length = input_ids.shape[1]
        due = (start >= 0) & (start > end) & (length - start - len(self.start) >= self.budget)
        for row in due.nonzero().flatten().tolist():
            tail = input_ids[row, max(length - len(self.close) + 1, 0) :].tolist()
            begun = max((k for k in range(1, len(tail) + 1) if tail[len(tail) - k :] == self.close[:k]), default=0)
            scores[row] = float("-inf")
            scores[row, self.close[begun]] = 0.0
        return scores


def reject_logit_rules(generation_config):
    """Refuse a checkpoint whose generation config sets anything that would shape the logits :class:`RowSampler`
    draws from or stop a row early: a repetition penalty, suppressed tokens, a minimum length, stop strings."""
    rules = sorted(set(generation_config.to_diff_dict()) - _INERT_GENERATION_KEYS)
    if rules:
        raise ValueError(
            f"the checkpoint's generation config sets {rules}, which generate would apply on top of the eval's own "
            "sampling; remove them from its generation_config.json"
        )


class Sampler:
    """Samples a batch of turns with one ``generate``: rows left padded under their attention mask, each row's tokens
    drawn by :class:`RowSampler` from a generator seeded by :func:`resolve_request_seed` for that row, every filter
    stated and none read from the checkpoint's generation config. Each row asks in answer mode ``mode``: rendered at
    its effort, opened with its prefix and capped as vLLM caps it."""

    def __init__(self, tokenizer, model, *, max_new_tokens, temperature, top_p, mode=THINK):
        reject_logit_rules(model.generation_config)
        self.tokenizer, self.model, self.mode = tokenizer, model, mode
        self.temperature, self.top_p = temperature, top_p
        self.prefix_ids = tokenizer(mode.prefix, add_special_tokens=False)["input_ids"]
        self.cap = None
        if mode.thinking_budget is not None:
            start, close = (
                tokenizer(s, add_special_tokens=False)["input_ids"] for s in (THINKING_START, THINKING_CLOSE)
            )
            self.cap = ThinkingCap(mode.thinking_budget, start, close)
        eos = model.generation_config.eos_token_id
        self.eos = {eos} if isinstance(eos, int) else set(eos)
        self.config = GenerationConfig(
            do_sample=False,
            max_new_tokens=max_new_tokens,
            eos_token_id=sorted(self.eos),
            pad_token_id=model.generation_config.pad_token_id,
        )
        tokenizer.padding_side = "left"

    @torch.inference_mode()
    def sample(self, conversations, run_seed, rows, sample=0):
        """The turns ``conversations`` ask for, the i-th under the seed :func:`resolve_request_seed` gives
        ``(run_seed, rows[i], sample)``."""
        inputs = self.tokenizer.apply_chat_template(
            conversations,
            reasoning_effort=self.mode.reasoning_effort,
            padding=True,
            return_dict=True,
            return_tensors="pt",
        ).to(self.model.device)
        if self.prefix_ids:
            prefix = inputs["input_ids"].new_tensor([self.prefix_ids] * len(conversations))
            inputs["input_ids"] = torch.cat([inputs["input_ids"], prefix], -1)
            inputs["attention_mask"] = torch.cat([inputs["attention_mask"], torch.ones_like(prefix)], -1)
        mask = inputs["attention_mask"]
        seeds = [resolve_request_seed(run_seed, row, sample, 0) for row in rows]
        generators = [torch.Generator(self.model.device).manual_seed(seed) for seed in seeds]
        draw = RowSampler(generators, temperature=self.temperature, top_p=self.top_p)
        # Each row's own positions, pads at 0: generate builds them only when it sees position_ids in forward's
        # signature, and Mini's log scaling reads them from position 8192 on.
        out = self.model.generate(
            **inputs,
            position_ids=(mask.cumsum(-1) - 1).clamp_min(0),
            generation_config=self.config,
            logits_processor=LogitsProcessorList([*([self.cap] if self.cap else []), draw]),
        )
        return [self.turn(ids) for ids in out[:, inputs["input_ids"].shape[1] :].tolist()]

    def turn(self, ids):
        """The turn the new token ``ids`` of one row hold after the mode's prefix, cut after its first end-of-turn
        token: a row that stops early is padded until the whole batch stops."""
        end = next((i + 1 for i, token in enumerate(ids) if token in self.eos), None)
        ids = ids[:end]
        text, reasoning = split_turn(self.tokenizer.decode([*self.prefix_ids, *ids], skip_special_tokens=False))
        digest = hashlib.sha256(json.dumps(ids).encode()).hexdigest()
        return Turn(text, reasoning, len(ids), "length" if end is None else "stop", digest)
