import tempfile
import unittest

from .environment import CocsimEnvironment
from .rows import (
    environment_rows,
    episode_context,
    pool_rows,
    scouted_training_base,
    set_rows,
    train_bases,
    training_rows,
)
from .tables import Tables, read_suite
from .test_environment import stub_cocsim
from .test_menu import write_menu

TABLES = Tables()
SUITE = read_suite(TABLES)
TRAIN_ROWS = len(SUITE["train"]["bases"]) * len(SUITE["train"]["symmetries"])


class RowsTest(unittest.TestCase):
    def test_training_rows_cover_the_split_before_repeating(self):
        rounds = [training_rows(SUITE, 100, 7, start=100 * k) for k in range(TRAIN_ROWS // 100)]
        drawn = [row for r in rounds for row in r]
        self.assertEqual(len(set(drawn)), len(drawn))
        self.assertTrue({base for base, _ in drawn} <= train_bases(SUITE))
        wrapped = training_rows(SUITE, 10, 7, start=TRAIN_ROWS - 5)
        self.assertEqual(wrapped[5:], training_rows(SUITE, 5, 7))
        self.assertEqual(training_rows(SUITE, 100, 7), rounds[0])
        self.assertNotEqual(training_rows(SUITE, 100, 8), rounds[0])

    def test_a_pool_draw_holds_every_training_base_once_at_a_symmetry_its_seed_draws(self):
        drawn = pool_rows(SUITE, 3)
        self.assertEqual(
            [base for base, _ in drawn], [f"{b['source']}/{b['slug']}.json" for b in SUITE["train"]["bases"]]
        )
        self.assertTrue({sym for _, sym in drawn} <= set(SUITE["train"]["symmetries"]))
        self.assertGreater(len({sym for _, sym in drawn}), 1)
        self.assertEqual(pool_rows(SUITE, 3), drawn)
        self.assertNotEqual(pool_rows(SUITE, 4), drawn)

    def test_no_eval_base_is_a_training_base(self):
        for name in SUITE["sets"]:
            self.assertFalse({base for base, _ in set_rows(SUITE, name)} & train_bases(SUITE), name)
        b = SUITE["sets"]["heldout"]["bases"][0]
        with self.assertRaisesRegex(ValueError, "not a training base"):
            scouted_training_base(TABLES, SUITE, f"{b['source']}/{b['slug']}.json", 0)
        with self.assertRaisesRegex(ValueError, "not a training base"):
            environment_rows(TABLES, SUITE, [*training_rows(SUITE, 2, 0), set_rows(SUITE, "heldout")[0]])
        base, _ = training_rows(SUITE, 1, 0)[0]
        with self.assertRaisesRegex(ValueError, "symmetry 8 is not one the suite trains on"):
            scouted_training_base(TABLES, SUITE, base, 8)

    def test_an_environment_row_resets_its_episode(self):
        with tempfile.TemporaryDirectory() as folder:
            env = CocsimEnvironment(cocsim=str(stub_cocsim()), menu=str(write_menu(folder)), battle_seeds=[0])
        drawn = training_rows(SUITE, 3, 0)
        rows = environment_rows(TABLES, SUITE, drawn)
        for row, (base, sym) in zip(rows, drawn, strict=True):
            context = {k: v for k, v in row.items() if k != "prompt"}
            self.assertEqual(context, episode_context(base, sym))
            ids, steps = env.reset([row["prompt"]], [context])
            env.cleanup(ids)
            self.assertEqual(steps[0].observation[-1]["content"], row["prompt"])


if __name__ == "__main__":
    unittest.main()
