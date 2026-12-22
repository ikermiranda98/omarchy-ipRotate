import os
import pathlib
import subprocess
import tempfile
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]

STUB = """\
#!/usr/bin/env bash
set -euo pipefail
case "${1:-} ${2:-}" in
  "plugin add")
    target="$XDG_CONFIG_HOME/omarchy/plugins/omarchy-iprotate"
    mkdir -p "$(dirname "$target")"
    cp -a "$REPO_SRC" "$target"
    rm -rf "$target/.git"
    echo "Added omarchy-iprotate"
    ;;
  "plugin update")
    if [[ "${STUB_UPDATE_FAIL:-0}" == "1" ]]; then
      echo "fatal: unable to access GitHub" >&2
      exit 1
    fi
    ;;
  "plugin remove")
    rm -rf "$XDG_CONFIG_HOME/omarchy/plugins/omarchy-iprotate"
    echo "Removed omarchy-iprotate"
    ;;
  "plugin list")
    if [[ -f "$XDG_CONFIG_HOME/omarchy/plugins/omarchy-iprotate/manifest.json" ]]; then
      printf '[{"id":"omarchy-iprotate","enabled":true}]\\n'
    else
      printf '[]\\n'
    fi
    ;;
  *) ;;
esac
"""


class InstallTests(unittest.TestCase):
    def run_installer(
        self, temp: pathlib.Path, args=(), extra_env=None
    ) -> subprocess.CompletedProcess:
        home = temp / "home"
        stub = temp / "stub" / "omarchy"
        stub.parent.mkdir(parents=True, exist_ok=True)
        home.mkdir(exist_ok=True)
        stub.write_text(STUB, encoding="utf-8")
        stub.chmod(0o755)
        shell_stub = temp / "stub" / "omarchy-shell"
        shell_stub.write_text("#!/bin/sh\\nexit 0\\n", encoding="utf-8")
        shell_stub.chmod(0o755)
        env = os.environ.copy()
        env.update({
            "HOME": str(home),
            "XDG_CONFIG_HOME": str(temp / "config"),
            "XDG_DATA_HOME": str(temp / "data"),
            "XDG_STATE_HOME": str(temp / "state"),
            "XDG_BIN_HOME": str(temp / "userbin"),
            "REPO_SRC": str(ROOT),
            "IPROTATE_NO_SETUP": "1",
            "PATH": f"{stub.parent}:{env.get('PATH', '')}",
        })
        if extra_env:
            env.update(extra_env)
        result = subprocess.run(
            ["bash", str(ROOT / "install.sh"), *args],
            env=env,
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(
            result.returncode, 0,
            f"install.sh {args} failed:\\n{result.stderr}{result.stdout}",
        )
        return result

    def replace_helper_with_recorder(self, temp: pathlib.Path) -> pathlib.Path:
        helper = temp / "config" / "omarchy" / "plugins" / "omarchy-iprotate" / "helper" / "omarchy-iprotate.sh"
        marker = temp / "cleanup-called"
        helper.parent.mkdir(parents=True, exist_ok=True)
        helper.write_text(
            "#!/usr/bin/env bash\n"
            f"printf '%s\\n' \"$*\" >> {str(marker)!r}\n",
            encoding="utf-8",
        )
        helper.chmod(0o755)
        return marker

    def test_fresh_install_starts_with_no_exclusions(self):
        with tempfile.TemporaryDirectory() as raw:
            temp = pathlib.Path(raw)
            result = self.run_installer(temp)
            state = temp / "state" / "omarchy-iprotate"
            self.assertEqual((state / "chrome-bypass").read_text(encoding="utf-8").strip(), "off")
            self.assertEqual((state / "excluded-apps").read_bytes(), b"")
            self.assertTrue((temp / "data" / "applications" / "omarchy-iprotate.desktop").is_file())
            self.assertIn("--setup", result.stdout)

    def test_existing_exclusion_preferences_are_preserved(self):
        with tempfile.TemporaryDirectory() as raw:
            temp = pathlib.Path(raw)
            state = temp / "state" / "omarchy-iprotate"
            state.mkdir(parents=True)
            (state / "chrome-bypass").write_text("on\n", encoding="utf-8")
            (state / "excluded-apps").write_text("foo.desktop\n", encoding="utf-8")
            self.run_installer(temp)
            self.assertEqual((state / "chrome-bypass").read_text(encoding="utf-8"), "on\n")
            self.assertEqual((state / "excluded-apps").read_text(encoding="utf-8"), "foo.desktop\n")

    def test_uninstall_runs_cleanup_removes_entries_and_keeps_state(self):
        with tempfile.TemporaryDirectory() as raw:
            temp = pathlib.Path(raw)
            self.run_installer(temp)
            marker = self.replace_helper_with_recorder(temp)
            state = temp / "state" / "omarchy-iprotate"
            (state / "history.log").write_text("keep me\n", encoding="utf-8")
            self.run_installer(temp, ["--uninstall", "--yes"])
            self.assertEqual(marker.read_text(encoding="utf-8").strip(), "--cleanup")
            self.assertFalse((temp / "config" / "omarchy" / "plugins" / "omarchy-iprotate").exists())
            self.assertFalse((temp / "data" / "applications" / "omarchy-iprotate.desktop").exists())
            self.assertTrue((state / "history.log").is_file())

    def test_purge_deletes_saved_state_too(self):
        with tempfile.TemporaryDirectory() as raw:
            temp = pathlib.Path(raw)
            self.run_installer(temp)
            marker = self.replace_helper_with_recorder(temp)
            state = temp / "state" / "omarchy-iprotate"
            (state / "history.log").write_text("delete me\n", encoding="utf-8")
            self.run_installer(temp, ["--purge", "--yes"])
            self.assertEqual(marker.read_text(encoding="utf-8").strip(), "--cleanup")
            self.assertFalse(state.exists())

    def test_update_failure_keeps_installed_copy_with_clear_message(self):
        with tempfile.TemporaryDirectory() as raw:
            temp = pathlib.Path(raw)
            self.run_installer(temp)
            target = temp / "config" / "omarchy" / "plugins" / "omarchy-iprotate"
            (target / ".git").mkdir()
            result = self.run_installer(
                temp, extra_env={"STUB_UPDATE_FAIL": "1"}
            )
            self.assertTrue(target.is_dir())
            self.assertIn("could not update", result.stdout)
            self.assertIn("keeping the installed copy", result.stdout)


if __name__ == "__main__":
    unittest.main()
