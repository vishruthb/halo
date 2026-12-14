"""The suite's rows, (base path, symmetry) pairs: an eval set's, and the training split's, the only rows training
draws. The command writes environmental GRPO's dataset from them."""

import argparse
import json
import random
from pathlib import Path

from .prompt import task_text
from .scouting import observe, transformed
from .tables import LAYOUTS, Tables, read_layout, read_suite, require_outside_repository


def episode_context(base, sym):
    """The context column of one row: the base by its path under the layouts root, and the symmetry it is turned by."""
    return {"base": base, "sym": sym}


def set_rows(suite, name):
    """(base path, symmetry) of every row of the suite's set ``name``, bases in the suite's order."""
    chosen = suite["sets"][name]
    return [(f"{b['source']}/{b['slug']}.json", sym) for b in chosen["bases"] for sym in chosen["symmetries"]]


def train_bases(suite):
    return {f"{b['source']}/{b['slug']}.json" for b in suite["train"]["bases"]}


def eval_bases(suite):
    """The bases of every set of the suite (dev, heldout and the rest), each by its path under the layouts root."""
    return {f"{b['source']}/{b['slug']}.json" for chosen in suite["sets"].values() for b in chosen["bases"]}


def training_rows(suite, count, seed, start=0):
    """``count`` (base path, symmetry) training rows from position ``start`` of one seeded order of the whole training
    split, wrapping around it: rounds that start where the last one ended draw every row once before any repeats."""
    train = suite["train"]
    rows = [(f"{b['source']}/{b['slug']}.json", sym) for b in train["bases"] for sym in train["symmetries"]]
    order = random.Random(seed).sample(rows, len(rows))
    return [order[(start + i) % len(order)] for i in range(count)]


def pool_rows(suite, seed):
    """Every training base once, in the suite's order, each under a training symmetry drawn from ``seed``."""
    train, rng = suite["train"], random.Random(seed)
    return [(f"{b['source']}/{b['slug']}.json", rng.choice(train["symmetries"])) for b in train["bases"]]


def scouted_base(tables, suite, path, sym, layouts=LAYOUTS):
    """The suite's base ``path`` under symmetry ``sym`` as the policy is shown it."""
    return observe(tables, transformed(tables, read_layout(suite, path, layouts), sym))


def scouted_training_base(tables, suite, path, sym, layouts=LAYOUTS):
    """The scouted training base ``path`` under symmetry ``sym``; an eval base or symmetry is refused."""
    if path not in train_bases(suite):
        raise ValueError(f"{path} is not a training base of suite {suite['name']} v{suite['version']}")
    if sym not in suite["train"]["symmetries"]:
        raise ValueError(f"symmetry {sym} is not one the suite trains on")
    return scouted_base(tables, suite, path, sym, layouts)


def environment_rows(tables, suite, rows, layouts=LAYOUTS):
    """Environmental GRPO's dataset rows: the user turn of each training row's episode and its context columns."""
    return [
        {
            "prompt": task_text(tables, scouted_training_base(tables, suite, base, sym, layouts)),
            **episode_context(base, sym),
        }
        for base, sym in rows
    ]


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--rows", type=int, help="training rows to draw (default: the whole training split)")
    p.add_argument("--seed", type=int, default=0, help="orders the training split")
    p.add_argument("--out", type=Path, required=True, help="the dataset (JSONL), outside the repository")
    args = p.parse_args()
    out = require_outside_repository(args.out, "--out")
    tables = Tables()
    suite = read_suite(tables)
    train = suite["train"]
    count = args.rows or len(train["bases"]) * len(train["symmetries"])
    rows = environment_rows(tables, suite, training_rows(suite, count, args.seed))
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text("".join(json.dumps(row) + "\n" for row in rows))


if __name__ == "__main__":
    main()
