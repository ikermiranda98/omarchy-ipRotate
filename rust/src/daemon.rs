use std::collections::{BTreeSet, HashMap, VecDeque};
use std::env;
use std::ffi::CString;
use std::fs;
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{Map, Value};

use crate::bypass::{launcher_state, LauncherState};
use crate::config::{which, Ctx, VERSION};
use crate::util::{
    clean_browser, clean_icon, clean_text, now_epoch, run_capture, valid_app_id, valid_plugin_id,
    Error,
};

const FAST_BACKGROUND: f64 = 8.0;
const FAST_FOREGROUND: f64 = 3.0;
const ROTATING_POLL: f64 = 0.3;
const ACTION_TIMEOUT: u64 = 240;
/// An excluded app must be missing this long to count as uninstalled: an
/// update can take its launcher away for a moment.
const UNINSTALLED_AFTER: Duration = Duration::from_secs(60);
const RETRY_AFTER: Duration = Duration::from_secs(60);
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
    Other,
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
    ctx: Ctx,
    prev_status: Map<String, Value>,
    last_error: String,
    last_sites: String,
    icons: crate::site_icons::IconFetcher,
    foreground: bool,
    setup: crate::sysfiles::SetupCheck,
    missing_since: HashMap<String, Instant>,
    failed_at: HashMap<String, Instant>,
}

impl Runner {
    fn new(ctx: Ctx) -> Self {
        Runner {
            ctx,
            prev_status: Map::new(),
            last_error: String::new(),
            last_sites: String::new(),
            icons: Default::default(),
            foreground: false,
            setup: Default::default(),
            missing_since: HashMap::new(),
            failed_at: HashMap::new(),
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
        if let Some(explicit) = &self.ctx.cfg.script {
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
            }
        }
        if let Some(found) = which("omarchy-iprotate") {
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
        let res = run_capture(&script, args, Duration::from_secs(timeout_secs), &envs);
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
            Err(Error::Interrupt(_)) | Err(Error::Msg(_)) => Err(RunError::Other),
        }
    }

    /// What is left of the installation, see `SetupCheck`.
    fn setup_state(&mut self) -> &'static str {
        match self.find_script() {
            Some(helper) => self
                .setup
                .state(Path::new(&helper), &self.ctx.cfg.watchdog_bin),
            None => "",
        }
    }

    /// Opens a terminal with the setup, which asks for the password there.
    fn open_setup(&mut self) {
        let helper = match self.find_script() {
            Some(h) => h,
            None => return self.set_error("script-not-found"),
        };
        let line = format!("'{}' --setup", helper.replace('\'', "'\\''"));
        let floating = "omarchy-launch-floating-terminal-with-presentation";
        let hold = format!("{}; read -rp 'Enter: ' _", line);
        let options: [(&str, Vec<&str>); 5] = [
            (floating, vec![&line]),
            ("xdg-terminal-exec", vec!["bash", "-c", &hold]),
            ("foot", vec!["-e", "bash", "-c", &hold]),
            ("alacritty", vec!["-e", "bash", "-c", &hold]),
            ("ghostty", vec!["-e", "bash", "-c", &hold]),
        ];
        for (program, args) in options {
            if which(program).is_none() {
                continue;
            }
            let child = std::process::Command::new(program)
                .args(args)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn();
            if let Ok(mut child) = child {
                std::thread::spawn(move || {
                    let _ = child.wait();
                });
                return;
            }
        }
        emit_event("action-result", &[
            ("action", jstr("setup")),
            ("target", jstr("")),
            ("error", jstr("failed")),
        ]);
    }

    /// Keeps exclusions true to what is installed: wraps again a launcher that
    /// the app or an update replaced, moving the app if it is already open,
    /// and forgets apps and plugins that were uninstalled.
    fn reconcile_apps(&mut self) {
        if self.rotating_active() {
            return;
        }
        let apps = crate::history::apps_excluded_list(&self.ctx);
        let plugins = crate::history::plugin_state_list(&self.ctx);
        let mut ids = apps.clone();
        ids.extend(plugins.iter().cloned());
        self.missing_since.retain(|id, _| ids.contains(id));
        self.failed_at.retain(|id, _| ids.contains(id));
        let mut changed = false;
        for id in ids {
            let plugin = !apps.contains(&id);
            let state = if !plugin {
                launcher_state(&self.ctx, &id)
            } else if crate::plugins::plugin_dir_for_id(&self.ctx, &id).is_some() {
                LauncherState::Ready
            } else {
                LauncherState::Gone
            };
            if state != LauncherState::Gone {
                self.missing_since.remove(&id);
            }
            let flag = match state {
                LauncherState::Ready => continue,
                LauncherState::Replaced => "--exclude-app",
                LauncherState::Gone => {
                    let since = self.missing_since.entry(id.clone()).or_insert_with(Instant::now);
                    if since.elapsed() < UNINSTALLED_AFTER
                        || Path::new("/var/lib/pacman/db.lck").exists()
                    {
                        continue;
                    }
                    if plugin { "--include-plugin" } else { "--include-app" }
                }
            };
            if self.failed_at.get(&id).is_some_and(|t| t.elapsed() < RETRY_AFTER) {
                continue;
            }
            let done = self.run(&[flag.to_string(), id.clone()], ACTION_TIMEOUT);
            if matches!(done, Ok(r) if r.success) {
                self.failed_at.remove(&id);
                changed = true;
            } else {
                self.failed_at.insert(id, Instant::now());
            }
        }
        if changed {
            if let Some(items) = self.fetch_apps() {
                self.emit_apps(items);
            }
        }
    }

    fn rotating_active(&self) -> bool {
        crate::history::rotating_active(&self.ctx)
    }

    fn last_rotate_at(&self) -> i64 {
        crate::history::last_rotate(&self.ctx)
    }

    fn rotation_result(&self) -> Option<(bool, i64)> {
        crate::history::rotation_result(&self.ctx)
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
        let mut data = match crate::status::status_json(&mut self.ctx, fast) {
            Ok(Value::Object(m)) => m,
            Ok(_) => {
                self.set_error("status-invalid");
                return None;
            }
            Err(Error::Interrupt(_)) => {
                self.set_error("interrupted");
                return None;
            }
            Err(Error::Msg(msg)) => {
                let detail = clean_text(&msg, MAX_DETAIL);
                let message = if !detail.is_empty() {
                    detail
                } else {
                    "status-error".to_string()
                };
                self.set_error(&message);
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
        data.insert("setup".to_string(), Value::String(self.setup_state().to_string()));
        self.prev_status = data.clone();
        self.clear_error();
        Some(Value::Object(data))
    }

    fn fetch_apps(&mut self) -> Option<Vec<Value>> {
        let entries = match crate::apps::list_apps_json(&self.ctx) {
            Ok(items) => items,
            Err(Error::Interrupt(_)) => {
                self.set_error("interrupted");
                return None;
            }
            Err(Error::Msg(msg)) => {
                let detail = clean_text(&msg, MAX_DETAIL);
                let message = if !detail.is_empty() {
                    detail
                } else {
                    "apps-error".to_string()
                };
                self.set_error(&message);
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

    /// Emits the Chrome site list when it (or its health) changed.
    fn emit_sites(&mut self) {
        let data = crate::sites::sites_json(&self.ctx).to_string();
        if data != self.last_sites {
            emit_event("sites", &[("data", data.clone())]);
            self.last_sites = data;
        }
        self.icons.update(&self.ctx, &crate::sites::sites_list(&self.ctx));
    }

    fn site_result(&self, action: &str, site: &str, error: &str) {
        emit_event(
            "site-result",
            &[
                ("action", jstr(action)),
                ("site", jstr(site)),
                ("error", jstr(error)),
            ],
        );
    }

    /// Runs a site command; empty when it worked, else a stable error code.
    fn site_command(&self, args: &[String]) -> String {
        match self.run(args, 60) {
            Ok(r) if r.success => String::new(),
            Ok(r) => {
                // The CLI prints a stable code after "error: ".
                let code = r
                    .stderr
                    .lines()
                    .rev()
                    .find_map(|l| l.strip_prefix("error: "))
                    .unwrap_or("");
                if code.starts_with("site") {
                    clean_text(code, MAX_TEXT)
                } else {
                    "site-failed".to_string()
                }
            }
            Err(_) => "site-failed".to_string(),
        }
    }

    /// Chrome's three positions: "off" (all of it uses WARP), "sites" (only
    /// the listed sites do) and "full" (none of it does; the list is kept).
    /// The rule is absent only in "full", so a listed site never uses the
    /// normal address while moving between the other two.
    fn set_chrome(&mut self, app_id: &str, mode: &str) {
        emit_event(
            "busy",
            &[("active", "true".to_string()), ("action", jstr("chrome"))],
        );
        let pause = mode == "full";
        let exclude = mode != "off";
        let state = crate::sites::sites_json(&self.ctx);
        let healthy = !matches!(value_as_str(state.get("state")), "rule-missing" | "proxy-down");
        let rule_ready = healthy && crate::sites::sites_paused(&self.ctx) == pause;
        let flag = if pause { "--pause-sites" } else { "--resume-sites" }.to_string();
        let mut error = String::new();
        if exclude && !rule_ready {
            error = self.site_command(&[flag.clone()]);
        }
        if error.is_empty() {
            let app = if exclude { "--exclude-app" } else { "--include-app" };
            let current = self.fetch_apps().and_then(|items| {
                items
                    .iter()
                    .find(|a| value_as_str(a.get("id")) == app_id)
                    .map(|a| truthy(a.get("excluded")))
            });
            if current != Some(exclude) {
                let args = [app.to_string(), app_id.to_string()];
                if !matches!(self.run(&args, ACTION_TIMEOUT), Ok(r) if r.success) {
                    error = "site-failed".to_string();
                }
            }
        }
        if !exclude && error.is_empty() && !rule_ready {
            // Chrome is already where the user asked. The rule changes nothing
            // here, and "sites" checks it again before excluding Chrome.
            let _ = self.site_command(&[flag]);
        }
        self.emit_sites();
        if let Some(items) = self.fetch_apps() {
            self.emit_apps(items);
        }
        if let Some(data) = self.fetch_status(true) {
            self.emit_status(true, data);
        }
        self.site_result("mode", mode, &error);
        emit_event("busy", &[("active", "false".to_string())]);
    }

    fn change_site(&mut self, action: &str, raw: &str) {
        let domains = match crate::sites::parse_domains(raw) {
            Ok(d) if !d.is_empty() => d,
            _ => return self.site_result(action, &clean_text(raw, MAX_TEXT), "site-invalid"),
        };
        let shown = domains.join(", ");
        if action == "add" {
            let current = crate::sites::sites_list(&self.ctx);
            if domains.iter().all(|d| current.contains(d)) {
                return self.site_result(action, &shown, "site-duplicate");
            }
        }
        emit_event(
            "busy",
            &[("active", "true".to_string()), ("action", jstr("site"))],
        );
        let flag = if action == "add" { "--add-site" } else { "--remove-site" };
        let error = self.site_command(&[flag.to_string(), domains.join(" ")]);
        self.emit_sites();
        self.site_result(action, &shown, &error);
        emit_event("busy", &[("active", "false".to_string())]);
    }

    fn do_fast(&mut self) {
        self.emit_sites();
        if let Some(data) = self.fetch_status(true) {
            self.emit_status(true, data);
        }
    }

    fn do_full(&mut self) {
        self.emit_sites();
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
        target: &str,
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
        let error = match self.run(args, timeout_secs) {
            Ok(r) if r.success => "",
            Ok(r) if r.stderr.contains("ya hay otra instancia") => "busy",
            _ => "failed",
        };
        let apps = self.fetch_apps();
        let status = self.fetch_status(!full_status);
        if let Some(items) = apps {
            self.emit_apps(items);
        }
        if let Some(data) = status {
            self.emit_status(!full_status, data);
        }
        emit_event(
            "action-result",
            &[
                ("action", jstr(action)),
                ("target", jstr(target)),
                ("error", jstr(error)),
            ],
        );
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
            "setup" => self.open_setup(),
            "fast" => self.do_fast(),
            "apps" => {
                if let Some(items) = self.fetch_apps() {
                    self.emit_apps(items);
                }
            }
            "rotate" => {
                let before = self.rotation_result();
                self.run_action("rotate", "", &[], ACTION_TIMEOUT, true);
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
                    self.run_action("on", "", &["--on".to_string()], 120, true);
                } else {
                    self.run_action("off", "", &["--off".to_string()], 120, true);
                }
            }
            "add-site" => {
                let raw = value_as_str(message.get("site")).to_string();
                self.change_site("add", &raw);
            }
            "remove-site" => {
                let raw = value_as_str(message.get("site")).to_string();
                self.change_site("remove", &raw);
            }
            "set-chrome" => {
                let app_id = value_as_str(message.get("app")).to_string();
                let mode = value_as_str(message.get("mode")).to_string();
                if !valid_app_id(&app_id) || !matches!(mode.as_str(), "off" | "sites" | "full") {
                    self.set_error("invalid-app");
                } else {
                    self.set_chrome(&app_id, &mode);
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
                        &app_id,
                        &[flag.to_string(), app_id.clone()],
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
                        &plugin_id,
                        &[flag.to_string(), plugin_id.clone()],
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

pub fn run_daemon(ctx: Ctx) -> i32 {
    let mut runner = Runner::new(ctx);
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
    runner.emit_sites();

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
                    runner.reconcile_apps();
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
