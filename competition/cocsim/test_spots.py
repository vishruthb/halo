import json
import unittest

from .rows import scouted_base, set_rows, train_bases
from .scouting import MATRICES, DeployZone, cell_point, grid_point, observe, point_cell, transformed
from .spots import CORNER_SPOTS, N_SPOTS, PER_SIDE, edge_point, far_end, spot_edge, spot_permutation, spots
from .tables import LAYOUTS, Tables, read_suite

BASES = ("goofy_th18/0GsbZcd114.json", "goofy_th17/0A8SFq3ChR.json")
# Edge positions: spots 0, 2, 9, 17, 40 and 63, then a corner, two cell edges, the last float below 4, a negative s and
# one past a full turn.
EDGES = (*(spot_edge(k) for k in (0, 2, 9, 17, 40, 63)), 0.0, 0.25, 0.75, 3.9999999999999996, -0.1, 7.3)
# cocsim's plan::DeployZone::new(eval::observe(base turned by sym)).centred().point(s) at EDGES, from a Rust build of
# engine 8f5277f.
ENGINE = {
    ("goofy_th18/0GsbZcd114.json", 0): [
        (-1.25, 46.75), (4.75, -0.25), (26.75, -1.25), (45.25, 1.75), (20.25, 45.25), (46.75, -1.25),
        (-2.75, 46.75), (9.75, -1.25), (34.75, -1.25), (46.75, -2.75), (-1.25, 2.25), (-1.25, 32.25),
    ],
    ("goofy_th18/0GsbZcd114.json", 5): [
        (-1.25, 46.75), (4.75, -1.25), (26.75, -1.25), (44.25, 1.75), (20.25, 45.25), (46.75, -1.25),
        (-2.75, 46.75), (9.75, -1.25), (34.75, -1.25), (46.75, -2.75), (-1.25, 2.25), (-1.25, 32.25),
    ],
    ("goofy_th17/0A8SFq3ChR.json", 3): [
        (-1.25, 46.75), (4.75, -1.25), (26.75, -1.25), (45.25, 1.75), (20.25, 45.25), (46.75, -1.25),
        (-2.75, 46.75), (9.75, -1.25), (34.75, -1.25), (46.75, -2.75), (0.75, 2.25), (-1.25, 32.25),
    ],
}  # fmt: skip
EMPTY = {"name": "", "buildings": []}


def scouted(tables, base, sym):
    return observe(tables, transformed(tables, json.loads((LAYOUTS / base).read_text()), sym))


class EngineWalk(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tables = Tables()

    def test_points_match_the_engine(self):
        for (base, sym), points in ENGINE.items():
            zone = DeployZone(self.tables, scouted(self.tables, base, sym))
            self.assertEqual([edge_point(zone, s) for s in EDGES], points, f"{base} sym {sym}")

    def test_spots_are_legal_cell_centres(self):
        for base in BASES:
            for sym in range(8):
                seen = scouted(self.tables, base, sym)
                zone = DeployZone(self.tables, seen)
                for x, y in spots(self.tables, seen):
                    self.assertTrue(zone.is_legal(x, y), f"{base} sym {sym} ({x}, {y})")
                    self.assertEqual((x, y), (cell_point(point_cell(x)), cell_point(point_cell(y))))

    def test_lines_no_red_zone_crosses_are_walked_across_the_map(self):
        # The lines next to each corner run more than a tile outside every building: their spots reach the far border.
        far = {0: (-1.25, 46.75), 15: (45.25, 46.75), 16: (-2.75, -1.25), 31: (-2.75, 45.25)}
        far |= {32: (45.25, -2.75), 47: (-1.25, -2.75), 48: (46.75, 45.25), 63: (46.75, -1.25)}
        self.assertEqual(tuple(sorted(far)), CORNER_SPOTS)
        self.assertEqual({k: far_end(k) for k in far}, far)
        for base in BASES:
            points = spots(self.tables, scouted(self.tables, base, 0))
            self.assertEqual({k: points[k] for k in far}, far)
        self.assertEqual(spots(self.tables, EMPTY)[1], (1.75, 46.75))
        self.assertEqual(spots(self.tables, EMPTY), [far_end(k) for k in range(N_SPOTS)])


class Symmetry(unittest.TestCase):
    def test_turning_the_base_permutes_its_spots(self):
        tables = Tables()
        for base in BASES:
            seen = scouted(tables, base, 0)
            points = spots(tables, seen)
            for sym in range(8):
                turned = spots(tables, transformed(tables, seen, sym))
                permutation = spot_permutation(sym)
                moved = [grid_point(sym, x, y) for x, y in points]
                self.assertEqual([turned[permutation[k]] for k in range(N_SPOTS)], moved, f"{base} sym {sym}")

    def test_permutations_compose_as_the_symmetries(self):
        perms = [spot_permutation(sym) for sym in range(8)]
        for perm in perms:
            self.assertEqual(sorted(perm), list(range(N_SPOTS)))
        self.assertEqual(perms[0], list(range(N_SPOTS)))
        # A quarter turn clockwise moves every spot one side on; a left-right mirror reverses the top side.
        self.assertEqual(perms[1], [(k + PER_SIDE) % N_SPOTS for k in range(N_SPOTS)])
        self.assertEqual(perms[4][:PER_SIDE], list(range(PER_SIDE - 1, -1, -1)))
        self.assertEqual([perms[1][perms[1][k]] for k in range(N_SPOTS)], perms[2])
        for sym in range(4, 8):
            self.assertEqual([perms[sym][perms[sym][k]] for k in range(N_SPOTS)], list(range(N_SPOTS)))

    def test_whole_steps_would_not_turn_with_the_base(self):
        # At s = k / PER_SIDE, spot 4's edge point sits on a cell edge: its mirror image is no spot of the mirrored base.
        zone = DeployZone(Tables(), EMPTY)
        whole = [edge_point(zone, k / PER_SIDE) for k in range(N_SPOTS)]
        self.assertNotIn(grid_point(4, *whole[4]), whole)
        half = spots(Tables(), EMPTY)
        for sym in range(8):
            self.assertEqual(sorted(grid_point(sym, x, y) for x, y in half), sorted(half))


class SuiteSpots(unittest.TestCase):
    def test_every_spot_is_a_legal_drop_point_on_the_suites_bases_in_every_symmetry(self):
        tables = Tables()
        suite = read_suite(tables)
        evals = sorted({base for name in suite["sets"] for base, _ in set_rows(suite, name)})
        # A deploy zone takes about 20 ms to build: every eval base, and every tenth training base, in all symmetries.
        illegal = []
        for base in [*evals, *sorted(train_bases(suite))[::10]]:
            for sym in range(len(MATRICES)):
                seen = scouted_base(tables, suite, base, sym)
                zone = DeployZone(tables, seen)
                illegal += [(base, sym, k) for k, point in enumerate(spots(tables, seen)) if not zone.is_legal(*point)]
        self.assertEqual(illegal, [])


if __name__ == "__main__":
    unittest.main()
