import ctypes
import json
import unittest

from .scorer import Cocsim, SimulatorError, Verdict
from .test_environment import stub_cocsim

# The prototype of cocsim_play, with the reply buffer as a plain pointer so a Python stand-in can fill it.
PLAY = ctypes.CFUNCTYPE(
    ctypes.c_int64,
    ctypes.c_char_p,
    ctypes.c_char_p,
    ctypes.c_char_p,
    ctypes.c_uint64,
    ctypes.c_void_p,
    ctypes.c_size_t,
)


def library(reply, code=None):
    """A Cocsim whose library call is a Python stand-in: it records its arguments and writes ``reply``, returning
    its length, or ``code`` when given."""
    calls = []

    def play(data, layout, plan, seed, out, size):
        calls.append((data.decode(), json.loads(layout), json.loads(plan), seed, size))
        raw = reply.encode()
        ctypes.memmove(out, raw, len(raw))
        return len(raw) if code is None else code

    sim = Cocsim(stub_cocsim())
    sim._play, sim.seeded = PLAY(play), True
    sim.keep = play
    return sim, calls


class LibraryTest(unittest.TestCase):
    def test_the_library_gets_both_documents_and_the_seed(self):
        sim, calls = library(json.dumps({"stars": 2, "percent": 71, "ticks": 900, "warnings": ["not simulated: x"]}))
        verdict = sim.play({"buildings": []}, {"army": {}, "actions": []}, seed=2)
        self.assertEqual(verdict, Verdict(2, 71, 900, ("not simulated: x",)))
        data, layout, plan, seed, size = calls[0]
        self.assertEqual(
            (data, layout, plan, seed), (str(sim.data), {"buildings": []}, {"army": {}, "actions": []}, 2)
        )
        self.assertGreater(size, 0)

    def test_a_negative_return_is_the_error(self):
        sim, _ = library("layout has no town hall", code=-len("layout has no town hall"))
        with self.assertRaisesRegex(SimulatorError, "cocsim_play: layout has no town hall"):
            sim.play({}, {}, seed=0)


class CommandTest(unittest.TestCase):
    def test_the_command_plays_seed_0_alone(self):
        sim = Cocsim(stub_cocsim())
        plan = {"actions": [{"count": 5}]}
        self.assertEqual(sim.play({}, plan), Verdict(1, 50, 600, ("w",)))
        with self.assertRaisesRegex(ValueError, r"seed 0 only, not \[1\]"):
            sim.play({}, plan, seed=1)

    def test_a_failed_battle_is_a_simulator_error(self):
        with self.assertRaisesRegex(SimulatorError, "the battle broke"):
            Cocsim(stub_cocsim()).play({}, {"actions": [{"count": 13}]})

    def test_a_missing_build_is_refused(self):
        with self.assertRaises(FileNotFoundError):
            Cocsim("/nonexistent/cocsim")


if __name__ == "__main__":
    unittest.main()
