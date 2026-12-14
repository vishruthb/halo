"""Fan `cocplan` out over Modal CPU containers, one base per container (or --chunk bases each), and gather the reports.

    uvx --python 3.12 --from modal modal run modal/plan.py --layouts goofy_th18 --split heldout --army Dragon:17 \
        --loadout search --out RESULTS_DIR [--donors goofy_th18] [--chunk 1] [--only SLUG,SLUG]
        [--extra "--population 48 --iterations 10 --beliefs 4"]

--layouts and --donors name folders under the layouts folder (COCSIM_LAYOUTS, default layouts/ beside the crate:
competition/cocsim/layouts in the team repo; donors default to --layouts; the real set's bases need --donors
goofy_th18). --loadout is "search" (search the whole loadout), a path to a
fixed loadout JSON (a Loadout, or a plan with an "army"; shipped to the containers; its troops, when it lists any,
replace --army), or empty for a troops-only search. --extra passes any other cocplan flags. Each container runs `cocplan --only CHUNK --out DIR` with --threads
equal to its CPUs. A one-base chunk gives exactly what `cocplan --only SLUG` gives locally; cocplan draws each base's
guesses from one stream, so a chunk of several bases reproduces a local run over that chunk.

RESULTS_DIR gets every base's report (SLUG.json: the chosen plan, its outcome on the full base, every warning of
that battle, the search's history and leanings), summary.json (the bases' rows in index order, cocplan's config and
the Modal settings) and table.txt (cocplan's printed rows and the mean).

The table export (COCSIM_DATA, default data/coc-18.600.7-th18.json beside the crate) holds the client's data tables,
which are not redistributed. It is mounted into the containers at run time; it is never baked into a public image or
put in a public repository. The binary is built from this checkout.
"""

import json
import os
import shlex
import subprocess
import sys
import tempfile
from pathlib import Path

import modal

REPO = Path(__file__).resolve().parents[1]
LAYOUTS = Path(os.environ.get("COCSIM_LAYOUTS", REPO.parent / "layouts"))
DATA = Path(os.environ.get("COCSIM_DATA", REPO.parent / "data/coc-18.600.7-th18.json"))
CPU = 8

image = (
    modal.Image.from_registry("rust:1.88-slim-bookworm", add_python="3.12")
    .add_local_dir(REPO, "/cocsim", copy=True, ignore=["target", "**/target", ".git", "**/__pycache__"])
    .run_commands("cd /cocsim && cargo build --release --bin cocplan")
    .add_local_dir(LAYOUTS, "/layouts")
    .add_local_file(DATA, "/data/th18.json")
)

app = modal.App("cocsim-plan", image=image)


@app.function(cpu=CPU, memory=8192, timeout=6 * 3600)
def plan_chunk(slugs: list[str], args: list[str], loadout: str, loadout_text: str) -> dict:
    """cocplan over `slugs`; `loadout` is "", "search" or "fixed" (then `loadout_text` is the file's content)."""
    work = Path(tempfile.mkdtemp())
    flags = []
    if loadout == "search":
        flags = ["--loadout", "search"]
    elif loadout == "fixed":
        (work / "loadout.json").write_text(loadout_text)
        flags = ["--loadout", str(work / "loadout.json")]
    reports = work / "reports"
    command = [
        "/cocsim/target/release/cocplan",
        "--data",
        "/data/th18.json",
        "--threads",
        str(CPU),
        *args,
        *flags,
        "--only",
        ",".join(slugs),
        "--out",
        str(reports),
    ]
    done = subprocess.run(command, capture_output=True, text=True)
    if done.returncode != 0:
        raise RuntimeError(f"cocplan on {slugs}: {done.stderr[-4000:]}")
    return {
        "stdout": done.stdout,
        "reports": {s: json.loads((reports / f"{s}.json").read_text()) for s in slugs},
        "summary": json.loads((reports / "summary.json").read_text()),
    }


def mean_line(rows: list[dict]) -> str:
    """Mean stars and percent per column over the gathered rows, with the mean expected score."""
    names = ["blind"] + list(rows[0]["results"].keys()) + ["chosen"]
    cells = []
    for name in names:
        pairs = [
            r["blind"] if name == "blind" else r["outcome"] if name == "chosen" else r["results"][name] for r in rows
        ]
        cells.append(f"{name} {sum(p[0] for p in pairs) / len(rows):.2f}* {sum(p[1] for p in pairs) / len(rows):.1f}%")
    expected = sum(r["expected"] for r in rows) / len(rows)
    return f"mean of {len(rows)}: " + ", ".join(cells) + f"; expected {expected:.1f} pts"


@app.local_entrypoint()
def main(
    layouts: str,
    army: str,
    out: str,
    split: str = "heldout",
    loadout: str = "",
    donors: str = "",
    chunk: int = 1,
    only: str = "",
    extra: str = "",
):
    index = json.loads((LAYOUTS / layouts / "index.json").read_text())
    slugs = [b["slug"] for b in index if split == "all" or b["split"] == split]
    if only:
        wanted = {s.strip() for s in only.split(",")}
        slugs = [s for s in slugs if s in wanted]
    if not slugs:
        raise ValueError(f"no bases in {layouts} with split {split!r}" + (f" among {only}" if only else ""))
    mode, text = (
        ("", "")
        if not loadout
        else ("search", "")
        if loadout == "search"
        else ("fixed", Path(loadout).expanduser().read_text())
    )
    args = ["--layouts", f"/layouts/{layouts}", "--split", split, "--army", army]
    if donors:
        args += ["--donors", f"/layouts/{donors}"]
    args += shlex.split(extra)
    chunks = [slugs[i : i + max(chunk, 1)] for i in range(0, len(slugs), max(chunk, 1))]
    parts = list(plan_chunk.starmap([(c, args, mode, text) for c in chunks]))
    folder = Path(out).expanduser()
    folder.mkdir(parents=True, exist_ok=True)
    rows, lines = [], []
    for part in parts:
        for slug, report in part["reports"].items():
            (folder / f"{slug}.json").write_text(json.dumps(report, indent=1) + "\n")
        rows += part["summary"]["bases"]
        lines += [line for line in part["stdout"].splitlines()[1:] if line.strip() and not line.startswith("mean of")]
    header = parts[0]["stdout"].splitlines()[0]
    summary = dict(
        parts[0]["summary"],
        bases=rows,
        modal={"chunks": len(chunks), "cpu": CPU, "layouts": layouts, "donors": donors or layouts, "extra": extra},
    )
    (folder / "summary.json").write_text(json.dumps(summary, indent=1) + "\n")
    table = "\n".join([header, *lines, mean_line(rows)])
    (folder / "table.txt").write_text(table + "\n")
    sys.stdout.write(table + "\n")
    sys.stdout.write(f"{len(rows)} bases from {len(chunks)} containers -> {folder}\n")
