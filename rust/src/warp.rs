use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::config::{command_exists, Ctx};
use crate::history::{
    log_event, parse_u64_file, prefix_of, prefix_prune, prefix_record, prefix_seen, write_marker,
};
use crate::sudoers::sudo_run;
use crate::sysfiles::systemctl_quiet;
use crate::util::{
    app_err, check_interrupt, clean_text, run_capture, run_capture_secs, sleep_ms,
    tr_newlines_space, valid_ip6, Error, Res, RunResult,
};

const REG_BAK: &str = "reg.json.bak";
const LAST_DEEP: &str = "last-deep";
const RATE_LIMITED_UNTIL: &str = "rate-limited-until";

fn contains_ci(hay: &str, needle: &str) -> bool {
    hay.to_lowercase().contains(&needle.to_lowercase())
}

pub fn warp_cli(ctx: &Ctx, args: &[&str]) -> Res<RunResult> {
    let mut v = vec!["--accept-tos".to_string()];
    v.extend(args.iter().map(|s| s.to_string()));
    run_capture(
        "warp-cli",
        &v,
        Duration::from_secs(ctx.cfg.cli_timeout),
        &[],
    )
}

/// Detect the WARP tunnel interface name via `ip -o link show`.
pub fn detect_iface(ctx: &mut Ctx) -> Res<()> {
    if !ctx.cfg.warp_if.is_empty() {
        return Ok(());
    }
    let r = run_capture_secs(
        "ip",
        &["-o".into(), "link".into(), "show".into()],
        5,
        &[],
    )?;
    let mut found = String::new();
    if r.success {
        for line in r.stdout.lines() {
            // ip -o link show prints "N: NAME: <flags>..."; awk -F': ' '{print $2}'
            let mut parts = line.splitn(3, ": ");
            let _idx = parts.next();
            if let Some(name) = parts.next() {
                if name.to_lowercase().contains("cloudflarewarp") {
                    found = name.trim().to_string();
                    break;
                }
            }
        }
    }
    ctx.cfg.warp_if = if found.is_empty() {
        "CloudflareWARP".to_string()
    } else {
        found
    };
    Ok(())
}

fn run_tool(program: &str, args: &[&str], cwd: Option<&Path>) -> Res<bool> {
    let argv: Vec<String> = args.iter().map(|s| s.to_string()).collect();
    let mut cmd = Command::new(program);
    cmd.args(&argv)
        .stdin(std::process::Stdio::inherit())
        .stdout(std::process::Stdio::inherit())
        .stderr(std::process::Stdio::inherit());
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    let status = cmd.status();
    check_interrupt()?;
    Ok(matches!(status, Ok(s) if s.success()))
}

fn ensure_pacman_package(ctx: &mut Ctx, package: &str, commands: &[&str]) -> Res<()> {
    if commands.iter().all(|c| command_exists(c)) {
        return Ok(());
    }
    ctx.cfg.say(&format!("instalando {}...", package));
    let ok = run_tool(
        "sudo",
        &["pacman", "-S", "--needed", "--noconfirm", "--", package],
        None,
    )?;
    if !ok {
        return app_err(&format!("no pude instalar {}", package));
    }
    for c in commands {
        if !command_exists(c) {
            return app_err(&format!("no encuentro {} tras instalar {}", c, package));
        }
    }
    Ok(())
}

pub fn ensure_packages(ctx: &mut Ctx) -> Res<()> {
    ensure_pacman_package(ctx, "curl", &["curl"])?;
    ensure_pacman_package(ctx, "nftables", &["nft"])?;
    ensure_pacman_package(ctx, "iproute2", &["ip", "ss"])?;
    if command_exists("warp-cli") {
        return Ok(());
    }
    ctx.cfg.say("instalando Cloudflare WARP...");
    if !command_exists("git") || !command_exists("makepkg") {
        let ok = run_tool(
            "sudo",
            &[
                "pacman",
                "-S",
                "--needed",
                "--noconfirm",
                "--",
                "base-devel",
                "git",
            ],
            None,
        )?;
        if !ok {
            return app_err("no pude instalar base-devel/git");
        }
    }
    if command_exists("yay") {
        let ok = run_tool(
            "yay",
            &[
                "-S",
                "--needed",
                "--noconfirm",
                "--answerclean",
                "None",
                "--answerdiff",
                "None",
                "cloudflare-warp-bin",
            ],
            None,
        )?;
        if !ok {
            return app_err("yay no pudo instalar WARP");
        }
    } else if command_exists("paru") {
        let ok = run_tool(
            "paru",
            &["-S", "--needed", "--noconfirm", "cloudflare-warp-bin"],
            None,
        )?;
        if !ok {
            return app_err("paru no pudo instalar WARP");
        }
    } else {
        let tmp = std::env::temp_dir().join(format!(
            "omarchy-iprotate-yay.{}",
            std::process::id()
        ));
        let _ = fs::create_dir_all(&tmp);
        let repo = tmp.join("yay-bin");
        let ok = run_tool(
            "git",
            &[
                "clone",
                "--depth=1",
                "https://aur.archlinux.org/yay-bin.git",
                &repo.to_string_lossy(),
            ],
            None,
        )?;
        if !ok {
            let _ = fs::remove_dir_all(&tmp);
            return app_err("no pude clonar yay-bin");
        }
        let ok = run_tool("makepkg", &["-si", "--noconfirm"], Some(&repo))?;
        if !ok {
            let _ = fs::remove_dir_all(&tmp);
            return app_err("no pude instalar yay-bin");
        }
        let _ = fs::remove_dir_all(&tmp);
        let ok = run_tool(
            "yay",
            &[
                "-S",
                "--needed",
                "--noconfirm",
                "--answerclean",
                "None",
                "--answerdiff",
                "None",
                "cloudflare-warp-bin",
            ],
            None,
        )?;
        if !ok {
            return app_err("yay no pudo instalar WARP");
        }
    }
    if !command_exists("warp-cli") {
        return app_err("no encuentro warp-cli tras instalar");
    }
    Ok(())
}

fn service_active() -> Res<bool> {
    systemctl_quiet(&[
        "systemctl".into(),
        "is-active".into(),
        "--quiet".into(),
        "warp-svc".into(),
    ])
}

pub fn wait_service(_ctx: &Ctx) -> Res<bool> {
    let start = Instant::now();
    let limit = Duration::from_secs(15);
    loop {
        if service_active()? {
            return Ok(true);
        }
        if start.elapsed() >= limit {
            return Ok(false);
        }
        let rem = limit.saturating_sub(start.elapsed());
        sleep_ms(rem.min(Duration::from_millis(150)).as_millis() as u64)?;
    }
}

pub fn ensure_service(ctx: &mut Ctx) -> Res<()> {
    if !service_active()? {
        ctx.cfg.say("arrancando warp-svc...");
        let ok = sudo_run(
            ctx,
            &["systemctl".into(), "start".into(), "warp-svc".into()],
            false,
        )?;
        if !ok {
            return app_err("no pude arrancar warp-svc (hace falta sudo)");
        }
    }
    if !wait_service(ctx)? {
        return app_err("warp-svc no arranca: sudo systemctl status warp-svc");
    }
    Ok(())
}

pub fn ensure_registration(ctx: &mut Ctx) -> Res<()> {
    let start = Instant::now();
    let limit = Duration::from_secs(15);
    let mut out;
    loop {
        let r = warp_cli(ctx, &["registration", "show"])?;
        out = r.combined();
        let unreachable = contains_ci(&out, "unable to connect") || contains_ci(&out, "daemon");
        if !unreachable {
            break;
        }
        if start.elapsed() >= limit {
            break;
        }
        let rem = limit.saturating_sub(start.elapsed());
        sleep_ms(rem.min(Duration::from_millis(100)).as_millis() as u64)?;
    }
    if contains_ci(&out, "unable to connect") || contains_ci(&out, "daemon") {
        return app_err("no puedo hablar con warp-svc");
    }
    let unregistered = contains_ci(&out, "missing")
        || contains_ci(&out, "not registered")
        || contains_ci(&out, "no registration")
        || contains_ci(&out, "terms of service")
        || contains_ci(&out, "accept-tos");
    if unregistered {
        ctx.cfg.say("registrando el dispositivo...");
        let r = warp_cli(ctx, &["registration", "new"])?;
        if !r.success {
            return app_err("no pude registrar el dispositivo en WARP");
        }
    }
    Ok(())
}

pub fn fetch_trace(ctx: &Ctx, fam: Option<&str>) -> Res<String> {
    let mut urls: Vec<String> = vec![ctx.cfg.trace.clone()];
    if ctx.cfg.trace_fallback {
        match fam {
            Some("4") => urls.push("https://1.1.1.1/cdn-cgi/trace".to_string()),
            Some("6") => urls.push("https://[2606:4700:4700::1111]/cdn-cgi/trace".to_string()),
            _ => {}
        }
    }
    let timeout = Duration::from_secs(ctx.cfg.trace_timeout.max(1) + 2);
    for url in urls {
        let mut args: Vec<String> = Vec::new();
        if let Some(f) = fam {
            if !f.is_empty() {
                args.push(format!("-{}", f));
            }
        }
        args.extend([
            "-fsS".to_string(),
            "--connect-timeout".to_string(),
            "4".to_string(),
            "--max-time".to_string(),
            ctx.cfg.trace_timeout.to_string(),
            format!("{}?ts={}", url, crate::util::now_nanos_for_url()),
        ]);
        let r = run_capture("curl", &args, timeout, &[])?;
        if r.stdout.lines().any(|l| l.starts_with("ip=")) {
            return Ok(r.stdout);
        }
    }
    Ok(String::new())
}

pub fn trace_field(out: &str, key: &str) -> String {
    let prefix = format!("{}=", key);
    for line in out.lines() {
        if let Some(rest) = line.strip_prefix(&prefix) {
            return rest.replace('\r', "");
        }
    }
    String::new()
}

pub fn egress_ip(ctx: &Ctx) -> Res<String> {
    let fam = ctx.egress_family.to_string();
    let out = fetch_trace(ctx, Some(&fam))?;
    Ok(trace_field(&out, "ip"))
}

/// Fetch the trace and return the egress IP when it is valid IPv6.
/// Keeping the IP lets the rotation reuse this probe as the "old" egress
/// instead of making a second identical HTTPS trace request.
pub fn v6_egress(ctx: &Ctx) -> Res<Option<String>> {
    let checks = ctx.cfg.v6_checks.max(1);
    for i in 1..=checks {
        let out = fetch_trace(ctx, Some("6"))?;
        let ip = trace_field(&out, "ip");
        if valid_ip6(&ip) {
            return Ok(Some(ip));
        }
        if i < checks {
            sleep_ms(2000)?;
        }
    }
    Ok(None)
}

pub fn v6_ok(ctx: &Ctx) -> Res<bool> {
    Ok(v6_egress(ctx)?.is_some())
}

fn scan_json_string(raw: &str, key: &str) -> Option<String> {
    let pattern = format!("\"{}\"", key);
    let mut idx = 0usize;
    while let Some(pos) = raw[idx..].find(&pattern) {
        let after_key = &raw[idx + pos + pattern.len()..];
        let after_key = after_key.trim_start();
        if let Some(after_colon) = after_key.strip_prefix(':') {
            let after_colon = after_colon.trim_start();
            if let Some(after_quote) = after_colon.strip_prefix('"') {
                if let Some(end) = after_quote.find('"') {
                    return Some(after_quote[..end].to_string());
                }
            }
        }
        idx += pos + pattern.len();
    }
    None
}

fn status_from_output(raw: &str) -> Option<String> {
    if let Ok(v) = serde_json::from_str::<Value>(raw) {
        if let Some(s) = v.get("status").and_then(|x| x.as_str()) {
            return Some(s.to_string());
        }
    }
    scan_json_string(raw, "status")
}

pub fn warp_state(ctx: &Ctx) -> Res<String> {
    let mut s = String::new();
    if let Ok(r) = warp_cli(ctx, &["-j", "status"]) {
        if !r.stdout.is_empty() {
            if let Some(st) = status_from_output(&r.stdout) {
                s = st;
            }
        }
    }
    if s.is_empty() {
        if let Ok(r) = warp_cli(ctx, &["status"]) {
            s = r.stdout.trim().to_string();
        }
    }
    let low = s.to_lowercase();
    let state = if low.contains("disconnect") {
        "disconnected"
    } else if low.contains("connected") {
        "connected"
    } else {
        "unknown"
    };
    Ok(state.to_string())
}

/// Poll warp-cli status quickly instead of sleeping a full second per check.
pub fn wait_state(ctx: &Ctx, want: &str, limit_secs: u64) -> Res<bool> {
    if limit_secs == 0 {
        return Ok(false);
    }
    let start = Instant::now();
    let limit = Duration::from_secs(limit_secs);
    loop {
        if warp_state(ctx)? == want {
            return Ok(true);
        }
        let elapsed = start.elapsed();
        if elapsed >= limit {
            return Ok(false);
        }
        let rem = limit.saturating_sub(elapsed);
        sleep_ms(rem.min(Duration::from_millis(25)).as_millis() as u64)?;
    }
}

pub fn set_mtu(ctx: &mut Ctx) -> Res<()> {
    detect_iface(ctx)?;
    let path = format!("/sys/class/net/{}/mtu", ctx.cfg.warp_if);
    let target = ctx.cfg.warp_mtu.to_string();
    let start = Instant::now();
    let max_wait = Duration::from_secs(5);
    let mut mtu;
    loop {
        mtu = fs::read_to_string(&path)
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        if !mtu.is_empty() {
            break;
        }
        let elapsed = start.elapsed();
        if elapsed >= max_wait {
            return Ok(());
        }
        let rem = max_wait.saturating_sub(elapsed);
        sleep_ms(rem.min(Duration::from_millis(25)).as_millis() as u64)?;
    }
    if mtu == target {
        return Ok(());
    }
    // La interfaz de WARP vuelve a aparecer con MTU 1300 tras reconectar y no
    // aplica el objetivo por sí sola. Se ajusta en cuanto existe, sin esperar
    // una ventana fija de estabilidad que solo añadía ~0,6 s por intento.
    let _ = sudo_run(
        ctx,
        &[
            "ip".into(),
            "link".into(),
            "set".into(),
            "dev".into(),
            ctx.cfg.warp_if.clone(),
            "mtu".into(),
            target,
        ],
        true,
    )?;
    Ok(())
}

pub fn reconnect(ctx: &mut Ctx) -> Res<bool> {
    ctx.left_disconnected = true;
    let _ = warp_cli(ctx, &["disconnect"]);
    let _ = wait_state(ctx, "disconnected", 10)?;
    let r = warp_cli(ctx, &["connect"])?;
    if !r.success {
        let out = r.combined();
        ctx.cfg.say(&format!(
            "  connect falló: {}",
            tr_newlines_space(out.trim_end())
        ));
        return Ok(false);
    }
    if !wait_state(ctx, "connected", ctx.cfg.timeout)? {
        ctx.cfg.say(&format!(
            "  no llegó a Connected en {}s",
            ctx.cfg.timeout
        ));
        return Ok(false);
    }
    set_mtu(ctx)?;
    ctx.left_disconnected = false;
    Ok(true)
}

pub fn restart_daemon(ctx: &Ctx) -> Res<bool> {
    let ok = sudo_run(
        ctx,
        &[
            "systemctl".into(),
            "restart".into(),
            "warp-svc".into(),
        ],
        true,
    )?;
    if !ok {
        return Ok(false);
    }
    wait_service(ctx)
}

fn read_state_num(ctx: &Ctx, name: &str) -> i64 {
    parse_u64_file(&ctx.cfg.state_dir.join(name))
}

pub fn deep_ok(ctx: &Ctx) -> Res<bool> {
    let last = read_state_num(ctx, LAST_DEEP);
    let until = read_state_num(ctx, RATE_LIMITED_UNTIL);
    let now = crate::util::now_epoch();
    if now < until {
        ctx.cfg.say(&format!(
            "  Cloudflare limitó los re-registros; espera {} min",
            (until - now + 59) / 60
        ));
        return Ok(false);
    }
    if now - last < ctx.cfg.deep_cooldown {
        ctx.cfg.say(&format!(
            "  re-registro en enfriamiento; faltan {} min",
            (ctx.cfg.deep_cooldown - (now - last) + 59) / 60
        ));
        return Ok(false);
    }
    Ok(true)
}

struct RegistrationInfo {
    managed: bool,
    account_type: String,
    license: String,
}

fn parse_registration(raw: &str) -> RegistrationInfo {
    let mut info = RegistrationInfo {
        managed: false,
        account_type: String::new(),
        license: String::new(),
    };
    if let Ok(v) = serde_json::from_str::<Value>(raw) {
        info.managed = v.get("managed").and_then(|x| x.as_bool()).unwrap_or(false);
        if let Some(acc) = v.get("account") {
            if let Some(t) = acc.get("type").and_then(|x| x.as_str()) {
                info.account_type = t.to_string();
            }
            if let Some(l) = acc.get("license").and_then(|x| x.as_str()) {
                info.license = l.to_string();
            }
        }
        if info.license.is_empty() {
            if let Some(l) = v.get("license").and_then(|x| x.as_str()) {
                info.license = l.to_string();
            }
        }
        if info.account_type.is_empty() {
            if let Some(t) = v.get("type").and_then(|x| x.as_str()) {
                info.account_type = t.to_string();
            }
        }
        // Match the line-oriented sed extraction used by the old backend:
        // the first `"type"` / `"license"` string in the raw output wins.
        if let Some(t) = scan_json_string(raw, "type") {
            info.account_type = t;
        }
        if let Some(l) = scan_json_string(raw, "license") {
            info.license = l;
        }
        if !info.managed {
            let compact: String = raw.chars().filter(|c| !c.is_whitespace()).collect();
            if compact.contains("\"managed\":true") {
                info.managed = true;
            }
        }
        return info;
    }
    let compact: String = raw.chars().filter(|c| !c.is_whitespace()).collect();
    info.managed = compact.contains("\"managed\":true");
    info.account_type = scan_json_string(raw, "type").unwrap_or_default();
    info.license = scan_json_string(raw, "license").unwrap_or_default();
    info
}

pub fn deep(ctx: &mut Ctx) -> Res<bool> {
    let reg_r = warp_cli(ctx, &["-j", "registration", "show"])?;
    let reg = reg_r.stdout;
    let info = parse_registration(&reg);
    if info.managed {
        ctx.cfg
            .say("  dispositivo gestionado por una organización; no lo re-registro");
        return Ok(false);
    }
    let account_low = info.account_type.to_lowercase();
    if account_low.starts_with("team")
        || account_low.starts_with("managed")
        || account_low.starts_with("zero")
        || account_low.starts_with("enterprise")
    {
        ctx.cfg
            .say(&format!("  cuenta {}; no re-registro", info.account_type));
        return Ok(false);
    }
    if !deep_ok(ctx)? {
        return Ok(false);
    }
    let _ = fs::create_dir_all(&ctx.cfg.state_dir);
    ctx.cfg.say("  re-registrando...");
    let mut out_r = warp_cli(ctx, &["registration", "new"])?;
    let mut out = out_r.combined();
    if !out_r.success {
        let rate_limited = contains_ci(&out, "429")
            || contains_ci(&out, "rate limit")
            || contains_ci(&out, "rate-limit")
            || contains_ci(&out, "rate_limit")
            || contains_ci(&out, "too many");
        if rate_limited {
            let until = crate::util::now_epoch() + ctx.cfg.rate_limit_cooldown;
            let _ = fs::write(ctx.cfg.state_dir.join(RATE_LIMITED_UNTIL), format!("{}\n", until));
            ctx.cfg.say("  re-registros limitados por Cloudflare");
            return Ok(false);
        }
        let old_reg = contains_ci(&out, "old registration")
            || contains_ci(&out, "already registered")
            || contains_ci(&out, "still around");
        if !old_reg {
            let normalized = out.trim_end_matches('\n');
            let display = tr_newlines_space(&format!("{}\n", normalized));
            ctx.cfg
                .say(&format!("  no pude registrar: {}", display));
            return Ok(false);
        }
        let bak = ctx.cfg.state_dir.join(REG_BAK);
        let _ = sudo_run(
            ctx,
            &[
                "cp".into(),
                "-a".into(),
                ctx.cfg.reg_file.to_string_lossy().to_string(),
                bak.to_string_lossy().to_string(),
            ],
            true,
        )?;
        let r = warp_cli(ctx, &["registration", "delete"])?;
        if !r.success {
            let _ = restart_daemon(ctx)?;
            let r = warp_cli(ctx, &["registration", "delete"])?;
            if !r.success {
                ctx.cfg.say("  no pude borrar el registro viejo");
                return Ok(false);
            }
        }
        out_r = warp_cli(ctx, &["registration", "new"])?;
        out = out_r.combined();
        if !out_r.success {
            ctx.cfg.say("  el registro nuevo falló; restauro el anterior");
            let rate_limited = contains_ci(&out, "429")
                || contains_ci(&out, "rate limit")
                || contains_ci(&out, "rate-limit")
                || contains_ci(&out, "rate_limit")
                || contains_ci(&out, "too many");
            if rate_limited {
                let until = crate::util::now_epoch() + ctx.cfg.rate_limit_cooldown;
                let _ =
                    fs::write(ctx.cfg.state_dir.join(RATE_LIMITED_UNTIL), format!("{}\n", until));
            }
            if bak.exists() {
                let _ = sudo_run(
                    ctx,
                    &[
                        "systemctl".into(),
                        "stop".into(),
                        "warp-svc".into(),
                    ],
                    true,
                )?;
                let _ = sudo_run(
                    ctx,
                    &[
                        "cp".into(),
                        "-a".into(),
                        bak.to_string_lossy().to_string(),
                        ctx.cfg.reg_file.to_string_lossy().to_string(),
                    ],
                    true,
                )?;
                let _ = sudo_run(
                    ctx,
                    &[
                        "systemctl".into(),
                        "start".into(),
                        "warp-svc".into(),
                    ],
                    true,
                )?;
                let _ = wait_service(ctx)?;
            }
            return Ok(false);
        }
    }
    let _ = fs::write(
        ctx.cfg.state_dir.join(LAST_DEEP),
        format!("{}\n", crate::util::now_epoch()),
    );
    if !info.license.is_empty() {
        let r = warp_cli(ctx, &["registration", "license", &info.license])?;
        if !r.success {
            ctx.cfg.say("  aviso: no pude reaplicar la licencia");
        }
    }
    let _ = warp_cli(ctx, &["mode", "warp"]);
    Ok(true)
}

/// Fetch the trace after reconnecting, polling adaptively instead of a fixed sleep.
/// Waits for a healthy tunnel with a new egress IP when `old_eg` is non-empty,
/// so a stale trace right after reconnect does not burn a retry.
fn poll_trace(ctx: &Ctx, old_eg: &str) -> Res<String> {
    let fam = ctx.egress_family.to_string();
    let wait = ctx.cfg.wait;
    let start = Instant::now();
    let deadline = Duration::from_secs(wait);
    let mut interval_ms: u64 = 100;
    loop {
        let out = fetch_trace(ctx, Some(&fam))?;
        let won = trace_field(&out, "warp");
        let eg = trace_field(&out, "ip");
        let tunnel_good = (won == "on" || won == "plus")
            && !eg.is_empty()
            && (ctx.egress_family != 6 || valid_ip6(&eg));
        let new_ip = old_eg.is_empty() || eg != old_eg;
        if (tunnel_good && new_ip) || wait == 0 {
            return Ok(out);
        }
        let elapsed = start.elapsed();
        if elapsed >= deadline {
            return Ok(out);
        }
        let rem = deadline.saturating_sub(elapsed);
        sleep_ms(rem.min(Duration::from_millis(interval_ms)).as_millis() as u64)?;
        interval_ms = (interval_ms + interval_ms / 2).min(400);
    }
}

pub fn reconnect_tries(ctx: &mut Ctx, tries: u32) -> Res<bool> {
    let mut fails: u32 = 0;
    for i in 1..=tries {
        ctx.cfg.say(&format!("  intento {}/{}", i, tries));
        if reconnect(ctx)? {
            let old_eg = ctx.old_eg.clone();
            let out = poll_trace(ctx, &old_eg)?;
            let won = trace_field(&out, "warp");
            let eg = trace_field(&out, "ip");
            if (won != "on" && won != "plus") || eg.is_empty() {
                ctx.cfg.say("    el túnel aún no responde bien; reintento");
                fails += 1;
            } else if ctx.egress_family == 6 && !valid_ip6(&eg) {
                ctx.cfg.say("    la salida aún no es IPv6; reintento");
                fails += 1;
            } else if eg == ctx.old_eg {
                ctx.cfg.say("    misma IP que antes; reintento (normal)");
            } else if prefix_seen(ctx, &eg) {
                ctx.reused = true;
                ctx.last_eg = eg.clone();
                ctx.cfg.say(&format!(
                    "    IP de un rango ya usado hoy ({}); busco otra (normal)",
                    prefix_of(&eg)
                ));
            } else {
                ctx.reused = false;
                ctx.last_eg = eg.clone();
                prefix_record(ctx, &eg);
                ctx.cfg.say(&format!("  egress nuevo: {}", eg));
                return Ok(true);
            }
        } else {
            fails += 1;
        }
        if fails >= 2 && i < tries {
            ctx.cfg.say("    dos fallos; reinicio el daemon");
            if restart_daemon(ctx)? {
                let _ = reconnect(ctx)?;
            }
            fails = 0;
        }
        if i < tries {
            sleep_ms(ctx.cfg.retry_backoff * 1000)?;
        }
    }
    if ctx.reused && !ctx.last_eg.is_empty() && ctx.last_eg != ctx.old_eg {
        ctx.cfg
            .say(&format!("  acepto el prefijo reutilizado {}", ctx.last_eg));
        prefix_record(ctx, &ctx.last_eg.clone());
        return Ok(true);
    }
    Ok(false)
}

pub fn rotate(ctx: &mut Ctx) -> Res<bool> {
    rotate_with_old_eg(ctx, None)
}

pub fn rotate_with_old_eg(ctx: &mut Ctx, prefetched_old_eg: Option<String>) -> Res<bool> {
    let _ = fs::create_dir_all(&ctx.cfg.state_dir);
    write_marker(ctx);
    prefix_prune(ctx);

    ctx.old_eg = match prefetched_old_eg {
        Some(ip) => ip,
        None => egress_ip(ctx)?,
    };
    ctx.old_eg = clean_text(&ctx.old_eg, 256);
    if ctx.old_eg.is_empty() {
        ctx.cfg.say(&format!(
            "no hay salida a internet por IPv{}; comprueba la conexión",
            ctx.egress_family
        ));
        return Ok(false);
    }
    prefix_record(ctx, &ctx.old_eg);
    ctx.cfg.say(&format!("egress actual: {}", ctx.old_eg));

    ctx.reused = false;
    ctx.last_eg.clear();
    ctx.level = 0;

    if reconnect_tries(ctx, ctx.cfg.tries)? {
        ctx.level = 1;
        return Ok(true);
    }

    ctx.cfg.say("rotando claves del túnel...");
    let keys = warp_cli(ctx, &["tunnel", "rotate-keys"])?;
    if keys.success {
        let _ = reconnect(ctx)?;
        if reconnect_tries(ctx, ctx.cfg.key_tries)? {
            ctx.level = 2;
            return Ok(true);
        }
    } else {
        ctx.cfg.say("  rotate-keys falló");
    }

    ctx.cfg.say("último recurso: re-registro");
    if deep(ctx)? {
        let _ = reconnect(ctx)?;
        if reconnect_tries(ctx, ctx.cfg.tries)? {
            ctx.level = 3;
            return Ok(true);
        }
    }
    Ok(false)
}

pub fn force_v4_after_v6_fail(ctx: &mut Ctx) {
    ctx.cfg.force_v6 = false;
    ctx.egress_family = 4;
    ctx.cfg.say("sin egress IPv6; sigo por IPv4");
}

pub fn fail(msg: &str) -> Error {
    Error::Msg(msg.to_string())
}

pub fn log_rotation_ok(ctx: &Ctx, old: &str, new: &str) {
    log_event(
        ctx,
        &format!("ok nivel={}", ctx.level),
        &format!("eg={}->{}", old, new),
    );
}
