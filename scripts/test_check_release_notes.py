# SPDX-License-Identifier: MIT
import unittest

import check_release_notes as notes

GOOD = """
mlxtop now finds an engine on any port. Two charts are easier to read.

### Highlights

**mlxtop finds the engine's port by itself.** An engine started on another
port used to be missed. A port you set in the config still wins.

### Fixed

- The summary names requests `#3`, like every other panel.

```sh
brew upgrade maximpri/tap/mlxtop; mlxtop --version
```
""".splitlines()


class ReleaseNotesTest(unittest.TestCase):
    def test_notes_written_to_the_policy_pass(self):
        self.assertEqual(notes.problems("3.7.1", GOOD), [])

    def test_a_section_must_open_with_a_summary(self):
        found = notes.problems("3.7.1", ["", "### Highlights", "", "- A change."])
        self.assertTrue(any("summary" in problem for problem in found), found)
        found = notes.problems("3.7.1", ["", "- A change."])
        self.assertTrue(any("summary" in problem for problem in found), found)

    def test_long_sentences_semicolons_and_big_items_are_named(self):
        long = "The port " + "is read again and " * 12 + "kept."
        found = notes.problems("3.7.1", ["Summary here.", "", f"- {long}"])
        self.assertTrue(any("sentence" in problem for problem in found), found)
        found = notes.problems("3.7.1", ["Summary here.", "", "- It reads it; it keeps it."])
        self.assertTrue(any("semicolon" in problem for problem in found), found)
        six = "- " + " ".join(["It reads the port."] * 6)
        found = notes.problems("3.7.1", ["Summary here.", "", six])
        self.assertTrue(any("6 sentences" in problem for problem in found), found)

    def test_code_is_not_prose(self):
        # A semicolon in a code span or block is code; a span is one word.
        body = ["Summary here.", "", "- Run `a; b; c` to see it."]
        self.assertEqual(notes.problems("3.7.1", body), [])
        self.assertEqual(len(notes.words("Run `mlxtop update --rc` now")), 3)

    def test_work_a_user_never_sees_has_no_heading(self):
        found = notes.problems("3.7.1", ["Summary here.", "", "### Tests", "", "- A test."])
        self.assertTrue(any('"Tests"' in problem for problem in found), found)

    def test_a_patch_release_fits_a_screen_and_a_larger_one_two(self):
        body = ["Summary here.", ""] + ["- " + "word " * 50 + "end."] * 10
        self.assertTrue(any("at most 450" in p for p in notes.problems("3.7.1", body)))
        self.assertTrue(any("at most 450" in p for p in notes.problems("3.8.0-rc.2", body)))
        self.assertFalse(any("at most" in p and "words;" in p and "release" in p
                             for p in notes.problems("3.8.0", body)))

    def test_a_section_is_found_by_version_or_as_the_newest(self):
        text = "# Changelog\n\n## 3.7.1 — 2026-12-11\n\nNew.\n\n## 3.7.0 — 2026-12-07\n\nOld.\n"
        self.assertEqual(notes.section(text), ("3.7.1", ["", "New.", ""]))
        self.assertEqual(notes.section(text, "3.7.0"), ("3.7.0", ["", "Old."]))
        with self.assertRaises(ValueError):
            notes.section(text, "9.9.9")

    def test_the_newest_changelog_section_follows_the_policy(self):
        version, body = notes.section(notes.CHANGELOG.read_text())
        self.assertEqual(notes.problems(version, body), [], version)


if __name__ == "__main__":
    unittest.main()
