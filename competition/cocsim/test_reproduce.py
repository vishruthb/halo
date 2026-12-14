"""Exercise only the launcher, using synthetic table bytes and mocked subprocesses."""

import hashlib
import subprocess
import sys
import tempfile
import unittest
from contextlib import redirect_stderr, redirect_stdout
from io import StringIO
from pathlib import Path
from unittest.mock import call, patch

from . import reproduce

REVISION = "f" * 40
REPO_ID = "example/inkling-adapter"
ARGS = ("--adapter", REPO_ID, "--adapter-revision", REVISION)


class ReproduceTest(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        self.export = self.root / "export.json"
        self.export.write_bytes(b"synthetic table")
        self.expected = hashlib.sha256(self.export.read_bytes()).hexdigest()
        self.enterContext(patch.object(reproduce, "EXPORT", self.export))
        self.enterContext(patch.object(reproduce, "EXPORT_SHA256", self.expected))
        self.run_child = self.enterContext(patch.object(reproduce.subprocess, "run"))
        self.enterContext(redirect_stdout(StringIO()))

    def test_exact_reported_protocol_and_paths(self):
        folder = self.root / "results"
        reproduce.main([*ARGS, "--output", str(folder)])
        self.assertTrue(folder.is_dir())
        base, trained = str(folder / "base.json"), str(folder / "trained.json")
        python = [sys.executable, "-m"]
        menu = str(reproduce.HERE / "menus" / "fixr1-gated.json")
        shared = ["--menu", menu, "--set", "heldout", "--seed", "0", "1", "2", "--answer_mode", "think"]
        evaluate = [*python, "competition.cocsim.evaluate", *shared]
        adapter = ["--adapter", REPO_ID, "--adapter_revision", REVISION]
        pair = [*python, "competition.cocsim.compare", "pair", "--base", base, "--trained", trained]
        self.assertEqual(
            self.run_child.call_args_list,
            [
                call([*evaluate, "--temperature", "1.0", "--output", base], check=True),
                call([*evaluate, *adapter, "--temperature", "0.05", "--output", trained], check=True),
                call([*pair, "--output", str(folder / "paired")], check=True),
            ],
        )

    def test_default_outputs_are_fresh_and_persist(self):
        with patch.object(reproduce.tempfile, "gettempdir", return_value=str(self.root)):
            reproduce.main(ARGS)
            reproduce.main(ARGS)
        self.assertEqual(len(list(self.root.glob("cocsim-*"))), 2)

    def test_missing_or_incorrect_export_never_launches(self):
        output = self.root / "unused"
        self.export.unlink()
        for contents in (None, b"another table"):
            if contents is not None:
                self.export.write_bytes(contents)
            with self.assertRaises(SystemExit) as error:
                reproduce.main([*ARGS, "--output", str(output)])
            self.assertIn(str(self.export), str(error.exception))
            self.assertIn(self.expected, str(error.exception))
            self.assertFalse(output.exists())
        self.run_child.assert_not_called()

    def test_refuses_to_reuse_output_or_write_in_checkout(self):
        output = self.root / "used"
        output.mkdir()
        saved = output / "trained.json"
        saved.write_text("earlier result")
        for path in (output, reproduce.HERE / "forbidden"):
            with self.assertRaises(SystemExit):
                reproduce.main([*ARGS, "--output", str(path)])
        self.assertEqual(saved.read_text(), "earlier result")
        self.run_child.assert_not_called()

    def test_reject_floating_revision_and_local_path(self):
        for args in ((*ARGS[:-1], "main"), ("--adapter", str(self.root), *ARGS[2:])):
            with redirect_stderr(StringIO()), self.assertRaises(SystemExit):
                reproduce.main(args)
        self.run_child.assert_not_called()

    def test_no_pairing_after_failed_eval(self):
        self.run_child.side_effect = [None, subprocess.CalledProcessError(1, "evaluate")]
        with self.assertRaises(subprocess.CalledProcessError):
            reproduce.main([*ARGS, "--output", str(self.root / "failure")])
        self.assertEqual(self.run_child.call_count, 2)
