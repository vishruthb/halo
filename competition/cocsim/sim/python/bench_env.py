"""Environment throughput with random legal actions (no policy): decisions per second, overall and per thread.

python python/bench_env.py --data EXPORT.json --layouts TRAINPOOL_DIR [--loadout th18_dragons] [--envs 32]
                           [--threads 8] [--steps 200] [--wait-bias 0.6]
"""

import argparse
import json
import sys
import time

import numpy as np
from cocsim_env import LOADOUTS, VecEnv, random_actions


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--data", required=True)
    p.add_argument("--layouts", required=True)
    p.add_argument("--split", default="train")
    p.add_argument("--loadout", default="th18_dragons", choices=sorted(LOADOUTS))
    p.add_argument("--envs", type=int, default=32)
    p.add_argument("--threads", type=int, default=8)
    p.add_argument("--steps", type=int, default=200)
    p.add_argument(
        "--wait-bias", type=float, default=0.6, help="share of decisions forced to wait, so random play spreads out"
    )
    p.add_argument("--seed", type=int, default=0)
    a = p.parse_args()
    t0 = time.perf_counter()
    env = VecEnv(a.data, a.layouts, [LOADOUTS[a.loadout]], split=a.split, envs=a.envs, threads=a.threads, seed=a.seed)
    built = time.perf_counter() - t0
    rng = np.random.default_rng(a.seed)
    obs, mask = env.reset()
    episodes, stars, percent, ticks = 0, 0.0, 0.0, 0.0
    t0 = time.perf_counter()
    for _ in range(a.steps):
        obs, mask, reward, done, info = env.step(random_actions(env.spec, mask, rng, a.wait_bias))
        if done.any():
            d = done.astype(bool)
            episodes += int(d.sum())
            stars += float(info[d, 1].sum())
            percent += float(info[d, 2].sum())
            ticks += float(info[d, 3].sum())
    secs = time.perf_counter() - t0
    n = a.steps * a.envs
    sys.stdout.write(
        json.dumps(
            {
                "loadout": a.loadout,
                "envs": a.envs,
                "threads": a.threads,
                "build_seconds": round(built, 2),
                "decisions": n,
                "seconds": round(secs, 2),
                "decisions_per_second": round(n / secs, 1),
                "decisions_per_thread_second": round(n / secs / a.threads, 1),
                "episodes": episodes,
                "mean_stars": stars / max(episodes, 1),
                "mean_percent": percent / max(episodes, 1),
                "mean_episode_ticks": ticks / max(episodes, 1),
                "obs_dim": env.spec.obs_dim,
                "action_types": env.spec.type_names,
            }
        )
        + "\n"
    )


if __name__ == "__main__":
    main()
