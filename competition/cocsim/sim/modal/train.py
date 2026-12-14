"""PPO on Modal: actor containers run the environments and CPU inference; one learner trains (CPU or one GPU).

    uvx --python 3.12 --from modal modal run modal/train.py --minutes 10 --actors 4 --actor-cpu 8 --envs 64 --gpu L4
    uvx --python 3.12 --from modal modal run modal/train.py --actors 0 --minutes 2   # everything in the learner

Each iteration the learner sends its weights and observation statistics to every actor; each actor plays `steps`
decisions in each of its `envs` environments (python/ppo.py collect, GAE included) and returns the batch as zlib
compressed float16 observations and bit-packed masks; the learner runs the PPO update on the union. Actors keep their
environments between iterations, so episodes run across batches. Every actor is its own parameterised instance
(`index`), so each one keeps its container, its environments and its seed.

With --overlap (the default) the learner hands the actors their next collection, with the weights it has, as soon as
a batch is in, and runs the update while they play: neither side waits for the other, and each batch comes from the
policy one update behind the one it trains (PPO's ratio is taken against the policy that played, so this stays
correct; approx_kl and clip_frac show how far behind). --no-overlap waits for the update before collecting.

Logs (one JSON row per iteration) are printed and written with the checkpoint to the `cocsim-rl` volume under
/runs/<run>/. The table export holds the client's data tables, which are not redistributed: it is mounted into
containers of this Modal workspace at run time and never baked into the image or put in a public repository.
"""

import io
import json
import os
import shlex
import sys
import time
import zlib
from dataclasses import asdict
from pathlib import Path

import modal

ROOT = Path(__file__).resolve().parents[1]
# The env loads bases only from a training-pool folder (coceval trainpool --suite evalsets/th18-v2.json --layouts ROOT
# --out DIR), never from the layouts root, which also holds the eval bases. The defaults lie beside the crate
# (competition/cocsim/sim in the team repo): pools/th18-v2, data/ and layouts/.
TRAINPOOL = Path(os.environ.get("COCSIM_TRAINPOOL", ROOT.parent / "pools/th18-v2"))
DATA = Path(os.environ.get("COCSIM_DATA", ROOT.parent / "data/coc-18.600.7-th18.json"))
LAYOUTS = Path(os.environ.get("COCSIM_LAYOUTS", ROOT.parent / "layouts"))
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
                str(ROOT / "Cargo.toml"),
                "--bin",
                "coceval",
                "--",
                "trainpool",
                "--suite",
                str(ROOT / "evalsets/th18-v2.json"),
                "--layouts",
                str(LAYOUTS),
                "--out",
                str(TRAINPOOL),
            ]
        )
    )


def crate_image(torch_index: str | None) -> modal.Image:
    """The crate's shared library on rust:1.88 with python 3.12, numpy and torch (CPU wheels when torch_index is set)."""
    return (
        modal.Image.from_registry("rust:1.88-slim-bookworm", add_python="3.12")
        .pip_install("numpy", "torch", index_url=torch_index)
        .add_local_dir(
            ROOT, "/cocsim", copy=True, ignore=["target", "**/target", ".git", "python", "modal", "**/__pycache__"]
        )
        .run_commands("cd /cocsim && cargo build --release --lib")
        .env({"COCSIM_LIB": "/cocsim/target/release/libcocsim.so", "PYTHONPATH": "/cocsim/python"})
        .add_local_dir(ROOT / "python", "/cocsim/python", ignore=["**/__pycache__"])
        .add_local_file(DATA, "/data/th18.json")
        .add_local_dir(TRAINPOOL, "/trainpool")
    )


# Actors use CPU torch (a small image that starts fast); the learner's image has the CUDA build for --gpu.
actor_image = crate_image("https://download.pytorch.org/whl/cpu")
learner_image = crate_image(None)

# The learner's image holds the same packages and python/ (on PYTHONPATH); the local client needs only modal.
with actor_image.imports():
    import numpy as np
    import torch
    from cocsim_env import LOADOUTS, VecEnv
    from ppo import (
        Carry,
        ObsNorm,
        Policy,
        PPOConfig,
        collect,
        load_state,
        ppo_update,
        save_checkpoint,
        state_bytes,
        summarize,
    )

app = modal.App("cocsim-train")
volume = modal.Volume.from_name("cocsim-rl", create_if_missing=True)


def make_env(conf: dict, envs: int, threads: int, seed: int):
    loadouts = [LOADOUTS[n] if isinstance(n, str) else n for n in conf["loadouts"]]
    return VecEnv(
        "/data/th18.json",
        "/trainpool",
        loadouts,
        split=conf["split"],
        envs=envs,
        threads=threads,
        seed=seed,
        **conf["env"],
    )


def pack(batch: dict, envs: int) -> dict:
    """Compress a batch for the trip to the learner. Observations become float16 and, per environment, the XOR of
    each step with the one before (most features do not change between decisions), which zlib packs tightly."""
    obs = batch["obs"].astype(np.float16).view(np.uint16).reshape(-1, envs, batch["obs"].shape[1])
    delta = obs.copy()
    delta[1:] ^= obs[:-1]
    arrays = {"obs": delta, "mask": np.packbits(batch["mask"], axis=1), "actions": batch["actions"].astype(np.int16)}
    for k in ("logp", "values", "adv", "ret"):
        arrays[k] = batch[k]
    buf = io.BytesIO()
    np.savez(buf, **arrays)
    meta = {k: v for k, v in batch.items() if k not in arrays}
    return {"npz": zlib.compress(buf.getvalue(), 1), "mask_dim": batch["mask"].shape[1], "meta": meta}


def unpack(packed: dict) -> dict:
    z = np.load(io.BytesIO(zlib.decompress(packed["npz"])))
    out = {k: z[k] for k in z.files}
    obs = np.bitwise_xor.accumulate(out["obs"], axis=0)
    out["obs"] = obs.view(np.float16).reshape(-1, obs.shape[2]).astype(np.float32)
    out["mask"] = np.unpackbits(out["mask"], axis=1, count=packed["mask_dim"])
    out["actions"] = out["actions"].astype(np.int64)
    out.update(packed["meta"])
    return out


@app.cls(image=actor_image, cpu=8, memory=8192, timeout=6 * 3600, scaledown_window=120)
class Actor:
    config: str = modal.parameter()
    index: int = modal.parameter(default=0)

    @modal.enter()
    def setup(self):
        conf = json.loads(self.config)
        self.threads = conf["threads"]
        torch.set_num_threads(self.threads)
        self.env = make_env(conf, conf["envs"], self.threads, conf["seed"] * 1000 + self.index)
        obs, mask = self.env.reset()
        self.carry = Carry(obs.copy(), mask.copy())
        self.policy, self.norm, self.arch = None, None, None

    @modal.method()
    def collect(self, blob: bytes, cfg: dict, steps: int) -> dict:
        entered = time.time()
        pc = PPOConfig(**cfg)
        if self.arch != (pc.width, pc.trunk):
            self.policy, self.norm, self.arch = Policy(self.env.spec, pc), ObsNorm(self.env.spec), (pc.width, pc.trunk)
        load_state(self.policy, self.norm, blob)
        t0 = time.perf_counter()
        batch = collect(self.env, self.policy, self.norm, self.carry, steps, pc)
        t1 = time.perf_counter()
        batch.update(collect_seconds=t1 - t0, threads=self.threads, cpu_count=os.cpu_count(), entered=entered)
        out = pack(batch, self.env.envs)
        out["meta"].update(work_seconds=time.time() - entered, pack_seconds=time.perf_counter() - t1)
        return out


@app.function(image=learner_image, cpu=8, memory=32768, timeout=12 * 3600, volumes={"/ckpt": volume})
def learner(conf: dict) -> list:
    torch.manual_seed(conf["seed"])
    device = "cuda" if torch.cuda.is_available() else "cpu"
    cfg = PPOConfig(**conf["ppo"])
    k, steps = conf["actors"], conf["steps"]
    local = make_env(conf, conf["envs"] if k == 0 else 1, conf["threads"] if k == 0 else 1, conf["seed"])
    spec = local.spec
    for w in spec.warnings:
        sys.stdout.write(f"warning: {w}\n")
    sys.stdout.write(
        json.dumps({"device": device, "obs_dim": spec.obs_dim, "heads": spec.heads, "types": spec.type_names}) + "\n"
    )
    sys.stdout.flush()
    policy = Policy(spec, cfg).to(device)
    opt = torch.optim.Adam(policy.parameters(), lr=cfg.lr, eps=1e-5)
    norm = ObsNorm(spec)
    carry = None
    if k == 0:
        obs, mask = local.reset()
        carry = Carry(obs.copy(), mask.copy())
    actor_conf = json.dumps({key: conf[key] for key in ("loadouts", "split", "envs", "threads", "seed", "env")})
    actor_cls = Actor.with_options(cpu=conf["actor_cpu"], memory=max(4096, 1024 * conf["actor_cpu"]))
    actors = [actor_cls(config=actor_conf, index=i) for i in range(k)]
    overlap = conf.get("overlap", True)
    pending = None  # the collection calls in flight, with the time they were sent
    run = Path("/ckpt/runs") / conf["run"]
    run.mkdir(parents=True, exist_ok=True)
    rows, window, decisions, started = [], [], 0, time.time()
    for it in range(1, 10**9):
        t0 = time.perf_counter()
        if k == 0:
            batches = [collect(local, policy, norm, carry, steps, cfg, device)]
            batches[0].update(
                collect_seconds=time.perf_counter() - t0, threads=conf["threads"], cpu_count=os.cpu_count()
            )
        else:
            if pending is None:
                blob = state_bytes(policy, norm)
                pending = (time.time(), [a.collect.spawn(blob, asdict(cfg), steps) for a in actors])
            sent, calls = pending
            pending = None
            batches, got = [], []
            for c in calls:
                packed = c.get()
                got.append(time.time())
                batches.append(unpack(packed))
            if overlap and time.time() - started < conf["minutes"] * 60:
                blob = state_bytes(policy, norm)
                pending = (time.time(), [a.collect.spawn(blob, asdict(cfg), steps) for a in actors])
        t1 = time.perf_counter()
        batch = {
            key: np.concatenate([b[key] for b in batches])
            for key in ("obs", "mask", "actions", "logp", "values", "adv", "ret")
        }
        batch["episodes"] = [e for b in batches for e in b["episodes"]]
        stats = ppo_update(policy, opt, batch, norm, cfg, device)
        t2 = time.perf_counter()
        norm.update(batch["obs"])
        n = sum(b["decisions"] for b in batches)
        decisions += n
        window = (window + batch["episodes"])[-400:]
        sim_core_seconds = sum(b["sim_seconds"] * b["threads"] for b in batches)
        row = {
            "iteration": it,
            "decisions": decisions,
            "minutes": (time.time() - started) / 60,
            "collect_seconds": t1 - t0,
            "update_seconds": t2 - t1,
            "actors": max(k, 1),
            "overlap": overlap and k > 0,
            "decisions_per_second": n / (t2 - t0),
            "actor_decisions_per_second": n / max(max(b["collect_seconds"] for b in batches), 1e-9),
            "env_decisions_per_core_second": n / max(sim_core_seconds, 1e-9),
            "env_ticks_per_core_second": sum(b["ticks"] for b in batches) / max(sim_core_seconds, 1e-9),
            **(
                {}
                if k == 0
                else {
                    "actor_work_seconds": [round(b["work_seconds"], 2) for b in batches],
                    "call_seconds": [round(g - sent, 2) for g in got],
                    "call_start_seconds": [round(b["entered"] - sent, 2) for b in batches],
                }
            ),
            **{f"batch_{key}": v for key, v in summarize(batch["episodes"]).items()},
            **{f"recent_{key}": v for key, v in summarize(window).items()},
            **stats,
        }
        rows.append(row)
        sys.stdout.write(
            json.dumps({key: round(v, 4) if isinstance(v, float) else v for key, v in row.items()}) + "\n"
        )
        sys.stdout.flush()
        with open(run / "log.jsonl", "a") as f:
            f.write(json.dumps(row) + "\n")
        done = time.time() - started > conf["minutes"] * 60
        if done or it % 10 == 0:
            save_checkpoint(
                run / "checkpoint.pt",
                policy,
                opt,
                norm,
                cfg,
                spec,
                {"decisions": decisions, "iteration": it, "conf": conf},
            )
            volume.commit()
        if done:
            break
    if pending is not None:
        for c in pending[1]:
            c.get()  # let the last collection finish so no actor call is left running
    local.close()
    return rows


@app.local_entrypoint()
def main(
    minutes: float = 5.0,
    actors: int = 4,
    actor_cpu: int = 8,
    envs: int = 64,
    threads: int = 0,
    steps: int = 32,
    loadout: str = "th18_dragons",
    split: str = "train",
    gpu: str = "",
    learner_cpu: int = 8,
    run: str = "",
    seed: int = 1,
    decision_ticks: int = 30,
    lr: float = 1e-3,
    entropy: float = 0.01,
    epochs: int = 4,
    minibatches: int = 4,
    gamma: float = 1.0,
    overlap: bool = True,
):
    """--loadout is a name in python/cocsim_env.LOADOUTS or a local JSON file holding one loadout or a list."""
    loadouts = json.loads(Path(loadout).read_text()) if Path(loadout).is_file() else [loadout]
    loadouts = loadouts if isinstance(loadouts, list) else [loadouts]
    conf = {
        "minutes": minutes,
        "actors": actors,
        "actor_cpu": actor_cpu,
        "envs": envs,
        "threads": threads or (actor_cpu if actors else learner_cpu),
        "steps": steps,
        "loadouts": loadouts,
        "split": split,
        "seed": seed,
        "run": run or time.strftime("%Y%m%d-%H%M%S"),
        "overlap": overlap,
        "env": {"decision_ticks": decision_ticks, "gamma": gamma},
        "ppo": {"lr": lr, "entropy": entropy, "epochs": epochs, "minibatches": minibatches, "gamma": gamma},
    }
    fn = learner.with_options(gpu=gpu or None, cpu=learner_cpu)
    rows = fn.remote(conf)
    first, last = rows[0], rows[-1]
    keys = (
        "recent_mean_stars",
        "recent_mean_percent",
        "recent_mean_return",
        "env_decisions_per_core_second",
        "env_ticks_per_core_second",
        "decisions_per_second",
    )
    sys.stdout.write(
        json.dumps(
            {
                "run": conf["run"],
                "iterations": len(rows),
                "decisions": last["decisions"],
                "first": {key: first.get(key) for key in keys},
                "last": {key: last.get(key) for key in keys},
            }
        )
        + "\n"
    )
