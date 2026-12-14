import argparse
import json
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from . import sample
from .sample import REASONING_CONFIG, body, serve


class ExitedServer:
    """A ``vllm serve`` that exits at once, recording the command it was started with."""

    commands = []

    def __init__(self, command, **_):
        self.commands.append(command)
        self.returncode = 1

    def poll(self):
        return self.returncode


def requests_file(*budgets):
    path = Path(tempfile.mkdtemp()) / "requests.jsonl"
    rows = [{"row": i, "prompt_token_ids": [1], "seed": 0, "stop_token_ids": [2]} for i in range(len(budgets))]
    for row, budget in zip(rows, budgets, strict=True):
        if budget is not None:
            row["thinking_token_budget"] = budget
    path.write_text("".join(json.dumps(row) + "\n" for row in rows))
    return path


class SampleTest(unittest.TestCase):
    def test_a_request_asks_for_its_thinking_budget_and_only_then(self):
        args = argparse.Namespace(n=8, max_tokens=3072, temperature=1.0, top_p=1.0)
        request = {"row": 0, "prompt_token_ids": [1], "seed": 0, "stop_token_ids": [2]}
        self.assertNotIn("thinking_token_budget", body(request, args, "m"))
        self.assertEqual(body({**request, "thinking_token_budget": 64}, args, "m")["thinking_token_budget"], 64)

    def test_a_capped_server_starts_with_the_reasoning_config(self):
        ExitedServer.commands.clear()
        with mock.patch.object(sample.subprocess, "Popen", ExitedServer), tempfile.TemporaryFile() as log:
            for capped in (False, True):
                with self.assertRaisesRegex(RuntimeError, "exited with code 1"):
                    serve("/ckpt", 8000, 0.85, 60, log, capped=capped)
        plain, capped = ExitedServer.commands
        self.assertNotIn("--reasoning-config", plain)
        self.assertEqual(capped[capped.index("--reasoning-config") + 1], REASONING_CONFIG)
        self.assertEqual(capped[: len(plain)], plain)

    def test_an_answer_is_capped_at_8192_tokens_unless_told_otherwise(self):
        requests = requests_file(None)
        out = Path(tempfile.mkdtemp()) / "samples.jsonl"
        argv = ["sample.py", "--requests", str(requests), "--out", str(out), "--url", "http://localhost:8000"]
        with mock.patch.object(sys, "argv", [*argv, "--model", "m"]), mock.patch.object(sample, "sample") as sampled:
            sample.main()
        args, _, rows, model = sampled.call_args.args
        self.assertEqual(body(rows[0], args, model)["max_tokens"], 8192)

    def test_requests_that_mix_budgets_or_ask_a_running_server_for_one_are_refused(self):
        out = Path(tempfile.mkdtemp()) / "samples.jsonl"
        cases = [
            (requests_file(64, None), "--serve", "/ckpt", "mixes rows with and without a thinking budget"),
            (requests_file(64, 64), "--url", "http://localhost:8000", "sample it with --serve"),
        ]
        for path, where, target, message in cases:
            argv = ["sample.py", "--requests", str(path), "--out", str(out), where, target]
            refused = self.assertRaisesRegex(ValueError, message)
            with self.subTest(message=message), mock.patch.object(sys, "argv", argv), refused:
                sample.main()


if __name__ == "__main__":
    unittest.main()
