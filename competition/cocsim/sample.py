"""Answers to the requests ``grpo requests`` wrote, from a vLLM server's /v1/completions: n per row under the row's
seed, every filter stated so none comes from the checkpoint's generation config, written as the token ids sampled
and why each stopped, under a digest of the prompt sampled. ``--serve`` starts the server on a checkpoint first,
with the flags Halo serves Inkling 2 by, and with vLLM's thinking budget when the requests carry one.
Run it as a script in Halo's Inkling 2 vLLM image, beside the server."""

import argparse
import hashlib
import json
import logging
import os
import signal
import subprocess
import time
import urllib.error
import urllib.request
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

logger = logging.getLogger(__name__)

# Halo's docker-compose.vllm.yml flags for its Inkling 2 tag, less weight transfer, LoRA and the chat parsers: the
# server only completes token ids. CUDA graphs are captured for batches up to 512 sequences (16 requests of 32 answers
# in flight), not the default 8,192 tokens: on a B200 the server starts in 215 s instead of 385 s and decodes as fast.
# Its context holds a prompt (at most 9,274 tokens with 16 of the teacher's longest armies) and an 8,192-token answer.
SERVE_ARGS = (
    "--tensor-parallel-size", "1",
    "--dtype", "auto",
    "--quantization", "inkling2",
    "--moe-backend", "triton",
    "--max-model-len", "20480",
    "--return-tokens-as-token-ids",
    "--logprobs-mode", "processed_logprobs",
    "--enable-prefix-caching",
    "--max-cudagraph-capture-size", "512",
)  # fmt: skip


# vLLM's thinking budget without a reasoning parser: reasoning opens at Inkling 2's thinking marker, and a request's
# budget forces the close that ends the reasoning part and opens the text part (prompt.THINKING_START and
# THINKING_CLOSE: the vLLM image holds only this file).
REASONING_CONFIG = json.dumps(
    {
        "reasoning_start_str": "<|content_thinking|>",
        "reasoning_end_str": "<|end_message|><|message_model|><|content_text|>",
    }
)
REQUEST_KEYS = frozenset({"row", "prompt_token_ids", "seed", "stop_token_ids"})


def prompt_digest(token_ids):
    """A short fingerprint of a prompt's token ids, which ties a row's answers to the request they were drawn for."""
    return hashlib.sha256(json.dumps(token_ids).encode()).hexdigest()[:16]


def read_requests(path):
    requests = [json.loads(line) for line in Path(path).read_text().splitlines()]
    for request in requests:
        if missing := REQUEST_KEYS - request.keys():
            raise ValueError(f"{path}: a row lacks {sorted(missing)}; pass the file `grpo requests` wrote")
    return requests


def call(url, path, body=None, timeout=60):
    """The server's JSON answer to a GET, or to a POST of ``body``."""
    headers = {"Content-Type": "application/json"}
    if key := os.environ.get("VLLM_API_KEY"):
        headers["Authorization"] = f"Bearer {key}"
    data = None if body is None else json.dumps(body).encode()
    request = urllib.request.Request(url + path, data=data, headers=headers)
    try:
        with urllib.request.urlopen(request, timeout=timeout) as reply:
            return json.load(reply)
    except urllib.error.HTTPError as exc:
        raise RuntimeError(f"{path}: HTTP {exc.code}: {exc.read().decode(errors='replace')[:2000]}") from exc


def served_model(url):
    models = [m["id"] for m in call(url, "/v1/models")["data"]]
    if len(models) != 1:
        raise RuntimeError(f"the server at {url} serves {models}; pass the one to sample with --model")
    return models[0]


def serve(checkpoint, port, gpu_memory, startup, log, capped=False):
    """A ``vllm serve`` process on ``checkpoint`` in a session of its own, with the thinking budget when ``capped``,
    returned once /health answers; it raises if the server exits or takes over ``startup`` seconds, stopping it
    then."""
    command = ["vllm", "serve", checkpoint, "--port", str(port), "--gpu-memory-utilization", str(gpu_memory)]
    command += [*SERVE_ARGS, *(["--reasoning-config", REASONING_CONFIG] if capped else [])]
    server = subprocess.Popen(command, stdout=log, stderr=subprocess.STDOUT, start_new_session=True)
    started = time.monotonic()
    while server.poll() is None and time.monotonic() - started < startup:
        try:
            urllib.request.urlopen(f"http://localhost:{port}/health", timeout=5).close()
        except OSError:
            time.sleep(5)
            continue
        if server.poll() is None:
            logger.info("server up in %.0f s", time.monotonic() - started)
            return server
    if server.poll() is None:
        stop(server)
        raise RuntimeError(f"vllm serve did not answer within {startup:.0f} s; its log is {log.name}")
    raise RuntimeError(f"vllm serve exited with code {server.returncode} before answering; its log is {log.name}")


def stop(server):
    """Stop the server and the engine processes it started: SIGTERM to its session, SIGKILL after two minutes."""
    try:
        os.killpg(server.pid, signal.SIGTERM)
        server.wait(timeout=120)
    except subprocess.TimeoutExpired:
        os.killpg(server.pid, signal.SIGKILL)
        server.wait()
    except ProcessLookupError:
        server.wait()


def body(request, args, model):
    budget = request.get("thinking_token_budget")
    return {
        "model": model,
        "prompt": request["prompt_token_ids"],
        "n": args.n,
        "seed": request["seed"],
        "max_tokens": args.max_tokens,
        "temperature": args.temperature,
        "top_p": args.top_p,
        "top_k": -1,
        "min_p": 0.0,
        "repetition_penalty": 1.0,
        "stop_token_ids": request["stop_token_ids"],
        "return_token_ids": True,
        **({} if budget is None else {"thinking_token_budget": budget}),
    }


def answers(reply):
    """Each choice's token ids and finish reason, in choice order; a reply without the ids is refused, since
    re-tokenizing the text could give other ids than the ones sampled."""
    out = []
    for choice in sorted(reply["choices"], key=lambda c: c["index"]):
        if choice.get("token_ids") is None:
            raise RuntimeError("the server returned a choice without token_ids; serve from a vLLM that honours them")
        out.append({"token_ids": list(choice["token_ids"]), "finish_reason": choice["finish_reason"]})
    return out


def sample(args, url, requests, model):
    started, tokens = time.monotonic(), 0

    def one(request):
        sent = body(request, args, model)
        reply = call(url, "/v1/completions", sent, timeout=args.timeout)
        drawn = {"row": request["row"], "prompt": prompt_digest(request["prompt_token_ids"])}
        return {**drawn, "thinking_token_budget": sent.get("thinking_token_budget"), "answers": answers(reply)}

    with ThreadPoolExecutor(args.workers) as pool, args.out.open("w") as f:
        for done in pool.map(one, requests):
            f.write(json.dumps(done) + "\n")
            tokens += sum(len(a["token_ids"]) for a in done["answers"])
    seconds = time.monotonic() - started
    logger.info("%s rows, %s tokens in %.0f s (%.0f tokens/s)", len(requests), tokens, seconds, tokens / seconds)
    stats = {"rows": len(requests), "tokens": tokens, "seconds": seconds, "in_flight": args.workers * args.n}
    args.out.with_suffix(".stats.json").write_text(json.dumps(stats))


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--requests", type=Path, required=True, help="what `grpo requests` wrote")
    p.add_argument("--out", type=Path, required=True, help="the answers (JSONL)")
    where = p.add_mutually_exclusive_group(required=True)
    where.add_argument("--url", help="a running server, e.g. http://localhost:8000")
    where.add_argument("--serve", help="a checkpoint folder to start a server on, and stop it after")
    p.add_argument("--model", help="the served model's name (default: the server's one model)")
    p.add_argument("--n", type=int, default=8, help="answers per row")
    p.add_argument("--max_tokens", type=int, default=8192, help="the cap on each answer's tokens")
    p.add_argument("--temperature", type=float, default=1.0)
    p.add_argument("--top_p", type=float, default=1.0)
    p.add_argument("--workers", type=int, default=8, help="requests in flight, n answers each")
    p.add_argument("--timeout", type=float, default=3600, help="seconds one request may take")
    p.add_argument("--port", type=int, default=8000, help="the port --serve starts the server on")
    p.add_argument("--gpu_memory", type=float, default=0.85, help="--serve's --gpu-memory-utilization")
    p.add_argument("--startup", type=float, default=1800, help="seconds --serve waits for the server to load")
    args = p.parse_args()
    logging.basicConfig(level=logging.INFO, format="%(asctime)s %(name)s: %(message)s")
    args.out.parent.mkdir(parents=True, exist_ok=True)
    requests = read_requests(args.requests)
    budgets = {request.get("thinking_token_budget") for request in requests}
    if None in budgets and len(budgets) > 1:
        raise ValueError(f"{args.requests} mixes rows with and without a thinking budget; one server serves one way")
    if args.url and None not in budgets:
        raise ValueError(
            f"{args.requests} carries a thinking budget, which a running server may close otherwise than "
            "REASONING_CONFIG does (a reasoning parser forces its own close); sample it with --serve"
        )
    if args.url:
        url = args.url.rstrip("/")
        sample(args, url, requests, args.model or served_model(url))
        return
    url = f"http://localhost:{args.port}"
    with args.out.with_suffix(".server.log").open("w") as log:
        server = serve(args.serve, args.port, args.gpu_memory, args.startup, log, capped=None not in budgets)
        try:
            if (model := served_model(url)) != args.serve:
                raise RuntimeError(f"port {args.port} answers for {model}, not {args.serve}: another server holds it")
            sample(args, url, requests, model)
        finally:
            stop(server)


if __name__ == "__main__":
    main()
