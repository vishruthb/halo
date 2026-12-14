"""Checks a built cocsim library (include/cocsim.h) against the cocsim command, or against results recorded earlier
(for a machine without the command, such as the Halo image). Standard library only.

    python abi_check.py --lib libcocsim.so --data EXPORT.json --cases CASES.json [--cli cocsim] [--expect RESULTS.json]
                        [--out RESULTS.json] [--jobs 8]

CASES.json: {"cases": [{"name": ..., "layout": {layout object}, "plan": "plan JSON text", "seeds": [0, 1, 2]}, ...]}.
The library is called through ctypes exactly as the Inkling scorer calls it (competition/cocsim/scorer.py): six
arguments, an int64 result, a 1 MiB reply buffer. With --cli each (case, seed) is also played by
`cocsim --seed SEED` and the two must agree on stars, percent, ticks, town_hall_destroyed and warnings, or both fail
with the same message. With --expect the replies must equal an earlier RESULTS.json's. Exits 1 on any difference.
"""

import argparse
import concurrent.futures
import ctypes
import json
import subprocess
import sys
import tempfile
from pathlib import Path

REPLY_BYTES = 1 << 20


class Library:
    def __init__(self, path):
        self.lib = ctypes.CDLL(str(path))
        self.lib.cocsim_play.argtypes = [
            ctypes.c_char_p,
            ctypes.c_char_p,
            ctypes.c_char_p,
            ctypes.c_uint64,
            ctypes.c_char_p,
            ctypes.c_size_t,
        ]
        self.lib.cocsim_play.restype = ctypes.c_int64
        for name, args in (("cocsim_scout", 2), ("cocsim_check", 3)):
            f = getattr(self.lib, name)
            f.argtypes = [ctypes.c_char_p] * args + [ctypes.c_char_p, ctypes.c_size_t]
            f.restype = ctypes.c_int64
        self.lib.cocsim_version.restype = ctypes.c_char_p

    def version(self):
        return json.loads(self.lib.cocsim_version().decode())

    def _reply(self, call):
        out = ctypes.create_string_buffer(REPLY_BYTES)
        n = call(out)
        text = out.raw[: abs(n)].decode()
        return (n >= 0), json.loads(text)

    def play(self, data, layout_text, plan_text, seed):
        ok, reply = self._reply(
            lambda out: self.lib.cocsim_play(
                data.encode(), layout_text.encode(), plan_text.encode(), seed, out, REPLY_BYTES
            )
        )
        return reply if ok else {"error": reply["error"]}

    def scout(self, data, layout_text):
        return self._reply(lambda out: self.lib.cocsim_scout(data.encode(), layout_text.encode(), out, REPLY_BYTES))

    def check(self, data, layout_text, plan_text):
        return self._reply(
            lambda out: self.lib.cocsim_check(
                data.encode(), layout_text.encode(), plan_text.encode(), out, REPLY_BYTES
            )
        )


def play_cli(cli, data, layout_text, plan_text, seed):
    with tempfile.TemporaryDirectory(prefix="abi-check-") as scratch:
        layout, plan = Path(scratch) / "layout.json", Path(scratch) / "plan.json"
        layout.write_text(layout_text)
        plan.write_text(plan_text)
        done = subprocess.run(
            [cli, "--data", data, "--layout", str(layout), "--plan", str(plan), "--seed", str(seed)],
            capture_output=True,
            text=True,
            check=False,
        )
    if done.returncode != 0:
        message = done.stderr.strip().removeprefix("cocsim: ")
        # The command names the files where the library says "layout" or "plan".
        for path, word in ((str(layout), "layout"), (str(plan), "plan")):
            message = message.replace(path, word)
        return {"error": message}
    report = json.loads(done.stdout)
    o = report["outcome"]
    return {
        "stars": o["stars"],
        "percent": o["percent"],
        "ticks": o["ticks"],
        "town_hall_destroyed": o["town_hall_destroyed"],
        "warnings": report["warnings"],
    }


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--lib", required=True)
    parser.add_argument("--data", required=True)
    parser.add_argument("--cases", required=True)
    parser.add_argument("--cli")
    parser.add_argument("--expect")
    parser.add_argument("--out")
    parser.add_argument("--jobs", type=int, default=8)
    a = parser.parse_args()
    lib = Library(a.lib)
    cases = json.loads(Path(a.cases).read_text())["cases"]
    jobs = [(c, seed) for c in cases for seed in c["seeds"]]

    def one(job):
        case, seed = job
        layout_text = json.dumps(case["layout"])
        row = {"lib": lib.play(a.data, layout_text, case["plan"], seed)}
        if a.cli:
            row["cli"] = play_cli(a.cli, a.data, layout_text, case["plan"], seed)
        return f"{case['name']}#{seed}", row

    with concurrent.futures.ThreadPoolExecutor(a.jobs) as pool:
        rows = dict(pool.map(one, jobs))
    differences = []
    for key, row in rows.items():
        if a.cli and row["lib"] != row["cli"]:
            differences.append({"case": key, "lib": row["lib"], "cli": row["cli"]})
    expected = json.loads(Path(a.expect).read_text())["rows"] if a.expect else None
    if expected is not None:
        for key, row in rows.items():
            if key not in expected:
                differences.append({"case": key, "missing_from_expect": True})
            elif expected[key]["lib"] != row["lib"]:
                differences.append({"case": key, "lib": row["lib"], "expected": expected[key]["lib"]})
    # The other calls, once per case on seed-independent inputs: scouting is idempotent, check gives a verdict. A
    # layout the battle refuses must be refused by both alike.
    extras = {"scout_idempotent": 0, "check_valid": 0, "check_invalid": 0, "layout_refused": 0, "errors": []}
    for case in cases:
        layout_text = json.dumps(case["layout"])
        refused = [rows[f"{case['name']}#{s}"]["lib"].get("error", "") for s in case["seeds"]]
        bad_layout = all(e.startswith("layout:") for e in refused)
        ok, seen = lib.scout(a.data, layout_text)
        ok2, again = lib.scout(a.data, json.dumps(seen)) if ok else (False, None)
        ok3, verdict = lib.check(a.data, layout_text, case["plan"])
        if bad_layout:
            if ok or ok3:
                extras["errors"].append({"case": case["name"], "scout": seen, "check": verdict, "play": refused[0]})
            else:
                extras["layout_refused"] += 1
            continue
        if ok and ok2 and again == seen:
            extras["scout_idempotent"] += 1
        else:
            extras["errors"].append({"case": case["name"], "scout": seen})
        if ok3:
            extras["check_valid" if verdict["valid"] else "check_invalid"] += 1
        else:
            extras["errors"].append({"case": case["name"], "check": verdict})
    outcomes = [r["lib"] for r in rows.values()]
    summary = {
        "version": lib.version(),
        "battles": len(rows),
        "played": sum("error" not in o for o in outcomes),
        "refused": sum("error" in o for o in outcomes),
        "compared_with_cli": len(rows) if a.cli else 0,
        "compared_with_expect": len(rows) if expected is not None else 0,
        "differences": len(differences),
        "stars": sum(o.get("stars", 0) for o in outcomes),
        "percent": sum(o.get("percent", 0) for o in outcomes),
        **{k: v for k, v in extras.items() if k != "errors"},
        "call_errors": len(extras["errors"]),
    }
    result = {"summary": summary, "differences": differences[:50], "call_errors": extras["errors"][:20], "rows": rows}
    if a.out:
        Path(a.out).write_text(json.dumps(result, indent=1))
    sys.stdout.write(
        json.dumps({"summary": summary, "differences": differences[:5], "call_errors": extras["errors"][:5]}, indent=1)
        + "\n"
    )
    sys.exit(1 if differences or extras["errors"] else 0)


if __name__ == "__main__":
    main()
