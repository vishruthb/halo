"""PPO for the cocsim attack environment.

The policy reads the observation blocks of src/env.rs: the building list goes through a per-building MLP with a
building-type embedding and one self-attention layer, attacking and defending units through deep sets (MLP, then
masked mean and max pooling), the raster through a patch embedding of 5x5-cell patches and the scalars through an
MLP. A trunk joins them.
The action has five masked categorical heads: the type first, then the deploy slot, target building, spell offset
and count bucket, each conditioned on the chosen type (its embedding is added to the trunk). The target head is a
pointer: a query from the trunk scored against each building's embedding. A head counts toward the log-probability
and the entropy only when the chosen type uses it (deploys use the slot, troops the count, spells the target and
offset), so heads that do nothing are not trained on noise.

Observations are normalised per feature with running statistics over present entities (presence flags and type ids
pass through). The statistics are frozen while a batch is collected and trained on, and updated after the update,
so the policy that collected a batch and the one trained on it see the same inputs. Advantages use GAE; the loss is
the clipped surrogate plus a value loss and an entropy bonus.

Local run (the crate's shared library must be built: cargo build --release --lib):
    uv run --with torch --with numpy python python/ppo.py --data EXPORT.json --layouts TRAINPOOL_DIR \\
        --minutes 5 --envs 32 --threads 8 --run-dir /tmp/cocsim-run
modal/train.py runs the same pieces with actors on Modal CPU containers.
"""

from __future__ import annotations

import argparse
import io
import json
import math
import os
import sys
import time
from dataclasses import asdict, dataclass, field
from pathlib import Path

import numpy as np
import torch
import torch.nn as nn
import torch.nn.functional as F
from cocsim_env import LOADOUTS, Spec, VecEnv

# Category ids (env::CATEGORIES): which heads each action type uses.
SLOT_CATEGORIES = (1, 2, 3, 5)  # troop, hero, siege, clan castle
COUNT_CATEGORIES = (1,)
TARGET_CATEGORIES = (6,)  # spells: target building and offset
BATTLE_TICKS = 10800  # rules::BATTLE_TICKS (3 minutes at 60 ticks per second)


@dataclass
class PPOConfig:
    gamma: float = 1.0  # env::EnvConfig default: episodes are finite and a discount would reward ending battles sooner
    lam: float = 0.95
    clip: float = 0.2
    lr: float = 1e-3  # 3e-4 barely moved the policy in 6-9 minute Modal smokes (approx_kl ~0.004); 1e-3 learned
    epochs: int = 4
    minibatches: int = 4
    entropy: float = 0.01
    value_coef: float = 0.5
    max_grad_norm: float = 0.5
    target_kl: float = 0.05
    width: int = 64
    trunk: int = 256


class RunningStats:
    """Per-feature mean and variance, merged batch by batch (Chan et al.)."""

    def __init__(self, n: int):
        self.mean = np.zeros(n, np.float64)
        self.var = np.ones(n, np.float64)
        self.count = 1e-4

    def update(self, x: np.ndarray):
        if len(x) == 0:
            return
        m, v, c = x.mean(0), x.var(0), len(x)
        delta, total = m - self.mean, self.count + c
        self.mean = self.mean + delta * c / total
        self.var = (self.var * self.count + v * c + delta**2 * self.count * c / total) / total
        self.count = total

    def state(self):
        return {"mean": self.mean.tolist(), "var": self.var.tolist(), "count": self.count}

    def load(self, s):
        self.mean, self.var, self.count = np.array(s["mean"]), np.array(s["var"]), s["count"]


class ObsNorm:
    """Running per-feature normalisation of the entity blocks (over present entities) and the scalars."""

    BLOCKS = ("buildings", "units", "defenders")

    def __init__(self, spec: Spec):
        self.spec = spec
        self.stats = {b: RunningStats(getattr(spec, b)[2]) for b in self.BLOCKS}
        self.stats["scalars"] = RunningStats(spec.scalars[1])
        self.raw = {b: [0] for b in self.BLOCKS}  # presence flags
        for b, col in spec.id_columns.items():
            if col is not None:
                self.raw[b].append(col)

    def update(self, obs: np.ndarray, rows: int = 4096):
        obs = obs[:: max(1, len(obs) // rows)]  # an even subsample is plenty for the statistics
        parts = self.spec.split_obs(obs)
        for b in self.BLOCKS:
            x = parts[b].reshape(-1, parts[b].shape[-1])
            self.stats[b].update(x[x[:, 0] > 0].astype(np.float64))
        self.stats["scalars"].update(parts["scalars"].astype(np.float64))

    def tensors(self, device):
        out = {}
        for b, s in self.stats.items():
            mean = torch.tensor(s.mean, dtype=torch.float32, device=device)
            std = torch.tensor(np.sqrt(s.var + 1e-8), dtype=torch.float32, device=device)
            for c in self.raw.get(b, []):
                mean[c], std[c] = 0.0, 1.0
            out[b] = (mean, std)
        return out

    def state(self):
        return {b: s.state() for b, s in self.stats.items()}

    def load(self, st):
        for b, s in st.items():
            self.stats[b].load(s)


def mlp(*sizes):
    layers = []
    for a, b in zip(sizes[:-1], sizes[1:], strict=True):
        layers += [nn.Linear(a, b), nn.ReLU()]
    return nn.Sequential(*layers[:-1])


def masked_logits(logits: torch.Tensor, mask: torch.Tensor) -> torch.Tensor:
    return logits.masked_fill(mask == 0, -1e9)


class Policy(nn.Module):
    def __init__(self, spec: Spec, cfg: PPOConfig):
        super().__init__()
        self.spec = spec
        d, t = cfg.width, cfg.trunk
        fb, fu, fd = spec.buildings[2], spec.units[2], spec.defenders[2]
        self.b_id, self.u_id = spec.id_columns["buildings"], spec.id_columns["units"]
        self.b_embed = nn.Embedding(len(spec.vocab["buildings"]) + 1, 16)
        self.u_embed = nn.Embedding(len(spec.vocab["units"]) + 1, 16)
        self.b_in = mlp(fb - 1 + 16, d, d)
        self.b_attn = nn.MultiheadAttention(d, 4, batch_first=True)
        self.b_ff = mlp(d, 2 * d, d)
        self.b_norm1, self.b_norm2 = nn.LayerNorm(d), nn.LayerNorm(d)
        self.u_in = mlp(fu - 1 + 16, d, d)
        self.d_in = mlp(fd, d, d)
        c, h, w = spec.raster[1:]
        # The raster in 5x5-cell patches, each embedded by one shared linear layer (a stride-5 convolution done as
        # a matmul, which is much faster on CPU than torch's small convolutions), then one linear layer over them.
        self.patch = 5 if h % 5 == 0 and w % 5 == 0 else 1
        self.r_patch = nn.Linear(c * self.patch * self.patch, 32)
        self.r_in = nn.Linear(32 * (h // self.patch) * (w // self.patch), 128)
        self.s_in = mlp(spec.scalars[1], 128, 128)
        self.trunk = mlp(6 * d + 128 + 128, t, t)
        a, slots, _, offsets, counts = spec.heads
        self.type_head = nn.Linear(t, a)
        self.type_embed = nn.Embedding(a, t)
        self.slot_head = nn.Linear(t, slots)
        self.offset_head = nn.Linear(t, offsets)
        self.count_head = nn.Linear(t, counts)
        self.query = nn.Linear(t, d)
        self.value_head = nn.Linear(t, 1)
        cats = torch.tensor(spec.categories)
        self.register_buffer("uses_slot", torch.isin(cats, torch.tensor(SLOT_CATEGORIES)).float(), persistent=False)
        self.register_buffer("uses_count", torch.isin(cats, torch.tensor(COUNT_CATEGORIES)).float(), persistent=False)
        self.register_buffer(
            "uses_target", torch.isin(cats, torch.tensor(TARGET_CATEGORIES)).float(), persistent=False
        )
        for m in (self.type_head, self.slot_head, self.offset_head, self.count_head):
            nn.init.orthogonal_(m.weight, 0.01)
            nn.init.zeros_(m.bias)
        nn.init.orthogonal_(self.value_head.weight, 1.0)

    def _entities(self, x, norm, ids_col, embed, proj):
        mean, std = norm
        present = x[..., 0] > 0
        ids = x[..., ids_col].long().clamp(0, embed.num_embeddings - 1)
        z = ((x - mean) / std).clamp(-5, 5) * present.unsqueeze(-1)
        keep = [i for i in range(x.shape[-1]) if i != ids_col]
        z = torch.cat([z[..., keep], embed(ids) * present.unsqueeze(-1)], -1)
        return proj(z), present

    @staticmethod
    def _pool(e, present):
        m = present.unsqueeze(-1).float()
        mean = (e * m).sum(1) / m.sum(1).clamp(min=1)
        mx = e.masked_fill(~present.unsqueeze(-1), -1e4).max(1).values
        mx = torch.where(present.any(1, keepdim=True), mx, torch.zeros_like(mx))
        return torch.cat([mean, mx], -1)

    def encode(self, obs: torch.Tensor, norm: dict):
        """Trunk features, building embeddings and their presence, for a [batch, obs_dim] tensor."""
        s, n = self.spec, obs.shape[0]

        def block(b):
            off, slots, feats = b
            return obs[:, off : off + slots * feats].reshape(n, slots, feats)

        bx = block(s.buildings)
        # Only as many building slots as any row uses (TH18 bases have 94 of 160).
        used = int((bx[..., 0] > 0).any(0).nonzero().max().item()) + 1 if (bx[..., 0] > 0).any() else 1
        be, bp = self._entities(bx[:, :used], norm["buildings"], self.b_id, self.b_embed, self.b_in)
        pad = ~bp
        pad[pad.all(1), 0] = False  # a row with no building would make attention NaN
        a, _ = self.b_attn(be, be, be, key_padding_mask=pad, need_weights=False)
        be = self.b_norm1(be + a)
        be = self.b_norm2(be + self.b_ff(be))
        ue, up = self._entities(block(s.units), norm["units"], self.u_id, self.u_embed, self.u_in)
        dx = block(s.defenders)
        dm, dsd = norm["defenders"]
        dp = dx[..., 0] > 0
        de = self.d_in(((dx - dm) / dsd).clamp(-5, 5) * dp.unsqueeze(-1))
        off, c, h, w = s.raster
        k = self.patch
        r = (
            obs[:, off : off + c * h * w]
            .reshape(n, c, h // k, k, w // k, k)
            .permute(0, 2, 4, 1, 3, 5)
            .reshape(n, (h // k) * (w // k), c * k * k)
        )
        r = F.relu(self.r_in(F.relu(self.r_patch(r)).reshape(n, -1)))
        so, sl = s.scalars
        sm, ssd = norm["scalars"]
        sc = self.s_in(((obs[:, so : so + sl] - sm) / ssd).clamp(-5, 5))
        z = torch.cat([self._pool(be, bp), self._pool(ue, up), self._pool(de, dp), r, F.relu(sc)], -1)
        return F.relu(self.trunk(z)), be, bp

    def heads(self, h, be, kind, masks):
        """Logits of the four conditional heads given the chosen type."""
        h2 = F.relu(h + self.type_embed(kind))
        targets = torch.einsum("bnd,bd->bn", be, self.query(h2)) / math.sqrt(be.shape[-1])
        full = masks[2].shape[1]
        if targets.shape[1] < full:
            targets = F.pad(targets, (0, full - targets.shape[1]), value=-1e9)
        return [
            masked_logits(self.slot_head(h2), masks[1]),
            masked_logits(targets, masks[2]),
            masked_logits(self.offset_head(h2), masks[3]),
            masked_logits(self.count_head(h2), masks[4]),
        ]

    def evaluate(self, obs, masks, norm, actions=None, greedy=False):
        """Sample (or score `actions`): returns actions, log-probabilities, entropies and values."""
        h, be, _ = self.encode(obs, norm)
        value = self.value_head(h).squeeze(-1)
        tdist = torch.distributions.Categorical(logits=masked_logits(self.type_head(h), masks[0]))
        if actions is not None:
            kind = actions[:, 0]
        elif greedy:
            kind = tdist.probs.argmax(-1)
        else:
            kind = tdist.sample()
        dists = [torch.distributions.Categorical(logits=lg) for lg in self.heads(h, be, kind, masks)]
        if actions is None:
            rest = [d.probs.argmax(-1) if greedy else d.sample() for d in dists]
            actions = torch.stack([kind] + rest, -1)
        use = [self.uses_slot[kind], self.uses_target[kind], self.uses_target[kind], self.uses_count[kind]]
        logp = tdist.log_prob(kind) + sum(
            u * d.log_prob(actions[:, k + 1]) for k, (u, d) in enumerate(zip(use, dists, strict=True))
        )
        ent = tdist.entropy() + sum(u * d.entropy() for u, d in zip(use, dists, strict=True))
        return actions, logp, ent, value


def split_masks(spec: Spec, mask: torch.Tensor):
    out, off = [], 0
    for size in spec.heads:
        out.append(mask[:, off : off + size])
        off += size
    return out


@dataclass
class Carry:
    """What a collector keeps between batches: the current observations and masks."""

    obs: np.ndarray
    mask: np.ndarray
    episodes: list = field(default_factory=list)


def collect(env: VecEnv, policy: Policy, norm: ObsNorm, carry: Carry, steps: int, cfg: PPOConfig, device="cpu"):
    """`steps` decisions of every environment with the current policy; returns the batch with GAE advantages."""
    n, spec = env.envs, env.spec
    obs = np.zeros((steps, n, spec.obs_dim), np.float32)
    masks = np.zeros((steps, n, spec.mask_dim), np.uint8)
    actions = np.zeros((steps, n, spec.action_len), np.int64)
    logps, values, rewards, dones = (np.zeros((steps, n), np.float32) for _ in range(4))
    nt = norm.tensors(device)
    clock = spec.scalars[0]  # scalar 0 is tick / BATTLE_TICKS
    sim_seconds, ticks, episodes = 0.0, 0.0, []
    with torch.no_grad():
        for t in range(steps):
            obs[t], masks[t] = carry.obs, carry.mask
            o = torch.from_numpy(carry.obs).to(device)
            m = split_masks(spec, torch.from_numpy(carry.mask).to(device))
            a, lp, _, v = policy.evaluate(o, m, nt)
            actions[t], logps[t], values[t] = a.cpu().numpy(), lp.cpu().numpy(), v.cpu().numpy()
            t0 = time.perf_counter()
            o2, m2, r, d, info = env.step(actions[t].astype(np.int32))
            sim_seconds += time.perf_counter() - t0
            end = np.where(d > 0, info[:, spec.info_names.index("ticks")], o2[:, clock] * BATTLE_TICKS)
            ticks += float((end - carry.obs[:, clock] * BATTLE_TICKS).sum())
            rewards[t], dones[t] = r, d
            for k in np.nonzero(d)[0]:
                episodes.append({name: float(info[k, j]) for j, name in enumerate(spec.info_names)})
            carry.obs, carry.mask = o2.copy(), m2.copy()
        last = policy.evaluate(
            torch.from_numpy(carry.obs).to(device), split_masks(spec, torch.from_numpy(carry.mask).to(device)), nt
        )[3]
    adv = np.zeros_like(rewards)
    gae, nxt = np.zeros(n, np.float32), last.cpu().numpy()
    for t in reversed(range(steps)):
        live = 1.0 - dones[t]
        delta = rewards[t] + cfg.gamma * nxt * live - values[t]
        gae = delta + cfg.gamma * cfg.lam * live * gae
        adv[t], nxt = gae, values[t]

    def flat(x):
        return x.reshape(steps * n, *x.shape[2:])

    return {
        "obs": flat(obs),
        "mask": flat(masks),
        "actions": flat(actions),
        "logp": flat(logps),
        "values": flat(values),
        "adv": flat(adv),
        "ret": flat(adv + values),
        "episodes": episodes,
        "sim_seconds": sim_seconds,
        "decisions": steps * n,
        "ticks": ticks,
    }


def ppo_update(policy: Policy, opt, batch: dict, norm: ObsNorm, cfg: PPOConfig, device="cpu"):
    spec = policy.spec
    nt = norm.tensors(device)
    obs = torch.from_numpy(np.asarray(batch["obs"], np.float32)).to(device)
    mask = torch.from_numpy(batch["mask"]).to(device)
    act = torch.from_numpy(batch["actions"]).to(device)
    old_logp = torch.from_numpy(batch["logp"]).to(device)
    old_v = torch.from_numpy(batch["values"]).to(device)
    adv = torch.from_numpy(batch["adv"]).to(device)
    ret = torch.from_numpy(batch["ret"]).to(device)
    n = obs.shape[0]
    size = max(n // cfg.minibatches, 1)
    stats = {"policy_loss": 0.0, "value_loss": 0.0, "entropy": 0.0, "approx_kl": 0.0, "clip_frac": 0.0}
    updates = 0
    for _ in range(cfg.epochs):
        perm = torch.randperm(n, device=device)
        kl_epoch = []
        for s in range(0, n, size):
            idx = perm[s : s + size]
            _, logp, ent, v = policy.evaluate(obs[idx], split_masks(spec, mask[idx]), nt, actions=act[idx])
            ratio = (logp - old_logp[idx]).exp()
            a = adv[idx]
            a = (a - a.mean()) / (a.std() + 1e-8)
            pl = -torch.min(ratio * a, ratio.clamp(1 - cfg.clip, 1 + cfg.clip) * a).mean()
            v_clip = old_v[idx] + (v - old_v[idx]).clamp(-cfg.clip * 10, cfg.clip * 10)
            vl = 0.5 * torch.max((v - ret[idx]) ** 2, (v_clip - ret[idx]) ** 2).mean()
            loss = pl + cfg.value_coef * vl - cfg.entropy * ent.mean()
            opt.zero_grad()
            loss.backward()
            nn.utils.clip_grad_norm_(policy.parameters(), cfg.max_grad_norm)
            opt.step()
            with torch.no_grad():
                kl = ((ratio - 1) - (logp - old_logp[idx])).mean().item()
            kl_epoch.append(kl)
            for k, val in (
                ("policy_loss", pl.item()),
                ("value_loss", vl.item()),
                ("entropy", ent.mean().item()),
                ("approx_kl", kl),
                ("clip_frac", ((ratio - 1).abs() > cfg.clip).float().mean().item()),
            ):
                stats[k] += val
            updates += 1
        if cfg.target_kl and np.mean(kl_epoch) > cfg.target_kl:
            break
    return {k: v / max(updates, 1) for k, v in stats.items()}


def summarize(episodes: list) -> dict:
    if not episodes:
        return {"episodes": 0}
    arr = {k: np.array([e[k] for e in episodes]) for k in episodes[0]}
    return {
        "episodes": len(episodes),
        "mean_stars": float(arr["stars"].mean()),
        "mean_percent": float(arr["percent"].mean()),
        "mean_return": float(arr["return"].mean()),
        "mean_ticks": float(arr["ticks"].mean()),
        "mean_decisions": float(arr["decisions"].mean()),
        "illegal": float(arr["illegal"].mean()),
    }


def save_checkpoint(path, policy, opt, norm, cfg, spec, meta):
    tmp = Path(str(path) + ".tmp")
    torch.save(
        {
            "model": policy.state_dict(),
            "optim": opt.state_dict(),
            "norm": norm.state(),
            "cfg": asdict(cfg),
            "spec": spec.raw,
            "meta": meta,
        },
        tmp,
    )
    os.replace(tmp, path)


def state_bytes(policy, norm) -> bytes:
    buf = io.BytesIO()
    torch.save({"model": {k: v.detach().cpu() for k, v in policy.state_dict().items()}, "norm": norm.state()}, buf)
    return buf.getvalue()


def load_state(policy, norm, blob: bytes):
    st = torch.load(io.BytesIO(blob), weights_only=False, map_location="cpu")
    policy.load_state_dict(st["model"])
    norm.load(st["norm"])


def env_kwargs(args) -> dict:
    return {
        "decision_ticks": args.decision_ticks,
        "gamma": args.gamma,
        "shaping": args.shaping,
        "max_buildings": args.max_buildings,
    }


def add_args(p: argparse.ArgumentParser):
    p.add_argument(
        "--loadout",
        default="th18_dragons",
        help="a name in cocsim_env.LOADOUTS, or a JSON file with a list of loadouts",
    )
    p.add_argument("--split", default="train")
    p.add_argument("--envs", type=int, default=32)
    p.add_argument("--threads", type=int, default=8)
    p.add_argument("--steps", type=int, default=64, help="decisions per environment per batch")
    p.add_argument("--decision-ticks", type=int, default=30)
    p.add_argument("--max-buildings", type=int, default=160)
    p.add_argument("--shaping", type=float, default=1.0)
    p.add_argument("--gamma", type=float, default=PPOConfig.gamma)
    p.add_argument("--lr", type=float, default=PPOConfig.lr)
    p.add_argument("--entropy", type=float, default=PPOConfig.entropy)
    p.add_argument("--epochs", type=int, default=PPOConfig.epochs)
    p.add_argument("--minibatches", type=int, default=PPOConfig.minibatches)
    p.add_argument("--seed", type=int, default=1)
    p.add_argument("--minutes", type=float, default=5.0)
    p.add_argument("--iterations", type=int, default=0, help="stop after this many batches (0: by --minutes)")
    p.add_argument("--run-dir", default="")
    p.add_argument("--resume", default="")


def loadouts_from(arg: str) -> list:
    if arg in LOADOUTS:
        return [LOADOUTS[arg]]
    data = json.loads(Path(arg).read_text())
    return data if isinstance(data, list) else [data]


def ppo_config(args) -> PPOConfig:
    return PPOConfig(
        gamma=args.gamma, lr=args.lr, entropy=args.entropy, epochs=args.epochs, minibatches=args.minibatches
    )


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--data", required=True)
    p.add_argument("--layouts", required=True)
    add_args(p)
    args = p.parse_args()
    torch.manual_seed(args.seed)
    cfg = ppo_config(args)
    env = VecEnv(
        args.data,
        args.layouts,
        loadouts_from(args.loadout),
        split=args.split,
        envs=args.envs,
        threads=args.threads,
        seed=args.seed,
        **env_kwargs(args),
    )
    for w in env.spec.warnings:
        sys.stdout.write(f"warning: {w}\n")
    policy = Policy(env.spec, cfg)
    opt = torch.optim.Adam(policy.parameters(), lr=cfg.lr, eps=1e-5)
    norm = ObsNorm(env.spec)
    step0 = 0
    if args.resume:
        ck = torch.load(args.resume, weights_only=False, map_location="cpu")
        policy.load_state_dict(ck["model"])
        opt.load_state_dict(ck["optim"])
        norm.load(ck["norm"])
        step0 = ck["meta"].get("decisions", 0)
    run = Path(args.run_dir) if args.run_dir else None
    if run:
        run.mkdir(parents=True, exist_ok=True)
    obs, mask = env.reset()
    norm.update(obs)
    carry = Carry(obs.copy(), mask.copy())
    started, decisions, it, window = time.time(), step0, 0, []
    while True:
        t0 = time.perf_counter()
        batch = collect(env, policy, norm, carry, args.steps, cfg)
        t1 = time.perf_counter()
        stats = ppo_update(policy, opt, batch, norm, cfg)
        t2 = time.perf_counter()
        norm.update(batch["obs"])
        decisions += batch["decisions"]
        it += 1
        window = (window + batch["episodes"])[-200:]
        row = {
            "iteration": it,
            "decisions": decisions,
            "minutes": (time.time() - started) / 60,
            "collect_seconds": t1 - t0,
            "update_seconds": t2 - t1,
            "env_decisions_per_second": batch["decisions"] / max(batch["sim_seconds"], 1e-9),
            "env_ticks_per_second": batch["ticks"] / max(batch["sim_seconds"], 1e-9),
            "decisions_per_second": batch["decisions"] / (t2 - t0),
            **{f"batch_{k}": v for k, v in summarize(batch["episodes"]).items()},
            **{f"recent_{k}": v for k, v in summarize(window).items()},
            **stats,
        }
        sys.stdout.write(json.dumps({k: round(v, 4) if isinstance(v, float) else v for k, v in row.items()}) + "\n")
        sys.stdout.flush()
        if run:
            with open(run / "log.jsonl", "a") as f:
                f.write(json.dumps(row) + "\n")
            save_checkpoint(
                run / "checkpoint.pt", policy, opt, norm, cfg, env.spec, {"decisions": decisions, "iteration": it}
            )
        if (args.iterations and it >= args.iterations) or (
            not args.iterations and time.time() - started > args.minutes * 60
        ):
            break
    env.close()


if __name__ == "__main__":
    main()
