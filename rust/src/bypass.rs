use std::collections::BTreeSet;
use std::fs;
use std::io::Write;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::config::{command_exists, is_executable, Ctx};
use crate::desktop::{
    basename, browser_family_extra_needles, browser_scope_prefix_for_family,
    chromium_browser_family_for_desktop,
    chromium_browser_family_for_flatpak_id, chromium_browser_family_for_process_path,
    desktop_flatpak_app_id, desktop_launch_prefix, resolve_command_path,
};
use crate::history::{
    apps_add, apps_excluded_list, apps_remove, apps_state_has, chrome_state_save,
    chrome_state_saved, log_event, plugin_state_list,
};
use crate::policy::{chrome_policy_files_ok, nft_chrome_table_state, nft_content, nft_unit_content};
use crate::sysfiles::{
    current_exe_path, ensure_system_binary, put_binary_user, put_file, system_binary_ok,
    write_user_file, write_user_raw,
};
use crate::util::{
    isatty, run_capture_secs, run_inherit, same_text_file, sleep_ms, write_file_atomic, Error, Res,
};
use crate::sudoers::sudo_run;

pub const APPS_DESKTOP_MARK: &str = "# Managed by omarchy-iprotate: warp-bypass";

fn file_contains_bytes(path: &Path, needle: &[u8]) -> bool {
    match fs::read(path) {
        Ok(data) => {
            if needle.is_empty() {
                return true;
            }
            data.windows(needle.len()).any(|w| w == needle)
        }
        Err(_) => false,
    }
}

fn file_contains(path: &Path, needle: &str) -> bool {
    file_contains_bytes(path, needle.as_bytes())
}

pub fn read_first_line(path: &Path) -> Option<String> {
    let data = fs::read(path).ok()?;
    let end = data.iter().position(|b| *b == b'\n').unwrap_or(data.len());
    Some(String::from_utf8_lossy(&data[..end]).to_string())
}

pub fn app_is_chrome(id: &str) -> bool {
    id == "google-chrome.desktop" || id == "com.google.Chrome.desktop"
}

pub fn app_id_is_chrome(id: &str) -> bool {
    app_is_chrome(id)
}

pub fn chrome_desktop_is_ours(ctx: &Ctx, path: &Path) -> bool {
    if !path.exists() {
        return false;
    }
    if let Some(first) = read_first_line(path) {
        if first == APPS_DESKTOP_MARK {
            return true;
        }
    }
    file_contains(path, &format!("Exec={}", ctx.cfg.chrome_wrapper.display()))
}

pub fn app_is_our_override(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    read_first_line(path).as_deref() == Some(APPS_DESKTOP_MARK)
}

pub fn chrome_desktop_content(ctx: &Ctx, src: &Path) -> Option<String> {
    let content = fs::read_to_string(src).ok()?;
    let wrapper = ctx.cfg.chrome_wrapper.to_string_lossy();
    let mut out = String::new();
    out.push_str(APPS_DESKTOP_MARK);
    out.push('\n');
    if content.is_empty() {
        return Some(out);
    }
    let body = if content.ends_with('\n') {
        &content[..content.len() - 1]
    } else {
        content.as_str()
    };
    for line in body.split('\n') {
        if let Some(rest) = line.strip_prefix("Exec=") {
            let cmd = rest.split(|c| c == ' ' || c == '\t').next().unwrap_or("");
            let base = basename(cmd);
            if base == "google-chrome-stable"
                || base == "google-chrome"
                || cmd == "/opt/google/chrome/google-chrome"
            {
                out.push_str("Exec=");
                out.push_str(&wrapper);
                out.push_str(&rest[cmd.len()..]);
                out.push('\n');
                continue;
            }
        }
        out.push_str(line);
        out.push('\n');
    }
    Some(out)
}

fn shell_quote_exec(wrapper: &str) -> String {
    if wrapper.contains(' ') || wrapper.contains('\t') {
        format!("\"{}\"", wrapper.replace('"', "\\\""))
    } else {
        wrapper.to_string()
    }
}

pub fn desktop_wrap_content(ctx: &Ctx, source: &Path, family: &str) -> Option<String> {
    let content = fs::read_to_string(source).ok()?;
    let prefix = if !family.is_empty() {
        let wrapper_exec = shell_quote_exec(&ctx.cfg.apps_browser_wrapper.to_string_lossy());
        format!(
            "Exec={} {} -- ",
            wrapper_exec,
            browser_scope_prefix_for_family(family)
        )
    } else {
        let wrapper_exec = shell_quote_exec(&ctx.cfg.apps_wrapper.to_string_lossy());
        format!("Exec={} -- ", wrapper_exec)
    };
    let mut out = String::new();
    out.push_str(APPS_DESKTOP_MARK);
    out.push('\n');
    if !content.is_empty() {
        let body = if content.ends_with('\n') {
            &content[..content.len() - 1]
        } else {
            content.as_str()
        };
        for raw in body.split('\n') {
            let line = raw.strip_suffix('\r').unwrap_or(raw);
            if line.starts_with("Exec=") && !line.starts_with(&prefix) {
                out.push_str(&prefix);
                out.push_str(&line[5..]);
                out.push('\n');
            } else {
                out.push_str(line);
                out.push('\n');
            }
        }
    }
    Some(out)
}

pub fn chrome_prewarm_dropin_content(ctx: &Ctx) -> String {
    format!(
        "[Service]\nExecStart=\nExecStart={} --no-startup-window --keep-alive-for-test\n",
        ctx.cfg.chrome_wrapper.display()
    )
}

fn search_application_dirs(ctx: &Ctx) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    for d in &ctx.cfg.data_dirs {
        dirs.push(d.join("applications"));
    }
    dirs
}

/// The launcher as the app ships it. Some apps write their own on every start,
/// so one that is not ours is newer than the saved copy.
pub fn app_original_desktop_file(ctx: &Ctx, id: &str) -> Option<PathBuf> {
    let user = ctx.cfg.apps_desktop_dir.join(id);
    if user.is_file() && !app_is_our_override(&user) {
        return Some(user);
    }
    let backup = ctx.cfg.apps_backup_dir.join(format!("{}.orig", id));
    if backup.is_file() {
        return Some(backup);
    }
    installed_desktop_file(ctx, id)
}

/// The launcher installed for the whole system, by a package or Flatpak.
fn installed_desktop_file(ctx: &Ctx, id: &str) -> Option<PathBuf> {
    for dir in search_application_dirs(ctx) {
        let cand = dir.join(id);
        if cand.is_file() {
            return Some(cand);
        }
    }
    let home = std::env::var("HOME").unwrap_or_default();
    let nix = PathBuf::from(home)
        .join(".nix-profile/share/applications")
        .join(id);
    if nix.is_file() {
        return Some(nix);
    }
    None
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LauncherState {
    Ready,
    /// The app, or an update of it, replaced the launcher of an excluded app.
    Replaced,
    /// The app was uninstalled; at most our own launcher is left.
    Gone,
}

/// State of the launcher of an excluded app (not Chrome).
pub fn launcher_state(ctx: &Ctx, id: &str) -> LauncherState {
    let user = ctx.cfg.apps_desktop_dir.join(id);
    let ours = app_is_our_override(&user);
    let backup = ctx.cfg.apps_backup_dir.join(format!("{}.orig", id));
    if ours || !user.is_file() {
        // Without a launcher of the user, only a saved copy we still replace
        // or an installed one say that the app is there.
        let saved = ours && backup.is_file();
        if !saved && installed_desktop_file(ctx, id).is_none() {
            return LauncherState::Gone;
        }
    }
    let src = match app_original_desktop_file(ctx, id) {
        Some(s) => s,
        None => return LauncherState::Gone,
    };
    let family = chromium_browser_family_for_desktop(id, &src).unwrap_or("");
    match desktop_wrap_content(ctx, &src, family) {
        Some(want) if want.contains("\nExec=") && !same_text_file(&user, &want) => {
            LauncherState::Replaced
        }
        _ => LauncherState::Ready,
    }
}

fn copy_preserve(src: &Path, dst: &Path) -> std::io::Result<()> {
    if let Some(parent) = dst.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    let tmp = dst.with_file_name(format!(
        ".{}.{}.{}.tmp",
        dst.file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default(),
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    let res = (|| -> std::io::Result<()> {
        fs::copy(src, &tmp)?;
        if let Ok(meta) = fs::metadata(src) {
            let _ = fs::set_permissions(&tmp, meta.permissions());
        }
        let _ = crate::util::copy_times(src, &tmp);
        fs::rename(&tmp, dst)?;
        Ok(())
    })();
    if res.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    res
}

// ------------------------------------------------------- wrappers (binary copies)

fn wrapper_basename_matches(path: &Path, expected: &str) -> bool {
    path.file_name().and_then(|n| n.to_str()) == Some(expected)
}

fn shell_quote_arg(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

fn wrapper_script(exe: &Path, flag: &str, browser: bool) -> String {
    let q = shell_quote_arg(&exe.to_string_lossy());
    if browser {
        format!(
            "#!/bin/sh\nprefix=\"${{1:-}}\"\n[ \"$#\" -gt 0 ] && shift\nexec {} --browser-launch \"$prefix\" \"$@\"\n",
            q
        )
    } else {
        format!("#!/bin/sh\nexec {} {} \"$@\"\n", q, flag)
    }
}

fn write_user_wrapper(ctx: &mut Ctx, path: &Path, content: &str) -> Res<()> {
    if same_text_file(path, content) && is_executable(path) {
        return Ok(());
    }
    write_file_atomic(path, content.as_bytes(), 0o755)
        .map_err(|e| format!("no pude instalar {}: {}", path.display(), e))?;
    ctx.user_file_changed = true;
    Ok(())
}

fn chrome_wrapper_ok(ctx: &Ctx) -> bool {
    let path = &ctx.cfg.chrome_wrapper;
    if wrapper_basename_matches(path, "chrome-warp-bypass") {
        system_binary_ok(ctx, path)
    } else {
        let content = wrapper_script(&current_exe_path(), "--chrome-launch", false);
        same_text_file(path, &content) && is_executable(path)
    }
}

pub fn ensure_app_wrapper(ctx: &mut Ctx) -> Res<bool> {
    let exe = current_exe_path();
    let wrapper = ctx.cfg.apps_wrapper.clone();
    if wrapper_basename_matches(&wrapper, "warp-bypass-launch") {
        put_binary_user(ctx, &wrapper, 0o755)?;
    } else {
        let content = wrapper_script(&exe, "--app-launch", false);
        write_user_wrapper(ctx, &wrapper, &content)?;
    }
    let browser = ctx.cfg.apps_browser_wrapper.clone();
    if wrapper_basename_matches(&browser, "warp-bypass-browser") {
        put_binary_user(ctx, &browser, 0o755)?;
    } else {
        let content = wrapper_script(&exe, "--browser-launch", true);
        write_user_wrapper(ctx, &browser, &content)?;
    }
    Ok(true)
}

pub fn remove_bypass_wrappers(ctx: &Ctx) {
    let _ = fs::remove_file(&ctx.cfg.apps_wrapper);
    let _ = fs::remove_file(&ctx.cfg.apps_browser_wrapper);
    if let Some(parent) = ctx.cfg.apps_wrapper.parent() {
        let _ = fs::remove_dir(parent);
    }
}

pub fn ensure_chrome_wrapper(ctx: &mut Ctx) -> Res<bool> {
    if !is_executable(&ctx.cfg.chrome_real) {
        return Ok(true);
    }
    let wrapper = ctx.cfg.chrome_wrapper.clone();
    if chrome_wrapper_ok(ctx) {
        return Ok(true);
    }
    if wrapper_basename_matches(&wrapper, "chrome-warp-bypass") {
        match ensure_system_binary(ctx, &wrapper) {
            Ok(_) => Ok(true),
            Err(Error::Interrupt(sig)) => Err(Error::Interrupt(sig)),
            Err(Error::Msg(e)) => {
                ctx.cfg
                    .say(&format!("aviso: no pude instalar el lanzador {}: {}", wrapper.display(), e));
                Ok(false)
            }
        }
    } else {
        let content = wrapper_script(&current_exe_path(), "--chrome-launch", false);
        match put_file(ctx, &wrapper, 0o755, &content) {
            Ok(_) => Ok(true),
            Err(Error::Interrupt(sig)) => Err(Error::Interrupt(sig)),
            Err(Error::Msg(e)) => {
                ctx.cfg
                    .say(&format!("aviso: no pude instalar el lanzador {}: {}", wrapper.display(), e));
                Ok(false)
            }
        }
    }
}

pub fn prepare_chrome_system_files(ctx: &mut Ctx) -> Res<bool> {
    if !is_executable(&ctx.cfg.chrome_real) {
        return Ok(true);
    }
    let mut ok = true;
    if !ensure_chrome_wrapper(ctx)? {
        ok = false;
    }
    if !crate::policy::ensure_chrome_policy_files(ctx)? {
        ok = false;
    }
    Ok(ok)
}

pub fn ensure_chrome_launcher(ctx: &mut Ctx) -> Res<bool> {
    if !is_executable(&ctx.cfg.chrome_real) {
        return Ok(true);
    }
    let mut ok = true;
    let old_ufc = ctx.user_file_changed;
    ctx.user_file_changed = false;
    if !ensure_chrome_wrapper(ctx)? {
        ok = false;
    }
    if fs::create_dir_all(&ctx.cfg.apps_backup_dir).is_err() {
        ok = false;
    }
    let search_dirs = search_application_dirs(ctx);
    for name in ["google-chrome.desktop", "com.google.Chrome.desktop"] {
        let mut src: Option<PathBuf> = None;
        for d in &search_dirs {
            let cand = d.join(name);
            if cand.is_file() {
                src = Some(cand);
                break;
            }
        }
        let src = match src {
            Some(s) => s,
            None => continue,
        };
        let dst = ctx.cfg.chrome_desktop_dir.join(name);
        let backup_orig = ctx.cfg.apps_backup_dir.join(format!("{}.orig", name));
        let backup_none = ctx.cfg.apps_backup_dir.join(format!("{}.none", name));
        if !backup_orig.is_file() && !backup_none.is_file() {
            if dst.is_file() && !chrome_desktop_is_ours(ctx, &dst) {
                if copy_preserve(&dst, &backup_orig).is_err() {
                    ctx.cfg.say(&format!("aviso: no pude guardar {}", dst.display()));
                    ok = false;
                    continue;
                }
            } else if fs::write(&backup_none, b"").is_err() {
                ok = false;
                continue;
            }
        }
        let content = match chrome_desktop_content(ctx, &src) {
            Some(c) => c,
            None => {
                ctx.cfg.say(&format!("aviso: no pude leer {}", src.display()));
                ok = false;
                continue;
            }
        };
        match write_user_file(ctx, &dst, &content, 0o644) {
            Ok(_) => {}
            Err(Error::Interrupt(s)) => return Err(Error::Interrupt(s)),
            Err(Error::Msg(_)) => {
                ctx.cfg.say(&format!("aviso: no pude escribir {}", dst.display()));
                ok = false;
            }
        }
    }
    let dropin = chrome_prewarm_dropin_content(ctx);
    match write_user_file(ctx, &ctx.cfg.chrome_prewarm_dropin.clone(), &dropin, 0o644) {
        Ok(_) => {}
        Err(Error::Interrupt(s)) => return Err(Error::Interrupt(s)),
        Err(Error::Msg(_)) => {
            ctx.cfg.say(&format!(
                "aviso: no pude escribir {}",
                ctx.cfg.chrome_prewarm_dropin.display()
            ));
            ok = false;
        }
    }
    if ctx.user_file_changed {
        let _ = run_capture_secs(
            "systemctl",
            &["--user".into(), "daemon-reload".into()],
            10,
            &[],
        );
    }
    ctx.user_file_changed = old_ufc;
    Ok(ok)
}

fn restore_chrome_desktop_override(ctx: &mut Ctx, name: &str) -> Res<bool> {
    let user = ctx.cfg.chrome_desktop_dir.join(name);
    let backup_orig = ctx.cfg.apps_backup_dir.join(format!("{}.orig", name));
    let backup_none = ctx.cfg.apps_backup_dir.join(format!("{}.none", name));
    if !chrome_desktop_is_ours(ctx, &user) {
        // Replaced or deleted since: what is there now is what counts.
    } else if backup_orig.is_file() {
        if let Err(e) = write_user_raw(ctx, &user, &backup_orig, 0o644) {
            match e {
                Error::Interrupt(s) => return Err(Error::Interrupt(s)),
                Error::Msg(_) => return Ok(false),
            }
        }
    } else if backup_none.is_file() {
        if user.exists() {
            let _ = fs::remove_file(&user);
            ctx.user_file_changed = true;
        }
    } else {
        let _ = fs::remove_file(&user);
        ctx.user_file_changed = true;
    }
    let _ = fs::remove_file(&backup_orig);
    let _ = fs::remove_file(&backup_none);
    Ok(true)
}

pub fn chrome_restore_launcher(ctx: &mut Ctx) -> Res<bool> {
    let old_ufc = ctx.user_file_changed;
    ctx.user_file_changed = false;
    let mut rc = true;
    for name in ["google-chrome.desktop", "com.google.Chrome.desktop"] {
        if !restore_chrome_desktop_override(ctx, name)? {
            rc = false;
        }
    }
    if ctx.cfg.chrome_prewarm_dropin.exists() {
        if fs::remove_file(&ctx.cfg.chrome_prewarm_dropin).is_err() {
            rc = false;
        }
        ctx.user_file_changed = true;
    }
    if let Some(dir) = ctx.cfg.chrome_prewarm_dropin.parent() {
        let _ = fs::remove_dir(dir);
    }
    if ctx.user_file_changed {
        let _ = run_capture_secs(
            "systemctl",
            &["--user".into(), "daemon-reload".into()],
            10,
            &[],
        );
    }
    ctx.user_file_changed = old_ufc;
    Ok(rc)
}

pub fn chrome_system_files_ok(ctx: &Ctx) -> bool {
    if !chrome_wrapper_ok(ctx) {
        return false;
    }
    if !chrome_policy_files_ok(ctx) {
        return false;
    }
    let nft_file = &ctx.cfg.nft_file;
    let nft_unit = ctx.cfg.unit_dir.join(&ctx.cfg.nft_unit);
    if nft_file.exists() || nft_unit.exists() {
        if !same_text_file(nft_file, &nft_content(ctx)) {
            return false;
        }
        if !same_text_file(&nft_unit, &nft_unit_content(ctx)) {
            return false;
        }
    }
    true
}

fn ensure_v4block_chrome_accept(ctx: &mut Ctx) -> Res<bool> {
    let nft_file = ctx.cfg.nft_file.clone();
    let nft_unit = ctx.cfg.unit_dir.join(&ctx.cfg.nft_unit);
    if !nft_file.exists() && !nft_unit.exists() {
        return Ok(true);
    }
    let mut changed = false;
    let old = ctx.put_changed;
    ctx.put_changed = false;
    let nft = nft_content(ctx);
    if !nft_file.exists() || !same_text_file(&nft_file, &nft) {
        match crate::sysfiles::put_file(ctx, &nft_file, 0o644, &nft) {
            Ok(_) => changed = true,
            Err(Error::Interrupt(s)) => return Err(Error::Interrupt(s)),
            Err(Error::Msg(_)) => {
                ctx.put_changed = old;
                return Ok(false);
            }
        }
    }
    let unit = nft_unit_content(ctx);
    if !nft_unit.exists() || !same_text_file(&nft_unit, &unit) {
        match crate::sysfiles::put_file(ctx, &nft_unit, 0o644, &unit) {
            Ok(_) => changed = true,
            Err(Error::Interrupt(s)) => return Err(Error::Interrupt(s)),
            Err(Error::Msg(_)) => {
                ctx.put_changed = old;
                return Ok(false);
            }
        }
    }
    if changed {
        let _ = sudo_run(
            ctx,
            &["systemctl".into(), "daemon-reload".into()],
            true,
        );
        if crate::sysfiles::unit_up(ctx, &ctx.cfg.nft_unit.clone()).unwrap_or(false) {
            let ok = sudo_run(
                ctx,
                &[
                    "systemctl".into(),
                    "restart".into(),
                    ctx.cfg.nft_unit.clone(),
                ],
                true,
            )
            .unwrap_or(false);
            if !ok {
                ctx.put_changed = old;
                return Ok(false);
            }
        }
    }
    ctx.put_changed = old;
    Ok(true)
}

pub fn ensure_chrome_slice(ctx: &Ctx) -> Res<bool> {
    let path = format!("/sys/fs/cgroup/{}", ctx.cfg.chrome_slice_path);
    if Path::new(&path).is_dir() {
        return Ok(true);
    }
    let _ = run_capture_secs(
        "systemctl",
        &["--user".into(), "start".into(), ctx.cfg.chrome_slice.clone()],
        10,
        &[],
    );
    Ok(Path::new(&path).is_dir())
}

pub fn chrome_table_active(ctx: &Ctx) -> Res<bool> {
    let st = nft_chrome_table_state(ctx)?;
    if st == 0 {
        return Ok(true);
    }
    if st == 1 {
        return Ok(false);
    }
    crate::policy::systemctl_is_active(&ctx.cfg.chrome_bypass_unit)
}

pub fn chrome_desired_state(ctx: &Ctx) -> String {
    if ctx.cfg.chrome_state_file.is_file() {
        chrome_state_saved(ctx)
    } else {
        let apps_nonempty = ctx.cfg.apps_state_file.is_file()
            && fs::read_to_string(&ctx.cfg.apps_state_file)
                .map(|s| s.chars().any(|c| !c.is_whitespace()))
                .unwrap_or(false);
        if apps_nonempty || !plugin_state_list(ctx).is_empty() {
            "off".to_string()
        } else if chrome_table_active(ctx).unwrap_or(false) {
            "on".to_string()
        } else {
            "off".to_string()
        }
    }
}

pub fn bypass_any_app_excluded(ctx: &Ctx) -> bool {
    !apps_excluded_list(ctx).is_empty()
}

pub fn bypass_any_plugin_excluded(ctx: &Ctx) -> bool {
    !plugin_state_list(ctx).is_empty()
}

pub fn bypass_desired_on(ctx: &Ctx) -> bool {
    chrome_desired_state(ctx) == "on"
        || bypass_any_app_excluded(ctx)
        || bypass_any_plugin_excluded(ctx)
}

pub fn bypass_master_on(ctx: &mut Ctx) -> Res<bool> {
    ctx.bypass_master_applied = false;
    if !command_exists("nft") {
        ctx.cfg
            .say("error: falta nftables; no puedo excluir apps de WARP");
        return Ok(false);
    }
    let was = chrome_table_active(ctx)?;
    let mut need_apply = !was;
    if !crate::policy::ensure_chrome_policy_files(ctx)? {
        return Ok(false);
    }
    if !ensure_chrome_slice(ctx)? {
        ctx.cfg
            .say(&format!("error: no pude crear el slice {}", ctx.cfg.chrome_slice));
        return Ok(false);
    }
    if !ensure_v4block_chrome_accept(ctx)? {
        ctx.cfg
            .say("error: no pude actualizar el bloqueo IPv4 para las apps excluidas");
        return Ok(false);
    }
    if ctx.chrome_policy_changed {
        need_apply = true;
    }
    if !crate::policy::systemctl_is_enabled(&ctx.cfg.chrome_bypass_unit)? {
        need_apply = true;
    }
    if !crate::policy::systemctl_is_active(&ctx.cfg.chrome_bypass_unit)? {
        need_apply = true;
    }
    if !crate::policy::systemctl_is_active(&ctx.cfg.chrome_watch_unit)? {
        need_apply = true;
    }
    if need_apply {
        let ok = sudo_run(
            ctx,
            &[
                "systemctl".into(),
                "enable".into(),
                ctx.cfg.chrome_bypass_unit.clone(),
            ],
            true,
        )?;
        if !ok {
            ctx.cfg.say(&format!(
                "error: no pude habilitar {}",
                ctx.cfg.chrome_bypass_unit
            ));
            return Ok(false);
        }
        let ok = sudo_run(
            ctx,
            &[
                "systemctl".into(),
                "restart".into(),
                ctx.cfg.chrome_bypass_unit.clone(),
            ],
            true,
        )?;
        if !ok {
            ctx.cfg
                .say("error: no pude cargar la tabla nft de exclusión");
            return Ok(false);
        }
        ctx.bypass_master_applied = true;
    }
    let st = nft_chrome_table_state(ctx)?;
    if st == 1 {
        ctx.cfg
            .say(&format!("error: la tabla nft {} no se cargó", ctx.cfg.chrome_nft_table));
        return Ok(false);
    }
    if !crate::policy::systemctl_is_active(&ctx.cfg.chrome_bypass_unit)? {
        ctx.cfg.say(&format!(
            "error: {} no quedó activo",
            ctx.cfg.chrome_bypass_unit
        ));
        return Ok(false);
    }
    Ok(true)
}

pub fn bypass_master_off(ctx: &mut Ctx) -> Res<bool> {
    ctx.bypass_master_stopped = false;
    let was = chrome_table_active(ctx)?;
    let mut disabled = false;
    let is_active = crate::policy::systemctl_is_active(&ctx.cfg.chrome_bypass_unit)?;
    let is_enabled = crate::policy::systemctl_is_enabled(&ctx.cfg.chrome_bypass_unit)?;
    if is_active || is_enabled {
        let _ = sudo_run(
            ctx,
            &[
                "systemctl".into(),
                "disable".into(),
                "--now".into(),
                ctx.cfg.chrome_bypass_unit.clone(),
            ],
            true,
        );
        disabled = true;
    }
    let st = nft_chrome_table_state(ctx)?;
    if st == 0 {
        let _ = sudo_run(
            ctx,
            &[
                "nft".into(),
                "delete".into(),
                "table".into(),
                "inet".into(),
                ctx.cfg.chrome_nft_table.clone(),
            ],
            true,
        );
    }
    if crate::policy::systemctl_is_active(&ctx.cfg.chrome_bypass_unit)?
        || crate::policy::systemctl_is_enabled(&ctx.cfg.chrome_bypass_unit)?
        || crate::policy::systemctl_is_active(&ctx.cfg.chrome_watch_unit)?
    {
        ctx.cfg.say(&format!(
            "error: {} sigue activo o habilitado; no pude retirar la exclusión",
            ctx.cfg.chrome_bypass_unit
        ));
        return Ok(false);
    }
    let st = nft_chrome_table_state(ctx)?;
    if st == 0 {
        ctx.cfg.say(&format!(
            "error: no pude retirar la tabla nft {}",
            ctx.cfg.chrome_nft_table
        ));
        return Ok(false);
    }
    if was || disabled {
        ctx.bypass_master_stopped = true;
    }
    Ok(true)
}

// ------------------------------------------------------------ /proc helpers

pub fn proc_pids() -> Vec<String> {
    let mut pids = Vec::new();
    if let Ok(rd) = fs::read_dir("/proc") {
        for ent in rd.flatten() {
            let name = ent.file_name().to_string_lossy().to_string();
            if !name.is_empty() && name.chars().all(|c| c.is_ascii_digit()) {
                pids.push(name);
            }
        }
    }
    pids.sort();
    pids
}

pub fn pid_cgroup(pid: &str) -> String {
    let path = format!("/proc/{}/cgroup", pid);
    let content = match fs::read_to_string(&path) {
        Ok(c) => c,
        Err(_) => return String::new(),
    };
    for line in content.lines() {
        if let Some(rest) = line.strip_prefix("0::") {
            return rest.to_string();
        }
    }
    String::new()
}

pub fn cgroup_in_slice(cgroup: &str, slice: &str) -> bool {
    cgroup.split('/').any(|part| part == slice)
}

fn proc_exe(pid: &str) -> String {
    match fs::read_link(format!("/proc/{}/exe", pid)) {
        Ok(p) => p.to_string_lossy().to_string(),
        Err(_) => String::new(),
    }
}

fn proc_cmdline_raw(pid: &str) -> Vec<u8> {
    fs::read(format!("/proc/{}/cmdline", pid)).unwrap_or_default()
}

fn proc_cmdline_args(pid: &str) -> Vec<String> {
    let raw = proc_cmdline_raw(pid);
    raw.split(|b| *b == 0)
        .filter(|s| !s.is_empty())
        .map(|s| String::from_utf8_lossy(s).to_string())
        .collect()
}

pub fn chrome_pids_outside_slice(ctx: &Ctx) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let needle = format!("/{}/", ctx.cfg.chrome_slice);
    for pid in proc_pids() {
        let exe = proc_exe(&pid);
        if exe != "/opt/google/chrome/chrome" {
            continue;
        }
        let cg = pid_cgroup(&pid);
        if cg.is_empty() {
            continue;
        }
        if cg.contains(&needle) {
            continue;
        }
        out.push((pid, cg));
    }
    out
}

fn chrome_has_pids_in_slice(ctx: &Ctx) -> bool {
    let needle = format!("/{}/", ctx.cfg.chrome_slice);
    for pid in proc_pids() {
        let exe = proc_exe(&pid);
        if exe != "/opt/google/chrome/chrome" {
            continue;
        }
        let cg = pid_cgroup(&pid);
        if cg.contains(&needle) {
            return true;
        }
    }
    false
}

fn browser_process_family(pid: &str) -> Option<&'static str> {
    if let Ok(raw) = fs::read(format!("/proc/{}/environ", pid)) {
        for part in raw.split(|b| *b == 0) {
            if let Some(rest) = part.strip_prefix(b"FLATPAK_ID=") {
                let fid = String::from_utf8_lossy(rest);
                if let Some(fam) = chromium_browser_family_for_flatpak_id(&fid) {
                    return Some(fam);
                }
                break;
            }
        }
    }
    let cg = pid_cgroup(pid);
    if let Some(idx) = cg.rfind("/app-flatpak-") {
        if let Some(mut fid) = cg[idx + "/app-flatpak-".len()..].strip_suffix(".scope") {
            if let Some(pos) = fid.rfind('-') {
                let tail = &fid[pos + 1..];
                if !tail.is_empty() && tail.chars().all(|c| c.is_ascii_digit()) {
                    fid = &fid[..pos];
                }
            }
            if !fid.is_empty() {
                if let Some(fam) = chromium_browser_family_for_flatpak_id(fid) {
                    return Some(fam);
                }
            }
        }
    }
    let exe = proc_exe(pid);
    if !exe.is_empty() {
        if let Some(fam) = chromium_browser_family_for_process_path(&exe) {
            return Some(fam);
        }
    }
    let raw = proc_cmdline_raw(pid);
    let first_line = raw
        .split(|b| *b == 0 || *b == b'\n')
        .next()
        .map(|s| String::from_utf8_lossy(s).to_string())
        .unwrap_or_default();
    let first = first_line.split(' ').next().unwrap_or("").to_string();
    if !first.is_empty() {
        if let Some(fam) = chromium_browser_family_for_process_path(&first) {
            return Some(fam);
        }
    }
    for line in raw
        .split(|b| *b == 0 || *b == b'\n')
        .take(12)
    {
        let tok = String::from_utf8_lossy(line);
        if !tok.contains('.') {
            continue;
        }
        if let Some(fam) = chromium_browser_family_for_flatpak_id(&tok) {
            return Some(fam);
        }
    }
    None
}

fn chrome_network_pids(want: &str) -> Vec<String> {
    let mut out = Vec::new();
    for pid in proc_pids() {
        let raw = proc_cmdline_raw(&pid);
        let cmd = String::from_utf8_lossy(&raw).replace('\0', " ");
        if !cmd.contains("--type=utility")
            || !cmd.contains("--utility-sub-type=network.mojom.NetworkService")
        {
            continue;
        }
        let fam = match browser_process_family(&pid) {
            Some(f) => f,
            None => continue,
        };
        if !want.is_empty() && fam != want {
            continue;
        }
        out.push(pid);
    }
    out
}

pub fn restart_chrome_network(want: &str) -> Res<()> {
    let pids = chrome_network_pids(want);
    if pids.is_empty() {
        return Ok(());
    }
    for p in &pids {
        if let Ok(pid) = p.parse::<i32>() {
            unsafe {
                libc::kill(pid, libc::SIGTERM);
            }
        }
    }
    for _ in 0..20 {
        let mut alive = false;
        for p in &pids {
            if let Ok(pid) = p.parse::<i32>() {
                let r = unsafe { libc::kill(pid, 0) };
                if r == 0 {
                    alive = true;
                    break;
                }
            }
        }
        if !alive {
            return Ok(());
        }
        sleep_ms(100)?;
    }
    for p in &pids {
        if let Ok(pid) = p.parse::<i32>() {
            unsafe {
                libc::kill(pid, libc::SIGKILL);
            }
        }
    }
    Ok(())
}

fn verify_chrome_slice(ctx: &Ctx) -> bool {
    let bad = chrome_pids_outside_slice(ctx);
    if bad.is_empty() {
        return true;
    }
    ctx.cfg.say(&format!(
        "aviso: hay procesos de Chrome fuera de {}:",
        ctx.cfg.chrome_slice
    ));
    for (p, cg) in bad {
        let last = cg.rsplit('/').next().unwrap_or(&cg);
        ctx.cfg.say(&format!("  pid {} en {}", p, last));
    }
    false
}

// ------------------------------------------------------------ app needles/pids

fn app_needle_add(needles: &mut Vec<String>, value: &str) {
    if value.is_empty() {
        return;
    }
    if !needles.iter().any(|x| x == value) {
        needles.push(value.to_string());
    }
}

pub fn app_needles(ctx: &Ctx, id: &str) -> Option<(Vec<String>, String)> {
    let mut needles: Vec<String> = Vec::new();
    let mut flatpak_id = String::new();
    if app_id_is_chrome(id) {
        app_needle_add(&mut needles, "/opt/google/chrome/chrome");
        return Some((needles, flatpak_id));
    }
    let file = app_original_desktop_file(ctx, id)?;
    if let Some(family) = chromium_browser_family_for_desktop(id, &file) {
        for tok in browser_family_extra_needles(family) {
            app_needle_add(&mut needles, tok);
        }
    }
    let (_, command) = match desktop_launch_prefix(&file) {
        Some(v) => v,
        None => {
            return if !needles.is_empty() {
                Some((needles, flatpak_id))
            } else {
                None
            };
        }
    };
    if basename(&command) == "flatpak" {
        if let Some(fid) = desktop_flatpak_app_id(&file) {
            flatpak_id = fid.clone();
            app_needle_add(&mut needles, &fid);
            return Some((needles, flatpak_id));
        }
    }
    if command.starts_with('%') {
        return if !needles.is_empty() {
            Some((needles, flatpak_id))
        } else {
            None
        };
    }
    if is_interpreter(&command) {
        // Its name says nothing about the app: it would match every program
        // that runs on it.
        return if !needles.is_empty() {
            Some((needles, flatpak_id))
        } else {
            None
        };
    }
    if let Some(resolved) = resolve_command_path(&command) {
        app_needle_add(&mut needles, &resolved);
    }
    app_needle_add(&mut needles, &command);
    if needles.is_empty() {
        None
    } else {
        Some((needles, flatpak_id))
    }
}

/// Programs that run other programs, so the one that matters is an argument.
fn is_interpreter(command: &str) -> bool {
    let name = basename(command);
    let name = name.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.');
    matches!(
        name,
        "sh" | "bash" | "dash" | "zsh" | "fish" | "node" | "bun" | "deno" | "perl" | "ruby"
            | "python" | "java" | "electron" | "gjs" | "mono" | "dotnet" | "wine" | "wine64"
            | "wine64-preloader" | "wine-preloader" | "lua" | "php"
    )
}

/// Whether a command line runs one of the programs in `needles`. Arguments
/// only count for interpreters, and then only the program they run: `vim code`
/// is not the app `code`, but `python3 /usr/bin/code` is.
fn args_run_program(exe: &str, args: &[String], needles: &[&str]) -> bool {
    let same = |arg: &str| {
        needles
            .iter()
            .any(|n| arg == *n || basename(arg) == basename(n))
    };
    if args.first().is_some_and(|a| same(a)) {
        return true;
    }
    if !is_interpreter(exe) {
        return false;
    }
    match args.iter().skip(1).find(|a| !a.starts_with('-')) {
        Some(program) => {
            same(program)
                || program
                    .strip_suffix(".jar")
                    .or_else(|| program.strip_suffix(".py"))
                    .is_some_and(same)
        }
        None => false,
    }
}

fn pid_matches_app(needles: &[String], flatpak_id: &str, pid: &str) -> bool {
    if !flatpak_id.is_empty() {
        if let Ok(raw) = fs::read(format!("/proc/{}/environ", pid)) {
            let want = format!("FLATPAK_ID={}", flatpak_id);
            if raw.split(|b| *b == 0).any(|part| part == want.as_bytes()) {
                return true;
            }
        }
        let cg = pid_cgroup(pid);
        let exact = format!("/app-flatpak-{}.scope", flatpak_id);
        let prefix = format!("/app-flatpak-{}-", flatpak_id);
        if cg.ends_with(&exact) || (cg.contains(&prefix) && cg.ends_with(".scope")) {
            return true;
        }
    }
    let exe = proc_exe(pid);
    if !flatpak_id.is_empty() && !exe.is_empty() {
        if exe.contains(&format!("/flatpak/app/{}/", flatpak_id)) {
            return true;
        }
        if exe.contains(&format!("/.flatpak/app/{}/", flatpak_id)) {
            return true;
        }
        if exe.starts_with(&format!("/app/{}/", flatpak_id)) {
            return true;
        }
        if exe.starts_with("/app/") && exe[5..].contains(&format!("/{}/", flatpak_id)) {
            return true;
        }
    }
    if !exe.is_empty() {
        let exe_base = basename(&exe);
        for needle in needles {
            if needle.is_empty() || needle == flatpak_id {
                continue;
            }
            if exe == *needle || exe_base == basename(needle) {
                return true;
            }
        }
    }
    let args = proc_cmdline_args(pid);
    if !flatpak_id.is_empty() {
        for arg in args.iter().take(16) {
            if arg == flatpak_id {
                return true;
            }
        }
    }
    if exe.is_empty() {
        return false;
    }
    let programs: Vec<&str> = needles
        .iter()
        .map(|n| n.as_str())
        .filter(|n| !n.is_empty() && *n != flatpak_id)
        .collect();
    args_run_program(&exe, &args, &programs)
}

fn sanitize_unit_part(id: &str) -> String {
    let mapped: String = id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '.' || c == '-' {
                c
            } else {
                '-'
            }
        })
        .collect();
    mapped.chars().take(48).collect()
}

fn stat_ppid(pid: &str) -> Option<String> {
    let content = fs::read_to_string(format!("/proc/{}/stat", pid)).ok()?;
    let idx = content.rfind(") ")?;
    let rest = &content[idx + 2..];
    let mut it = rest.split_whitespace();
    let _state = it.next()?;
    let ppid = it.next()?;
    Some(ppid.to_string())
}

fn proc_owner_is_uid(pid: &str, uid: u32) -> bool {
    fs::metadata(format!("/proc/{}", pid))
        .map(|m| m.uid() == uid)
        .unwrap_or(false)
}

fn write_pid_to_cgroup(path: &str, pid: &str) {
    if let Ok(mut f) = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(path)
    {
        let _ = f.write_all(format!("{}\n", pid).as_bytes());
    }
}

/// Ends the placeholder processes that created our scopes for `root`. A scope
/// needs one only until the app is inside; from then on it lives as long as
/// the app does, and leaving them would add one per switch.
fn drop_scope_watchers(uid: u32, root: &str) {
    let wanted = ["/usr/bin/tail".to_string(), format!("--pid={}", root)];
    for pid in proc_pids() {
        let args = fs::read(format!("/proc/{}/cmdline", pid)).unwrap_or_default();
        let args: Vec<String> = args
            .split(|b| *b == 0)
            .take(2)
            .map(|a| String::from_utf8_lossy(a).to_string())
            .collect();
        if args != wanted || !proc_owner_is_uid(&pid, uid) {
            continue;
        }
        // Ours sit in a scope named after the same process. Any other `tail`
        // is somebody else's, even inside an app that was moved.
        let cg = pid_cgroup(&pid);
        let scope = cg.rsplit('/').next().unwrap_or("");
        let ours = scope.starts_with("warp-bypass-mig-") || scope.starts_with("warp-restore-");
        if !ours || !scope.contains(&format!("-{}-", root)) {
            continue;
        }
        if let Ok(p) = pid.parse::<i32>() {
            unsafe {
                libc::kill(p, libc::SIGTERM);
            }
        }
    }
}

pub fn migrate_app_pids_with(
    ctx: &mut Ctx,
    id: &str,
    direction: &str,
    needles: &[String],
    flatpak_id: &str,
) -> Res<()> {
    ctx.app_migrated = false;
    ctx.app_restored = false;
    ctx.app_reopen = false;
    if needles.is_empty() {
        return Ok(());
    }
    let uid = ctx.cfg.uid;
    let mypid = std::process::id().to_string();
    let mut self_anc: BTreeSet<String> = BTreeSet::new();
    let mut p = mypid;
    while p != "0" && p != "1" && !p.is_empty() {
        self_anc.insert(p.clone());
        match stat_ppid(&p) {
            Some(pp) if pp != p => p = pp,
            _ => break,
        }
    }
    let pids = proc_pids();
    let mut ppids: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    let mut children: std::collections::HashMap<String, Vec<String>> =
        std::collections::HashMap::new();
    for pid in &pids {
        if let Some(ppid) = stat_ppid(pid) {
            children.entry(ppid.clone()).or_default().push(pid.clone());
            ppids.insert(pid.clone(), ppid);
        }
    }
    let user_scope = format!("/user@{}.service/", uid);
    let slice_needle = format!("/{}/", ctx.cfg.chrome_slice);
    let mut side: BTreeSet<String> = BTreeSet::new();
    for pid in &pids {
        if self_anc.contains(pid) {
            continue;
        }
        let cg = pid_cgroup(pid);
        if cg.is_empty() || !cg.contains(&user_scope) {
            continue;
        }
        if !proc_owner_is_uid(pid, uid) {
            continue;
        }
        if pid_matches_app(needles, flatpak_id, pid) {
            if direction == "in" {
                if !cg.contains(&slice_needle) {
                    side.insert(pid.clone());
                }
            } else if cg.contains(&slice_needle) {
                side.insert(pid.clone());
            }
        }
    }
    let mut roots: Vec<String> = Vec::new();
    for pid in &side {
        let ppid = ppids.get(pid).cloned().unwrap_or_else(|| "0".to_string());
        if !side.contains(&ppid) {
            roots.push(pid.clone());
        }
    }
    if roots.is_empty() {
        return Ok(());
    }
    let mut n = 0usize;
    let mut roots_failed = 0usize;
    for root in roots {
        if !Path::new(&format!("/proc/{}", root)).exists() {
            continue;
        }
        let target_slice = if direction == "in" {
            ctx.cfg.chrome_slice.as_str()
        } else {
            "app-graphical.slice"
        };
        n += 1;
        let unit = if direction == "in" {
            format!(
                "warp-bypass-mig-{}-{}-{}-{}",
                sanitize_unit_part(id),
                root,
                std::process::id(),
                n
            )
        } else {
            format!(
                "warp-restore-{}-{}-{}-{}",
                sanitize_unit_part(id),
                root,
                std::process::id(),
                n
            )
        };
        if let Ok(mut child) = Command::new("systemd-run")
            .args([
                "--user",
                "--scope",
                "--quiet",
                "--collect",
                &format!("--slice={}", target_slice),
                &format!("--unit={}", unit),
                "--",
                "/usr/bin/tail",
                &format!("--pid={}", root),
                "-f",
                "/dev/null",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            std::thread::spawn(move || {
                let _ = child.wait();
            });
        }
        let mut newcg = String::new();
        for _ in 0..30 {
            if let Ok(r) = run_capture_secs(
                "systemctl",
                &[
                    "--user".into(),
                    "show".into(),
                    format!("{}.scope", unit),
                    "-p".into(),
                    "ControlGroup".into(),
                    "--value".into(),
                ],
                5,
                &[],
            ) {
                newcg = r.stdout.trim().to_string();
                if !newcg.is_empty() {
                    break;
                }
            }
            sleep_ms(100)?;
        }
        if newcg.is_empty() {
            let _ = run_capture_secs(
                "systemctl",
                &[
                    "--user".into(),
                    "reset-failed".into(),
                    format!("{}.scope", unit),
                ],
                5,
                &[],
            );
            roots_failed += 1;
            continue;
        }
        let newprocs = format!("/sys/fs/cgroup{}/cgroup.procs", newcg);
        let writable = unsafe {
            let cpath = std::ffi::CString::new(newprocs.clone()).unwrap_or_default();
            libc::access(cpath.as_ptr(), libc::W_OK) == 0
        };
        if !writable {
            let _ = run_capture_secs(
                "systemctl",
                &[
                    "--user".into(),
                    "stop".into(),
                    format!("{}.scope", unit),
                ],
                5,
                &[],
            );
            roots_failed += 1;
            continue;
        }
        let mut queue: Vec<String> = vec![root.clone()];
        let mut move_pids: Vec<String> = Vec::new();
        let mut idx = 0usize;
        while idx < queue.len() {
            let qpid = queue[idx].clone();
            idx += 1;
            move_pids.push(qpid.clone());
            if let Some(kids) = children.get(&qpid) {
                for child in kids {
                    if self_anc.contains(child) {
                        continue;
                    }
                    if !Path::new(&format!("/proc/{}", child)).exists() {
                        continue;
                    }
                    let cg = pid_cgroup(child);
                    if cg.is_empty() || !cg.contains(&user_scope) {
                        continue;
                    }
                    if !proc_owner_is_uid(child, uid) {
                        continue;
                    }
                    if direction == "in" {
                        if cg.contains(&slice_needle) {
                            continue;
                        }
                    } else if !cg.contains(&slice_needle) {
                        continue;
                    }
                    queue.push(child.clone());
                }
            }
        }
        for pid in move_pids.iter().rev() {
            if !Path::new(&format!("/proc/{}", pid)).exists() {
                continue;
            }
            write_pid_to_cgroup(&newprocs, pid);
        }
        let cg = pid_cgroup(&root);
        let moved_root = if direction == "in" {
            cg.contains(&slice_needle)
        } else {
            !cg.is_empty() && !cg.contains(&slice_needle)
        };
        if moved_root {
            drop_scope_watchers(uid, &root);
            if direction == "in" {
                ctx.app_migrated = true;
            } else {
                ctx.app_restored = true;
            }
        } else {
            let _ = run_capture_secs(
                "systemctl",
                &[
                    "--user".into(),
                    "stop".into(),
                    format!("{}.scope", unit),
                ],
                5,
                &[],
            );
            roots_failed += 1;
        }
    }
    if roots_failed > 0 {
        ctx.app_reopen = true;
        ctx.cfg.say(&format!(
            "aviso: no pude mover en caliente algún proceso de {}; se aplicará al abrirla de nuevo",
            id
        ));
    }
    Ok(())
}

pub fn migrate_app_pids(ctx: &mut Ctx, id: &str, direction: &str) -> Res<()> {
    ctx.app_migrated = false;
    ctx.app_restored = false;
    ctx.app_reopen = false;
    let (needles, flatpak_id) = match app_needles(ctx, id) {
        Some(v) => v,
        None => return Ok(()),
    };
    migrate_app_pids_with(ctx, id, direction, &needles, &flatpak_id)
}

pub fn restore_app_desktop_original(ctx: &mut Ctx, id: &str) -> Res<bool> {
    let user = ctx.cfg.apps_desktop_dir.join(id);
    let backup_orig = ctx.cfg.apps_backup_dir.join(format!("{}.orig", id));
    let backup_none = ctx.cfg.apps_backup_dir.join(format!("{}.none", id));
    if !app_is_our_override(&user) {
        // Replaced or deleted since: what is there now is what counts.
    } else if backup_orig.is_file() {
        if let Err(e) = write_user_raw(ctx, &user, &backup_orig, 0o644) {
            match e {
                Error::Interrupt(s) => return Err(Error::Interrupt(s)),
                Error::Msg(_) => return Ok(false),
            }
        }
    } else if backup_none.is_file() {
        if user.exists() {
            let _ = fs::remove_file(&user);
            ctx.user_file_changed = true;
        }
    } else {
        let _ = fs::remove_file(&user);
        ctx.user_file_changed = true;
    }
    let _ = fs::remove_file(&backup_orig);
    let _ = fs::remove_file(&backup_none);
    Ok(true)
}

pub fn app_exclude(ctx: &mut Ctx, id: &str) -> Res<bool> {
    if id.is_empty() {
        ctx.cfg.say("error: falta el id .desktop");
        return Ok(false);
    }
    if id.contains('/') || id == "." || id == ".." {
        ctx.cfg.say("error: id de app inválido");
        return Ok(false);
    }
    let src = match app_original_desktop_file(ctx, id) {
        Some(s) => s,
        None => {
            ctx.cfg.say(&format!(
                "error: no encuentro la app '{}' (¿desinstalada?)",
                id
            ));
            return Ok(false);
        }
    };
    let src_content = fs::read_to_string(&src).unwrap_or_default();
    if !src_content.split('\n').any(|l| l.starts_with("Exec=")) {
        ctx.cfg
            .say(&format!("error: {} no tiene Exec= en su .desktop", id));
        return Ok(false);
    }
    if !ensure_app_wrapper(ctx)? {
        ctx.cfg
            .say("error: no pude instalar el lanzador de apps excluidas");
        return Ok(false);
    }
    if fs::create_dir_all(&ctx.cfg.apps_backup_dir).is_err()
        || fs::create_dir_all(&ctx.cfg.apps_desktop_dir).is_err()
    {
        ctx.cfg.say(&format!(
            "error: no pude preparar {}",
            ctx.cfg.apps_desktop_dir.display()
        ));
        return Ok(false);
    }
    let user = ctx.cfg.apps_desktop_dir.join(id);
    let backup_orig = ctx.cfg.apps_backup_dir.join(format!("{}.orig", id));
    let backup_none = ctx.cfg.apps_backup_dir.join(format!("{}.none", id));
    if user.is_file() && !app_is_our_override(&user) {
        if copy_preserve(&user, &backup_orig).is_err() {
            ctx.cfg
                .say(&format!("error: no pude guardar {}", user.display()));
            return Ok(false);
        }
        let _ = fs::remove_file(&backup_none);
    } else if !backup_orig.is_file() && !backup_none.is_file() {
        let _ = fs::write(&backup_none, b"");
    }
    let family = chromium_browser_family_for_desktop(id, &src).unwrap_or("");
    let wrapped = match desktop_wrap_content(ctx, &src, family) {
        Some(w) => w,
        None => {
            ctx.cfg.say(&format!("error: no pude leer {}", src.display()));
            return Ok(false);
        }
    };
    match write_user_file(ctx, &user, &wrapped, 0o644) {
        Ok(_) => {}
        Err(Error::Interrupt(s)) => return Err(Error::Interrupt(s)),
        Err(Error::Msg(_)) => {
            ctx.cfg
                .say(&format!("error: no pude escribir {}", user.display()));
            return Ok(false);
        }
    }
    let was_excluded = apps_state_has(ctx, id);
    if !apps_add(ctx, id) {
        ctx.cfg
            .say("error: no pude guardar la lista de apps excluidas");
        return Ok(false);
    }
    if !bypass_master_on(ctx)? {
        if !was_excluded {
            let _ = apps_remove(ctx, id);
            let _ = restore_app_desktop_original(ctx, id)?;
        }
        return Ok(false);
    }
    migrate_app_pids(ctx, id, "in")?;
    if !family.is_empty() && ctx.app_migrated {
        restart_chrome_network(family)?;
        sleep_ms(200)?;
        migrate_app_pids(ctx, id, "in")?;
    }
    log_event(
        ctx,
        "app-bypass",
        &format!("on {} migrated={}", id, if ctx.app_migrated { 1 } else { 0 }),
    );
    Ok(true)
}

pub fn app_include(ctx: &mut Ctx, id: &str) -> Res<bool> {
    if id.is_empty() {
        ctx.cfg.say("error: falta el id .desktop");
        return Ok(false);
    }
    let was_excluded = apps_state_has(ctx, id);
    let mut family: Option<&'static str> = None;
    if let Some(src) = app_original_desktop_file(ctx, id) {
        family = chromium_browser_family_for_desktop(id, &src);
    }
    if !restore_app_desktop_original(ctx, id)? {
        ctx.cfg
            .say(&format!("error: no pude restaurar el .desktop de {}", id));
        return Ok(false);
    }
    if !apps_remove(ctx, id) {
        ctx.cfg
            .say("error: no pude actualizar la lista de apps excluidas");
        return Ok(false);
    }
    migrate_app_pids(ctx, id, "out")?;
    if let Some(fam) = family {
        if ctx.app_restored {
            restart_chrome_network(fam)?;
            sleep_ms(200)?;
        }
    }
    if !bypass_desired_on(ctx) {
        if !bypass_master_off(ctx)? {
            return Ok(false);
        }
        remove_bypass_wrappers(ctx);
    } else if !bypass_master_on(ctx)? {
        // This app is already back in WARP; only the others are affected.
        ctx.cfg
            .say("aviso: no pude comprobar la exclusión de las demás apps");
    }
    if was_excluded || ctx.app_restored {
        log_event(
            ctx,
            "app-bypass",
            &format!(
                "off {} restored={}",
                id,
                if ctx.app_restored { 1 } else { 0 }
            ),
        );
    }
    Ok(true)
}

pub fn app_toggle(ctx: &mut Ctx, id: &str) -> Res<bool> {
    if app_id_is_chrome(id) {
        if chrome_desired_state(ctx) == "on" {
            return chrome_bypass_off(ctx);
        }
        return chrome_bypass_on(ctx);
    }
    if apps_state_has(ctx, id) {
        app_include(ctx, id)
    } else {
        app_exclude(ctx, id)
    }
}

// --------------------------------------------------------------- Chrome apps

pub fn migrate_existing_chrome(ctx: &mut Ctx) -> Res<()> {
    if !is_executable(&ctx.cfg.chrome_real) {
        return Ok(());
    }
    migrate_app_pids(ctx, "google-chrome.desktop", "in")?;
    if ctx.app_migrated {
        ctx.chrome_migrated = true;
    }
    Ok(())
}

pub fn chrome_bypass_on(ctx: &mut Ctx) -> Res<bool> {
    if !is_executable(&ctx.cfg.chrome_real) {
        ctx.cfg.say(&format!(
            "Chrome no está instalado ({}); nada que excluir",
            ctx.cfg.chrome_real.display()
        ));
        return Ok(true);
    }
    if !command_exists("nft") {
        ctx.cfg
            .say("error: falta nftables; no puedo excluir Chrome");
        return Ok(false);
    }
    let saved = chrome_state_saved(ctx);
    if !ensure_chrome_launcher(ctx)? {
        ctx.cfg.say("error: no pude instalar el lanzador de Chrome");
        return Ok(false);
    }
    if !bypass_master_on(ctx)? {
        if saved != "on" {
            let _ = chrome_restore_launcher(ctx)?;
        }
        return Ok(false);
    }
    let mut need_restart = ctx.bypass_master_applied;
    ctx.chrome_migrated = false;
    migrate_existing_chrome(ctx)?;
    if ctx.chrome_migrated {
        need_restart = true;
    }
    if need_restart {
        restart_chrome_network("chrome-stable")?;
        sleep_ms(300)?;
        if !chrome_pids_outside_slice(ctx).is_empty() {
            migrate_existing_chrome(ctx)?;
        }
    }
    if !verify_chrome_slice(ctx) {
        if saved != "on" {
            chrome_state_save(ctx, "on");
            log_event(ctx, "chrome-bypass", "on");
        }
        return Ok(false);
    }
    if saved != "on" {
        chrome_state_save(ctx, "on");
        log_event(ctx, "chrome-bypass", "on");
    }
    Ok(true)
}

pub fn chrome_bypass_off(ctx: &mut Ctx) -> Res<bool> {
    let saved = chrome_state_saved(ctx);
    let mut was_in_slice = false;
    if is_executable(&ctx.cfg.chrome_real) {
        was_in_slice = chrome_has_pids_in_slice(ctx);
    }
    ctx.app_restored = false;
    if is_executable(&ctx.cfg.chrome_real) {
        migrate_app_pids(ctx, "google-chrome.desktop", "out")?;
    }
    if saved != "off" {
        chrome_state_save(ctx, "off");
        log_event(ctx, "chrome-bypass", "off");
    }
    if !chrome_restore_launcher(ctx)? {
        ctx.cfg
            .say("aviso: no pude restaurar el lanzador original de Chrome");
    }
    if bypass_desired_on(ctx) {
        if !bypass_master_on(ctx)? {
            // Chrome is already back in WARP; only the others are affected.
            ctx.cfg
                .say("aviso: no pude comprobar la exclusión de las demás apps");
        }
    } else {
        if !bypass_master_off(ctx)? {
            return Ok(false);
        }
        remove_bypass_wrappers(ctx);
    }
    if was_in_slice || ctx.app_restored {
        restart_chrome_network("chrome-stable")?;
        sleep_ms(200)?;
    }
    Ok(true)
}

pub fn apply_chrome_state(ctx: &mut Ctx, state: &str) -> Res<bool> {
    match state {
        "on" => chrome_bypass_on(ctx),
        "off" => chrome_bypass_off(ctx),
        other => Err(Error::Msg(format!(
            "estado de exclusión de Chrome inválido: {}",
            other
        ))),
    }
}

fn ask_state_gum(default: &str) -> Option<String> {
    let mut args: Vec<String> = vec![
        "confirm".into(),
        "--affirmative".into(),
        "Sí".into(),
        "--negative".into(),
        "No".into(),
    ];
    if default == "on" {
        args.push("--default".into());
    } else {
        args.push("--default=false".into());
    }
    args.push("¿Excluir Chrome de WARP? (Sí = Chrome sale por la conexión normal, sin rotar su IP)".into());
    match run_inherit("gum", &args, None, &[]) {
        Ok(r) => match r.code {
            Some(0) => Some("on".to_string()),
            Some(1) => Some("off".to_string()),
            _ => None,
        },
        Err(_) => None,
    }
}

pub fn chrome_ask_state(default: &str) -> Res<Option<String>> {
    if command_exists("gum") {
        return Ok(ask_state_gum(default));
    }
    let stdin = std::io::stdin();
    loop {
        let prompt = if default == "on" {
            "¿Excluir Chrome de WARP? [S/n] "
        } else {
            "¿Excluir Chrome de WARP? [s/N] "
        };
        print!("{}", prompt);
        let _ = std::io::stdout().flush();
        let mut line = String::new();
        match stdin.read_line(&mut line) {
            Ok(0) | Err(_) => return Ok(None),
            Ok(_) => {}
        }
        let mut ans = line.trim().to_string();
        if ans.is_empty() {
            ans = if default == "on" {
                "s".to_string()
            } else {
                "n".to_string()
            };
        }
        match ans.to_lowercase().as_str() {
            "s" | "si" | "sí" | "y" | "yes" => return Ok(Some("on".to_string())),
            "n" | "no" => return Ok(Some("off".to_string())),
            _ => {
                eprintln!("Responde sí o no.");
            }
        }
    }
}

pub fn chrome_choose_state_for_run(ctx: &mut Ctx) -> Res<bool> {
    ctx.chrome_toggle_only = false;
    let effective = chrome_desired_state(ctx);
    ctx.chrome_want = effective.clone();
    if ctx.cfg.quiet || !isatty(0) {
        return Ok(true);
    }
    match chrome_ask_state(&effective)? {
        Some(ans) => {
            ctx.chrome_want = ans;
            if ctx.chrome_want != effective {
                ctx.chrome_toggle_only = true;
            }
            Ok(true)
        }
        None => Ok(false),
    }
}

pub fn valid_ip6_value(value: &str) -> bool {
    crate::util::valid_ip6(value)
}


#[cfg(test)]
mod tests {
    use super::*;

    fn test_ctx(name: &str) -> (Ctx, PathBuf) {
        let base = std::env::temp_dir().join(format!("iprotate-{}-{}", name, std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let mut cfg = crate::config::Config::from_args(&["--daemon".to_string()]).unwrap();
        cfg.apps_desktop_dir = base.join("user");
        cfg.apps_backup_dir = base.join("backup");
        cfg.data_dirs = vec![base.join("system")];
        cfg.apps_wrapper = base.join("bin/warp-bypass-launch");
        for dir in ["user", "backup", "system/applications"] {
            fs::create_dir_all(base.join(dir)).unwrap();
        }
        (Ctx::new(cfg), base)
    }

    const ID: &str = "iprotate-test-app.desktop";

    fn wrap(ctx: &Ctx) {
        let src = app_original_desktop_file(ctx, ID).unwrap();
        let text = desktop_wrap_content(ctx, &src, "").unwrap();
        fs::write(ctx.cfg.apps_desktop_dir.join(ID), text).unwrap();
    }

    #[test]
    fn an_uninstalled_app_leaves_nothing_behind() {
        let (mut ctx, base) = test_ctx("gone");
        let system = base.join("system/applications").join(ID);
        fs::write(&system, "[Desktop Entry]\nExec=foo\n").unwrap();
        fs::write(ctx.cfg.apps_backup_dir.join(format!("{}.none", ID)), "").unwrap();
        wrap(&ctx);
        assert_eq!(launcher_state(&ctx, ID), LauncherState::Ready);
        fs::write(&system, "[Desktop Entry]\nExec=foo --new\n").unwrap();
        assert_eq!(launcher_state(&ctx, ID), LauncherState::Replaced);
        fs::remove_file(&system).unwrap();
        assert_eq!(launcher_state(&ctx, ID), LauncherState::Gone);
        assert!(restore_app_desktop_original(&mut ctx, ID).unwrap());
        assert!(!ctx.cfg.apps_desktop_dir.join(ID).exists());
        assert_eq!(fs::read_dir(&ctx.cfg.apps_backup_dir).unwrap().count(), 0);
        assert_eq!(launcher_state(&ctx, ID), LauncherState::Gone);
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn a_launcher_rewritten_by_its_app_wins_over_the_saved_copy() {
        let (mut ctx, base) = test_ctx("rewritten");
        let user = ctx.cfg.apps_desktop_dir.join(ID);
        let saved = ctx.cfg.apps_backup_dir.join(format!("{}.orig", ID));
        fs::write(&saved, "[Desktop Entry]\nExec=old\n").unwrap();
        wrap(&ctx);
        assert_eq!(launcher_state(&ctx, ID), LauncherState::Ready);
        fs::write(&user, "[Desktop Entry]\nExec=new\n").unwrap();
        assert_eq!(launcher_state(&ctx, ID), LauncherState::Replaced);
        assert_eq!(app_original_desktop_file(&ctx, ID).unwrap(), user);
        assert!(restore_app_desktop_original(&mut ctx, ID).unwrap());
        assert!(fs::read_to_string(&user).unwrap().contains("Exec=new"));
        assert!(!saved.exists());
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn only_the_program_being_run_matches() {
        let args = |line: &str| -> Vec<String> { line.split(' ').map(String::from).collect() };
        let run = |exe: &str, line: &str| args_run_program(exe, &args(line), &["/usr/bin/code"]);
        assert!(run("/usr/lib/code/electron", "/usr/bin/code --x"));
        assert!(run("/usr/bin/python3.14", "/usr/bin/python3 -O /usr/bin/code"));
        assert!(run("/usr/lib/jvm/bin/java", "java -jar /opt/x/code.jar"));
        assert!(!run("/usr/bin/vim", "vim code"));
        assert!(!run("/usr/bin/bash", "bash build.sh code"));
        assert!(is_interpreter("/usr/lib/electron37/electron"));
        assert!(is_interpreter("electron37"));
        assert!(!is_interpreter("/usr/bin/claude-desktop"));
    }


    #[test]
    fn detects_the_bypass_slice() {
        let slice = "chromebypass.slice";
        assert!(cgroup_in_slice("/user.slice/user@1000.service/chromebypass.slice/a.scope", slice));
        assert!(cgroup_in_slice("/user.slice/user@1000.service/chromebypass.slice", slice));
        assert!(!cgroup_in_slice("/user.slice/user@1000.service/app-graphical.slice/a.scope", slice));
        assert!(!cgroup_in_slice("/x/notchromebypass.slice/a.scope", slice));
        assert!(!cgroup_in_slice("", slice));
    }
}
