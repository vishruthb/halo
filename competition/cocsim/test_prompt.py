import json
import re
import tempfile
import unittest

from .menu import read_menu
from .plan import ANSWER_KEYS, Roster
from .prompt import (
    ANSWER_MODES,
    PLAN,
    SIDES,
    TASK,
    THINKING_CLOSE,
    THINKING_START,
    AnswerMode,
    base_text,
    messages,
    resolve_answer_mode,
    system_text,
    task_text,
    wall_lines,
)
from .sample import REASONING_CONFIG
from .scouting import observe, transformed
from .spots import CORNER_SPOTS, N_SPOTS, spots
from .tables import Tables, read_layout, read_suite
from .test_menu import menu_record, write_menu
from .test_plan import ANSWER

TABLES = Tables()
SUITE = read_suite(TABLES)
ROSTER = Roster(TABLES)
# Every name a unit table can list.
UNITS = {f.name for f in TABLES.troops} | {s.name for s in TABLES.spells} | {f.name for f in TABLES.sieges}
UNITS |= {h.fighter.name for h in TABLES.heroes} | set(TABLES.equipment) | {p.name for p in TABLES.pets}
# A loadout with what the test loadouts leave out: levels below the top and one at it, two pieces of equipment, a pet,
# an air mode, Clan Castle spells.
DRESSED = {
    "troops": {"Balloon": 4},
    "cc_spells": {"Freeze": 1},
    "heroes": [
        {
            "name": "Barbarian King",
            "level": 5,
            "equipment": ["Barbarian Puppet", "Rage Vial"],
            "equipment_levels": {"Rage Vial": 3},
            "pet": "Unicorn",
            "pet_level": 2,
        },
        {"name": "Grand Warden", "mode": "air"},
        {"name": "Archer Queen", "level": ROSTER.top_level("heroes", "Archer Queen")},
    ],
}


def scouted(sym=0):
    b = SUITE["sets"]["heldout"]["bases"][0]
    return observe(TABLES, transformed(TABLES, read_layout(SUITE, f"{b['source']}/{b['slug']}.json"), sym))


def read_test_menu(**changes):
    """The test menu (test_menu.write_menu, ``changes`` to its record) as read back from a temporary directory."""
    with tempfile.TemporaryDirectory() as folder:
        return read_menu(write_menu(folder, **changes), TABLES, SUITE)


def listed_units(text):
    """The units ``text`` has a table line for: one that opens with the unit's name, then its stats. A line opens with
    the longest name it starts with, so "Barbarian King:", the head of the King's equipment, lists no Barbarian."""
    listed = set()
    for line in text.splitlines():
        name = max((n for n in UNITS if re.match(rf"{re.escape(n)}[ :]", line)), key=len, default=None)
        if name and line[len(name)] == " ":
            listed.add(name)
    return listed


class PromptTest(unittest.TestCase):
    def test_the_system_turn_lists_every_loadout_by_id_with_what_it_brings(self):
        menu = read_test_menu(loadouts=[*menu_record()["loadouts"], {"id": "R", "army": DRESSED}])
        listed = [line for line in system_text(TABLES, menu).splitlines() if re.match(r"[\w-]+: troops ", line)]
        king = "heroes Barbarian King(Barbarian Puppet)"
        below = [("heroes", "Barbarian King", 5), ("equipment", "Rage Vial", 3), ("pets", "Unicorn", 2)]
        self.assertTrue(all(level < ROSTER.top_level(section, name) for section, name, level in below))
        self.assertEqual(
            listed,
            [
                f"A: troops Dragon 17, Balloon 2 | spells Rage 5 | {king}",
                f"S: troops Dragon 17, Balloon 2 | spells Rage 5 | siege Battle Blimp | {king} | cc troops Dragon 2",
                f"C: troops Dragon 17, Balloon 2 | spells Rage 5 | {king} | cc troops Dragon 2",
                "R: troops Balloon 4 | heroes Barbarian King lv5(Barbarian Puppet, Rage Vial lv3, pet Unicorn lv2), "
                "Grand Warden(air), Archer Queen | cc spells Freeze 1",
            ],
        )

    def test_the_system_turn_states_the_answer_format_and_shows_the_menus_example(self):
        for loadout in ("A", "C"):
            answer = {**ANSWER, "loadout": loadout}
            text = system_text(TABLES, read_test_menu(example={**menu_record()["example"], "answer": answer}))
            answer_format = re.search(r"The plan is (\{.*?\}), ID one of these loadouts", text)
            self.assertEqual(set(re.findall(r'"(\w+)"', answer_format.group(1))), ANSWER_KEYS)
            opener = "Example plan, written for one of the training bases: "
            (shown,) = [line for line in text.splitlines() if line.startswith(opener)]
            self.assertEqual(json.loads(shown.partition(": ")[2]), answer)
            self.assertNotIn('"army"', text)

    def test_unit_tables_list_the_menus_units_only(self):
        held = {"Dragon", "Balloon", "Rage", "Barbarian King", "Barbarian Puppet", "Battle Blimp"}
        text = system_text(TABLES, read_test_menu())
        self.assertEqual(listed_units(text), held)
        self.assertIsNone(re.search(r"^(Pets|Troops, ground|Super troops)", text, re.MULTILINE))
        dressed = read_test_menu(loadouts=[*menu_record()["loadouts"], {"id": "R", "army": DRESSED}])
        text = system_text(TABLES, dressed)
        self.assertEqual(listed_units(text), held | {"Freeze", "Grand Warden", "Archer Queen", "Rage Vial", "Unicorn"})
        self.assertRegex(text, r"\nPets \(.*\):\nUnicorn ")
        self.assertRegex(text, r"\nGrand Warden .* \(flies in air mode\)\n")
        self.assertNotRegex(text, r"\nArcher Queen .*air mode")

    def test_base_lists_every_building_where_it_stands(self):
        base = scouted(5)
        text = base_text(TABLES, base)
        lines = {}
        for line in text.splitlines():
            if "|" in line and not line.endswith("):"):
                lines.setdefault(line.split("|")[0].split(" (")[0], []).append(line)
        for p in base["buildings"]:
            if p["defId"] in ("wall", "hero-banner"):
                continue
            spot = re.compile(rf"(^| ){p['x']},{p['y']}( |$)")
            self.assertTrue(any(spot.search(line.rsplit(":", 1)[1]) for line in lines[p["defId"]]), p)
            if any("|cone " in line for line in lines[p["defId"]]):
                facing = f"facing {p['facing']}" if "facing" in p else "all round"
                faced = re.compile(rf"(^| ){p['x']},{p['y']}( [a-z-]+)? {facing}( |$)")
                self.assertTrue(any(faced.search(line.rsplit(":", 1)[1]) for line in lines[p["defId"]]), p)

    def test_wall_lines_spell_the_walls_either_way(self):
        walls = {(p["x"], p["y"]) for p in scouted(2)["buildings"] if p["defId"] == "wall"}
        for rows_first in (True, False):
            rows, columns = wall_lines(walls, rows_first)
            read = []
            for lines, along_row in ((rows, True), (columns, False)):
                for line in lines:
                    key, spans = line.split(":")
                    for span in spans.split():
                        a, _, b = span.partition("-")
                        at = range(int(a), int(b or a) + 1)
                        read += [(v, int(key)) if along_row else (int(key), v) for v in at]
            self.assertEqual(sorted(read), sorted(walls))

    def test_the_user_turn_lists_every_spot_at_its_point_and_the_corner_each_far_end_spot_lands_in(self):
        def listing(base):
            """Each listed (spot id, point), and the corner the listing names for a spot, by spot id."""
            listed, corners = [], {}
            for line in task_text(TABLES, base).splitlines():
                side, _, entries = line.partition(": ")
                if side in SIDES:
                    for entry in entries.split("; "):
                        spot, point, building = entry.split(" ", 2)
                        x, y = point.split(",")
                        listed.append((int(spot), (float(x), float(y))))
                        if "corner" in building:
                            corners[int(spot)] = building.split(", ")[1]
            return listed, corners

        base = scouted(5)
        listed, corners = listing(base)
        self.assertEqual(len(listed), N_SPOTS)
        self.assertEqual(dict(listed), dict(enumerate(spots(TABLES, base))))
        # Every corner spot's line runs to the far border, on any base under any turn (test_spots).
        landed = {0: "south-west", 15: "south-east", 16: "north-west", 31: "south-west", 32: "north-east"}
        landed |= {47: "north-west", 48: "south-east", 63: "north-east"}
        self.assertEqual(corners, {k: f"{corner} corner" for k, corner in landed.items()})
        # This training base keeps off the east edge, so spots 14 and 33 run to the far border too.
        clear = observe(TABLES, transformed(TABLES, read_layout(SUITE, "goofy_th17/SuilxMh1vC.json"), 0))
        landed |= {14: "south-east", 33: "north-east"}
        self.assertEqual(listing(clear)[1], {k: f"{corner} corner" for k, corner in landed.items()})
        system = system_text(TABLES, read_test_menu())
        self.assertIn("The exception is a spot whose line no building stands near", system)
        self.assertIn(f"corner spots, the first and last of each side ({', '.join(map(str, CORNER_SPOTS))})", system)

    def test_conversation_ends_on_the_task(self):
        menu = read_test_menu()
        system, user = messages(TABLES, menu, scouted())
        self.assertEqual((system["role"], user["role"]), ("system", "user"))
        self.assertEqual(system["content"], system_text(TABLES, menu))
        self.assertTrue(user["content"].endswith("\n\n" + TASK))
        self.assertIsNone(re.search(r"\b\d+\.\d{3,}", user["content"]))


class AnswerModeTest(unittest.TestCase):
    def test_modes_resolve_by_name_and_caps_by_their_budget(self):
        self.assertEqual({name: resolve_answer_mode(name) for name in ANSWER_MODES}, ANSWER_MODES)
        self.assertEqual(PLAN, AnswerMode("plan", "none", "<|message_model|><|content_text|>"))
        self.assertEqual(resolve_answer_mode("cap256"), AnswerMode("cap256", "minimal", "", 256))
        for name in ("cap0", "cap", "cap01", "cap-1", "plans", "low"):
            with self.subTest(name=name), self.assertRaisesRegex(ValueError, f"answer mode '{name}' is none of"):
                resolve_answer_mode(name)

    def test_the_servers_reasoning_config_names_the_prompts_markers(self):
        config = {"reasoning_start_str": THINKING_START, "reasoning_end_str": THINKING_CLOSE}
        self.assertEqual(json.loads(REASONING_CONFIG), config)


if __name__ == "__main__":
    unittest.main()
