import io
import json
import os
import pathlib
import subprocess
import sys
import tempfile
import unittest
from contextlib import redirect_stdout
from unittest import mock

ROOT = pathlib.Path(__file__).resolve().parents[1]
ENGINE = ROOT / "helper" / "omarchy-iprotate.sh"
sys.path.insert(0, str(ROOT / "helper"))

import rotate_helper  # noqa: E402


def engine_prefix() -> str:
    text = ENGINE.read_text(encoding="utf-8")
    marker = "# ------------------------------------------------------------------ modos"
    index = text.index(marker)
    return text[:index]


class EngineCase(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.tmp = pathlib.Path(self._tmp.name)
        for name in ("home", "config", "state", "data", "share", "run"):
            (self.tmp / name).mkdir()
        self.prefix = self.tmp / "engine-functions.sh"
        self.prefix.write_text(engine_prefix(), encoding="utf-8")
        self.env = os.environ.copy()
        self.env.update({
            "HOME": str(self.tmp / "home"),
            "XDG_CONFIG_HOME": str(self.tmp / "config"),
            "XDG_STATE_HOME": str(self.tmp / "state"),
            "XDG_DATA_HOME": str(self.tmp / "data"),
            "XDG_DATA_DIRS": str(self.tmp / "share"),
            "XDG_RUNTIME_DIR": str(self.tmp / "run"),
            "WARP_ROTATE_ALLOW_NON_ARCH": "1",
            "WARP_ROTATE_NO_TTY": "1",
        })
        self.env.pop("OMARCHY_LANGUAGE_FILE", None)
        self.env.pop("LANGUAGE", None)
        self.env.pop("LC_ALL", None)
        self.env.pop("LC_MESSAGES", None)
        self.env.pop("LANG", None)

    def tearDown(self):
        self._tmp.cleanup()

    def bash(self, code: str, extra_env=None, check=True):
        env = dict(self.env)
        if extra_env:
            env.update(extra_env)
        proc = subprocess.run(
            ["bash", "-c", 'prefix="$1"; shift; source "$prefix"; ' + code, "bash", str(self.prefix)],
            env=env,
            text=True,
            capture_output=True,
        )
        if check and proc.returncode != 0:
            self.fail(
                f"bash failed ({proc.returncode})\ncode:\n{code}\n"
                f"stdout:\n{proc.stdout}\nstderr:\n{proc.stderr}"
            )
        return proc

    def engine(self, args, extra_env=None, check=True):
        env = dict(self.env)
        if extra_env:
            env.update(extra_env)
        proc = subprocess.run(
            [str(ENGINE), *args],
            env=env,
            text=True,
            capture_output=True,
        )
        if check and proc.returncode != 0:
            self.fail(
                f"engine failed ({proc.returncode})\nargs: {args}\n"
                f"stdout:\n{proc.stdout}\nstderr:\n{proc.stderr}"
            )
        return proc

    def write(self, relative: str, content: str) -> pathlib.Path:
        path = self.tmp / relative
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(content, encoding="utf-8")
        return path


class HistoryTests(EngineCase):
    def test_rotation_history_parses_newest_first_and_extracts_egress(self):
        self.write(
            "state/omarchy-iprotate/history.log",
            "\n".join([
                "[2026-12-19 10:00:00] on ",
                "[2026-12-19 10:01:00] ok nivel=2 eg=2001:db8::1->2001:db8::2",
                "[2026-12-19 10:02:00] chrome-bypass on",
                "[2026-12-19 10:03:00] fail eg=2001:db8::2",
                "[2026-12-19 10:04:00] ok nivel=1 eg=::1->::2",
                "[2026-12-19 10:05:00] fail",
                "[2026-12-19 10:06:00] ok nivel=3 eg=::3->::4",
            ]) + "\n",
        )
        proc = self.bash(
            "rotation_history_json",
            {"WARP_HISTORY_MAX": "4"},
        )
        items = json.loads(proc.stdout)
        self.assertEqual(len(items), 4)
        self.assertEqual([x["time"] for x in items], [
            "2026-12-19 10:06:00",
            "2026-12-19 10:05:00",
            "2026-12-19 10:04:00",
            "2026-12-19 10:03:00",
        ])
        newest = items[0]
        self.assertTrue(newest["ok"])
        self.assertEqual(newest["level"], 3)
        self.assertEqual(newest["from"], "::3")
        self.assertEqual(newest["to"], "::4")
        self.assertIn("eg=::3->::4", newest["detail"])
        self.assertGreater(newest["at"], 0)

        failed_empty = items[1]
        self.assertFalse(failed_empty["ok"])
        self.assertEqual(failed_empty["level"], 0)
        self.assertEqual(failed_empty["from"], "")
        self.assertEqual(failed_empty["to"], "")
        self.assertEqual(failed_empty["detail"], "")

        failed_old = items[3]
        self.assertFalse(failed_old["ok"])
        self.assertEqual(failed_old["from"], "2001:db8::2")
        self.assertEqual(failed_old["to"], "")

    def test_rotation_history_empty_and_limit(self):
        self.assertEqual(json.loads(self.bash("rotation_history_json").stdout), [])
        lines = [
            f"[2026-12-19 10:{i:02d}:00] ok nivel=1 eg=::1->::{i}" for i in range(25)
        ]
        self.write("state/omarchy-iprotate/history.log", "\n".join(lines) + "\n")
        default = json.loads(self.bash("rotation_history_json").stdout)
        self.assertEqual(len(default), 6)
        self.assertEqual(default[0]["time"], "2026-12-19 10:24:00")
        capped = json.loads(
            self.bash("rotation_history_json", {"WARP_HISTORY_MAX": "99"}).stdout
        )
        self.assertEqual(len(capped), 20)
        self.assertEqual(capped[0]["time"], "2026-12-19 10:24:00")


class LanguageTests(EngineCase):
    def test_language_candidates_prefer_omarchy_language_file(self):
        lang = self.write("config/omarchy/language", "es_ES.UTF-8\n")
        out = self.bash(
            "desktop_language_candidates",
            {"OMARCHY_LANGUAGE_FILE": str(lang)},
        ).stdout
        self.assertEqual(out, "es_ES|es")
        plain = self.write("plain-lang", "es\n")
        out = self.bash(
            "desktop_language_candidates",
            {"OMARCHY_LANGUAGE_FILE": str(plain)},
        ).stdout
        self.assertEqual(out, "es")

    def test_language_candidates_fall_back_to_locale_env(self):
        empty = self.write("empty-lang", "")
        out = self.bash(
            "desktop_language_candidates",
            {
                "OMARCHY_LANGUAGE_FILE": str(empty),
                "LANGUAGE": "fr_FR:es_MX",
                "LANG": "en_US.UTF-8",
            },
        ).stdout
        self.assertEqual(out, "fr_FR|fr|es_MX|es|en_US|en")

    def test_list_apps_localizes_names_comments_and_classifies_browsers(self):
        apps = self.tmp / "share" / "applications"
        self.write(
            "share/applications/academia.desktop",
            "[Desktop Entry]\n"
            "Type=Application\n"
            "Name=Academy\n"
            "Name[es]=Academia\n"
            "Name[es_ES]=Academia ES\n"
            "Comment=Learn things\n"
            "Comment[es]=Aprende cosas\n"
            "Comment[es_ES]=Aprende cosas ES\n"
            "Exec=/bin/true %U\n"
            "Icon=academia-icon\n",
        )
        self.write(
            "share/applications/firefox.desktop",
            "[Desktop Entry]\n"
            "Type=Application\n"
            "Name=Firefox\n"
            "Comment=Web Browser\n"
            "Exec=firefox %u\n"
            "Icon=firefox\n",
        )
        self.write(
            "share/applications/brave.desktop",
            "[Desktop Entry]\n"
            "Type=Application\n"
            "Name=Brave\n"
            "Exec=/usr/bin/brave %U\n"
            "Icon=brave\n",
        )
        self.write(
            "share/applications/flatpak-chromium.desktop",
            "[Desktop Entry]\n"
            "Type=Application\n"
            "Name=Chromium Flatpak\n"
            "Exec=/usr/bin/flatpak run --branch=stable --arch=x86_64 "
            "--command=chromium --file-forwarding org.chromium.Chromium @@u %U @@\n"
            "Icon=org.chromium.Chromium\n",
        )
        for name in ("google-chrome.desktop", "com.google.Chrome.desktop"):
            self.write(
                f"share/applications/{name}",
                "[Desktop Entry]\n"
                "Type=Application\n"
                "Name=Google Chrome\n"
                "Exec=/opt/google/chrome/google-chrome %U\n"
                "Icon=google-chrome\n",
            )

        plugin_dir = self.tmp / "config" / "omarchy" / "plugins" / "acme.example"
        plugin_dir.mkdir(parents=True)
        (plugin_dir / "manifest.json").write_text(json.dumps({
            "schemaVersion": 1,
            "id": "acme.example",
            "name": "Plugin Acme",
            "description": "Descripción plugin",
        }), encoding="utf-8")
        self.write(
            "config/systemd/user/acme-example.service",
            "[Service]\n"
            f"ExecStart=/bin/sh -c 'echo {plugin_dir}'\n",
        )

        state = self.tmp / "state" / "omarchy-iprotate"
        state.mkdir(parents=True)
        (state / "chrome-bypass").write_text("on\n", encoding="utf-8")
        (state / "excluded-apps").write_text("brave.desktop\n", encoding="utf-8")
        (state / "excluded-plugins").write_text("acme.example\n", encoding="utf-8")
        lang = self.write("lang-es", "es_ES.UTF-8\n")

        proc = self.engine(
            ["--list-apps-json"],
            {"OMARCHY_LANGUAGE_FILE": str(lang)},
        )
        data = json.loads(proc.stdout)
        by_id = {entry["id"]: entry for entry in data}

        self.assertEqual(set(by_id), {
            "academia.desktop", "firefox.desktop", "brave.desktop",
            "flatpak-chromium.desktop", "google-chrome.desktop",
            "com.google.Chrome.desktop", "acme.example",
        })

        academia = by_id["academia.desktop"]
        self.assertEqual(academia["kind"], "app")
        self.assertEqual(academia["name"], "Academia ES")
        self.assertEqual(academia["comment"], "Aprende cosas ES")
        self.assertEqual(academia["icon"], "academia-icon")
        self.assertEqual(academia["browser"], "")
        self.assertFalse(academia["excluded"])

        firefox = by_id["firefox.desktop"]
        self.assertEqual(firefox["browser"], "")
        self.assertFalse(firefox["chrome"])

        brave = by_id["brave.desktop"]
        self.assertEqual(brave["browser"], "brave-stable")
        self.assertTrue(brave["chrome"])
        self.assertTrue(brave["excluded"])

        flatpak = by_id["flatpak-chromium.desktop"]
        self.assertEqual(flatpak["browser"], "chromium-stable")
        self.assertTrue(flatpak["chrome"])
        self.assertFalse(flatpak["excluded"])

        for chrome_id in ("google-chrome.desktop", "com.google.Chrome.desktop"):
            chrome = by_id[chrome_id]
            self.assertEqual(chrome["browser"], "chrome-stable")
            self.assertTrue(chrome["chrome"])
            self.assertTrue(chrome["excluded"])

        plugin = by_id["acme.example"]
        self.assertEqual(plugin["kind"], "plugin")
        self.assertEqual(plugin["name"], "Plugin Acme")
        self.assertEqual(plugin["comment"], "Descripción plugin")
        self.assertEqual(plugin["icon"], "application-x-addon")
        self.assertEqual(plugin["browser"], "")
        self.assertTrue(plugin["excluded"])

        # Fall back to LANG when the language file is empty.
        empty_lang = self.write("empty-lang", "")
        proc = self.engine(
            ["--list-apps-json"],
            {"OMARCHY_LANGUAGE_FILE": str(empty_lang), "LANG": "es_ES.UTF-8"},
        )
        by_id = {entry["id"]: entry for entry in json.loads(proc.stdout)}
        self.assertEqual(by_id["academia.desktop"]["name"], "Academia ES")
        self.assertEqual(by_id["academia.desktop"]["comment"], "Aprende cosas ES")


class BrowserTests(EngineCase):
    def test_browser_ids_commands_flatpaks_and_scopes(self):
        ids = {
            "google-chrome.desktop": "chrome-stable",
            "com.google.Chrome.beta.desktop": "chrome-beta",
            "google-chrome-unstable.desktop": "chrome-dev",
            "google-chrome-canary.desktop": "chrome-canary",
            "org.chromium.Chromium.desktop": "chromium-stable",
            "chromium-beta.desktop": "chromium-beta",
            "brave-browser.desktop": "brave-stable",
            "com.brave.Browser.nightly.desktop": "brave-nightly",
            "microsoft-edge-dev.desktop": "edge-dev",
            "vivaldi-snapshot.desktop": "vivaldi-snapshot",
            "opera-developer.desktop": "opera-developer",
        }
        for desktop_id, expected in ids.items():
            out = self.bash(
                f'chromium_browser_family_for_id {json.dumps(desktop_id)}'
            ).stdout.strip()
            self.assertEqual(out, expected, desktop_id)

        commands = {
            "google-chrome-stable": "chrome-stable",
            "/opt/google/chrome-beta/chrome": "chrome-beta",
            "/opt/google/chrome-unstable/chrome": "chrome-dev",
            "chromium-browser": "chromium-stable",
            "brave-browser-nightly": "brave-nightly",
            "/opt/microsoft/msedge-canary/msedge": "edge-canary",
            "vivaldi-snapshot": "vivaldi-snapshot",
            "opera-developer": "opera-developer",
        }
        for command, expected in commands.items():
            out = self.bash(
                f'chromium_browser_family_for_command {json.dumps(command)}'
            ).stdout.strip()
            self.assertEqual(out, expected, command)
        proc = self.bash("chromium_browser_family_for_command firefox", check=False)
        self.assertNotEqual(proc.returncode, 0)

        flatpaks = {
            "com.google.Chrome": "chrome-stable",
            "com.google.Chrome.beta": "chrome-beta",
            "org.chromium.Chromium": "chromium-stable",
            "io.github.ungoogled_software.ungoogled_chromium": "chromium-stable",
            "com.brave.Browser": "brave-stable",
            "com.microsoft.Edge.canary": "edge-canary",
            "com.vivaldi.Vivaldi.snapshot": "vivaldi-snapshot",
            "com.opera.Opera.developer": "opera-developer",
        }
        for flatpak_id, expected in flatpaks.items():
            out = self.bash(
                f'chromium_browser_family_for_flatpak_id {json.dumps(flatpak_id)}'
            ).stdout.strip()
            self.assertEqual(out, expected, flatpak_id)

        scopes = {
            "chrome-stable": "app-com.google.Chrome",
            "chrome-beta": "app-com.google.Chrome.beta",
            "chromium-stable": "app-org.chromium.Chromium",
            "brave-nightly": "app-com.brave.Browser.nightly",
            "edge-canary": "app-com.microsoft.Edge.canary",
            "opera-developer": "app-com.opera.Opera.developer",
            "vivaldi-snapshot": "app-com.vivaldi.Vivaldi.snapshot",
        }
        for family, expected in scopes.items():
            out = self.bash(
                f'browser_scope_prefix_for_family {json.dumps(family)}'
            ).stdout.strip()
            self.assertEqual(out, expected, family)

    def test_flatpak_process_detection_uses_environ_id(self):
        env = dict(os.environ)
        env["FLATPAK_ID"] = "com.brave.Browser"
        proc = subprocess.Popen(["sleep", "5"], env=env)
        try:
            family = self.bash(f"browser_process_family {proc.pid}").stdout.strip()
            self.assertEqual(family, "brave-stable")
            matched = self.bash(
                "APP_FLATPAK_ID=com.brave.Browser; "
                f'if pid_matches_app ignored {proc.pid}; then echo match; else echo no; fi'
            ).stdout.strip()
            self.assertEqual(matched, "match")
            other = self.bash(
                "APP_FLATPAK_ID=org.chromium.Chromium; "
                f'if pid_matches_app ignored {proc.pid}; then echo match; else echo no; fi'
            ).stdout.strip()
            self.assertEqual(other, "no")
        finally:
            proc.terminate()
            proc.wait(timeout=5)

    def test_desktop_exec_parsing_wrapping_and_needles(self):
        brave = self.write(
            "share/applications/brave.desktop",
            "[Desktop Entry]\n"
            "Type=Application\n"
            "Name=Brave\n"
            "Exec=env FOO=bar /usr/bin/brave --profile-directory=Default %U\n",
        )
        out = self.bash(
            f'desktop_launch_prefix {json.dumps(str(brave))}; '
            'printf "cmd=%s\\n" "$DESKTOP_COMMAND"; '
            'printf "prefix=%s\\n" "${DESKTOP_PREFIX[*]}"; '
            f'family="$(chromium_browser_family_for_desktop brave.desktop {json.dumps(str(brave))})"; '
            'printf "family=%s\\n" "$family"; '
            f'desktop_wrap_content {json.dumps(str(brave))} "$family"'
        ).stdout
        lines = out.splitlines()
        self.assertEqual(lines[0], "cmd=/usr/bin/brave")
        self.assertEqual(lines[1], "prefix=env FOO=bar /usr/bin/brave")
        self.assertEqual(lines[2], "family=brave-stable")
        self.assertEqual(lines[3], "# Managed by omarchy-iprotate: warp-bypass")
        self.assertIn(
            "Exec=" + str(self.tmp / "data" / "omarchy-iprotate" / "warp-bypass-browser")
            + " app-com.brave.Browser -- env FOO=bar /usr/bin/brave --profile-directory=Default %U",
            out,
        )

        flatpak = self.write(
            "share/applications/flatpak-chromium.desktop",
            "[Desktop Entry]\n"
            "Type=Application\n"
            "Name=Chromium\n"
            "Exec=/usr/bin/flatpak run --branch=stable --arch=x86_64 "
            "--command=chromium --file-forwarding org.chromium.Chromium @@u %U @@\n",
        )
        out = self.bash(
            f'desktop_flatpak_app_id {json.dumps(str(flatpak))}; '
            f'family="$(chromium_browser_family_for_desktop flatpak-chromium.desktop {json.dumps(str(flatpak))})"; '
            'printf "family=%s\\n" "$family"; '
            "app_needles flatpak-chromium.desktop; "
            'printf "flatpak=%s\\n" "$APP_FLATPAK_ID"; '
            'printf "needle=%s\\n" "${APP_MATCH_NEEDLES[@]}"'
        ).stdout
        lines = out.splitlines()
        self.assertEqual(lines[0], "org.chromium.Chromium")
        self.assertEqual(lines[1], "family=chromium-stable")
        self.assertIn("flatpak=org.chromium.Chromium", lines)
        self.assertIn("needle=org.chromium.Chromium", lines)
        self.assertIn("needle=/usr/lib/chromium/chromium", lines)

        out = self.bash(
            'ensure_app_wrapper; '
            'printf "%s\\n" "$APPS_WRAPPER"; printf "%s\\n" "$APPS_BROWSER_WRAPPER"'
        ).stdout.splitlines()
        wrapper = pathlib.Path(out[0])
        browser_wrapper = pathlib.Path(out[1])
        self.assertTrue(wrapper.is_file() and wrapper.stat().st_mode & 0o111)
        self.assertTrue(browser_wrapper.is_file() and browser_wrapper.stat().st_mode & 0o111)
        self.assertIn("warp-bypass-$$", wrapper.read_text(encoding="utf-8"))
        browser_text = browser_wrapper.read_text(encoding="utf-8")
        self.assertIn('--unit="${prefix}-$$"', browser_text)
        self.assertIn('case "$prefix" in', browser_text)
        self.assertIn("--slice=chromebypass.slice", browser_text)


class PluginTests(EngineCase):
    def make_plugin(self, plugin_id="acme.example", unit="acme-example.service"):
        plugin_dir = self.tmp / "config" / "omarchy" / "plugins" / plugin_id
        plugin_dir.mkdir(parents=True)
        (plugin_dir / "manifest.json").write_text(json.dumps({
            "schemaVersion": 1,
            "id": plugin_id,
            "name": "Plugin Acme",
            "description": "Servicio de prueba",
        }), encoding="utf-8")
        self.write(
            f"config/systemd/user/{unit}",
            "[Unit]\nDescription=Acme test\n"
            "[Service]\nExecStart=/bin/true\n"
            f"WorkingDirectory={plugin_dir}\n",
        )
        return plugin_dir

    def test_needles_dropin_and_state_helpers(self):
        plugin_dir = self.make_plugin()
        out = self.bash(
            "plugin_needles acme.example\n"
            'printf "units=%s\\n" "${PLUGIN_UNITS[*]}"\n'
            "plugin_dropin_content acme.example\n"
            "printf '%s\\n' '---'\n"
            "plugin_dropin_write acme.example acme-example.service\n"
            'cat "$PLUGIN_UNIT_DIR/acme-example.service.d/10-iprotate-bypass.conf"\n'
            "plugin_state_add acme.example\n"
            "plugin_state_add acme.example\n"
            "plugin_state_list\n"
            'test -d "$PLUGIN_UNIT_DIR/acme-example.service.d" && echo dir-present\n'
        ).stdout
        lines = out.splitlines()
        self.assertEqual(lines[0], "units=acme-example.service")
        self.assertIn("Managed by omarchy-iprotate: plugin bypass", lines[1])
        self.assertEqual(lines[2], "# plugin: acme.example")
        self.assertEqual(lines[3], "[Service]")
        self.assertEqual(lines[4], "Slice=chromebypass.slice")
        self.assertEqual(lines[5], "---")
        self.assertEqual(lines[6:10], lines[1:5])
        self.assertEqual(lines[10], "acme.example")
        self.assertEqual(lines[11], "dir-present")
        self.assertTrue(plugin_dir.is_dir())

        # Removing the drop-in cleans up the empty directory and state.
        out = self.bash(
            "plugin_dropin_remove_unit acme-example.service\n"
            "plugin_state_remove acme.example\n"
            'test ! -e "$PLUGIN_UNIT_DIR/acme-example.service.d/10-iprotate-bypass.conf" && echo removed\n'
            'test ! -d "$PLUGIN_UNIT_DIR/acme-example.service.d" && echo dir-removed\n'
            "plugin_state_list\n"
            "printf 'end\\n'\n"
        ).stdout
        self.assertEqual(out.splitlines(), ["removed", "dir-removed", "end"])

    def test_dropin_refuses_to_overwrite_foreign_file(self):
        self.make_plugin()
        self.write(
            "config/systemd/user/acme-example.service.d/10-iprotate-bypass.conf",
            "# user-owned\n[Service]\nSlice=other.slice\n",
        )
        out = self.bash(
            "if plugin_dropin_write acme.example acme-example.service; then echo ok; else echo refused; fi\n"
            'cat "$PLUGIN_UNIT_DIR/acme-example.service.d/10-iprotate-bypass.conf"'
        ).stdout
        self.assertIn("refused", out)
        self.assertIn("user-owned", out)
        self.assertIn("Slice=other.slice", out)

    def test_exclude_and_include_toggle_dropin_state_and_migration(self):
        self.make_plugin()
        out = self.bash(
            "systemctl(){ return 0; }\n"
            "bypass_master_on(){ return 0; }\n"
            "bypass_master_off(){ return 0; }\n"
            "bypass_desired_on(){ return 1; }\n"
            "migrate_plugin_pids(){ printf 'migrate:%s:%s\\n' \"$1\" \"$2\"; APP_MIGRATED=1; APP_RESTORED=1; }\n"
            "log_event(){ printf 'log:%s:%s\\n' \"$1\" \"$2\"; }\n"
            "plugin_exclude acme.example || exit 3\n"
            'test -f "$PLUGIN_UNIT_DIR/acme-example.service.d/10-iprotate-bypass.conf" && echo dropin-on\n'
            "plugin_state_list\n"
            "plugin_include acme.example || exit 4\n"
            'test ! -e "$PLUGIN_UNIT_DIR/acme-example.service.d/10-iprotate-bypass.conf" && echo dropin-off\n'
            "plugin_state_list\n"
            "printf 'end\\n'\n"
        ).stdout.splitlines()
        self.assertIn("migrate:acme.example:in", out)
        self.assertIn("dropin-on", out)
        self.assertEqual(out[out.index("dropin-on") + 1], "acme.example")
        self.assertIn("migrate:acme.example:out", out)
        self.assertIn("dropin-off", out)
        end = out.index("end")
        self.assertEqual(out[end - 1], "dropin-off")


class HelperValidationTests(unittest.TestCase):
    def test_plugin_ids_icons_and_browsers_are_validated(self):
        for value in ("netmojo.omdrop", "acme.sample-1", "a.b_c-1"):
            self.assertTrue(rotate_helper.valid_plugin_id(value), value)
        for value in ("", ".hidden", "-bad", "bad/id", "bad id", "bad\nid", None, 3):
            self.assertFalse(rotate_helper.valid_plugin_id(value), repr(value))

        self.assertEqual(rotate_helper.clean_icon("google-chrome"), "google-chrome")
        self.assertEqual(rotate_helper.clean_icon("application-x-addon"), "application-x-addon")
        self.assertEqual(rotate_helper.clean_icon("/usr/share/icons/x.png"), "/usr/share/icons/x.png")
        for value in ("", "bad icon", "bad\nicon", "x" * 300, None, []):
            self.assertEqual(rotate_helper.clean_icon(value), "", repr(value))

        self.assertEqual(rotate_helper.clean_browser(" Brave-Stable "), "brave-stable")
        self.assertEqual(rotate_helper.clean_browser("DEFAULT"), "default")
        for value in ("", "bad browser", "x" * 50, "a_b", None, 3):
            self.assertEqual(rotate_helper.clean_browser(value), "", repr(value))

    def test_fetch_apps_validates_sorts_and_preserves_metadata(self):
        runner = rotate_helper.Runner()
        raw = [
            {
                "id": "zeta.desktop", "kind": "app", "name": "Zeta",
                "icon": "zeta-icon", "comment": "  Zeta\ncomment ",
                "chrome": False, "browser": "brave-stable", "excluded": True,
            },
            {
                "id": "netmojo.omdrop", "kind": "plugin", "name": "Omdrop",
                "icon": "application-x-addon", "comment": "Plugin",
                "chrome": False, "browser": "", "excluded": False,
            },
            {
                "id": "alpha.desktop", "kind": "app", "name": "alpha",
                "icon": "bad icon", "comment": "Alpha",
                "chrome": True, "browser": "Bad Browser", "excluded": False,
            },
            {
                "id": "beta.desktop", "kind": "app", "name": "Beta",
                "icon": "beta-icon", "comment": "Beta",
                "chrome": False, "browser": "", "excluded": True,
            },
            {"id": "bad/id.desktop", "kind": "app", "name": "Bad"},
            {"id": "bad plugin", "kind": "plugin", "name": "Bad"},
            {"id": "alpha.desktop", "kind": "app", "name": "Duplicate"},
            {"id": "zeta.desktop", "kind": "plugin", "name": "Plugin id"},
        ]
        with mock.patch.object(
            runner, "run",
            return_value=subprocess.CompletedProcess([], 0, json.dumps(raw), ""),
        ):
            items = runner.fetch_apps()

        self.assertEqual([x["id"] for x in items], [
            "beta.desktop", "zeta.desktop", "alpha.desktop", "netmojo.omdrop",
        ])
        by_id = {x["id"]: x for x in items}
        self.assertEqual(by_id["zeta.desktop"]["icon"], "zeta-icon")
        self.assertEqual(by_id["zeta.desktop"]["comment"], "Zeta comment")
        self.assertEqual(by_id["zeta.desktop"]["browser"], "brave-stable")
        self.assertEqual(by_id["zeta.desktop"]["kind"], "app")
        self.assertEqual(by_id["alpha.desktop"]["icon"], "")
        self.assertEqual(by_id["alpha.desktop"]["browser"], "")
        self.assertTrue(by_id["alpha.desktop"]["chrome"])
        self.assertEqual(by_id["netmojo.omdrop"]["kind"], "plugin")
        self.assertEqual(by_id["netmojo.omdrop"]["icon"], "application-x-addon")

    def test_set_plugin_command_dispatches_exclude_and_include(self):
        runner = rotate_helper.Runner()
        with mock.patch.object(runner, "run_action") as action:
            self.assertFalse(runner.handle({
                "cmd": "set-plugin", "plugin": "netmojo.omdrop", "excluded": True,
            }))
            action.assert_called_once_with(
                "plugin", ["--exclude-plugin", "netmojo.omdrop"],
                full_status=False,
            )
        with mock.patch.object(runner, "run_action") as action:
            self.assertFalse(runner.handle({
                "cmd": "set-plugin", "plugin": "netmojo.omdrop", "excluded": False,
            }))
            action.assert_called_once_with(
                "plugin", ["--include-plugin", "netmojo.omdrop"],
                full_status=False,
            )

    def test_set_plugin_rejects_invalid_ids_without_running(self):
        runner = rotate_helper.Runner()
        emitted = []
        with mock.patch.object(runner, "run_action") as action, \
                mock.patch.object(rotate_helper, "emit", side_effect=lambda **kw: emitted.append(kw)):
            self.assertFalse(runner.handle({
                "cmd": "set-plugin", "plugin": "../evil", "excluded": True,
            }))
        action.assert_not_called()
        self.assertEqual(emitted, [{"event": "error", "message": "invalid-plugin"}])

    def test_set_plugin_action_emits_recomputed_state(self):
        runner = rotate_helper.Runner()
        apps = [{
            "id": "netmojo.omdrop", "kind": "plugin", "name": "Omdrop",
            "icon": "application-x-addon", "comment": "", "chrome": False,
            "browser": "", "excluded": True,
        }]
        emitted = []
        with mock.patch.object(
            runner, "run",
            return_value=subprocess.CompletedProcess([], 0, "listo", ""),
        ), mock.patch.object(runner, "fetch_apps", return_value=apps), \
                mock.patch.object(runner, "fetch_status", return_value={"ok": True}), \
                mock.patch.object(rotate_helper, "emit", side_effect=lambda **kw: emitted.append(kw)):
            runner.run_action(
                "plugin", ["--exclude-plugin", "netmojo.omdrop"],
                full_status=False,
            )
        self.assertEqual(emitted[0], {"event": "busy", "active": True, "action": "plugin"})
        self.assertEqual(emitted[-1], {"event": "busy", "active": False})
        apps_events = [e for e in emitted if e.get("event") == "apps"]
        self.assertEqual(apps_events, [{"event": "apps", "items": apps}])
        status_events = [e for e in emitted if e.get("event") == "status"]
        self.assertEqual(status_events, [{
            "event": "status", "fast": True, "data": {"ok": True},
        }])



class CleanupTests(EngineCase):
    def setUp(self):
        super().setUp()
        self.stub_bin = self.tmp / "bin"
        self.stub_bin.mkdir()
        systemctl = self.stub_bin / "systemctl"
        systemctl.write_text("#!/bin/sh\nexit 0\n", encoding="utf-8")
        systemctl.chmod(0o755)
        self.env["PATH"] = f"{self.stub_bin}:{self.env.get('PATH', '')}"

    def test_chrome_restore_removes_generated_override_and_dropin(self):
        state = self.tmp / "state" / "omarchy-iprotate"
        backup = state / "desktop-backup"
        backup.mkdir(parents=True)
        (backup / "google-chrome.desktop.none").write_text("", encoding="utf-8")
        user = self.tmp / "data" / "applications" / "google-chrome.desktop"
        user.parent.mkdir(parents=True)
        user.write_text(
            "# Managed by omarchy-iprotate: warp-bypass\n"
            "[Desktop Entry]\n"
            "Exec=/usr/local/bin/chrome-warp-bypass %U\n",
            encoding="utf-8",
        )
        dropin = self.tmp / "config" / "systemd" / "user" / (
            "omarchy-browser-prewarm.service.d/10-chrome-warp-bypass.conf"
        )
        dropin.parent.mkdir(parents=True)
        dropin.write_text("[Service]\n", encoding="utf-8")

        self.bash("chrome_restore_launcher")

        self.assertFalse(user.exists())
        self.assertFalse(dropin.exists())
        self.assertFalse(dropin.parent.exists())
        self.assertFalse((backup / "google-chrome.desktop.none").exists())

    def test_chrome_restore_brings_back_preexisting_user_override_bytes(self):
        state = self.tmp / "state" / "omarchy-iprotate"
        backup = state / "desktop-backup"
        backup.mkdir(parents=True)
        original = (
            b"# my own override\n[Desktop Entry]\n"
            b"Exec=/usr/bin/google-chrome-stable %U"
        )
        (backup / "google-chrome.desktop.orig").write_bytes(original)
        (backup / "com.google.Chrome.desktop.none").write_text("", encoding="utf-8")
        user = self.tmp / "data" / "applications" / "google-chrome.desktop"
        user.parent.mkdir(parents=True)
        user.write_text("# Managed by omarchy-iprotate: warp-bypass\n", encoding="utf-8")
        other = self.tmp / "data" / "applications" / "com.google.Chrome.desktop"
        other.write_text("# Managed by omarchy-iprotate: warp-bypass\n", encoding="utf-8")

        self.bash("chrome_restore_launcher")

        self.assertEqual(user.read_bytes(), original)
        self.assertFalse(other.exists())
        self.assertEqual(list(backup.iterdir()), [])

    def test_cleanup_restores_apps_and_removes_plugin_dropins_and_wrappers(self):
        state = self.tmp / "state" / "omarchy-iprotate"
        backup = state / "desktop-backup"
        backup.mkdir(parents=True)
        original = b"[Desktop Entry]\nName=Foo\nExec=/usr/bin/foo\n"
        (backup / "foo.desktop.orig").write_bytes(original)
        (state / "excluded-apps").write_text("foo.desktop\n", encoding="utf-8")
        app = self.tmp / "data" / "applications" / "foo.desktop"
        app.parent.mkdir(parents=True)
        app.write_text("# Managed by omarchy-iprotate: warp-bypass\n", encoding="utf-8")
        dropin = self.tmp / "config" / "systemd" / "user" / (
            "foo.service.d/10-iprotate-bypass.conf"
        )
        dropin.parent.mkdir(parents=True)
        dropin.write_text(
            "# Managed by omarchy-iprotate: plugin bypass\n[Service]\nSlice=chromebypass.slice\n",
            encoding="utf-8",
        )
        wrappers = self.tmp / "data" / "omarchy-iprotate"
        wrappers.mkdir(parents=True)
        (wrappers / "warp-bypass-launch").write_text("#!/bin/sh\n", encoding="utf-8")
        (wrappers / "warp-bypass-browser").write_text("#!/bin/sh\n", encoding="utf-8")

        self.bash("cleanup_user_installation")

        self.assertEqual(app.read_bytes(), original)
        self.assertFalse(dropin.exists())
        self.assertFalse(dropin.parent.exists())
        self.assertFalse(wrappers.exists())
        self.assertFalse(backup.exists())
        # Saved preferences are kept for --uninstall; --purge removes them.
        self.assertTrue((state / "excluded-apps").is_file())

    def test_chrome_desktop_is_ours_detects_old_unmarked_override(self):
        old = self.tmp / "old.desktop"
        old.write_text(
            "[Desktop Entry]\nExec=/usr/local/bin/chrome-warp-bypass %U\n",
            encoding="utf-8",
        )
        other = self.tmp / "other.desktop"
        other.write_text(
            "[Desktop Entry]\nExec=/usr/bin/google-chrome-stable %U\n",
            encoding="utf-8",
        )
        self.assertEqual(
            self.bash(
                f'if chrome_desktop_is_ours {str(old)!r}; then echo yes; else echo no; fi'
            ).stdout.strip(),
            "yes",
        )
        self.assertEqual(
            self.bash(
                f'if chrome_desktop_is_ours {str(other)!r}; then echo yes; else echo no; fi'
            ).stdout.strip(),
            "no",
        )

if __name__ == "__main__":
    unittest.main()
