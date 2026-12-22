import json
import pathlib
import re
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
MANIFEST = json.loads((ROOT / "manifest.json").read_text(encoding="utf-8"))


class ManifestTests(unittest.TestCase):
    def test_manifest_describes_the_bar_widget(self):
        self.assertEqual(MANIFEST["schemaVersion"], 1)
        self.assertEqual(MANIFEST["id"], "omarchy-iprotate")
        self.assertEqual(MANIFEST["name"], "ipRotate")
        self.assertRegex(MANIFEST["version"], r"^\d+\.\d+\.\d+$")
        self.assertEqual(
            MANIFEST["homepage"],
            "https://github.com/ikermiranda98/omarchy-iprotate",
        )
        self.assertIn("bar-widget", MANIFEST["kinds"])
        entry = MANIFEST["entryPoints"]["barWidget"]
        self.assertEqual(entry, "BarWidget.qml")
        self.assertTrue((ROOT / entry).is_file())
        self.assertEqual(MANIFEST["barWidget"]["displayName"], "ipRotate")
        self.assertEqual(MANIFEST["barWidget"]["category"], "Network")


class LayoutTests(unittest.TestCase):
    def test_required_plugin_files_exist_and_are_executable(self):
        for path in (
            "Backend.qml", "BarWidget.qml", "Controls.qml", "TopPill.qml",
            "helper/rotate_helper.py", "helper/omarchy-iprotate.sh",
            "i18n/en.json", "i18n/es.json", "install.sh",
            "packaging/omarchy-iprotate.desktop", "packaging/omarchy-iprotate.svg",
            "README.md", "LICENSE", "NOTICE",
        ):
            self.assertTrue((ROOT / path).is_file(), path)
        for path in ("helper/rotate_helper.py", "helper/omarchy-iprotate.sh", "install.sh"):
            self.assertTrue((ROOT / path).stat().st_mode & 0o111, path)

    def test_disconnected_icon_uses_a_breathing_ring_around_the_planet(self):
        qml = (ROOT / "BarWidget.qml").read_text(encoding="utf-8")
        self.assertNotIn('"󰇨"', qml)
        self.assertIn('readonly property string barGlyph: "󰇧"', qml)
        self.assertIn("readonly property color planetColor: barForeground", qml)
        self.assertIn("ringVisible", qml)
        self.assertIn("ringBreathAnimation", qml)
        self.assertIn("ringEraseAnimation", qml)
        self.assertIn("ringArcStart", qml)
        self.assertIn("disconnectedOrbitFront", qml)
        self.assertIn("disconnectedOrbitBack", qml)
        self.assertIn("radiusX: root.orbitRx", qml)
        self.assertIn("radiusY: root.orbitRy", qml)
        self.assertNotIn("faultSpots", qml)
        self.assertNotIn("faultBlinkTimer", qml)

    def test_connected_state_always_shows_the_green_parked_dot(self):
        qml = (ROOT / "BarWidget.qml").read_text(encoding="utf-8")
        self.assertIn("defaultParkedSpot", qml)
        self.assertIn("readonly property bool parkedDotVisible: (!statusLoaded || connected)", qml)
        self.assertIn("root.hasImpactPoint\n        ? root.impactPointX", qml)
        self.assertIn("root.defaultParkedSpot[0] * root.planetRadius", qml)
        self.assertIn("root.defaultParkedSpot[1] * root.planetRadius", qml)

    def test_turn_off_animates_dot_back_to_orbit_and_draws_ring(self):
        qml = (ROOT / "BarWidget.qml").read_text(encoding="utf-8")
        self.assertIn("turnOffReturnAnimation", qml)
        self.assertIn("turnOffLapAnimation", qml)
        self.assertIn("startTurnOffAnimation", qml)
        self.assertIn("turnOffReturnPoint", qml)
        self.assertIn("drawFront2Sweep", qml)
        self.assertIn("turnOffDotColor", qml)
        self.assertIn('busyAction !== "off"', qml)

    def test_launcher_entry_opens_the_widget(self):
        entry = (ROOT / "packaging" / "omarchy-iprotate.desktop").read_text(encoding="utf-8")
        self.assertIn("Name=ipRotate", entry)
        self.assertIn("Exec=omarchy-shell omarchy-iprotate toggle", entry)
        self.assertIn("Icon=omarchy-iprotate", entry)

    def test_readme_has_the_one_command_install(self):
        readme = (ROOT / "README.md").read_text(encoding="utf-8")
        self.assertIn(
            "curl -fsSL https://raw.githubusercontent.com/ikermiranda98/"
            "omarchy-iprotate/main/install.sh | bash",
            readme,
        )

    def test_readme_lists_prerequisites_and_alternatives(self):
        readme = (ROOT / "README.md").read_text(encoding="utf-8")
        self.assertIn("for c in curl bash jq git python3 omarchy; do", readme)
        self.assertIn("sudo pacman -S --needed curl jq git python3", readme)
        self.assertIn("bash <(wget -qO- https://raw.githubusercontent.com/", readme)
        self.assertIn("interactive terminal", readme)


if __name__ == "__main__":
    unittest.main()
