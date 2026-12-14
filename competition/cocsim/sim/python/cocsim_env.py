"""ctypes and numpy wrapper over the cocsim C ABI (src/ffi.rs).

    from cocsim_env import VecEnv, TH18_DRAGONS
    env = VecEnv(data=EXPORT, layouts=TRAINPOOL_DIR, split="train", loadouts=[TH18_DRAGONS], envs=64, threads=8)
    obs, mask = env.reset()
    obs, mask, reward, done, info = env.step(actions)   # actions: int32 [envs, 5]

TRAINPOOL_DIR is a training-pool folder (`coceval trainpool`); the env refuses a layouts folder, whose train split holds
the eval suite's dev bases and near-copies of eval bases. The shared library is target/release/libcocsim.{dylib,so} of the crate this file sits in (build it with
`cargo build --release --lib`), or the path in COCSIM_LIB. Buffers are allocated once and reused: copy what you keep.
"""

from __future__ import annotations

import ctypes
import json
import os
import sys
from pathlib import Path

import numpy as np

# A Town Hall 18 Dragon army (names are the export's keys). Loadout::check drops whatever the export does not allow.
TH18_DRAGONS = {
    "heroes": [
        {"name": "Barbarian King", "equipment": ["Rage Vial", "Giant Gauntlet"], "pet": "Mighty Yak"},
        {"name": "Archer Queen", "equipment": ["Frozen Arrow", "Invisibility Vial"], "pet": "Unicorn"},
        {"name": "Grand Warden", "equipment": ["Eternal Tome", "Rage Gem"], "pet": "Electro Owl", "mode": "air"},
        {"name": "Royal Champion", "equipment": ["Rocket Spear", "Seeking Shield"], "pet": "LASSI"},
    ],
    "spells": {"Lightning": 3, "Rage": 3, "Freeze": 2},
    "siege": "Battle Blimp",
    "cc_troops": {"Dragon": 2, "Balloon": 3},
    "cc_spells": {"Rage": 1, "Freeze": 2},
    "troops": {"Dragon": 15, "Balloon": 10},
}

# Troops and spells only: the cheapest loadout to simulate, for smoke runs.
TH18_DRAGONS_PLAIN = {"spells": {"Lightning": 3, "Rage": 3, "Freeze": 2}, "troops": {"Dragon": 17}}

LOADOUTS = {"th18_dragons": TH18_DRAGONS, "th18_dragons_plain": TH18_DRAGONS_PLAIN}


def library_path() -> Path:
    if os.environ.get("COCSIM_LIB"):
        return Path(os.environ["COCSIM_LIB"])
    root = Path(__file__).resolve().parents[1]
    name = "libcocsim.dylib" if sys.platform == "darwin" else "libcocsim.so"
    for target in (os.environ.get("CARGO_TARGET_DIR"), root / "target"):
        if target and (Path(target) / "release" / name).exists():
            return Path(target) / "release" / name
    raise FileNotFoundError(f"{name} not found; run `cargo build --release --lib` in {root} or set COCSIM_LIB")


_lib = None


def _load():
    global _lib
    if _lib is None:
        lib = ctypes.CDLL(str(library_path()))
        f32p, u8p, i32p = (
            ctypes.POINTER(ctypes.c_float),
            ctypes.POINTER(ctypes.c_uint8),
            ctypes.POINTER(ctypes.c_int32),
        )
        lib.cocsim_vec_new.argtypes = [ctypes.c_char_p, ctypes.c_char_p, ctypes.c_size_t]
        lib.cocsim_vec_new.restype = ctypes.c_void_p
        lib.cocsim_vec_free.argtypes = [ctypes.c_void_p]
        lib.cocsim_vec_free.restype = None
        lib.cocsim_vec_spec.argtypes = [ctypes.c_void_p, ctypes.c_char_p, ctypes.c_size_t]
        lib.cocsim_vec_spec.restype = ctypes.c_size_t
        lib.cocsim_vec_reset.argtypes = [ctypes.c_void_p, f32p, u8p]
        lib.cocsim_vec_reset.restype = ctypes.c_int
        lib.cocsim_vec_step.argtypes = [ctypes.c_void_p, i32p, f32p, u8p, f32p, u8p, f32p]
        lib.cocsim_vec_step.restype = ctypes.c_int
        _lib = lib
    return _lib


def _ptr(a: np.ndarray, ctype):
    return a.ctypes.data_as(ctypes.POINTER(ctype))


class VecEnv:
    """`envs` attacks on `threads` worker threads. `spec` describes the buffers (see Spec)."""

    def __init__(
        self,
        data: str,
        layouts: str,
        loadouts: list,
        split: str = "train",
        envs: int = 16,
        threads: int = 4,
        seed: int = 0,
        slugs: list | None = None,
        **env_config,
    ):
        self._lib = _load()
        config = {
            "data": str(data),
            "layouts": str(layouts),
            "split": split,
            "loadouts": loadouts,
            "envs": envs,
            "threads": threads,
            "seed": seed,
            "slugs": slugs or [],
            "env": env_config,
        }
        err = ctypes.create_string_buffer(4096)
        handle = self._lib.cocsim_vec_new(json.dumps(config).encode(), err, len(err))
        if not handle:
            raise RuntimeError(f"cocsim: {err.value.decode(errors='replace')}")
        self._h = ctypes.c_void_p(handle)
        need = self._lib.cocsim_vec_spec(self._h, None, 0)
        text = ctypes.create_string_buffer(need + 1)
        self._lib.cocsim_vec_spec(self._h, text, need + 1)
        self.spec = Spec(json.loads(text.value.decode()))
        self.envs = envs
        s = self.spec
        self.obs = np.zeros((envs, s.obs_dim), np.float32)
        self.mask = np.zeros((envs, s.mask_dim), np.uint8)
        self.reward = np.zeros(envs, np.float32)
        self.done = np.zeros(envs, np.uint8)
        self.info = np.zeros((envs, s.info_len), np.float32)

    def reset(self):
        if self._lib.cocsim_vec_reset(self._h, _ptr(self.obs, ctypes.c_float), _ptr(self.mask, ctypes.c_uint8)) != 0:
            raise RuntimeError("cocsim: reset failed (see stderr)")
        return self.obs, self.mask

    def step(self, actions: np.ndarray):
        a = np.ascontiguousarray(actions, dtype=np.int32).reshape(self.envs, self.spec.action_len)
        r = self._lib.cocsim_vec_step(
            self._h,
            _ptr(a, ctypes.c_int32),
            _ptr(self.obs, ctypes.c_float),
            _ptr(self.mask, ctypes.c_uint8),
            _ptr(self.reward, ctypes.c_float),
            _ptr(self.done, ctypes.c_uint8),
            _ptr(self.info, ctypes.c_float),
        )
        if r != 0:
            raise RuntimeError("cocsim: step failed (see stderr)")
        return self.obs, self.mask, self.reward, self.done, self.info

    def close(self):
        if getattr(self, "_h", None):
            self._lib.cocsim_vec_free(self._h)
            self._h = None

    def __del__(self):
        self.close()


class Spec:
    """The buffer layout from cocsim_vec_spec, with slicing helpers."""

    def __init__(self, raw: dict):
        self.raw = raw
        lay = raw["layout"]
        self.obs_dim, self.mask_dim = lay["obs_dim"], lay["mask_dim"]
        self.buildings, self.units, self.defenders = lay["buildings"], lay["units"], lay["defenders"]
        self.raster, self.scalars = lay["raster"], lay["scalars"]
        self.heads = lay["heads"]
        self.categories = raw["categories"]
        self.type_names = raw["type_names"]
        self.id_columns = raw["id_columns"]
        self.vocab = raw["vocab"]
        self.action_len, self.info_len = raw["action_len"], raw["info_len"]
        self.info_names = raw["info"]
        self.warnings = raw.get("warnings", [])

    def split_obs(self, obs: np.ndarray) -> dict:
        """Views of a [batch, obs_dim] array as named blocks."""
        n = obs.shape[0]

        def block(b):
            off, slots, feats = b
            return obs[:, off : off + slots * feats].reshape(n, slots, feats)

        off, c, h, w = self.raster
        so, sl = self.scalars
        return {
            "buildings": block(self.buildings),
            "units": block(self.units),
            "defenders": block(self.defenders),
            "raster": obs[:, off : off + c * h * w].reshape(n, c, h, w),
            "scalars": obs[:, so : so + sl],
        }

    def split_mask(self, mask: np.ndarray) -> list:
        out, off = [], 0
        for size in self.heads:
            out.append(mask[:, off : off + size])
            off += size
        return out


def random_actions(spec: Spec, mask: np.ndarray, rng: np.random.Generator, wait_bias: float = 0.0) -> np.ndarray:
    """A uniformly random legal action per environment (each head sampled from its mask)."""
    heads = spec.split_mask(mask)
    n = mask.shape[0]
    out = np.zeros((n, spec.action_len), np.int32)
    for h, m in enumerate(heads):
        p = m.astype(np.float64) + 1e-12 * (m.sum(1, keepdims=True) == 0)
        p /= p.sum(1, keepdims=True)
        u = rng.random((n, 1))
        out[:, h] = (p.cumsum(1) < u).sum(1).clip(0, m.shape[1] - 1)
    if wait_bias > 0:
        out[rng.random(n) < wait_bias, 0] = 0
    return out
