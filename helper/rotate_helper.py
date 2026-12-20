#!/usr/bin/env python3
"""rotate_helper — backend for the omarchy-rotate Omarchy bar widget.

The widget starts this long-lived process and talks newline-delimited JSON on
stdin/stdout. It never asks the user for commands: every action invokes the
bundled helper/omarchy-rotate.sh with an argv list (no shell), with notifications
disabled and without trying to open a terminal.

Commands (one JSON object per line):

  {"cmd":"open"}                         popup opened: full refresh + foreground
  {"cmd":"close"}                        popup closed: background refresh
  {"cmd":"refresh"}                      full status (with egress) + app list
  {"cmd":"fast"}                         local fast status, no network probes
  {"cmd":"apps"}                         reload the app list
  {"cmd":"rotate"}                       force a WARP IP rotation
  {"cmd":"power","on":true|false}        turn WARP on or off
  {"cmd":"set-app","app":"x.desktop","excluded":true|false}
  {"cmd":"set-plugin","plugin":"netmojo.omdrop","excluded":true|false}
  {"cmd":"quit"}                         exit

Events:

  {"event":"hello","version":"...","script":"/path/helper/omarchy-rotate.sh"}
  {"event":"status","fast":bool,"data":{...}}
  {"event":"apps","items":[...]}
  {"event":"busy","active":bool,"action":"...","app":"..."}
  {"event":"refreshing","active":bool}
  {"event":"action","action":"...","ok":bool,"message":"...","app":"...","excluded":bool,"active":false}
  {"event":"error","message":"..."}

Fast status is refreshed periodically in the background (more often while the
popup is open); full status with egress probes runs only on open, manual
refresh and after actions.
"""

from __future__ import annotations

import argparse
import json
import os
import re
import select
import shutil
import subprocess
import sys
import time
from collections import deque
from pathlib import Path

VERSION = "2.0.0"
FAST_BACKGROUND = 8.0
FAST_FOREGROUND = 3.0
STATUS_TIMEOUT = 20
APPS_TIMEOUT = 15
ACTION_TIMEOUT = 240
MAX_APPS = 500
MAX_TEXT = 160
MAX_DETAIL = 360
MAX_ID = 255
MAX_ICON = 256
PLUGIN_ID_RE = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._-]*$")
BROWSER_RE = re.compile(r"^[a-z0-9][a-z0-9-]*$")
ICON_RE = re.compile(r"^[A-Za-z0-9._+@:/-]+$")


def emit(**kw) -> None:
    line = json.dumps(kw, separators=(",", ":"), ensure_ascii=False)
    sys.stdout.write(line + "\n")
    sys.stdout.flush()


def clean_text(value, limit: int) -> str:
    if not isinstance(value, str):
        return ""
    chars = []
    for ch in value:
        code = ord(ch)
        if ch in "\r\n\t":
            chars.append(" ")
        elif code < 32 or code == 127:
            continue
        else:
            chars.append(ch)
    return " ".join("".join(chars).split())[:limit]


def valid_app_id(value) -> bool:
    if not isinstance(value, str):
        return False
    if not value or len(value) > MAX_ID or not value.endswith(".desktop"):
        return False
    if value != value.strip():
        return False
    if any(ch in value for ch in "/\\\0\r\n"):
        return False
    return True


def valid_plugin_id(value) -> bool:
    if not isinstance(value, str):
        return False
    if not value or len(value) > 128:
        return False
    return bool(PLUGIN_ID_RE.fullmatch(value))


def clean_icon(value) -> str:
    if not isinstance(value, str):
        return ""
    if not value or len(value) > MAX_ICON:
        return ""
    if any(ord(ch) < 32 or ord(ch) == 127 for ch in value):
        return ""
    if not ICON_RE.fullmatch(value):
        return ""
    return value


def clean_browser(value) -> str:
    if not isinstance(value, str):
        return ""
    value = value.strip().lower()
    if not value or len(value) > 40 or not BROWSER_RE.fullmatch(value):
        return ""
    return value


class Runner:
    def __init__(self, explicit_script: str | None = None):
        self.explicit_script = explicit_script
        self.bash = shutil.which("bash") or "/bin/bash"
        self.prev_status: dict = {}
        self.last_error = ""
        self.foreground = False

    # ----------------------------------------------------------- plumbing

    def find_script(self) -> str | None:
        candidates = []
        if self.explicit_script:
            candidates.append(self.explicit_script)
        env_script = os.environ.get("OMARCHY_ROTATE_SCRIPT")
        if env_script:
            candidates.append(env_script)
        helper_dir = Path(__file__).resolve().parent
        bundled_script = helper_dir / "omarchy-rotate.sh"
        plugin_script = helper_dir.parent / "omarchy-rotate.sh"
        legacy_script = Path.home() / ".local/bin/omarchy-rotate.sh"
        candidates.extend([
            str(bundled_script),
            str(plugin_script),
            str(legacy_script),
        ])
        which = shutil.which("omarchy-rotate.sh")
        if which:
            candidates.append(which)
        for raw in candidates:
            if not raw:
                continue
            path = Path(raw).expanduser()
            try:
                if path.is_file() and os.access(path, os.R_OK):
                    return str(path)
            except OSError:
                continue
        return None

    def run(self, args: list[str], timeout: float) -> subprocess.CompletedProcess:
        script = self.find_script()
        if not script:
            raise FileNotFoundError("script-not-found")
        env = os.environ.copy()
        env["WARP_ROTATE_NO_TTY"] = "1"
        env["NOTIFY"] = "0"
        return subprocess.run(
            [self.bash, script, *args],
            capture_output=True,
            text=True,
            timeout=timeout,
            env=env,
            stdin=subprocess.DEVNULL,
            close_fds=True,
        )

    def set_error(self, message: str) -> None:
        if message != self.last_error:
            self.last_error = message
            emit(event="error", message=message)

    def clear_error(self) -> None:
        if self.last_error:
            self.last_error = ""
            emit(event="error", message="")

    # ------------------------------------------------------------- reads

    def fetch_status(self, fast: bool) -> dict | None:
        args = ["--status-json"]
        if fast:
            args.append("--fast")
        try:
            res = self.run(args, STATUS_TIMEOUT)
        except FileNotFoundError:
            self.set_error("script-not-found")
            return None
        except subprocess.TimeoutExpired:
            self.set_error("status-timeout")
            return None
        if res.returncode != 0:
            detail = clean_text(res.stderr or res.stdout, MAX_DETAIL)
            self.set_error(detail or f"status-exit-{res.returncode}")
            return None
        try:
            data = json.loads(res.stdout)
        except (ValueError, TypeError):
            self.set_error("status-invalid")
            return None
        if not isinstance(data, dict):
            self.set_error("status-invalid")
            return None
        if fast:
            # A fast refresh skips network probes; keep the last known egress
            # from a full refresh instead of blanking the address in the UI,
            # but never carry a stale address across a disconnect.
            for key in ("egress_v4", "egress_v6"):
                if data.get(key):
                    continue
                data[key] = self.prev_status.get(key, "") if data.get("warp_connected") else ""
            data["fast"] = True
        else:
            data["fast"] = False
        self.prev_status = data
        self.clear_error()
        return data

    def fetch_apps(self) -> list[dict] | None:
        try:
            res = self.run(["--list-apps-json"], APPS_TIMEOUT)
        except FileNotFoundError:
            self.set_error("script-not-found")
            return None
        except subprocess.TimeoutExpired:
            self.set_error("apps-timeout")
            return None
        if res.returncode != 0:
            detail = clean_text(res.stderr or res.stdout, MAX_DETAIL)
            self.set_error(detail or f"apps-exit-{res.returncode}")
            return None
        try:
            raw = json.loads(res.stdout)
        except (ValueError, TypeError):
            self.set_error("apps-invalid")
            return None
        if not isinstance(raw, list):
            self.set_error("apps-invalid")
            return None
        items = []
        seen = set()
        for entry in raw:
            if not isinstance(entry, dict):
                continue
            kind = str(entry.get("kind") or "app")
            if kind not in ("app", "plugin"):
                kind = "app"
            entry_id = clean_text(entry.get("id"), MAX_ID)
            if kind == "plugin":
                if not valid_plugin_id(entry_id):
                    continue
            else:
                if not valid_app_id(entry_id):
                    continue
            if entry_id in seen:
                continue
            seen.add(entry_id)
            name = clean_text(entry.get("name"), MAX_TEXT) or entry_id
            comment = clean_text(entry.get("comment"), MAX_TEXT)
            icon = clean_icon(entry.get("icon"))
            browser = clean_browser(entry.get("browser"))
            items.append({
                "id": entry_id,
                "kind": kind,
                "name": name,
                "icon": icon,
                "comment": comment,
                "chrome": bool(entry.get("chrome")),
                "browser": browser,
                "excluded": bool(entry.get("excluded")),
            })
            if len(items) >= MAX_APPS:
                break
        items.sort(key=lambda a: (not a["excluded"], a["name"].casefold(), a["id"].casefold()))
        self.clear_error()
        return items

    # ----------------------------------------------------------- refreshes

    def do_fast(self) -> None:
        data = self.fetch_status(fast=True)
        if data is not None:
            emit(event="status", fast=True, data=data)

    def do_full(self) -> None:
        emit(event="refreshing", active=True)
        status = apps = None
        try:
            status = self.fetch_status(fast=False)
            apps = self.fetch_apps()
            if status is not None:
                emit(event="status", fast=False, data=status)
            if apps is not None:
                emit(event="apps", items=apps)
        finally:
            emit(event="refreshing", active=False)

    # -------------------------------------------------------------- actions

    def run_action(
        self,
        action: str,
        args: list[str],
        *,
        app_id: str = "",
        fallback_excluded: bool = False,
        timeout: float = ACTION_TIMEOUT,
        full_status: bool = True,
    ) -> None:
        emit(event="busy", active=True, action=action, app=app_id)
        ok = False
        message = ""
        try:
            try:
                res = self.run(args, timeout)
                ok = res.returncode == 0
                output = (res.stdout or "") + ("\n" + res.stderr if res.stderr else "")
                message = clean_text(output, MAX_DETAIL)
                if not ok and not message:
                    message = f"exit {res.returncode}"
            except FileNotFoundError:
                message = "script-not-found"
            except subprocess.TimeoutExpired:
                message = "timeout"

            emit(event="refreshing", active=True)
            apps = status = None
            try:
                apps = self.fetch_apps()
                status = self.fetch_status(fast=not full_status)
            finally:
                emit(event="refreshing", active=False)

            excluded = fallback_excluded
            if app_id and apps is not None:
                for app in apps:
                    if app["id"] == app_id:
                        excluded = app["excluded"]
                        break
            if apps is not None:
                emit(event="apps", items=apps)
            if status is not None:
                emit(event="status", fast=not full_status, data=status)
            emit(
                event="action",
                action=action,
                ok=ok,
                message=message,
                app=app_id,
                excluded=bool(excluded),
                active=False,
            )
        except Exception as exc:  # keep the helper alive and unblock the UI
            emit(
                event="action",
                action=action,
                ok=False,
                message=clean_text(str(exc), MAX_DETAIL),
                app=app_id,
                excluded=fallback_excluded,
                active=False,
            )

    # ------------------------------------------------------------ commands

    def handle(self, message: dict) -> bool:
        cmd = message.get("cmd")
        if cmd in ("quit", "exit"):
            return True
        if cmd == "open":
            self.foreground = True
            self.do_full()
        elif cmd == "close":
            self.foreground = False
        elif cmd == "refresh":
            self.do_full()
        elif cmd == "fast":
            self.do_fast()
        elif cmd == "apps":
            apps = self.fetch_apps()
            if apps is not None:
                emit(event="apps", items=apps)
        elif cmd == "rotate":
            self.run_action("rotate", ["--force"])
        elif cmd == "power":
            if message.get("on"):
                self.run_action("on", ["--on"], timeout=120)
            else:
                self.run_action("off", ["--off"], timeout=120)
        elif cmd == "set-app":
            app_id = message.get("app")
            if not valid_app_id(app_id):
                emit(
                    event="action", action="app", ok=False, message="invalid-app",
                    app="", excluded=False, active=False,
                )
            else:
                want = bool(message.get("excluded"))
                flag = "--exclude-app" if want else "--include-app"
                self.run_action(
                    "app", [flag, app_id], app_id=app_id, fallback_excluded=want,
                    full_status=False,
                )
        elif cmd == "set-plugin":
            plugin_id = message.get("plugin")
            if not valid_plugin_id(plugin_id):
                emit(
                    event="action", action="plugin", ok=False, message="invalid-plugin",
                    app="", excluded=False, active=False,
                )
            else:
                want = bool(message.get("excluded"))
                flag = "--exclude-plugin" if want else "--include-plugin"
                self.run_action(
                    "plugin", [flag, plugin_id], app_id=plugin_id, fallback_excluded=want,
                    full_status=False,
                )
        else:
            emit(event="error", message="unknown-command")
        return False


class LineReader:
    """Read newline-delimited UTF-8 without eating bytes behind select()."""

    def __init__(self) -> None:
        self.fd = sys.stdin.fileno()
        self.buffer = b""
        self.eof = False

    def read_available(self) -> list[str]:
        try:
            data = os.read(self.fd, 4096)
        except OSError:
            self.eof = True
            data = b""
        lines: list[str] = []
        if data:
            self.buffer += data
        else:
            self.eof = True
        while b"\n" in self.buffer:
            raw, self.buffer = self.buffer.split(b"\n", 1)
            lines.append(raw.decode("utf-8", "replace"))
        if self.eof and self.buffer:
            lines.append(self.buffer.decode("utf-8", "replace"))
            self.buffer = b""
        return lines

    def has_pending(self) -> bool:
        return bool(self.buffer)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--script", default=None, help="path to helper/omarchy-rotate.sh")
    args = parser.parse_args()

    runner = Runner(args.script)
    emit(event="hello", version=VERSION, script=runner.find_script() or "")

    # Initial local snapshot so the bar can paint immediately.
    data = runner.fetch_status(fast=True)
    if data is not None:
        emit(event="status", fast=True, data=data)
    apps = runner.fetch_apps()
    if apps is not None:
        emit(event="apps", items=apps)

    reader = LineReader()
    pending: deque[str] = deque()
    interval = FAST_FOREGROUND if runner.foreground else FAST_BACKGROUND
    next_fast = time.monotonic() + interval

    while True:
        line = None
        if pending:
            line = pending.popleft()
        else:
            if reader.eof and not reader.has_pending():
                break
            timeout = max(0.0, next_fast - time.monotonic())
            try:
                ready, _, _ = select.select([reader.fd], [], [], timeout)
            except (OSError, ValueError):
                break
            if ready:
                lines = reader.read_available()
                pending.extend(lines)
                if pending:
                    line = pending.popleft()
                else:
                    if reader.eof:
                        break
                    continue
            else:
                if time.monotonic() >= next_fast:
                    runner.do_fast()
                    interval = FAST_FOREGROUND if runner.foreground else FAST_BACKGROUND
                    next_fast = time.monotonic() + interval
                continue

        if line is None:
            continue
        line = line.strip()
        if not line:
            continue
        try:
            message = json.loads(line)
        except (ValueError, TypeError):
            emit(event="error", message="bad-json")
            continue
        if not isinstance(message, dict):
            emit(event="error", message="bad-message")
            continue
        try:
            stop = runner.handle(message)
        except Exception as exc:
            emit(event="error", message=clean_text(str(exc), MAX_DETAIL))
            stop = False
        if stop:
            break
        interval = FAST_FOREGROUND if runner.foreground else FAST_BACKGROUND
        next_fast = time.monotonic() + interval

    return 0


if __name__ == "__main__":
    raise SystemExit(main())
