use std::collections::BTreeSet;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

use crate::config::{env_nonempty, Ctx};
use crate::util::{
    clean_text, format_local_datetime, local_time_now, now_epoch, parse_local_datetime, read_trim,
    sleep_ms, valid_plugin_id, Res,
};

pub fn log_event(ctx: &Ctx, state: &str, detail: &str) {
    let _ = fs::create_dir_all(&ctx.cfg.state_dir);
    if let Ok(meta) = fs::metadata(&ctx.cfg.history) {
        if meta.len() > 1_048_576 {
            let mut bak = ctx.cfg.history.as_os_str().to_os_string();
            bak.push(".1");
            let _ = fs::rename(&ctx.cfg.history, Path::new(&bak));
        }
    }
    let line = format!("[{}] {} {}\n", local_time_now(), state, detail);
    if let Ok(mut f) = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&ctx.cfg.history)
    {
        let _ = f.write_all(line.as_bytes());
    }
}

fn parse_history_line(line: &str) -> Option<Value> {
    let s = line.trim_end_matches('\r');
    if !s.starts_with('[') {
        return None;
    }
    let close = s.find(']')?;
    if close <= 1 {
        return None;
    }
    let ts = &s[1..close];
    let mut rest = &s[close + 1..];
    if rest.is_empty() || !rest.starts_with(char::is_whitespace) {
        return None;
    }
    rest = rest.trim_start();
    let (state, after_state) = if let Some(r) = rest.strip_prefix("ok") {
        if r.is_empty() || r.starts_with(char::is_whitespace) {
            ("ok", r)
        } else {
            return None;
        }
    } else if let Some(r) = rest.strip_prefix("fail") {
        if r.is_empty() || r.starts_with(char::is_whitespace) {
            ("fail", r)
        } else {
            return None;
        }
    } else {
        return None;
    };
    let detail = after_state.trim_start();
    let epoch = parse_local_datetime(ts).unwrap_or(0);
    let level = extract_level(detail);
    let (from, to) = extract_eg(detail);
    Some(json!({
        "at": epoch,
        "time": ts,
        "ok": state == "ok",
        "level": level,
        "from": from,
        "to": to,
        "detail": detail,
    }))
}

fn extract_level(detail: &str) -> i64 {
    if let Some(idx) = detail.find("nivel=") {
        let rest = &detail[idx + 6..];
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if !digits.is_empty() {
            return digits.parse::<i64>().unwrap_or(0);
        }
    }
    0
}

fn extract_eg(detail: &str) -> (String, String) {
    if let Some(idx) = detail.find("eg=") {
        let rest = &detail[idx + 3..];
        let token: String = rest.chars().take_while(|c| !c.is_whitespace()).collect();
        if token.is_empty() {
            return (String::new(), String::new());
        }
        if let Some(pos) = token.find("->") {
            return (token[..pos].to_string(), token[pos + 2..].to_string());
        }
        return (token, String::new());
    }
    (String::new(), String::new())
}

pub fn history_max() -> usize {
    let raw = env_nonempty("WARP_HISTORY_MAX").unwrap_or_else(|| "6".to_string());
    let mut max: i64 = if !raw.is_empty() && raw.chars().all(|c| c.is_ascii_digit()) {
        raw.parse().unwrap_or(6)
    } else {
        6
    };
    if max <= 0 {
        max = 6;
    }
    if max > 20 {
        max = 20;
    }
    max as usize
}

pub fn rotation_history_json(ctx: &Ctx) -> Value {
    let max = history_max();
    let text = match fs::read_to_string(&ctx.cfg.history) {
        Ok(t) => t,
        Err(_) => return Value::Array(vec![]),
    };
    let mut matched: Vec<&str> = Vec::new();
    for line in text.lines() {
        if is_rotation_line(line) {
            matched.push(line);
        }
    }
    let start = matched.len().saturating_sub(max);
    let mut out = Vec::new();
    for line in matched[start..].iter().rev() {
        if let Some(v) = parse_history_line(line) {
            out.push(v);
        }
    }
    Value::Array(out)
}

fn is_rotation_line(line: &str) -> bool {
    if !line.starts_with('[') {
        return false;
    }
    let Some(close) = line.find(']') else { return false };
    if close <= 1 {
        return false;
    }
    let rest = &line[close + 1..];
    if rest.is_empty() || !rest.starts_with(char::is_whitespace) {
        return false;
    }
    let rest = rest.trim_start();
    if let Some(r) = rest.strip_prefix("ok") {
        r.is_empty() || r.starts_with(char::is_whitespace)
    } else if let Some(r) = rest.strip_prefix("fail") {
        r.is_empty() || r.starts_with(char::is_whitespace)
    } else {
        false
    }
}

pub fn last_history_line(ctx: &Ctx, needle: &str) -> String {
    let text = match fs::read_to_string(&ctx.cfg.history) {
        Ok(t) => t,
        Err(_) => return String::new(),
    };
    text.lines()
        .rev()
        .find(|l| l.contains(needle))
        .unwrap_or("")
        .to_string()
}

pub fn last_rotate(ctx: &Ctx) -> i64 {
    let raw = match fs::read_to_string(&ctx.cfg.last_file) {
        Ok(t) => t,
        Err(_) => return 0,
    };
    let trimmed = raw.trim_end_matches('\n');
    if !trimmed.is_empty() && trimmed.chars().all(|c| c.is_ascii_digit()) {
        trimmed.parse::<i64>().unwrap_or(0)
    } else {
        0
    }
}

pub fn rotation_result(ctx: &Ctx) -> Option<(bool, i64)> {
    let raw = fs::read_to_string(&ctx.cfg.result_file).ok()?;
    let trimmed = raw.trim();
    let mut parts = trimmed.split_whitespace();
    let state = parts.next()?;
    if state != "ok" && state != "fail" {
        return None;
    }
    let stamp = parts.next()?.parse::<i64>().ok()?;
    if stamp <= 0 {
        return None;
    }
    Some((state == "ok", stamp))
}

pub fn rotating_active(ctx: &Ctx) -> bool {
    let raw = match fs::read_to_string(&ctx.cfg.marker) {
        Ok(t) => t,
        Err(_) => return false,
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return true;
    }
    let first = trimmed.split_whitespace().next().unwrap_or("");
    let stamp = match first.parse::<i64>() {
        Ok(v) => v,
        Err(_) => return true,
    };
    if stamp <= 0 {
        return true;
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    (now - stamp) < 900
}

pub fn write_marker(ctx: &mut Ctx) {
    let _ = fs::create_dir_all(&ctx.cfg.state_dir);
    let line = format!("{}\t{}\n", now_epoch(), std::process::id());
    let _ = fs::write(&ctx.cfg.marker, line);
    ctx.marker_dirty = true;
}

pub fn remove_marker(ctx: &mut Ctx) {
    let _ = fs::remove_file(&ctx.cfg.marker);
    ctx.marker_dirty = false;
}

pub fn chrome_state_saved(ctx: &Ctx) -> String {
    match fs::read_to_string(&ctx.cfg.chrome_state_file) {
        Ok(t) => {
            let cleaned: String = t.chars().filter(|c| !c.is_whitespace()).collect();
            if cleaned == "on" || cleaned == "off" {
                cleaned
            } else {
                "off".to_string()
            }
        }
        Err(_) => "off".to_string(),
    }
}

pub fn chrome_state_save(ctx: &Ctx, state: &str) {
    let _ = fs::create_dir_all(&ctx.cfg.state_dir);
    let _ = fs::write(&ctx.cfg.chrome_state_file, format!("{}\n", state));
}

pub fn apps_excluded_list(ctx: &Ctx) -> Vec<String> {
    let text = match fs::read_to_string(&ctx.cfg.apps_state_file) {
        Ok(t) => t,
        Err(_) => return Vec::new(),
    };
    let mut set = BTreeSet::new();
    for line in text.lines() {
        let line = line.replace('\r', "");
        if line.is_empty() {
            continue;
        }
        if line.contains('/') || line == "." || line == ".." {
            continue;
        }
        set.insert(line);
    }
    set.into_iter().collect()
}

pub fn apps_state_has(ctx: &Ctx, id: &str) -> bool {
    let text = match fs::read_to_string(&ctx.cfg.apps_state_file) {
        Ok(t) => t,
        Err(_) => return false,
    };
    text.lines().any(|l| l.replace('\r', "") == id)
}

pub fn apps_set_list(ctx: &Ctx, ids: &[String]) -> bool {
    if fs::create_dir_all(&ctx.cfg.state_dir).is_err() {
        return false;
    }
    let mut sorted: Vec<String> = ids
        .iter()
        .filter(|s| !s.is_empty())
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    sorted.sort();
    let mut content = String::new();
    for id in &sorted {
        content.push_str(id);
        content.push('\n');
    }
    crate::util::write_file_atomic(&ctx.cfg.apps_state_file, content.as_bytes(), 0o600).is_ok()
}

pub fn apps_add(ctx: &Ctx, id: &str) -> bool {
    let mut ids = apps_excluded_list(ctx);
    if ids.iter().any(|x| x == id) {
        return true;
    }
    ids.push(id.to_string());
    apps_set_list(ctx, &ids)
}

pub fn apps_remove(ctx: &Ctx, id: &str) -> bool {
    let ids = apps_excluded_list(ctx);
    if !ids.iter().any(|x| x == id) {
        return true;
    }
    let out: Vec<String> = ids.into_iter().filter(|x| x != id).collect();
    apps_set_list(ctx, &out)
}

pub fn plugin_state_list(ctx: &Ctx) -> Vec<String> {
    let text = match fs::read_to_string(&ctx.cfg.plugin_state_file) {
        Ok(t) => t,
        Err(_) => return Vec::new(),
    };
    let mut set = BTreeSet::new();
    for line in text.lines() {
        let line = line.replace('\r', "");
        if line.is_empty() || !valid_plugin_id(&line) {
            continue;
        }
        set.insert(line);
    }
    set.into_iter().collect()
}

pub fn plugin_state_has(ctx: &Ctx, id: &str) -> bool {
    let text = match fs::read_to_string(&ctx.cfg.plugin_state_file) {
        Ok(t) => t,
        Err(_) => return false,
    };
    text.lines().any(|l| l.replace('\r', "") == id)
}

pub fn plugin_state_set_list(ctx: &Ctx, ids: &[String]) -> bool {
    if fs::create_dir_all(&ctx.cfg.state_dir).is_err() {
        return false;
    }
    let sorted: Vec<String> = ids
        .iter()
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let mut content = String::new();
    for id in &sorted {
        content.push_str(id);
        content.push('\n');
    }
    crate::util::write_file_atomic(&ctx.cfg.plugin_state_file, content.as_bytes(), 0o600).is_ok()
}

pub fn plugin_state_add(ctx: &Ctx, id: &str) -> bool {
    let mut ids = plugin_state_list(ctx);
    if ids.iter().any(|x| x == id) {
        return true;
    }
    ids.push(id.to_string());
    plugin_state_set_list(ctx, &ids)
}

pub fn plugin_state_remove(ctx: &Ctx, id: &str) -> bool {
    let ids = plugin_state_list(ctx);
    if !ids.iter().any(|x| x == id) {
        return true;
    }
    let out: Vec<String> = ids.into_iter().filter(|x| x != id).collect();
    plugin_state_set_list(ctx, &out)
}

pub fn prefix_of(ip: &str) -> String {
    ip.split(':').take(4).collect::<Vec<_>>().join(":")
}

fn awk_number_prefix(field: &str) -> f64 {
    let s = field.trim_start();
    let bytes = s.as_bytes();
    let mut idx = 0usize;
    if idx < bytes.len() && (bytes[idx] == b'+' || bytes[idx] == b'-') {
        idx += 1;
    }
    let digits_start = idx;
    while idx < bytes.len() && bytes[idx].is_ascii_digit() {
        idx += 1;
    }
    if idx == digits_start {
        return 0.0;
    }
    // Optional decimal/exponent, approximating awk's numeric coercion.
    if idx < bytes.len() && bytes[idx] == b'.' {
        let mut j = idx + 1;
        while j < bytes.len() && bytes[j].is_ascii_digit() {
            j += 1;
        }
        if j > idx + 1 {
            idx = j;
        }
    }
    if idx < bytes.len() && (bytes[idx] == b'e' || bytes[idx] == b'E') {
        let mut j = idx + 1;
        if j < bytes.len() && (bytes[j] == b'+' || bytes[j] == b'-') {
            j += 1;
        }
        let exp_start = j;
        while j < bytes.len() && bytes[j].is_ascii_digit() {
            j += 1;
        }
        if j > exp_start {
            idx = j;
        }
    }
    s[..idx].parse::<f64>().unwrap_or(0.0)
}

pub fn prefix_prune(ctx: &Ctx) {
    let text = match fs::read_to_string(&ctx.cfg.prefix_file) {
        Ok(t) => t,
        Err(_) => return,
    };
    let cut = (now_epoch() - ctx.cfg.reuse_ttl) as f64;
    let mut kept = String::new();
    for line in text.lines() {
        let first = line.split('\t').next().unwrap_or("");
        let stamp = awk_number_prefix(first);
        if stamp >= cut {
            kept.push_str(line);
            kept.push('\n');
        }
    }
    let mode = fs::metadata(&ctx.cfg.prefix_file)
        .map(|m| {
            use std::os::unix::fs::PermissionsExt;
            m.permissions().mode() & 0o7777
        })
        .unwrap_or(0o644);
    let _ = crate::util::write_file_atomic(&ctx.cfg.prefix_file, kept.as_bytes(), mode);
}

pub fn prefix_seen(ctx: &Ctx, ip: &str) -> bool {
    let prefix = prefix_of(ip);
    if prefix.is_empty() {
        return false;
    }
    let text = match fs::read_to_string(&ctx.cfg.prefix_file) {
        Ok(t) => t,
        Err(_) => return false,
    };
    text.lines().any(|line| {
        let mut fields = line.split('\t');
        let _ = fields.next();
        fields.next().map(|p| p == prefix).unwrap_or(false)
    })
}

pub fn prefix_record(ctx: &Ctx, ip: &str) {
    let prefix = prefix_of(ip);
    if prefix.is_empty() {
        return;
    }
    let _ = fs::create_dir_all(&ctx.cfg.state_dir);
    if let Ok(mut f) = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&ctx.cfg.prefix_file)
    {
        let _ = writeln!(f, "{}\t{}", now_epoch(), prefix);
    }
}

pub fn write_last_result(ctx: &Ctx, ok: bool, epoch: i64) {
    let _ = fs::write(
        &ctx.cfg.result_file,
        format!("{}\t{}\n", if ok { "ok" } else { "fail" }, epoch),
    );
}

pub fn write_last_rotate(ctx: &Ctx, epoch: i64) {
    let _ = fs::write(&ctx.cfg.last_file, format!("{}\n", epoch));
}

pub fn read_trim_opt(path: &Path) -> Option<String> {
    read_trim(path).into()
}

pub fn parse_u64_file(path: &Path) -> i64 {
    fs::read_to_string(path)
        .ok()
        .map(|s| s.trim_end_matches('\n').to_string())
        .and_then(|s| if !s.is_empty() && s.chars().all(|c| c.is_ascii_digit()) { s.parse().ok() } else { None })
        .unwrap_or(0)
}

pub fn format_seconds_for_history(epoch: i64) -> String {
    format_local_datetime(epoch)
}

pub fn ensure_no_sleep(_: &Ctx) -> Res<()> {
    sleep_ms(0)
}

pub fn clean_for_display(s: &str) -> String {
    clean_text(s, 320)
}
