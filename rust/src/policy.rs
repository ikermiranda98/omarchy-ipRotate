use std::fs;
use std::os::unix::fs::MetadataExt;
use std::os::unix::io::{AsRawFd, FromRawFd, OwnedFd};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use crate::config::{command_exists, which, Ctx};
use crate::sudoers::{sudo_nopasswd_can, sudo_run};
use crate::sysfiles::{
    ensure_system_binary, put_file, system_binary_ok, systemctl_quiet, unit_up,
};
use crate::util::{
    check_interrupt, euid, run_capture_secs, same_text_file, sleep_ms, Error, Res,
};
use crate::warp::detect_iface;

pub fn nft_content(ctx: &Ctx) -> String {
    format!(
        "table ip {} {{\n  chain out {{\n    type filter hook output priority 0; policy accept;\n    meta mark {} accept\n    meta l4proto {{ tcp, udp }} th dport 53 accept\n    oifname \"{}\" reject\n  }}\n}}\n",
        ctx.cfg.nft_table, ctx.cfg.chrome_mark, ctx.cfg.warp_if
    )
}

pub fn nft_unit_content(ctx: &Ctx) -> String {
    format!(
        "[Unit]\nDescription=Reject IPv4 egress on the WARP tunnel (force IPv6)\nAfter=nftables.service network-pre.target\nBefore=network.target\n\n[Service]\nType=oneshot\nRemainAfterExit=yes\nExecStartPre=/bin/sh -c '/usr/bin/nft list table ip {t} >/dev/null 2>&1 && /usr/bin/nft delete table ip {t} || true'\nExecStart=/usr/bin/nft -f {f}\nExecStop=/bin/sh -c '/usr/bin/nft list table ip {t} >/dev/null 2>&1 && /usr/bin/nft delete table ip {t} || true'\n\n[Install]\nWantedBy=multi-user.target\n",
        t = ctx.cfg.nft_table,
        f = ctx.cfg.nft_file.display()
    )
}

pub fn watchdog_unit_content(ctx: &Ctx) -> String {
    format!(
        "[Unit]\nDescription=Watchdog: retira el bloqueo IPv4 si el tunel pierde IPv6\nAfter=warp-svc.service\nStartLimitIntervalSec=0\n\n[Service]\nType=simple\nExecStart={} --v6-watchdog\nRestart=always\nRestartSec=10\n\n[Install]\nWantedBy=multi-user.target\n",
        ctx.cfg.watchdog_bin.display()
    )
}

pub fn policy_files_ok(ctx: &Ctx) -> bool {
    same_text_file(&ctx.cfg.nft_file, &nft_content(ctx))
        && same_text_file(&ctx.cfg.unit_dir.join(&ctx.cfg.nft_unit), &nft_unit_content(ctx))
        && system_binary_ok(ctx, &ctx.cfg.watchdog_bin)
        && same_text_file(
            &ctx.cfg.unit_dir.join(&ctx.cfg.watchdog_unit),
            &watchdog_unit_content(ctx),
        )
}

pub fn policy_ok(ctx: &Ctx) -> Res<bool> {
    if !policy_files_ok(ctx) {
        return Ok(false);
    }
    if !unit_up(ctx, &ctx.cfg.nft_unit)? {
        return Ok(false);
    }
    if !unit_up(ctx, &ctx.cfg.watchdog_unit)? {
        return Ok(false);
    }
    if ctx.cfg.down_flag.exists() {
        return Ok(false);
    }
    let st = nft_table_state(ctx)?;
    Ok(st != 1)
}

pub fn policy_present(ctx: &Ctx) -> Res<bool> {
    if ctx.cfg.nft_file.exists()
        || ctx.cfg.unit_dir.join(&ctx.cfg.nft_unit).exists()
        || ctx.cfg.unit_dir.join(&ctx.cfg.watchdog_unit).exists()
    {
        return Ok(true);
    }
    Ok(nft_table_state(ctx)? == 0)
}

fn handle_put<T>(ctx: &Ctx, res: Res<T>, warn: &str) -> Res<Option<T>> {
    match res {
        Ok(v) => Ok(Some(v)),
        Err(Error::Interrupt(sig)) => Err(Error::Interrupt(sig)),
        Err(Error::Msg(_)) => {
            ctx.cfg.say(warn);
            Ok(None)
        }
    }
}

pub fn ensure_policy(ctx: &mut Ctx) -> Res<bool> {
    if !command_exists("nft") {
        ctx.cfg.say("aviso: falta nft; no puedo forzar IPv6");
        return Ok(false);
    }
    detect_iface(ctx)?;
    if policy_ok(ctx)? {
        return Ok(true);
    }
    ctx.cfg.say("aplicando el bloqueo IPv4 del túnel (fuerza IPv6)...");
    ctx.put_changed = false;
    let nft = nft_content(ctx);
    let nft_path = ctx.cfg.nft_file.clone();
    let put = put_file(ctx, &nft_path, 0o644, &nft);
    let warn = format!("aviso: no pude escribir {} (¿sudo?)", nft_path.display());
    if handle_put(ctx, put, &warn)?.is_none() {
        return Ok(false);
    }
    let unit = nft_unit_content(ctx);
    let unit_path = ctx.cfg.unit_dir.join(&ctx.cfg.nft_unit);
    let put = put_file(ctx, &unit_path, 0o644, &unit);
    let warn = format!("aviso: no pude instalar {}", ctx.cfg.nft_unit);
    if handle_put(ctx, put, &warn)?.is_none() {
        return Ok(false);
    }
    let wd_bin = ctx.cfg.watchdog_bin.clone();
    let put = ensure_system_binary(ctx, &wd_bin);
    if handle_put(ctx, put, "aviso: no pude instalar el watchdog")?.is_none() {
        return Ok(false);
    }
    cleanup_legacy_scripts(ctx);
    let wd_unit = watchdog_unit_content(ctx);
    let wd_unit_path = ctx.cfg.unit_dir.join(&ctx.cfg.watchdog_unit);
    let put = put_file(ctx, &wd_unit_path, 0o644, &wd_unit);
    let warn = format!("aviso: no pude instalar {}", ctx.cfg.watchdog_unit);
    if handle_put(ctx, put, &warn)?.is_none() {
        return Ok(false);
    }
    if ctx.put_changed {
        let _ = sudo_run(
            ctx,
            &["systemctl".to_string(), "daemon-reload".to_string()],
            true,
        );
    }
    let en1 = systemctl_quiet(&[
        "systemctl".into(),
        "is-enabled".into(),
        "--quiet".into(),
        ctx.cfg.nft_unit.clone(),
    ])?;
    let en2 = systemctl_quiet(&[
        "systemctl".into(),
        "is-enabled".into(),
        "--quiet".into(),
        ctx.cfg.watchdog_unit.clone(),
    ])?;
    if !en1 || !en2 {
        let ok = sudo_run(
            ctx,
            &[
                "systemctl".into(),
                "enable".into(),
                ctx.cfg.nft_unit.clone(),
                ctx.cfg.watchdog_unit.clone(),
            ],
            true,
        )?;
        if !ok {
            ctx.cfg.say("aviso: no pude habilitar las unidades");
        }
    }
    let restarted = sudo_run(
        ctx,
        &[
            "systemctl".into(),
            "restart".into(),
            ctx.cfg.nft_unit.clone(),
        ],
        true,
    )?;
    if !restarted {
        ctx.cfg.say("aviso: no pude cargar la regla nftables");
        return Ok(false);
    }
    let _ = sudo_run(
        ctx,
        &[
            "rm".into(),
            "-f".into(),
            ctx.cfg.down_flag.to_string_lossy().to_string(),
        ],
        true,
    );
    let wd = sudo_run(
        ctx,
        &[
            "systemctl".into(),
            "restart".into(),
            ctx.cfg.watchdog_unit.clone(),
        ],
        true,
    )?;
    if !wd {
        ctx.cfg.say("aviso: no pude arrancar el watchdog");
    }
    Ok(true)
}

pub fn cleanup_legacy_scripts(ctx: &Ctx) {
    let legacy = [
        (
            ctx.cfg.lib_dir.join("v6-watchdog.sh"),
            ctx.cfg.watchdog_bin.clone(),
        ),
        (
            ctx.cfg.lib_dir.join("chromebypass-watch.sh"),
            ctx.cfg.chrome_watch_bin.clone(),
        ),
    ];
    for (old, current) in legacy {
        if old == current || !old.exists() {
            continue;
        }
        let _ = sudo_run(
            ctx,
            &[
                "rm".to_string(),
                "-f".to_string(),
                old.to_string_lossy().to_string(),
            ],
            true,
        );
    }
}

pub fn remove_policy(ctx: &Ctx) -> Res<()> {
    let present = policy_present(ctx)?;
    if !present && !ctx.cfg.down_flag.exists() {
        return Ok(());
    }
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
            "nft".into(),
            "delete".into(),
            "table".into(),
            "ip".into(),
            ctx.cfg.nft_table.clone(),
        ],
        true,
    );
    let _ = sudo_run(
        ctx,
        &[
            "rm".into(),
            "-f".into(),
            ctx.cfg.down_flag.to_string_lossy().to_string(),
        ],
        true,
    );
    Ok(())
}

pub fn nft_table_state(ctx: &Ctx) -> Res<i32> {
    if !command_exists("nft") {
        return Ok(1);
    }
    let args = vec![
        "list".to_string(),
        "table".to_string(),
        "ip".to_string(),
        ctx.cfg.nft_table.clone(),
    ];
    let direct = run_capture_secs("nft", &args, 10, &[])?;
    if direct.success {
        return Ok(0);
    }
    if euid() == 0 {
        return Ok(1);
    }
    let mut sargs = vec!["-n".to_string(), "nft".to_string()];
    sargs.extend(args.iter().cloned());
    if let Ok(r) = run_capture_secs("sudo", &sargs, 10, &[]) {
        if r.success {
            return Ok(0);
        }
    }
    let mut can_args = vec!["nft".to_string()];
    can_args.extend(args);
    if sudo_nopasswd_can(ctx, &can_args) {
        Ok(1)
    } else {
        Ok(2)
    }
}

pub fn nft_chrome_table_state(ctx: &Ctx) -> Res<i32> {
    if !command_exists("nft") {
        return Ok(1);
    }
    let args = vec![
        "list".to_string(),
        "table".to_string(),
        "inet".to_string(),
        ctx.cfg.chrome_nft_table.clone(),
    ];
    let direct = run_capture_secs("nft", &args, 10, &[])?;
    if direct.success {
        return Ok(0);
    }
    if euid() == 0 {
        return Ok(1);
    }
    let mut sargs = vec!["-n".to_string(), "nft".to_string()];
    sargs.extend(args.iter().cloned());
    if let Ok(r) = run_capture_secs("sudo", &sargs, 10, &[]) {
        if r.success {
            return Ok(0);
        }
    }
    let mut can_args = vec!["nft".to_string()];
    can_args.extend(args);
    if sudo_nopasswd_can(ctx, &can_args) {
        Ok(1)
    } else {
        Ok(2)
    }
}

// ---------------------------------------------------------------- v6 watchdog

fn nft_bin() -> String {
    which("nft")
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|| "nft".to_string())
}

fn logger(msg: &str) {
    if !command_exists("logger") {
        return;
    }
    let _ = run_capture_secs(
        "logger",
        &["-t".into(), "omarchy-iprotate".into(), msg.into()],
        5,
        &[],
    );
}

fn watchdog_v6_up() -> Res<bool> {
    for url in [
        "https://www.cloudflare.com/cdn-cgi/trace",
        "https://[2606:4700:4700::1111]/cdn-cgi/trace",
    ] {
        let args = vec![
            "-6".to_string(),
            "-fs".to_string(),
            "--connect-timeout".to_string(),
            "4".to_string(),
            "--max-time".to_string(),
            "6".to_string(),
            "-o".to_string(),
            "/dev/null".to_string(),
            url.to_string(),
        ];
        let r = run_capture_secs("curl", &args, 8, &[])?;
        if r.success {
            return Ok(true);
        }
    }
    Ok(false)
}

fn nft_run_quiet(args: &[String]) -> Res<bool> {
    let r = run_capture_secs(&nft_bin(), args, 10, &[])?;
    Ok(r.success)
}

pub fn run_v6_watchdog(ctx: &Ctx) -> Res<()> {
    let interval_secs: f64 = std::env::var("WD_INTERVAL")
        .ok()
        .and_then(|s| s.parse::<f64>().ok())
        .unwrap_or(20.0)
        .max(0.05);
    let interval_ms = (interval_secs * 1000.0) as u64;
    let iterations: u64 = std::env::var("WD_ITERATIONS")
        .ok()
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(0);
    let table = ctx.cfg.nft_table.clone();
    let file = ctx.cfg.nft_file.clone();
    let flag = ctx.cfg.down_flag.clone();
    let mut fails: u32 = 0;
    let mut n: u64 = 0;
    loop {
        if watchdog_v6_up()? {
            fails = 0;
            if flag.exists() {
                let has = nft_run_quiet(&[
                    "list".into(),
                    "table".into(),
                    "ip".into(),
                    table.clone(),
                ])?;
                let loaded = if has {
                    true
                } else {
                    nft_run_quiet(&["-f".into(), file.to_string_lossy().to_string()])?
                };
                if loaded {
                    let _ = fs::remove_file(&flag);
                    logger("v6 recuperado: bloqueo v4 reaplicado");
                }
            }
        } else {
            fails += 1;
            if fails >= 3 {
                let has = nft_run_quiet(&[
                    "list".into(),
                    "table".into(),
                    "ip".into(),
                    table.clone(),
                ])?;
                if has
                    && nft_run_quiet(&[
                        "delete".into(),
                        "table".into(),
                        "ip".into(),
                        table.clone(),
                    ])?
                {
                    let _ = fs::write(&flag, b"");
                    logger("v6 caído: bloqueo v4 retirado");
                }
            }
        }
        n += 1;
        if iterations > 0 && n >= iterations {
            return Ok(());
        }
        sleep_ms(interval_ms)?;
    }
}

// ------------------------------------------------------------ Chrome policy

pub fn chrome_nft_content(ctx: &Ctx) -> String {
    format!(
        "table inet {} {{\n  chain out {{\n    type route hook output priority -150; policy accept;\n    socket cgroupv2 level 4 \"{}\" ct mark set {} meta mark set {}\n  }}\n  chain post {{\n    type nat hook postrouting priority srcnat; policy accept;\n    meta mark {} ip saddr 172.16.0.2 masquerade\n  }}\n}}\n",
        ctx.cfg.chrome_nft_table,
        ctx.cfg.chrome_slice_path,
        ctx.cfg.chrome_mark,
        ctx.cfg.chrome_mark,
        ctx.cfg.chrome_mark
    )
}

pub fn chrome_nft_unit_content(ctx: &Ctx) -> String {
    format!(
        "[Unit]\nDescription=Exclude Chrome from WARP (route chromebypass.slice via main)\nWants={watch_unit}\nAfter=nftables.service network-pre.target\nBefore=network.target\n\n[Service]\nType=oneshot\nRemainAfterExit=yes\nExecStartPre=/bin/sh -c '/usr/bin/nft list table inet {table} >/dev/null 2>&1 && /usr/bin/nft delete table inet {table} || true'\nExecStart=/usr/bin/nft -f {file}\nExecStartPost={watch_bin} --chrome-watch sync\nExecStop=/bin/sh -c '/usr/bin/nft list table inet {table} >/dev/null 2>&1 && /usr/bin/nft delete table inet {table} || true'\nExecStopPost={watch_bin} --chrome-watch cleanup\n\n[Install]\nWantedBy=multi-user.target\n",
        watch_unit = ctx.cfg.chrome_watch_unit,
        table = ctx.cfg.chrome_nft_table,
        file = ctx.cfg.chrome_nft_file.display(),
        watch_bin = ctx.cfg.chrome_watch_bin.display(),
    )
}

pub fn chrome_watch_unit_content(ctx: &Ctx) -> String {
    format!(
        "[Unit]\nDescription=Keep Chrome bypass allows in WARP nft table\nPartOf={bypass}\nAfter={bypass}\n\n[Service]\nType=simple\nEnvironment=WARP_CHROME_SLICE_PATH={slice_path}\nExecStart={watch_bin} --chrome-watch watch\nExecStopPost={watch_bin} --chrome-watch cleanup\nRestart=always\nRestartSec=2\n",
        bypass = ctx.cfg.chrome_bypass_unit,
        slice_path = ctx.cfg.chrome_slice_path,
        watch_bin = ctx.cfg.chrome_watch_bin.display(),
    )
}

pub fn chrome_policy_files_ok(ctx: &Ctx) -> bool {
    same_text_file(&ctx.cfg.chrome_nft_file, &chrome_nft_content(ctx))
        && same_text_file(
            &ctx.cfg.unit_dir.join(&ctx.cfg.chrome_bypass_unit),
            &chrome_nft_unit_content(ctx),
        )
        && system_binary_ok(ctx, &ctx.cfg.chrome_watch_bin)
        && same_text_file(
            &ctx.cfg.unit_dir.join(&ctx.cfg.chrome_watch_unit),
            &chrome_watch_unit_content(ctx),
        )
}

pub fn ensure_chrome_policy_files(ctx: &mut Ctx) -> Res<bool> {
    ctx.chrome_policy_changed = false;
    if chrome_policy_files_ok(ctx) {
        return Ok(true);
    }
    ctx.chrome_policy_changed = true;
    let old_put = ctx.put_changed;
    ctx.put_changed = false;
    let nft = chrome_nft_content(ctx);
    let nft_file = ctx.cfg.chrome_nft_file.clone();
    if let Err(e) = put_file(ctx, &nft_file, 0o644, &nft) {
        ctx.put_changed = old_put;
        match e {
            Error::Interrupt(s) => return Err(Error::Interrupt(s)),
            Error::Msg(_) => {
                ctx.cfg.say(&format!("aviso: no pude escribir {}", nft_file.display()));
                return Ok(false);
            }
        }
    }
    let unit = chrome_nft_unit_content(ctx);
    let unit_path = ctx.cfg.unit_dir.join(&ctx.cfg.chrome_bypass_unit);
    if let Err(e) = put_file(ctx, &unit_path, 0o644, &unit) {
        ctx.put_changed = old_put;
        match e {
            Error::Interrupt(s) => return Err(Error::Interrupt(s)),
            Error::Msg(_) => {
                ctx.cfg.say(&format!("aviso: no pude instalar {}", ctx.cfg.chrome_bypass_unit));
                return Ok(false);
            }
        }
    }
    let watch_bin = ctx.cfg.chrome_watch_bin.clone();
    if let Err(e) = ensure_system_binary(ctx, &watch_bin) {
        ctx.put_changed = old_put;
        match e {
            Error::Interrupt(s) => return Err(Error::Interrupt(s)),
            Error::Msg(_) => {
                ctx.cfg.say(&format!("aviso: no pude instalar {}", ctx.cfg.chrome_watch_bin.display()));
                return Ok(false);
            }
        }
    }
    cleanup_legacy_scripts(ctx);
    let watch_unit = chrome_watch_unit_content(ctx);
    let watch_unit_path = ctx.cfg.unit_dir.join(&ctx.cfg.chrome_watch_unit);
    if let Err(e) = put_file(ctx, &watch_unit_path, 0o644, &watch_unit) {
        ctx.put_changed = old_put;
        match e {
            Error::Interrupt(s) => return Err(Error::Interrupt(s)),
            Error::Msg(_) => {
                ctx.cfg.say(&format!("aviso: no pude instalar {}", ctx.cfg.chrome_watch_unit));
                return Ok(false);
            }
        }
    }
    if ctx.put_changed {
        let _ = sudo_run(
            ctx,
            &["systemctl".into(), "daemon-reload".into()],
            true,
        );
    }
    ctx.put_changed = old_put;
    Ok(true)
}

// ---------------------------------------------------------- Chrome nft watch

fn run_nft(args: &[String]) -> Res<crate::util::RunResult> {
    run_capture_secs("/usr/bin/nft", args, 10, &[])
}

fn chrome_watch_has_table(name: &str) -> Res<bool> {
    let r = run_nft(&[
        "list".to_string(),
        "table".to_string(),
        "inet".to_string(),
        name.to_string(),
    ])?;
    Ok(r.success)
}

fn rule_handles(ctx: &Ctx, chain: &str, comment: &str) -> Res<Vec<String>> {
    let r = run_nft(&[
        "-a".to_string(),
        "list".to_string(),
        "chain".to_string(),
        "inet".to_string(),
        "cloudflare-warp".to_string(),
        chain.to_string(),
    ])?;
    if !r.success {
        return Ok(Vec::new());
    }
    let needle = format!("comment \"{}\" # handle ", comment);
    let mut handles = Vec::new();
    for line in r.stdout.lines() {
        if let Some(pos) = line.rfind(&needle) {
            let rest = &line[pos + needle.len()..];
            let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
            if !digits.is_empty() {
                handles.push(digits);
            }
        }
    }
    let _ = ctx;
    Ok(handles)
}

fn del_rule_handle(chain: &str, handle: &str) -> Res<()> {
    let args = vec![
        "delete".to_string(),
        "rule".to_string(),
        "inet".to_string(),
        "cloudflare-warp".to_string(),
        chain.to_string(),
        "handle".to_string(),
        handle.to_string(),
    ];
    let _ = run_nft(&args)?;
    Ok(())
}

fn del_rule_set(ctx: &Ctx, chain: &str, comment: &str) -> Res<()> {
    let handles = rule_handles(ctx, chain, comment)?;
    for h in handles {
        del_rule_handle(chain, &h)?;
    }
    Ok(())
}

fn del_chrome_rules(ctx: &Ctx) -> Res<()> {
    if !chrome_watch_has_table("cloudflare-warp")? {
        return Ok(());
    }
    del_rule_set(ctx, "output", "chrome-bypass-output")?;
    del_rule_set(ctx, "input", "chrome-bypass-input")?;
    Ok(())
}

fn ensure_one_rule(ctx: &Ctx, chain: &str, comment: &str, rule: &[&str]) -> Res<()> {
    let handles = rule_handles(ctx, chain, comment)?;
    if handles.is_empty() {
        let mut args = vec![
            "insert".to_string(),
            "rule".to_string(),
            "inet".to_string(),
            "cloudflare-warp".to_string(),
            chain.to_string(),
        ];
        for a in rule {
            args.push((*a).to_string());
        }
        args.push("accept".to_string());
        args.push("comment".to_string());
        args.push(format!("\"{}\"", comment));
        let _ = run_nft(&args)?;
        return Ok(());
    }
    for h in handles.iter().skip(1) {
        del_rule_handle(chain, h)?;
    }
    Ok(())
}

/// Puts both rules in with one transaction, for a table WARP has just written.
fn insert_chrome_rules(mark: &str) -> Res<bool> {
    let rule = |chain: &str, key: &str, comment: &str| {
        format!(
            "insert rule inet cloudflare-warp {} {} mark {} accept comment \"{}\"",
            chain, key, mark, comment
        )
    };
    let both = format!(
        "{}; {}",
        rule("output", "meta", "chrome-bypass-output"),
        rule("input", "ct", "chrome-bypass-input")
    );
    Ok(run_nft(&[both])?.success)
}

fn chrome_rules_ok() -> Res<bool> {
    let r = run_nft(&[
        "-a".to_string(),
        "list".to_string(),
        "table".to_string(),
        "inet".to_string(),
        "cloudflare-warp".to_string(),
    ])?;
    if !r.success {
        return Ok(false);
    }
    Ok(r.stdout.contains("comment \"chrome-bypass-output\"")
        && r.stdout.contains("comment \"chrome-bypass-input\""))
}

pub fn sync_chrome_rules(ctx: &Ctx) -> Res<()> {
    if !chrome_watch_has_table(&ctx.cfg.chrome_nft_table)? {
        del_chrome_rules(ctx)?;
        return Ok(());
    }
    if chrome_rules_ok()? {
        return Ok(());
    }
    if !chrome_watch_has_table("cloudflare-warp")? {
        del_chrome_rules(ctx)?;
        return Ok(());
    }
    let mark = ctx.cfg.chrome_mark.as_str();
    if rule_handles(ctx, "output", "chrome-bypass-output")?.is_empty()
        && rule_handles(ctx, "input", "chrome-bypass-input")?.is_empty()
        && insert_chrome_rules(mark)?
    {
        return Ok(());
    }
    ensure_one_rule(ctx, "output", "chrome-bypass-output", &["meta", "mark", mark])?;
    ensure_one_rule(ctx, "input", "chrome-bypass-input", &["ct", "mark", mark])?;
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ChromeWatchOp {
    Sync,
    Cleanup,
    Watch,
}

struct ChromeWatchHeal {
    initialized: bool,
    was_table_present: bool,
    bound_id: Option<u64>,
    last_start_attempt: Option<Instant>,
}

fn chrome_slice_id(ctx: &Ctx) -> Option<u64> {
    let path = PathBuf::from("/sys/fs/cgroup").join(&ctx.cfg.chrome_slice_path);
    let meta = fs::metadata(path).ok()?;
    if meta.is_dir() {
        Some(meta.ino())
    } else {
        None
    }
}

fn load_chrome_nft_table(ctx: &Ctx) -> Res<bool> {
    if !ctx.cfg.chrome_nft_file.is_file() {
        return Ok(false);
    }
    let _ = run_nft(&[
        "delete".to_string(),
        "table".to_string(),
        "inet".to_string(),
        ctx.cfg.chrome_nft_table.clone(),
    ])?;
    let file = ctx.cfg.chrome_nft_file.to_string_lossy().to_string();
    let r = run_nft(&["-f".to_string(), file])?;
    Ok(r.success)
}

// La regla `socket cgroupv2` de nftables resuelve el slice a un ID de cgroup
// al cargarla: falla si el slice aún no existe (arranque temprano antes del
// login) y deja de aplicarse si el slice se destruye y se vuelve a crear.
// El vigilante corre como root desde el arranque, así que espera a que exista
// el slice, arranca chromebypass.service si falló y recarga la tabla cuando el
// ID del slice cambia.
fn heal_chrome_table(ctx: &Ctx, state: &mut ChromeWatchHeal) -> Res<()> {
    if euid() != 0 {
        return Ok(());
    }
    let mut table_present = chrome_watch_has_table(&ctx.cfg.chrome_nft_table)?;
    let slice_id = chrome_slice_id(ctx);
    if !state.initialized {
        state.initialized = true;
        state.bound_id = if table_present { slice_id } else { None };
        state.was_table_present = table_present;
    } else if table_present && !state.was_table_present {
        // La tabla se acaba de cargar (normalmente por chromebypass.service).
        state.bound_id = slice_id;
    }

    let parent_active = systemctl_is_active(&ctx.cfg.chrome_bypass_unit)?;
    if table_present {
        if slice_id != state.bound_id {
            match slice_id {
                Some(id) if parent_active => {
                    if load_chrome_nft_table(ctx)? {
                        state.bound_id = Some(id);
                    }
                }
                Some(id) => {
                    // Se arrancará el padre abajo; él recargará la tabla.
                    state.bound_id = Some(id);
                }
                None => state.bound_id = None,
            }
        }
    } else {
        state.bound_id = None;
        if parent_active && slice_id.is_some() && load_chrome_nft_table(ctx)? {
            table_present = true;
            state.bound_id = slice_id;
        }
    }

    if !parent_active && slice_id.is_some() {
        let now = Instant::now();
        let can_retry = state
            .last_start_attempt
            .map(|t| now.duration_since(t) >= Duration::from_secs(10))
            .unwrap_or(true);
        if can_retry && systemctl_is_enabled(&ctx.cfg.chrome_bypass_unit)? {
            state.last_start_attempt = Some(now);
            let _ = run_capture_secs(
                "systemctl",
                &[
                    "--no-block".to_string(),
                    "start".to_string(),
                    ctx.cfg.chrome_bypass_unit.clone(),
                ],
                10,
                &[],
            )?;
        }
    }
    state.was_table_present = table_present;
    Ok(())
}

/// Subscription to the kernel's nftables change notices.
fn nft_changes() -> Option<OwnedFd> {
    let fd = unsafe {
        libc::socket(
            libc::AF_NETLINK,
            libc::SOCK_RAW | libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK,
            libc::NETLINK_NETFILTER,
        )
    };
    if fd < 0 {
        return None;
    }
    let fd = unsafe { OwnedFd::from_raw_fd(fd) };
    let mut addr: libc::sockaddr_nl = unsafe { std::mem::zeroed() };
    addr.nl_family = libc::AF_NETLINK as libc::sa_family_t;
    let group = libc::NFNLGRP_NFTABLES as libc::c_int;
    let ok = unsafe {
        libc::bind(
            fd.as_raw_fd(),
            &addr as *const _ as *const libc::sockaddr,
            std::mem::size_of_val(&addr) as libc::socklen_t,
        ) == 0
            && libc::setsockopt(
                fd.as_raw_fd(),
                libc::SOL_NETLINK,
                libc::NETLINK_ADD_MEMBERSHIP,
                &group as *const _ as *const libc::c_void,
                std::mem::size_of_val(&group) as libc::socklen_t,
            ) == 0
    };
    ok.then_some(fd)
}

/// Waits for a change until `until`; false when the time is up.
fn wait_nft_change(fd: &OwnedFd, until: Instant) -> Res<bool> {
    loop {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Ok(false);
        }
        let mut pfd = libc::pollfd { fd: fd.as_raw_fd(), events: libc::POLLIN, revents: 0 };
        let n = unsafe { libc::poll(&mut pfd, 1, left.as_millis() as libc::c_int + 1) };
        check_interrupt()?;
        if n <= 0 {
            continue;
        }
        // Only the fact that something changed matters. A full buffer also
        // reports an error once, and it means the same.
        let mut buf = [0u8; 16384];
        while unsafe {
            libc::recv(fd.as_raw_fd(), buf.as_mut_ptr() as *mut libc::c_void, buf.len(), 0)
        } > 0
        {}
        return Ok(true);
    }
}

pub fn run_chrome_watch(ctx: &Ctx, op: ChromeWatchOp) -> Res<()> {
    match op {
        ChromeWatchOp::Sync => sync_chrome_rules(ctx),
        ChromeWatchOp::Cleanup => del_chrome_rules(ctx),
        ChromeWatchOp::Watch => {
            let mut heal = ChromeWatchHeal {
                initialized: false,
                was_table_present: false,
                bound_id: None,
                last_start_attempt: None,
            };
            // WARP rewrites its firewall every time it connects, and until our
            // rules are back excluded apps are blocked. The kernel announces
            // each change, so they return at once instead of on the next lap.
            let changes = nft_changes();
            loop {
                heal_chrome_table(ctx, &mut heal)?;
                sync_chrome_rules(ctx)?;
                let lap = Instant::now() + Duration::from_secs(1);
                match &changes {
                    None => sleep_ms(1000)?,
                    Some(fd) => {
                        while wait_nft_change(fd, lap)? {
                            sync_chrome_rules(ctx)?;
                        }
                    }
                }
            }
        }
    }
}

pub fn systemctl_is_active(unit: &str) -> Res<bool> {
    systemctl_quiet(&[
        "systemctl".to_string(),
        "is-active".to_string(),
        "--quiet".to_string(),
        unit.to_string(),
    ])
}

pub fn systemctl_is_enabled(unit: &str) -> Res<bool> {
    systemctl_quiet(&[
        "systemctl".to_string(),
        "is-enabled".to_string(),
        "--quiet".to_string(),
        unit.to_string(),
    ])
}

pub fn duration_secs(secs: u64) -> Duration {
    Duration::from_secs(secs)
}

pub fn chrome_watch_bin_exists(ctx: &Ctx) -> bool {
    system_binary_ok(ctx, &ctx.cfg.chrome_watch_bin)
}
