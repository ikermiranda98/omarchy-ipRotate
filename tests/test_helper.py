import json
import os
import pathlib
import queue
import subprocess
import sys
import tempfile
import threading
import time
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


class RotatingMarkerTests(unittest.TestCase):
    def test_marker_freshness_controls_rotating_state(self):
        with tempfile.TemporaryDirectory() as raw:
            state = pathlib.Path(raw) / "state"
            marker = state / "omarchy-iprotate" / "in-progress"
            marker.parent.mkdir(parents=True)
            with mock.patch.dict(os.environ, {"XDG_STATE_HOME": str(state)}, clear=False):
                runner = rotate_helper.Runner()
                self.assertFalse(runner.rotating_active())

                marker.write_text(f"{int(time.time())}\t123\n", encoding="utf-8")
                self.assertTrue(runner.rotating_active())

                marker.write_text(f"{int(time.time()) - 1000}\t123\n", encoding="utf-8")
                self.assertFalse(runner.rotating_active())

                marker.write_text("", encoding="utf-8")
                self.assertTrue(runner.rotating_active())

                marker.unlink()
                self.assertFalse(runner.rotating_active())


class RotationResultTests(unittest.TestCase):
    def test_last_rotate_and_result_files_are_parsed(self):
        with tempfile.TemporaryDirectory() as raw:
            state = pathlib.Path(raw) / "state"
            folder = state / "omarchy-iprotate"
            folder.mkdir(parents=True)
            with mock.patch.dict(os.environ, {"XDG_STATE_HOME": str(state)}, clear=False):
                runner = rotate_helper.Runner()
                self.assertEqual(runner.last_rotate_at(), 0)
                self.assertIsNone(runner.rotation_result())

                (folder / "last-rotate").write_text("1700000000\n", encoding="utf-8")
                self.assertEqual(runner.last_rotate_at(), 1700000000)

                (folder / "last-rotate").write_text("bad\n", encoding="utf-8")
                self.assertEqual(runner.last_rotate_at(), 0)

                (folder / "last-result").write_text("ok\t1700000001\n", encoding="utf-8")
                self.assertEqual(runner.rotation_result(), (True, 1700000001))

                (folder / "last-result").write_text("fail\t1700000002\n", encoding="utf-8")
                self.assertEqual(runner.rotation_result(), (False, 1700000002))

                for bad in ("", "ok\n", "failure\t1700000003\n", "ok\t0\n", "ok\tbad\n"):
                    (folder / "last-result").write_text(bad, encoding="utf-8")
                    self.assertIsNone(runner.rotation_result(), bad)


class RotationEventLoopTests(unittest.TestCase):
    def test_helper_emits_rotation_outcome_for_failure_and_success(self):
        with tempfile.TemporaryDirectory() as raw:
            tmp = pathlib.Path(raw)
            state = tmp / "state"
            folder = state / "omarchy-iprotate"
            folder.mkdir(parents=True)
            dummy = tmp / "dummy.sh"
            dummy.write_text(
                "#!/usr/bin/env bash\n"
                "case \"$1\" in\n"
                "  --status-json) printf '{\"warp_connected\":true}\\n' ;;\n"
                "  --list-apps-json) printf '[]\\n' ;;\n"
                "  *) printf '[]\\n' ;;\n"
                "esac\n",
                encoding="utf-8",
            )
            dummy.chmod(0o755)
            env = os.environ.copy()
            env["XDG_STATE_HOME"] = str(state)
            proc = subprocess.Popen(
                [sys.executable, "-B", str(ROOT / "helper" / "rotate_helper.py"), "--script", str(dummy)],
                stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                text=True, bufsize=1, env=env,
            )
            events = queue.Queue()
            threading.Thread(
                target=lambda: [events.put(json.loads(line)) for line in proc.stdout],
                daemon=True,
            ).start()

            def wait_for(predicate, timeout=6):
                deadline = time.monotonic() + timeout
                while time.monotonic() < deadline:
                    try:
                        event = events.get(timeout=max(0.01, deadline - time.monotonic()))
                    except queue.Empty:
                        break
                    if predicate(event):
                        return event
                self.fail("expected helper event was not emitted")

            marker = folder / "in-progress"
            result = folder / "last-result"
            try:
                wait_for(lambda e: e.get("event") == "rotating")
                now = int(time.time())
                marker.write_text(f"{now}\t123\n", encoding="utf-8")
                wait_for(lambda e: e.get("event") == "rotating" and e.get("active") is True)
                result.write_text(f"fail\t{now}\n", encoding="utf-8")
                marker.unlink()
                failed = wait_for(lambda e: e.get("event") == "rotation")
                self.assertEqual(failed, {"event": "rotation", "ok": False, "at": now})
                wait_for(lambda e: e.get("event") == "rotating" and e.get("active") is False)

                marker.write_text(f"{now + 1}\t456\n", encoding="utf-8")
                wait_for(lambda e: e.get("event") == "rotating" and e.get("active") is True)
                result.write_text(f"ok\t{now + 1}\n", encoding="utf-8")
                (folder / "last-rotate").write_text(f"{now + 1}\n", encoding="utf-8")
                marker.unlink()
                succeeded = wait_for(lambda e: e.get("event") == "rotation")
                self.assertEqual(succeeded, {"event": "rotation", "ok": True, "at": now + 1})
                wait_for(lambda e: e.get("event") == "rotating" and e.get("active") is False)
            finally:
                try:
                    proc.stdin.write('{"cmd":"quit"}\n')
                    proc.stdin.flush()
                except OSError:
                    pass
                proc.wait(timeout=5)


class ScriptDiscoveryTests(unittest.TestCase):
    def test_bundled_engine_is_found(self):
        bundled = ROOT / "helper" / "omarchy-iprotate.sh"
        with mock.patch.dict(os.environ, {}, clear=False):
            os.environ.pop("OMARCHY_IPROTATE_SCRIPT", None)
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
