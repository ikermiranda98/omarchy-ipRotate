use std::env;
use std::fs;
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use serde_json::Value;

use crate::config::{
    command_exists, env_nonempty, is_executable, which, Ctx, Mode, PLUGIN_ID,
};
use crate::util::{
    check_interrupt, copy_file_atomic, euid, isatty, run_capture_secs, Error, Res,
};

const DEFAULT_REPO_URL: &str = "https://github.com/ikermiranda98/omarchy-iprotate.git";
const DESKTOP_MARKER: &[u8] = b"# Managed by omarchy-iprotate:";
const PLUGIN_DROPIN_MARKER: &[u8] = b"# Managed by omarchy-iprotate: plugin bypass";

fn say(ctx: &Ctx, msg: &str) {
    if !ctx.cfg.quiet {
        println!("  {}", msg);
    }
}

fn path_present(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

fn plugin_target(ctx: &Ctx) -> PathBuf {
    ctx.cfg.config_home.join("omarchy").join("plugins").join(PLUGIN_ID)
}

fn repo_url() -> String {
    env_nonempty("IPROTATE_REPO").unwrap_or_else(|| DEFAULT_REPO_URL.to_string())
}

fn usage_has(helper: &Path, flag: &str) -> bool {
    match run_capture_secs(helper.to_string_lossy().as_ref(), &["--help".into()], 10, &[]) {
        Ok(r) => r.stdout.split_whitespace().any(|word| word == flag),
        Err(_) => false,
    }
}

/// True if this binary understands the Rust installer subcommands. The bash
/// bootstrap uses this to avoid handing work to an older helper.
pub fn helper_has_installer(helper: &Path) -> bool {
    is_executable(helper) && usage_has(helper, "--install")
}

fn bootstrapped() -> bool {
    env::var("IPROTATE_BOOTSTRAPPED").ok().as_deref() == Some("1")
}

fn fresh_override() -> Option<bool> {
    match env::var("IPROTATE_FRESH_INSTALL").ok().as_deref() {
        Some("1") => Some(true),
        Some("0") => Some(false),
        _ => None,
    }
}

fn home_dir() -> PathBuf {
    env_nonempty("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"))
}

fn tool_version_ok(path: &Path) -> bool {
    if !is_executable(path) {
        return false;
    }
    match run_capture_secs(path.to_string_lossy().as_ref(), &["--version".into()], 5, &[]) {
        Ok(r) => r.success,
        Err(_) => false,
    }
}

fn find_tool(env_name: &str, name: &str) -> Option<PathBuf> {
    if let Some(v) = env::var_os(env_name) {
        if !v.is_empty() {
            let p = PathBuf::from(&v);
            if tool_version_ok(&p) {
                return Some(p);
            }
        }
    }
    if let Some(p) = which(name) {
        if tool_version_ok(&p) {
            return Some(p);
        }
    }
    let home = home_dir();
    let cargo_home = env_nonempty("CARGO_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".cargo"));
    let candidates = [
        cargo_home.join("bin").join(name),
        home.join(".cargo").join("bin").join(name),
        PathBuf::from("/usr/bin").join(name),
    ];
    for p in candidates {
        if tool_version_ok(&p) {
            return Some(p);
        }
    }
    None
}

fn find_cargo() -> Option<PathBuf> {
    find_tool("CARGO", "cargo")
}

fn find_rustc() -> Option<PathBuf> {
    find_tool("RUSTC", "rustc")
}

fn wait_child_interruptible(child: &mut Child) -> Res<bool> {
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                check_interrupt()?;
                return Ok(status.success());
            }
            Ok(None) => {
                if let Err(e) = check_interrupt() {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(e);
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(_) => return Ok(false),
        }
    }
}

fn run_inherit_status(program: &str, args: &[String], stdin_tty: bool) -> Res<bool> {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit());
    let mut tty = None;
    if stdin_tty && !isatty(0) {
        if let Ok(f) = fs::File::open("/dev/tty") {
            tty = Some(f);
        }
    }
    if let Some(f) = tty {
        cmd.stdin(Stdio::from(f));
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(_) => return Ok(false),
    };
    wait_child_interruptible(&mut child)
}

fn run_with_tty(program: &str, args: &[String]) -> Res<bool> {
    if isatty(0) {
        run_inherit_status(program, args, false)
    } else if let Ok(f) = fs::File::open("/dev/tty") {
        let mut cmd = Command::new(program);
        cmd.args(args)
            .stdin(Stdio::from(f))
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit());
        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(_) => return Ok(false),
        };
        wait_child_interruptible(&mut child)
    } else {
        run_inherit_status(program, args, false)
    }
}

fn run_sudo_installer(args: &[String], quiet: bool) -> Res<bool> {
    if args.is_empty() {
        return Ok(false);
    }
    if euid() == 0 {
        return run_inherit_status(&args[0], &args[1..], false);
    }
    let mut full: Vec<String> = vec!["sudo".into()];
    let mut tty_file = None;
    if isatty(0) {
        full.extend(args.iter().cloned());
    } else if let Ok(f) = fs::File::open("/dev/tty") {
        full.extend(args.iter().cloned());
        tty_file = Some(f);
    } else {
        full.push("-n".into());
        full.extend(args.iter().cloned());
    }
    let mut cmd = Command::new("sudo");
    cmd.args(&full[1..])
        .stdin(Stdio::inherit())
        .stdout(if quiet { Stdio::null() } else { Stdio::inherit() })
        .stderr(if quiet { Stdio::null() } else { Stdio::inherit() });
    if let Some(f) = tty_file {
        cmd.stdin(Stdio::from(f));
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(_) => return Ok(false),
    };
    wait_child_interruptible(&mut child)
}

fn ensure_install_dependencies(ctx: &Ctx) -> Res<()> {
    let mut pkgs: Vec<String> = Vec::new();
    let mut add_pkg = |pkg: &str| {
        if !pkg.is_empty() && !pkgs.iter().any(|p| p == pkg) {
            pkgs.push(pkg.to_string());
        }
    };

    say(ctx, "Checking required packages...");
    if !command_exists("jq") {
        add_pkg("jq");
    }
    if !command_exists("git") {
        add_pkg("git");
    }
    if !command_exists("curl") {
        add_pkg("curl");
    }
    if !command_exists("nft") {
        add_pkg("nftables");
    }
    if !command_exists("ip") || !command_exists("ss") {
        add_pkg("iproute2");
    }
    if !command_exists("cc") && !command_exists("gcc") {
        add_pkg("base-devel");
    }
    if !command_exists("make") {
        add_pkg("base-devel");
    }
    if !command_exists("gum") {
        add_pkg("gum");
    }
    let mut cargo = find_cargo();
    let mut rustc = find_rustc();
    if cargo.is_none() || rustc.is_none() {
        add_pkg("rust");
    }

    if !pkgs.is_empty() {
        let list = pkgs.join(" ");
        if !command_exists("pacman") {
            return Err(Error::Msg(format!(
                "pacman is required to install missing packages: {}",
                list
            )));
        }
        if !command_exists("sudo") {
            return Err(Error::Msg(format!(
                "sudo is required to install missing packages: {}",
                list
            )));
        }
        say(ctx, &format!("Installing missing packages: {}", list));
        let mut args = vec![
            "pacman".to_string(),
            "-S".to_string(),
            "--needed".to_string(),
            "--noconfirm".to_string(),
            "--".to_string(),
        ];
        args.extend(pkgs.iter().cloned());
        if !run_sudo_installer(&args, false)? {
            return Err(Error::Msg(format!(
                "could not install missing packages: {}",
                list
            )));
        }
        cargo = find_cargo();
        rustc = find_rustc();
    } else {
        say(ctx, "Required packages are already installed.");
    }

    for c in ["jq", "git", "curl", "nft", "ip", "ss", "gum"] {
        if !command_exists(c) {
            return Err(Error::Msg(format!(
                "required command '{}' is missing after dependency setup",
                c
            )));
        }
    }
    if !command_exists("cc") && !command_exists("gcc") {
        return Err(Error::Msg(
            "a C compiler is required to build the Rust backend".to_string(),
        ));
    }
    if !command_exists("make") {
        return Err(Error::Msg(
            "make is required to build Rust dependencies".to_string(),
        ));
    }
    if cargo.is_none() {
        return Err(Error::Msg(
            "cargo is required to build the Rust backend".to_string(),
        ));
    }
    if rustc.is_none() {
        return Err(Error::Msg(
            "rustc is required to build the Rust backend".to_string(),
        ));
    }
    Ok(())
}

fn build_helper(ctx: &Ctx, cargo: &Path, target: &Path) -> Res<()> {
    let rust_dir = target.join("rust");
    if !rust_dir.join("Cargo.toml").is_file() {
        return Err(Error::Msg(format!(
            "Rust backend source not found at {}",
            rust_dir.display()
        )));
    }
    let cargo_dir = cargo.parent().unwrap_or_else(|| Path::new(""));
    say(ctx, "Building Rust backend...");
    let old_path = env::var_os("PATH").unwrap_or_default();
    let mut new_path = cargo_dir.as_os_str().to_os_string();
    if !old_path.is_empty() {
        new_path.push(":");
        new_path.push(old_path);
    }
    let mut cmd = Command::new(cargo);
    cmd.arg("build")
        .arg("--release")
        .arg("--locked")
        .current_dir(&rust_dir)
        .env("PATH", new_path)
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit());
    let mut child = cmd
        .spawn()
        .map_err(|_| Error::Msg("could not build the Rust backend (check cargo and network)".to_string()))?;
    if !wait_child_interruptible(&mut child)? {
        return Err(Error::Msg(
            "could not build the Rust backend (check cargo and network)".to_string(),
        ));
    }
    let src = rust_dir.join("target/release/omarchy-iprotate");
    let helper_dir = target.join("helper");
    fs::create_dir_all(&helper_dir)
        .map_err(|e| Error::Msg(format!("could not create {}: {}", helper_dir.display(), e)))?;
    let dst = helper_dir.join("omarchy-iprotate");
    copy_file_atomic(&src, &dst, Some(0o755))
        .map_err(|e| Error::Msg(format!("could not install {}: {}", dst.display(), e)))?;
    Ok(())
}

fn is_iprotate_plugin(target: &Path) -> bool {
    let raw = match fs::read(target.join("manifest.json")) {
        Ok(v) => v,
        Err(_) => return false,
    };
    match serde_json::from_slice::<Value>(&raw) {
        Ok(v) => v.get("id").and_then(|x| x.as_str()) == Some(PLUGIN_ID),
        Err(_) => false,
    }
}

fn plugin_list_json() -> Option<Vec<Value>> {
    let r = run_capture_secs(
        "omarchy",
        &[
            "plugin".to_string(),
            "list".to_string(),
            "--json".to_string(),
        ],
        20,
        &[],
    )
    .ok()?;
    if !r.success {
        return None;
    }
    serde_json::from_str::<Value>(&r.stdout)
        .ok()
        .and_then(|v| v.as_array().cloned())
}

fn plugin_listed() -> bool {
    plugin_list_json()
        .map(|list| {
            list.iter().any(|item| {
                item.get("id").and_then(|v| v.as_str()) == Some(PLUGIN_ID)
            })
        })
        .unwrap_or(false)
}

fn plugin_enabled() -> bool {
    plugin_list_json()
        .map(|list| {
            list.iter().any(|item| {
                item.get("id").and_then(|v| v.as_str()) == Some(PLUGIN_ID)
                    && item.get("enabled").and_then(|v| v.as_bool()) == Some(true)
            })
        })
        .unwrap_or(false)
}

fn refresh_desktop(ctx: &Ctx) {
    let apps = ctx.cfg.data_home.join("applications");
    if command_exists("update-desktop-database") {
        let _ = run_capture_secs(
            "update-desktop-database",
            &[apps.to_string_lossy().to_string()],
            20,
            &[],
        );
    }
    let hicolor = ctx.cfg.data_home.join("icons/hicolor");
    if command_exists("gtk-update-icon-cache") {
        let _ = run_capture_secs(
            "gtk-update-icon-cache",
            &[
                "-q".into(),
                "-t".into(),
                "-f".into(),
                hicolor.to_string_lossy().to_string(),
            ],
            20,
            &[],
        );
    }
}

/// ipRotate lives only in the bar. Up to 1.2.2 it also had an entry in the app
/// launcher, which this removes. Returns false if something could not go.
pub fn remove_entry(ctx: &Ctx) -> bool {
    let data = &ctx.cfg.data_home;
    let files = [
        data.join("applications").join(format!("{}.desktop", PLUGIN_ID)),
        data.join("icons/hicolor/scalable/apps")
            .join(format!("{}.svg", PLUGIN_ID)),
    ];
    if !files.iter().any(|f| path_present(f)) {
        return true;
    }
    for file in &files {
        let _ = fs::remove_file(file);
    }
    refresh_desktop(ctx);
    !files.iter().any(|f| path_present(f))
}

fn combined_output(r: &crate::util::RunResult) -> String {
    let mut out = r.stdout.clone();
    if !r.stderr.is_empty() {
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(&r.stderr);
    }
    out
}

fn print_output_to_stdout(text: &str) {
    if text.is_empty() {
        return;
    }
    print!("{}", text);
    if !text.ends_with('\n') {
        println!();
    } else {
        let _ = std::io::stdout().flush();
    }
}

fn print_output_to_stderr(text: &str) {
    if text.is_empty() {
        return;
    }
    eprint!("{}", text);
    if !text.ends_with('\n') {
        eprintln!();
    }
}

fn legacy_temp_dir() -> Res<PathBuf> {
    let base = env::temp_dir();
    let pid = std::process::id();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    for attempt in 0..100u32 {
        let dir = base.join(format!(
            "omarchy-iprotate.legacy.{}.{}.{}",
            pid, now, attempt
        ));
        match fs::create_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(Error::Msg(format!("mktemp failed: {}", e))),
        }
    }
    Err(Error::Msg("mktemp failed".to_string()))
}

fn acquire_plugin(ctx: &Ctx, url: &str) -> Res<bool> {
    let target = plugin_target(ctx);
    let mut fresh = false;
    if path_present(&target) {
        if !is_iprotate_plugin(&target) {
            return Err(Error::Msg(format!(
                "{} exists but is not the ipRotate plugin; move it away first.",
                target.display()
            )));
        }
        if target.join(".git").is_dir() {
            say(ctx, &format!("Updating {} from {}", PLUGIN_ID, url));
            let args = vec![
                "plugin".to_string(),
                "update".to_string(),
                PLUGIN_ID.to_string(),
                "--yes".to_string(),
            ];
            let r = run_capture_secs("omarchy", &args, 300, &[])?;
            let output = combined_output(&r);
            if r.success {
                print_output_to_stdout(&output);
            } else {
                print_output_to_stderr(&output);
                say(
                    ctx,
                    &format!(
                        "warning: could not update {} (network unavailable or local changes); keeping the installed copy",
                        PLUGIN_ID
                    ),
                );
                if command_exists("warp-cli") {
                    let active = run_capture_secs(
                        "systemctl",
                        &[
                            "is-active".into(),
                            "--quiet".into(),
                            "warp-svc".into(),
                        ],
                        5,
                        &[],
                    )
                    .map(|r| r.success)
                    .unwrap_or(false);
                    if active {
                        say(
                            ctx,
                            "  If WARP is on, its IPv4 block can prevent reaching GitHub. Turn WARP off in ipRotate and try again.",
                        );
                    }
                }
            }
        } else {
            say(ctx, "Replacing legacy non-git install with a git-managed plugin");
            let backup_root = legacy_temp_dir()?;
            let legacy_backup = backup_root.join("plugin");
            if let Err(e) = fs::rename(&target, &legacy_backup) {
                let _ = fs::remove_dir_all(&backup_root);
                return Err(Error::Msg(format!(
                    "could not move {}: {}",
                    target.display(),
                    e
                )));
            }
            let args = vec![
                "plugin".to_string(),
                "add".to_string(),
                url.to_string(),
                "--enable".to_string(),
                "--yes".to_string(),
            ];
            let ok = run_with_tty("omarchy", &args)?;
            if !ok {
                let _ = fs::rename(&legacy_backup, &target);
                let _ = fs::remove_dir_all(&backup_root);
                return Err(Error::Msg(format!(
                    "could not add {} from {}",
                    PLUGIN_ID, url
                )));
            }
            let _ = fs::remove_dir_all(&backup_root);
        }
    } else {
        say(ctx, &format!("Installing {} from {}", PLUGIN_ID, url));
        let args = vec![
            "plugin".to_string(),
            "add".to_string(),
            url.to_string(),
            "--enable".to_string(),
            "--yes".to_string(),
        ];
        if !run_with_tty("omarchy", &args)? {
            return Err(Error::Msg(format!(
                "could not add {} from {}",
                PLUGIN_ID, url
            )));
        }
        fresh = true;
    }
    Ok(fresh)
}

fn ensure_plugin_enabled(ctx: &Ctx) -> Res<()> {
    if plugin_enabled() {
        return Ok(());
    }
    say(ctx, &format!("Enabling {}", PLUGIN_ID));
    let args = vec![
        "plugin".to_string(),
        "enable".to_string(),
        PLUGIN_ID.to_string(),
        "--section".to_string(),
        "right".to_string(),
    ];
    if !run_with_tty("omarchy", &args)? {
        return Err(Error::Msg(format!("could not enable {}", PLUGIN_ID)));
    }
    Ok(())
}

fn write_fresh_preferences(ctx: &Ctx) -> Res<()> {
    fs::create_dir_all(&ctx.cfg.state_dir)
        .map_err(|e| Error::Msg(format!("could not create {}: {}", ctx.cfg.state_dir.display(), e)))?;
    let chrome = ctx.cfg.chrome_state_file.clone();
    if !chrome.exists() {
        fs::write(&chrome, b"off\n")
            .map_err(|e| Error::Msg(format!("could not write {}: {}", chrome.display(), e)))?;
    }
    let excluded = ctx.cfg.apps_state_file.clone();
    if !excluded.exists() {
        fs::File::create(&excluded)
            .map_err(|e| Error::Msg(format!("could not create {}: {}", excluded.display(), e)))?;
    }
    Ok(())
}

fn system_prepared(ctx: &Ctx, target: &Path) -> bool {
    let sysbin = ctx.cfg.watchdog_bin.clone();
    let helper = target.join("helper/omarchy-iprotate");
    if !is_executable(&sysbin)
        || !ctx.cfg.nft_file.exists()
        || !is_executable(&helper)
        || fs::read(&sysbin).ok() != fs::read(&helper).ok()
    {
        return false;
    }
    for c in ["warp-cli", "nft", "ip", "ss", "curl"] {
        if !command_exists(c) {
            return false;
        }
    }
    true
}

fn run_automatic_setup(ctx: &Ctx, target: &Path) -> Res<()> {
    let helper = target.join("helper/omarchy-iprotate");
    let helper_s = helper.to_string_lossy().to_string();
    if env::var("IPROTATE_NO_SETUP").ok().as_deref() == Some("1") || !is_executable(&helper) {
        say(
            ctx,
            "One-time setup (from a terminal, asks for sudo once) before using New IP from the panel:",
        );
        say(ctx, &format!("  \"{}\" --setup", helper_s));
        return Ok(());
    }
    let args = vec!["--setup".to_string()];
    if isatty(0) || fs::File::open("/dev/tty").is_ok() {
        say(ctx, "Preparing system integration (asks for sudo once)...");
        let ok = run_with_tty(&helper_s, &args)?;
        if ok {
            say(
                ctx,
                "System integration ready: New IP and exclusions work from the panel.",
            );
        } else {
            say(
                ctx,
                "warning: automatic setup could not finish; run it again in a terminal:",
            );
            say(ctx, &format!("  \"{}\" --setup", helper_s));
        }
    } else {
        say(
            ctx,
            "No terminal available for the one-time setup. Run once in a terminal:",
        );
        say(ctx, &format!("  \"{}\" --setup", helper_s));
    }
    Ok(())
}

fn manifest_version(target: &Path) -> String {
    fs::read(target.join("manifest.json"))
        .ok()
        .and_then(|raw| serde_json::from_slice::<Value>(&raw).ok())
        .and_then(|v| {
            v.get("version").and_then(|x| match x {
                Value::String(s) => Some(s.clone()),
                Value::Number(n) => Some(n.to_string()),
                _ => None,
            })
        })
        .unwrap_or_else(|| "unknown".to_string())
}

fn run_install(ctx: &mut Ctx) -> Res<i32> {
    if !command_exists("omarchy") {
        return Err(Error::Msg(
            "Omarchy is required (the omarchy command was not found).".to_string(),
        ));
    }
    if !command_exists("omarchy-shell") {
        return Err(Error::Msg(
            "Omarchy Shell is required (the omarchy-shell command was not found).".to_string(),
        ));
    }
    let target = plugin_target(ctx);
    let url = repo_url();
    let boot = bootstrapped();
    let mut fresh = fresh_override().unwrap_or(false);

    if !boot {
        ensure_install_dependencies(ctx)?;
        if find_cargo().is_none() {
            return Err(Error::Msg(
                "cargo is required to build the Rust backend; install the rust package or rustup"
                    .to_string(),
            ));
        }
        fresh = acquire_plugin(ctx, &url)?;
    }

    ensure_plugin_enabled(ctx)?;
    if fresh {
        write_fresh_preferences(ctx)?;
    }

    if !boot {
        let cargo = find_cargo().ok_or_else(|| {
            Error::Msg(
                "cargo is required to build the Rust backend; install the rust package or rustup"
                    .to_string(),
            )
        })?;
        build_helper(ctx, &cargo, &target)?;
    }

    if !remove_entry(ctx) {
        say(ctx, "warning: the old launcher entry could not be removed");
    }

    let version = manifest_version(&target);
    say(
        ctx,
        &format!(
            "Installed ipRotate {}. Look for its icon in the bar, or run:",
            version
        ),
    );
    say(ctx, "  omarchy-shell omarchy-iprotate toggle");
    if fresh || !system_prepared(ctx, &target) {
        run_automatic_setup(ctx, &target)?;
    }
    Ok(0)
}

fn remove_dir_if_empty(path: &Path) {
    let _ = fs::remove_dir(path);
}

fn cleanup_restored_files(ctx: &Ctx) -> bool {
    let cfg = &ctx.cfg;
    let prewarm = cfg
        .config_home
        .join("systemd/user/omarchy-browser-prewarm.service.d/10-chrome-warp-bypass.conf");
    let apps = cfg.data_home.join("applications");
    let backup = cfg.state_dir.join("desktop-backup");
    let wrappers = cfg.data_home.join("omarchy-iprotate");
    let mut rc = true;

    if path_present(&wrappers) {
        let is_dir = fs::symlink_metadata(&wrappers)
            .map(|m| m.file_type().is_dir())
            .unwrap_or(false);
        let res = if is_dir {
            fs::remove_dir_all(&wrappers)
        } else {
            fs::remove_file(&wrappers)
        };
        if res.is_err() || path_present(&wrappers) {
            rc = false;
        }
    }

    if path_present(&prewarm) {
        if fs::remove_file(&prewarm).is_err() || path_present(&prewarm) {
            rc = false;
        }
    }
    if let Some(parent) = prewarm.parent() {
        remove_dir_if_empty(parent);
    }

    let user_systemd = cfg.config_home.join("systemd/user");
    if user_systemd.is_dir() {
        if let Ok(rd) = fs::read_dir(&user_systemd) {
            for ent in rd.flatten() {
                let dir = ent.path();
                if !ent.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                    continue;
                }
                let file = dir.join("10-iprotate-bypass.conf");
                let is_file = fs::symlink_metadata(&file)
                    .map(|m| m.file_type().is_file())
                    .unwrap_or(false);
                if !is_file {
                    continue;
                }
                if let Ok(bytes) = fs::read(&file) {
                    if bytes
                        .windows(PLUGIN_DROPIN_MARKER.len())
                        .any(|w| w == PLUGIN_DROPIN_MARKER)
                    {
                        if fs::remove_file(&file).is_err() || path_present(&file) {
                            rc = false;
                        }
                        remove_dir_if_empty(&dir);
                    }
                }
            }
        }
    }

    if backup.is_dir() {
        if let Ok(rd) = fs::read_dir(&backup) {
            let entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
            for f in entries {
                let name = match f.file_name().and_then(|n| n.to_str()) {
                    Some(n) => n.to_string(),
                    None => continue,
                };
                if name.starts_with('.') {
                    continue;
                }
                if let Some(id) = name.strip_suffix(".orig") {
                    if id.is_empty() {
                        continue;
                    }
                    let dst = apps.join(id);
                    // A launcher that is not ours is newer than the copy.
                    let copied = !crate::bypass::app_is_our_override(&dst)
                        || (fs::copy(&f, &dst).is_ok() && path_present(&dst));
                    if copied {
                        if fs::remove_file(&f).is_err() {
                            rc = false;
                        }
                    } else {
                        rc = false;
                    }
                } else if let Some(id) = name.strip_suffix(".none") {
                    if id.is_empty() {
                        rc = false;
                        continue;
                    }
                    let dst = apps.join(id);
                    let ours = || crate::bypass::app_is_our_override(&dst);
                    if ours() && fs::remove_file(&dst).is_err() {
                        rc = false;
                    }
                    if !ours() {
                        if fs::remove_file(&f).is_err() || path_present(&f) {
                            rc = false;
                        }
                    } else {
                        rc = false;
                    }
                }
            }
        }
    }
    if path_present(&backup) {
        remove_dir_if_empty(&backup);
        if path_present(&backup) {
            rc = false;
        }
    }

    if apps.is_dir() {
        if let Ok(rd) = fs::read_dir(&apps) {
            for ent in rd.flatten() {
                let path = ent.path();
                let ft = match ent.file_type() {
                    Ok(t) => t,
                    Err(_) => continue,
                };
                if !ft.is_file() {
                    continue;
                }
                let name = ent.file_name();
                let name = name.to_string_lossy();
                if !name.ends_with(".desktop") {
                    continue;
                }
                if let Ok(bytes) = fs::read(&path) {
                    let first = bytes
                        .split(|b| *b == b'\n')
                        .next()
                        .unwrap_or(&[]);
                    if first
                        .windows(DESKTOP_MARKER.len())
                        .any(|w| w == DESKTOP_MARKER)
                    {
                        if fs::remove_file(&path).is_err() || path_present(&path) {
                            rc = false;
                        }
                    }
                }
            }
        }
    }

    if command_exists("systemctl") {
        let _ = run_capture_secs(
            "systemctl",
            &["--user".into(), "daemon-reload".into()],
            10,
            &[],
        );
    }
    rc
}

fn is_ours(value: &Value, id: &str) -> bool {
    match value {
        Value::Object(map) => map
            .get("id")
            .and_then(|v| v.as_str())
            .map(|s| s == id)
            .unwrap_or(false),
        Value::String(s) => s == id,
        _ => false,
    }
}

fn drop_ours_array(value: &mut Value, id: &str) {
    if let Value::Array(arr) = value {
        arr.retain(|item| !is_ours(item, id));
    }
}

fn temp_sibling(path: &Path) -> PathBuf {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let name = path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "tmp".to_string());
    let pid = std::process::id();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    for attempt in 0..100u32 {
        let cand = parent.join(format!(".{}.{}.{}.{}", name, pid, now, attempt));
        if fs::symlink_metadata(&cand).is_err() {
            return cand;
        }
    }
    parent.join(format!(".{}.{}", name, pid))
}

fn scrub_shell_config(ctx: &Ctx) -> bool {
    let cfg_path = ctx.cfg.config_home.join("omarchy/shell.json");
    if !cfg_path.is_file() {
        return true;
    }
    let raw = match fs::read(&cfg_path) {
        Ok(b) => b,
        Err(_) => return false,
    };
    let mut value: Value = match serde_json::from_slice(&raw) {
        Ok(v) => v,
        Err(_) => return false,
    };
    if let Some(Value::Object(bar)) = value.get_mut("bar") {
        let remove_id = bar.get("id").and_then(|v| v.as_str()) == Some(PLUGIN_ID);
        if remove_id {
            bar.remove("id");
        }
        if let Some(Value::Object(layout)) = bar.get_mut("layout") {
            for (_, val) in layout.iter_mut() {
                if val.is_array() {
                    drop_ours_array(val, PLUGIN_ID);
                }
            }
        }
    }
    for key in ["plugins", "disabled"] {
        if let Some(v) = value.get_mut(key) {
            if v.is_array() {
                drop_ours_array(v, PLUGIN_ID);
            }
        }
    }
    if let Some(v) = value.get_mut("disabledPlugins") {
        if v.is_array() {
            drop_ours_array(v, PLUGIN_ID);
        }
    }
    let remove_disabled_plugins = value
        .get("disabledPlugins")
        .map(|v| v.is_array() && v.as_array().map(|a| a.is_empty()).unwrap_or(false))
        .unwrap_or(false);
    if remove_disabled_plugins {
        if let Some(obj) = value.as_object_mut() {
            obj.remove("disabledPlugins");
        }
    }
    let mut out = match serde_json::to_vec_pretty(&value) {
        Ok(v) => v,
        Err(_) => return false,
    };
    out.push(b'\n');
    if out == raw {
        return true;
    }
    let tmp = temp_sibling(&cfg_path);
    let mode = fs::metadata(&cfg_path)
        .map(|m| m.permissions().mode() & 0o7777)
        .unwrap_or(0o644);
    {
        let mut opts = fs::OpenOptions::new();
        opts.write(true).create_new(true);
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(mode);
        let mut file = match opts.open(&tmp) {
            Ok(f) => f,
            Err(_) => return false,
        };
        if file.write_all(&out).is_err() {
            let _ = fs::remove_file(&tmp);
            return false;
        }
    }
    let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(mode));
    if fs::rename(&tmp, &cfg_path).is_err() {
        let _ = fs::remove_file(&tmp);
        return false;
    }
    true
}

fn helper_daemon_pids(want: &Path) -> Vec<i32> {
    let want_bytes = want.as_os_str().as_bytes();
    let mut pids = Vec::new();
    let rd = match fs::read_dir("/proc") {
        Ok(r) => r,
        Err(_) => return pids,
    };
    for ent in rd.flatten() {
        let name = ent.file_name();
        let name = name.to_string_lossy();
        if name.is_empty() || !name.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let raw = match fs::read(format!("/proc/{}/cmdline", name)) {
            Ok(b) => b,
            Err(_) => continue,
        };
        let mut args: Vec<&[u8]> = raw.split(|b| *b == 0).collect();
        if args.last().map(|a| a.is_empty()).unwrap_or(false) {
            args.pop();
        }
        if args.len() == 2 && args[0] == want_bytes && args[1] == b"--daemon" {
            if let Ok(pid) = name.parse::<i32>() {
                pids.push(pid);
            }
        }
    }
    pids.sort_unstable();
    pids
}

fn kill_helper_daemon(target: &Path) -> bool {
    let want = target.join("helper/omarchy-iprotate");
    for _ in 0..40 {
        let pids = helper_daemon_pids(&want);
        if pids.is_empty() {
            return true;
        }
        for pid in pids {
            unsafe {
                libc::kill(pid, libc::SIGTERM);
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let pids = helper_daemon_pids(&want);
    for pid in &pids {
        unsafe {
            libc::kill(*pid, libc::SIGKILL);
        }
    }
    std::thread::sleep(Duration::from_millis(50));
    helper_daemon_pids(&want).is_empty()
}

fn read_confirmation() -> Option<bool> {
    let mut line = String::new();
    if std::io::stdin().read_line(&mut line).is_err() {
        return Some(false);
    }
    let answer = line.trim_end_matches(['\n', '\r']);
    Some(answer == "y" || answer == "Y")
}

fn run_uninstall(ctx: &mut Ctx, purge: bool) -> Res<i32> {
    if !command_exists("omarchy") {
        return Err(Error::Msg(
            "Omarchy is required (the omarchy command was not found).".to_string(),
        ));
    }
    let target = plugin_target(ctx);
    if !ctx.cfg.assume_yes {
        if isatty(0) {
            if purge {
                print!(
                    "Remove ipRotate, its system integration and all saved state/history? [y/N] "
                );
            } else {
                print!(
                    "Remove ipRotate, its system integration and launcher (keep saved state)? [y/N] "
                );
            }
            let _ = std::io::stdout().flush();
            if read_confirmation() != Some(true) {
                say(ctx, "Cancelled.");
                return Ok(0);
            }
        } else {
            return Err(Error::Msg(
                "refusing to uninstall without confirmation; pass --yes".to_string(),
            ));
        }
    }

    let mut failed = false;
    let helper = target.join("helper/omarchy-iprotate");
    if is_executable(&helper) {
        say(
            ctx,
            "Removing system files, nftables rules, services and app overrides",
        );
        let ok = run_with_tty(
            helper.to_string_lossy().as_ref(),
            &["--cleanup".to_string()],
        )?;
        if !ok {
            say(
                ctx,
                "warning: the system integration could not be removed completely (sudo needed)",
            );
            failed = true;
        }
    } else {
        say(
            ctx,
            &format!(
                "warning: {} not found; skipping system integration cleanup",
                helper.display()
            ),
        );
        failed = true;
    }
    if !cleanup_restored_files(ctx) {
        say(
            ctx,
            "warning: some user files or overrides could not be restored/removed",
        );
        failed = true;
    }

    let mut remove_failed = false;
    if plugin_listed() || path_present(&target) {
        if plugin_listed() && path_present(&target) {
            say(ctx, &format!("Removing {}", PLUGIN_ID));
            let args = vec![
                "plugin".to_string(),
                "remove".to_string(),
                PLUGIN_ID.to_string(),
                "--yes".to_string(),
            ];
            if !run_with_tty("omarchy", &args)? {
                say(
                    ctx,
                    &format!(
                        "warning: omarchy plugin remove failed; removing {} manually",
                        target.display()
                    ),
                );
                remove_failed = true;
            }
        } else {
            remove_failed = true;
        }
        if remove_failed {
            let _ = run_capture_secs(
                "omarchy-shell",
                &[
                    "shell".into(),
                    "setPluginEnabled".into(),
                    PLUGIN_ID.into(),
                    "false".into(),
                ],
                20,
                &[],
            );
            let is_dir = fs::symlink_metadata(&target)
                .map(|m| m.file_type().is_dir())
                .unwrap_or(false);
            let res = if is_dir {
                fs::remove_dir_all(&target)
            } else if path_present(&target) {
                fs::remove_file(&target)
            } else {
                Ok(())
            };
            if res.is_err() || path_present(&target) {
                return Err(Error::Msg(format!("could not remove {}", target.display())));
            }
            let _ = run_capture_secs(
                "omarchy-shell",
                &["shell".into(), "rescanPlugins".into()],
                20,
                &[],
            );
        }
    }
    if path_present(&target) {
        let _ = run_capture_secs(
            "omarchy-shell",
            &[
                "shell".into(),
                "setPluginEnabled".into(),
                PLUGIN_ID.into(),
                "false".into(),
            ],
            20,
            &[],
        );
        let is_dir = fs::symlink_metadata(&target)
            .map(|m| m.file_type().is_dir())
            .unwrap_or(false);
        let res = if is_dir {
            fs::remove_dir_all(&target)
        } else {
            fs::remove_file(&target)
        };
        if res.is_err() || path_present(&target) {
            return Err(Error::Msg(format!("could not remove {}", target.display())));
        }
        let _ = run_capture_secs(
            "omarchy-shell",
            &["shell".into(), "rescanPlugins".into()],
            20,
            &[],
        );
    }
    if !scrub_shell_config(ctx) {
        say(
            ctx,
            &format!("warning: could not scrub {} from shell.json", PLUGIN_ID),
        );
        failed = true;
    }
    let _ = run_capture_secs(
        "omarchy-shell",
        &["shell".into(), "rescanPlugins".into()],
        20,
        &[],
    );
    if plugin_listed() {
        say(
            ctx,
            &format!(
                "warning: {} is still listed by omarchy-shell; restart the shell to refresh",
                PLUGIN_ID
            ),
        );
    }
    if !kill_helper_daemon(&target) {
        say(ctx, "warning: a leftover helper daemon is still running");
        failed = true;
    }

    let entry_gone = remove_entry(ctx);
    refresh_desktop(ctx);
    if !entry_gone {
        say(ctx, "warning: launcher or icon could not be removed");
        failed = true;
    }

    if purge {
        if path_present(&ctx.cfg.state_dir) {
            let is_dir = fs::symlink_metadata(&ctx.cfg.state_dir)
                .map(|m| m.file_type().is_dir())
                .unwrap_or(false);
            let res = if is_dir {
                fs::remove_dir_all(&ctx.cfg.state_dir)
            } else {
                fs::remove_file(&ctx.cfg.state_dir)
            };
            if res.is_err() || path_present(&ctx.cfg.state_dir) {
                say(
                    ctx,
                    &format!("warning: could not remove {}", ctx.cfg.state_dir.display()),
                );
                failed = true;
            }
        }
        if !failed {
            say(
                ctx,
                "Removed completely, including saved state and history.",
            );
        } else {
            say(ctx, "Removed with warnings; review the messages above.");
        }
    } else if !failed {
        say(
            ctx,
            "Removed. Saved preferences/history in ~/.local/state/omarchy-iprotate were kept (use --purge to delete them).",
        );
    } else {
        say(
            ctx,
            "Removed with warnings; saved preferences/history in ~/.local/state/omarchy-iprotate were kept.",
        );
    }
    Ok(if failed { 1 } else { 0 })
}

pub fn run_mode(ctx: &mut Ctx) -> Res<i32> {
    match ctx.cfg.mode {
        Mode::Install => run_install(ctx),
        Mode::Uninstall => run_uninstall(ctx, false),
        Mode::Purge => run_uninstall(ctx, true),
        _ => Ok(0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removes_only_its_own_launcher_entry() {
        let base = env::temp_dir().join(format!("iprotate-entry-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let mut cfg = crate::config::Config::from_args(&["--daemon".to_string()]).unwrap();
        cfg.data_home = base.clone();
        let ctx = Ctx::new(cfg);
        let apps = base.join("applications");
        let icons = base.join("icons/hicolor/scalable/apps");
        for dir in [&apps, &icons] {
            fs::create_dir_all(dir).unwrap();
        }
        let ours = [
            apps.join("omarchy-iprotate.desktop"),
            icons.join("omarchy-iprotate.svg"),
        ];
        let other = apps.join("other.desktop");
        for file in ours.iter().chain([&other]) {
            fs::write(file, "x").unwrap();
        }
        assert!(remove_entry(&ctx));
        assert!(ours.iter().all(|f| !f.exists()) && other.exists());
        assert!(remove_entry(&ctx));
        fs::remove_dir_all(base).unwrap();
    }
}
