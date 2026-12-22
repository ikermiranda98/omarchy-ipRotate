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


class FreshInstallTests(unittest.TestCase):
    def run_installer(self, temp: pathlib.Path) -> None:
        home = temp / "home"
        stub = temp / "stub" / "omarchy"
        stub.parent.mkdir(parents=True)
        home.mkdir()
        stub.write_text(STUB, encoding="utf-8")
        stub.chmod(0o755)
        env = os.environ.copy()
        env.update({
            "HOME": str(home),
            "XDG_CONFIG_HOME": str(temp / "config"),
            "XDG_DATA_HOME": str(temp / "data"),
            "XDG_STATE_HOME": str(temp / "state"),
            "XDG_BIN_HOME": str(temp / "userbin"),
            "REPO_SRC": str(ROOT),
            "PATH": f"{stub.parent}:{env.get('PATH', '')}",
        })
        result = subprocess.run(
            ["bash", str(ROOT / "install.sh")],
            env=env,
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(result.returncode, 0, result.stderr + result.stdout)

    def test_fresh_install_starts_with_no_exclusions(self):
        with tempfile.TemporaryDirectory() as raw:
            temp = pathlib.Path(raw)
            self.run_installer(temp)
            state = temp / "state" / "omarchy-iprotate"
            self.assertEqual((state / "chrome-bypass").read_text(encoding="utf-8").strip(), "off")
            self.assertEqual((state / "excluded-apps").read_bytes(), b"")
            self.assertTrue((temp / "data" / "applications" / "omarchy-iprotate.desktop").is_file())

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


if __name__ == "__main__":
    unittest.main()
