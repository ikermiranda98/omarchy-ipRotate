import json
import pathlib
import re
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
CATALOGS = {
    "en": json.loads((ROOT / "i18n" / "en.json").read_text(encoding="utf-8")),
    "es": json.loads((ROOT / "i18n" / "es.json").read_text(encoding="utf-8")),
}


class CatalogTests(unittest.TestCase):
    def test_catalogs_parse_and_have_the_same_keys(self):
        self.assertEqual(sorted(CATALOGS["en"]), sorted(CATALOGS["es"]))
        for lang, catalog in CATALOGS.items():
            for key, value in catalog.items():
                if isinstance(value, dict):
                    self.assertEqual(sorted(value), ["one", "other"], f"{lang}:{key}")
                    for form in value.values():
                        self.assertIsInstance(form, str, f"{lang}:{key}")
                        self.assertTrue(form.strip(), f"{lang}:{key}")
                else:
                    self.assertIsInstance(value, str, f"{lang}:{key}")
                    self.assertTrue(value.strip(), f"{lang}:{key}")

    def test_every_literal_key_used_by_qml_exists(self):
        pattern = re.compile(r'strings\.(?:t|tn)\("([^"]+)"')
        used = set()
        for path in ROOT.glob("*.qml"):
            for match in pattern.finditer(path.read_text(encoding="utf-8")):
                used.add(match.group(1))
        self.assertTrue(used, "no translation keys found in QML")
        for lang, catalog in CATALOGS.items():
            missing = sorted(used - set(catalog))
            self.assertEqual(missing, [], f"{lang}.json is missing {missing}")

    def test_every_catalog_key_is_used_by_qml(self):
        pattern = re.compile(r'strings\.(?:t|tn)\("([^"]+)"')
        used = set()
        for path in ROOT.glob("*.qml"):
            used.update(pattern.findall(path.read_text(encoding="utf-8")))
        for lang, catalog in CATALOGS.items():
            unused = sorted(set(catalog) - used)
            self.assertEqual(unused, [], f"{lang}.json has unused keys {unused}")


if __name__ == "__main__":
    unittest.main()
