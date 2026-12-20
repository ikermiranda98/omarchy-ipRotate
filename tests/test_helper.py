import os
import pathlib
import sys
import tempfile
import unittest
from unittest import mock

ROOT = pathlib.Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "helper"))

import rotate_helper  # noqa: E402


class CleanTextTests(unittest.TestCase):
    def test_control_characters_and_whitespace_are_normalised(self):
        self.assertEqual(rotate_helper.clean_text("  hola\nmundo\t\x01 ", 40), "hola mundo")

    def test_text_is_truncated_and_non_strings_become_empty(self):
        self.assertEqual(rotate_helper.clean_text("abcdef", 4), "abcd")
        self.assertEqual(rotate_helper.clean_text(None, 4), "")
        self.assertEqual(rotate_helper.clean_text(12, 4), "")


class AppIdTests(unittest.TestCase):
    def test_desktop_ids_are_accepted(self):
        for value in ("google-chrome.desktop", "org.telegram.desktop", "folio.desktop"):
            self.assertTrue(rotate_helper.valid_app_id(value), value)

    def test_bad_ids_are_rejected(self):
        for value in (
            "", "app", "app.desktop ", " app.desktop", "../app.desktop",
            "dir/app.desktop", "app\ndesktop", "app\\desktop", None, 42,
        ):
            self.assertFalse(rotate_helper.valid_app_id(value), repr(value))


class ScriptDiscoveryTests(unittest.TestCase):
    def test_bundled_engine_is_found(self):
        bundled = ROOT / "helper" / "omarchy-rotate.sh"
        with mock.patch.dict(os.environ, {}, clear=False):
            os.environ.pop("OMARCHY_ROTATE_SCRIPT", None)
            self.assertEqual(pathlib.Path(rotate_helper.Runner().find_script()), bundled)

    def test_explicit_script_wins(self):
        with tempfile.NamedTemporaryFile("w", suffix=".sh", delete=False) as handle:
            handle.write("#!/bin/sh\n")
            explicit = handle.name
        try:
            self.assertEqual(rotate_helper.Runner(explicit).find_script(), explicit)
        finally:
            os.unlink(explicit)


if __name__ == "__main__":
    unittest.main()
