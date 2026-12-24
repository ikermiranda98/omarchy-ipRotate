use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const VERSION: &str = "1.2.1";
pub const PLUGIN_ID: &str = "omarchy-iprotate";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Rotate,
    Status,
    ListApps,
    On,
    Off,
    Setup,
    Cleanup,
    Install,
    Uninstall,
    Purge,
    ChromeOn,
    ChromeOff,
    AppOn,
    AppOff,
    AppToggle,
    PluginOn,
    PluginOff,
    PluginToggle,
    SiteAdd,
    SiteRemove,
    SitesPause,
    SitesResume,
    SiteList,
    SiteProxy,
    SitePolicyWrite,
    InstallSudoers,
    RemoveSudoers,
    Daemon,
    V6Watchdog,
    ChromeWatchSync,
    ChromeWatchCleanup,
    ChromeWatchWatch,
    ChromeLaunch,
    AppLaunch,
    BrowserLaunch,
    Help,
}

#[derive(Clone, Debug)]
pub struct Config {
    pub mode: Mode,
    pub assume_yes: bool,
    pub config_home: PathBuf,
    pub data_home: PathBuf,
    pub json_out: bool,
    pub fast: bool,
    pub quiet: bool,
    pub app_id: Option<String>,
    pub plugin_id: Option<String>,
    pub site: Option<String>,
    pub args: Vec<String>,
    pub script: Option<String>,
    pub launch_args: Vec<String>,
    pub browser_prefix: Option<String>,

    pub tries: u32,
    pub key_tries: u32,
    pub wait: u64,
    pub timeout: u64,
    pub cli_timeout: u64,
    pub retry_backoff: u64,
    pub deep_cooldown: i64,
    pub reuse_ttl: i64,
    pub rate_limit_cooldown: i64,
    pub v6_checks: u32,
    pub warp_mtu: u32,
    pub trace: String,
    pub trace_fallback: bool,
    pub trace_timeout: u64,
    pub force_v6: bool,
    pub auto_sudoers: bool,
    pub post_rotate_cmd: String,

    pub warp_if: String,
    pub reg_file: PathBuf,
    pub nft_table: String,
    pub lib_dir: PathBuf,
    pub nft_file: PathBuf,
    pub unit_dir: PathBuf,
    pub nft_unit: String,
    pub watchdog_unit: String,
    pub watchdog_bin: PathBuf,
    pub down_flag: PathBuf,
    pub state_dir: PathBuf,
    pub history: PathBuf,
    pub marker: PathBuf,
    pub prefix_file: PathBuf,
    pub last_file: PathBuf,
    pub result_file: PathBuf,
    pub rule_sum_file: PathBuf,
    pub rule_off_file: PathBuf,
    pub lockfile: PathBuf,
    pub sudoers_file: PathBuf,

    pub chrome_slice: String,
    pub chrome_slice_path: String,
    pub chrome_nft_table: String,
    pub chrome_nft_file: PathBuf,
    pub chrome_bypass_unit: String,
    pub chrome_watch_unit: String,
    pub chrome_watch_bin: PathBuf,
    pub chrome_wrapper: PathBuf,
    pub chrome_real: PathBuf,
    pub chrome_mark: String,
    pub chrome_state_file: PathBuf,
    pub chrome_desktop_dir: PathBuf,
    pub chrome_prewarm_dropin: PathBuf,

    pub apps_state_file: PathBuf,
    pub apps_desktop_dir: PathBuf,
    pub apps_backup_dir: PathBuf,
    pub apps_wrapper: PathBuf,
    pub apps_browser_wrapper: PathBuf,
    pub plugin_state_file: PathBuf,
    pub sites_state_file: PathBuf,
    pub sites_paused_file: PathBuf,
    pub site_policy_file: PathBuf,
    pub site_proxy_unit: String,
    pub site_proxy_port: u16,
    pub plugin_dirs: Vec<PathBuf>,
    pub plugin_unit_dir: PathBuf,
    pub data_dirs: Vec<PathBuf>,

    pub uid: u32,
    pub user: String,
}

pub fn env_nonempty(name: &str) -> Option<String> {
    match env::var(name) {
        Ok(v) if !v.is_empty() => Some(v),
        _ => None,
    }
}

fn home_dir() -> PathBuf {
    if let Some(h) = env_nonempty("HOME") {
        return PathBuf::from(h);
    }
    let uid = unsafe { libc::getuid() };
    PathBuf::from(format!("/home/{}", uid))
}

fn env_int(name: &str, default: i64, allow_zero: bool) -> Result<i64, String> {
    let raw = match env_nonempty(name) {
        Some(v) => v,
        None => return Ok(default),
    };
    if raw.is_empty() || !raw.chars().all(|c| c.is_ascii_digit()) {
        let cond = if allow_zero { "mayor o igual que 0" } else { "mayor que 0" };
        return Err(format!("{} debe ser un entero {} (vale '{}')", name, cond, raw));
    }
    let val: i64 = raw
        .parse()
        .map_err(|_| format!("{} debe ser un entero {} (vale '{}')", name, if allow_zero { "mayor o igual que 0" } else { "mayor que 0" }, raw))?;
    if (!allow_zero && val <= 0) || val < 0 {
        let cond = if allow_zero { "mayor o igual que 0" } else { "mayor que 0" };
        return Err(format!("{} debe ser un entero {} (vale '{}')", name, cond, raw));
    }
    Ok(val)
}

fn env_bool(name: &str, default: bool) -> Result<bool, String> {
    let raw = match env_nonempty(name) {
        Some(v) => v,
        None => return Ok(default),
    };
    match raw.as_str() {
        "0" => Ok(false),
        "1" => Ok(true),
        _ => Err(format!("{} debe ser 0 o 1 (vale '{}')", name, raw)),
    }
}

pub fn is_executable(path: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    match std::fs::metadata(path) {
        Ok(m) if m.is_file() => {}
        _ => return false,
    }
    match std::ffi::CString::new(path.as_os_str().as_bytes()) {
        Ok(c) => unsafe { libc::access(c.as_ptr(), libc::X_OK) == 0 },
        Err(_) => false,
    }
}

pub fn valid_ifname(value: &str) -> bool {
    value
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
}

pub fn usage() -> &'static str {
    r#"omarchy-iprotate — controla Cloudflare WARP y excluye apps/plugins en caliente.
Sin argumentos prepara, comprueba y rota la IP de salida.

Uso:
  omarchy-iprotate              prepara, comprueba y rota (pregunta por Chrome)
  omarchy-iprotate --status     resumen y diagnóstico (no cambia nada)
  omarchy-iprotate --status --json [--fast]
  omarchy-iprotate --list-apps --json
  omarchy-iprotate --on         enciende WARP y vuelve a poner el bloqueo IPv4 (sin rotar)
  omarchy-iprotate --off        apaga WARP y retira el bloqueo IPv4
  omarchy-iprotate --setup      instala lo que falte y prepara la integración del sistema
  omarchy-iprotate --cleanup    retira la integración del sistema y los lanzadores
  omarchy-iprotate --install    instala o actualiza ipRotate y su lanzador
  omarchy-iprotate --uninstall  retira ipRotate (conserva preferencias)
  omarchy-iprotate --purge      retira ipRotate y borra todo el estado guardado
  omarchy-iprotate --v4         no bloquea IPv4 (si el v6 no funciona)
  omarchy-iprotate --exclude-app <id.desktop>
  omarchy-iprotate --include-app <id.desktop>
  omarchy-iprotate --toggle-app <id.desktop>
  omarchy-iprotate --exclude-plugin <id>
  omarchy-iprotate --include-plugin <id>
  omarchy-iprotate --toggle-plugin <id>
  omarchy-iprotate --add-site <url o dominio>     ese sitio usa WARP dentro de Chrome
  omarchy-iprotate --remove-site <url o dominio>  ese sitio vuelve a la conexión normal
  omarchy-iprotate --list-sites
  omarchy-iprotate --pause-sites | --resume-sites  deja de aplicar esa lista, o la recupera, sin borrarla
  omarchy-iprotate --exclude-chrome | --chrome-out
  omarchy-iprotate --include-chrome | --chrome-in
  omarchy-iprotate --quiet
  omarchy-iprotate --install-sudoers
  omarchy-iprotate --remove-sudoers
  omarchy-iprotate --daemon     backend JSON para el widget
  omarchy-iprotate --v6-watchdog
  omarchy-iprotate --chrome-watch sync|cleanup|watch
  omarchy-iprotate --chrome-launch -- <args...>
  omarchy-iprotate --app-launch -- <args...>
  omarchy-iprotate --browser-launch <prefix> -- <args...>
  omarchy-iprotate --help

Ajustes por variable de entorno (raramente necesarios):
  DEEP_COOLDOWN=900   segundos mínimos entre re-registros
  TRIES=8             reconexiones por nivel
  TIMEOUT=25          segundos máximos esperando "Connected"
  WARP_MTU=1280       MTU del túnel
  AUTO_SUDOERS=0      no instalar sola la regla sudo sin contraseña
  POST_ROTATE_CMD=    comando a ejecutar tras rotar
"#
}

impl Config {
    pub fn from_args(args: &[String]) -> Result<Config, String> {
        let uid = unsafe { libc::getuid() };
        let home = home_dir();
        let config_home = env_nonempty("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".config"));
        let data_home = env_nonempty("XDG_DATA_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".local").join("share"));
        let state_home = env_nonempty("XDG_STATE_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".local").join("state"));
        let runtime_dir = env_nonempty("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/tmp"));

        let state_dir = state_home.join("omarchy-iprotate");
        let lib_dir = env_nonempty("WARP_LIB_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/usr/local/lib/omarchy-iprotate"));
        let unit_dir = env_nonempty("WARP_UNIT_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/etc/systemd/system"));
        let distro_data_dirs = env_nonempty("XDG_DATA_DIRS")
            .unwrap_or_else(|| "/usr/local/share:/usr/share".to_string());

        let mut mode = Mode::Rotate;
        let mut assume_yes = false;
        let mut json_out = false;
        let mut fast = false;
        let mut quiet = false;
        let mut app_id: Option<String> = None;
        let mut plugin_id: Option<String> = None;
        let mut site: Option<String> = None;
        let mut script: Option<String> = None;
        let mut launch_args: Vec<String> = Vec::new();
        let mut browser_prefix: Option<String> = None;
        let mut force_v6_override: Option<bool> = None;

        let mut i = 0usize;
        while i < args.len() {
            let a = &args[i];
            if let Some(value) = a.strip_prefix("--script=") {
                script = Some(value.to_string());
                i += 1;
                continue;
            }
            if let Some(op) = a.strip_prefix("--chrome-watch=") {
                mode = match op {
                    "sync" => Mode::ChromeWatchSync,
                    "cleanup" => Mode::ChromeWatchCleanup,
                    "watch" => Mode::ChromeWatchWatch,
                    other => {
                        return Err(format!(
                            "uso: --chrome-watch [sync|cleanup|watch] (no '{}')",
                            other
                        ))
                    }
                };
                i += 1;
                continue;
            }
            match a.as_str() {
                "--script" => {
                    if i + 1 >= args.len() {
                        return Err("falta la ruta para --script".to_string());
                    }
                    i += 1;
                    script = Some(args[i].clone());
                }
                "--status" => mode = Mode::Status,
                "--status-json" => {
                    mode = Mode::Status;
                    json_out = true;
                }
                "--list-apps" | "--list-apps-json" => {
                    mode = Mode::ListApps;
                    if a == "--list-apps-json" {
                        json_out = true;
                    }
                }
                "--json" => json_out = true,
                "--fast" => fast = true,
                "--on" => mode = Mode::On,
                "--off" => mode = Mode::Off,
                "--setup" => mode = Mode::Setup,
                "--cleanup" => mode = Mode::Cleanup,
                "--install" => mode = Mode::Install,
                "--uninstall" | "--remove" => {
                    if mode != Mode::Purge {
                        mode = Mode::Uninstall;
                    }
                }
                "--purge" => mode = Mode::Purge,
                "--yes" | "-y" => assume_yes = true,
                "--exclude-chrome" | "--chrome-out" => mode = Mode::ChromeOn,
                "--include-chrome" | "--chrome-in" => mode = Mode::ChromeOff,
                "--exclude-app" => {
                    mode = Mode::AppOn;
                    if i + 1 >= args.len() {
                        return Err("falta el id .desktop para --exclude-app".to_string());
                    }
                    i += 1;
                    app_id = Some(args[i].clone());
                }
                "--include-app" => {
                    mode = Mode::AppOff;
                    if i + 1 >= args.len() {
                        return Err("falta el id .desktop para --include-app".to_string());
                    }
                    i += 1;
                    app_id = Some(args[i].clone());
                }
                "--toggle-app" => {
                    mode = Mode::AppToggle;
                    if i + 1 >= args.len() {
                        return Err("falta el id .desktop para --toggle-app".to_string());
                    }
                    i += 1;
                    app_id = Some(args[i].clone());
                }
                "--exclude-plugin" => {
                    mode = Mode::PluginOn;
                    if i + 1 >= args.len() {
                        return Err("falta el id del plugin para --exclude-plugin".to_string());
                    }
                    i += 1;
                    plugin_id = Some(args[i].clone());
                }
                "--include-plugin" => {
                    mode = Mode::PluginOff;
                    if i + 1 >= args.len() {
                        return Err("falta el id del plugin para --include-plugin".to_string());
                    }
                    i += 1;
                    plugin_id = Some(args[i].clone());
                }
                "--toggle-plugin" => {
                    mode = Mode::PluginToggle;
                    if i + 1 >= args.len() {
                        return Err("falta el id del plugin para --toggle-plugin".to_string());
                    }
                    i += 1;
                    plugin_id = Some(args[i].clone());
                }
                "--add-site" | "--remove-site" => {
                    mode = if a == "--add-site" {
                        Mode::SiteAdd
                    } else {
                        Mode::SiteRemove
                    };
                    if i + 1 >= args.len() {
                        return Err(format!("falta el sitio para {}", a));
                    }
                    i += 1;
                    site = Some(args[i].clone());
                }
                "--list-sites" => mode = Mode::SiteList,
                "--pause-sites" => mode = Mode::SitesPause,
                "--resume-sites" => mode = Mode::SitesResume,
                "--site-proxy" => mode = Mode::SiteProxy,
                "--write-site-policy" => mode = Mode::SitePolicyWrite,
                "--v4" => force_v6_override = Some(false),
                "--install-sudoers" => mode = Mode::InstallSudoers,
                "--remove-sudoers" => mode = Mode::RemoveSudoers,
                "--quiet" | "-q" => quiet = true,
                "-h" | "--help" => {
                    mode = Mode::Help;
                    break;
                }
                "--daemon" => mode = Mode::Daemon,
                "--v6-watchdog" => mode = Mode::V6Watchdog,
                "--chrome-watch" => {
                    if i + 1 >= args.len() {
                        return Err("falta subcomando para --chrome-watch (sync|cleanup|watch)".to_string());
                    }
                    i += 1;
                    mode = match args[i].as_str() {
                        "sync" => Mode::ChromeWatchSync,
                        "cleanup" => Mode::ChromeWatchCleanup,
                        "watch" => Mode::ChromeWatchWatch,
                        other => return Err(format!("uso: --chrome-watch [sync|cleanup|watch] (no '{}')", other)),
                    };
                }
                "--chrome-launch" => {
                    mode = Mode::ChromeLaunch;
                    launch_args = args[i + 1..].to_vec();
                    break;
                }
                "--app-launch" => {
                    mode = Mode::AppLaunch;
                    launch_args = args[i + 1..].to_vec();
                    break;
                }
                "--browser-launch" => {
                    if i + 1 >= args.len() {
                        return Err("falta el prefijo para --browser-launch".to_string());
                    }
                    mode = Mode::BrowserLaunch;
                    browser_prefix = Some(args[i + 1].clone());
                    launch_args = args[i + 2..].to_vec();
                    break;
                }
                _ => return Err(format!("opción desconocida: {} (usa --help)", a)),
            }
            i += 1;
        }

        // Help and the internal/daemon modes do not read the tunable env vars.
        // The standalone wrapper daemons and watchdogs likewise never validated them.
        let skip_env = matches!(
            mode,
            Mode::Help
                | Mode::Install
                | Mode::Uninstall
                | Mode::Purge
                | Mode::Daemon
                | Mode::V6Watchdog
                | Mode::SiteList
                | Mode::SiteProxy
                | Mode::SitePolicyWrite
                | Mode::ChromeWatchSync
                | Mode::ChromeWatchCleanup
                | Mode::ChromeWatchWatch
                | Mode::ChromeLaunch
                | Mode::AppLaunch
                | Mode::BrowserLaunch
        );
        let (
            tries,
            key_tries,
            wait,
            timeout,
            cli_timeout,
            retry_backoff,
            deep_cooldown,
            reuse_ttl,
            rate_limit_cooldown,
            v6_checks,
            warp_mtu,
            trace_timeout,
            trace,
            trace_fallback,
            force_v6,
            quiet,
            auto_sudoers,
            post_rotate_cmd,
            warp_if,
        ) = if skip_env {
            (
                8u32,
                3u32,
                2u64,
                25u64,
                20u64,
                2u64,
                900i64,
                86400i64,
                3600i64,
                3u32,
                1280u32,
                6u64,
                "https://www.cloudflare.com/cdn-cgi/trace".to_string(),
                true,
                force_v6_override.unwrap_or(true),
                quiet,
                true,
                String::new(),
                String::new(),
            )
        } else {
            let tries = env_int("TRIES", 8, false)? as u32;
            let key_tries = env_int("KEY_TRIES", 3, false)? as u32;
            let wait = env_int("WAIT", 2, true)? as u64;
            let timeout = env_int("TIMEOUT", 25, false)? as u64;
            let cli_timeout = env_int("CLI_TIMEOUT", 20, false)? as u64;
            let retry_backoff = env_int("RETRY_BACKOFF", 2, true)? as u64;
            let deep_cooldown = env_int("DEEP_COOLDOWN", 900, true)?;
            let reuse_ttl = env_int("REUSE_TTL", 86400, true)?;
            let rate_limit_cooldown = env_int("RATE_LIMIT_COOLDOWN", 3600, true)?;
            let v6_checks = env_int("V6_CHECKS", 3, false)? as u32;
            let warp_mtu = env_int("WARP_MTU", 1280, false)? as u32;
            if !(1280..=1500).contains(&warp_mtu) {
                return Err(format!(
                    "WARP_MTU debe estar entre 1280 y 1500 (vale '{}')",
                    warp_mtu
                ));
            }
            let trace_timeout = env_int("TRACE_TIMEOUT", 6, false)? as u64;
            let trace = env_nonempty("TRACE")
                .unwrap_or_else(|| "https://www.cloudflare.com/cdn-cgi/trace".to_string());
            let trace_fallback = env_bool("TRACE_FALLBACK", true)?;
            let force_v6 = match force_v6_override {
                Some(v) => v,
                None => env_bool("FORCE_V6", true)?,
            };
            let quiet = if quiet {
                true
            } else {
                env_bool("QUIET", false)?
            };
            let auto_sudoers = env_bool("AUTO_SUDOERS", true)?;
            let post_rotate_cmd = env_nonempty("POST_ROTATE_CMD").unwrap_or_default();
            let warp_if = env_nonempty("WARP_IF").unwrap_or_default();
            if !valid_ifname(&warp_if) {
                return Err(format!(
                    "WARP_IF debe ser un nombre de interfaz válido (vale '{}')",
                    warp_if
                ));
            }
            (
                tries,
                key_tries,
                wait,
                timeout,
                cli_timeout,
                retry_backoff,
                deep_cooldown,
                reuse_ttl,
                rate_limit_cooldown,
                v6_checks,
                warp_mtu,
                trace_timeout,
                trace,
                trace_fallback,
                force_v6,
                quiet,
                auto_sudoers,
                post_rotate_cmd,
                warp_if,
            )
        };

        let chrome_real = {
            let env_override = env_nonempty("WARP_CHROME_REAL");
            let mut path = env_override
                .clone()
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("/usr/bin/google-chrome-stable"));
            if env_override.is_none() && !is_executable(&path) {
                if let Some(found) = which("google-chrome-stable") {
                    path = found;
                }
            }
            path
        };

        let user = Command::new("id")
            .arg("-un")
            .output()
            .ok()
            .and_then(|o| String::from_utf8(o.stdout).ok())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .or_else(|| env_nonempty("USER"))
            .unwrap_or_else(|| uid.to_string());

        let plugin_dirs = vec![config_home.join("omarchy").join("plugins")];

        let cfg = Config {
            mode,
            assume_yes,
            config_home: config_home.clone(),
            data_home: data_home.clone(),
            json_out,
            fast,
            quiet,
            app_id,
            plugin_id,
            site,
            args: args.to_vec(),
            script,
            launch_args,
            browser_prefix,
            tries,
            key_tries,
            wait,
            timeout,
            cli_timeout,
            retry_backoff,
            deep_cooldown,
            reuse_ttl,
            rate_limit_cooldown,
            v6_checks,
            warp_mtu,
            trace,
            trace_fallback,
            trace_timeout,
            force_v6,
            auto_sudoers,
            post_rotate_cmd,
            warp_if,
            reg_file: env_nonempty("WARP_REG_FILE")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("/var/lib/cloudflare-warp/reg.json")),
            nft_table: "warpv4block".to_string(),
            lib_dir: lib_dir.clone(),
            nft_file: env_nonempty("WARP_NFT_FILE")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("/etc/nftables.d/warpv6.nft")),
            unit_dir,
            nft_unit: "warpv6.service".to_string(),
            watchdog_unit: "warpv6-watchdog.service".to_string(),
            watchdog_bin: env_nonempty("WARP_WATCHDOG_BIN")
                .map(PathBuf::from)
                .unwrap_or_else(|| lib_dir.join("iprotate")),
            down_flag: env_nonempty("WARP_DOWN_FLAG")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("/run/warpv6-down")),
            state_dir: state_dir.clone(),
            history: state_dir.join("history.log"),
            marker: state_dir.join("in-progress"),
            prefix_file: state_dir.join("used-prefixes"),
            last_file: state_dir.join("last-rotate"),
            result_file: state_dir.join("last-result"),
            rule_sum_file: state_dir.join("sudoers.sum"),
            rule_off_file: state_dir.join("sudoers-off"),
            lockfile: runtime_dir.join("omarchy-iprotate.lock"),
            sudoers_file: env_nonempty("WARP_SUDOERS_FILE")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("/etc/sudoers.d/omarchy-iprotate")),
            chrome_slice: "chromebypass.slice".to_string(),
            chrome_slice_path: env_nonempty("WARP_CHROME_SLICE_PATH").unwrap_or_else(|| {
                format!(
                    "user.slice/user-{}.slice/user@{}.service/chromebypass.slice",
                    uid, uid
                )
            }),
            chrome_nft_table: "chrome_bypass".to_string(),
            chrome_nft_file: env_nonempty("WARP_CHROME_NFT_FILE")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("/etc/nftables.d/chromebypass.nft")),
            chrome_bypass_unit: "chromebypass.service".to_string(),
            chrome_watch_unit: "chromebypass-watch.service".to_string(),
            chrome_watch_bin: env_nonempty("WARP_CHROME_WATCH_BIN")
                .map(PathBuf::from)
                .unwrap_or_else(|| lib_dir.join("iprotate")),
            chrome_wrapper: env_nonempty("WARP_CHROME_WRAPPER")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("/usr/local/bin/chrome-warp-bypass")),
            chrome_real,
            chrome_mark: "0x100cf".to_string(),
            chrome_state_file: state_dir.join("chrome-bypass"),
            chrome_desktop_dir: data_home.join("applications"),
            chrome_prewarm_dropin: config_home
                .join("systemd/user/omarchy-browser-prewarm.service.d/10-chrome-warp-bypass.conf"),
            apps_state_file: state_dir.join("excluded-apps"),
            apps_desktop_dir: data_home.join("applications"),
            apps_backup_dir: state_dir.join("desktop-backup"),
            apps_wrapper: env_nonempty("WARP_APP_WRAPPER")
                .map(PathBuf::from)
                .unwrap_or_else(|| data_home.join("omarchy-iprotate/warp-bypass-launch")),
            apps_browser_wrapper: env_nonempty("WARP_BROWSER_WRAPPER")
                .map(PathBuf::from)
                .unwrap_or_else(|| data_home.join("omarchy-iprotate/warp-bypass-browser")),
            plugin_state_file: state_dir.join("excluded-plugins"),
            sites_state_file: state_dir.join("chrome-sites"),
            sites_paused_file: state_dir.join("chrome-sites-paused"),
            site_policy_file: env_nonempty("WARP_SITE_POLICY_FILE")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(crate::sites::SITE_POLICY_FILE)),
            site_proxy_unit: "omarchy-iprotate-sites.service".to_string(),
            site_proxy_port: env_nonempty("WARP_SITE_PROXY_PORT")
                .and_then(|p| p.parse().ok())
                .unwrap_or(crate::sites::SITE_PROXY_PORT),
            plugin_dirs,
            plugin_unit_dir: config_home.join("systemd/user"),
            data_dirs: distro_data_dirs
                .split(':')
                .filter(|s| !s.is_empty())
                .map(PathBuf::from)
                .collect(),
            uid,
            user,
        };
        Ok(cfg)
    }

    pub fn force_v6_ref(&self) -> bool {
        self.force_v6
    }

    pub fn egress_family(&self) -> u32 {
        if self.force_v6 { 6 } else { 4 }
    }

    pub fn say(&self, message: &str) {
        if !self.quiet {
            println!("{}", message);
        }
    }
}

pub fn which(name: &str) -> Option<PathBuf> {
    let p = Path::new(name);
    if name.contains('/') {
        return if is_executable(p) { Some(p.to_path_buf()) } else { None };
    }
    let path_var = env::var_os("PATH")?;
    for dir in env::split_paths(&path_var) {
        let cand = dir.join(name);
        if is_executable(&cand) {
            return Some(cand);
        }
    }
    None
}

pub fn command_exists(name: &str) -> bool {
    which(name).is_some()
}

#[derive(Debug)]
pub struct Ctx {
    pub cfg: Config,
    pub egress_family: u32,
    pub left_disconnected: bool,
    pub marker_dirty: bool,
    pub user_file_changed: bool,
    pub put_changed: bool,
    pub chrome_policy_changed: bool,
    pub bypass_master_applied: bool,
    pub bypass_master_stopped: bool,
    pub need_rule: bool,
    pub chrome_want: String,
    pub chrome_toggle_only: bool,
    pub chrome_migrated: bool,
    pub app_migrated: bool,
    pub app_restored: bool,
    pub app_reopen: bool,
    pub migrate_precomputed: bool,
    pub old_eg: String,
    pub last_eg: String,
    pub reused: bool,
    pub level: u32,
    pub lock_file: Option<std::fs::File>,
    pub app_match_needles: Vec<String>,
    pub app_flatpak_id: String,
}

impl Ctx {
    pub fn new(cfg: Config) -> Ctx {
        let fam = cfg.egress_family();
        let mut ctx = Ctx {
            cfg,
            egress_family: fam,
            left_disconnected: false,
            marker_dirty: false,
            user_file_changed: false,
            put_changed: false,
            chrome_policy_changed: false,
            bypass_master_applied: false,
            bypass_master_stopped: false,
            need_rule: false,
            chrome_want: "off".to_string(),
            chrome_toggle_only: false,
            chrome_migrated: false,
            app_migrated: false,
            app_restored: false,
            app_reopen: false,
            migrate_precomputed: false,
            old_eg: String::new(),
            last_eg: String::new(),
            reused: false,
            level: 0,
            lock_file: None,
            app_match_needles: Vec::new(),
            app_flatpak_id: String::new(),
        };
        let saved = crate::history::chrome_state_saved(&ctx);
        ctx.chrome_want = saved;
        ctx
    }
}
