use std::collections::{BTreeSet, VecDeque};
use std::env;
use std::ffi::CString;
use std::fs;
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value};

use crate::config::{which, VERSION};
use crate::util::{
    clean_browser, clean_icon, clean_text, now_epoch, run_capture, valid_app_id, valid_plugin_id,
    Error,
};

const FAST_BACKGROUND: f64 = 8.0;
const FAST_FOREGROUND: f64 = 3.0;
const ROTATING_POLL: f64 = 0.3;
const MARKER_STALE_AFTER: f64 = 900.0;
const STATUS_TIMEOUT: u64 = 20;
const APPS_TIMEOUT: u64 = 15;
const ACTION_TIMEOUT: u64 = 240;
const MAX_APPS: usize = 500;
const MAX_TEXT: usize = 160;
const MAX_DETAIL: usize = 360;

fn jstr(value: &str) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "\"\"".to_string())
}

fn emit_raw(pairs: &[(&str, String)]) {
    let mut line = String::from("{");
    for (idx, (key, value)) in pairs.iter().enumerate() {
        if idx > 0 {
            line.push(',');
        }
        line.push_str(&jstr(key));
        line.push(':');
        line.push_str(value);
    }
    line.push_str("}\n");
    let stdout = std::io::stdout();
    let mut lock = stdout.lock();
    let _ = lock.write_all(line.as_bytes());
    let _ = lock.flush();
}

fn emit_event(event: &str, pairs: &[(&str, String)]) {
    let mut all: Vec<(&str, String)> = vec![("event", jstr(event))];
    all.extend(pairs.iter().map(|(k, v)| (*k, v.clone())));
    emit_raw(&all);
}

fn truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().map(|v| v != 0.0).unwrap_or(true),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
    }
}

fn value_as_str(value: Option<&Value>) -> &str {
    match value {
        Some(Value::String(s)) => s.as_str(),
        _ => "",
    }
}

#[derive(Clone, Debug)]
enum RunError {
    NotFound,
    Timeout,
    Other(String),
}

fn casefold(value: &str) -> String {
    let lower = value.to_lowercase();
    let mut out = String::with_capacity(lower.len());
    for ch in lower.chars() {
        match ch {
            'ß' | 'ẞ' => out.push_str("ss"),
            'ς' => out.push('σ'),
            'µ' => out.push('μ'),
            'ſ' => out.push('s'),
            'ﬀ' => out.push_str("ff"),
            'ﬁ' => out.push_str("fi"),
            'ﬂ' => out.push_str("fl"),
            'ﬃ' => out.push_str("ffi"),
            'ﬄ' => out.push_str("ffl"),
            'ﬅ' | 'ﬆ' => out.push_str("st"),
            _ => out.push(ch),
        }
    }
    out
}

struct Runner {
    explicit_script: Option<String>,
    state_dir: PathBuf,
    prev_status: Map<String, Value>,
    last_error: String,
    foreground: bool,
}

impl Runner {
    fn new(explicit_script: Option<String>, state_dir: PathBuf) -> Self {
        Runner {
            explicit_script,
            state_dir,
            prev_status: Map::new(),
            last_error: String::new(),
            foreground: false,
        }
    }

    fn expand_user(raw: &str) -> PathBuf {
        if raw == "~" {
            if let Some(home) = env::var_os("HOME") {
                return PathBuf::from(home);
            }
        } else if let Some(rest) = raw.strip_prefix("~/") {
            if let Some(home) = env::var_os("HOME") {
                return PathBuf::from(home).join(rest);
            }
        }
        PathBuf::from(raw)
    }

    fn readable_file(path: &Path) -> bool {
        let is_file = fs::metadata(path).map(|m| m.is_file()).unwrap_or(false);
        if !is_file {
            return false;
        }
        match CString::new(path.as_os_str().as_bytes()) {
            Ok(c) => unsafe { libc::access(c.as_ptr(), libc::R_OK) == 0 },
            Err(_) => false,
        }
    }

    fn find_script(&self) -> Option<String> {
        let mut candidates: Vec<String> = Vec::new();
        if let Some(explicit) = &self.explicit_script {
            candidates.push(explicit.clone());
        }
        if let Ok(env_script) = env::var("OMARCHY_IPROTATE_SCRIPT") {
            if !env_script.is_empty() {
                candidates.push(env_script);
            }
        }
        if let Ok(exe) = env::current_exe() {
            if let Some(helper_dir) = exe.parent() {
                candidates.push(
                    helper_dir
                        .join("omarchy-iprotate")
                        .to_string_lossy()
                        .to_string(),
                );
                if let Some(plugin_dir) = helper_dir.parent() {
                    candidates.push(
                        plugin_dir
                            .join("omarchy-iprotate")
                            .to_string_lossy()
                            .to_string(),
                    );
                }
                candidates.push(
                    helper_dir
                        .join("omarchy-iprotate.sh")
                        .to_string_lossy()
                        .to_string(),
                );
                if let Some(plugin_dir) = helper_dir.parent() {
                    candidates.push(
                        plugin_dir
                            .join("omarchy-iprotate.sh")
                            .to_string_lossy()
                            .to_string(),
                    );
                }
            }
        }
        if let Some(found) = which("omarchy-iprotate") {
            candidates.push(found.to_string_lossy().to_string());
        }
        if let Some(found) = which("omarchy-iprotate.sh") {
            candidates.push(found.to_string_lossy().to_string());
        }
        for raw in candidates {
            if raw.is_empty() {
                continue;
            }
            let path = Self::expand_user(&raw);
            if Self::readable_file(&path) {
                return Some(path.to_string_lossy().to_string());
            }
        }
        None
    }

    fn run(&self, args: &[String], timeout_secs: u64) -> Result<crate::util::RunResult, RunError> {
        let script = match self.find_script() {
            Some(s) => s,
            None => return Err(RunError::NotFound),
        };
        let envs = [("WARP_ROTATE_NO_TTY", "1")];
        // The bundled helper is now a native ELF binary.  An explicit
        // --script/OMARCHY_IPROTATE_SCRIPT may still point at a shell script
        // (including a readable, non-executable one), which the old Python
        // backend invoked through bash.
        let is_elf = fs::read(&script)
            .map(|b| b.starts_with(b"\x7fELF"))
            .unwrap_or(false);
        let res = if is_elf {
            run_capture(&script, args, Duration::from_secs(timeout_secs), &envs)
        } else {
            let bash = which("bash")
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_else(|| "/bin/bash".to_string());
            let mut full = Vec::with_capacity(args.len() + 1);
            full.push(script);
            full.extend(args.iter().cloned());
            run_capture(&bash, &full, Duration::from_secs(timeout_secs), &envs)
        };
        match res {
            Ok(r) => {
                if r.spawn_error.is_some() {
                    Err(RunError::NotFound)
                } else if r.timed_out {
                    Err(RunError::Timeout)
                } else {
                    Ok(r)
                }
            }
            Err(Error::Interrupt(_)) => Err(RunError::Other("interrupted".to_string())),
            Err(Error::Msg(msg)) => Err(RunError::Other(msg)),
        }
    }

    fn rotating_active(&self) -> bool {
        let marker = self.state_dir.join("in-progress");
        let raw = match fs::read(&marker) {
            Ok(b) => String::from_utf8_lossy(&b).trim().to_string(),
            Err(_) => return false,
        };
        if raw.is_empty() {
            return true;
        }
        let first = raw.split_whitespace().next().unwrap_or("");
        let stamp = match first.parse::<i64>() {
            Ok(v) => v,
            Err(_) => return true,
        };
        if stamp <= 0 {
            return true;
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0);
        (now - stamp as f64) < MARKER_STALE_AFTER
    }

    fn last_rotate_at(&self) -> i64 {
        let raw = match fs::read(self.state_dir.join("last-rotate")) {
            Ok(b) => String::from_utf8_lossy(&b).trim().to_string(),
            Err(_) => return 0,
        };
        let first = raw.split_whitespace().next().unwrap_or("");
        match first.parse::<i64>() {
            Ok(stamp) if stamp > 0 => stamp,
            _ => 0,
        }
    }

    fn rotation_result(&self) -> Option<(bool, i64)> {
        let raw = match fs::read(self.state_dir.join("last-result")) {
            Ok(b) => String::from_utf8_lossy(&b).trim().to_string(),
            Err(_) => return None,
        };
        let mut parts = raw.split_whitespace();
        let state = parts.next()?;
        if state != "ok" && state != "fail" {
            return None;
        }
        let stamp = match parts.next()?.parse::<i64>() {
            Ok(v) => v,
            Err(_) => return None,
        };
        if stamp <= 0 {
            return None;
        }
        Some((state == "ok", stamp))
    }

    fn set_error(&mut self, message: &str) {
        if message != self.last_error {
            self.last_error = message.to_string();
            emit_event("error", &[("message", jstr(message))]);
        }
    }

    fn clear_error(&mut self) {
        if !self.last_error.is_empty() {
            self.last_error.clear();
            emit_event("error", &[("message", jstr(""))]);
        }
    }

    fn fetch_status(&mut self, fast: bool) -> Option<Value> {
        let mut args = vec!["--status-json".to_string()];
        if fast {
            args.push("--fast".to_string());
        }
        let res = match self.run(&args, STATUS_TIMEOUT) {
            Ok(r) => r,
            Err(RunError::NotFound) => {
                self.set_error("script-not-found");
                return None;
            }
            Err(RunError::Timeout) => {
                self.set_error("status-timeout");
                return None;
            }
            Err(RunError::Other(msg)) => {
                self.set_error(&msg);
                return None;
            }
        };
        let exit_code = res.code.or_else(|| res.signal.map(|sig| -sig));
        if exit_code != Some(0) {
            let source = if !res.stderr.is_empty() {
                res.stderr.as_str()
            } else {
                res.stdout.as_str()
            };
            let detail = clean_text(source, MAX_DETAIL);
            let message = if !detail.is_empty() {
                detail
            } else {
                match exit_code {
                    Some(code) => format!("status-exit-{}", code),
                    None => "status-exit-1".to_string(),
                }
            };
            self.set_error(&message);
            return None;
        }
        let parsed: Value = match serde_json::from_str(&res.stdout) {
            Ok(v) => v,
            Err(_) => {
                self.set_error("status-invalid");
                return None;
            }
        };
        let mut data = match parsed {
            Value::Object(m) => m,
            _ => {
                self.set_error("status-invalid");
                return None;
            }
        };
        if fast {
            for key in ["egress_v4", "egress_v6"] {
                if truthy(data.get(key)) {
                    continue;
                }
                let carry = if truthy(data.get("warp_connected")) {
                    self.prev_status
                        .get(key)
                        .cloned()
                        .unwrap_or_else(|| Value::String(String::new()))
                } else {
                    Value::String(String::new())
                };
                data.insert(key.to_string(), carry);
            }
            data.insert("fast".to_string(), Value::Bool(true));
        } else {
            data.insert("fast".to_string(), Value::Bool(false));
        }
        self.prev_status = data.clone();
        self.clear_error();
        Some(Value::Object(data))
    }

    fn fetch_apps(&mut self) -> Option<Vec<Value>> {
        let args = vec!["--list-apps-json".to_string()];
        let res = match self.run(&args, APPS_TIMEOUT) {
            Ok(r) => r,
            Err(RunError::NotFound) => {
                self.set_error("script-not-found");
                return None;
            }
            Err(RunError::Timeout) => {
                self.set_error("apps-timeout");
                return None;
            }
            Err(RunError::Other(msg)) => {
                self.set_error(&msg);
                return None;
            }
        };
        let exit_code = res.code.or_else(|| res.signal.map(|sig| -sig));
        if exit_code != Some(0) {
            let source = if !res.stderr.is_empty() {
                res.stderr.as_str()
            } else {
                res.stdout.as_str()
            };
            let detail = clean_text(source, MAX_DETAIL);
            let message = if !detail.is_empty() {
                detail
            } else {
                match exit_code {
                    Some(code) => format!("apps-exit-{}", code),
                    None => "apps-exit-1".to_string(),
                }
            };
            self.set_error(&message);
            return None;
        }
        let raw: Value = match serde_json::from_str(&res.stdout) {
            Ok(v) => v,
            Err(_) => {
                self.set_error("apps-invalid");
                return None;
            }
        };
        let entries = match raw {
            Value::Array(items) => items,
            _ => {
                self.set_error("apps-invalid");
                return None;
            }
        };
        struct AppItem {
            id: String,
            kind: String,
            name: String,
            icon: String,
            comment: String,
            chrome: bool,
            browser: String,
            excluded: bool,
        }
        let mut items: Vec<AppItem> = Vec::new();
        let mut seen: BTreeSet<String> = BTreeSet::new();
        for entry in &entries {
            let obj = match entry {
                Value::Object(m) => m,
                _ => continue,
            };
            let kind = match obj.get("kind") {
                Some(Value::String(s)) if s == "plugin" => "plugin",
                _ => "app",
            };
            let entry_id = if let Some(Value::String(s)) = obj.get("id") {
                clean_text(s, 255)
            } else {
                String::new()
            };
            if kind == "plugin" {
                if !valid_plugin_id(&entry_id) {
                    continue;
                }
            } else if !valid_app_id(&entry_id) {
                continue;
            }
            if seen.contains(&entry_id) {
                continue;
            }
            seen.insert(entry_id.clone());
            let name_text = if let Some(Value::String(s)) = obj.get("name") {
                clean_text(s, MAX_TEXT)
            } else {
                String::new()
            };
            let name = if name_text.is_empty() {
                entry_id.clone()
            } else {
                name_text
            };
            let comment = if let Some(Value::String(s)) = obj.get("comment") {
                clean_text(s, MAX_TEXT)
            } else {
                String::new()
            };
            let icon = if let Some(Value::String(s)) = obj.get("icon") {
                clean_icon(s)
            } else {
                String::new()
            };
            let browser = if let Some(Value::String(s)) = obj.get("browser") {
                clean_browser(s)
            } else {
                String::new()
            };
            items.push(AppItem {
                id: entry_id,
                kind: kind.to_string(),
                name,
                icon,
                comment,
                chrome: truthy(obj.get("chrome")),
                browser,
                excluded: truthy(obj.get("excluded")),
            });
            if items.len() >= MAX_APPS {
                break;
            }
        }
        items.sort_by(|a, b| {
            let ka = (
                !a.excluded,
                casefold(&a.name),
                casefold(&a.id),
            );
            let kb = (
                !b.excluded,
                casefold(&b.name),
                casefold(&b.id),
            );
            ka.cmp(&kb)
        });
        let out: Vec<Value> = items
            .into_iter()
            .map(|item| {
                let mut m = Map::new();
                m.insert("id".to_string(), Value::String(item.id));
                m.insert("kind".to_string(), Value::String(item.kind));
                m.insert("name".to_string(), Value::String(item.name));
                m.insert("icon".to_string(), Value::String(item.icon));
                m.insert("comment".to_string(), Value::String(item.comment));
                m.insert("chrome".to_string(), Value::Bool(item.chrome));
                m.insert("browser".to_string(), Value::String(item.browser));
                m.insert("excluded".to_string(), Value::Bool(item.excluded));
                Value::Object(m)
            })
            .collect();
        self.clear_error();
        Some(out)
    }

    fn emit_status(&self, fast: bool, data: Value) {
        let data_str = serde_json::to_string(&data).unwrap_or_else(|_| "{}".to_string());
        emit_event(
            "status",
            &[("fast", if fast { "true" } else { "false" }.to_string()), ("data", data_str)],
        );
    }

    fn emit_apps(&self, items: Vec<Value>) {
        let items_str = serde_json::to_string(&items).unwrap_or_else(|_| "[]".to_string());
        emit_event("apps", &[("items", items_str)]);
    }

    fn do_fast(&mut self) {
        if let Some(data) = self.fetch_status(true) {
            self.emit_status(true, data);
        }
    }

    fn do_full(&mut self) {
        let status = self.fetch_status(false);
        let apps = self.fetch_apps();
        if let Some(data) = status {
            self.emit_status(false, data);
        }
        if let Some(items) = apps {
            self.emit_apps(items);
        }
    }

    fn run_action(
        &mut self,
        action: &str,
        args: &[String],
        timeout_secs: u64,
        full_status: bool,
    ) {
        emit_event(
            "busy",
            &[
                ("active", "true".to_string()),
                ("action", jstr(action)),
            ],
        );
        let _ = self.run(args, timeout_secs);
        let apps = self.fetch_apps();
        let status = self.fetch_status(!full_status);
        if let Some(items) = apps {
            self.emit_apps(items);
        }
        if let Some(data) = status {
            self.emit_status(!full_status, data);
        }
        emit_event("busy", &[("active", "false".to_string())]);
    }

    fn handle(&mut self, message: &Map<String, Value>) -> Result<bool, String> {
        let cmd = value_as_str(message.get("cmd"));
        match cmd {
            "quit" | "exit" => return Ok(true),
            "open" => {
                self.foreground = true;
                self.do_full();
            }
            "close" => {
                self.foreground = false;
            }
            "refresh" => self.do_full(),
            "fast" => self.do_fast(),
            "apps" => {
                if let Some(items) = self.fetch_apps() {
                    self.emit_apps(items);
                }
            }
            "rotate" => {
                let before = self.rotation_result();
                self.run_action("rotate", &[], ACTION_TIMEOUT, true);
                if self.rotation_result() == before {
                    emit_event(
                        "rotation",
                        &[
                            ("ok", "false".to_string()),
                            ("at", now_epoch().to_string()),
                        ],
                    );
                }
            }
            "power" => {
                if truthy(message.get("on")) {
                    self.run_action("on", &["--on".to_string()], 120, true);
                } else {
                    self.run_action("off", &["--off".to_string()], 120, true);
                }
            }
            "set-app" => {
                let app_id = value_as_str(message.get("app")).to_string();
                if !valid_app_id(&app_id) {
                    self.set_error("invalid-app");
                } else {
                    let flag = if truthy(message.get("excluded")) {
                        "--exclude-app"
                    } else {
                        "--include-app"
                    };
                    self.run_action(
                        "app",
                        &[flag.to_string(), app_id],
                        ACTION_TIMEOUT,
                        false,
                    );
                }
            }
            "set-plugin" => {
                let plugin_id = value_as_str(message.get("plugin")).to_string();
                if !valid_plugin_id(&plugin_id) {
                    self.set_error("invalid-plugin");
                } else {
                    let flag = if truthy(message.get("excluded")) {
                        "--exclude-plugin"
                    } else {
                        "--include-plugin"
                    };
                    self.run_action(
                        "plugin",
                        &[flag.to_string(), plugin_id],
                        ACTION_TIMEOUT,
                        false,
                    );
                }
            }
            _ => {
                emit_event("error", &[("message", jstr("unknown-command"))]);
            }
        }
        Ok(false)
    }
}

struct LineReader {
    fd: i32,
    buffer: Vec<u8>,
    eof: bool,
}

impl LineReader {
    fn new() -> Self {
        LineReader {
            fd: 0,
            buffer: Vec::new(),
            eof: false,
        }
    }

    fn read_available(&mut self) -> Vec<String> {
        let mut buf = [0u8; 4096];
        let mut n;
        loop {
            n = unsafe {
                libc::read(
                    self.fd,
                    buf.as_mut_ptr() as *mut libc::c_void,
                    buf.len(),
                )
            };
            if n < 0 && std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            break;
        }
        let mut lines: Vec<String> = Vec::new();
        if n > 0 {
            self.buffer.extend_from_slice(&buf[..n as usize]);
        } else {
            self.eof = true;
        }
        while let Some(pos) = self.buffer.iter().position(|b| *b == b'\n') {
            let raw = self.buffer[..pos].to_vec();
            self.buffer.drain(..=pos);
            lines.push(String::from_utf8_lossy(&raw).into_owned());
        }
        if self.eof && !self.buffer.is_empty() {
            let rest = std::mem::take(&mut self.buffer);
            lines.push(String::from_utf8_lossy(&rest).into_owned());
        }
        lines
    }

    fn has_pending(&self) -> bool {
        !self.buffer.is_empty()
    }
}

fn wait_readable(fd: i32, timeout_ms: i32) -> i32 {
    let mut pfd = libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    loop {
        let r = unsafe { libc::poll(&mut pfd, 1, timeout_ms) };
        if r < 0 {
            let err = std::io::Error::last_os_error();
            if err.kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return -1;
        }
        return r;
    }
}

fn sync_rotating(
    runner: &Runner,
    last_rotating: &mut bool,
    last_result: &mut Option<(bool, i64)>,
    last_rotated: &mut i64,
) {
    let result = runner.rotation_result();
    if let Some(res) = result {
        if Some(res) != *last_result {
            *last_result = Some(res);
            emit_event(
                "rotation",
                &[
                    ("ok", if res.0 { "true" } else { "false" }.to_string()),
                    ("at", res.1.to_string()),
                ],
            );
        }
    } else {
        let landed = runner.last_rotate_at();
        if landed != 0 && landed != *last_rotated {
            *last_rotated = landed;
            emit_event(
                "rotation",
                &[("ok", "true".to_string()), ("at", landed.to_string())],
            );
        }
    }
    let active = runner.rotating_active();
    if active != *last_rotating {
        *last_rotating = active;
        emit_event(
            "rotating",
            &[("active", if active { "true" } else { "false" }.to_string())],
        );
    }
}

pub fn run_daemon(explicit_script: Option<String>, state_dir: PathBuf) -> i32 {
    let mut runner = Runner::new(explicit_script, state_dir);
    let script = runner.find_script().unwrap_or_default();
    emit_event(
        "hello",
        &[
            ("version", jstr(VERSION)),
            ("script", jstr(&script)),
        ],
    );

    if let Some(data) = runner.fetch_status(true) {
        runner.emit_status(true, data);
    }
    if let Some(items) = runner.fetch_apps() {
        runner.emit_apps(items);
    }

    let mut last_rotating = runner.rotating_active();
    emit_event(
        "rotating",
        &[(
            "active",
            if last_rotating { "true" } else { "false" }.to_string(),
        )],
    );
    let mut last_result = runner.rotation_result();
    let mut last_rotated = runner.last_rotate_at();

    let mut reader = LineReader::new();
    let mut pending: VecDeque<String> = VecDeque::new();
    let start = Instant::now();
    let now_secs = || start.elapsed().as_secs_f64();
    let mut interval = if runner.foreground {
        FAST_FOREGROUND
    } else {
        FAST_BACKGROUND
    };
    let mut next_fast = now_secs() + interval;

    loop {
        let line: Option<String>;
        if let Some(l) = pending.pop_front() {
            line = Some(l);
        } else {
            if reader.eof && !reader.has_pending() {
                break;
            }
            let timeout = (next_fast - now_secs()).max(0.0).min(ROTATING_POLL);
            let ready = wait_readable(reader.fd, (timeout * 1000.0).ceil() as i32);
            if ready > 0 {
                let lines = reader.read_available();
                pending.extend(lines);
                if let Some(l) = pending.pop_front() {
                    line = Some(l);
                } else {
                    if reader.eof {
                        break;
                    }
                    sync_rotating(
                        &runner,
                        &mut last_rotating,
                        &mut last_result,
                        &mut last_rotated,
                    );
                    continue;
                }
            } else if ready == 0 {
                sync_rotating(
                    &runner,
                    &mut last_rotating,
                    &mut last_result,
                    &mut last_rotated,
                );
                if now_secs() >= next_fast {
                    runner.do_fast();
                    interval = if runner.foreground {
                        FAST_FOREGROUND
                    } else {
                        FAST_BACKGROUND
                    };
                    next_fast = now_secs() + interval;
                }
                continue;
            } else {
                break;
            }
        }

        let line = match line {
            Some(l) => l,
            None => continue,
        };
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let message: Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(_) => {
                emit_event("error", &[("message", jstr("bad-json"))]);
                continue;
            }
        };
        let message = match message {
            Value::Object(m) => m,
            _ => {
                emit_event("error", &[("message", jstr("bad-message"))]);
                continue;
            }
        };
        let stop = match runner.handle(&message) {
            Ok(stop) => stop,
            Err(exc) => {
                emit_event(
                    "error",
                    &[("message", jstr(&clean_text(&exc, MAX_DETAIL)))],
                );
                false
            }
        };
        if stop {
            break;
        }
        sync_rotating(
            &runner,
            &mut last_rotating,
            &mut last_result,
            &mut last_rotated,
        );
        interval = if runner.foreground {
            FAST_FOREGROUND
        } else {
            FAST_BACKGROUND
        };
        next_fast = now_secs() + interval;
    }
    0
}
