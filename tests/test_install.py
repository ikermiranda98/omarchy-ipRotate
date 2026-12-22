import os
import pathlib
import pty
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
        self, temp: pathlib.Path, args=(), extra_env=None, *,
        attach_tty=False, new_session=False,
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
        pty_fds = None
        stdin = None
        if attach_tty:
            master_fd, slave_fd = pty.openpty()
            pty_fds = (master_fd, slave_fd)
            stdin = slave_fd
        try:
            result = subprocess.run(
                ["bash", str(ROOT / "install.sh"), *args],
                env=env,
                stdin=stdin,
                capture_output=True,
                text=True,
                check=False,
                start_new_session=new_session,
            )
        finally:
            if pty_fds:
                for fd in pty_fds:
                    os.close(fd)
        self.assertEqual(
            result.returncode, 0,
            f"install.sh {args} failed:\\n{result.stderr}{result.stdout}",
        )
        return result

    def make_fake_repo(self, temp: pathlib.Path, script: str) -> pathlib.Path:
        repo = temp / "fake-repo"
        (repo / "packaging").mkdir(parents=True)
        (repo / "helper").mkdir()
        (repo / "manifest.json").write_text(
            '{"id":"omarchy-iprotate","version":"test"}\n', encoding="utf-8"
        )
        (repo / "packaging" / "omarchy-iprotate.desktop").write_text(
            "[Desktop Entry]\nType=Application\nName=ipRotate\n",
            encoding="utf-8",
        )
        (repo / "packaging" / "omarchy-iprotate.svg").write_text(
            "<svg xmlns='http://www.w3.org/2000/svg'/>\n", encoding="utf-8"
        )
        helper = repo / "helper" / "omarchy-iprotate.sh"
        helper.write_text(script, encoding="utf-8")
        helper.chmod(0o755)
        return repo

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

    def test_fresh_install_runs_setup_automatically_with_a_terminal(self):
        with tempfile.TemporaryDirectory() as raw:
            temp = pathlib.Path(raw)
            marker = temp / "setup-called"
            repo = self.make_fake_repo(
                temp,
                "#!/usr/bin/env bash\n"
                f"printf '%s\\n' \"$*\" >> {str(marker)!r}\n"
                "echo 'setup recorder ran'\n",
            )
            result = self.run_installer(
                temp,
                extra_env={
                    "REPO_SRC": str(repo),
                    "IPROTATE_NO_SETUP": "0",
                },
                attach_tty=True,
            )
            self.assertEqual(marker.read_text(encoding="utf-8").strip(), "--setup")
            self.assertIn("System integration ready", result.stdout)

    def test_fresh_install_without_terminal_gives_manual_setup_command(self):
        with tempfile.TemporaryDirectory() as raw:
            temp = pathlib.Path(raw)
            marker = temp / "setup-called"
            repo = self.make_fake_repo(
                temp,
                "#!/usr/bin/env bash\n"
                f"printf '%s\\n' \"$*\" >> {str(marker)!r}\n",
            )
            result = self.run_installer(
                temp,
                extra_env={
                    "REPO_SRC": str(repo),
                    "IPROTATE_NO_SETUP": "0",
                },
                new_session=True,
            )
            self.assertFalse(marker.exists())
            self.assertIn("No terminal available", result.stdout)
            self.assertIn("--setup", result.stdout)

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
