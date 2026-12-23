use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;

use crate::bypass::{
    app_id_is_chrome, app_is_our_override, bypass_master_off, chrome_restore_launcher,
    restore_app_desktop_original,
};
use crate::config::{command_exists, Ctx};
use crate::plugins::{PLUGIN_DROPIN_MARK, PLUGIN_DROPIN_NAME};
use crate::policy::{remove_policy, systemctl_is_active};
use crate::sudoers::sudo_run;
use crate::util::{Error, Res};
use crate::warp::{detect_iface, warp_cli};

fn file_contains(path: &PathBuf, needle: &str) -> bool {
    match fs::read(path) {
        Ok(data) => {
            let n = needle.as_bytes();
            !n.is_empty() && data.windows(n.len()).any(|w| w == n)
        }
        Err(_) => false,
    }
}

pub fn cleanup_plugin_dropins(ctx: &Ctx) {
    let base = &ctx.cfg.plugin_unit_dir;
    if !base.is_dir() {
        return;
    }
    let rd = match fs::read_dir(base) {
        Ok(r) => r,
        Err(_) => return,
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
        let _ = fs::remove_file(&file);
        let _ = fs::remove_dir(&dir);
    }
}

pub fn cleanup_user_installation(ctx: &mut Ctx) -> Res<bool> {
    let _ = chrome_restore_launcher(ctx);
    if let Ok(raw) = fs::read(&ctx.cfg.apps_state_file) {
        for line in raw.split(|b| *b == b'\n') {
            let cleaned: Vec<u8> = line.iter().copied().filter(|b| *b != b'\r').collect();
            let id = String::from_utf8_lossy(&cleaned).to_string();
            let id = id.as_str();
            if id.is_empty() {
                continue;
            }
            if app_id_is_chrome(id) {
                continue;
            }
            let _ = restore_app_desktop_original(ctx, id);
        }
    }
    if ctx.cfg.apps_desktop_dir.is_dir() {
        let mut files: Vec<PathBuf> = Vec::new();
        if let Ok(rd) = fs::read_dir(&ctx.cfg.apps_desktop_dir) {
            for ent in rd.flatten() {
                let path = ent.path();
                let name = ent.file_name();
                let name = name.to_string_lossy();
                if name.starts_with('.') {
                    continue;
                }
                if name.ends_with(".desktop") && path.is_file() {
                    files.push(path);
                }
            }
        }
        files.sort_by(|a, b| a.as_os_str().as_bytes().cmp(b.as_os_str().as_bytes()));
        for file in files {
            let id = file
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            if app_id_is_chrome(&id) {
                continue;
            }
            if !app_is_our_override(&file) {
                continue;
            }
            let _ = restore_app_desktop_original(ctx, &id);
        }
    }
    cleanup_plugin_dropins(ctx);
    let _ = fs::remove_file(&ctx.cfg.apps_wrapper);
    let _ = fs::remove_file(&ctx.cfg.apps_browser_wrapper);
    if let Some(parent) = ctx.cfg.apps_wrapper.parent() {
        let _ = fs::remove_dir(parent);
    }
    let _ = fs::remove_dir(&ctx.cfg.apps_backup_dir);
    let _ = crate::util::run_capture_secs(
        "systemctl",
        &["--user".into(), "daemon-reload".into()],
        10,
        &[],
    );
    Ok(true)
}

pub fn cleanup_installation(ctx: &mut Ctx) -> Res<()> {
    detect_iface(ctx)?;
    let mut rc = false;
    if command_exists("warp-cli") && systemctl_is_active("warp-svc")? {
        let _ = warp_cli(ctx, &["disconnect"]);
    }
    if let Err(e) = remove_policy(ctx) {
        match e {
            Error::Interrupt(s) => return Err(Error::Interrupt(s)),
            Error::Msg(_) => rc = true,
        }
    }
    let _ = sudo_run(
        ctx,
        &[
            "systemctl".into(),
            "disable".into(),
            "--now".into(),
            ctx.cfg.nft_unit.clone(),
        ],
        true,
    );
    let _ = sudo_run(
        ctx,
        &[
            "systemctl".into(),
            "disable".into(),
            "--now".into(),
            ctx.cfg.watchdog_unit.clone(),
        ],
        true,
    );
    let old_quiet = ctx.cfg.quiet;
    ctx.cfg.quiet = true;
    let _ = bypass_master_off(ctx);
    ctx.cfg.quiet = old_quiet;
    let _ = sudo_run(
        ctx,
        &[
            "systemctl".into(),
            "disable".into(),
            "--now".into(),
            ctx.cfg.chrome_watch_unit.clone(),
        ],
        true,
    );
    let mut rm_args: Vec<String> = vec!["rm".into(), "-f".into()];
    rm_args.push(ctx.cfg.nft_file.to_string_lossy().to_string());
    rm_args.push(ctx.cfg.unit_dir.join(&ctx.cfg.nft_unit).to_string_lossy().to_string());
    rm_args.push(ctx.cfg.unit_dir.join(&ctx.cfg.watchdog_unit).to_string_lossy().to_string());
    rm_args.push(ctx.cfg.watchdog_bin.to_string_lossy().to_string());
    rm_args.push(ctx.cfg.chrome_nft_file.to_string_lossy().to_string());
    rm_args.push(ctx.cfg.unit_dir.join(&ctx.cfg.chrome_bypass_unit).to_string_lossy().to_string());
    rm_args.push(ctx.cfg.unit_dir.join(&ctx.cfg.chrome_watch_unit).to_string_lossy().to_string());
    rm_args.push(ctx.cfg.chrome_watch_bin.to_string_lossy().to_string());
    rm_args.push(ctx.cfg.chrome_wrapper.to_string_lossy().to_string());
    let wants = ctx.cfg.unit_dir.join("multi-user.target.wants");
    rm_args.push(wants.join(&ctx.cfg.nft_unit).to_string_lossy().to_string());
    rm_args.push(wants.join(&ctx.cfg.watchdog_unit).to_string_lossy().to_string());
    rm_args.push(wants.join(&ctx.cfg.chrome_bypass_unit).to_string_lossy().to_string());
    rm_args.push(wants.join(&ctx.cfg.chrome_watch_unit).to_string_lossy().to_string());
    rm_args.push(ctx.cfg.down_flag.to_string_lossy().to_string());
    if !sudo_run(ctx, &rm_args, true)? {
        rc = true;
    }
    if !sudo_run(
        ctx,
        &[
            "rm".into(),
            "-rf".into(),
            ctx.cfg.lib_dir.to_string_lossy().to_string(),
        ],
        true,
    )? {
        rc = true;
    }
    if !sudo_run(
        ctx,
        &[
            "rm".into(),
            "-f".into(),
            ctx.cfg.sudoers_file.to_string_lossy().to_string(),
        ],
        true,
    )? {
        rc = true;
    }
    if !sudo_run(
        ctx,
        &["systemctl".into(), "daemon-reload".into()],
        true,
    )? {
        rc = true;
    }
    if !sudo_run(
        ctx,
        &["systemctl".into(), "stop".into(), "warp-svc".into()],
        true,
    )? {
        rc = true;
    }
    if let Err(e) = cleanup_user_installation(ctx) {
        match e {
            Error::Interrupt(s) => return Err(Error::Interrupt(s)),
            Error::Msg(_) => rc = true,
        }
    }
    let _ = fs::remove_file(&ctx.cfg.rule_sum_file);
    let _ = fs::remove_file(&ctx.cfg.rule_off_file);
    let _ = fs::remove_file(&ctx.cfg.marker);
    let _ = fs::remove_file(&ctx.cfg.lockfile);
    if rc {
        ctx.cfg
            .say("aviso: no pude retirar todos los archivos del sistema (¿sudo?)");
    }
    Ok(())
}
