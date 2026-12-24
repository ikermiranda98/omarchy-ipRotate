use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::bypass::{
    app_id_is_chrome, app_is_our_override, chrome_desktop_is_ours, chrome_restore_launcher,
    restore_app_desktop_original,
};
use crate::config::{command_exists, is_executable, Ctx};
use crate::plugins::{PLUGIN_DROPIN_MARK, PLUGIN_DROPIN_NAME};
use crate::policy::{systemctl_is_active, systemctl_is_enabled};
use crate::sudoers::{rule_works, sudo_nopasswd_can, sudo_run};
use crate::util::{euid, isatty, run_capture_secs, Error, Res};
use crate::warp::{detect_iface, warp_cli};

fn path_present(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

fn file_contains(path: &PathBuf, needle: &str) -> bool {
    match fs::read(path) {
        Ok(data) => {
            let n = needle.as_bytes();
            !n.is_empty() && data.windows(n.len()).any(|w| w == n)
        }
        Err(_) => false,
    }
}

pub fn cleanup_plugin_dropins(ctx: &Ctx) -> (Vec<String>, bool) {
    let mut units = Vec::new();
    let mut ok = true;
    let base = &ctx.cfg.plugin_unit_dir;
    if !base.is_dir() {
        return (units, ok);
    }
    let rd = match fs::read_dir(base) {
        Ok(r) => r,
        Err(_) => return (units, false),
    };
    for ent in rd.flatten() {
        let ft = match ent.file_type() {
            Ok(t) => t,
            Err(_) => continue,
        };
        if !ft.is_dir() {
            continue;
        }
        let dir = ent.path();
        let file = dir.join(PLUGIN_DROPIN_NAME);
        match fs::symlink_metadata(&file) {
            Ok(m) if m.file_type().is_file() => {}
            _ => continue,
        }
        if !file_contains(&file, PLUGIN_DROPIN_MARK) {
            continue;
        }
        if let Some(name) = dir.file_name().and_then(|n| n.to_str()) {
            if let Some(unit) = name.strip_suffix(".d") {
                if !unit.is_empty() {
                    units.push(unit.to_string());
                }
            }
        }
        let _ = fs::remove_file(&file);
        if path_present(&file) {
            ok = false;
        }
        let _ = fs::remove_dir(&dir);
        if path_present(&dir) {
            let empty = fs::read_dir(&dir)
                .map(|mut it| it.next().is_none())
                .unwrap_or(false);
            if empty {
                ok = false;
            }
        }
    }
    units.sort();
    units.dedup();
    (units, ok)
}

fn remove_plugin_data_wrappers(ctx: &Ctx) -> bool {
    let mut ok = true;
    let mut parents: Vec<PathBuf> = Vec::new();
    for file in [&ctx.cfg.apps_wrapper, &ctx.cfg.apps_browser_wrapper] {
        let _ = fs::remove_file(file);
        if path_present(file) {
            ok = false;
        }
        if let Some(parent) = file.parent() {
            if !parents.iter().any(|p| p == parent) {
                parents.push(parent.to_path_buf());
            }
        }
    }
    for parent in parents {
        let is_plugin_dir = parent
            .file_name()
            .and_then(|s| s.to_str())
            .map(|s| s == "omarchy-iprotate")
            .unwrap_or(false);
        if is_plugin_dir {
            let _ = fs::remove_dir_all(&parent);
            if path_present(&parent) {
                ok = false;
            }
        } else {
            let _ = fs::remove_dir(&parent);
        }
    }
    ok
}

fn remove_launchers(ctx: &Ctx) -> bool {
    let desktop = ctx.cfg.apps_desktop_dir.join("omarchy-iprotate.desktop");
    let _ = fs::remove_file(&desktop);
    let mut ok = !path_present(&desktop);
    let data_home = match ctx.cfg.apps_desktop_dir.parent() {
        Some(p) => p,
        None => return ok,
    };
    let icon = data_home
        .join("icons")
        .join("hicolor")
        .join("scalable")
        .join("apps")
        .join("omarchy-iprotate.svg");
    let _ = fs::remove_file(&icon);
    if path_present(&icon) {
        ok = false;
    }
    let mut dir = icon.parent().map(Path::to_path_buf);
    while let Some(d) = dir {
        if d == data_home || !d.starts_with(data_home) {
            break;
        }
        if fs::remove_dir(&d).is_err() {
            break;
        }
        dir = d.parent().map(Path::to_path_buf);
    }
    ok
}

fn systemctl_user_ok(args: &[&str], timeout_secs: u64) -> bool {
    let mut owned: Vec<String> = vec!["--user".into()];
    owned.extend(args.iter().map(|s| s.to_string()));
    run_capture_secs("systemctl", &owned, timeout_secs, &[])
        .map(|r| r.success)
        .unwrap_or(false)
}

fn proc_numeric_pids() -> Vec<String> {
    let mut out = Vec::new();
    if let Ok(rd) = fs::read_dir("/proc") {
        for ent in rd.flatten() {
            let name = ent.file_name();
            let name = name.to_string_lossy();
            if !name.is_empty() && name.bytes().all(|b| b.is_ascii_digit()) {
                out.push(name.to_string());
            }
        }
    }
    out.sort_by_key(|s| s.parse::<u32>().unwrap_or(0));
    out
}

fn proc_cgroup(pid: &str) -> String {
    fs::read_to_string(format!("/proc/{}/cgroup", pid))
        .unwrap_or_default()
        .lines()
        .find_map(|line| line.strip_prefix("0::"))
        .unwrap_or("")
        .trim()
        .to_string()
}

fn proc_uid(pid: &str) -> Option<u32> {
    fs::metadata(format!("/proc/{}", pid)).ok().map(|m| m.uid())
}

fn proc_args(pid: &str) -> Vec<String> {
    let raw = fs::read(format!("/proc/{}/cmdline", pid)).unwrap_or_default();
    raw.split(|b| *b == 0)
        .filter(|s| !s.is_empty())
        .map(|s| String::from_utf8_lossy(s).to_string())
        .collect()
}

fn proc_state(pid: &str) -> String {
    let content = fs::read_to_string(format!("/proc/{}/stat", pid)).unwrap_or_default();
    let idx = match content.rfind(") ") {
        Some(i) => i,
        None => return String::new(),
    };
    content[idx + 2..]
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_string()
}

/// A live (non-zombie) process. Zombies remain visible under /proc and keep
/// their old cgroup string (sometimes with "(deleted)") until reaped, but they
/// cannot be migrated and must not block cleanup.
fn proc_live(pid: &str) -> bool {
    if !Path::new(&format!("/proc/{}", pid)).exists() {
        return false;
    }
    !matches!(proc_state(pid).as_str(), "Z" | "X" | "x" | "")
}

fn is_tail_watcher(pid: &str) -> bool {
    let args = proc_args(pid);
    let first = match args.first() {
        Some(a) => Path::new(a)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(""),
        None => return false,
    };
    first == "tail" && args.iter().skip(1).any(|a| a.starts_with("--pid="))
}

fn stat_ppid(pid: &str) -> Option<String> {
    let content = fs::read_to_string(format!("/proc/{}/stat", pid)).ok()?;
    let idx = content.rfind(") ")?;
    let rest = &content[idx + 2..];
    let mut it = rest.split_whitespace();
    let _state = it.next()?;
    it.next().map(|s| s.to_string())
}

fn self_ancestors() -> BTreeSet<String> {
    let mut set = BTreeSet::new();
    let mut pid = std::process::id().to_string();
    for _ in 0..64 {
        if pid.is_empty() || pid == "0" || !set.insert(pid.clone()) {
            break;
        }
        match stat_ppid(&pid) {
            Some(ppid) if ppid != pid => pid = ppid,
            _ => break,
        }
    }
    set
}

fn cgroup_under(cg: &str, root: &str) -> bool {
    if cg.is_empty() || root.is_empty() {
        return false;
    }
    cg == root
        || cg
            .strip_prefix(root)
            .map(|rest| rest.starts_with('/'))
            .unwrap_or(false)
}

fn cgroup_dir(cg: &str) -> PathBuf {
    PathBuf::from("/sys/fs/cgroup").join(cg.trim_start_matches('/'))
}

fn ensure_restore_slice() -> Option<String> {
    for slice in ["app-graphical.slice", "app.slice"] {
        let _ = run_capture_secs(
            "systemctl",
            &[
                "--user".into(),
                "start".into(),
                slice.to_string(),
            ],
            10,
            &[],
        );
        let cg = unit_control_group(slice);
        if !cg.is_empty() && cgroup_dir(&cg).is_dir() {
            return Some(slice.to_string());
        }
    }
    None
}

fn start_restore_scope(
    slice: &str,
    pids: &[String],
    seq: u32,
) -> Option<(String, String)> {
    if pids.is_empty() || !command_exists("busctl") {
        return None;
    }
    let unit = format!("app-restored-{}-{}.scope", std::process::id(), seq);
    let mut args: Vec<String> = vec![
        "--user".into(),
        "call".into(),
        "org.freedesktop.systemd1".into(),
        "/org/freedesktop/systemd1".into(),
        "org.freedesktop.systemd1.Manager".into(),
        "StartTransientUnit".into(),
        "ssa(sv)a(sa(sv))".into(),
        unit.clone(),
        "fail".into(),
        "4".into(),
        "Description".into(),
        "s".into(),
        "Restored application".into(),
        "Slice".into(),
        "s".into(),
        slice.to_string(),
        "PIDs".into(),
        "au".into(),
        pids.len().to_string(),
    ];
    args.extend(pids.iter().cloned());
    args.push("CollectMode".into());
    args.push("s".into());
    args.push("inactive-or-failed".into());
    args.push("0".into());
    let ok = run_capture_secs("busctl", &args, 10, &[])
        .map(|r| r.success)
        .unwrap_or(false);
    if !ok {
        return None;
    }
    for _ in 0..40 {
        let cg = unit_control_group(&unit);
        if !cg.is_empty() {
            return Some((unit, cg));
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    None
}

fn non_tail_pids_matching<F: Fn(&str) -> bool>(
    ancestors: &BTreeSet<String>,
    matcher: &F,
) -> Vec<String> {
    let mut out = Vec::new();
    for pid in proc_numeric_pids() {
        if ancestors.contains(&pid) || !proc_live(&pid) {
            continue;
        }
        let cg = proc_cgroup(&pid);
        if cg.is_empty() || !matcher(&cg) {
            continue;
        }
        if is_tail_watcher(&pid) {
            continue;
        }
        out.push(pid);
    }
    out
}

fn any_pid_under(root: &str) -> bool {
    for pid in proc_numeric_pids() {
        if !proc_live(&pid) {
            continue;
        }
        let cg = proc_cgroup(&pid);
        if !cg.is_empty() && cgroup_under(&cg, root) {
            return true;
        }
    }
    false
}

/// Moves every non-tail process we own that currently matches `matcher` into
/// a transient leaf scope under `app-graphical.slice` (a slice itself has
/// active controllers, so direct writes to its cgroup.procs return EBUSY).
/// Returns true once no non-tail process matches anymore.
fn migrate_pids_matching<F: Fn(&str) -> bool>(
    uid: u32,
    slice: &str,
    ancestors: &BTreeSet<String>,
    matcher: &F,
    seq: &mut u32,
) -> bool {
    let mut stalled = 0u32;
    for _ in 0..30 {
        let mut groups: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for pid in proc_numeric_pids() {
            if ancestors.contains(&pid) || !proc_live(&pid) {
                continue;
            }
            if proc_uid(&pid) != Some(uid) || is_tail_watcher(&pid) {
                continue;
            }
            let cg = proc_cgroup(&pid);
            if cg.is_empty() || !matcher(&cg) {
                continue;
            }
            groups.entry(cg).or_default().push(pid);
        }
        if groups.is_empty() {
            return true;
        }
        let mut moved = false;
        for (src_cg, mut pids) in groups {
            let src_cg = src_cg.trim_end_matches('/').to_string();
            pids.retain(|p| {
                proc_live(p)
                    && proc_uid(p) == Some(uid)
                    && !is_tail_watcher(p)
                    && {
                        let cg = proc_cgroup(p);
                        !cg.is_empty() && cgroup_under(&cg, &src_cg)
                    }
            });
            if pids.is_empty() {
                continue;
            }
            *seq += 1;
            if let Some((_unit, new_cg)) = start_restore_scope(slice, &pids, *seq) {
                let new_cg = new_cg.trim_end_matches('/').to_string();
                let mut all_moved = false;
                for _ in 0..40 {
                    let mut all = true;
                    for pid in &pids {
                        if !proc_live(pid) {
                            continue;
                        }
                        let cg = proc_cgroup(pid);
                        if cg.is_empty() || !cgroup_under(&cg, &new_cg) {
                            all = false;
                            break;
                        }
                    }
                    if all {
                        all_moved = true;
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(25));
                }
                if !all_moved {
                    let still_here = pids.iter().any(|pid| {
                        proc_live(pid) && cgroup_under(&proc_cgroup(pid), &new_cg)
                    });
                    if still_here {
                        moved = true;
                    }
                } else {
                    moved = true;
                }
            }
        }
        if moved {
            stalled = 0;
        } else {
            stalled += 1;
        }
        if stalled >= 8 {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    non_tail_pids_matching(ancestors, matcher).is_empty()
}

fn kill_tail_watchers_matching<F: Fn(&str) -> bool>(
    uid: u32,
    ancestors: &BTreeSet<String>,
    matcher: &F,
) -> bool {
    let mut pids: Vec<String> = Vec::new();
    for pid in proc_numeric_pids() {
        if ancestors.contains(&pid) || !proc_live(&pid) {
            continue;
        }
        if proc_uid(&pid) != Some(uid) || !is_tail_watcher(&pid) {
            continue;
        }
        let cg = proc_cgroup(&pid);
        if cg.is_empty() || !matcher(&cg) {
            continue;
        }
        pids.push(pid);
    }
    for pid in &pids {
        if let Ok(p) = pid.parse::<i32>() {
            unsafe {
                libc::kill(p, libc::SIGTERM);
            }
        }
    }
    for _ in 0..20 {
        let alive = pids.iter().any(|pid| proc_live(pid) && is_tail_watcher(pid));
        if !alive {
            return true;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    for pid in &pids {
        if proc_live(pid) && is_tail_watcher(pid) {
            if let Ok(p) = pid.parse::<i32>() {
                unsafe {
                    libc::kill(p, libc::SIGKILL);
                }
            }
        }
    }
    std::thread::sleep(Duration::from_millis(50));
    !pids
        .iter()
        .any(|pid| proc_live(pid) && is_tail_watcher(pid))
}

fn user_scope_units() -> Vec<String> {
    let r = match run_capture_secs(
        "systemctl",
        &[
            "--user".into(),
            "list-units".into(),
            "--all".into(),
            "--type=scope".into(),
            "--plain".into(),
            "--no-legend".into(),
        ],
        10,
        &[],
    ) {
        Ok(r) if r.success => r,
        _ => return Vec::new(),
    };
    r.stdout
        .lines()
        .filter_map(|line| {
            line.split_whitespace()
                .find(|tok| tok.ends_with(".scope"))
        })
        .map(|u| u.to_string())
        .collect()
}

fn unit_control_group(unit: &str) -> String {
    run_capture_secs(
        "systemctl",
        &[
            "--user".into(),
            "show".into(),
            unit.into(),
            "-p".into(),
            "ControlGroup".into(),
            "--value".into(),
        ],
        5,
        &[],
    )
    .ok()
    .filter(|r| r.success)
    .map(|r| r.stdout.trim().to_string())
    .unwrap_or_default()
}

fn trace_scope_units(ctx: &Ctx) -> Vec<(String, String)> {
    let slice_cg = format!(
        "/{}",
        ctx.cfg.chrome_slice_path.trim_matches('/')
    );
    let mut out = Vec::new();
    for unit in user_scope_units() {
        let cg = unit_control_group(&unit);
        let by_name = unit.starts_with("warp-bypass-") || unit.starts_with("warp-restore-");
        if by_name || (!cg.is_empty() && cgroup_under(&cg, &slice_cg)) {
            out.push((unit, cg));
        }
    }
    out
}

fn unit_status(unit: &str) -> Option<(String, String, String)> {
    let r = run_capture_secs(
        "systemctl",
        &[
            "--user".into(),
            "show".into(),
            unit.into(),
            "-p".into(),
            "LoadState".into(),
            "-p".into(),
            "ActiveState".into(),
            "-p".into(),
            "ControlGroup".into(),
        ],
        5,
        &[],
    )
    .ok()?;
    if !r.success {
        return None;
    }
    let mut load = String::new();
    let mut active = String::new();
    let mut cg = String::new();
    for line in r.stdout.lines() {
        if let Some(v) = line.strip_prefix("LoadState=") {
            load = v.trim().to_string();
        } else if let Some(v) = line.strip_prefix("ActiveState=") {
            active = v.trim().to_string();
        } else if let Some(v) = line.strip_prefix("ControlGroup=") {
            cg = v.trim().to_string();
        }
    }
    Some((load, active, cg))
}

fn remove_empty_dirs(path: &Path) {
    let children: Vec<PathBuf> = fs::read_dir(path)
        .map(|rd| {
            rd.flatten()
                .filter(|ent| ent.file_type().map(|t| t.is_dir()).unwrap_or(false))
                .map(|ent| ent.path())
                .collect()
        })
        .unwrap_or_default();
    for child in children {
        remove_empty_dirs(&child);
    }
    let _ = fs::remove_dir(path);
}

fn stop_user_scope(unit: &str, old_cg: &str) -> bool {
    let _ = run_capture_secs(
        "systemctl",
        &["--user".into(), "stop".into(), unit.into()],
        10,
        &[],
    );
    let _ = run_capture_secs(
        "systemctl",
        &["--user".into(), "reset-failed".into(), unit.into()],
        5,
        &[],
    );
    let old_cg = old_cg.trim_end_matches('/');
    for _ in 0..40 {
        let mut gone = false;
        if let Some((load, active, cg)) = unit_status(unit) {
            let old_dir_gone = if old_cg.is_empty() {
                true
            } else {
                let dir = cgroup_dir(old_cg);
                if dir.exists() && !any_pid_under(old_cg) {
                    remove_empty_dirs(&dir);
                }
                !dir.exists()
            };
            let load_gone = load == "not-found"
                || (active == "inactive" && cg.is_empty() && old_dir_gone);
            if load_gone && cg.is_empty() && old_dir_gone {
                gone = true;
            }
        }
        if gone {
            return true;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    false
}

fn cleanup_chrome_slice(ctx: &Ctx) -> bool {
    let uid = ctx.cfg.uid;
    let ancestors = self_ancestors();
    let slice_cg = format!("/{}", ctx.cfg.chrome_slice_path.trim_matches('/'));
    let slice_dir = cgroup_dir(&slice_cg);
    let slice_matcher = |cg: &str| cgroup_under(cg, &slice_cg);
    let scopes = trace_scope_units(ctx);
    if !slice_dir.exists() && scopes.is_empty() && !any_pid_under(&slice_cg) {
        return true;
    }

    let mut ok = true;
    let mut seq = 0u32;

    let mut need_migrate = !non_tail_pids_matching(&ancestors, &slice_matcher).is_empty();
    if !need_migrate {
        for (_, cg) in &scopes {
            let cg = cg.trim_end_matches('/');
            if cg.is_empty() {
                continue;
            }
            let m = |p: &str| cgroup_under(p, cg);
            if !non_tail_pids_matching(&ancestors, &m).is_empty() {
                need_migrate = true;
                break;
            }
        }
    }
    let target_slice = if need_migrate {
        match ensure_restore_slice() {
            Some(s) => Some(s),
            None => {
                ok = false;
                None
            }
        }
    } else {
        None
    };

    if let Some(slice) = target_slice.as_deref() {
        if !migrate_pids_matching(
            uid,
            slice,
            &ancestors,
            &slice_matcher,
            &mut seq,
        ) {
            ok = false;
        }
    }

    for _ in 0..4 {
        let scopes = trace_scope_units(ctx);
        if scopes.is_empty() {
            break;
        }
        for (unit, cg) in scopes {
            let cg = cg.trim_end_matches('/').to_string();
            let scope_matcher = |p: &str| !cg.is_empty() && cgroup_under(p, &cg);
            let has_non_tail =
                !cg.is_empty() && !non_tail_pids_matching(&ancestors, &scope_matcher).is_empty();
            let safe = if !has_non_tail {
                true
            } else if let Some(slice) = target_slice.as_deref() {
                migrate_pids_matching(uid, slice, &ancestors, &scope_matcher, &mut seq)
            } else {
                false
            };
            if safe {
                if !cg.is_empty()
                    && !kill_tail_watchers_matching(uid, &ancestors, &scope_matcher)
                {
                    ok = false;
                }
                let still_non_tail = !cg.is_empty()
                    && !non_tail_pids_matching(&ancestors, &scope_matcher).is_empty();
                if still_non_tail {
                    ok = false;
                } else if !stop_user_scope(&unit, &cg) {
                    ok = false;
                }
            } else {
                ok = false;
            }
        }
        std::thread::sleep(Duration::from_millis(60));
    }
    for _ in 0..25 {
        if trace_scope_units(ctx).is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    if !trace_scope_units(ctx).is_empty() {
        ok = false;
    }

    if !non_tail_pids_matching(&ancestors, &slice_matcher).is_empty() {
        if let Some(slice) = target_slice.as_deref() {
            if !migrate_pids_matching(uid, slice, &ancestors, &slice_matcher, &mut seq) {
                ok = false;
            }
        } else {
            ok = false;
        }
    }
    if non_tail_pids_matching(&ancestors, &slice_matcher).is_empty() {
        if !kill_tail_watchers_matching(uid, &ancestors, &slice_matcher) {
            ok = false;
        }
        let _ = run_capture_secs(
            "systemctl",
            &[
                "--user".into(),
                "stop".into(),
                ctx.cfg.chrome_slice.clone(),
            ],
            15,
            &[],
        );
        let _ = run_capture_secs(
            "systemctl",
            &[
                "--user".into(),
                "reset-failed".into(),
                ctx.cfg.chrome_slice.clone(),
            ],
            5,
            &[],
        );
        for _ in 0..20 {
            if !slice_dir.exists() {
                break;
            }
            if !any_pid_under(&slice_cg) {
                remove_empty_dirs(&slice_dir);
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        if slice_dir.exists() && !any_pid_under(&slice_cg) {
            remove_empty_dirs(&slice_dir);
        }
    } else {
        ok = false;
    }

    if slice_dir.exists() {
        ok = false;
    }
    if any_pid_under(&slice_cg) {
        ok = false;
    }
    if let Some((_load, active, _cg)) = unit_status(&ctx.cfg.chrome_slice) {
        if matches!(active.as_str(), "active" | "activating" | "deactivating") {
            ok = false;
        }
    }
    if !trace_scope_units(ctx).is_empty() {
        ok = false;
    }
    ok
}

pub fn cleanup_user_installation(ctx: &mut Ctx) -> Res<bool> {
    let mut ok = true;
    match chrome_restore_launcher(ctx) {
        Ok(true) => {}
        Ok(false) => ok = false,
        Err(Error::Interrupt(s)) => return Err(Error::Interrupt(s)),
        Err(Error::Msg(_)) => ok = false,
    }
    if path_present(&ctx.cfg.chrome_prewarm_dropin) {
        ok = false;
    }
    for name in ["google-chrome.desktop", "com.google.Chrome.desktop"] {
        let user = ctx.cfg.chrome_desktop_dir.join(name);
        if chrome_desktop_is_ours(ctx, &user) {
            let _ = fs::remove_file(&user);
            if chrome_desktop_is_ours(ctx, &user) {
                ok = false;
            }
        }
    }

    let mut ids: BTreeSet<String> = BTreeSet::new();
    if let Ok(rd) = fs::read_dir(&ctx.cfg.apps_backup_dir) {
        for ent in rd.flatten() {
            let name = ent.file_name();
            let name = name.to_string_lossy().to_string();
            for suffix in [".orig", ".none"] {
                if let Some(id) = name.strip_suffix(suffix) {
                    if !id.is_empty() && !app_id_is_chrome(id) {
                        ids.insert(id.to_string());
                    }
                }
            }
        }
    }
    if let Ok(raw) = fs::read(&ctx.cfg.apps_state_file) {
        for line in raw.split(|b| *b == b'\n') {
            let cleaned: Vec<u8> = line.iter().copied().filter(|b| *b != b'\r').collect();
            let id = String::from_utf8_lossy(&cleaned).to_string();
            if !id.is_empty() && !app_id_is_chrome(&id) {
                ids.insert(id);
            }
        }
    }
    if ctx.cfg.apps_desktop_dir.is_dir() {
        if let Ok(rd) = fs::read_dir(&ctx.cfg.apps_desktop_dir) {
            for ent in rd.flatten() {
                let path = ent.path();
                let name = ent.file_name();
                let name = name.to_string_lossy().to_string();
                if name.starts_with('.')
                    || !name.ends_with(".desktop")
                    || !path.is_file()
                    || app_id_is_chrome(&name)
                {
                    continue;
                }
                if app_is_our_override(&path) {
                    ids.insert(name);
                }
            }
        }
    }
    for id in ids {
        match restore_app_desktop_original(ctx, &id) {
            Ok(true) => {}
            Ok(false) => ok = false,
            Err(Error::Interrupt(s)) => return Err(Error::Interrupt(s)),
            Err(Error::Msg(_)) => ok = false,
        }
    }

    if path_present(&ctx.cfg.apps_backup_dir) {
        let empty = fs::read_dir(&ctx.cfg.apps_backup_dir)
            .map(|mut it| it.next().is_none())
            .unwrap_or(false);
        if empty {
            let _ = fs::remove_dir(&ctx.cfg.apps_backup_dir);
        }
        if path_present(&ctx.cfg.apps_backup_dir) {
            ok = false;
        }
    }
    if ctx.cfg.apps_desktop_dir.is_dir() {
        match fs::read_dir(&ctx.cfg.apps_desktop_dir) {
            Ok(rd) => {
                for ent in rd.flatten() {
                    let path = ent.path();
                    let name = ent.file_name();
                    let name = name.to_string_lossy().to_string();
                    if name.starts_with('.')
                        || !name.ends_with(".desktop")
                        || !path.is_file()
                        || app_id_is_chrome(&name)
                    {
                        continue;
                    }
                    if app_is_our_override(&path) {
                        ok = false;
                    }
                }
            }
            Err(_) => ok = false,
        }
    }

    let (dropin_units, dropins_ok) = cleanup_plugin_dropins(ctx);
    if !dropins_ok {
        ok = false;
    }
    if !remove_plugin_data_wrappers(ctx) {
        ok = false;
    }
    if !remove_launchers(ctx) {
        ok = false;
    }
    let _ = systemctl_user_ok(&["daemon-reload"], 10);
    for unit in dropin_units {
        if systemctl_user_ok(&["is-active", "--quiet", &unit], 5) {
            let _ = run_capture_secs(
                "systemctl",
                &["--user".into(), "restart".into(), unit],
                15,
                &[],
            );
        }
    }
    Ok(ok)
}

fn nft_table_presence(ctx: &Ctx, family: &str, table: &str) -> Res<Option<bool>> {
    if !command_exists("nft") {
        return Ok(Some(false));
    }
    let direct = run_capture_secs(
        "nft",
        &[
            "list".to_string(),
            "table".to_string(),
            family.to_string(),
            table.to_string(),
        ],
        10,
        &[],
    )?;
    if direct.success {
        return Ok(Some(true));
    }
    if euid() == 0 {
        return Ok(Some(false));
    }
    if let Ok(r) = run_capture_secs(
        "sudo",
        &[
            "-n".to_string(),
            "nft".to_string(),
            "list".to_string(),
            "table".to_string(),
            family.to_string(),
            table.to_string(),
        ],
        10,
        &[],
    ) {
        if r.success {
            return Ok(Some(true));
        }
    }
    let args = vec![
        "nft".to_string(),
        "list".to_string(),
        "table".to_string(),
        family.to_string(),
        table.to_string(),
    ];
    if sudo_nopasswd_can(ctx, &args) {
        return Ok(Some(false));
    }
    if let Ok(r) = run_capture_secs(
        "sudo",
        &["-n".to_string(), "true".to_string()],
        5,
        &[],
    ) {
        if r.success {
            return Ok(Some(false));
        }
    }
    Ok(None)
}

fn remove_nft_table(ctx: &Ctx, family: &str, table: &str, evidence: bool) -> Res<bool> {
    let pre = nft_table_presence(ctx, family, table)?;
    if pre == Some(false) {
        return Ok(true);
    }
    if pre.is_none() && !evidence {
        return Ok(true);
    }
    let deleted = sudo_run(
        ctx,
        &[
            "nft".into(),
            "delete".into(),
            "table".into(),
            family.into(),
            table.into(),
        ],
        true,
    )?;
    let post = nft_table_presence(ctx, family, table)?;
    match post {
        Some(false) => Ok(true),
        Some(true) => Ok(false),
        None => Ok(deleted),
    }
}

fn remove_root_files(ctx: &Ctx, paths: &[PathBuf]) -> Res<bool> {
    let mut present: Vec<PathBuf> = Vec::new();
    for p in paths {
        if path_present(p) && !present.iter().any(|x| x == p) {
            present.push(p.clone());
        }
    }
    if present.is_empty() {
        return Ok(true);
    }
    let mut args: Vec<String> = vec!["rm".into(), "-f".into()];
    args.extend(present.iter().map(|p| p.to_string_lossy().to_string()));
    let _ = sudo_run(ctx, &args, true)?;
    let mut ok = true;
    for p in &present {
        if path_present(p) {
            ok = false;
        }
    }
    Ok(ok)
}

fn remove_root_dir_recursive(ctx: &Ctx, path: &Path) -> Res<bool> {
    if !path_present(path) {
        return Ok(true);
    }
    let _ = sudo_run(
        ctx,
        &[
            "rm".into(),
            "-rf".into(),
            path.to_string_lossy().to_string(),
        ],
        true,
    )?;
    Ok(!path_present(path))
}

fn root_plugin_watchers(ctx: &Ctx) -> Vec<String> {
    let wd = ctx.cfg.watchdog_bin.to_string_lossy().to_string();
    let cw = ctx.cfg.chrome_watch_bin.to_string_lossy().to_string();
    let legacy_wd = ctx.cfg.lib_dir.join("v6-watchdog.sh").to_string_lossy().to_string();
    let legacy_cw = ctx
        .cfg
        .lib_dir
        .join("chromebypass-watch.sh")
        .to_string_lossy()
        .to_string();
    let mut out = Vec::new();
    for pid in proc_numeric_pids() {
        if !proc_live(&pid) || proc_uid(&pid) != Some(0) {
            continue;
        }
        let args = proc_args(&pid);
        if args.is_empty() {
            continue;
        }
        let exe = &args[0];
        let exe_path = Path::new(exe);
        let own_binary =
            exe == &wd || exe == &cw || exe_path.starts_with(&ctx.cfg.lib_dir);
        let is_watchdog = own_binary
            && (args.iter().skip(1).any(|a| a == "--v6-watchdog")
                || args
                    .windows(2)
                    .any(|w| w[0] == "--chrome-watch" && w[1] == "watch"));
        let is_legacy_script = args
            .iter()
            .skip(1)
            .any(|a| a == &legacy_wd || a == &legacy_cw);
        if is_watchdog || is_legacy_script {
            out.push(pid);
        }
    }
    out
}

fn clear_root_plugin_watchers(ctx: &Ctx) -> Res<bool> {
    let pids = root_plugin_watchers(ctx);
    if pids.is_empty() {
        return Ok(true);
    }
    let mut term = vec!["kill".to_string(), "-TERM".to_string()];
    term.extend(pids.iter().cloned());
    let _ = sudo_run(ctx, &term, true)?;
    for _ in 0..10 {
        let left = root_plugin_watchers(ctx);
        if left.is_empty() {
            return Ok(true);
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    let left = root_plugin_watchers(ctx);
    if left.is_empty() {
        return Ok(true);
    }
    let mut kill = vec!["kill".to_string(), "-KILL".to_string()];
    kill.extend(left.iter().cloned());
    let _ = sudo_run(ctx, &kill, true)?;
    std::thread::sleep(Duration::from_millis(50));
    Ok(root_plugin_watchers(ctx).is_empty())
}

fn cleanup_sudoers(ctx: &Ctx) -> Res<bool> {
    let rule_sum = path_present(&ctx.cfg.rule_sum_file);
    let rule_off = path_present(&ctx.cfg.rule_off_file);
    // The marker is written on every successful install, including when
    // sudoers does not include /etc/sudoers.d yet. For older installs that
    // left an inactive file without a marker, only attempt privileged removal
    // when we can actually authenticate (root or interactive terminal); never
    // turn a clean noninteractive cleanup into a sudo failure.
    let maybe_present = rule_sum || rule_works(ctx) || euid() == 0 || isatty(0);
    if !maybe_present {
        let mut ok = true;
        if rule_off {
            let _ = fs::remove_file(&ctx.cfg.rule_off_file);
            if path_present(&ctx.cfg.rule_off_file) {
                ok = false;
            }
        }
        return Ok(ok);
    }
    let removed = sudo_run(
        ctx,
        &[
            "rm".into(),
            "-f".into(),
            ctx.cfg.sudoers_file.to_string_lossy().to_string(),
        ],
        true,
    )?;
    if !removed {
        return Ok(false);
    }
    let mut ok = true;
    for path in [&ctx.cfg.rule_sum_file, &ctx.cfg.rule_off_file] {
        if path_present(path) {
            let _ = fs::remove_file(path);
            if path_present(path) {
                ok = false;
            }
        }
    }
    Ok(ok)
}

fn cleanup_state_files(ctx: &Ctx) -> bool {
    let mut paths: Vec<PathBuf> = vec![
        ctx.cfg.marker.clone(),
        ctx.cfg.prefix_file.clone(),
        ctx.cfg.last_file.clone(),
        ctx.cfg.result_file.clone(),
        ctx.cfg.state_dir.join("reg.json.bak"),
        ctx.cfg.state_dir.join("last-deep"),
        ctx.cfg.state_dir.join("rate-limited-until"),
        ctx.cfg.lockfile.clone(),
    ];
    let mut ok = true;
    for path in paths.drain(..) {
        if path_present(&path) {
            let _ = fs::remove_file(&path);
            if path_present(&path) {
                ok = false;
            }
        }
    }
    ok
}

pub fn cleanup_installation(ctx: &mut Ctx) -> Res<()> {
    detect_iface(ctx)?;
    let mut rc = false;
    let warp_active = systemctl_is_active("warp-svc").unwrap_or(false);
    if command_exists("warp-cli") && warp_active {
        let _ = warp_cli(ctx, &["disconnect"]);
    }

    // Before the root binary goes away: Chrome must stop using the proxy.
    if !crate::sites::sites_cleanup(ctx)? {
        rc = true;
    }

    let units = [
        ctx.cfg.nft_unit.clone(),
        ctx.cfg.watchdog_unit.clone(),
        ctx.cfg.chrome_bypass_unit.clone(),
        ctx.cfg.chrome_watch_unit.clone(),
    ];
    let wants = ctx.cfg.unit_dir.join("multi-user.target.wants");
    let root_paths: Vec<PathBuf> = vec![
        ctx.cfg.nft_file.clone(),
        ctx.cfg.unit_dir.join(&ctx.cfg.nft_unit),
        ctx.cfg.unit_dir.join(&ctx.cfg.watchdog_unit),
        ctx.cfg.unit_dir.join(&ctx.cfg.chrome_bypass_unit),
        ctx.cfg.unit_dir.join(&ctx.cfg.chrome_watch_unit),
        wants.join(&ctx.cfg.nft_unit),
        wants.join(&ctx.cfg.watchdog_unit),
        wants.join(&ctx.cfg.chrome_bypass_unit),
        wants.join(&ctx.cfg.chrome_watch_unit),
        ctx.cfg.watchdog_bin.clone(),
        ctx.cfg.chrome_nft_file.clone(),
        ctx.cfg.chrome_watch_bin.clone(),
        ctx.cfg.chrome_wrapper.clone(),
        ctx.cfg.down_flag.clone(),
    ];

    let mut had_policy_units = false;
    let mut had_chrome_units = false;
    let mut touched_units: Vec<String> = Vec::new();
    let mut need_daemon_reload = false;

    for unit in &units {
        let active = systemctl_is_active(unit).unwrap_or(false);
        let enabled = systemctl_is_enabled(unit).unwrap_or(false);
        if unit == &ctx.cfg.nft_unit || unit == &ctx.cfg.watchdog_unit {
            had_policy_units |= active || enabled;
        } else {
            had_chrome_units |= active || enabled;
        }
        if !active && !enabled {
            continue;
        }
        touched_units.push(unit.clone());
        need_daemon_reload = true;
        let mut stopped = false;
        let mut disabled = false;
        if sudo_run(
            ctx,
            &[
                "systemctl".into(),
                "disable".into(),
                "--now".into(),
                unit.clone(),
            ],
            true,
        )? {
            stopped = true;
            disabled = true;
        } else {
            if active {
                if sudo_run(
                    ctx,
                    &["systemctl".into(), "stop".into(), unit.clone()],
                    true,
                )? {
                    stopped = true;
                }
            } else {
                stopped = true;
            }
            if enabled {
                if sudo_run(
                    ctx,
                    &["systemctl".into(), "disable".into(), unit.clone()],
                    true,
                )? {
                    disabled = true;
                }
            } else {
                disabled = true;
            }
        }
        if !stopped && systemctl_is_active(unit).unwrap_or(true) {
            rc = true;
        }
        if !disabled && systemctl_is_enabled(unit).unwrap_or(true) {
            rc = true;
        }
    }

    let had_policy_files = path_present(&ctx.cfg.nft_file)
        || path_present(&ctx.cfg.unit_dir.join(&ctx.cfg.nft_unit))
        || path_present(&ctx.cfg.unit_dir.join(&ctx.cfg.watchdog_unit))
        || path_present(&ctx.cfg.watchdog_bin)
        || path_present(&ctx.cfg.down_flag);
    let had_chrome_files = path_present(&ctx.cfg.chrome_nft_file)
        || path_present(&ctx.cfg.unit_dir.join(&ctx.cfg.chrome_bypass_unit))
        || path_present(&ctx.cfg.unit_dir.join(&ctx.cfg.chrome_watch_unit))
        || path_present(&ctx.cfg.chrome_watch_bin)
        || path_present(&ctx.cfg.chrome_wrapper);
    let had_root_files = root_paths.iter().any(|p| path_present(p))
        || path_present(&ctx.cfg.lib_dir);
    if had_root_files {
        need_daemon_reload = true;
    }

    if !remove_nft_table(
        ctx,
        "ip",
        &ctx.cfg.nft_table,
        had_policy_files || had_policy_units,
    )? {
        rc = true;
    }
    if !remove_nft_table(
        ctx,
        "inet",
        &ctx.cfg.chrome_nft_table,
        had_chrome_files || had_chrome_units,
    )? {
        rc = true;
    }

    if is_executable(&ctx.cfg.chrome_watch_bin) && (had_chrome_files || had_chrome_units) {
        let cleaned = sudo_run(
            ctx,
            &[
                ctx.cfg.chrome_watch_bin.to_string_lossy().to_string(),
                "--chrome-watch".into(),
                "cleanup".into(),
            ],
            true,
        )?;
        if !cleaned {
            rc = true;
        }
    }

    if !remove_root_files(ctx, &root_paths)? {
        rc = true;
    }
    if path_present(&ctx.cfg.lib_dir) {
        if !remove_root_dir_recursive(ctx, &ctx.cfg.lib_dir)? {
            rc = true;
        }
    }
    if root_paths.iter().any(|p| path_present(p)) || path_present(&ctx.cfg.lib_dir) {
        need_daemon_reload = true;
    }
    for unit in &touched_units {
        if path_present(&ctx.cfg.unit_dir.join(unit)) {
            need_daemon_reload = true;
        }
    }
    if touched_units.is_empty() && root_paths.iter().any(|p| {
        p.parent() == Some(ctx.cfg.unit_dir.as_path()) || p.starts_with(&wants)
    }) {
        need_daemon_reload = true;
    }

    if need_daemon_reload {
        let reloaded = sudo_run(
            ctx,
            &["systemctl".into(), "daemon-reload".into()],
            true,
        )?;
        if !reloaded {
            rc = true;
        }
        for unit in &touched_units {
            let _ = sudo_run(
                ctx,
                &[
                    "systemctl".into(),
                    "reset-failed".into(),
                    unit.clone(),
                ],
                true,
            );
        }
        for unit in &units {
            if systemctl_is_active(unit).unwrap_or(false) {
                let _ = sudo_run(
                    ctx,
                    &["systemctl".into(), "stop".into(), unit.clone()],
                    true,
                );
                if systemctl_is_active(unit).unwrap_or(true) {
                    rc = true;
                }
            }
            if systemctl_is_enabled(unit).unwrap_or(false) {
                let _ = sudo_run(
                    ctx,
                    &["systemctl".into(), "disable".into(), unit.clone()],
                    true,
                );
                if systemctl_is_enabled(unit).unwrap_or(true) {
                    rc = true;
                }
            }
        }
    }
    for unit in &units {
        if systemctl_is_active(unit).unwrap_or(false)
            || systemctl_is_enabled(unit).unwrap_or(false)
        {
            rc = true;
        }
    }
    if !clear_root_plugin_watchers(ctx)? {
        rc = true;
    }

    if systemctl_is_active("warp-svc").unwrap_or(false) {
        let _ = sudo_run(
            ctx,
            &["systemctl".into(), "stop".into(), "warp-svc".into()],
            true,
        )?;
        if systemctl_is_active("warp-svc").unwrap_or(true) {
            rc = true;
        }
    }

    match cleanup_user_installation(ctx) {
        Ok(true) => {}
        Ok(false) => rc = true,
        Err(Error::Interrupt(s)) => return Err(Error::Interrupt(s)),
        Err(Error::Msg(_)) => rc = true,
    }
    if !cleanup_chrome_slice(ctx) {
        rc = true;
    }
    if !cleanup_sudoers(ctx)? {
        rc = true;
    }
    if !cleanup_state_files(ctx) {
        rc = true;
    }
    if path_present(&ctx.cfg.rule_sum_file) || path_present(&ctx.cfg.rule_off_file) {
        rc = true;
    }
    if root_paths.iter().any(|p| path_present(p)) || path_present(&ctx.cfg.lib_dir) {
        rc = true;
    }
    if rc {
        Err(Error::Msg(
            "no pude retirar todos los archivos del sistema (¿sudo?)".to_string(),
        ))
    } else {
        Ok(())
    }
}
