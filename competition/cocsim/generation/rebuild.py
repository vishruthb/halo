"""Regenerate checkpoint 107's SFT labels from teacher records and frozen prompt pairs.

From the repository root, run `python competition/cocsim/generation/rebuild.py DATASET_DIR`.
Add `--out /path/outside/checkout/new.jsonl` to save the byte-verified reconstruction.
The reference rows supply only the system and user messages, in their original order.
This checks the selected teacher records, orientation transforms and tallies. Regenerating
scouts, searching for plans and checking game legality still require the client tables.
"""

import argparse
import hashlib
import json
import sys
from pathlib import Path
from types import SimpleNamespace

if __package__ in (None, ""):
    sys.path.insert(0, str(Path(__file__).resolve().parents[3]))

from competition.cocsim import sft
from competition.cocsim.menu import menu_digest
from competition.cocsim.tables import require_outside_repository

MENU = "9657f28fc47e30a4da68d5aae1c07de4bfbf08acd561aebd1dd1087e82ed5629"
TEACHER = "97ab3abbc77ec2db91a6a1ca12f860a343e956e9e7dc405d7b43103952176419"
ROWS = "69e00dd27f45e8a0c427954b63c3633670b4a922ab60b914c8a0b5ce4dbe9246"


def prompts(path):
    """Discard previous answers. An input of prompt-only rows works identically."""
    with path.open(encoding="utf-8") as stream:
        for line in stream:
            pair = json.loads(line)["messages"][:2]
            if [m["role"] for m in pair] != ["system", "user"]:
                raise ValueError("expected a system message and a scouted training base")
            yield pair


def labels(menu, teacher):
    armies = {entry["id"]: entry["army"] for entry in menu["loadouts"]}
    digest = menu_digest(menu)
    for where, record in sft.teacher_records(teacher):
        if record["base"] == menu["example"]["base"]:
            continue
        answer, why = sft.record_answer(record, armies, digest)
        if why or record["sym"] != 0:
            raise ValueError(f"invalid teacher input at {where}")
        for sym in range(8):
            moved = sft.turned(answer, sym) if sym else answer
            key = moved["loadout"]
            # A tally needs only the spending ledger. This does not create a legality verdict.
            ledger = SimpleNamespace(loadout=key, plan={"army": armies[key], "actions": moved["actions"]})
            yield sft.assistant_label(moved, ledger)


def rebuild(folder):
    menu = folder / "fixr1-gated.json"
    teacher = folder / "teacher-nodr.jsonl"
    for path, pin in ((menu, MENU), (teacher, TEACHER)):
        if hashlib.sha256(path.read_bytes()).hexdigest() != pin:
            raise ValueError(f"unexpected checkpoint 107 input {path}")
    turns = labels(json.loads(menu.read_bytes()), teacher)
    lines = []
    for pair, label in zip(prompts(folder / "rows.jsonl"), turns, strict=True):
        row = {"messages": [*pair, label], "reasoning_effort": sft.REASONING_EFFORT}
        lines.append(json.dumps(row))
    payload = ("\n".join(lines) + "\n").encode()
    if len(lines) != 1736 or hashlib.sha256(payload).hexdigest() != ROWS:
        raise ValueError("regenerated training rows do not match the published dataset hash")
    return payload


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("dataset", type=Path)
    parser.add_argument("--out", type=Path)
    args = parser.parse_args()
    payload = rebuild(args.dataset)
    if args.out:
        with require_outside_repository(args.out, "--out").open("xb") as stream:
            stream.write(payload)
    print(f"Verified 1,736 SFT rows from 219 teacher records. SHA-256 {ROWS}")  # noqa: T201


if __name__ == "__main__":
    main()
