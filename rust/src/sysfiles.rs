use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::config::{is_executable, Ctx, Mode};
use crate::sudoers::sudo_run;
use crate::util::{
    check_interrupt, copy_file_atomic, copy_times, fnv1a64, isatty, run_capture_secs,
    same_text_file, write_file_atomic, Error, Res,
};

pub fn current_exe_path() -> PathBuf {
    std::env::current_exe().unwrap_or_else(|_| PathBuf::from("/proc/self/exe"))
}

fn own_binary_fingerprint() -> (u64, u64) {
    static ONCE: OnceLock<(u64, u64)> = OnceLock::new();
    *ONCE.get_or_init(|| match fs::read(current_exe_path()) {
        Ok(bytes) => (bytes.len() as u64, fnv1a64(&bytes)),
        Err(_) => (0, 0),
    })
}

pub fn same_binary_file(path: &Path) -> bool {
    if !is_executable(path) {
        return false;
    }
    let (want_len, want_hash) = own_binary_fingerprint();
    if want_len == 0 {
        return false;
    }
    let meta = match fs::metadata(path) {
        Ok(m) => m,
        Err(_) => return false,
    };
    if meta.len() != want_len {
        return false;
    }
    match fs::read(path) {
        Ok(bytes) => fnv1a64(&bytes) == want_hash,
        Err(_) => false,
    }
}

fn root_owned_executable(path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    is_executable(path)
        && fs::metadata(path)
            .map(|m| m.uid() == 0 && m.mode() & 0o022 == 0)
            .unwrap_or(false)
}

/// Whether the root-owned copy of this program can be used as it is. After an
/// update it stays one version behind until `--setup` runs with a password.
/// It keeps doing its job meanwhile, so without a terminal to ask for that
/// password an older copy must not block anything; the panel asks for the setup.
pub fn system_binary_ok(ctx: &Ctx, path: &Path) -> bool {
    same_binary_file(path)
        || (ctx.cfg.mode != Mode::Setup && !isatty(0) && root_owned_executable(path))
}

/// What is left to do with `--setup`: nothing (""), all of it ("missing") or
/// just replacing the copy of an older version ("update").
#[derive(Default)]
pub struct SetupCheck {
    seen: Option<([(u64, u64, i64, i64); 2], &'static str)>,
}

impl SetupCheck {
    pub fn state(&mut self, helper: &Path, system: &Path) -> &'static str {
        use std::os::unix::fs::MetadataExt;
        let id = |p: &Path| {
            fs::metadata(p)
                .map(|m| (m.ino(), m.len(), m.mtime(), m.mtime_nsec()))
                .unwrap_or_default()
        };
        // Asked every few seconds: only read them when one has changed.
        let ids = [id(helper), id(system)];
        if let Some((seen, state)) = self.seen {
            if seen == ids {
                return state;
            }
        }
        let state = if !is_executable(system) {
            "missing"
        } else if fs::read(helper).ok() != fs::read(system).ok() {
            "update"
        } else {
            ""
        };
        self.seen = Some((ids, state));
        state
    }
}

/// Installs the root-owned copy unless the current one can be used.
pub fn ensure_system_binary(ctx: &mut Ctx, path: &Path) -> Res<bool> {
    if system_binary_ok(ctx, path) {
        return Ok(false);
    }
    put_binary_system(ctx, path, 0o755)
}

pub fn ensure_trailing_newline(mut s: String) -> String {
    if !s.ends_with('\n') {
        s.push('\n');
    }
    s
}

/// Writes a root-owned system file only when its contents differ.
/// Returns Ok(true) when it changed the file, Ok(false) when already current.
pub fn put_file(ctx: &mut Ctx, path: &Path, mode: u32, content: &str) -> Res<bool> {
    let content = ensure_trailing_newline(content.to_string());
    if same_text_file(path, &content) {
        return Ok(false);
    }
    ctx.put_changed = true;
    let mut tmp = std::env::temp_dir().join(format!(
        "omarchy-iprotate-put.{}.{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    let mut written = false;
    for attempt in 0..100u32 {
        if attempt > 0 {
            tmp = std::env::temp_dir().join(format!(
                "omarchy-iprotate-put.{}.{}.{}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or(0),
                attempt
            ));
        }
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)
        {
            Ok(mut f) => {
                f.write_all(content.as_bytes())
                    .map_err(|e| format!("no pude escribir temporal: {}", e))?;
                written = true;
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(Error::Msg(format!("no pude escribir temporal: {}", e))),
        }
    }
    if !written {
        return Err(Error::Msg("no pude escribir temporal".to_string()));
    }
    let parent = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_string_lossy().to_string(),
        _ => ".".to_string(),
    };
    let mkdir_ok = sudo_run(
        ctx,
        &["mkdir".to_string(), "-p".to_string(), parent],
        true,
    )?;
    let install_ok = if mkdir_ok {
        let mode_str = format!("{:o}", mode);
        sudo_run(
            ctx,
            &[
                "install".to_string(),
                "-m".to_string(),
                mode_str,
                tmp.to_string_lossy().to_string(),
                path.to_string_lossy().to_string(),
            ],
            true,
        )?
    } else {
        false
    };
    let _ = fs::remove_file(&tmp);
    if !install_ok {
        return Err(Error::Msg(format!("no pude escribir {}", path.display())));
    }
    Ok(true)
}

/// Installs a copy of this binary as a root-owned system executable.
pub fn put_binary_system(ctx: &mut Ctx, path: &Path, mode: u32) -> Res<bool> {
    if same_binary_file(path) {
        return Ok(false);
    }
    ctx.put_changed = true;
    let exe = current_exe_path();
    let parent = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_string_lossy().to_string(),
        _ => ".".to_string(),
    };
    let mkdir_ok = sudo_run(
        ctx,
        &["mkdir".to_string(), "-p".to_string(), parent],
        true,
    )?;
    let install_ok = if mkdir_ok {
        let mode_str = format!("{:o}", mode);
        sudo_run(
            ctx,
            &[
                "install".to_string(),
                "-m".to_string(),
                mode_str,
                exe.to_string_lossy().to_string(),
                path.to_string_lossy().to_string(),
            ],
            true,
        )?
    } else {
        false
    };
    if !install_ok {
        return Err(Error::Msg(format!("no pude instalar {}", path.display())));
    }
    Ok(true)
}

/// Installs a copy of this binary into a user-writable path.
pub fn put_binary_user(ctx: &mut Ctx, path: &Path, mode: u32) -> Res<bool> {
    if same_binary_file(path) {
        return Ok(false);
    }
    let exe = current_exe_path();
    copy_file_atomic(&exe, path, Some(mode))
        .map_err(|e| format!("no pude instalar {}: {}", path.display(), e))?;
    ctx.user_file_changed = true;
    Ok(true)
}

pub fn write_user_file(ctx: &mut Ctx, path: &Path, content: &str, mode: u32) -> Res<bool> {
    let content = ensure_trailing_newline(content.to_string());
    if same_text_file(path, &content) {
        return Ok(false);
    }
    write_file_atomic(path, content.as_bytes(), mode)
        .map_err(|e| format!("no pude escribir {}: {}", path.display(), e))?;
    ctx.user_file_changed = true;
    Ok(true)
}

pub fn write_user_raw(ctx: &mut Ctx, path: &Path, src: &Path, mode: u32) -> Res<()> {
    copy_file_atomic(src, path, Some(mode))
        .map_err(|e| format!("no pude restaurar {}: {}", path.display(), e))?;
    let _ = copy_times(src, path);
    ctx.user_file_changed = true;
    Ok(())
}

pub fn daemon_reload_system(ctx: &Ctx) {
    let _ = sudo_run(
        ctx,
        &["systemctl".to_string(), "daemon-reload".to_string()],
        true,
    );
}

pub fn systemctl_user_quiet(args: &[String], timeout_secs: u64) -> Res<bool> {
    let args = if args.first().map(|s| s == "systemctl").unwrap_or(false) {
        &args[1..]
    } else {
        args
    };
    let r = run_capture_secs("systemctl", args, timeout_secs, &[])?;
    check_interrupt()?;
    Ok(r.success)
}

pub fn systemctl_quiet(args: &[String]) -> Res<bool> {
    systemctl_user_quiet(args, 10)
}

fn systemctl_state_active(state: &str) -> bool {
    state == "active"
}

fn systemctl_state_enabled(state: &str) -> bool {
    matches!(
        state,
        "enabled"
            | "enabled-runtime"
            | "linked"
            | "linked-runtime"
            | "alias"
            | "static"
            | "indirect"
            | "generated"
            | "transient"
    )
}

fn systemctl_group_states(verb: &str, units: &[String], parse: fn(&str) -> bool) -> Res<Vec<bool>> {
    if units.is_empty() {
        return Ok(Vec::new());
    }
    let mut args = Vec::with_capacity(units.len() + 1);
    args.push(verb.to_string());
    args.extend(units.iter().cloned());
    let r = run_capture_secs("systemctl", &args, 10, &[])?;
    check_interrupt()?;
    if r.spawn_error.is_none() {
        let lines: Vec<&str> = r.stdout.lines().map(|l| l.trim()).collect();
        if lines.len() == units.len() {
            return Ok(lines.into_iter().map(parse).collect());
        }
    }
    // Compatibility fallback for unusual output or a minimal systemctl shim:
    // preserve the original one-unit `--quiet` checks.
    let mut out = Vec::with_capacity(units.len());
    for unit in units {
        let ok = systemctl_quiet(&[
            "systemctl".to_string(),
            verb.to_string(),
            "--quiet".to_string(),
            unit.clone(),
        ])?;
        out.push(ok);
    }
    Ok(out)
}

/// Queries several units in a single `systemctl is-active` call.
pub fn systemctl_active_states(units: &[String]) -> Res<Vec<bool>> {
    systemctl_group_states("is-active", units, systemctl_state_active)
}

/// Queries several units in a single `systemctl is-enabled` call.
pub fn systemctl_enabled_states(units: &[String]) -> Res<Vec<bool>> {
    systemctl_group_states("is-enabled", units, systemctl_state_enabled)
}

pub fn unit_up(_ctx: &Ctx, unit: &str) -> Res<bool> {
    let enabled = systemctl_quiet(&[
        "systemctl".to_string(),
        "is-enabled".to_string(),
        "--quiet".to_string(),
        unit.to_string(),
    ])?;
    if !enabled {
        return Ok(false);
    }
    systemctl_quiet(&[
        "systemctl".to_string(),
        "is-active".to_string(),
        "--quiet".to_string(),
        unit.to_string(),
    ])
}

pub fn systemctl_user(args: &[String], timeout: Duration) -> Res<bool> {
    let args = if args.first().map(|s| s == "systemctl").unwrap_or(false) {
        &args[1..]
    } else {
        args
    };
    let r = crate::util::run_capture("systemctl", args, timeout, &[])?;
    check_interrupt()?;
    Ok(r.success)
}
