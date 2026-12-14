"""cocsim's verdict on one plan against one full base under one battle seed: the compiled library through ctypes
when it exports a whole-plan call, else the cocsim command. The seed only picks a Super Wizard Tower's random target,
and the command takes none: it plays seed 0."""

import ctypes
import hashlib
import json
import subprocess
import tempfile
from dataclasses import dataclass
from pathlib import Path

from .tables import EXPORT

# The checked-in Linux x86_64 build, beside this package.
LIBRARY = Path(__file__).resolve().parent / "lib" / "libcocsim.so"
# Room for the library's reply: the verdict and its warnings, never the event timeline.
REPLY_BYTES = 1 << 20
SECONDS_PER_BATTLE = 60


@dataclass(frozen=True)
class Verdict:
    stars: int
    percent: int
    ticks: int
    warnings: tuple[str, ...]


class SimulatorError(RuntimeError):
    """cocsim refused the battle or failed to run it; the plan has no verdict."""


class Cocsim:
    """One cocsim build: a shared library exporting ``cocsim_play``, or the ``cocsim`` executable.

    ``cocsim_play(data_path, layout_json, plan_json, seed, out, out_len)`` writes the verdict JSON
    ``{"stars", "percent", "ticks", "warnings"}`` to ``out`` and returns its length, or a negative value with the error
    in ``out``.
    """

    def __init__(self, path, data=EXPORT):
        self.path = Path(path)
        self.data = Path(data)
        if not self.path.is_file():
            raise FileNotFoundError(f"no cocsim build at {self.path}; pass the library or the cocsim executable")
        self.sha256 = hashlib.sha256(self.path.read_bytes()).hexdigest()
        self._play = None
        self.seeded = False
        if self.path.suffix in (".so", ".dylib"):
            library = ctypes.CDLL(str(self.path))
            if not hasattr(library, "cocsim_play"):
                raise SimulatorError(f"{self.path} exports no cocsim_play; build cocsim with the whole-plan call")
            self._play = library.cocsim_play
            self._play.argtypes = [
                ctypes.c_char_p,
                ctypes.c_char_p,
                ctypes.c_char_p,
                ctypes.c_uint64,
                ctypes.c_char_p,
                ctypes.c_size_t,
            ]
            self._play.restype = ctypes.c_int64
            self.seeded = True

    def reject_seeds(self, seeds):
        """Refuse battle seeds this build cannot play: the command plays seed 0 alone."""
        if not self.seeded and set(seeds) != {0}:
            raise ValueError(
                f"the cocsim command plays battle seed 0 only, not {sorted(seeds)}: pass the library "
                "(libcocsim.so with cocsim_play), or battle seeds 0 alone, which the results then record"
            )

    def play(self, layout, plan, seed=0):
        """The verdict of ``plan`` on the full ``layout`` (both as dicts) under battle ``seed``; SimulatorError when
        cocsim fails."""
        self.reject_seeds([seed])
        if self._play is not None:
            return self._play_library(layout, plan, seed)
        return self._play_command(layout, plan)

    def _play_library(self, layout, plan, seed):
        out = ctypes.create_string_buffer(REPLY_BYTES)
        n = self._play(
            str(self.data).encode(), json.dumps(layout).encode(), json.dumps(plan).encode(), seed, out, REPLY_BYTES
        )
        text = out.raw[: abs(n)].decode()
        if n < 0:
            raise SimulatorError(f"cocsim_play: {text}")
        reply = json.loads(text)
        return Verdict(reply["stars"], reply["percent"], reply["ticks"], tuple(reply["warnings"]))

    def _play_command(self, layout, plan):
        with tempfile.TemporaryDirectory(prefix="cocsim-") as scratch:
            layout_path, plan_path = Path(scratch) / "layout.json", Path(scratch) / "plan.json"
            layout_path.write_text(json.dumps(layout))
            plan_path.write_text(json.dumps(plan))
            command = [
                str(self.path),
                "--data",
                str(self.data),
                "--layout",
                str(layout_path),
                "--plan",
                str(plan_path),
            ]
            try:
                done = subprocess.run(command, capture_output=True, text=True, timeout=SECONDS_PER_BATTLE, check=False)
            except subprocess.TimeoutExpired as exc:
                raise SimulatorError(f"cocsim ran past {SECONDS_PER_BATTLE} s") from exc
        if done.returncode != 0:
            raise SimulatorError(f"cocsim exited {done.returncode}: {done.stderr.strip()[-500:]}")
        report = json.loads(done.stdout)
        outcome = report["outcome"]
        return Verdict(outcome["stars"], outcome["percent"], outcome["ticks"], tuple(report["warnings"]))
