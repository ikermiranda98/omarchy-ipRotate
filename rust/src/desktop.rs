use std::collections::HashMap;
use std::fs;
use std::path::Path;

use crate::config::{env_nonempty, is_executable, which};
use crate::util::shell_split_first;

/// Reads a .desktop [Desktop Entry] key, like the bash `desktop_field` awk.
pub fn desktop_field(path: &Path, key: &str) -> Option<String> {
    let content = fs::read_to_string(path).ok()?;
    let mut sec = false;
    for raw in content.split('\n') {
        if raw.starts_with('[') {
            sec = raw == "[Desktop Entry]";
            continue;
        }
        if !sec {
            continue;
        }
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        let prefix = format!("{}=", key);
        if let Some(rest) = line.strip_prefix(&prefix) {
            return Some(rest.to_string());
        }
    }
    None
}

/// Tokenizes an Exec= line respecting single/double quotes and escapes.
pub fn split_exec_tokens(exec_line: &str) -> Vec<String> {
    let chars: Vec<char> = exec_line.chars().collect();
    let mut tokens = Vec::new();
    let mut token = String::new();
    let mut quote: Option<char> = None;
    let mut idx = 0usize;
    while idx < chars.len() {
        let c = chars[idx];
        if let Some(q) = quote {
            if c == q {
                quote = None;
            } else if c == '\\' && q == '"' && idx + 1 < chars.len() {
                idx += 1;
                token.push(chars[idx]);
            } else {
                token.push(c);
            }
        } else {
            match c {
                '"' | '\'' => quote = Some(c),
                ' ' | '\t' => {
                    if !token.is_empty() {
                        tokens.push(std::mem::take(&mut token));
                    }
                }
                '\\' => {
                    if idx + 1 < chars.len() {
                        idx += 1;
                        token.push(chars[idx]);
                    }
                }
                _ => token.push(c),
            }
        }
        idx += 1;
    }
    if !token.is_empty() {
        tokens.push(token);
    }
    tokens
}

fn is_env_assignment(tok: &str) -> bool {
    let mut chars = tok.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphabetic() || c == '_' => {}
        _ => return false,
    }
    for c in chars {
        if c == '=' {
            return true;
        }
        if !(c.is_ascii_alphanumeric() || c == '_') {
            return false;
        }
    }
    false
}

/// Index of the real command in tokens (skipping env and VAR=value).
pub fn desktop_find_cmd_index(tokens: &[String]) -> Option<usize> {
    let n = tokens.len();
    if n == 0 {
        return None;
    }
    let mut idx = 0usize;
    if basename(&tokens[0]) == "env" {
        idx = 1;
        while idx < n {
            let tok = &tokens[idx];
            if tok == "-u" || tok == "-C" || tok == "-S" {
                idx += 2;
                continue;
            }
            if tok.starts_with('-') || is_env_assignment(tok) {
                idx += 1;
                continue;
            }
            break;
        }
    }
    if idx < n {
        Some(idx)
    } else {
        None
    }
}

pub fn basename(value: &str) -> &str {
    value.rsplit('/').next().unwrap_or(value)
}

pub fn is_flatpak_id(tok: &str) -> bool {
    let mut parts = tok.split('.');
    let first = match parts.next() {
        Some(p) if !p.is_empty() => p,
        _ => return false,
    };
    if !first
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return false;
    }
    let mut count = 0;
    for part in parts {
        if part.is_empty() {
            return false;
        }
        if !part
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        {
            return false;
        }
        count += 1;
    }
    count >= 1
}

/// Returns (prefix tokens, command) for a .desktop Exec line.
pub fn desktop_launch_prefix(path: &Path) -> Option<(Vec<String>, String)> {
    let line = desktop_field(path, "Exec")?;
    if line.is_empty() {
        return None;
    }
    let tokens = split_exec_tokens(&line);
    let idx = desktop_find_cmd_index(&tokens)?;
    let command = tokens[idx].clone();
    let base = basename(&command);
    if base == "flatpak" {
        for (i, tok) in tokens.iter().enumerate().skip(idx + 1) {
            if is_flatpak_id(tok) {
                return Some((tokens[..=i].to_vec(), command));
            }
        }
        return None;
    }
    Some((tokens[..=idx].to_vec(), command))
}

pub fn desktop_flatpak_app_id(path: &Path) -> Option<String> {
    let line = desktop_field(path, "Exec")?;
    if line.is_empty() {
        return None;
    }
    let tokens = split_exec_tokens(&line);
    let idx = desktop_find_cmd_index(&tokens)?;
    if basename(&tokens[idx]) != "flatpak" {
        return None;
    }
    for tok in tokens.iter().skip(idx + 1) {
        if is_flatpak_id(tok) {
            return Some(tok.clone());
        }
    }
    None
}

fn match_ci<'a>(value: &str, table: &'a [(&[&str], &'a str)]) -> Option<&'a str> {
    let low = value.to_ascii_lowercase();
    for (names, fam) in table {
        for n in names.iter() {
            if low == *n {
                return Some(*fam);
            }
        }
    }
    None
}

pub fn chromium_browser_family_for_id(id: &str) -> Option<&'static str> {
    const TABLE: &[(&[&str], &str)] = &[
        (
            &[
                "google-chrome.desktop",
                "google-chrome-stable.desktop",
                "com.google.chrome.desktop",
            ],
            "chrome-stable",
        ),
        (
            &[
                "google-chrome-beta.desktop",
                "com.google.chrome.beta.desktop",
            ],
            "chrome-beta",
        ),
        (
            &[
                "google-chrome-unstable.desktop",
                "google-chrome-dev.desktop",
                "com.google.chrome.unstable.desktop",
                "com.google.chrome.dev.desktop",
            ],
            "chrome-dev",
        ),
        (
            &[
                "google-chrome-canary.desktop",
                "com.google.chrome.canary.desktop",
            ],
            "chrome-canary",
        ),
        (
            &[
                "chromium.desktop",
                "chromium-browser.desktop",
                "org.chromium.chromium.desktop",
                "ungoogled-chromium.desktop",
                "io.github.ungoogled_software.ungoogled_chromium.desktop",
            ],
            "chromium-stable",
        ),
        (
            &[
                "chromium-beta.desktop",
                "org.chromium.chromium.beta.desktop",
            ],
            "chromium-beta",
        ),
        (
            &[
                "chromium-dev.desktop",
                "chromium-unstable.desktop",
                "org.chromium.chromium.dev.desktop",
                "org.chromium.chromium.unstable.desktop",
            ],
            "chromium-dev",
        ),
        (
            &[
                "brave.desktop",
                "brave-browser.desktop",
                "brave-browser-stable.desktop",
                "com.brave.browser.desktop",
                "com.brave.browser.stable.desktop",
            ],
            "brave-stable",
        ),
        (
            &[
                "brave-beta.desktop",
                "brave-browser-beta.desktop",
                "com.brave.browser.beta.desktop",
            ],
            "brave-beta",
        ),
        (
            &[
                "brave-nightly.desktop",
                "brave-browser-nightly.desktop",
                "com.brave.browser.nightly.desktop",
            ],
            "brave-nightly",
        ),
        (
            &[
                "microsoft-edge.desktop",
                "microsoft-edge-stable.desktop",
                "msedge.desktop",
                "msedge-stable.desktop",
                "com.microsoft.edge.desktop",
                "com.microsoft.edge.stable.desktop",
            ],
            "edge-stable",
        ),
        (
            &[
                "microsoft-edge-beta.desktop",
                "msedge-beta.desktop",
                "com.microsoft.edge.beta.desktop",
            ],
            "edge-beta",
        ),
        (
            &[
                "microsoft-edge-dev.desktop",
                "msedge-dev.desktop",
                "com.microsoft.edge.dev.desktop",
            ],
            "edge-dev",
        ),
        (
            &[
                "microsoft-edge-canary.desktop",
                "msedge-canary.desktop",
                "com.microsoft.edge.canary.desktop",
            ],
            "edge-canary",
        ),
        (
            &[
                "vivaldi.desktop",
                "vivaldi-stable.desktop",
                "com.vivaldi.vivaldi.desktop",
                "com.vivaldi.vivaldi.stable.desktop",
            ],
            "vivaldi-stable",
        ),
        (
            &[
                "vivaldi-snapshot.desktop",
                "vivaldi-beta.desktop",
                "com.vivaldi.vivaldi.snapshot.desktop",
            ],
            "vivaldi-snapshot",
        ),
        (
            &[
                "opera.desktop",
                "opera-stable.desktop",
                "com.opera.opera.desktop",
                "com.opera.browser.desktop",
                "com.opera.browser.stable.desktop",
            ],
            "opera-stable",
        ),
        (
            &[
                "opera-beta.desktop",
                "com.opera.opera.beta.desktop",
                "com.opera.browser.beta.desktop",
            ],
            "opera-beta",
        ),
        (
            &[
                "opera-developer.desktop",
                "opera-dev.desktop",
                "com.opera.opera.developer.desktop",
                "com.opera.browser.developer.desktop",
            ],
            "opera-developer",
        ),
    ];
    match_ci(id, TABLE)
}

pub fn chromium_browser_family_for_command(raw: &str) -> Option<&'static str> {
    if raw.is_empty() {
        return None;
    }
    let token = raw.to_ascii_lowercase();
    let base = basename(raw).to_ascii_lowercase();
    if token.contains('/') {
        let exact: Option<&'static str> = match token.as_str() {
            "/opt/google/chrome/chrome" | "/opt/google/chrome/google-chrome" => Some("chrome-stable"),
            "/opt/google/chrome-beta/chrome" => Some("chrome-beta"),
            "/opt/google/chrome-unstable/chrome" | "/opt/google/chrome-dev/chrome" => Some("chrome-dev"),
            "/opt/google/chrome-canary/chrome" => Some("chrome-canary"),
            "/usr/lib/chromium/chromium" | "/usr/lib/chromium-browser/chromium-browser" => {
                Some("chromium-stable")
            }
            "/opt/brave.com/brave/brave"
            | "/opt/brave-bin/brave"
            | "/opt/brave.com/brave/brave-browser" => Some("brave-stable"),
            "/opt/microsoft/msedge/msedge" | "/opt/microsoft/msedge/microsoft-edge" => {
                Some("edge-stable")
            }
            "/opt/microsoft/msedge-beta/msedge" => Some("edge-beta"),
            "/opt/microsoft/msedge-dev/msedge" => Some("edge-dev"),
            "/opt/microsoft/msedge-canary/msedge" => Some("edge-canary"),
            "/opt/vivaldi/vivaldi" | "/opt/vivaldi/vivaldi-bin" | "/opt/vivaldi-stable/vivaldi" => {
                Some("vivaldi-stable")
            }
            "/opt/vivaldi-snapshot/vivaldi-snapshot" | "/opt/vivaldi-snapshot/vivaldi" => {
                Some("vivaldi-snapshot")
            }
            "/usr/lib/opera/opera" | "/usr/lib/x86_64-linux-gnu/opera/opera" | "/opt/opera/opera" => {
                Some("opera-stable")
            }
            _ => None,
        };
        if exact.is_some() {
            return exact;
        }
    }
    let table: &[(&[&str], &str)] = &[
        (
            &[
                "google-chrome",
                "google-chrome-stable",
                "google-chrome-stable-bin",
            ],
            "chrome-stable",
        ),
        (
            &["google-chrome-beta", "google-chrome-beta-bin"],
            "chrome-beta",
        ),
        (
            &[
                "google-chrome-unstable",
                "google-chrome-dev",
                "google-chrome-unstable-bin",
                "google-chrome-dev-bin",
            ],
            "chrome-dev",
        ),
        (
            &["google-chrome-canary", "google-chrome-canary-bin"],
            "chrome-canary",
        ),
        (
            &["chromium", "chromium-browser", "ungoogled-chromium"],
            "chromium-stable",
        ),
        (&["chromium-beta"], "chromium-beta"),
        (&["chromium-dev", "chromium-unstable"], "chromium-dev"),
        (
            &["brave", "brave-browser", "brave-browser-stable"],
            "brave-stable",
        ),
        (&["brave-beta", "brave-browser-beta"], "brave-beta"),
        (&["brave-nightly", "brave-browser-nightly"], "brave-nightly"),
        (
            &[
                "microsoft-edge",
                "microsoft-edge-stable",
                "msedge",
                "msedge-stable",
            ],
            "edge-stable",
        ),
        (&["microsoft-edge-beta", "msedge-beta"], "edge-beta"),
        (&["microsoft-edge-dev", "msedge-dev"], "edge-dev"),
        (
            &["microsoft-edge-canary", "msedge-canary"],
            "edge-canary",
        ),
        (&["vivaldi", "vivaldi-stable", "vivaldi-bin"], "vivaldi-stable"),
        (
            &["vivaldi-snapshot", "vivaldi-snapshot-bin"],
            "vivaldi-snapshot",
        ),
        (&["opera", "opera-stable"], "opera-stable"),
        (&["opera-beta"], "opera-beta"),
        (&["opera-developer", "opera-dev"], "opera-developer"),
    ];
    match_ci(&base, table)
}

pub fn chromium_browser_family_for_flatpak_id(value: &str) -> Option<&'static str> {
    let low = value.to_ascii_lowercase();
    let table: &[(&[&str], &str)] = &[
        (&["com.google.chrome"], "chrome-stable"),
        (&["com.google.chrome.beta"], "chrome-beta"),
        (
            &["com.google.chrome.unstable", "com.google.chrome.dev"],
            "chrome-dev",
        ),
        (&["com.google.chrome.canary"], "chrome-canary"),
        (
            &[
                "org.chromium.chromium",
                "io.github.ungoogled_software.ungoogled_chromium",
            ],
            "chromium-stable",
        ),
        (&["org.chromium.chromium.beta"], "chromium-beta"),
        (
            &["org.chromium.chromium.dev", "org.chromium.chromium.unstable"],
            "chromium-dev",
        ),
        (&["com.brave.browser"], "brave-stable"),
        (&["com.brave.browser.beta"], "brave-beta"),
        (&["com.brave.browser.nightly"], "brave-nightly"),
        (
            &["com.microsoft.edge", "com.microsoft.edge.stable"],
            "edge-stable",
        ),
        (&["com.microsoft.edge.beta"], "edge-beta"),
        (&["com.microsoft.edge.dev"], "edge-dev"),
        (&["com.microsoft.edge.canary"], "edge-canary"),
        (&["com.vivaldi.vivaldi"], "vivaldi-stable"),
        (&["com.vivaldi.vivaldi.snapshot"], "vivaldi-snapshot"),
        (
            &["com.opera.opera", "com.opera.browser"],
            "opera-stable",
        ),
        (
            &["com.opera.opera.beta", "com.opera.browser.beta"],
            "opera-beta",
        ),
        (
            &[
                "com.opera.opera.developer",
                "com.opera.browser.developer",
            ],
            "opera-developer",
        ),
    ];
    for (names, fam) in table {
        for n in names.iter() {
            if low == *n {
                return Some(fam);
            }
        }
    }
    None
}

pub fn chromium_browser_family_for_process_path(path: &str) -> Option<&'static str> {
    if path.is_empty() {
        return None;
    }
    if let Some(f) = chromium_browser_family_for_command(path) {
        return Some(f);
    }
    let rest = path.strip_prefix('/').unwrap_or(path);
    let mut rest = rest;
    while !rest.is_empty() {
        let (seg, has_more) = match rest.find('/') {
            Some(i) => (&rest[..i], true),
            None => (rest, false),
        };
        if seg.contains('.') && !seg.contains(".so") && !seg.ends_with(".bin") {
            if let Some(f) = chromium_browser_family_for_flatpak_id(seg) {
                return Some(f);
            }
        }
        if !has_more {
            break;
        }
        rest = &rest[seg.len() + 1..];
    }
    None
}

pub fn chromium_browser_family_for_desktop(id: &str, file: &Path) -> Option<&'static str> {
    if let Some(f) = chromium_browser_family_for_id(id) {
        return Some(f);
    }
    let line = desktop_field(file, "Exec")?;
    if line.is_empty() {
        return None;
    }
    let tokens = split_exec_tokens(&line);
    let idx = desktop_find_cmd_index(&tokens)?;
    let cmd = &tokens[idx];
    if basename(cmd) == "flatpak" {
        for tok in tokens.iter().skip(idx + 1) {
            if is_flatpak_id(tok) {
                return chromium_browser_family_for_flatpak_id(tok);
            }
        }
        return None;
    }
    chromium_browser_family_for_command(cmd)
}

pub fn browser_scope_prefix_for_family(family: &str) -> &'static str {
    match family {
        "chrome-stable" => "app-com.google.Chrome",
        "chrome-beta" => "app-com.google.Chrome.beta",
        "chrome-dev" => "app-com.google.Chrome.unstable",
        "chrome-canary" => "app-com.google.Chrome.canary",
        "chromium-stable" => "app-org.chromium.Chromium",
        "chromium-beta" => "app-org.chromium.Chromium.beta",
        "chromium-dev" => "app-org.chromium.Chromium.unstable",
        "brave-stable" => "app-com.brave.Browser",
        "brave-beta" => "app-com.brave.Browser.beta",
        "brave-nightly" => "app-com.brave.Browser.nightly",
        "edge-stable" => "app-com.microsoft.Edge",
        "edge-beta" => "app-com.microsoft.Edge.beta",
        "edge-dev" => "app-com.microsoft.Edge.dev",
        "edge-canary" => "app-com.microsoft.Edge.canary",
        "vivaldi-stable" => "app-com.vivaldi.Vivaldi",
        "vivaldi-snapshot" => "app-com.vivaldi.Vivaldi.snapshot",
        "opera-stable" => "app-com.opera.Opera",
        "opera-beta" => "app-com.opera.Opera.beta",
        "opera-developer" => "app-com.opera.Opera.developer",
        _ => "app-warp-browser",
    }
}

pub fn browser_family_extra_needles(family: &str) -> &'static [&'static str] {
    match family {
        "chrome-stable" => &["/opt/google/chrome/chrome"],
        "chrome-beta" => &["/opt/google/chrome-beta/chrome"],
        "chrome-dev" => &["/opt/google/chrome-unstable/chrome"],
        "chrome-canary" => &["/opt/google/chrome-canary/chrome"],
        "chromium-stable" => &[
            "/usr/lib/chromium/chromium",
            "/usr/lib/chromium-browser/chromium-browser",
        ],
        "chromium-beta" | "chromium-dev" => &["/usr/lib/chromium/chromium"],
        "brave-stable" | "brave-beta" | "brave-nightly" => {
            &["/opt/brave.com/brave/brave", "/opt/brave-bin/brave"]
        }
        "edge-stable" => &["/opt/microsoft/msedge/msedge"],
        "edge-beta" => &["/opt/microsoft/msedge-beta/msedge"],
        "edge-dev" => &["/opt/microsoft/msedge-dev/msedge"],
        "edge-canary" => &["/opt/microsoft/msedge-canary/msedge"],
        "vivaldi-stable" => &["/opt/vivaldi/vivaldi", "/opt/vivaldi/vivaldi-bin"],
        "vivaldi-snapshot" => &[
            "/opt/vivaldi-snapshot/vivaldi-snapshot",
            "/opt/vivaldi-snapshot/vivaldi",
        ],
        "opera-stable" | "opera-beta" | "opera-developer" => &[
            "/usr/lib/opera/opera",
            "/usr/lib/x86_64-linux-gnu/opera/opera",
            "/opt/opera/opera",
        ],
        _ => &[],
    }
}

fn valid_locale_item(item: &str) -> bool {
    let b = item.as_bytes();
    let mut i = 0usize;
    let n = b.len();
    while i < n && b[i].is_ascii_alphabetic() {
        i += 1;
    }
    let letters = i;
    if !(2..=3).contains(&letters) {
        return false;
    }
    if i < n && (b[i] == b'-' || b[i] == b'_') {
        if i + 2 >= n || !b[i + 1].is_ascii_alphabetic() || !b[i + 2].is_ascii_alphabetic() {
            return false;
        }
        i += 3;
    }
    if i < n && b[i] == b'@' {
        i += 1;
        let start = i;
        while i < n && (b[i].is_ascii_alphanumeric() || b[i] == b'_' || b[i] == b'-') {
            i += 1;
        }
        if i == start {
            return false;
        }
    }
    if i < n && b[i] == b'.' {
        i += 1;
        let start = i;
        while i < n && (b[i].is_ascii_alphanumeric() || b[i] == b'_' || b[i] == b'-') {
            i += 1;
        }
        if i == start {
            return false;
        }
    }
    i == n
}

fn desktop_language_list() -> Vec<String> {
    let file = env_nonempty("OMARCHY_LANGUAGE_FILE").unwrap_or_else(|| {
        let config_home = env_nonempty("XDG_CONFIG_HOME").unwrap_or_else(|| {
            format!(
                "{}/.config",
                env_nonempty("HOME").unwrap_or_else(|| "/".to_string())
            )
        });
        format!("{}/omarchy/language", config_home)
    });
    let mut raw: Vec<String> = Vec::new();
    if let Ok(content) = fs::read_to_string(&file) {
        let first = content.split('\n').next().unwrap_or("");
        let cleaned: String = first.chars().filter(|c| !c.is_whitespace() && *c != '\r').collect();
        if !cleaned.is_empty() {
            raw.push(cleaned);
        }
    }
    if raw.is_empty() {
        if let Some(lang) = env_nonempty("LANGUAGE") {
            for p in lang.split(':') {
                raw.push(p.to_string());
            }
        }
        raw.push(env_nonempty("LC_ALL").unwrap_or_default());
        raw.push(env_nonempty("LC_MESSAGES").unwrap_or_default());
        raw.push(env_nonempty("LANG").unwrap_or_default());
    }
    let mut candidates: Vec<String> = Vec::new();
    for item in raw {
        if !valid_locale_item(&item) {
            continue;
        }
        let locale = item.split('.').next().unwrap_or("").replacen('-', "_", 1);
        candidates.push(locale.clone());
        let base = locale.split('@').next().unwrap_or("").to_string();
        if base != locale {
            candidates.push(base.clone());
        }
        let lang = base.split('_').next().unwrap_or("").to_string();
        if lang != base {
            candidates.push(lang);
        }
    }
    let mut out: Vec<String> = Vec::new();
    for item in candidates {
        if item.is_empty() || out.iter().any(|x| x == &item) {
            continue;
        }
        out.push(item);
    }
    out
}

pub fn desktop_language_candidates() -> String {
    desktop_language_list().join("|")
}

fn desktop_matches_desktop(list: &str, desktops: &str) -> bool {
    let hay = format!(":{}:", desktops);
    for part in list.split(';') {
        if !part.is_empty() && hay.contains(&format!(":{}:", part)) {
            return true;
        }
    }
    false
}

/// Parses the fields shown in the app list (Name/Icon/Comment with locales).
pub fn parse_desktop_meta(
    path: &Path,
    desktops: &str,
    candidates: &[String],
) -> Option<(String, String, String)> {
    let content = fs::read_to_string(path).ok()?;
    let mut sec = false;
    let mut dtype = String::new();
    let mut name = String::new();
    let mut icon = String::new();
    let mut comment = String::new();
    let mut exec = String::new();
    let mut hidden = false;
    let mut only = String::new();
    let mut notshow = String::new();
    let mut name_loc: HashMap<String, String> = HashMap::new();
    let mut comment_loc: HashMap<String, String> = HashMap::new();
    for raw in content.split('\n') {
        if raw.starts_with('[') {
            if raw == "[Desktop Entry]" {
                sec = true;
            } else if sec {
                sec = false;
            }
            continue;
        }
        if !sec {
            continue;
        }
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        let eq = match line.find('=') {
            Some(i) => i,
            None => continue,
        };
        if eq == 0 {
            continue;
        }
        let k = &line[..eq];
        let v = &line[eq + 1..];
        if k == "Type" {
            dtype = v.to_string();
        } else if k == "Name" && name.is_empty() {
            name = v.to_string();
        } else if k == "Exec" && exec.is_empty() {
            exec = v.to_string();
        } else if k == "Icon" && icon.is_empty() {
            icon = v.to_string();
        } else if k == "Comment" && comment.is_empty() {
            comment = v.to_string();
        } else if k == "NoDisplay" && v == "true" {
            hidden = true;
        } else if k == "Hidden" && v == "true" {
            hidden = true;
        } else if k == "OnlyShowIn" {
            only = v.to_string();
        } else if k == "NotShowIn" {
            notshow = v.to_string();
        } else if let Some(loc) = k
            .strip_prefix("Name[")
            .and_then(|rest| rest.strip_suffix(']'))
            .filter(|loc| !loc.is_empty())
        {
            let entry = name_loc.entry(loc.to_string()).or_default();
            if entry.is_empty() {
                *entry = v.to_string();
            }
        } else if let Some(loc) = k
            .strip_prefix("Comment[")
            .and_then(|rest| rest.strip_suffix(']'))
            .filter(|loc| !loc.is_empty())
        {
            let entry = comment_loc.entry(loc.to_string()).or_default();
            if entry.is_empty() {
                *entry = v.to_string();
            }
        }
    }
    if !dtype.is_empty() && dtype != "Application" {
        hidden = true;
    }
    if !only.is_empty() && !desktop_matches_desktop(&only, desktops) {
        hidden = true;
    }
    if !notshow.is_empty() && desktop_matches_desktop(&notshow, desktops) {
        hidden = true;
    }
    if hidden || name.is_empty() || exec.is_empty() {
        return None;
    }
    let mut final_name = name;
    let mut final_comment = comment;
    for loc in candidates {
        if let Some(v) = name_loc.get(loc) {
            if !v.is_empty() {
                final_name = v.clone();
                break;
            }
        }
    }
    for loc in candidates {
        if let Some(v) = comment_loc.get(loc) {
            if !v.is_empty() {
                final_comment = v.clone();
                break;
            }
        }
    }
    Some((
        final_name.replace('\t', " "),
        icon.replace('\t', " "),
        final_comment.replace('\t', " "),
    ))
}

/// Mimics bash `command -v` returning the argument/absolute path for launch wrappers.
pub fn resolve_command_path(tok: &str) -> Option<String> {
    if tok.is_empty() {
        return None;
    }
    if tok.contains('/') {
        if is_executable(Path::new(tok)) {
            return Some(tok.to_string());
        }
        return None;
    }
    which(tok).map(|p| p.to_string_lossy().to_string())
}

pub fn split_first(s: &str) -> (String, String) {
    shell_split_first(s)
}
