"""Fan `coceval run` over Modal CPU containers, one shard of bases per container, and merge the row files.

    uvx --python 3.12 --from modal modal run modal/eval.py --eval-set heldout --policy search:Dragon:17 \
        --out RESULTS.json [--shards 14] [--suite evalsets/th18-v2.json] [--extra "--population 48 --iterations 10"]
        [--case-key KEY.json, for plans:DIR named by case id]

Every symmetry of a base runs in the same shard; the merged file has the same rows a local `coceval run` writes, so
`coceval report` and `coceval compare` read either. For `plans:DIR` the local plan files are shipped to each container;
plans named by case id need `--case-key` (the key file `coceval cases` wrote, a results file, or 64 hex digits), which
every shard then shares. Other policies get a fresh random key per shard (a `cmd:` planner could read a key passed on
the command line); the merged file keeps one key if the shards share it and lists each shard's in config.modal.
`cmd:` planners run inside the container, so they need whatever they import to be in the image; `coceval run` points
them at a training-pool folder it writes in the container and runs them in an empty working folder, so the command
must name its files by absolute path. The image also holds the full layouts and this checkout, so nothing but the
harness keeps a planner there from reading eval files: run only planners that load bases from the training pool.

The table export holds the client's data tables, which are not redistributed. It is mounted into the containers at
run time; it is never baked into a public image or put in a public repository. The binary is built from this
checkout.
"""

import json
import os
import re
import shlex
import subprocess
import sys
from pathlib import Path

import modal

REPO = Path(__file__).resolve().parents[1]
# Beside the crate (competition/cocsim/sim in the team repo): layouts/ and data/.
LAYOUTS = Path(os.environ.get("COCSIM_LAYOUTS", REPO.parent / "layouts"))
DATA = Path(os.environ.get("COCSIM_DATA", REPO.parent / "data/coc-18.600.7-th18.json"))
CPU = 8

image = (
    modal.Image.from_registry("rust:1.88-slim-bookworm", add_python="3.12")
    .add_local_dir(REPO, "/cocsim", copy=True, ignore=["target", "**/target", ".git", "**/__pycache__"])
    .run_commands("cd /cocsim && cargo build --release --bin coceval")
    .add_local_dir(LAYOUTS, "/layouts")
    .add_local_file(DATA, "/data/th18.json")
)

app = modal.App("cocsim-eval", image=image)


@app.function(cpu=CPU, memory=4096, timeout=6 * 3600)
def shard(args: list[str], index: int, count: int, plans: dict[str, str]) -> dict:
    if plans:
        folder = Path("/tmp/plans")
        folder.mkdir(exist_ok=True)
        for name, text in plans.items():
            (folder / name).write_text(text)
    out = f"/tmp/rows-{index}.json"
    command = [
        "/cocsim/target/release/coceval",
        "run",
        "--data",
        "/data/th18.json",
        "--layouts",
        "/layouts",
        "--threads",
        str(CPU),
        *args,
        "--shard",
        f"{index}/{count}",
        "--out",
        out,
        "--quiet",
    ]
    done = subprocess.run(command, cwd="/cocsim", capture_output=True, text=True)
    if done.returncode != 0:
        raise RuntimeError(f"shard {index}/{count}: {done.stderr[-4000:]}")
    return json.loads(Path(out).read_text())


def merge(parts: list[dict], expected: int | None = None) -> dict:
    """One results file from shard files of the same run; refuses repeated battles and, given `expected`, a row count
    that is off (a lost shard)."""
    keys = ("suite", "suite_checksum", "set", "policy", "army", "data_sha256")
    for p in parts[1:]:
        for k in keys:
            if p[k] != parts[0][k]:
                raise ValueError(f"shards disagree on {k}: {p[k]!r} vs {parts[0][k]!r}")
    merged = {k: parts[0][k] for k in keys}
    shard_keys = [p.get("case_key") for p in parts]
    merged["case_key"] = shard_keys[0] if len(set(shard_keys)) == 1 else None
    merged["config"] = dict(parts[0]["config"], modal={"shards": len(parts), "cpu": CPU, "case_keys": shard_keys})
    merged["shard"] = None
    rows = [r for p in parts for r in p["rows"]]

    def key(r):
        return (r["source"], r["base"], r["sym"], r["seed"])

    if len({key(r) for r in rows}) != len(rows):
        raise ValueError("shards repeat a (base, symmetry, seed)")
    if expected is not None and len(rows) != expected:
        raise ValueError(f"{len(rows)} rows from the shards, expected {expected}")
    merged["rows"] = sorted(rows, key=key)
    return merged


@app.local_entrypoint()
def main(
    eval_set: str,
    policy: str,
    out: str,
    shards: int = 0,
    suite: str = "evalsets/th18-v2.json",
    extra: str = "",
    case_key: str = "",
):
    doc = json.loads((REPO / suite).read_text())
    bases = len(doc["sets"][eval_set]["bases"])
    expected = None if "--only" in extra else bases * len(doc["sets"][eval_set]["symmetries"]) * len(doc["seeds"])
    count = min(shards or bases, bases)
    plans = {}
    if policy.startswith("plans:"):
        folder = Path(policy.removeprefix("plans:")).expanduser()
        plans = {p.name: p.read_text() for p in sorted(folder.glob("*.json"))}
        policy = "plans:/tmp/plans"
    key_args = []
    if case_key:
        if not policy.startswith("plans:"):
            raise ValueError("--case-key is for plans: policies (a cmd: planner could read it from the command line)")
        if not re.fullmatch(r"[0-9a-fA-F]{64}", case_key):
            case_key = json.loads(Path(case_key).expanduser().read_text())["case_key"]
        key_args = ["--case-key", case_key]
    args = ["--suite", suite, "--set", eval_set, "--policy", policy, *key_args, *shlex.split(extra)]
    parts = list(shard.starmap([(args, i, count, plans) for i in range(count)]))
    merged = merge([p for p in parts if p["rows"]] or parts, expected)
    Path(out).parent.mkdir(parents=True, exist_ok=True)
    Path(out).write_text(json.dumps(merged, indent=1) + "\n")
    invalid = sum(r["invalid"] for r in merged["rows"])
    sys.stdout.write(
        f"{len(merged['rows'])} rows ({invalid} invalid) from {count} shards -> {out}; summarize with: coceval report {out}\n"
    )
