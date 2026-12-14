import copy
import json
import unittest
from unittest import mock

from . import plan as plan_module
from .plan import (
    BATTLE_TICKS,
    DROPS,
    MAX_ACTIONS,
    TICK_MS,
    VIOLATIONS,
    PlanError,
    Reading,
    Roster,
    Rules,
    dumps,
    in_time_order,
    parse,
)
from .scouting import observe, transformed
from .spots import N_SPOTS
from .tables import Tables, read_layout, read_suite

TABLES = Tables()
SUITE = read_suite(TABLES)
EMPTY = {"name": "empty", "buildings": []}
# The tests' own loadouts, on no menu, and an answer that plays loadout A as written.
KING = {"name": "Barbarian King", "equipment": ["Barbarian Puppet"]}
ARMY = {"troops": {"Dragon": 17, "Balloon": 2}, "spells": {"Rage": 5}, "heroes": [KING]}
LOADOUTS = {
    "A": ARMY,
    "S": {**ARMY, "siege": "Battle Blimp", "cc_troops": {"Dragon": 2}},
    "C": {**ARMY, "cc_troops": {"Dragon": 2}},
}
# The teacher's first army and two Archers, which fill the camps' last two housing: an army short of nothing.
FULL_ARMY = {
    "troops": {"Balloon": 10, "Dragon Rider": 12, "Archer": 2},
    "spells": {"Bat Spell": 1, "Earthquake": 2, "Lightning": 5, "Rage": 1, "Totem Spell": 1},
    "heroes": [
        {"name": "Dragon Duke", "equipment": ["Fire Heart", "Flame Blower"], "pet": "Crow"},
        {"name": "Grand Warden", "equipment": ["Eternal Tome", "Life Gem"], "pet": "Frosty"},
        {"name": "Minion Prince", "equipment": ["Dark Orb", "Henchmen Puppet"], "pet": "Angry Jelly"},
        {"name": "Royal Champion", "equipment": ["Electro Boots", "Rocket Spear"], "pet": "Spirit Fox"},
    ],
    "siege": "Air Troop Launcher",
    "cc_troops": {"Balloon": 1, "Dragon Rider": 2},
    "cc_spells": {"Freeze": 4},
}
ANSWER = {
    "loadout": "A",
    "actions": [
        {"type": "deploy", "tick": 0, "troop": "Dragon", "count": 4, "spot": 10},
        {"type": "deploy", "tick": 120, "troop": "Dragon", "count": 13, "spot": 12},
        {"type": "deploy_hero", "tick": 300, "hero": "Barbarian King", "spot": 11},
        {"type": "ability", "hero": "Barbarian King", "when": {"hp_below_pct": 50}},
        {"type": "cast", "tick": 900, "spell": "Rage", "x": 22.25, "y": 22.25},
    ],
}


def scouted(set_name="heldout", index=0, sym=0):
    b = SUITE["sets"][set_name]["bases"][index]
    return observe(TABLES, transformed(TABLES, read_layout(SUITE, f"{b['source']}/{b['slug']}.json"), sym))


def hero_with(alt_mode):
    return next(h for h in TABLES.heroes if h.alt_mode == alt_mode)


def changed(edit, answer=ANSWER):
    answer = copy.deepcopy(answer)
    edit(answer)
    return answer


def added(*actions, loadout="A"):
    """ANSWER on ``loadout`` with ``actions`` after its own."""
    return {"loadout": loadout, "actions": [*copy.deepcopy(ANSWER["actions"]), *actions]}


class ArmyTest(unittest.TestCase):
    roster = Roster(TABLES)

    def refused(self, edit, words):
        army = copy.deepcopy(ARMY)
        edit(army)
        with self.assertRaises(PlanError) as caught:
            self.roster.validate_army(army)
        self.assertIn(words, str(caught.exception))

    def test_the_tests_loadouts_are_armies(self):
        for army in LOADOUTS.values():
            self.roster.validate_army(army)

    def test_housing_and_names(self):
        camp, spells = TABLES.caps.camp, TABLES.caps.spells
        self.refused(lambda a: a.update(troops={}), "army.troops is empty")
        self.refused(lambda a: a["troops"].update(Dragon=camp), "housing; at most")
        self.refused(lambda a: a["troops"].update(Wallbreaker=1), "not one to choose")
        self.refused(lambda a: a["troops"].update(Dragon=0), "integer in 1..")
        self.refused(lambda a: a["troops"].update(Dragon=True), "integer in 1..")
        self.refused(lambda a: a["spells"].update(Rage=spells), "housing; at most")
        supers = [f.name for f in TABLES.troops if f.super][: TABLES.caps.super_troops + 1]
        self.refused(lambda a: a.update(troops=dict.fromkeys(supers, 1)), "super troop types; at most")
        self.refused(lambda a: a.update(siege="Dragon"), "not a siege machine")
        self.refused(lambda a: a.update(cc_troops={"Dragon": 3}), "housing; at most")
        self.refused(lambda a: a.update(cc_spells={"Rage": 3}), "housing; at most")
        self.refused(lambda a: a.update(pets=[]), "unknown keys ['pets']")

    def test_heroes(self):
        ground, air = hero_with(False), hero_with(True)
        self.refused(lambda a: a["heroes"].append(dict(KING)), "chosen twice")
        self.refused(lambda a: a["heroes"][0].update(name="Nobody"), "not a hero")
        self.refused(lambda a: a["heroes"][0].update(name={"n": 1}), "must be a name")
        names = [h.fighter.name for h in TABLES.heroes][: TABLES.caps.heroes + 1]
        self.refused(lambda a: a.update(heroes=[{"name": n} for n in names]), "heroes; at most")
        foreign = next(e for e in TABLES.equipment if e not in ground.equipment)
        self.refused(lambda a: a.update(heroes=[{"name": ground.fighter.name, "equipment": [foreign]}]), "equipment")
        piece = ground.equipment[0]
        self.refused(
            lambda a: a.update(heroes=[{"name": ground.fighter.name, "equipment": [piece, piece]}]), "listed twice"
        )
        too_many = list(ground.equipment[: ground.slots + 1])
        self.refused(lambda a: a.update(heroes=[{"name": ground.fighter.name, "equipment": too_many}]), "pieces")
        pet = TABLES.pets[0].name
        two = [{"name": ground.fighter.name, "pet": pet}, {"name": air.fighter.name, "pet": pet}]
        self.refused(lambda a: a.update(heroes=two), "goes with another hero")
        for mode in ("air", "ground"):
            self.refused(lambda a, m=mode: a.update(heroes=[{"name": ground.fighter.name, "mode": m}]), "air mode")
        self.refused(lambda a: a.update(heroes=[{"name": air.fighter.name, "mode": "sea"}]), "air mode")
        self.roster.validate_army({"troops": {"Dragon": 1}, "heroes": [{"name": air.fighter.name, "mode": "air"}]})

    def test_levels_stay_within_the_caps(self):
        king, piece = KING["name"], KING["equipment"][0]
        top = self.roster.top_level("heroes", king)
        self.roster.validate_army({**ARMY, "heroes": [{**KING, "level": top}]})
        self.refused(lambda a: a["heroes"][0].update(level=top + 1), f"integer in 1..{top}")
        self.refused(lambda a: a["heroes"][0].update(level=0), "integer in 1..")
        pieces = self.roster.top_level("equipment", piece)
        self.roster.validate_army({**ARMY, "heroes": [{**KING, "equipment_levels": {piece: pieces}}]})
        self.refused(lambda a: a["heroes"][0].update(equipment_levels={piece: pieces + 1}), f"integer in 1..{pieces}")
        other = next(e for e in hero_with(False).equipment if e != piece)
        self.refused(lambda a: a["heroes"][0].update(equipment_levels={other: 1}), "map pieces the hero carries")
        self.refused(lambda a: a["heroes"][0].update(pet_level=1), "needs a pet")
        pet = TABLES.pets[0].name
        pets = self.roster.top_level("pets", pet)
        self.roster.validate_army({**ARMY, "heroes": [{**KING, "pet": pet, "pet_level": pets}]})
        self.refused(lambda a: a["heroes"][0].update(pet=pet, pet_level=pets + 1), f"integer in 1..{pets}")

    def test_gaps_name_what_an_army_leaves_out_of_a_full_one(self):
        caps = TABLES.caps
        self.assertEqual(
            self.roster.gaps(LOADOUTS["S"]),
            [
                f"1 of {caps.heroes} heroes",
                "Barbarian King wears 1 of 2 equipment",
                "Barbarian King has no pet",
                f"troops take 350 of {caps.camp} housing",
                f"spells take 10 of {caps.spells} housing",
                f"cc_troops take 40 of {caps.cc_troops} housing",
                f"cc_spells take 0 of {caps.cc_spells} housing",
            ],
        )
        self.assertIn("no siege machine", self.roster.gaps(ARMY))
        self.roster.validate_army(FULL_ARMY)
        self.assertEqual(self.roster.gaps(FULL_ARMY), [])


class ReadTest(unittest.TestCase):
    def setUp(self):
        self.rules = Rules(TABLES, EMPTY)

    def read(self, answer):
        return self.rules.play(answer, LOADOUTS)

    def repaired(self, answer, violations, actions=ANSWER["actions"]):
        """Assert ``answer`` plays ``actions`` with ``violations`` counted."""
        reading = self.read(answer)
        self.assertEqual(reading.violations, violations)
        self.assertEqual(reading.plan["actions"], actions)
        self.assertEqual(reading.legal, not violations)
        return reading

    def test_the_rules_count_exactly_the_kinds_violations_documents(self):
        deploy, hero, cast = ANSWER["actions"][0], ANSWER["actions"][2], ANSWER["actions"][4]
        late = {"tick": 1000}
        texts = ["{", json.dumps({"loadout": "Z", "actions": []}), json.dumps({"loadout": "A", "actions": []})]
        answers = [
            added({"type": "jump"}),
            changed(lambda a: a["actions"][0].update(tick=-5)),
            added(dict(deploy, spot=N_SPOTS, **late)),
            added(dict(deploy, troop="Golem", **late)),
            added(dict(deploy, count=99, **late)),
            added(*[dict(cast, tick=1000 + i) for i in range(5)]),
            added(dict(hero, **late)),
            changed(lambda a: a["actions"][4].update(x=47, y=21)),
            added(*[{"type": "deploy_recalled", "tick": 1000 + i, "spot": 0} for i in range(MAX_ACTIONS)]),
            {**ANSWER, "note": "hi"},
            {"loadout": "A", "actions": list(reversed(ANSWER["actions"]))},
        ]
        found = set()
        for reading in [*(self.rules.read(t, LOADOUTS) for t in texts), *(self.read(a) for a in answers)]:
            found |= reading.violations.keys()
        self.assertEqual(found, VIOLATIONS.keys())
        # A kind the rules count and VIOLATIONS does not describe stops the reading that counted it.
        with self.assertRaisesRegex(ValueError, r"violation kinds \['hero_mode'\] are not in VIOLATIONS"):
            Reading(None, None, {"hero_mode": 1}, 0)

    def test_an_answer_within_the_rules_plays_as_written(self):
        reading = self.rules.require_legal(ANSWER, LOADOUTS)
        self.assertEqual((reading.loadout, reading.violations, reading.written, reading.dropped), ("A", {}, 5, 0))
        self.assertTrue(reading.legal)
        self.assertEqual(reading.plan, {"army": ARMY, "actions": ANSWER["actions"]})
        self.assertEqual(self.rules.read("  " + dumps(ANSWER) + "\n", LOADOUTS), reading)

    def test_text_that_is_not_one_json_object_plays_nothing(self):
        for text in [
            "",
            "```json\n" + dumps(ANSWER) + "\n```",
            dumps(ANSWER) + " done",
            "[1, 2]",
            '{"loadout": "A", "loadout": "A"}',
            '{"loadout": NaN}',
            '{"loadout": ' + "1" * 5000 + "}",
            '{"loadout": ' + "[" * 100_000,
        ]:
            self.assertEqual(self.rules.read(text, LOADOUTS), Reading(None, None, {"unparseable": 1}, 0), text[:40])

    def test_parse_is_one_plain_json_object(self):
        self.assertEqual(parse('{"a": [1, 2.5]}'), {"a": [1, 2.5]})
        for text, words in [
            ("[1, 2]", "one JSON object"),
            ('{"a": {}, "a": {}}', "repeats a key"),
            ('{"a": NaN}', "not a number"),
            ('{"a": 1} x', "not one JSON object"),
        ]:
            with self.assertRaises(PlanError) as caught:
                parse(text)
            self.assertIn(words, str(caught.exception))

    def test_an_answer_naming_no_loadout_of_the_menu_plays_nothing(self):
        for edit in (lambda a: a.pop("loadout"), lambda a: a.update(loadout="B"), lambda a: a.update(loadout=1)):
            reading = self.read(changed(edit))
            self.assertEqual((reading.loadout, reading.plan, reading.violations), (None, None, {"loadout": 1}))
            self.assertEqual((reading.written, reading.dropped, reading.legal), (5, 5, False))

    def test_keys_the_format_does_not_hold_are_ignored(self):
        def edit(answer):
            answer["army"] = ARMY
            answer["actions"][2]["mode"] = "air"
            answer["actions"][0]["level"] = 3

        self.repaired(changed(edit), {"unknown_key": 3})

    def test_a_deploy_past_the_troops_left_is_cut_to_them(self):
        cut = copy.deepcopy(ANSWER["actions"])
        cut[1]["count"] = 13
        self.repaired(changed(lambda a: a["actions"][1].update(count=99)), {"count": 1}, cut)
        none_left = {"type": "deploy", "tick": 1000, "troop": "Dragon", "count": 1, "spot": 0}
        self.assertEqual(self.repaired(added(none_left), {"count": 1}).dropped, 1)

    def test_a_cast_with_none_of_the_spell_left_is_dropped(self):
        rage = ANSWER["actions"][4]
        five = [dict(rage, tick=900 + i) for i in range(5)]
        self.repaired(added(*five[1:], dict(rage, tick=1000)), {"spell": 1}, [*ANSWER["actions"][:4], *five])

    def test_a_unit_the_loadout_lacks_is_dropped(self):
        drop = {"tick": 1000, "spot": 0}
        for action in [
            {"type": "deploy", "troop": "Golem", "count": 1, **drop},
            {"type": "deploy_hero", "hero": "Archer Queen", **drop},
            {"type": "ability", "hero": "Archer Queen", "tick": 1000},
            {"type": "cast", "tick": 1000, "spell": "Freeze", "x": 20, "y": 20},
            {"type": "cast", "tick": 1000, "spell": "Rage", "source": "cc", "x": 20, "y": 20},
            {"type": "deploy_siege", **drop},
            {"type": "open_siege", "tick": 1000},
            {"type": "deploy_cc", **drop},
            {"type": "deploy_recalled", "troop": "Goblin King", **drop},
            {"type": "deploy_recalled", "troop": TABLES.heroes[0].fighter.name, **drop},
            {"type": "deploy_recalled", "troop": TABLES.sieges[0].name, **drop},
        ]:
            self.repaired(added(action), {"unit": 1})

    def test_a_drop_off_the_deploy_spots_is_dropped(self):
        last = len(ANSWER["actions"])
        siege = added({"type": "deploy_siege", "tick": 950, "spot": 0}, loadout="S")
        castle = added({"type": "deploy_cc", "tick": 950, "spot": 0}, loadout="C")
        recalled = added({"type": "deploy_recalled", "tick": 950, "spot": 0})
        drops = [(ANSWER, 0), (ANSWER, 2), (siege, last), (castle, last), (recalled, last)]
        self.assertEqual({answer["actions"][i]["type"] for answer, i in drops}, DROPS)
        for answer, i in drops:
            for spot in (0, N_SPOTS - 1):
                self.rules.require_legal(
                    changed(lambda a, i=i, s=spot: a["actions"][i].update(spot=s), answer), LOADOUTS
                )
            for spot in (-1, N_SPOTS, True, False, 1.0, "3", None, 1e308):
                reading = self.read(changed(lambda a, i=i, s=spot: a["actions"][i].update(spot=s), answer))
                self.assertEqual(reading.violations.get("spot"), 1, (i, spot))
            point = changed(
                lambda a, i=i: a["actions"][i].pop("spot") and a["actions"][i].update(x=-2.25, y=20.25), answer
            )
            self.assertEqual(self.read(point).violations.get("malformed"), 1)

    def test_a_tick_past_the_battle_is_dropped_and_one_before_it_plays_at_0(self):
        last = BATTLE_TICKS - 1
        self.rules.require_legal(changed(lambda a: a["actions"][4].update(tick=last)), LOADOUTS)
        self.repaired(changed(lambda a: a["actions"][4].update(tick=BATTLE_TICKS)), {"tick": 1}, ANSWER["actions"][:4])
        self.repaired(changed(lambda a: a["actions"][0].update(tick=-5)), {"tick": 1})

    def test_actions_play_in_time_order(self):
        written = list(reversed(ANSWER["actions"]))
        self.repaired({"loadout": "A", "actions": written}, {"unsorted": 1})
        first, second = (dict(ANSWER["actions"][0], count=n) for n in (1, 3))
        tied = [ANSWER["actions"][2], first, second]
        self.assertEqual(in_time_order(tied), ([first, second, ANSWER["actions"][2]], True))
        hero, ability = ANSWER["actions"][2], ANSWER["actions"][3]
        self.assertEqual(in_time_order([hero, ability]), ([hero, ability], False))
        # An ability with no tick written above its hero's deploy plays after it, so the answer is not as written.
        self.assertEqual(in_time_order([ability, hero]), ([hero, ability], True))
        self.assertEqual(in_time_order([ability, first]), ([first, ability], False))
        actions = ANSWER["actions"]
        self.repaired({"loadout": "A", "actions": [*actions[:2], ability, hero, *actions[4:]]}, {"unsorted": 1})

    def test_out_of_turn_actions_are_dropped(self):
        hero, ability = ANSWER["actions"][2], ANSWER["actions"][3]
        self.repaired(added(dict(hero, tick=1000)), {"sequence": 1})
        self.repaired(added(dict(ability, tick=1000)), {"sequence": 1})
        early = changed(lambda a: a["actions"][3].update(tick=100))
        played = [a for a in ANSWER["actions"] if a["type"] != "ability"]
        self.repaired(early, {"sequence": 1, "unsorted": 1}, played)
        siege = {"type": "deploy_siege", "tick": 950, "spot": 0}
        opened = {"type": "open_siege", "tick": 960}
        castle = {"type": "deploy_cc", "tick": 970, "spot": 0}
        for actions, played in [
            ([dict(opened, tick=945), siege], [siege]),
            ([siege, dict(siege, tick=955), opened], [siege, opened]),
            ([siege, opened, dict(opened, tick=965)], [siege, opened]),
            ([siege, castle], [siege]),
        ]:
            self.repaired(added(*actions, loadout="S"), {"sequence": 1}, [*ANSWER["actions"], *played])
        self.repaired(
            added(castle, dict(castle, tick=975), loadout="C"), {"sequence": 1}, [*ANSWER["actions"], castle]
        )

    def test_a_cast_off_the_map_is_dropped(self):
        self.rules.require_legal(changed(lambda a: a["actions"][4].update(x=21, y=21)), LOADOUTS)
        self.repaired(changed(lambda a: a["actions"][4].update(x=47, y=21)), {"point": 1}, ANSWER["actions"][:4])

    def test_malformed_actions_are_dropped(self):
        deploy, ability, cast = ANSWER["actions"][0], ANSWER["actions"][3], ANSWER["actions"][4]
        late = {"tick": 1000}
        last_ms = BATTLE_TICKS * TICK_MS - 1
        for action in [
            5,
            "deploy",
            {"type": "jump", **late},
            {"type": ["deploy"], **late},
            {k: v for k, v in deploy.items() if k != "count"},
            dict(deploy, troop=["Dragon"], **late),
            dict(deploy, tick=1.5),
            dict(deploy, tick=True),
            dict(deploy, count=0, **late),
            dict(deploy, count=True, **late),
            dict(cast, source="clan", **late),
            dict(cast, x=True, **late),
            dict(cast, y=1e308, **late),
            dict(cast, x=10**400, **late),
            dict(ability, when={"hp_below_pct": 100}),
            dict(ability, when={"soon": 1}),
            dict(ability, when={"hp_below_pct": 5, "percent_at_least": 5}),
            dict(ability, when={"after_deploy_ms": last_ms + 1}),
            {"type": "ability", "hero": "Barbarian King"},
            {"type": "deploy_recalled", "troop": "Dragon", "count": 0, "tick": 1000, "spot": 0},
        ]:
            self.repaired(added(action), {"malformed": 1})
        timed = changed(lambda a: a["actions"][3].update(when={"after_deploy_ms": last_ms}))
        self.rules.require_legal(timed, LOADOUTS)

    def test_recalled_troops_come_back_by_any_troop_name(self):
        back = {"type": "deploy_recalled", "tick": 1000, "spot": 0}
        camp = TABLES.caps.camp
        for action in (back, dict(back, troop="Dragon", count=6), dict(back, troop="Golem", count=camp)):
            self.rules.require_legal(added(action), LOADOUTS)
        for count in (camp + 1, 2**64, 10**20):
            recall = dict(back, troop="Dragon", count=count)
            self.repaired(added(recall), {"count": 1}, [*ANSWER["actions"], dict(recall, count=camp)])

    def test_actions_past_the_cap_are_dropped(self):
        recalled = [{"type": "deploy_recalled", "tick": 1000 + i, "spot": 0} for i in range(MAX_ACTIONS)]
        reading = self.read(added(*recalled))
        self.assertEqual(reading.violations, {"excess": len(ANSWER["actions"])})
        self.assertEqual(reading.plan["actions"], [*ANSWER["actions"], *recalled][:MAX_ACTIONS])

    def test_an_answer_with_no_action_left_plays_nothing(self):
        for edit, violations in [
            (lambda a: a.update(actions=[]), {"empty": 1}),
            (lambda a: a.update(actions=[{"type": "jump"}]), {"malformed": 1, "empty": 1}),
            (lambda a: a.update(actions="deploy"), {"malformed": 1, "empty": 1}),
            (lambda a: a.pop("actions"), {"malformed": 1, "empty": 1}),
        ]:
            reading = self.read(changed(edit))
            self.assertEqual((reading.loadout, reading.plan, reading.violations), ("A", None, violations))

    def test_require_legal_refuses_any_repair_even_a_note(self):
        for answer in (changed(lambda a: a.update(army=ARMY)), {"loadout": "A", "actions": ANSWER["actions"][::-1]}):
            with self.assertRaisesRegex(PlanError, "does not play as written"):
                self.rules.require_legal(answer, LOADOUTS)


class TallyTest(unittest.TestCase):
    def setUp(self):
        self.rules = Rules(TABLES, EMPTY)

    def ledger(self, army, *actions):
        reading = self.rules.require_legal({"loadout": "L", "actions": list(actions)}, {"L": army})
        lines = Rules.tally(reading).splitlines()
        self.assertEqual(lines[0], "loadout: L")
        return lines[1:]

    def test_a_tally_ledgers_the_actions_in_the_order_they_spend_the_army(self):
        def drop(tick, kind="deploy", **fields):
            return {"type": kind, "tick": tick, "spot": 0, **fields}

        def cast(tick, **fields):
            return {"type": "cast", "tick": tick, "x": 12.25, "y": 22.25, **fields}

        army = {
            "troops": {"Balloon": 10, "Dragon": 10, "Golem": 1},
            "spells": {"Rage": 2, "Freeze": 1},
            "cc_troops": {"Dragon": 1},
            "cc_spells": {"Freeze": 2},
            "siege": "Battle Blimp",
            "heroes": [{"name": "Barbarian King"}, {"name": "Archer Queen"}, {"name": "Minion Prince"}],
        }
        self.assertEqual(
            self.ledger(
                army,
                drop(0, troop="Balloon", count=4),
                drop(10, troop="Dragon", count=10),
                drop(20, troop="Balloon", count=2),
                drop(30, troop="Balloon", count=4),
                drop(40, "deploy_siege"),
                drop(45, "deploy_hero", hero="Archer Queen"),
                drop(50, "deploy_hero", hero="Barbarian King"),
                cast(60, spell="Rage"),
                cast(70, spell="Freeze", source="cc"),
                {"type": "open_siege", "tick": 80},
                {"type": "ability", "tick": 85, "hero": "Barbarian King"},
                {"type": "ability", "tick": 90, "hero": "Archer Queen"},
            ),
            [
                "deploys:",
                "- Balloon: 4+2+4 = 10 of 10",
                "- Dragon: 10 = 10 of 10",
                "- Golem: none = 0 of 1",
                "casts:",
                "- Rage: 1 of 2",
                "- Freeze (cc): 1 of 2",
                "- Freeze: 0 of 1",
                "heroes deployed: Archer Queen, Barbarian King = 2 of 3",
                "abilities used: Barbarian King, Archer Queen",
                "siege machine: deployed, opened",
                "clan castle: in the siege machine",
            ],
        )
        kept = self.ledger(army, drop(0, troop="Dragon", count=3), drop(5, "deploy_siege"))
        self.assertEqual(
            [kept[1], *kept[-4:]],
            [
                "- Dragon: 3 = 3 of 10",
                "heroes deployed: none = 0 of 3",
                "abilities used: none",
                "siege machine: deployed",
                "clan castle: in the siege machine",
            ],
        )
        self.assertEqual(
            self.ledger(army, drop(0, troop="Dragon", count=3))[-2:], ["siege machine: kept", "clan castle: kept"]
        )
        castle = {"troops": {"Dragon": 2}, "cc_troops": {"Dragon": 1}}
        self.assertEqual(
            self.ledger(castle, drop(0, troop="Dragon", count=2), drop(5, "deploy_cc")),
            [
                "deploys:",
                "- Dragon: 2 = 2 of 2",
                "casts:",
                "heroes deployed: none = 0 of 0",
                "abilities used: none",
                "siege machine: none",
                "clan castle: deployed",
            ],
        )
        self.assertEqual(
            self.ledger(castle, drop(0, troop="Dragon", count=1))[-2:], ["siege machine: none", "clan castle: kept"]
        )


class SpotsTest(unittest.TestCase):
    def test_rules_refuse_a_base_where_a_spot_is_not_a_drop_point(self):
        cannon = {"name": "one", "buildings": [{"defId": "cannon", "x": 20, "y": 20}]}
        w = TABLES.width("cannon")
        for x, legal in [(19, False), (18.99, True), (20 + w + 1 - 0.01, False), (20 + w + 1, True)]:
            points = [(-3, -3)] * (N_SPOTS - 1) + [(x, 20)]
            with mock.patch.object(plan_module, "spots", lambda tables, scouted, points=points: points):
                if legal:
                    self.assertEqual(Rules(TABLES, cannon).spots, points)
                else:
                    with self.assertRaisesRegex(ValueError, rf"spots \[{N_SPOTS - 1}\] of base 'one' are not legal"):
                        Rules(TABLES, cannon)

    def test_compiled_puts_each_drop_at_its_spots_point(self):
        rules = Rules(TABLES, scouted("heldout", 0, 3))
        siege = added(
            {"type": "deploy_siege", "tick": 950, "spot": 9},
            {"type": "open_siege", "tick": 960},
            {"type": "deploy_recalled", "tick": 970, "spot": N_SPOTS - 1, "troop": "Dragon", "count": 2},
            loadout="S",
        )
        castle = added({"type": "deploy_cc", "tick": 950, "spot": 30}, loadout="C")
        dropped = set()
        for answer in (siege, castle):
            plan = rules.require_legal(answer, LOADOUTS).plan
            before = copy.deepcopy(plan)
            played = rules.compiled(plan)
            self.assertEqual(plan, before)
            self.assertEqual(played["army"], LOADOUTS[answer["loadout"]])
            for action, out in zip(plan["actions"], played["actions"], strict=True):
                if "spot" in action:
                    dropped.add(action["type"])
                    rest = {k: v for k, v in action.items() if k != "spot"}
                    self.assertEqual(out, rest | dict(zip("xy", rules.spots[action["spot"]], strict=True)))
                else:
                    self.assertEqual(out, action)
        self.assertEqual(dropped, DROPS)


if __name__ == "__main__":
    unittest.main()
