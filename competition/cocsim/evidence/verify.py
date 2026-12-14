"""Check the arithmetic of the saved final evaluation using only Python's standard library."""

import csv
import hashlib
import random
from pathlib import Path
from statistics import fmean

CSV = Path(__file__).with_name("scores.csv")
SHA256 = "d148176f6a2da4618209515a5b1d037f461ebf59c50390dc06e580e5af792331"
METRICS = ("strict", "legal", "score", "stars", "percent", "three_stars")
BASES = range(14)
SEEDS = range(3)


def read_scores():
    text = CSV.read_text(encoding="utf-8")
    if hashlib.sha256(text.encode()).hexdigest() != SHA256:
        raise ValueError("scores.csv differs from the extracted evidence")
    scores = {}
    for raw in csv.DictReader(text.splitlines()):
        key = raw["model"], int(raw["row"]), int(raw["seed"])
        values = {metric: float(raw[metric]) for metric in METRICS}
        score = (100 * values["stars"] + values["percent"]) / 400
        if (
            key in scores
            or values["legal"] not in (0, 1)
            or not 0 <= values["stars"] <= 3
            or not 0 <= values["percent"] <= 100
            or not 0 <= values["three_stars"] <= 1
            or not abs(score - values["score"]) < 1e-12
            or not abs(score * values["legal"] - values["strict"]) < 1e-12
        ):
            raise ValueError(f"Invalid or duplicate observation {key}")
        scores[key] = values
    if scores.keys() != {(m, b, s) for m in ("base", "trained") for b in BASES for s in SEEDS}:
        raise ValueError("Expected both models on all 14 bases and three sampling seeds")
    return scores


def paired_interval(deltas):
    """Same paired base resampling as compare.paired_difference and evaluate.bootstrap."""
    rng = random.Random(0)
    draws = sorted(fmean(rng.choices(deltas, k=len(deltas))) for _ in range(10_000))
    return draws[250], draws[9749]


def main():
    scores = read_scores()
    print("Saved scores only (42 answers per model). Intervals resample 14 paired bases.")  # noqa: T201
    print("metric             base     trained       change    paired 95% interval")  # noqa: T201
    for metric in METRICS:
        base = [scores["base", b, s][metric] for b in BASES for s in SEEDS]
        trained = [scores["trained", b, s][metric] for b in BASES for s in SEEDS]
        deltas = [
            sum(scores["trained", b, s][metric] - scores["base", b, s][metric] for s in SEEDS) / len(SEEDS)
            for b in BASES
        ]
        low, high = paired_interval(deltas)
        print(  # noqa: T201
            f"{metric:12} {fmean(base):10.6f} {fmean(trained):11.6f} {fmean(deltas):+12.6f}  [{low:+.6f}, {high:+.6f}]"
        )
        if metric == "legal":
            print(f"Legal plans   {sum(base):.0f}/{len(base)} base, {sum(trained):.0f}/{len(trained)} trained")  # noqa: T201


if __name__ == "__main__":
    main()
