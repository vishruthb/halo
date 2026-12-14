import json
import unittest
from pathlib import Path

from .scouting import SIDE, DeployZone, cell_point, observe, point_cell, transformed
from .tables import LAYOUTS, Tables

FIXTURE = Path(__file__).with_name("fixtures") / "scouting-oracle.json"


class OracleParity(unittest.TestCase):
    """The port against cocsim's own observe and deploy zone, dumped by a Rust build of the eval branch."""

    @classmethod
    def setUpClass(cls):
        cls.tables = Tables()
        cls.cases = json.loads(FIXTURE.read_text())["cases"]

    def scouted(self, case):
        full = json.loads((LAYOUTS / case["base"]).read_text())
        return observe(self.tables, transformed(self.tables, full, case["sym"]))

    def test_scouted_placements_match(self):
        for case in self.cases:
            seen = self.scouted(case)["buildings"]
            self.assertEqual([[p["defId"], p["x"], p["y"], p.get("facing")] for p in seen], case["placed"])

    def test_deploy_zone_matches_every_cell(self):
        for case in self.cases:
            zone = DeployZone(self.tables, self.scouted(case))
            mine = ["".join("1" if v else "0" for v in row) for row in zone.legal]
            self.assertEqual(mine, case["mask"], f"{case['base']} sym {case['sym']}")

    def test_scouting_hides_traps_hidden_buildings_and_castle_troops(self):
        full = json.loads((LAYOUTS / self.cases[0]["base"]).read_text())
        seen = observe(self.tables, full)["buildings"]
        ids = {p["defId"] for p in seen}
        self.assertFalse(ids & {"bomb", "giant-bomb", "air-bomb", "hidden-tesla", "squad-barracks"})
        self.assertIn("hero-banner", ids)
        self.assertTrue(any(p.get("troops") for p in full["buildings"]))
        self.assertFalse(any("troops" in p for p in seen))


class Cells(unittest.TestCase):
    def test_cells_cover_the_deployable_square(self):
        self.assertEqual(cell_point(0), -2.75)
        self.assertEqual(cell_point(SIDE - 1), 46.75)
        for c in range(SIDE):
            self.assertEqual(point_cell(cell_point(c)), c)
        self.assertIsNone(point_cell(-3.01))
        self.assertIsNone(point_cell(47.0))

    def test_identity_symmetry_changes_nothing(self):
        tables = Tables()
        full = json.loads((LAYOUTS / "goofy_th18" / "0GsbZcd114.json").read_text())
        self.assertEqual(transformed(tables, full, 0)["buildings"], full["buildings"])


if __name__ == "__main__":
    unittest.main()
