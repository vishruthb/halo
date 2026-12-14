"""Score the release and the pinned LoRA in sequence at their reported sampling temperatures.

The TH18 client table export must already be available. This command does not fetch it.
"""

import argparse
import hashlib
import re
import subprocess
import sys
import tempfile
from pathlib import Path

from .tables import EXPORT, HERE, require_outside_repository

EXPORT_SHA256 = "c356e255d2b696136ddee8f2d877ae6b31620047ab6f4eaf433d33e35c756f3d"
MENU = HERE / "menus" / "fixr1-gated.json"


def verify_export():
    required = f"Required TH18 client export at {EXPORT} with SHA-256 {EXPORT_SHA256}."
    try:
        with EXPORT.open("rb") as stream:
            actual = hashlib.file_digest(stream, "sha256").hexdigest()
    except OSError as exc:
        raise SystemExit(f"{required} Cannot read file ({exc.strerror}). No evaluation started.") from exc
    if actual != EXPORT_SHA256:
        raise SystemExit(f"{required} Found SHA-256 {actual}. No evaluation started.")


def new_output(path):
    if path is None:
        parent = require_outside_repository(tempfile.gettempdir(), "temporary directory")
        return Path(tempfile.mkdtemp(prefix="cocsim-", dir=parent))
    if path.is_symlink():
        raise SystemExit(f"Give --output a new directory, not a link at {path}")
    folder = require_outside_repository(path, "--output")
    try:
        folder.mkdir(parents=True)
    except FileExistsError as exc:
        raise SystemExit(f"{folder} already exists. Give --output a new directory.") from exc
    return folder


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--adapter", required=True, help="Hugging Face adapter repo ID, owner/name")
    parser.add_argument("--adapter-revision", required=True, help="40-character Hugging Face adapter commit")
    parser.add_argument("--output", type=Path, help="new directory outside the checkout (default: fresh temp folder)")
    args = parser.parse_args(argv)
    if not re.fullmatch(r"[\w-][\w.-]*/[\w-][\w.-]*", args.adapter) or Path(args.adapter).is_dir():
        parser.error("--adapter must be a Hugging Face owner/name without a local directory shadowing it")
    if not re.fullmatch("[0-9a-f]{40}", args.adapter_revision):
        parser.error("--adapter-revision must be a full 40-character lowercase commit SHA")
    verify_export()
    folder = new_output(args.output)
    print(f"Saving evals and paired results in {folder}", flush=True)  # noqa: T201
    base, trained = str(folder / "base.json"), str(folder / "trained.json")
    python = [sys.executable, "-m"]
    shared = ["--menu", str(MENU), "--set", "heldout", "--seed", "0", "1", "2", "--answer_mode", "think"]
    evaluate = [*python, f"{__package__}.evaluate", *shared]
    adapter = ["--adapter", args.adapter, "--adapter_revision", args.adapter_revision]
    pair = [*python, f"{__package__}.compare", "pair", "--base", base, "--trained", trained]
    subprocess.run([*evaluate, "--temperature", "1.0", "--output", base], check=True)
    subprocess.run([*evaluate, *adapter, "--temperature", "0.05", "--output", trained], check=True)
    subprocess.run([*pair, "--output", str(folder / "paired")], check=True)


if __name__ == "__main__":
    main()
