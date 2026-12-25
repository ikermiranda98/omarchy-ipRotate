use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use crate::bypass::{
    bypass_desired_on, bypass_master_off, bypass_master_on, migrate_app_pids_with,
    remove_bypass_wrappers,
};
use crate::config::{is_executable, Ctx};
use crate::history::{
    log_event, plugin_state_add, plugin_state_has, plugin_state_remove,
};
use crate::util::{clean_text, valid_plugin_id, Res};

pub const PLUGIN_DROPIN_NAME: &str = "10-iprotate-bypass.conf";
pub const PLUGIN_DROPIN_MARK: &str = "# Managed by omarchy-iprotate: plugin bypass";

fn splitlines(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0usize;
    let mut iter = s.char_indices().peekable();
    while let Some((idx, ch)) = iter.next() {
        let is_break = matches!(
            ch,
            '\n' | '\r'
                | '\u{0b}'
                | '\u{0c}'
                | '\u{1c}'
                | '\u{1d}'
                | '\u{1e}'
                | '\u{85}'
                | '\u{2028}'
                | '\u{2029}'
        );
        if !is_break {
            continue;
        }
        out.push(&s[start..idx]);
        let mut next_start = idx + ch.len_utf8();
        if ch == '\r' {
            if let Some(&(_, '\n')) = iter.peek() {
                iter.next();
                next_start += 1;
            }
        }
        start = next_start;
    }
    if start < s.len() {
        out.push(&s[start..]);
    }
    out
}

fn meta_clean(value: &str) -> String {
    let replaced = value.replace('\t', " ");
    let lines = splitlines(&replaced);
    lines.join(" ").trim().to_string()
}

fn legacy_repr_string(s: &str) -> String {
    let mut out = String::from("'");
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '\'' => out.push_str("\\'"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('\'');
    out
}

fn legacy_repr(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::Null => "None".to_string(),
        serde_json::Value::Bool(b) => {
            if *b {
                "True".to_string()
            } else {
                "False".to_string()
            }
        }
        serde_json::Value::Number(n) => n.to_string(),
        serde_json::Value::String(s) => legacy_repr_string(s),
        serde_json::Value::Array(items) => {
            let parts: Vec<String> = items.iter().map(legacy_repr).collect();
            format!("[{}]", parts.join(", "))
        }
        serde_json::Value::Object(map) => {
            let parts: Vec<String> = map
                .iter()
                .map(|(k, v)| format!("{}: {}", legacy_repr_string(k), legacy_repr(v)))
                .collect();
            format!("{{{}}}", parts.join(", "))
        }
    }
}

fn json_display_value(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Null => String::new(),
        serde_json::Value::Bool(b) => {
            if *b {
                "True".to_string()
            } else {
                "False".to_string()
            }
        }
        other => legacy_repr(other),
    }
}

pub fn manifest_metadata(path: &Path) -> (String, String, String) {
    let raw = match fs::read_to_string(path) {
        Ok(r) => r,
        Err(_) => return (String::new(), String::new(), String::new()),
    };
    let value: serde_json::Value = match serde_json::from_str(&raw) {
        Ok(v) => v,
        Err(_) => return (String::new(), String::new(), String::new()),
    };
    let obj = match value.as_object() {
        Some(o) => o,
        None => return (String::new(), String::new(), String::new()),
    };
    let get = |key: &str| -> String {
        let v = obj.get(key).cloned().unwrap_or(serde_json::Value::String(String::new()));
        meta_clean(&json_display_value(&v))
    };
    (get("id"), get("name"), get("description"))
}

fn sorted_children(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Ok(rd) = fs::read_dir(dir) {
        for ent in rd.flatten() {
            out.push(ent.path());
        }
    }
    out.sort_by(|a, b| a.as_os_str().as_bytes().cmp(b.as_os_str().as_bytes()));
    out
}

/// Finds `<base>/<plugin>/manifest.json` (depth exactly 2) whose id matches.
pub fn plugin_dir_for_id(ctx: &Ctx, id: &str) -> Option<PathBuf> {
    for base in &ctx.cfg.plugin_dirs {
        if !base.is_dir() {
            continue;
        }
        for child in sorted_children(base) {
            if !child.is_dir() {
                continue;
            }
            let manifest = child.join("manifest.json");
            if !manifest.is_file() {
                continue;
            }
            let (mid, _, _) = manifest_metadata(&manifest);
            if mid == id {
                return Some(child);
            }
        }
    }
    None
}

fn plugin_needle_add(needles: &mut Vec<String>, value: &str) {
    if value.is_empty() {
        return;
    }
    if !needles.iter().any(|x| x == value) {
        needles.push(value.to_string());
    }
}

fn plugin_unit_add(units: &mut Vec<String>, unit: &str) {
    if unit.is_empty() {
        return;
    }
    if !units.iter().any(|x| x == unit) {
        units.push(unit.to_string());
    }
}

fn file_contains_bytes(path: &Path, needle: &[u8]) -> bool {
    if needle.is_empty() {
        return true;
    }
    match fs::read(path) {
        Ok(data) => data.windows(needle.len()).any(|w| w == needle),
        Err(_) => false,
    }
}

fn plugin_path_ignored(path: &str) -> bool {
    let base = path.rsplit('/').next().unwrap_or(path);
    matches!(
        base,
        "env" | "sh" | "bash" | "dash" | "zsh" | "fish" | "node"
            | "bun" | "perl" | "ruby" | "systemd-run" | "systemctl" | "journalctl"
            | "notify-send" | "test" | "omarchy" | "omarchy-shell" | "sudo" | "pkexec"
            | "curl" | "wget" | "awk" | "gawk" | "sed" | "grep" | "egrep" | "cat" | "head"
            | "tail" | "tr" | "cut" | "sort" | "find" | "xargs" | "mkdir" | "rm" | "cp"
            | "mv" | "chmod" | "chown" | "ln" | "readlink" | "realpath" | "dirname"
            | "basename" | "id" | "whoami" | "install" | "mktemp" | "flock" | "kill"
            | "pkill" | "pgrep" | "logger" | "busctl" | "dbus-send" | "ip" | "ss"
            | "timeout" | "sleep" | "date" | "tee" | "printf" | "echo" | "true" | "false"
            | "uniq" | "wc" | "stat" | "touch" | "systemd-analyze" | "systemd-cat"
            | "systemd-notify" | "xdg-open" | "gio" | "gsettings"
    )
}

fn allowed_path_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'/' | b'+' | b'@' | b'-')
}

/// Finds absolute executable paths in a file, like the bash `grep -ohE` patterns.
pub fn scan_exec_paths(content: &[u8], prefixes: &[&[u8]]) -> Vec<String> {
    let mut found: BTreeSet<Vec<u8>> = BTreeSet::new();
    let n = content.len();
    let mut i = 0usize;
    while i < n {
        if content[i] != b'/' {
            i += 1;
            continue;
        }
        let mut matched_prefix: Option<usize> = None;
        for p in prefixes {
            if content[i..].starts_with(p) {
                matched_prefix = Some(p.len());
                break;
            }
        }
        if let Some(plen) = matched_prefix {
            let start_body = i + plen;
            let mut j = start_body;
            while j < n && allowed_path_byte(content[j]) {
                j += 1;
            }
            if j > start_body {
                found.insert(content[i..j].to_vec());
                i = j;
                continue;
            }
        }
        i += 1;
    }
    found
        .into_iter()
        .map(|b| String::from_utf8_lossy(&b).to_string())
        .collect()
}

fn plugin_add_exec_paths(needles: &mut Vec<String>, file: &Path) {
    let content = match fs::read(file) {
        Ok(c) => c,
        Err(_) => return,
    };
    let prefixes: [&[u8]; 6] = [b"/usr/", b"/usr/local/", b"/bin/", b"/sbin/", b"/opt/", b"/home/"];
    for path in scan_exec_paths(&content, &prefixes) {
        let p = Path::new(&path);
        if !is_executable(p) {
            continue;
        }
        if plugin_path_ignored(&path) {
            continue;
        }
        plugin_needle_add(needles, &path);
    }
}

fn collect_plugin_files(
    dir: &Path,
    out: &mut Vec<PathBuf>,
    visited: &mut HashSet<(u64, u64)>,
) {
    if let Ok(m) = fs::metadata(dir) {
        if m.is_dir() && !visited.insert((m.dev(), m.ino())) {
            return;
        }
    }
    let entries = sorted_children(dir);
    for path in entries {
        let meta = match fs::metadata(&path) {
            Ok(m) => m,
            Err(_) => continue,
        };
        if meta.is_dir() {
            if visited.insert((meta.dev(), meta.ino())) {
                collect_plugin_files(&path, out, visited);
            }
        } else if meta.is_file() {
            let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("");
            if matches!(ext, "qml" | "sh" | "py" | "js" | "json") {
                out.push(path);
            }
        }
    }
}

fn plugin_discover_units(
    ctx: &Ctx,
    id: &str,
    dir: Option<&Path>,
    needles: &[String],
    units: &mut Vec<String>,
) {
    let mut dirs: Vec<PathBuf> = Vec::new();
    dirs.push(ctx.cfg.plugin_unit_dir.clone());
    dirs.push(PathBuf::from("/etc/systemd/user"));
    dirs.push(PathBuf::from("/usr/lib/systemd/user"));
    let dir_bytes = dir.map(|d| d.as_os_str().as_bytes().to_vec());
    for udir in dirs {
        if !udir.is_dir() {
            continue;
        }
        for ufile in sorted_children(&udir) {
            let fname = match ufile.file_name().and_then(|s| s.to_str()) {
                Some(f) => f,
                None => continue,
            };
            if !fname.ends_with(".service") {
                continue;
            }
            if !fs::metadata(&ufile).map(|m| m.is_file()).unwrap_or(false) {
                continue;
            }
            if let Some(d) = dir_bytes.as_deref() {
                if !d.is_empty() && file_contains_bytes(&ufile, d) {
                    plugin_unit_add(units, fname);
                    continue;
                }
            }
            for needle in needles {
                if file_contains_bytes(&ufile, needle.as_bytes()) {
                    plugin_unit_add(units, fname);
                    break;
                }
            }
        }
    }
    // Drop-ins already written by a previous exclusion of this plugin.
    if ctx.cfg.plugin_unit_dir.is_dir() {
        let marker = format!("# plugin: {}", id);
        for ent in sorted_children(&ctx.cfg.plugin_unit_dir) {
            let dname = match ent.file_name().and_then(|s| s.to_str()) {
                Some(d) => d,
                None => continue,
            };
            if dname.starts_with('.') || !dname.ends_with(".d") {
                continue;
            }
            let dropin = ent.join(PLUGIN_DROPIN_NAME);
            if !dropin.is_file() {
                continue;
            }
            if !file_contains_bytes(&dropin, marker.as_bytes()) {
                continue;
            }
            let unit = &dname[..dname.len() - 2];
            if unit.ends_with(".service") {
                plugin_unit_add(units, unit);
            }
        }
    }
}

fn plugin_unit_file(ctx: &Ctx, unit: &str) -> Option<PathBuf> {
    let dirs = [
        ctx.cfg.plugin_unit_dir.clone(),
        PathBuf::from("/etc/systemd/user"),
        PathBuf::from("/usr/lib/systemd/user"),
        PathBuf::from("/lib/systemd/user"),
    ];
    for dir in dirs {
        let cand = dir.join(unit);
        if cand.is_file() {
            return Some(cand);
        }
    }
    None
}

pub fn plugin_needles(ctx: &Ctx, id: &str) -> (Vec<String>, Vec<String>) {
    let mut needles: Vec<String> = Vec::new();
    let mut units: Vec<String> = Vec::new();
    if id == "netmojo.omdrop" {
        for exe in [
            "/usr/bin/omdrop",
            "/usr/lib/omdrop-core/omdrop-receiver",
            "/usr/lib/omdrop-core/omdrop-radio",
            "/usr/lib/omdrop-core/omdrop-adv",
            "/usr/lib/omdrop-core/airdrop-send",
            "/usr/lib/omdrop-core/send-to-peer",
            "/usr/lib/omdrop-core/whatsnew",
        ] {
            if is_executable(Path::new(exe)) {
                plugin_needle_add(&mut needles, exe);
            }
        }
    }
    let dir = plugin_dir_for_id(ctx, id);
    if let Some(d) = dir.as_deref() {
        if d.is_dir() {
            let mut files = Vec::new();
            let mut visited = HashSet::new();
            collect_plugin_files(d, &mut files, &mut visited);
            let prefixes: [&[u8]; 2] = [b"/usr/", b"/usr/local/"];
            let mut all: BTreeSet<Vec<u8>> = BTreeSet::new();
            for f in files {
                if let Ok(content) = fs::read(&f) {
                    for path in scan_exec_paths(&content, &prefixes) {
                        // Restrict to the bash regex: /(usr|usr/local)/(bin|libexec|lib)/...
                        let lower = path.as_bytes();
                        let ok_prefix = lower.starts_with(b"/usr/bin/")
                            || lower.starts_with(b"/usr/lib/")
                            || lower.starts_with(b"/usr/libexec/")
                            || lower.starts_with(b"/usr/local/bin/")
                            || lower.starts_with(b"/usr/local/lib/")
                            || lower.starts_with(b"/usr/local/libexec/");
                        if !ok_prefix {
                            continue;
                        }
                        all.insert(path.into_bytes());
                    }
                }
            }
            for raw in all {
                let path = String::from_utf8_lossy(&raw).to_string();
                if !is_executable(Path::new(&path)) {
                    continue;
                }
                if plugin_path_ignored(&path) {
                    continue;
                }
                plugin_needle_add(&mut needles, &path);
            }
        }
    }
    plugin_discover_units(ctx, id, dir.as_deref(), &needles, &mut units);
    let snapshot = units.clone();
    for unit in snapshot {
        if let Some(ufile) = plugin_unit_file(ctx, &unit) {
            plugin_add_exec_paths(&mut needles, &ufile);
        }
    }
    plugin_discover_units(ctx, id, dir.as_deref(), &needles, &mut units);
    (needles, units)
}

pub fn plugin_dropin_content(ctx: &Ctx, id: &str) -> String {
    format!(
        "{}\n# plugin: {}\n[Service]\nSlice={}\n",
        PLUGIN_DROPIN_MARK, id, ctx.cfg.chrome_slice
    )
}

fn plugin_dropin_write(ctx: &Ctx, id: &str, unit: &str) -> bool {
    let dir = ctx.cfg.plugin_unit_dir.join(format!("{}.d", unit));
    let file = dir.join(PLUGIN_DROPIN_NAME);
    if fs::create_dir_all(&dir).is_err() {
        return false;
    }
    if file.is_file() && !file_contains_bytes(&file, PLUGIN_DROPIN_MARK.as_bytes()) {
        return false;
    }
    let content = plugin_dropin_content(ctx, id);
    if fs::write(&file, content.as_bytes()).is_err() {
        return false;
    }
    let _ = fs::set_permissions(&file, std::os::unix::fs::PermissionsExt::from_mode(0o644));
    true
}

fn plugin_dropin_remove_unit(ctx: &Ctx, unit: &str) {
    let dir = ctx.cfg.plugin_unit_dir.join(format!("{}.d", unit));
    let file = dir.join(PLUGIN_DROPIN_NAME);
    if !file.is_file() {
        return;
    }
    if !file_contains_bytes(&file, PLUGIN_DROPIN_MARK.as_bytes()) {
        return;
    }
    let _ = fs::remove_file(&file);
    let _ = fs::remove_dir(&dir);
}

fn systemctl_user_quiet_ok(args: &[&str]) -> bool {
    crate::util::run_capture_secs(
        "systemctl",
        &args.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
        10,
        &[],
    )
    .map(|r| r.success)
    .unwrap_or(false)
}

fn plugin_restart_units(ctx: &Ctx, units: &[String]) {
    for unit in units {
        if !systemctl_user_quiet_ok(&["--user", "is-active", "--quiet", unit]) {
            continue;
        }
        if !systemctl_user_quiet_ok(&["--user", "restart", unit]) {
            ctx.cfg.say(&format!(
                "aviso: no pude reiniciar {}; se aplicará al volver a iniciarlo",
                unit
            ));
        }
    }
}

fn migrate_plugin_pids(ctx: &mut Ctx, id: &str, direction: &str) -> Res<()> {
    let (needles, _units) = plugin_needles(ctx, id);
    if needles.is_empty() {
        return Ok(());
    }
    let synthetic = format!("plugin-{}", id);
    migrate_app_pids_with(ctx, &synthetic, direction, &needles, "")
}

pub fn plugin_exclude(ctx: &mut Ctx, id: &str) -> Res<bool> {
    if !valid_plugin_id(id) {
        ctx.cfg.say("error: id de plugin inválido");
        return Ok(false);
    }
    let was_excluded = plugin_state_has(ctx, id);
    let dir = plugin_dir_for_id(ctx, id);
    if dir.is_none() && !was_excluded {
        ctx.cfg.say(&format!(
            "error: no encuentro el plugin '{}' (¿desinstalado?)",
            id
        ));
        return Ok(false);
    }
    let (needles, units) = plugin_needles(ctx, id);
    if units.is_empty() && needles.is_empty() {
        ctx.cfg.say(&format!(
            "error: el plugin {} no tiene servicios ni procesos propios que excluir",
            id
        ));
        return Ok(false);
    }
    if !bypass_master_on(ctx)? {
        return Ok(false);
    }
    let mut applied = false;
    let mut written: Vec<String> = Vec::new();
    for unit in &units {
        if plugin_dropin_write(ctx, id, unit) {
            written.push(unit.clone());
            applied = true;
        } else {
            ctx.cfg
                .say(&format!("aviso: no pude escribir el drop-in de {}", unit));
        }
    }
    if !units.is_empty() && !applied {
        ctx.cfg.say(&format!(
            "error: no pude escribir ningún drop-in de systemd para {}",
            id
        ));
        return Ok(false);
    }
    if applied {
        let _ = systemctl_user_quiet_ok(&["--user", "daemon-reload"]);
        plugin_restart_units(ctx, &units);
    }
    migrate_plugin_pids(ctx, id, "in")?;
    if !plugin_state_add(ctx, id) {
        ctx.cfg
            .say("error: no pude guardar la lista de plugins excluidos");
        if !was_excluded {
            let _ = migrate_plugin_pids(ctx, id, "out");
            for unit in &written {
                plugin_dropin_remove_unit(ctx, unit);
            }
            if applied {
                let _ = systemctl_user_quiet_ok(&["--user", "daemon-reload"]);
                plugin_restart_units(ctx, &units);
            }
            if !bypass_desired_on(ctx) {
                let _ = bypass_master_off(ctx);
                remove_bypass_wrappers(ctx);
            }
        }
        return Ok(false);
    }
    let (_, log_units) = plugin_needles(ctx, id);
    let units_str = if log_units.is_empty() {
        "none".to_string()
    } else {
        log_units.join(" ")
    };
    log_event(
        ctx,
        "plugin-bypass",
        &format!(
            "on {} units={} migrated={}",
            id,
            units_str,
            if ctx.app_migrated { 1 } else { 0 }
        ),
    );
    Ok(true)
}

pub fn plugin_include(ctx: &mut Ctx, id: &str) -> Res<bool> {
    if !valid_plugin_id(id) {
        ctx.cfg.say("error: id de plugin inválido");
        return Ok(false);
    }
    let was_excluded = plugin_state_has(ctx, id);
    let (_needles, units) = plugin_needles(ctx, id);
    let mut applied = false;
    let mut touched: Vec<String> = Vec::new();
    for unit in &units {
        let file = ctx
            .cfg
            .plugin_unit_dir
            .join(format!("{}.d", unit))
            .join(PLUGIN_DROPIN_NAME);
        if file_contains_bytes(&file, PLUGIN_DROPIN_MARK.as_bytes()) {
            plugin_dropin_remove_unit(ctx, unit);
            touched.push(unit.clone());
            applied = true;
        }
    }
    if applied {
        let _ = systemctl_user_quiet_ok(&["--user", "daemon-reload"]);
        plugin_restart_units(ctx, &units);
    }
    migrate_plugin_pids(ctx, id, "out")?;
    if !plugin_state_remove(ctx, id) {
        ctx.cfg
            .say("error: no pude actualizar la lista de plugins excluidos");
        return Ok(false);
    }
    if !bypass_desired_on(ctx) {
        if !bypass_master_off(ctx)? {
            return Ok(false);
        }
        remove_bypass_wrappers(ctx);
    } else if !bypass_master_on(ctx)? {
        ctx.cfg
            .say("aviso: no pude comprobar la exclusión de las demás apps");
    }
    if was_excluded || applied {
        let units_str = if touched.is_empty() {
            "none".to_string()
        } else {
            touched.join(" ")
        };
        log_event(
            ctx,
            "plugin-bypass",
            &format!(
                "off {} units={} migrated={}",
                id,
                units_str,
                if ctx.app_restored { 1 } else { 0 }
            ),
        );
    }
    Ok(true)
}

pub fn plugin_toggle(ctx: &mut Ctx, id: &str) -> Res<bool> {
    if plugin_state_has(ctx, id) {
        plugin_include(ctx, id)
    } else {
        plugin_exclude(ctx, id)
    }
}

#[allow(dead_code)]
pub fn clean_plugin_text(value: &str, limit: usize) -> String {
    clean_text(value, limit)
}
