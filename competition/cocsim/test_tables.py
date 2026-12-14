import tempfile
import unittest
from pathlib import Path

from .tables import REPO, require_outside_repository


class OutsideRepositoryTest(unittest.TestCase):
    def test_a_path_in_any_checkout_is_refused(self):
        with self.assertRaisesRegex(SystemExit, "--out .* is inside the git checkout"):
            require_outside_repository(REPO / "competition" / "rows.jsonl", "--out")
        checkout = Path(tempfile.mkdtemp())
        (checkout / ".git").mkdir()
        with self.assertRaisesRegex(SystemExit, "inside the git checkout"):
            require_outside_repository(checkout / "new" / "rows.jsonl", "--out")

    def test_another_spelling_of_the_repository_is_refused(self):
        upper = Path(str(REPO).upper())
        if not upper.exists():
            self.skipTest("the file system tells letter case apart")
        with self.assertRaisesRegex(SystemExit, "inside the git checkout"):
            require_outside_repository(upper / "rows.jsonl", "--out")

    def test_a_path_outside_every_checkout_comes_back_resolved(self):
        folder = Path(tempfile.mkdtemp())
        self.assertEqual(
            require_outside_repository(folder / "a" / ".." / "r.json", "--out"), folder.resolve() / "r.json"
        )


if __name__ == "__main__":
    unittest.main()
