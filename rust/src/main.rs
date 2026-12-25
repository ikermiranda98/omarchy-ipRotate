use std::env;
use std::fs;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::Command;

use iprotate::apps;
use iprotate::bypass::{
    self, app_id_is_chrome, chrome_desired_state, prepare_chrome_system_files,
};
use iprotate::cleanup;
use iprotate::config::{self, command_exists, Config, Ctx, Mode};
use iprotate::daemon;
use iprotate::install;
use iprotate::history::{apps_state_has, log_event, plugin_state_has, remove_marker};
use iprotate::plugins;
use iprotate::sites;
use iprotate::policy::{self, remove_policy, ChromeWatchOp};
use iprotate::status;
use iprotate::sudoers::{self, sudo_run};
use iprotate::sysfiles;
use iprotate::util::{
    euid, init_signals, isatty, now_epoch, run_inherit, Error, Res,
};
use iprotate::warp::{
    self, ensure_packages, ensure_registration, ensure_service, force_v4_after_v6_fail,
    reconnect, rotate_with_old_eg, set_mtu, v6_egress, v6_ok, warp_cli, warp_state,
};

fn result_to_exit(res: Res<i32>) -> i32 {
    match res {
        Ok(code) => code,
        Err(Error::Interrupt(2)) => 130,
        Err(Error::Interrupt(15)) => 143,
        Err(Error::Interrupt(sig)) => 128 + sig,
        Err(Error::Msg(msg)) => {
            eprintln!("error: {}", msg);
            1
        }
    }
}

fn need_arch() -> Res<()> {
    let allow_non_arch = env::var("WARP_ROTATE_ALLOW_NON_ARCH")
        .ok()
        .map(|v| v == "1")
        .unwrap_or(false);
    if !allow_non_arch {
        if !Path::new("/etc/arch-release").is_file() {
            return Err(Error::Msg("esto es para Arch/Omarchy".to_string()));
        }
        if !command_exists("pacman") {
            return Err(Error::Msg("no encuentro pacman".to_string()));
        }
        if !command_exists("sudo") {
            return Err(Error::Msg("no encuentro sudo".to_string()));
        }
    }
    if euid() == 0 {
        return Err(Error::Msg(
            "ejecútalo como tu usuario, no como root".to_string(),
        ));
    }
    Ok(())
}

fn want_terminal_reexec(ctx: &Ctx) -> bool {
    let stdin_tty = isatty(0);
    let stdout_tty = isatty(1);
    if stdin_tty && stdout_tty {
        return false;
    }
    let wayland = env::var("WAYLAND_DISPLAY").unwrap_or_default();
    let display = env::var("DISPLAY").unwrap_or_default();
    if wayland.is_empty() && display.is_empty() {
        return false;
    }
    if env::var("WARP_ROTATE_NO_TTY").ok().as_deref() == Some("1") {
        return false;
    }
    match ctx.cfg.mode {
        Mode::Status
        | Mode::ListApps
        | Mode::ChromeOn
        | Mode::ChromeOff
        | Mode::AppOn
        | Mode::AppOff
        | Mode::AppToggle
        | Mode::PluginOn
        | Mode::PluginOff
        | Mode::PluginToggle
        | Mode::SiteAdd
        | Mode::SiteRemove
        | Mode::SitesPause
        | Mode::SitesResume
        | Mode::SiteList
        | Mode::SiteProxy
        | Mode::SitePolicyWrite
        | Mode::On
        | Mode::Off
        | Mode::Setup
        | Mode::Cleanup
        | Mode::Install
        | Mode::Uninstall
        | Mode::Purge
        | Mode::Help
        | Mode::Daemon
        | Mode::V6Watchdog
        | Mode::ChromeWatchSync
        | Mode::ChromeWatchCleanup
        | Mode::ChromeWatchWatch
        | Mode::ChromeLaunch
        | Mode::AppLaunch
        | Mode::BrowserLaunch => return false,
        Mode::InstallSudoers | Mode::RemoveSudoers | Mode::Rotate => {}
    }
    if ctx.cfg.quiet {
        return false;
    }
    true
}

fn reexec_in_terminal(args: &[String]) -> Res<()> {
    let exe = env::current_exe()
        .ok()
        .and_then(|p| fs::canonicalize(&p).ok().or(Some(p)))
        .unwrap_or_else(|| std::path::PathBuf::from("omarchy-iprotate"));
    let exe_str = exe.to_string_lossy().to_string();
    let terms = ["foot", "alacritty", "ghostty", "kitty", "xterm"];
    for term in terms {
        if !command_exists(term) {
            continue;
        }
        let mut cmd = Command::new(term);
        if term == "kitty" {
            cmd.arg("env");
            cmd.arg("WARP_ROTATE_IN_TERM=1");
            cmd.arg(&exe_str);
        } else {
            cmd.arg("-e");
            cmd.arg("env");
            cmd.arg("WARP_ROTATE_IN_TERM=1");
            cmd.arg(&exe_str);
        }
        cmd.args(args);
        let err = cmd.exec();
        // If exec failed, mimic bash: report/stop trying further? Try next.
        let _ = err;
    }
    Err(Error::Msg("no encontré un emulador de terminal".to_string()))
}

const RESCOPED_ENV: &str = "OMARCHY_IPROTATE_RESCOPED";

/// Processes started from an excluded app (say, an excluded terminal) inherit
/// `chromebypass.slice`, so their traffic skips WARP. Measuring the egress from
/// there makes a healthy tunnel look broken and escalates a rotation up to
/// re-registering the device. Re-run the same command outside the slice.
/// Returns only when no move is needed; otherwise it replaces the process.
fn leave_bypass_slice(cfg: &Config, args: &[String]) -> Res<()> {
    if euid() == 0 || !bypass::cgroup_in_slice(&bypass::pid_cgroup("self"), &cfg.chrome_slice) {
        return Ok(());
    }
    if env::var_os(RESCOPED_ENV).is_none() {
        // A scope keeps the terminal, the pipes and the process id.
        let err = Command::new("systemd-run")
            .args(["--user", "--scope", "--quiet", "--collect", "--slice=app-graphical.slice", "--"])
            .arg(sysfiles::current_exe_path())
            .args(args)
            .env(RESCOPED_ENV, "1")
            .exec();
        eprintln!("aviso: no pude usar systemd-run: {}", err);
    }
    // Reading status is harmless from here, only less accurate.
    if matches!(cfg.mode, Mode::Rotate | Mode::On) {
        return Err(Error::Msg(
            "esta terminal está excluida de WARP y no puedo comprobar el túnel desde ella; usa el panel u otra terminal (no he cambiado nada)".to_string(),
        ));
    }
    Ok(())
}

fn acquire_lock(ctx: &mut Ctx) -> Res<()> {
    let path = ctx.cfg.lockfile.clone();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let file = match fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .mode(0o600)
        .open(&path)
    {
        Ok(f) => f,
        Err(_) => return Ok(()),
    };
    let fd = {
        use std::os::unix::io::AsRawFd;
        file.as_raw_fd()
    };
    let rc = unsafe { libc::flock(fd, libc::LOCK_EX | libc::LOCK_NB) };
    if rc != 0 {
        return Err(Error::Msg("ya hay otra instancia en marcha".to_string()));
    }
    ctx.lock_file = Some(file);
    Ok(())
}

fn cleanup_exit(ctx: &mut Ctx, _code: i32) {
    if ctx.left_disconnected {
        ctx.cfg.say("reconectando WARP antes de salir...");
        let _ = warp_cli(ctx, &["connect"]);
    }
    if ctx.marker_dirty {
        let _ = fs::remove_file(&ctx.cfg.marker);
        ctx.marker_dirty = false;
    }
    if env::var("WARP_ROTATE_IN_TERM").ok().as_deref() == Some("1") && isatty(0) {
        eprint!("Pulsa Enter para cerrar...");
        let _ = std::io::stdout().flush();
        let _ = std::io::stderr().flush();
        let mut line = String::new();
        let _ = std::io::stdin().read_line(&mut line);
    }
}

fn ignore_put<T>(res: Res<T>, ok: &mut bool) -> Res<()> {
    match res {
        Ok(_) => {}
        Err(Error::Interrupt(sig)) => return Err(Error::Interrupt(sig)),
        Err(Error::Msg(_)) => {
            *ok = false;
        }
    }
    Ok(())
}

fn strip_launch_separator(args: &[String]) -> &[String] {
    if args.first().map(|s| s == "--").unwrap_or(false) {
        &args[1..]
    } else {
        args
    }
}

fn run_launch(cfg: &Config) -> Res<i32> {
    use std::os::unix::process::CommandExt;
    let args: &[String] = match cfg.mode {
        // The Chrome wrapper historically passed its arguments verbatim.
        Mode::ChromeLaunch => &cfg.launch_args,
        // The generic app/browser wrappers strip one optional leading `--`.
        Mode::AppLaunch | Mode::BrowserLaunch => strip_launch_separator(&cfg.launch_args),
        _ => return Ok(2),
    };
    let pid = std::process::id();
    let mut cmd = Command::new("/usr/bin/systemd-run");
    cmd.arg("--user")
        .arg("--scope")
        .arg("--quiet")
        .arg("--collect")
        .arg("--slice=chromebypass.slice");
    match cfg.mode {
        Mode::ChromeLaunch => {
            cmd.arg(format!("--unit=app-com.google.Chrome-{}", pid));
            cmd.arg("--");
            cmd.arg(&cfg.chrome_real);
            cmd.args(args);
        }
        Mode::AppLaunch => {
            if args.is_empty() {
                return Ok(2);
            }
            cmd.arg(format!("--unit=warp-bypass-{}", pid));
            cmd.arg("--");
            cmd.args(args);
        }
        Mode::BrowserLaunch => {
            if args.is_empty() {
                return Ok(2);
            }
            let raw_prefix = cfg.browser_prefix.clone().unwrap_or_default();
            let prefix = if raw_prefix.starts_with("app-") {
                raw_prefix
            } else {
                "app-warp-browser".to_string()
            };
            cmd.arg(format!("--unit={}-{}", prefix, pid));
            cmd.arg("--");
            cmd.args(args);
        }
        _ => return Ok(2),
    }
    let err = cmd.exec();
    Err(Error::Msg(format!(
        "no pude lanzar {}: {}",
        "/usr/bin/systemd-run", err
    )))
}

fn run_cli(ctx: &mut Ctx) -> Res<i32> {
    match ctx.cfg.mode {
        Mode::InstallSudoers => {
            sudoers::install_sudoers(ctx)?;
            Ok(0)
        }
        Mode::RemoveSudoers => {
            sudoers::remove_sudoers(ctx)?;
            Ok(0)
        }
        Mode::Setup => {
            let _ = fs::create_dir_all(&ctx.cfg.state_dir);
            sudoers::check_rule(ctx)?;
            sudoers::sudo_prime(ctx)?;
            warp::ensure_packages(ctx)?;
            ctx.cfg.say("preparando archivos del sistema...");
            let mut ok = true;
            ctx.put_changed = false;
            let nft_content = policy::nft_content(ctx);
            let nft_path = ctx.cfg.nft_file.clone();
            ignore_put(sysfiles::put_file(ctx, &nft_path, 0o644, &nft_content), &mut ok)?;
            let nft_unit_content = policy::nft_unit_content(ctx);
            let nft_unit_path = ctx.cfg.unit_dir.join(&ctx.cfg.nft_unit);
            ignore_put(
                sysfiles::put_file(ctx, &nft_unit_path, 0o644, &nft_unit_content),
                &mut ok,
            )?;
            let wd_bin = ctx.cfg.watchdog_bin.clone();
            ignore_put(sysfiles::put_binary_system(ctx, &wd_bin, 0o755), &mut ok)?;
            let wd_unit_content = policy::watchdog_unit_content(ctx);
            let wd_unit_path = ctx.cfg.unit_dir.join(&ctx.cfg.watchdog_unit);
            ignore_put(
                sysfiles::put_file(ctx, &wd_unit_path, 0o644, &wd_unit_content),
                &mut ok,
            )?;
            if !prepare_chrome_system_files(ctx)? {
                ok = false;
            }
            policy::cleanup_legacy_scripts(ctx);
            if ctx.put_changed {
                sysfiles::daemon_reload_system(ctx);
            }
            if !ok {
                return Err(Error::Msg(
                    "no pude preparar los archivos del sistema (¿sudo?)".to_string(),
                ));
            }
            if let Ok(true) = policy::systemctl_is_active(&ctx.cfg.watchdog_unit) {
                let _ = sudoers::sudo_run(
                    ctx,
                    &[
                        "systemctl".into(),
                        "restart".into(),
                        ctx.cfg.watchdog_unit.clone(),
                    ],
                    true,
                );
            }
            let bypass_active =
                policy::systemctl_is_active(&ctx.cfg.chrome_bypass_unit).unwrap_or(false);
            if bypass_active {
                let _ = sudoers::sudo_run(
                    ctx,
                    &[
                        "systemctl".into(),
                        "restart".into(),
                        ctx.cfg.chrome_bypass_unit.clone(),
                    ],
                    true,
                );
            } else if policy::systemctl_is_active(&ctx.cfg.chrome_watch_unit).unwrap_or(false) {
                // Migración desde el vigilante bash o unidad actualizada: si el
                // padre falló (p. ej. slice ausente al arrancar), reiniciar el
                // vigilante lo deja ejecutando el binario nuevo y él recupera
                // chromebypass.service en cuanto exista el slice.
                let _ = sudoers::sudo_run(
                    ctx,
                    &[
                        "systemctl".into(),
                        "restart".into(),
                        ctx.cfg.chrome_watch_unit.clone(),
                    ],
                    true,
                );
            }
            if sudoers::rule_current(ctx) {
                sudoers::write_rule_sum(ctx);
                let _ = fs::remove_file(&ctx.cfg.rule_off_file);
                ctx.cfg.say("regla sudo ya instalada");
            } else {
                sudoers::install_sudoers(ctx)?;
            }
            if let Err(Error::Msg(_)) = sites::sites_reapply(ctx) {
                ctx.cfg
                    .say("aviso: no pude reactivar los sitios con IP rotativa de Chrome");
            }
            if !install::remove_entry(ctx) {
                ctx.cfg.say("aviso: no pude quitar el lanzador antiguo de ipRotate");
            }
            ctx.cfg
                .say("listo: archivos del sistema preparados; el panel ya puede rotar y excluir apps");
            Ok(0)
        }
        Mode::Cleanup => {
            cleanup::cleanup_installation(ctx)?;
            ctx.cfg
                .say("listo: integración del sistema y lanzadores retirados");
            Ok(0)
        }
        Mode::ChromeOn | Mode::ChromeOff => {
            let want = if ctx.cfg.mode == Mode::ChromeOn {
                "on"
            } else {
                "off"
            };
            ctx.chrome_want = want.to_string();
            sudoers::check_rule(ctx)?;
            sudoers::sudo_prime(ctx)?;
            ensure_packages(ctx)?;
            if !bypass::apply_chrome_state(ctx, want)? {
                return Err(Error::Msg(
                    "no pude aplicar el cambio de exclusión de Chrome".to_string(),
                ));
            }
            sudoers::finish_rule(ctx)?;
            if want == "on" {
                ctx.cfg
                    .say("listo: Chrome excluido de WARP (sale por la conexión normal, sin rotar)");
            } else {
                ctx.cfg.say("listo: Chrome incluido en WARP (sin rotar)");
            }
            Ok(0)
        }
        Mode::AppOn | Mode::AppOff | Mode::AppToggle => {
            sudoers::check_rule(ctx)?;
            sudoers::sudo_prime(ctx)?;
            ensure_packages(ctx)?;
            let app_id = ctx.cfg.app_id.clone().unwrap_or_default();
            if app_id_is_chrome(&app_id) {
                let want = match ctx.cfg.mode {
                    Mode::AppOn => "on",
                    Mode::AppOff => "off",
                    Mode::AppToggle => {
                        if chrome_desired_state(ctx) == "on" {
                            "off"
                        } else {
                            "on"
                        }
                    }
                    _ => "off",
                };
                ctx.chrome_want = want.to_string();
                if !bypass::apply_chrome_state(ctx, want)? {
                    return Err(Error::Msg(
                        "no pude aplicar el cambio de exclusión de Chrome".to_string(),
                    ));
                }
                sudoers::finish_rule(ctx)?;
                if want == "on" {
                    ctx.cfg.say(
                        "listo: Chrome excluido de WARP (sale por la conexión normal, sin rotar)",
                    );
                } else {
                    ctx.cfg.say("listo: Chrome incluido en WARP (sin rotar)");
                }
                return Ok(0);
            }
            let ok = match ctx.cfg.mode {
                Mode::AppOn => bypass::app_exclude(ctx, &app_id)?,
                Mode::AppOff => bypass::app_include(ctx, &app_id)?,
                Mode::AppToggle => bypass::app_toggle(ctx, &app_id)?,
                _ => false,
            };
            sudoers::finish_rule(ctx)?;
            if !ok {
                return Err(Error::Msg(format!(
                    "no pude aplicar el cambio de exclusión de {}",
                    app_id
                )));
            }
            let is_excluded = if ctx.cfg.mode == Mode::AppToggle {
                apps_state_has(ctx, &app_id)
            } else {
                ctx.cfg.mode == Mode::AppOn
            };
            if is_excluded {
                ctx.cfg.say(&format!(
                    "listo: {} excluida de WARP (sale por la conexión normal, sin rotar)",
                    app_id
                ));
            } else {
                ctx.cfg
                    .say(&format!("listo: {} incluida en WARP (sin rotar)", app_id));
            }
            Ok(0)
        }
        Mode::PluginOn | Mode::PluginOff | Mode::PluginToggle => {
            sudoers::check_rule(ctx)?;
            sudoers::sudo_prime(ctx)?;
            ensure_packages(ctx)?;
            let plugin_id = ctx.cfg.plugin_id.clone().unwrap_or_default();
            let ok = match ctx.cfg.mode {
                Mode::PluginOn => plugins::plugin_exclude(ctx, &plugin_id)?,
                Mode::PluginOff => plugins::plugin_include(ctx, &plugin_id)?,
                Mode::PluginToggle => plugins::plugin_toggle(ctx, &plugin_id)?,
                _ => false,
            };
            sudoers::finish_rule(ctx)?;
            if !ok {
                return Err(Error::Msg(format!(
                    "no pude aplicar el cambio de exclusión del plugin {}",
                    plugin_id
                )));
            }
            let is_excluded = if ctx.cfg.mode == Mode::PluginToggle {
                plugin_state_has(ctx, &plugin_id)
            } else {
                ctx.cfg.mode == Mode::PluginOn
            };
            if is_excluded {
                ctx.cfg.say(&format!(
                    "listo: plugin {} excluido de WARP (sale por la conexión normal, sin rotar)",
                    plugin_id
                ));
            } else {
                ctx.cfg
                    .say(&format!("listo: plugin {} incluido en WARP (sin rotar)", plugin_id));
            }
            Ok(0)
        }
        Mode::SiteAdd | Mode::SiteRemove => {
            sudoers::check_rule(ctx)?;
            sudoers::sudo_prime(ctx)?;
            let site = ctx.cfg.site.clone().unwrap_or_default();
            if ctx.cfg.mode == Mode::SiteAdd {
                let added = sites::sites_add(ctx, &site)?;
                ctx.cfg.say(&if sites::sites_paused(ctx) {
                    format!("listo: {} guardado; la lista está en pausa", added.join(", "))
                } else {
                    format!("listo: {} usa WARP dentro de Chrome", added.join(", "))
                });
            } else {
                sites::sites_remove(ctx, &site)?;
                ctx.cfg
                    .say(&format!("listo: {} vuelve a la conexión normal", site));
            }
            sudoers::finish_rule(ctx)?;
            Ok(0)
        }
        Mode::SitesPause | Mode::SitesResume => {
            sudoers::check_rule(ctx)?;
            sudoers::sudo_prime(ctx)?;
            let pause = ctx.cfg.mode == Mode::SitesPause;
            sites::sites_set_paused(ctx, pause)?;
            ctx.cfg.say(if pause {
                "listo: lista de sitios en pausa (sigue guardada)"
            } else {
                "listo: lista de sitios activa"
            });
            sudoers::finish_rule(ctx)?;
            Ok(0)
        }
        Mode::On => {
            if !command_exists("warp-cli") {
                return Err(Error::Msg("WARP no está instalado".to_string()));
            }
            sudoers::check_rule(ctx)?;
            sudoers::sudo_prime(ctx)?;
            ctx.cfg.say("encendiendo WARP...");
            ensure_service(ctx)?;
            ensure_registration(ctx)?;
            let _ = warp_cli(ctx, &["mode", "warp"]);
            if warp_state(ctx)? != "connected" {
                if !reconnect(ctx)? {
                    return Err(Error::Msg("no pude conectar WARP".to_string()));
                }
            }
            if ctx.cfg.force_v6 {
                if v6_ok(ctx)? {
                    if !policy::ensure_policy(ctx)? {
                        ctx.cfg
                            .say("aviso: sigo sin el bloqueo IPv4; las apps pueden salir por IPv4");
                    }
                } else {
                    ctx.cfg.say("sin egress IPv6; sigo por IPv4");
                    policy::remove_policy(ctx)?;
                }
            }
            if !prepare_chrome_system_files(ctx)? {
                ctx.cfg
                    .say("aviso: no pude preparar los archivos de exclusión de Chrome");
            }
            log_event(ctx, "on", "");
            sudoers::finish_rule(ctx)?;
            ctx.cfg.say("listo: WARP encendido");
            Ok(0)
        }
        Mode::Off => {
            if !command_exists("warp-cli") {
                return Err(Error::Msg("WARP no está instalado".to_string()));
            }
            sudoers::sudo_prime(ctx)?;
            ctx.cfg.say("apagando WARP y retirando el bloqueo...");
            let _ = warp_cli(ctx, &["disconnect"]);
            policy::remove_policy(ctx)?;
            let ok = sudo_run(
                ctx,
                &[
                    "systemctl".to_string(),
                    "stop".to_string(),
                    "warp-svc".to_string(),
                ],
                true,
            )?;
            if !ok {
                return Err(Error::Msg("no pude parar warp-svc".to_string()));
            }
            log_event(ctx, "off", "");
            ctx.cfg
                .say("listo: WARP apagado y sin bloqueo IPv4 (las exclusiones no cambian)");
            Ok(0)
        }
        Mode::Rotate => {
            if !bypass::chrome_choose_state_for_run(ctx)? {
                ctx.cfg.say("cancelado; no cambio nada");
                return Ok(130);
            }
            if ctx.chrome_toggle_only {
                sudoers::check_rule(ctx)?;
                sudoers::sudo_prime(ctx)?;
                ensure_packages(ctx)?;
                let want = ctx.chrome_want.clone();
                if !bypass::apply_chrome_state(ctx, &want)? {
                    return Err(Error::Msg(
                        "no pude aplicar el cambio de exclusión de Chrome".to_string(),
                    ));
                }
                sudoers::finish_rule(ctx)?;
                if want == "on" {
                    ctx.cfg
                        .say("listo: Chrome excluido de WARP (sin rotar)");
                } else {
                    ctx.cfg.say("listo: Chrome incluido en WARP (sin rotar)");
                }
                return Ok(0);
            }
            sudoers::check_rule(ctx)?;
            sudoers::sudo_prime(ctx)?;
            ensure_packages(ctx)?;
            let want = ctx.chrome_want.clone();
            if !bypass::apply_chrome_state(ctx, &want)? {
                return Err(Error::Msg(
                    "no pude aplicar el estado de exclusión de Chrome".to_string(),
                ));
            }
            ensure_service(ctx)?;
            ensure_registration(ctx)?;
            let _ = warp_cli(ctx, &["mode", "warp"]);
            if ctx.cfg.marker.exists() {
                ctx.cfg.say("recuperando una rotación interrumpida...");
                let _ = fs::remove_file(&ctx.cfg.marker);
            }
            if warp_state(ctx)? != "connected" {
                if !reconnect(ctx)? {
                    return Err(Error::Msg("no pude conectar WARP".to_string()));
                }
            }
            set_mtu(ctx)?;
            let mut prefetched_old_eg: Option<String> = None;
            if ctx.cfg.force_v6 {
                if let Some(ip) = v6_egress(ctx)? {
                    prefetched_old_eg = Some(ip);
                    if !policy::ensure_policy(ctx)? {
                        ctx.cfg
                            .say("aviso: sigo sin el bloqueo IPv4; las apps pueden salir por IPv4");
                    }
                } else {
                    remove_policy(ctx)?;
                    force_v4_after_v6_fail(ctx);
                }
            } else {
                remove_policy(ctx)?;
            }
            if !prepare_chrome_system_files(ctx)? {
                ctx.cfg
                    .say("aviso: no pude preparar los archivos de exclusión de Chrome");
            }
            if rotate_with_old_eg(ctx, prefetched_old_eg)? {
                let now = now_epoch();
                let _ = fs::write(&ctx.cfg.last_file, format!("{}\n", now));
                let _ = fs::write(&ctx.cfg.result_file, format!("ok\t{}\n", now));
                remove_marker(ctx);
                let detail = format!("eg={}->{}", ctx.old_eg, ctx.last_eg);
                log_event(ctx, &format!("ok nivel={}", ctx.level), &detail);
                ctx.cfg.say(&format!(
                    "rotado (nivel {}): {} -> {}",
                    ctx.level, ctx.old_eg, ctx.last_eg
                ));
                if !ctx.cfg.post_rotate_cmd.is_empty() {
                    let cmd = ctx.cfg.post_rotate_cmd.clone();
                    match run_inherit(
                        "bash",
                        &["-c".to_string(), cmd],
                        None,
                        &[],
                    ) {
                        Ok(r) => {
                            if !r.success {
                                ctx.cfg.say("aviso: POST_ROTATE_CMD falló");
                            }
                        }
                        Err(Error::Interrupt(sig)) => return Err(Error::Interrupt(sig)),
                        Err(Error::Msg(_)) => {
                            ctx.cfg.say("aviso: POST_ROTATE_CMD falló");
                        }
                    }
                }
                sudoers::finish_rule(ctx)?;
                Ok(0)
            } else {
                let _ = fs::write(&ctx.cfg.result_file, format!("fail\t{}\n", now_epoch()));
                log_event(ctx, "fail", &format!("eg={}", ctx.old_eg));
                ctx.cfg
                    .say(&format!("no se pudo rotar; mira: {}", ctx.cfg.history.display()));
                sudoers::finish_rule(ctx)?;
                Ok(1)
            }
        }
        _ => Ok(0),
    }
}

fn main() {
    let argv0 = env::args().next().unwrap_or_default();
    let raw_args: Vec<String> = env::args().skip(1).collect();
    let base = Path::new(&argv0)
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();

    let effective_args: Vec<String> = match base.as_str() {
        "chrome-warp-bypass" => {
            let mut v = vec!["--chrome-launch".to_string()];
            v.extend(raw_args.iter().cloned());
            v
        }
        "warp-bypass-launch" => {
            let mut v = vec!["--app-launch".to_string()];
            v.extend(raw_args.iter().cloned());
            v
        }
        "warp-bypass-browser" => {
            if raw_args.is_empty() {
                std::process::exit(2);
            }
            let mut v = vec!["--browser-launch".to_string(), raw_args[0].clone()];
            v.extend(raw_args[1..].iter().cloned());
            v
        }
        _ => raw_args.clone(),
    };

    let cfg = match Config::from_args(&effective_args) {
        Ok(c) => c,
        Err(msg) => {
            eprintln!("error: {}", msg);
            std::process::exit(1);
        }
    };

    let mode = cfg.mode;
    let bypass_arch = matches!(
        mode,
        Mode::Daemon
            | Mode::V6Watchdog
            | Mode::ChromeWatchSync
            | Mode::ChromeWatchCleanup
            | Mode::ChromeWatchWatch
            | Mode::ChromeLaunch
            | Mode::AppLaunch
            | Mode::BrowserLaunch
            | Mode::Install
            | Mode::Uninstall
            | Mode::Purge
            | Mode::Help
    );
    if mode == Mode::Help {
        print!("{}", config::usage());
        std::process::exit(0);
    }

    if matches!(mode, Mode::Rotate | Mode::On | Mode::Status | Mode::Daemon) {
        if let Err(e) = leave_bypass_slice(&cfg, &effective_args) {
            std::process::exit(result_to_exit(Err(e)));
        }
    }

    if mode == Mode::Daemon {
        let ctx = Ctx::new(cfg);
        let code = daemon::run_daemon(ctx);
        std::process::exit(code);
    }
    if matches!(
        mode,
        Mode::ChromeLaunch | Mode::AppLaunch | Mode::BrowserLaunch
    ) {
        let res = run_launch(&cfg);
        let code = result_to_exit(res);
        std::process::exit(code);
    }
    if matches!(mode, Mode::SiteList | Mode::SiteProxy | Mode::SitePolicyWrite) {
        let ctx = Ctx::new(cfg);
        let res = match mode {
            Mode::SiteProxy => sites::run_site_proxy(&ctx),
            Mode::SitePolicyWrite => sites::run_policy_writer(&ctx),
            _ => {
                for site in sites::sites_list(&ctx) {
                    println!("{}", site);
                }
                Ok(())
            }
        };
        std::process::exit(result_to_exit(res.map(|_| 0)));
    }
    if matches!(mode, Mode::V6Watchdog | Mode::ChromeWatchSync | Mode::ChromeWatchCleanup | Mode::ChromeWatchWatch) {
        let ctx = Ctx::new(cfg);
        let res: Res<()> = match mode {
            Mode::V6Watchdog => policy::run_v6_watchdog(&ctx),
            Mode::ChromeWatchSync => policy::run_chrome_watch(&ctx, ChromeWatchOp::Sync),
            Mode::ChromeWatchCleanup => policy::run_chrome_watch(&ctx, ChromeWatchOp::Cleanup),
            Mode::ChromeWatchWatch => policy::run_chrome_watch(&ctx, ChromeWatchOp::Watch),
            _ => Ok(()),
        };
        let code = result_to_exit(res.map(|_| 0));
        std::process::exit(code);
    }

    // The old bash entry point installed its EXIT/INT/TERM traps before any
    // mode dispatch (except --help/config errors).  Daemon, watchdog, Chrome
    // watcher and wrapper modes are separate executables/units: they must keep
    // the default SIGTERM/SIGINT behaviour so systemd/Quickshell can stop them.
    init_signals();
    let mut ctx = Ctx::new(cfg);

    if want_terminal_reexec(&ctx) {
        if let Err(e) = reexec_in_terminal(&effective_args) {
            let code = result_to_exit(Err(e));
            cleanup_exit(&mut ctx, code);
            std::process::exit(code);
        }
    }

    if !bypass_arch {
        if let Err(e) = need_arch() {
            let code = result_to_exit(Err(e));
            cleanup_exit(&mut ctx, code);
            std::process::exit(code);
        }
    }

    if mode == Mode::Status {
        let res = status::status_mode(&mut ctx).map(|_| 0);
        let code = result_to_exit(res);
        cleanup_exit(&mut ctx, code);
        std::process::exit(code);
    }
    if mode == Mode::ListApps {
        let res = apps::list_apps_mode(&ctx).map(|_| 0);
        let code = result_to_exit(res);
        cleanup_exit(&mut ctx, code);
        std::process::exit(code);
    }
    if matches!(mode, Mode::Install | Mode::Uninstall | Mode::Purge) {
        let res = install::run_mode(&mut ctx);
        let code = result_to_exit(res);
        cleanup_exit(&mut ctx, code);
        std::process::exit(code);
    }

    let res = (|| -> Res<i32> {
        acquire_lock(&mut ctx)?;
        warp::detect_iface(&mut ctx)?;
        run_cli(&mut ctx)
    })();
    let code = result_to_exit(res);
    cleanup_exit(&mut ctx, code);
    std::process::exit(code);
}
