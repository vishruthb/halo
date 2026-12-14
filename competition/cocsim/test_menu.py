import copy
import hashlib
import json
import tempfile
import unittest
from pathlib import Path

from .menu import MAX_LOADOUTS, Menu, canonical_army, find_loadout, menu_digest, read_menu, reject_placeholder
from .rows import eval_bases, set_rows, train_bases
from .tables import Tables, read_suite
from .test_plan import ANSWER, ARMY, LOADOUTS

TABLES = Tables()
SUITE = read_suite(TABLES)
TRAIN_BASE = sorted(train_bases(SUITE))[0]


def menu_record(**changes):
    """A menu as its file holds it: the tests' loadouts, its example ANSWER on a training base."""
    menu = {
        "format": 1,
        "name": "test",
        "placeholder": False,
        "export_sha256": TABLES.sha256,
        "searched_on": [TRAIN_BASE],
        "loadouts": [{"id": key, "army": army, "stats": {"mean_reward": 1.0}} for key, army in LOADOUTS.items()],
        "example": {"base": TRAIN_BASE, "sym": 0, "answer": ANSWER, "source": {"teacher": "test"}},
    }
    return {**menu, **changes}


def write_menu(folder, **changes):
    """A test menu (menu_record) written into ``folder``; returns its path."""
    path = Path(folder) / "menu.json"
    path.write_text(json.dumps(menu_record(**changes)))
    return path


class MenuTest(unittest.TestCase):
    def setUp(self):
        self.folder = tempfile.TemporaryDirectory()
        self.addCleanup(self.folder.cleanup)

    def refused(self, words, **changes):
        with self.assertRaises(ValueError) as caught:
            read_menu(write_menu(self.folder.name, **changes), TABLES, SUITE)
        self.assertIn(words, str(caught.exception))

    def test_a_menu_holds_its_loadouts_in_order_and_its_example(self):
        path = write_menu(self.folder.name, cocsim_sha256="0" * 64)
        menu = read_menu(path, TABLES, SUITE)
        self.assertEqual(menu.loadouts, LOADOUTS)
        self.assertEqual(list(menu.loadouts), list(LOADOUTS))
        self.assertEqual(menu.example["answer"], ANSWER)
        sha256 = hashlib.sha256(path.read_bytes()).hexdigest()
        self.assertEqual(menu.pin(), {"name": "test", "sha256": sha256, "digest": menu.digest, "placeholder": False})

    def test_the_digest_is_the_published_formula_and_ignores_the_example(self):
        record = menu_record(cocsim_sha256="0" * 64, searched_on=["gö/b.json"])
        body = {k: v for k, v in record.items() if k != "example"}
        text = json.dumps(body, sort_keys=True, separators=(",", ":"), ensure_ascii=False)
        self.assertEqual(menu_digest(record), hashlib.sha256(text.encode()).hexdigest())
        self.assertIn("gö", text)
        self.assertEqual(menu_digest(dict(reversed(record.items()))), menu_digest(record))
        self.assertEqual(menu_digest(body), menu_digest(record))
        self.assertNotEqual(menu_digest({**record, "name": "other"}), menu_digest(record))
        loadouts = [{**record["loadouts"][0], "stats": {"mean_reward": 2.0}}, *record["loadouts"][1:]]
        self.assertNotEqual(menu_digest({**record, "loadouts": loadouts}), menu_digest(record))
        menu = read_menu(write_menu(self.folder.name), TABLES, SUITE)
        self.assertEqual(menu.digest, menu_digest(menu_record()))

    def test_a_menu_is_refused_unless_well_formed(self):
        record = menu_record()
        entries = record["loadouts"]
        self.refused("not a menu of format 1", format=2)
        self.refused("keys must be", notes="x")
        path = Path(self.folder.name) / "short.json"
        path.write_text(json.dumps({k: v for k, v in record.items() if k != "searched_on"}))
        self.assertRaisesRegex(ValueError, "keys must be", read_menu, path, TABLES, SUITE)
        self.refused("name must be", name="")
        self.refused("placeholder must be", placeholder="no")
        self.refused("another table export", export_sha256="0" * 64)
        self.refused("searched_on lists bases", searched_on=TRAIN_BASE)
        self.refused(f"1..{MAX_LOADOUTS} loadouts", loadouts=[])
        many = [{"id": f"L{i}", "army": {"troops": {"Dragon": i + 1}}} for i in range(MAX_LOADOUTS + 1)]
        self.refused(f"1..{MAX_LOADOUTS} loadouts", loadouts=many)
        self.refused("a loadout is", loadouts=[{**entries[0], "score": 1}])
        self.refused("a loadout is", loadouts=[{"id": "A"}])
        self.refused("is not", loadouts=[{**entries[0], "id": "a b"}])
        self.refused("is not", loadouts=[{**entries[0], "id": "X" * 13}])
        self.refused("'A' is repeated", loadouts=[entries[0], entries[0]])
        self.refused("'none' is kept for answers", loadouts=[{**entries[0], "id": "none"}])
        respelled = copy.deepcopy(ARMY) | {"spells": {"Rage": 5}, "cc_spells": {}}
        respelled["heroes"][0]["equipment"] = list(reversed(respelled["heroes"][0]["equipment"]))
        self.refused("repeats another's army", loadouts=[entries[0], {"id": "B", "army": respelled}])
        self.refused("housing; at most", loadouts=[{"id": "A", "army": {"troops": {"Dragon": 99}}}])

    def test_a_menu_searched_on_a_base_of_any_eval_set_or_off_the_training_list_is_refused(self):
        for name in SUITE["sets"]:
            held_out = set_rows(SUITE, name)[0][0]
            self.refused("bases of the suite's eval sets", searched_on=[TRAIN_BASE, held_out])
        self.refused("outside the suite's training list", searched_on=[TRAIN_BASE, "nowhere/base.json"])

    def test_an_example_on_a_base_of_an_eval_set_is_refused_even_if_listed_for_training(self):
        dev, sym = set_rows(SUITE, "dev")[0]
        leaky = {
            **SUITE,
            "train": {**SUITE["train"], "bases": [*SUITE["train"]["bases"], SUITE["sets"]["dev"]["bases"][0]]},
        }
        self.assertIn(dev, train_bases(leaky) & eval_bases(leaky))
        path = write_menu(self.folder.name, example={**menu_record()["example"], "base": dev, "sym": sym})
        self.assertRaisesRegex(ValueError, "is an eval base", read_menu, path, TABLES, leaky)

    def test_the_example_must_play_as_written_on_a_training_base(self):
        example = menu_record()["example"]
        self.refused("no example", example=None)
        self.refused("no example", example={**example, "score": 1})
        record = {k: v for k, v in menu_record().items() if k != "example"}
        path = Path(self.folder.name) / "bare.json"
        path.write_text(json.dumps(record))
        self.assertIsNone(read_menu(path, TABLES, SUITE, example=False).example)
        with self.assertRaisesRegex(ValueError, "no example"):
            read_menu(path, TABLES, SUITE)
        unsorted = {**ANSWER, "actions": ANSWER["actions"][::-1]}
        self.refused("does not play as written", example={**example, "answer": unsorted})
        self.refused("does not play as written", example={**example, "answer": {**ANSWER, "loadout": "Z"}})
        dev, sym = set_rows(SUITE, "dev")[0]
        self.refused("is an eval base", example={**example, "base": dev, "sym": sym})
        self.refused("is not a training base", example={**example, "base": "nowhere/base.json"})

    def test_an_army_has_one_canonical_spelling(self):
        respelled = {
            "troops": {"Balloon": 2, "Dragon": 17},
            "spells": {"Rage": 5},
            "cc_spells": {},
            "siege": None,
            "heroes": [{"equipment": ["Barbarian Puppet"], "name": "Barbarian King", "pet": None}],
        }
        self.assertEqual(canonical_army(respelled), canonical_army(ARMY))
        two = {**ARMY, "heroes": [{"name": "Grand Warden", "mode": "ground"}, ARMY["heroes"][0]]}
        swapped = {**ARMY, "heroes": [ARMY["heroes"][0], {"name": "Grand Warden"}]}
        self.assertEqual(canonical_army(two), canonical_army(swapped))
        flying = {**ARMY, "heroes": [ARMY["heroes"][0], {"name": "Grand Warden", "mode": "air"}]}
        self.assertNotEqual(canonical_army(flying), canonical_army(swapped))
        self.assertEqual(find_loadout(LOADOUTS, respelled), "A")
        self.assertIsNone(find_loadout(LOADOUTS, {**ARMY, "troops": {"Dragon": 16, "Balloon": 2}}))

    def test_a_placeholder_menu_is_refused_by_scored_runs(self):
        menu = read_menu(write_menu(self.folder.name, placeholder=True), TABLES, SUITE)
        with self.assertRaisesRegex(ValueError, "'test' is a placeholder"):
            reject_placeholder(menu)
        self.assertIsNone(reject_placeholder(Menu("real", False, "0" * 64, "d" * 64, LOADOUTS, None)))


if __name__ == "__main__":
    unittest.main()
