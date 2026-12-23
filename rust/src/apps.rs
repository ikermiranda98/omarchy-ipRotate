use std::collections::HashSet;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use crate::bypass::{app_id_is_chrome, chrome_desired_state};
use crate::config::{env_nonempty, Ctx, PLUGIN_ID};
use crate::desktop::{
    chromium_browser_family_for_desktop, desktop_language_candidates, parse_desktop_meta,
};
use crate::history::{apps_state_has, plugin_state_has};
use crate::plugins::{plugin_needles, manifest_metadata};
use crate::util::{valid_plugin_id, Res};

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            '\n' => out.push_str("\\n"),
            other => out.push(other),
        }
    }
    out
}

fn collect_desktop_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let rd = match fs::read_dir(dir) {
        Ok(r) => r,
        Err(_) => return,
    };
    for ent in rd.flatten() {
        let path = ent.path();
        let meta = match fs::symlink_metadata(&path) {
            Ok(m) => m,
            Err(_) => continue,
        };
        if meta.file_type().is_dir() {
            collect_desktop_files(&path, out);
        } else if meta.file_type().is_file() {
            let is_desktop = path
                .file_name()
                .and_then(|n| n.to_str())
                .map(|n| n.ends_with(".desktop"))
                .unwrap_or(false);
            if is_desktop {
                out.push(path);
            }
        }
    }
}

fn sort_desktop_files(paths: &mut Vec<PathBuf>) {
    use std::io::Write;
    use std::os::unix::ffi::OsStrExt;
    use std::process::{Command, Stdio};

    if paths.len() < 2 {
        return;
    }
    let mut input: Vec<u8> = Vec::new();
    for p in paths.iter() {
        input.extend_from_slice(p.as_os_str().as_bytes());
        input.push(0);
    }
    let sorted = (|| -> Option<Vec<PathBuf>> {
        let mut child = Command::new("sort")
            .arg("-z")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let mut stdin = child.stdin.take()?;
        let writer = std::thread::spawn(move || {
            let _ = stdin.write_all(&input);
        });
        let out = child.wait_with_output().ok()?;
        let _ = writer.join();
        if !out.status.success() {
            return None;
        }
        let mut result = Vec::new();
        for chunk in out.stdout.split(|b| *b == 0) {
            if chunk.is_empty() {
                continue;
            }
            result.push(PathBuf::from(std::ffi::OsStr::from_bytes(chunk)));
        }
        Some(result)
    })();
    if let Some(list) = sorted {
        if list.len() == paths.len() {
            *paths = list;
            return;
        }
    }
    // Fallback: byte ordering equivalent to LC_ALL=C sort -z.
    paths.sort_by(|a, b| a.as_os_str().as_bytes().cmp(b.as_os_str().as_bytes()));
}

fn browser_search_dirs(ctx: &Ctx) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    for d in &ctx.cfg.data_dirs {
        dirs.push(d.join("applications"));
    }
    dirs
}

fn plugin_manifest_entries(ctx: &Ctx) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for base in &ctx.cfg.plugin_dirs {
        if !base.is_dir() {
            continue;
        }
        let mut children: Vec<PathBuf> = Vec::new();
        if let Ok(rd) = fs::read_dir(base) {
            for ent in rd.flatten() {
                let p = ent.path();
                if p.is_dir() {
                    let m = p.join("manifest.json");
                    if m.is_file() {
                        children.push(m);
                    }
                }
            }
        }
        children.sort_by(|a, b| a.as_os_str().as_bytes().cmp(b.as_os_str().as_bytes()));
        out.extend(children);
    }
    out
}

pub fn list_apps_mode(ctx: &Ctx) -> Res<()> {
    let desktops = format!(
        "{}:{}:{}",
        env_nonempty("XDG_CURRENT_DESKTOP").unwrap_or_default(),
        env_nonempty("XDG_SESSION_DESKTOP").unwrap_or_default(),
        env_nonempty("DESKTOP_SESSION").unwrap_or_default()
    );
    let lang_raw = desktop_language_candidates();
    let candidates: Vec<String> = if lang_raw.is_empty() {
        Vec::new()
    } else {
        lang_raw.split('|').map(|s| s.to_string()).collect()
    };

    let mut dirs: Vec<PathBuf> = vec![ctx.cfg.apps_desktop_dir.clone()];
    dirs.extend(browser_search_dirs(ctx));
    match std::env::var("HOME") {
        Ok(home) if !home.is_empty() => {
            dirs.push(PathBuf::from(home).join(".nix-profile/share/applications"));
        }
        Ok(_) | Err(_) => {
            dirs.push(PathBuf::from("/.nix-profile/share/applications"));
        }
    }

    let mut seen: HashSet<String> = HashSet::new();
    let mut json_items: Vec<String> = Vec::new();
    let mut text_rows: Vec<(bool, String, String)> = Vec::new();
    let mut first = true;

    let mut chrome_state: Option<String> = None;

    for dir in &dirs {
        if !dir.is_dir() {
            continue;
        }
        let mut files = Vec::new();
        collect_desktop_files(dir, &mut files);
        files.sort_by(|a, b| a.as_os_str().as_bytes().cmp(b.as_os_str().as_bytes()));
        sort_desktop_files(&mut files);
        for file in files {
            let rel = match file.strip_prefix(dir) {
                Ok(r) => r,
                Err(_) => continue,
            };
            let rel_str = rel.to_string_lossy();
            let id = rel_str.replace('/', "-");
            if id.is_empty() || seen.contains(&id) {
                continue;
            }
            seen.insert(id.clone());
            let parsed = match parse_desktop_meta(&file, &desktops, &candidates) {
                Some(p) => p,
                None => continue,
            };
            let (name, icon, comment) = parsed;
            let mut excluded = false;
            let browser_family: String;
            if app_id_is_chrome(&id) {
                browser_family = chromium_browser_family_for_desktop(&id, &file)
                    .unwrap_or("chrome-stable")
                    .to_string();
                if chrome_state.is_none() {
                    chrome_state = Some(chrome_desired_state(ctx));
                }
                if chrome_state.as_deref() == Some("on") {
                    excluded = true;
                }
            } else {
                browser_family = chromium_browser_family_for_desktop(&id, &file)
                    .unwrap_or("")
                    .to_string();
                if apps_state_has(ctx, &id) {
                    excluded = true;
                }
            }
            let is_browser = !browser_family.is_empty();
            if ctx.cfg.json_out {
                if !first {
                    json_items.push(",".to_string());
                }
                first = false;
                json_items.push(format!(
                    "{{\"id\":\"{}\",\"kind\":\"app\",\"name\":\"{}\",\"icon\":\"{}\",\"comment\":\"{}\",\"chrome\":{},\"browser\":\"{}\",\"excluded\":{}}}",
                    json_escape(&id),
                    json_escape(&name),
                    json_escape(&icon),
                    json_escape(&comment),
                    if is_browser { "true" } else { "false" },
                    json_escape(&browser_family),
                    if excluded { "true" } else { "false" }
                ));
            } else {
                text_rows.push((excluded, id, name));
            }
        }
    }

    let mut plugin_seen: HashSet<String> = HashSet::new();
    for manifest in plugin_manifest_entries(ctx) {
        let (pid, pname, pdesc) = manifest_metadata(&manifest);
        if !valid_plugin_id(&pid) {
            continue;
        }
        if pid == PLUGIN_ID {
            continue;
        }
        if plugin_seen.contains(&pid) {
            continue;
        }
        plugin_seen.insert(pid.clone());
        let (needles, units) = plugin_needles(ctx, &pid);
        if needles.is_empty() && units.is_empty() {
            continue;
        }
        let name = if pname.is_empty() { pid.clone() } else { pname };
        let excluded = plugin_state_has(ctx, &pid);
        if ctx.cfg.json_out {
            if !first {
                json_items.push(",".to_string());
            }
            first = false;
            json_items.push(format!(
                "{{\"id\":\"{}\",\"kind\":\"plugin\",\"name\":\"{}\",\"icon\":\"application-x-addon\",\"comment\":\"{}\",\"chrome\":false,\"browser\":\"\",\"excluded\":{}}}",
                json_escape(&pid),
                json_escape(&name),
                json_escape(&pdesc),
                if excluded { "true" } else { "false" }
            ));
        } else {
            text_rows.push((excluded, pid, name));
        }
    }

    if ctx.cfg.json_out {
        println!("[{}]", json_items.join(""));
    } else {
        for (excluded, id, name) in text_rows {
            println!("{}\t{}\t{}", if excluded { "excluida" } else { "incluida" }, id, name);
        }
    }
    Ok(())
}

#[allow(dead_code)]
pub fn unused(_p: &Path) {
    let _ = env_nonempty("");
}
