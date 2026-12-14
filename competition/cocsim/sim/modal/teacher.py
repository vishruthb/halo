"""Teacher attacks for Inkling's SFT: `cocplan --loadout search` on every base of a training pool, one base per Modal
CPU container, with the reports and a summary written to the raidbench-inkling-cache volume.

    COCSIM_TRAINPOOL=POOL MODAL_PROFILE=rltesting uvx --python 3.12 --from modal==1.7.0 modal run [--detach] \
        modal/teacher.py --label LABEL [--army "Dragon:17,Balloon:2"] [--population 96] [--elite 16] [--iterations 24]
        [--beliefs 4] [--groups 3] [--seed 1] [--only SOURCE/SLUG,...] [--limit N] [--extra "..."] [--local-out DIR]

POOL is a `coceval trainpool` folder (default pools/th18-v2 beside the crate, competition/cocsim/pools/th18-v2 in the
team repo; when it is missing the run stops with the command that builds it): the suite's training bases with
near-copies of every eval base removed. It is the only base folder the containers see; each task builds a one-base
layouts folder from it (POOL/SOURCE/SLUG.json under an index.json naming the slug and its near-copy group) and runs
cocplan on it with --donors POOL, so the guesses at hidden traps and buildings borrow only from the pool, never
from the base being planned or its near-copy group (cocplan's own rule). --army is the troops (cocplan keeps them
fixed; --loadout search chooses everything else: heroes, equipment, pets, the Warden's mode, spells, siege machine,
Clan Castle troops and spells, and where and when each is used). Several armies, separated by ";", each run as their
own task; a base then keeps the one whose plan scores best on cocplan's fresh guesses ("expected"), ties going to the
first listed.

The search budget defaults to population 96, elite 16, 24 iterations and 4 belief guesses: 9,216 search battles a
base, 4.8 times cocplan's default (48 x 10 x 4 = 1,920). On six pool bases the default took about 27 s on a Modal
container (24 threads, ~7 thread-minutes) and its best per iteration was still moving at iteration 10; population 96
reached the 400-point ceiling on its guesses by iteration 8 to 17 on four of the five bases that ran, and raised the
mean score on fresh guesses from 297 to 344 and the mean outcome from 2.2 to 2.6 stars. 24 iterations keeps most of
that at four fifths of the cost of 30. Measured on the 140-base pool (label prelim): 53 to 192 s a base (mean 107 s,
37 thread-minutes; a cpu=8 container shows 24 CPUs and cocplan uses them all), 211 s for the whole run with every
base in its own container, billed $5.83 (about $0.04 a base; CPU at $0.0473 per core-hour).

Plans are made on each base's stored orientation (symmetry 0). competition/cocsim/sft.py turns each sym-0 plan with
its base itself (--symmetries 0 1 2 3 4 5 6 7), so one report per base is what it reads; the summary records how the
plan scores when cocsim turns plan and base together (cocsim_transform, cocsim_transform_plan), as a check on that.

Each task also replays its report: the cocsim command built in the same image plays the chosen plan on the full base
with --seed 0 and must give the report's outcome and warnings exactly; the library from the same build plays seeds 0,
1 and 2 (the eval's seeds) and gives the eval's verdict on the plan (cocsim_check). It also counts the plan's points
off the centres of their half-tile deploy cells (off_cell): sft.py writes every drop and cast of an answer at its
cell's centre, and cocplan proposes only such points, so the count is 0 and the answer is the plan the report scored.

Written to /vol/cocsim/teacher-LABEL/ on the volume (a new folder; an existing one is refused, nothing else is
touched):
    reports/SOURCE/SLUG.json   cocplan's report of the base's chosen plan, byte for byte as cocplan wrote it
                               (sft.py REPORTS/SOURCE --source SOURCE reads one source's folder)
    teacher.jsonl              {"base": "SOURCE/SLUG.json", "sym": 0, "plan", "army"} per base, all sources in one file
                               (sft.py teacher.jsonl, without --source)
    runs/ARMY/SOURCE/SLUG.json every task's result as it finished: the report text, timings and checks
    summary.json               config (cocplan flags, commit, engine SHA-256, pool checksum, export SHA-256, Modal
                               settings), one row per base (stars, percent, ticks, expected, battles, seconds, CPU
                               seconds, actions, loadout, warnings, checks) and totals; failed tasks with their errors
    table.txt                  one line per base and the totals
With --local-out the same files are also copied to a local folder.

The table export (COCSIM_DATA, default data/coc-18.600.7-th18.json beside the crate) holds the client's data tables,
which are not redistributed: it is mounted into containers of this Modal workspace at run time, never baked into an
image, written to the volume or put in a public repository. The binaries are built from this checkout.
"""

import ctypes
import hashlib
import json
import os
import shlex
import subprocess
import sys
import tempfile
import time
from collections import Counter
from pathlib import Path

import modal

REPO = Path(__file__).resolve().parents[1]
# Beside the crate (competition/cocsim/sim in the team repo): data/, layouts/ and pools/ (coceval trainpool's output).
TRAINPOOL = Path(os.environ.get("COCSIM_TRAINPOOL", REPO.parent / "pools/th18-v2"))
DATA = Path(os.environ.get("COCSIM_DATA", REPO.parent / "data/coc-18.600.7-th18.json"))
LAYOUTS = Path(os.environ.get("COCSIM_LAYOUTS", REPO.parent / "layouts"))
# Stops a run without a pool before it contacts Modal, with the command that builds the pool.
if modal.is_local() and not (TRAINPOOL / "index.json").is_file():
    raise SystemExit(
        f"no training pool at {TRAINPOOL}; set COCSIM_TRAINPOOL or build it with\n    "
        + shlex.join(
            [
                "cargo",
                "run",
                "--release",
                "--locked",
                "--manifest-path",
                str(REPO / "Cargo.toml"),
                "--bin",
                "coceval",
                "--",
                "trainpool",
                "--suite",
                str(REPO / "evalsets/th18-v2.json"),
                "--layouts",
                str(LAYOUTS),
                "--out",
                str(TRAINPOOL),
            ]
        )
    )
SUITE = "/cocsim/evalsets/th18-v2.json"
VOLUME = "/vol"
CPU = 8
MEMORY = 8192
# Actions an Inkling answer may hold (competition/cocsim/plan.py MAX_ACTIONS); counted here, not enforced.
INKLING_MAX_ACTIONS = 48
BATTLE_TICKS = 10800
# The half-tile deploy cells an Inkling answer writes its points at (competition/cocsim/scouting.py point_cell and
# cell_point: CELL tiles wide from -BORDER, SIDE per axis), and the actions with a point (sft.py PLACED).
BORDER, CELL, SIDE = 3, 0.5, 100
PLACED = frozenset({"deploy", "deploy_hero", "cast", "deploy_siege", "deploy_cc", "deploy_recalled"})
# What the library and the commands are built from (engine_sha256): the crate's source, and the files at the crate's
# root that cargo reads without being named (build.rs, .cargo/config.toml, rust-toolchain and rust-toolchain.toml).
ENGINE = ("src", "include", "Cargo.toml", "Cargo.lock", "build.rs", ".cargo", "rust-toolchain", "rust-toolchain.toml")


def git(*args: str) -> str:
    """Output of a git command run in the crate's folder; empty when it fails (outside a repository) or there is no
    git."""
    try:
        return subprocess.run(["git", "-C", str(REPO), *args], capture_output=True, text=True).stdout
    except (OSError, UnicodeDecodeError):
        return ""


def engine_sha256() -> str:
    """SHA-256 of the crate's engine as checked out, the same in any repository that holds the crate: of the sorted
    `sha256sum` lines ("HASH  PATH", PATH relative to the crate) of the tracked files under src/ and include/, of
    Cargo.toml and Cargo.lock, and of build.rs, .cargo/ and rust-toolchain(.toml) when the repository tracks them.
    In a shell in the crate:
        git ls-files -z src include Cargo.toml Cargo.lock build.rs .cargo rust-toolchain rust-toolchain.toml |
            LC_ALL=C sort -z | xargs -0 shasum -a 256 | shasum -a 256
    "unknown" (and the commit dirty) when there is no git or repository, or one of those files cannot be read, such
    as a tracked file deleted from the working tree.
    """
    paths = sorted(p for p in git("ls-files", "-z", "--", *ENGINE).split("\0") if p)
    try:
        lines = "".join(f"{hashlib.sha256((REPO / p).read_bytes()).hexdigest()}  {p}\n" for p in paths)
    except OSError:
        return "unknown"
    return hashlib.sha256(lines.encode()).hexdigest() if paths else "unknown"


def provenance() -> tuple[str, str]:
    """The commit and engine_sha256() of the checkout. The commit is HEAD of the repository holding the crate, marked
    dirty when tracked files under the crate differ from it, files under ENGINE are untracked, or engine_sha256() is
    unknown. In a container: the image's COCSIM_COMMIT and COCSIM_ENGINE_SHA256."""
    if not modal.is_local():
        return os.environ.get("COCSIM_COMMIT", "unknown"), os.environ.get("COCSIM_ENGINE_SHA256", "unknown")
    engine = engine_sha256()
    head = git("rev-parse", "HEAD").strip()
    dirty = (
        git("status", "--porcelain", "--untracked-files=no", "--", ".").strip()
        or git("status", "--porcelain", "--untracked-files=all", "--", *ENGINE).strip()
        or engine == "unknown"
    )
    return (head or "unknown") + ("-dirty" if dirty else ""), engine


# Taken once, when the module is imported: `modal run` builds the image before main runs, so the image's environment
# (COCSIM_COMMIT is what cocsim_version reports) and config.json both take the commit and engine_sha256 from here.
COMMIT, ENGINE_SHA256 = provenance()

image = (
    modal.Image.from_registry("rust:1.88-slim-bookworm", add_python="3.12")
    .env({"COCSIM_COMMIT": COMMIT, "COCSIM_ENGINE_SHA256": ENGINE_SHA256})
    .add_local_dir(
        REPO, "/cocsim", copy=True, ignore=["target", "**/target", ".git", "**/__pycache__", "modal", "python"]
    )
    .run_commands("cd /cocsim && cargo build --release --locked --lib --bin cocplan --bin cocsim")
    .add_local_file(REPO / "python/abi_check.py", "/check/abi_check.py")
    .add_local_file(DATA, "/data/th18.json")
    .add_local_dir(TRAINPOOL, "/trainpool")
)

with image.imports():
    # Unix only; plan_base measures cocplan's CPU time with it.
    import resource

    # python/abi_check.py, which the image holds in /check.
    sys.path.insert(0, "/check")
    from abi_check import REPLY_BYTES, Library, play_cli

app = modal.App("cocsim-teacher", image=image)
volume = modal.Volume.from_name("raidbench-inkling-cache")


def army_tag(army: str) -> str:
    """A folder name for an army: "Dragon:17,Balloon:2" -> "Dragon17-Balloon2"."""
    return "-".join(part.replace(":", "").replace(" ", "") for part in army.split(","))


def count_actions(plan: dict) -> int:
    """Actions of the plan as an Inkling answer counts them (sft.answer_plan): deploys folded in, actions at or past
    the battle's last tick dropped."""
    entries = list(plan.get("deploys") or []) + list(plan.get("actions") or [])
    return sum(1 for e in entries if e.get("tick") is None or e["tick"] < BATTLE_TICKS)


def off_cell(plan: dict) -> int:
    """Coordinates of the plan's drops and casts that sft.answer_plan would move: not the centre of their half-tile
    deploy cell (sft.cell_centre leaves a coordinate off the cells as it is)."""

    def centre(v):
        c = int((v + BORDER) // CELL)
        return -BORDER + (c + 0.5) * CELL if 0 <= c < SIDE else v

    entries = [{"type": "deploy", **d} for d in plan.get("deploys") or []] + list(plan.get("actions") or [])
    return sum(centre(e[k]) != e[k] for e in entries if e["type"] in PLACED for k in ("x", "y"))


def loadout_key(army: dict) -> dict:
    """The chosen loadout in a comparable form."""
    heroes = [
        {"name": h["name"], "equipment": sorted(h.get("equipment") or []), "pet": h.get("pet"), "mode": h.get("mode")}
        for h in army.get("heroes") or []
    ]
    return {
        "troops": army.get("troops") or {},
        "heroes": sorted(heroes, key=lambda h: h["name"]),
        "spells": army.get("spells") or {},
        "siege": army.get("siege"),
        "cc_troops": army.get("cc_troops") or {},
        "cc_spells": army.get("cc_spells") or {},
    }


def cpu_info() -> dict:
    """What the container reports about its CPUs, for the summary."""
    try:
        cpu_max = Path("/sys/fs/cgroup/cpu.max").read_text().strip()
    except OSError:
        cpu_max = None
    return {"cpu_count": os.cpu_count(), "affinity": len(os.sched_getaffinity(0)), "cgroup_cpu_max": cpu_max}


def cpu_threads() -> int:
    """Threads for cocplan: the container's CPU quota (cgroup cpu.max) in whole CPUs, else the CPUs it may run on."""
    try:
        quota, period = Path("/sys/fs/cgroup/cpu.max").read_text().split()
        if quota != "max":
            return max(1, -(-int(quota) // int(period)))
    except (OSError, ValueError):
        pass
    return len(os.sched_getaffinity(0))


@app.function(cpu=CPU, memory=MEMORY, timeout=3 * 3600, retries=modal.Retries(max_retries=2, initial_delay=5.0))
def plan_base(task: dict) -> dict:
    """cocplan on one pool base with one army, then the replay checks. Errors come back in the result."""
    source, slug = task["base"].split("/")
    started = time.time()
    try:
        work = Path(tempfile.mkdtemp())
        layouts = work / "layouts" / source
        layouts.mkdir(parents=True)
        layout_text = (Path("/trainpool") / source / f"{slug}.json").read_text()
        (layouts / f"{slug}.json").write_text(layout_text)
        (layouts / "index.json").write_text(json.dumps([{"slug": slug, "split": "train", "group": task["group"]}]))
        out = work / "out"
        threads = cpu_threads()
        command = [
            "/cocsim/target/release/cocplan",
            "--data",
            "/data/th18.json",
            "--layouts",
            str(layouts),
            "--split",
            "all",
            "--only",
            slug,
            "--army",
            task["army"],
            "--loadout",
            "search",
            "--donors",
            "/trainpool",
            "--suite",
            SUITE,
            "--threads",
            str(threads),
            "--out",
            str(out),
            *task["flags"],
        ]
        before = resource.getrusage(resource.RUSAGE_CHILDREN)
        t0 = time.time()
        done = subprocess.run(command, capture_output=True, text=True)
        seconds = time.time() - t0
        after = resource.getrusage(resource.RUSAGE_CHILDREN)
        if done.returncode != 0:
            return {**task, "error": f"cocplan exited {done.returncode}: {done.stderr[-4000:]}"}
        report_text = (out / f"{slug}.json").read_text()
        report = json.loads(report_text)
        plan_text = json.dumps(report["plan"])

        lib = Library("/cocsim/target/release/libcocsim.so")
        for name, args in (
            ("cocsim_transform", [ctypes.c_char_p, ctypes.c_char_p, ctypes.c_uint32]),
            ("cocsim_transform_plan", [ctypes.c_char_p, ctypes.c_uint32]),
        ):
            f = getattr(lib.lib, name)
            f.argtypes = [*args, ctypes.c_char_p, ctypes.c_size_t]
            f.restype = ctypes.c_int64

        def transformed(call):
            buf = ctypes.create_string_buffer(REPLY_BYTES)
            n = call(buf)
            text = buf.raw[: abs(n)].decode()
            if n < 0:
                raise RuntimeError(text)
            return text

        o = report["outcome"]
        want = {
            "stars": o["stars"],
            "percent": o["percent"],
            "ticks": o["ticks"],
            "town_hall_destroyed": o["town_hall_destroyed"],
            "warnings": report["warnings"],
        }
        cli = play_cli("/cocsim/target/release/cocsim", "/data/th18.json", layout_text, plan_text, 0)
        seeds = [lib.play("/data/th18.json", layout_text, plan_text, s) for s in (0, 1, 2)]
        ok, verdict = lib.check("/data/th18.json", layout_text, plan_text)
        syms = []
        for s in range(8):
            moved_layout = transformed(
                lambda b, s=s: lib.lib.cocsim_transform(b"/data/th18.json", layout_text.encode(), s, b, REPLY_BYTES)
            )
            moved_plan = transformed(
                lambda b, s=s: lib.lib.cocsim_transform_plan(plan_text.encode(), s, b, REPLY_BYTES)
            )
            r = lib.play("/data/th18.json", moved_layout, moved_plan, 0)
            syms.append([r.get("stars"), r.get("percent")])
        checks = {
            "cli_equal": cli == want,
            "cli": None if cli == want else cli,
            "lib_seed0_equal": seeds[0] == want,
            "seeds": [[r.get("stars"), r.get("percent")] for r in seeds],
            "check": verdict if ok else {"error": verdict},
            "syms": syms,
            "off_cell": off_cell(report["plan"]),
        }
        return {
            **task,
            "report_text": report_text,
            "stdout": done.stdout,
            "seconds": round(seconds, 2),
            "cpu_seconds": round((after.ru_utime - before.ru_utime) + (after.ru_stime - before.ru_stime), 2),
            "threads": threads,
            "cpu_info": cpu_info(),
            "task_seconds": round(time.time() - started, 2),
            "checks": checks,
        }
    except Exception as exc:  # noqa: BLE001 - reported per task
        return {**task, "error": f"{type(exc).__name__}: {exc}"}


def base_row(result: dict) -> dict:
    report = json.loads(result["report_text"])
    plan = report["plan"]
    search = report.get("search") or {}
    checks = result["checks"]
    kinds = Counter(["deploy"] * len(plan.get("deploys") or []) + [a["type"] for a in plan.get("actions") or []])
    return {
        "base": result["base"],
        "army": result["army"],
        "stars": report["outcome"]["stars"],
        "percent": report["outcome"]["percent"],
        "ticks": report["outcome"]["ticks"],
        "town_hall_destroyed": report["outcome"]["town_hall_destroyed"],
        "expected": report["expected"],
        "chosen": report["chosen"],
        "results": report["results"],
        "battles": search.get("battles"),
        "best_source": search.get("best_source"),
        "history_best": [h[0] for h in search.get("history") or []],
        "seconds": result["seconds"],
        "cpu_seconds": result["cpu_seconds"],
        "threads": result["threads"],
        "cpu_info": result.get("cpu_info"),
        "actions": count_actions(plan),
        "action_kinds": dict(sorted(kinds.items())),
        "over_cap": count_actions(plan) > INKLING_MAX_ACTIONS,
        "loadout": loadout_key(plan.get("army") or {}),
        "warnings": report["warnings"],
        "not_simulated": [w for w in report["warnings"] if w.startswith("not simulated")],
        "seeds": checks["seeds"],
        "cli_equal": checks["cli_equal"],
        "lib_seed0_equal": checks["lib_seed0_equal"],
        "valid": checks["check"].get("valid"),
        "problems": checks["check"].get("problems", [checks["check"].get("error")]),
        "syms": checks["syms"],
        "off_cell": checks["off_cell"],
    }


def totals(rows: list[dict]) -> dict:
    n = len(rows)
    if n == 0:
        return {"bases": 0}

    def mean(xs):
        return round(sum(xs) / len(xs), 3)

    actions = [r["actions"] for r in rows]
    sym_pct = [p for r in rows for _, p in r["syms"] if p is not None]
    return {
        "bases": n,
        "stars_mean": mean([r["stars"] for r in rows]),
        "percent_mean": mean([r["percent"] for r in rows]),
        "stars_hist": dict(sorted(Counter(r["stars"] for r in rows).items())),
        "three_seed_stars_mean": mean([s for r in rows for s, _ in r["seeds"]]),
        "three_seed_percent_mean": mean([p for r in rows for _, p in r["seeds"]]),
        "sym_percent_mean": mean(sym_pct) if sym_pct else None,
        "sym_spread_mean": mean([max(p for _, p in r["syms"]) - min(p for _, p in r["syms"]) for r in rows]),
        "expected_mean": mean([r["expected"] for r in rows]),
        "chosen": dict(Counter(r["chosen"] for r in rows)),
        "armies": dict(Counter(r["army"] for r in rows)),
        "actions": {
            "min": min(actions),
            "max": max(actions),
            "mean": mean(actions),
            "hist": dict(sorted(Counter(actions).items())),
            "over_cap": sum(a > INKLING_MAX_ACTIONS for a in actions),
            "cap": INKLING_MAX_ACTIONS,
        },
        "battles": sum(r["battles"] or 0 for r in rows),
        "seconds_mean": mean([r["seconds"] for r in rows]),
        "cpu_seconds": round(sum(r["cpu_seconds"] for r in rows), 1),
        "cpu_seconds_mean": mean([r["cpu_seconds"] for r in rows]),
        "replay_cli_equal": sum(r["cli_equal"] for r in rows),
        "replay_lib_equal": sum(r["lib_seed0_equal"] for r in rows),
        "valid": sum(bool(r["valid"]) for r in rows),
        "off_cell_plans": sum(r["off_cell"] > 0 for r in rows),
        "with_not_simulated": sum(bool(r["not_simulated"]) for r in rows),
    }


def table(rows: list[dict], summary: dict) -> str:
    lines = [
        f"{'base':24} {'army':22} {'outcome':>9} {'seeds 0,1,2':>20} {'sym % min-max':>14} {'exp':>7} {'from':>9} {'acts':>4} {'secs':>6} {'cpu-s':>7}"
    ]
    for r in rows:
        sym = [p for _, p in r["syms"]]
        seeds = " ".join(f"{s}*{p}" for s, p in r["seeds"])
        lines.append(
            f"{r['base']:24} {army_tag(r['army'])[:22]:22} {r['stars']}* {r['percent']:>3}% {seeds:>20} {min(sym):>6}-{max(sym):<7} "
            f"{r['expected']:>7.1f} {r['chosen']:>9} {r['actions']:>4} {r['seconds']:>6.0f} {r['cpu_seconds']:>7.0f}"
        )
    t = summary
    lines.append(
        f"{t['bases']} bases: {t.get('stars_mean')}* {t.get('percent_mean')}% (seed 0), {t.get('three_seed_stars_mean')}* "
        f"{t.get('three_seed_percent_mean')}% (seeds 0-2); actions {t.get('actions')}; {t.get('cpu_seconds')} CPU-s"
    )
    return "\n".join(lines) + "\n"


@app.function(cpu=1, memory=2048, volumes={VOLUME: volume}, timeout=12 * 3600)
def drive(settings: dict) -> dict:
    """Fans the tasks out, writes each result to the volume as it lands, then picks each base's plan and writes the
    reports, teacher.jsonl, summary.json and table.txt."""
    folder = Path(VOLUME) / "cocsim" / f"teacher-{settings['label']}"
    volume.reload()
    if folder.exists():
        raise FileExistsError(f"{folder} exists; choose another --label")
    folder.mkdir(parents=True)
    (folder / "config.json").write_text(json.dumps(settings, indent=1) + "\n")
    volume.commit()
    results, failed = [], []
    last_commit = time.time()
    for result in plan_base.map(settings["tasks"], order_outputs=False, return_exceptions=True):
        if isinstance(result, BaseException) or "error" in result:
            failed.append({"error": repr(result)} if isinstance(result, BaseException) else result)
            continue
        results.append(result)
        source, slug = result["base"].split("/")
        path = folder / "runs" / army_tag(result["army"]) / source / f"{slug}.json"
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(json.dumps(result, indent=1) + "\n")
        if time.time() - last_commit > 60:
            volume.commit()
            last_commit = time.time()
    armies = settings["armies"]
    by_base: dict[str, list[dict]] = {}
    for r in results:
        by_base.setdefault(r["base"], []).append(r)
    rows, records = [], []
    for task_base in dict.fromkeys(t["base"] for t in settings["tasks"]):
        runs = by_base.get(task_base)
        if not runs:
            continue
        best = max(runs, key=lambda r: (json.loads(r["report_text"])["expected"], -armies.index(r["army"])))
        source, slug = task_base.split("/")
        (folder / "reports" / source).mkdir(parents=True, exist_ok=True)
        (folder / "reports" / source / f"{slug}.json").write_text(best["report_text"])
        report = json.loads(best["report_text"])
        records.append(
            json.dumps({"base": f"{task_base}.json", "sym": 0, "plan": report["plan"], "army": report["army"]})
        )
        row = base_row(best)
        row["candidates"] = {r["army"]: json.loads(r["report_text"])["expected"] for r in runs}
        rows.append(row)
    (folder / "teacher.jsonl").write_text("".join(line + "\n" for line in records))
    loadouts = Counter(json.dumps(r["loadout"], sort_keys=True) for r in rows)
    parts = {
        "heroes": Counter(h["name"] for r in rows for h in r["loadout"]["heroes"]),
        "hero_sets": Counter(", ".join(h["name"] for h in r["loadout"]["heroes"]) for r in rows),
        "equipment": Counter(
            f"{h['name']}: {' + '.join(h['equipment'])}" for r in rows for h in r["loadout"]["heroes"]
        ),
        "pets": Counter(f"{h['name']}: {h['pet']}" for r in rows for h in r["loadout"]["heroes"]),
        "spells": Counter(json.dumps(r["loadout"]["spells"], sort_keys=True) for r in rows),
        "siege": Counter(str(r["loadout"]["siege"]) for r in rows),
        "cc_troops": Counter(json.dumps(r["loadout"]["cc_troops"], sort_keys=True) for r in rows),
        "cc_spells": Counter(json.dumps(r["loadout"]["cc_spells"], sort_keys=True) for r in rows),
    }
    summary = {
        "config": {k: v for k, v in settings.items() if k != "tasks"},
        "totals": totals(rows),
        "loadouts": {
            "distinct": len(loadouts),
            "top": [[json.loads(k), n] for k, n in loadouts.most_common(5)],
            **{k: c.most_common(12) for k, c in parts.items()},
        },
        "failed": failed,
        "bases": rows,
    }
    (folder / "summary.json").write_text(json.dumps(summary, indent=1) + "\n")
    (folder / "table.txt").write_text(table(rows, summary["totals"]))
    volume.commit()
    return {"folder": str(folder), "totals": summary["totals"], "failed": len(failed), "loadouts": summary["loadouts"]}


@app.local_entrypoint()
def main(
    label: str,
    army: str = "Dragon:17,Balloon:2",
    population: int = 96,
    elite: int = 16,
    iterations: int = 24,
    beliefs: int = 4,
    groups: int = 3,
    seed: int = 1,
    only: str = "",
    limit: int = 0,
    extra: str = "",
    local_out: str = "",
):
    index = json.loads((TRAINPOOL / "index.json").read_text())
    bases = [(b["path"].removesuffix(".json"), b["group"]) for b in index["bases"]]
    if only:
        wanted = [s.strip().removesuffix(".json") for s in only.split(",") if s.strip()]
        unknown = set(wanted) - {b for b, _ in bases}
        if unknown:
            raise ValueError(f"not bases of the pool: {sorted(unknown)}")
        bases = [b for b in bases if b[0] in wanted]
    if limit:
        bases = bases[:limit]
    armies = [a.strip() for a in army.split(";") if a.strip()]
    flags = [
        "--population",
        str(population),
        "--elite",
        str(elite),
        "--iterations",
        str(iterations),
        "--beliefs",
        str(beliefs),
        "--groups",
        str(groups),
        "--seed",
        str(seed),
        *shlex.split(extra),
    ]
    tasks = [{"base": b, "group": g, "army": a, "flags": flags} for b, g in bases for a in armies]
    settings = {
        "label": label,
        "armies": armies,
        "cocplan_flags": flags,
        "commit": COMMIT,
        "engine_sha256": ENGINE_SHA256,
        "pool_suite_checksum": index["suite_checksum"],
        "pool_bases": len(index["bases"]),
        "export_sha256": hashlib.sha256(DATA.read_bytes()).hexdigest(),
        "modal": {"cpu": CPU, "memory": MEMORY},
        "tasks": tasks,
    }
    sys.stdout.write(
        f"{len(tasks)} tasks ({len(bases)} bases x {len(armies)} armies) -> /vol/cocsim/teacher-{label}\n"
    )
    t0 = time.time()
    result = drive.remote(settings)
    sys.stdout.write(json.dumps(result, indent=1) + "\n")
    sys.stdout.write(f"wall {time.time() - t0:.0f} s\n")
    if local_out:
        dest = Path(local_out).expanduser()
        dest.mkdir(parents=True, exist_ok=False)
        prefix = f"cocsim/teacher-{label}"
        for entry in volume.listdir(prefix, recursive=True):
            if entry.type != modal.volume.FileEntryType.FILE:
                continue
            target = dest / entry.path.removeprefix(prefix + "/")
            target.parent.mkdir(parents=True, exist_ok=True)
            with target.open("wb") as f:
                for chunk in volume.read_file(entry.path):
                    f.write(chunk)
        sys.stdout.write(f"copied to {dest}\n")
