use std::fs;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use crate::config::{command_exists, which, Ctx, Mode};
use crate::history::chrome_state_saved;
use crate::util::{
    app_err, check_interrupt, euid, isatty, run_capture_secs, run_inherit, Error, Res,
};

fn has_sudoers_special(s: &str) -> bool {
    s.chars().any(|c| matches!(c, '\\' | ',' | ':' | '=' | '(' | ')' | '*' | '['))
}

/// Runs a command as root: interactive sudo when there is a terminal, or
/// passwordless sudo when the limited rule allows it. Never prompts twice.
pub fn sudo_run(ctx: &Ctx, args: &[String], quiet: bool) -> Res<bool> {
    if args.is_empty() {
        return Ok(false);
    }
    if euid() == 0 {
        if quiet {
            let r = run_capture_secs(&args[0], &args[1..], 120, &[])?;
            check_interrupt()?;
            return Ok(r.success);
        }
        let r = run_inherit(&args[0], &args[1..], None, &[])?;
        check_interrupt()?;
        return Ok(r.success);
    }
    if isatty(0) {
        let mut full = vec!["sudo".to_string()];
        full.extend(args.iter().cloned());
        let r = if quiet {
            run_capture_inherit_stdin(&full, None)?
        } else {
            run_inherit("sudo", args, None, &[])?
        };
        return Ok(r.success);
    }
    if !sudo_can(ctx, args) {
        return Ok(false);
    }
    let mut full = vec!["-n".to_string()];
    full.extend(args.iter().cloned());
    let r = run_capture_secs("sudo", &full, 180, &[])?;
    Ok(r.success)
}

fn run_capture_inherit_stdin(
    cmd: &[String],
    timeout: Option<Duration>,
) -> Res<crate::util::RunResult> {
    let mut c = std::process::Command::new(&cmd[0]);
    c.args(&cmd[1..])
        .stdin(Stdio::inherit())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut child = match c.spawn() {
        Ok(ch) => ch,
        Err(e) => {
            return Ok(crate::util::RunResult {
                success: false,
                spawn_error: Some(e.to_string()),
                ..Default::default()
            })
        }
    };
    let start = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(st)) => {
                return Ok(crate::util::RunResult {
                    success: st.success(),
                    code: st.code(),
                    ..Default::default()
                })
            }
            Ok(None) => {
                let sig = crate::util::interrupt_signal();
                if sig != 0 {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(Error::Interrupt(sig));
                }
                if let Some(limit) = timeout {
                    if start.elapsed() >= limit {
                        let _ = child.kill();
                        let _ = child.wait();
                        return Ok(crate::util::RunResult {
                            success: false,
                            timed_out: true,
                            ..Default::default()
                        });
                    }
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(e) => {
                return Ok(crate::util::RunResult {
                    success: false,
                    spawn_error: Some(e.to_string()),
                    ..Default::default()
                })
            }
        }
    }
}

fn allowed_by_sudo_l(ctx: &Ctx, args: &[String], probe_sudo_n_true: bool) -> bool {
    if euid() == 0 {
        return true;
    }
    if probe_sudo_n_true {
        if let Ok(r) = run_capture_secs("sudo", &["-n".into(), "true".into()], 8, &[]) {
            if r.success {
                return true;
            }
        }
    }
    let mut list_args = vec!["-n".to_string(), "-l".to_string()];
    list_args.extend(args.iter().cloned());
    let first = match run_capture_secs("sudo", &list_args, 8, &[]) {
        Ok(r) if r.success => r,
        Ok(_) => return false,
        Err(_) => return false,
    };
    let _ = first;
    let bin = match which(&args[0]) {
        Some(p) => p.to_string_lossy().to_string(),
        None => return false,
    };
    let mut want = bin.clone();
    if args.len() > 1 {
        want.push(' ');
        want.push_str(&args[1..].join(" "));
    }
    if has_sudoers_special(&want) {
        want = bin;
    }
    let listed = match run_capture_secs("sudo", &["-n".into(), "-l".into()], 8, &[]) {
        Ok(r) if r.success => r.stdout,
        _ => return false,
    };
    for line in listed.lines() {
        if let Some(pos) = line.find("NOPASSWD") {
            if line[pos..].contains(&want) {
                return true;
            }
        }
    }
    let _ = ctx;
    false
}

/// Like sudo_can, but without the `sudo -n true` probe that logs a password
/// warning for unprivileged status refreshes.
pub fn sudo_nopasswd_can(ctx: &Ctx, args: &[String]) -> bool {
    allowed_by_sudo_l(ctx, args, false)
}

pub fn sudo_can(ctx: &Ctx, args: &[String]) -> bool {
    allowed_by_sudo_l(ctx, args, true)
}

fn sudoers_arg(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if matches!(c, '\\' | ',' | ':' | '=') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

pub fn sudoers_cmds(ctx: &Ctx) -> Vec<String> {
    vec![
        "/usr/bin/systemctl start warp-svc".to_string(),
        "/usr/bin/systemctl restart warp-svc".to_string(),
        "/usr/bin/systemctl stop warp-svc".to_string(),
        format!("/usr/bin/systemctl restart {}", ctx.cfg.nft_unit),
        format!("/usr/bin/systemctl restart {}", ctx.cfg.watchdog_unit),
        format!("/usr/bin/systemctl enable {} {}", ctx.cfg.nft_unit, ctx.cfg.watchdog_unit),
        format!("/usr/bin/systemctl disable --now {}", ctx.cfg.nft_unit),
        format!("/usr/bin/systemctl disable --now {}", ctx.cfg.watchdog_unit),
        format!("/usr/bin/systemctl enable {}", ctx.cfg.chrome_bypass_unit),
        format!("/usr/bin/systemctl restart {}", ctx.cfg.chrome_bypass_unit),
        format!("/usr/bin/systemctl disable --now {}", ctx.cfg.chrome_bypass_unit),
        format!("/usr/bin/nft list table ip {}", ctx.cfg.nft_table),
        format!("/usr/bin/nft delete table ip {}", ctx.cfg.nft_table),
        format!("/usr/bin/nft list table inet {}", ctx.cfg.chrome_nft_table),
        format!("/usr/bin/nft delete table inet {}", ctx.cfg.chrome_nft_table),
        format!("/usr/bin/rm -f {}", ctx.cfg.down_flag.display()),
        // Root-owned binary; validates the domains it reads from stdin.
        format!("{} --write-site-policy", ctx.cfg.watchdog_bin.display()),
        format!(
            "/usr/bin/ip link set dev {} mtu {}",
            ctx.cfg.warp_if, ctx.cfg.warp_mtu
        ),
        format!(
            "/usr/bin/cp -a {} {}/reg.json.bak",
            ctx.cfg.reg_file.display(),
            ctx.cfg.state_dir.display()
        ),
    ]
}

pub fn sudoers_content(ctx: &Ctx) -> String {
    let cmds = sudoers_cmds(ctx);
    let mut out = String::new();
    out.push_str(&format!(
        "# Generado por omarchy-iprotate --install-sudoers. Deja a {} ejecutar sin\n",
        ctx.cfg.user
    ));
    out.push_str("# contraseña solo los comandos que usa omarchy-iprotate al rotar.\n");
    out.push_str("# Para quitarlo: omarchy-iprotate --remove-sudoers\n");
    out.push_str("Cmnd_Alias WARP_ROTATE = \\\n");
    let n = cmds.len();
    for (i, c) in cmds.iter().enumerate() {
        let esc = sudoers_arg(c);
        if i + 1 < n {
            out.push_str(&format!("    {}, \\\n", esc));
        } else {
            out.push_str(&format!("    {}\n", esc));
        }
    }
    out.push_str(&format!("{} ALL=(root) NOPASSWD: WARP_ROTATE\n", ctx.cfg.user));
    out
}

fn md5_hex(data: &[u8]) -> String {
    const S: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5,
        9, 14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6,
        10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
    ];
    const K: [u32; 64] = [
        0xd76aa478, 0xe8c7b756, 0x242070db, 0xc1bdceee, 0xf57c0faf, 0x4787c62a, 0xa8304613,
        0xfd469501, 0x698098d8, 0x8b44f7af, 0xffff5bb1, 0x895cd7be, 0x6b901122, 0xfd987193,
        0xa679438e, 0x49b40821, 0xf61e2562, 0xc040b340, 0x265e5a51, 0xe9b6c7aa, 0xd62f105d,
        0x02441453, 0xd8a1e681, 0xe7d3fbc8, 0x21e1cde6, 0xc33707d6, 0xf4d50d87, 0x455a14ed,
        0xa9e3e905, 0xfcefa3f8, 0x676f02d9, 0x8d2a4c8a, 0xfffa3942, 0x8771f681, 0x6d9d6122,
        0xfde5380c, 0xa4beea44, 0x4bdecfa9, 0xf6bb4b60, 0xbebfbc70, 0x289b7ec6, 0xeaa127fa,
        0xd4ef3085, 0x04881d05, 0xd9d4d039, 0xe6db99e5, 0x1fa27cf8, 0xc4ac5665, 0xf4292244,
        0x432aff97, 0xab9423a7, 0xfc93a039, 0x655b59c3, 0x8f0ccc92, 0xffeff47d, 0x85845dd1,
        0x6fa87e4f, 0xfe2ce6e0, 0xa3014314, 0x4e0811a1, 0xf7537e82, 0xbd3af235, 0x2ad7d2bb,
        0xeb86d391,
    ];
    let mut msg = data.to_vec();
    let bit_len = (data.len() as u64).wrapping_mul(8);
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_le_bytes());
    let (mut a0, mut b0, mut c0, mut d0) =
        (0x67452301u32, 0xefcdab89u32, 0x98badcfeu32, 0x10325476u32);
    for chunk in msg.chunks_exact(64) {
        let mut m = [0u32; 16];
        for i in 0..16 {
            m[i] = u32::from_le_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        let (mut a, mut b, mut c, mut d) = (a0, b0, c0, d0);
        for i in 0..64 {
            let (f, g) = match i {
                0..=15 => ((b & c) | ((!b) & d), i),
                16..=31 => ((d & b) | ((!d) & c), (5 * i + 1) % 16),
                32..=47 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | (!d)), (7 * i) % 16),
            };
            let tmp = d;
            d = c;
            c = b;
            let sum = a
                .wrapping_add(f)
                .wrapping_add(K[i])
                .wrapping_add(m[g]);
            b = b.wrapping_add(sum.rotate_left(S[i]));
            a = tmp;
        }
        a0 = a0.wrapping_add(a);
        b0 = b0.wrapping_add(b);
        c0 = c0.wrapping_add(c);
        d0 = d0.wrapping_add(d);
    }
    let mut out = String::new();
    for word in [a0, b0, c0, d0] {
        for byte in word.to_le_bytes() {
            out.push_str(&format!("{:02x}", byte));
        }
    }
    out
}

fn rule_sum(ctx: &Ctx) -> String {
    md5_hex(sudoers_content(ctx).as_bytes())
}

pub fn write_rule_sum(ctx: &Ctx) {
    let _ = fs::create_dir_all(&ctx.cfg.state_dir);
    let _ = fs::write(&ctx.cfg.rule_sum_file, format!("{}\n", rule_sum(ctx)));
}

pub fn rule_works(ctx: &Ctx) -> bool {
    if euid() == 0 {
        return true;
    }
    let listed = match run_capture_secs("sudo", &["-n".into(), "-l".into()], 10, &[]) {
        Ok(r) if r.success => r.stdout,
        _ => return false,
    };
    let nopasswd: String = listed
        .lines()
        .filter(|l| l.contains("NOPASSWD"))
        .collect::<Vec<_>>()
        .join("\n");
    if nopasswd.is_empty() {
        return false;
    }
    for c in sudoers_cmds(ctx) {
        if has_sudoers_special(&c) {
            continue;
        }
        if !nopasswd.contains(&c) {
            return false;
        }
    }
    true
}

/// The installed rule allows what is needed and nothing older versions used
/// and this one does not.
pub fn rule_current(ctx: &Ctx) -> bool {
    rule_works(ctx)
        && (euid() == 0
            || run_capture_secs("sudo", &["-n".into(), "-l".into()], 10, &[])
                .map(|r| !r.stdout.contains("/usr/bin/ss -K"))
                .unwrap_or(false))
}

pub fn check_rule(ctx: &mut Ctx) -> Res<()> {
    if !ctx.cfg.auto_sudoers || euid() == 0 || !isatty(0) {
        return Ok(());
    }
    if ctx.cfg.rule_off_file.exists() {
        return Ok(());
    }
    if !command_exists("visudo") {
        return Ok(());
    }
    let _ = fs::create_dir_all(&ctx.cfg.state_dir);
    if rule_current(ctx) {
        write_rule_sum(ctx);
    } else {
        ctx.need_rule = true;
    }
    Ok(())
}

pub fn finish_rule(ctx: &mut Ctx) -> Res<()> {
    if !ctx.need_rule {
        return Ok(());
    }
    ctx.need_rule = false;
    ctx.cfg
        .say("dejando configurado sudo para que las próximas rotaciones no pidan contraseña...");
    if let Err(e) = install_sudoers(ctx) {
        if let Error::Interrupt(sig) = e {
            return Err(Error::Interrupt(sig));
        }
        ctx.cfg
            .say("aviso: no pude instalar la regla; prueba: omarchy-iprotate --install-sudoers");
    }
    Ok(())
}

pub fn install_sudoers(ctx: &Ctx) -> Res<()> {
    if !command_exists("visudo") {
        return app_err("no encuentro visudo");
    }
    let tmp = std::env::temp_dir().join(format!("omarchy-iprotate-sudoers.{}", std::process::id()));
    let content = sudoers_content(ctx);
    fs::write(&tmp, content.as_bytes()).map_err(|e| format!("no pude crear archivo temporal: {}", e))?;
    let check = run_capture_secs(
        "visudo",
        &["-cqf".into(), tmp.to_string_lossy().to_string()],
        15,
        &[],
    )?;
    if !check.success {
        let _ = fs::remove_file(&tmp);
        return app_err("la regla generada no es válida; no instalo nada");
    }
    ctx.cfg
        .say(&format!("instalando {} (pide tu contraseña una vez):", ctx.cfg.sudoers_file.display()));
    let install_args = vec![
        "install".to_string(),
        "-m".to_string(),
        "0440".to_string(),
        "-o".to_string(),
        "root".to_string(),
        "-g".to_string(),
        "root".to_string(),
        tmp.to_string_lossy().to_string(),
        ctx.cfg.sudoers_file.to_string_lossy().to_string(),
    ];
    let installed = if euid() == 0 {
        let r = run_inherit("install", &install_args[1..], Some(Duration::from_secs(30)), &[])?;
        r.success
    } else {
        sudo_run(ctx, &install_args, false)?
    };
    let _ = fs::remove_file(&tmp);
    if !installed {
        return app_err("no pude instalar la regla");
    }
    let check_all = sudo_run(
        ctx,
        &["visudo".to_string(), "-cq".to_string()],
        true,
    )?;
    if !check_all {
        let _ = sudo_run(
            ctx,
            &["rm".to_string(), "-f".to_string(), ctx.cfg.sudoers_file.to_string_lossy().to_string()],
            true,
        );
        return app_err("sudoers no validaba con la regla; la he retirado");
    }
    let _ = run_capture_secs("sudo", &["-k".into()], 10, &[]);
    // Record that the rule file was installed even if sudoers does not include
    // it yet, so `--cleanup` knows to remove the file instead of leaving an
    // inactive /etc/sudoers.d/omarchy-iprotate behind.
    write_rule_sum(ctx);
    if rule_works(ctx) {
        let _ = fs::remove_file(&ctx.cfg.rule_off_file);
        ctx.cfg.say("listo: omarchy-iprotate ya no pide contraseña al rotar");
    } else {
        ctx.cfg.say(
            "aviso: regla instalada pero sudo no la aplica; ¿falta '@includedir /etc/sudoers.d' en /etc/sudoers?",
        );
    }
    Ok(())
}

pub fn remove_sudoers(ctx: &Ctx) -> Res<()> {
    let _ = fs::create_dir_all(&ctx.cfg.state_dir);
    let _ = fs::OpenOptions::new()
        .create(true)
        .write(true)
        .open(&ctx.cfg.rule_off_file);
    let _ = fs::remove_file(&ctx.cfg.rule_sum_file);
    let exists = sudo_run(
        ctx,
        &[
            "test".to_string(),
            "-e".to_string(),
            ctx.cfg.sudoers_file.to_string_lossy().to_string(),
        ],
        true,
    )?;
    if !exists {
        ctx.cfg.say("no hay regla instalada (no se volverá a instalar sola)");
        return Ok(());
    }
    let removed = sudo_run(
        ctx,
        &[
            "rm".to_string(),
            "-f".to_string(),
            ctx.cfg.sudoers_file.to_string_lossy().to_string(),
        ],
        true,
    )?;
    if !removed {
        return app_err(format!("no pude borrar {}", ctx.cfg.sudoers_file.display()));
    }
    ctx.cfg
        .say("regla borrada: omarchy-iprotate vuelve a pedir contraseña (no se volverá a instalar sola)");
    Ok(())
}

fn chrome_system_ok(ctx: &Ctx) -> bool {
    crate::bypass::chrome_system_files_ok(ctx)
}

pub fn sudo_prime(ctx: &mut Ctx) -> Res<()> {
    if euid() == 0 {
        return Ok(());
    }
    if let Ok(r) = run_capture_secs("sudo", &["-n".into(), "true".into()], 8, &[]) {
        if r.success {
            return Ok(());
        }
    }
    let want = if ctx.chrome_want.is_empty() {
        chrome_state_saved(ctx)
    } else {
        ctx.chrome_want.clone()
    };
    let need_files = match ctx.cfg.mode {
        Mode::Off => false,
        Mode::ChromeOn
        | Mode::ChromeOff
        | Mode::AppOn
        | Mode::AppOff
        | Mode::AppToggle
        | Mode::PluginOn
        | Mode::PluginOff
        | Mode::PluginToggle => !chrome_system_ok(ctx),
        Mode::SiteAdd | Mode::SiteRemove | Mode::SitesResume => {
            !crate::sysfiles::system_binary_ok(ctx, &ctx.cfg.watchdog_bin)
        }
        Mode::On => !crate::policy::policy_files_ok(ctx),
        Mode::Rotate => {
            if ctx.chrome_toggle_only {
                if want == "on" {
                    !chrome_system_ok(ctx)
                } else {
                    false
                }
            } else {
                (ctx.cfg.force_v6 && !crate::policy::policy_files_ok(ctx))
                    || (want == "on" && !chrome_system_ok(ctx))
            }
        }
        _ => true,
    };
    if !ctx.need_rule && !need_files {
        let args = vec![
            "nft".to_string(),
            "list".to_string(),
            "table".to_string(),
            "ip".to_string(),
            ctx.cfg.nft_table.clone(),
        ];
        // `sudo -n true` ya falló arriba; no repetir esa prueba.
        if sudo_nopasswd_can(ctx, &args) {
            return Ok(());
        }
    }
    if !isatty(0) {
        return Ok(());
    }
    ctx.cfg
        .say("omarchy-iprotate necesita sudo (bloqueo IPv4, MTU y servicios del sistema):");
    let r = run_inherit("sudo", &["-v".into()], None, &[])?;
    if !r.success {
        ctx.cfg.say("aviso: sin sudo; sigo con lo que se pueda hacer sin él");
    }
    Ok(())
}

pub fn file_is_readable(path: &Path) -> bool {
    fs::metadata(path).is_ok()
}
