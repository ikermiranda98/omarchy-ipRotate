//! Sites that keep using WARP (and therefore rotate) inside Chrome while the
//! rest of the browser leaves through the normal connection.
//!
//! Chrome gets a managed PAC rule that sends only the listed domains to a
//! small SOCKS5 proxy on loopback. The proxy runs as a user service outside
//! `chromebypass.slice` and binds every connection to the WARP interface, so
//! a listed site fails to load rather than leaking the real address when WARP
//! is off. While an address is being changed, new requests wait for it.
//!
//! WebRTC does not follow the proxy, so the same rule keeps it from opening
//! direct connections in the listed sites.

use std::collections::BTreeSet;
use std::fs;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, Shutdown, SocketAddr, SocketAddrV4, TcpListener, TcpStream};
use std::os::unix::io::{AsRawFd, FromRawFd};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::config::{command_exists, is_executable, Config, Ctx};
use crate::sudoers::sudo_can;
use crate::sysfiles::{put_binary_system, same_binary_file, write_user_file};
use crate::util::{
    app_err, euid, isatty, run_capture_secs, same_text_file, write_file_atomic, Error, Res,
};

pub const MAX_SITES: usize = 200;
const MAX_POLICY_INPUT: u64 = 64 * 1024;
const MAX_CONNECTIONS: usize = 512;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(8);
/// How long a request waits for a rotation, or for WARP to come up. Together
/// with the connection itself it stays under the 30 s Chrome gives a proxy.
const HOLD: Duration = Duration::from_secs(20);
const HOLD_AND_CONNECT: Duration = Duration::from_secs(28);
/// A marker older than this is a very long or interrupted rotation: requests
/// are tried at once instead of being held by it.
const HOLD_MARKER_SECS: i64 = 60;
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);

// ------------------------------------------------------------------ domains

fn punycode(label: &str) -> Option<String> {
    let chars: Vec<u32> = label.chars().map(|c| c as u32).collect();
    let mut out: String = label.chars().filter(|c| c.is_ascii()).collect();
    let basic = out.len() as u32;
    let mut handled = basic;
    if basic > 0 {
        out.push('-');
    }
    let (mut n, mut delta, mut bias) = (128u32, 0u32, 72u32);
    while (handled as usize) < chars.len() {
        let next = chars.iter().copied().filter(|c| *c >= n).min()?;
        delta = delta.checked_add((next - n).checked_mul(handled + 1)?)?;
        n = next;
        for &c in &chars {
            if c < n {
                delta = delta.checked_add(1)?;
            }
            if c != n {
                continue;
            }
            let mut q = delta;
            let mut k = 36u32;
            loop {
                let t = if k <= bias { 1 } else { (k - bias).min(26) };
                let digit = if q < t { q } else { t + (q - t) % (36 - t) };
                out.push(if digit < 26 {
                    (b'a' + digit as u8) as char
                } else {
                    (b'0' + (digit - 26) as u8) as char
                });
                if q < t {
                    break;
                }
                q = (q - t) / (36 - t);
                k += 36;
            }
            // Bias adaptation (RFC 3492, 6.1).
            let mut d = if handled == basic { delta / 700 } else { delta / 2 };
            d += d / (handled + 1);
            let mut shift = 0;
            while d > 455 {
                d /= 35;
                shift += 36;
            }
            bias = shift + 36 * d / (d + 38);
            delta = 0;
            handled += 1;
        }
        delta = delta.checked_add(1)?;
        n += 1;
    }
    Some(format!("xn--{}", out))
}

/// Turns whatever the user pasted (`https://www.venice.ai/chat?x=1`,
/// `*.venice.ai`, `Venice.ai:443`) into a bare lowercase domain.
pub fn normalize_domain(raw: &str) -> Option<String> {
    let mut s = raw.trim();
    if let Some(pos) = s.find("://") {
        s = &s[pos + 3..];
    }
    s = s.split(|c| matches!(c, '/' | '?' | '#' | '\\')).next()?;
    if let Some(pos) = s.rfind('@') {
        s = &s[pos + 1..];
    }
    if let Some((host, port)) = s.rsplit_once(':') {
        if !port.chars().all(|c| c.is_ascii_digit()) {
            return None;
        }
        s = host;
    }
    let lower = s.trim_end_matches('.').to_lowercase();
    let mut host = lower.as_str();
    host = host.strip_prefix("*.").unwrap_or(host);
    host = host.strip_prefix('.').unwrap_or(host);
    if let Some(rest) = host.strip_prefix("www.") {
        if rest.contains('.') {
            host = rest;
        }
    }
    let mut labels = Vec::new();
    for label in host.split('.') {
        let label = if label.is_ascii() {
            label.to_string()
        } else if label.chars().all(|c| c.is_alphanumeric() || c == '-') {
            punycode(label)?
        } else {
            return None;
        };
        let ok = !label.is_empty()
            && label.len() <= 63
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
        if !ok {
            return None;
        }
        labels.push(label);
    }
    let last = labels.last()?;
    // A single label is not a public site and a numeric ending is an address.
    if labels.len() < 2 || last.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let out = labels.join(".");
    if out.len() > 253 {
        None
    } else {
        Some(out)
    }
}

/// Splits pasted text into domains; the error is the first invalid piece.
pub fn parse_domains(raw: &str) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = Vec::new();
    for part in raw.split(|c: char| c.is_whitespace() || c == ',' || c == ';') {
        if part.is_empty() {
            continue;
        }
        match normalize_domain(part) {
            Some(d) if !out.contains(&d) => out.push(d),
            Some(_) => {}
            None => return Err(part.to_string()),
        }
    }
    Ok(out)
}

fn covers(site: &str, host: &str) -> bool {
    host == site
        || host
            .strip_suffix(site)
            .map(|rest| rest.ends_with('.'))
            .unwrap_or(false)
}

pub fn host_listed(sites: &[String], host: &str) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    sites.iter().any(|s| covers(s, &host))
}

// -------------------------------------------------------------------- state

pub fn sites_list(ctx: &Ctx) -> Vec<String> {
    read_sites(&ctx.cfg.sites_state_file)
}

/// Paused: the list stays saved, but Chrome gets no rule and no site uses WARP
/// on its own.
pub fn sites_paused(ctx: &Ctx) -> bool {
    ctx.cfg.sites_paused_file.exists()
}

/// The sites Chrome must send through WARP right now.
fn effective(paused: bool, sites: &[String]) -> &[String] {
    if paused {
        &[]
    } else {
        sites
    }
}

fn save_paused(ctx: &Ctx, paused: bool) -> Res<()> {
    let path = &ctx.cfg.sites_paused_file;
    let done = if paused {
        fs::create_dir_all(&ctx.cfg.state_dir)
            .and_then(|_| write_file_atomic(path, b"1\n", 0o600))
    } else {
        match fs::remove_file(path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    };
    done.map_err(|e| Error::Msg(format!("no pude guardar la pausa: {}", e)))
}

fn read_sites(path: &Path) -> Vec<String> {
    let set: BTreeSet<String> = fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter_map(normalize_domain)
        .collect();
    set.into_iter().take(MAX_SITES).collect()
}

fn sites_save(ctx: &Ctx, sites: &[String]) -> Res<()> {
    fs::create_dir_all(&ctx.cfg.state_dir)
        .map_err(|e| format!("no pude crear {}: {}", ctx.cfg.state_dir.display(), e))?;
    let mut content = sites.join("\n");
    if !content.is_empty() {
        content.push('\n');
    }
    write_file_atomic(&ctx.cfg.sites_state_file, content.as_bytes(), 0o600)
        .map_err(|e| format!("no pude guardar los sitios: {}", e))?;
    Ok(())
}

// -------------------------------------------------------------- Chrome rule

fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let n = (chunk[0] as u32) << 16
            | (*chunk.get(1).unwrap_or(&0) as u32) << 8
            | *chunk.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(T[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

pub fn pac_script(sites: &[String], port: u16) -> String {
    format!(
        "function FindProxyForURL(url, host) {{\n  var sites = {};\n  host = host.toLowerCase().replace(/\\.$/, \"\");\n  for (var i = 0; i < sites.length; i++)\n    if (host === sites[i] || dnsDomainIs(host, \".\" + sites[i])) return \"SOCKS5 127.0.0.1:{}\";\n  return \"DIRECT\";\n}}\n",
        json!(sites),
        port
    )
}

pub fn pac_url(sites: &[String], port: u16) -> String {
    format!(
        "data:application/x-ns-proxy-autoconfig;base64,{}",
        base64(pac_script(sites, port).as_bytes())
    )
}

fn policy_content(sites: &[String], port: u16) -> String {
    let value = json!({
        "ProxySettings": { "ProxyMode": "pac_script", "ProxyPacUrl": pac_url(sites, port) },
        "WebRtcIPHandlingUrl": sites
            .iter()
            .map(|s| json!({ "url": format!("[*.]{}", s), "handling": "disable_non_proxied_udp" }))
            .collect::<Vec<_>>()
    });
    format!("{}\n", value)
}

/// Root side of the rule. It is the only thing the passwordless sudo entry
/// allows: it ignores the environment, reads domains from stdin, validates
/// every one and writes (or removes) a single fixed file.
pub fn run_policy_writer(ctx: &Ctx) -> Res<()> {
    let (path, port) = if euid() == 0 {
        (Path::new(SITE_POLICY_FILE).to_path_buf(), SITE_PROXY_PORT)
    } else {
        (ctx.cfg.site_policy_file.clone(), ctx.cfg.site_proxy_port)
    };
    let mut raw = String::new();
    std::io::stdin()
        .take(MAX_POLICY_INPUT)
        .read_to_string(&mut raw)
        .map_err(|e| format!("no pude leer los sitios: {}", e))?;
    let sites = match parse_domains(&raw) {
        Ok(s) if s.len() <= MAX_SITES => s,
        _ => return app_err("lista de sitios inválida"),
    };
    if sites.is_empty() {
        return match fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                app_err(format!("no pude borrar {}: {}", path.display(), e))
            }
            _ => Ok(()),
        };
    }
    if let Some(parent) = path.parent() {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o755)
            .create(parent)
            .map_err(|e| format!("no pude crear {}: {}", parent.display(), e))?;
    }
    write_file_atomic(&path, policy_content(&sites, port).as_bytes(), 0o644)
        .map_err(|e| format!("no pude escribir {}: {}", path.display(), e))?;
    Ok(())
}

pub const SITE_POLICY_FILE: &str = "/etc/opt/chrome/policies/managed/omarchy-iprotate-sites.json";
pub const SITE_PROXY_PORT: u16 = 43127;

fn policy_ok(ctx: &Ctx, sites: &[String]) -> bool {
    if sites.is_empty() {
        !ctx.cfg.site_policy_file.exists()
    } else {
        same_text_file(
            &ctx.cfg.site_policy_file,
            &policy_content(sites, ctx.cfg.site_proxy_port),
        )
    }
}

fn write_policy(ctx: &Ctx, sites: &[String]) -> Res<bool> {
    if policy_ok(ctx, sites) {
        return Ok(true);
    }
    let args = vec![
        ctx.cfg.watchdog_bin.to_string_lossy().to_string(),
        "--write-site-policy".to_string(),
    ];
    let mut cmd = if euid() == 0 {
        let mut c = Command::new(&args[0]);
        c.arg(&args[1]);
        c
    } else {
        let mut c = Command::new("sudo");
        if !isatty(0) {
            if !sudo_can(ctx, &args) {
                return Ok(false);
            }
            c.arg("-n");
        }
        c.args(&args);
        c
    };
    let mut child = match cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(c) => c,
        Err(_) => return Ok(false),
    };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(sites.join("\n").as_bytes());
    }
    let ok = child.wait().map(|s| s.success()).unwrap_or(false);
    Ok(ok && policy_ok(ctx, sites))
}

// ------------------------------------------------------------ proxy service

fn unit_content(ctx: &Ctx) -> String {
    format!(
        "[Unit]\nDescription=ipRotate: listed Chrome sites through WARP\n\n[Service]\nExecStart={} --site-proxy\nSlice=app.slice\nRestart=always\nRestartSec=2\nNoNewPrivileges=yes\n\n[Install]\nWantedBy=default.target\n",
        ctx.cfg.watchdog_bin.display()
    )
}

fn systemctl_user(args: &[&str]) -> Res<bool> {
    let mut full = vec!["--user".to_string()];
    full.extend(args.iter().map(|s| s.to_string()));
    Ok(run_capture_secs("systemctl", &full, 15, &[])?.success)
}

/// True when our own proxy answers on the loopback port.
pub fn proxy_alive(port: u16) -> bool {
    let addr = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port));
    let mut s = match TcpStream::connect_timeout(&addr, Duration::from_millis(250)) {
        Ok(s) => s,
        Err(_) => return false,
    };
    let _ = s.set_read_timeout(Some(Duration::from_millis(500)));
    let mut reply = [0u8; 2];
    s.write_all(&[5, 1, 0]).is_ok() && s.read_exact(&mut reply).is_ok() && reply == [5, 0]
}

fn start_proxy(ctx: &mut Ctx, restart: bool) -> Res<bool> {
    let unit = ctx.cfg.site_proxy_unit.clone();
    let path = ctx.cfg.plugin_unit_dir.join(&unit);
    let content = unit_content(ctx);
    let changed = write_user_file(ctx, &path, &content, 0o644)?;
    if changed {
        systemctl_user(&["daemon-reload"])?;
    }
    if !systemctl_user(&["enable", "--now", &unit])? {
        return Ok(false);
    }
    if changed || restart {
        systemctl_user(&["restart", &unit])?;
    }
    for _ in 0..20 {
        if proxy_alive(ctx.cfg.site_proxy_port) {
            return Ok(true);
        }
        crate::util::sleep_ms(100)?;
    }
    Ok(false)
}

fn stop_proxy(ctx: &Ctx) -> Res<bool> {
    let unit = &ctx.cfg.site_proxy_unit;
    let path = ctx.cfg.plugin_unit_dir.join(unit);
    if fs::symlink_metadata(&path).is_err() {
        return Ok(true);
    }
    let stopped = systemctl_user(&["disable", "--now", unit])?;
    let _ = fs::remove_file(&path);
    systemctl_user(&["daemon-reload"])?;
    Ok(stopped && !path.exists())
}

/// Makes the system match `sites`. The proxy is up before Chrome is pointed
/// at it and goes away only after Chrome stops using it.
fn apply(ctx: &mut Ctx, sites: &[String]) -> Res<()> {
    if sites.is_empty() {
        if !write_policy(ctx, sites)? {
            return app_err("sites-needs-setup");
        }
        stop_proxy(ctx)?;
        return Ok(());
    }
    let bin = ctx.cfg.watchdog_bin.clone();
    let mut fresh = false;
    if !same_binary_file(&bin) {
        fresh = match put_binary_system(ctx, &bin, 0o755) {
            Ok(changed) => changed,
            Err(Error::Interrupt(s)) => return Err(Error::Interrupt(s)),
            Err(Error::Msg(_)) => return app_err("sites-needs-setup"),
        };
    }
    if !start_proxy(ctx, fresh)? {
        return app_err("sites-proxy-failed");
    }
    if !write_policy(ctx, sites)? {
        return app_err("sites-needs-setup");
    }
    Ok(())
}

fn commit(ctx: &mut Ctx, before: Vec<String>, after: Vec<String>) -> Res<()> {
    // The proxy only serves saved sites, so save first and undo on failure.
    sites_save(ctx, &after)?;
    let paused = sites_paused(ctx);
    if let Err(e) = apply(ctx, effective(paused, &after)) {
        sites_save(ctx, &before)?;
        if before.is_empty() {
            let _ = stop_proxy(ctx);
        }
        return Err(e);
    }
    Ok(())
}

pub fn sites_add(ctx: &mut Ctx, raw: &str) -> Res<Vec<String>> {
    let new = match parse_domains(raw) {
        Ok(v) if !v.is_empty() => v,
        _ => return app_err("site-invalid"),
    };
    let before = sites_list(ctx);
    let mut set: BTreeSet<String> = before.iter().cloned().collect();
    set.extend(new.iter().cloned());
    if set.len() > MAX_SITES {
        return app_err("sites-too-many");
    }
    commit(ctx, before, set.into_iter().collect())?;
    Ok(new)
}

pub fn sites_remove(ctx: &mut Ctx, raw: &str) -> Res<()> {
    let domain = match normalize_domain(raw) {
        Some(d) => d,
        None => return app_err("site-invalid"),
    };
    let before = sites_list(ctx);
    let after = before.iter().filter(|s| **s != domain).cloned().collect();
    commit(ctx, before, after)?;
    crate::site_icons::forget(ctx, &domain);
    Ok(())
}

/// Stops applying the list, or applies it again, without changing it.
pub fn sites_set_paused(ctx: &mut Ctx, paused: bool) -> Res<()> {
    let before = sites_paused(ctx);
    let sites = sites_list(ctx);
    save_paused(ctx, paused)?;
    if let Err(e) = apply(ctx, effective(paused, &sites)) {
        save_paused(ctx, before)?;
        if before {
            let _ = stop_proxy(ctx);
        }
        return Err(e);
    }
    Ok(())
}

/// Re-applies the saved list, e.g. after an update installed a new binary.
pub fn sites_reapply(ctx: &mut Ctx) -> Res<()> {
    let sites = sites_list(ctx);
    if sites.is_empty() || sites_paused(ctx) {
        return Ok(());
    }
    apply(ctx, &sites)?;
    // The running service still executes the replaced binary.
    if !start_proxy(ctx, true)? {
        return app_err("sites-proxy-failed");
    }
    Ok(())
}

/// Removes the Chrome rule and the service. Keeps the saved list.
pub fn sites_cleanup(ctx: &Ctx) -> Res<bool> {
    let rule_gone = policy_ok(ctx, &[])
        || (is_executable(&ctx.cfg.watchdog_bin) && write_policy(ctx, &[])?)
        || crate::sudoers::sudo_run(
            ctx,
            &[
                "rm".into(),
                "-f".into(),
                ctx.cfg.site_policy_file.to_string_lossy().to_string(),
            ],
            true,
        )?;
    let stopped = !command_exists("systemctl") || stop_proxy(ctx)?;
    Ok(rule_gone && stopped)
}

/// What the panel shows: the list and whether it is really in force.
pub fn sites_json(ctx: &Ctx) -> Value {
    let sites = sites_list(ctx);
    let paused = sites_paused(ctx);
    let state = if sites.is_empty() {
        "empty"
    } else if !policy_ok(ctx, effective(paused, &sites)) {
        "rule-missing"
    } else if paused {
        "paused"
    } else if !proxy_alive(ctx.cfg.site_proxy_port) {
        "proxy-down"
    } else {
        "ok"
    };
    let icons = crate::site_icons::icons_json(ctx, &sites);
    json!({ "items": sites, "state": state, "paused": paused, "icons": icons })
}

// -------------------------------------------------------------------- proxy

/// Identity of the current egress, see `egress_epoch`.
type Epoch = (String, String);
/// Open connections: id, egress they were opened through, and both ends.
type Registry = Arc<Mutex<Vec<(u64, Epoch, TcpStream, TcpStream)>>>;

fn warp_iface(configured: &str) -> String {
    if !configured.is_empty() {
        return configured.to_string();
    }
    if let Ok(rd) = fs::read_dir("/sys/class/net") {
        for ent in rd.flatten() {
            let name = ent.file_name().to_string_lossy().to_string();
            if name.to_lowercase().contains("cloudflarewarp") {
                return name;
            }
        }
    }
    "CloudflareWARP".to_string()
}

/// Connects through `iface` only. There is deliberately no unbound fallback.
fn connect_bound(addr: &SocketAddr, iface: &str, timeout: Duration) -> std::io::Result<TcpStream> {
    let last = std::io::Error::last_os_error;
    let family = if addr.is_ipv6() { libc::AF_INET6 } else { libc::AF_INET };
    let fd = unsafe {
        libc::socket(
            family,
            libc::SOCK_STREAM | libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK,
            0,
        )
    };
    if fd < 0 {
        return Err(last());
    }
    // Owns the descriptor from here on, so every early return closes it.
    let stream = unsafe { TcpStream::from_raw_fd(fd) };
    let r = unsafe {
        libc::setsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_BINDTODEVICE,
            iface.as_ptr() as *const libc::c_void,
            iface.len() as libc::socklen_t,
        )
    };
    if r != 0 {
        return Err(last());
    }
    let r = match addr {
        SocketAddr::V4(a) => {
            let mut sa: libc::sockaddr_in = unsafe { std::mem::zeroed() };
            sa.sin_family = libc::AF_INET as libc::sa_family_t;
            sa.sin_port = a.port().to_be();
            sa.sin_addr.s_addr = u32::from_ne_bytes(a.ip().octets());
            unsafe {
                libc::connect(
                    fd,
                    &sa as *const _ as *const libc::sockaddr,
                    std::mem::size_of_val(&sa) as libc::socklen_t,
                )
            }
        }
        SocketAddr::V6(a) => {
            let mut sa: libc::sockaddr_in6 = unsafe { std::mem::zeroed() };
            sa.sin6_family = libc::AF_INET6 as libc::sa_family_t;
            sa.sin6_port = a.port().to_be();
            sa.sin6_addr.s6_addr = a.ip().octets();
            unsafe {
                libc::connect(
                    fd,
                    &sa as *const _ as *const libc::sockaddr,
                    std::mem::size_of_val(&sa) as libc::socklen_t,
                )
            }
        }
    };
    if r != 0 {
        let err = last();
        if err.raw_os_error() != Some(libc::EINPROGRESS) {
            return Err(err);
        }
        let mut pfd = libc::pollfd { fd, events: libc::POLLOUT, revents: 0 };
        match unsafe { libc::poll(&mut pfd, 1, timeout.as_millis() as libc::c_int) } {
            0 => return Err(std::io::ErrorKind::TimedOut.into()),
            n if n < 0 => return Err(last()),
            _ => {}
        }
        if let Some(e) = stream.take_error()? {
            return Err(e);
        }
    }
    stream.set_nonblocking(false)?;
    let _ = stream.set_nodelay(true);
    let on: libc::c_int = 1;
    unsafe {
        libc::setsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_KEEPALIVE,
            &on as *const _ as *const libc::c_void,
            std::mem::size_of_val(&on) as libc::socklen_t,
        );
    }
    Ok(stream)
}

fn socks_reply(client: &mut TcpStream, code: u8) -> std::io::Result<()> {
    client.write_all(&[5, code, 0, 1, 0, 0, 0, 0, 0, 0])
}

/// SOCKS5 handshake; only named, listed hosts are accepted.
fn socks_target(client: &mut TcpStream, sites_file: &Path) -> std::io::Result<Option<(String, u16)>> {
    let mut head = [0u8; 2];
    client.read_exact(&mut head)?;
    if head[0] != 5 {
        return Ok(None);
    }
    let mut methods = vec![0u8; head[1] as usize];
    client.read_exact(&mut methods)?;
    if !methods.contains(&0) {
        client.write_all(&[5, 0xff])?;
        return Ok(None);
    }
    client.write_all(&[5, 0])?;
    let mut req = [0u8; 4];
    client.read_exact(&mut req)?;
    if req[1] != 1 {
        socks_reply(client, 7)?;
        return Ok(None);
    }
    if req[3] != 3 {
        // Raw addresses cannot be matched against the list.
        socks_reply(client, 2)?;
        return Ok(None);
    }
    let mut len = [0u8; 1];
    client.read_exact(&mut len)?;
    let mut name = vec![0u8; len[0] as usize];
    client.read_exact(&mut name)?;
    let mut port = [0u8; 2];
    client.read_exact(&mut port)?;
    let host = String::from_utf8_lossy(&name).to_string();
    if !host_listed(&read_sites(sites_file), &host) {
        socks_reply(client, 2)?;
        return Ok(None);
    }
    Ok(Some((host, u16::from_be_bytes(port))))
}

/// Opens the connection for a listed site. If the address is being changed or
/// WARP is still coming up, it waits for that instead of failing at once.
fn open_remote(ctx: &Ctx, host: &str, port: u16) -> Option<(TcpStream, Epoch)> {
    use std::net::ToSocketAddrs;
    let start = Instant::now();
    let rotating = || crate::history::rotating_for(ctx).is_some_and(|s| s < HOLD_MARKER_SECS);
    loop {
        while rotating() && start.elapsed() < HOLD {
            std::thread::sleep(Duration::from_millis(150));
        }
        // Read before connecting: if the egress changes meanwhile, the
        // connection counts as old and is closed.
        let epoch = egress_epoch(&ctx.cfg);
        let iface = warp_iface(&ctx.cfg.warp_if);
        let iface_up = || Path::new("/sys/class/net").join(&iface).exists();
        let direct = direct_allowed(
            chrome_included(&ctx.cfg),
            iface_up(),
            crate::history::rotating_active(ctx),
            warp_service_off,
        );
        let mut addrs: Vec<SocketAddr> = (host, port)
            .to_socket_addrs()
            .map(|it| it.collect())
            .unwrap_or_default();
        // The tunnel normally rejects IPv4, so IPv6 goes first there; a normal
        // connection is likelier to have working IPv4.
        addrs.sort_by_key(|a| a.is_ipv6() == direct);
        for a in addrs.iter().take(4) {
            let left = HOLD_AND_CONNECT.saturating_sub(start.elapsed()).min(CONNECT_TIMEOUT);
            if left.is_zero() {
                return None;
            }
            let conn = if direct {
                TcpStream::connect_timeout(a, left)
            } else {
                connect_bound(a, &iface, left)
            };
            if let Ok(c) = conn {
                return Some((c, epoch));
            }
        }
        // Trying again only makes sense if the tunnel is changing: a site that
        // is down, or WARP switched off, fails right away.
        let changing =
            rotating() || egress_epoch(&ctx.cfg) != epoch || (!iface_up() && !warp_service_off());
        if direct || !changing || start.elapsed() >= HOLD {
            return None;
        }
        std::thread::sleep(Duration::from_millis(400));
    }
}

fn serve(
    mut client: TcpStream,
    id: u64,
    ctx: &Ctx,
    registry: &Registry,
) -> std::io::Result<()> {
    client.set_read_timeout(Some(HANDSHAKE_TIMEOUT))?;
    client.set_write_timeout(Some(HANDSHAKE_TIMEOUT))?;
    let (host, port) = match socks_target(&mut client, &ctx.cfg.sites_state_file)? {
        Some(t) => t,
        None => return Ok(()),
    };
    let (remote, epoch) = match open_remote(ctx, &host, port) {
        Some(r) => r,
        None => return socks_reply(&mut client, 4),
    };
    socks_reply(&mut client, 0)?;
    client.set_read_timeout(None)?;
    client.set_write_timeout(None)?;
    let _ = client.set_nodelay(true);

    if let Ok(mut reg) = registry.lock() {
        reg.push((id, epoch, client.try_clone()?, remote.try_clone()?));
    }
    let (mut c_read, mut r_write) = (client.try_clone()?, remote.try_clone()?);
    let up = std::thread::Builder::new()
        .stack_size(128 * 1024)
        .spawn(move || {
            let _ = std::io::copy(&mut c_read, &mut r_write);
            let _ = r_write.shutdown(Shutdown::Write);
        });
    let (mut r_read, mut c_write) = (remote, client);
    if up.is_ok() {
        let _ = std::io::copy(&mut r_read, &mut c_write);
    }
    // The site closed (or failed): nothing left to send either way.
    let _ = c_write.shutdown(Shutdown::Both);
    let _ = r_read.shutdown(Shutdown::Both);
    if let Ok(handle) = up {
        let _ = handle.join();
    }
    Ok(())
}

/// Identifies the current egress: it changes when a rotation finishes or the
/// tunnel interface is recreated.
fn egress_epoch(cfg: &Config) -> Epoch {
    let index = fs::read_to_string(format!(
        "/sys/class/net/{}/ifindex",
        warp_iface(&cfg.warp_if)
    ))
    // Without WARP, connections may be direct while Chrome is not excluded, so
    // excluding it must close them too.
    .unwrap_or_else(|_| format!("none {}", chrome_included(cfg)));
    (fs::read_to_string(&cfg.last_file).unwrap_or_default(), index)
}

/// Chrome is known to be in its normal position (not excluded). Anything
/// unclear counts as excluded.
fn chrome_included(cfg: &Config) -> bool {
    fs::read_to_string(&cfg.chrome_state_file)
        .map(|t| t.trim() == "off")
        .unwrap_or(false)
}

/// systemd itself says WARP is stopped. Failing to ask is not an answer.
fn warp_service_off() -> bool {
    let args = ["is-active".to_string(), "warp-svc".to_string()];
    crate::util::run_capture_secs("systemctl", &args, 5, &[])
        .map(|r| matches!(r.stdout.trim(), "inactive" | "failed"))
        .unwrap_or(false)
}

/// Not excluded and WARP switched off: Chrome behaves like any other app and
/// uses the normal connection. A tunnel that is merely down (rotating,
/// reconnecting) does not count: listed sites wait for it.
fn direct_allowed(included: bool, iface_up: bool, rotating: bool, service_off: impl Fn() -> bool) -> bool {
    included && !iface_up && !rotating && service_off()
}

pub fn run_site_proxy(ctx: &Ctx) -> Res<()> {
    let addr = SocketAddrV4::new(Ipv4Addr::LOCALHOST, ctx.cfg.site_proxy_port);
    let listener =
        TcpListener::bind(addr).map_err(|e| format!("no pude escuchar en {}: {}", addr, e))?;
    let registry: Registry = Arc::new(Mutex::new(Vec::new()));
    let shared = Arc::new(Ctx::new(ctx.cfg.clone()));

    // Connections opened before a rotation would keep hanging on the old IP.
    // Closing them makes Chrome reconnect through the new one right away.
    {
        let registry = registry.clone();
        let shared = shared.clone();
        std::thread::spawn(move || {
            loop {
                std::thread::sleep(Duration::from_millis(300));
                let now = egress_epoch(&shared.cfg);
                if let Ok(reg) = registry.lock() {
                    for (_, _, a, b) in reg.iter().filter(|(_, epoch, ..)| *epoch != now) {
                        let _ = a.shutdown(Shutdown::Both);
                        let _ = b.shutdown(Shutdown::Both);
                    }
                }
            }
        });
    }

    let next_id = AtomicU64::new(0);
    let active = Arc::new(AtomicU64::new(0));
    let warned = AtomicBool::new(false);
    for client in listener.incoming() {
        let client = match client {
            Ok(c) => c,
            Err(_) => {
                std::thread::sleep(Duration::from_millis(50));
                continue;
            }
        };
        if active.load(Ordering::Relaxed) >= MAX_CONNECTIONS as u64 {
            if !warned.swap(true, Ordering::Relaxed) {
                eprintln!("aviso: demasiadas conexiones simultáneas");
            }
            continue;
        }
        let id = next_id.fetch_add(1, Ordering::Relaxed);
        let shared = shared.clone();
        let (registry, active_t) = (registry.clone(), active.clone());
        active.fetch_add(1, Ordering::Relaxed);
        let spawned = std::thread::Builder::new()
            .stack_size(256 * 1024)
            .spawn(move || {
                let _ = serve(client, id, &shared, &registry);
                if let Ok(mut reg) = registry.lock() {
                    reg.retain(|(i, ..)| *i != id);
                }
                active_t.fetch_sub(1, Ordering::Relaxed);
            });
        if spawned.is_err() {
            active.fetch_sub(1, Ordering::Relaxed);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn goes_direct_only_when_warp_is_off_and_chrome_is_not_excluded() {
        assert!(direct_allowed(true, false, false, || true));
        assert!(!direct_allowed(false, false, false, || true));
        assert!(!direct_allowed(true, true, false, || true));
        assert!(!direct_allowed(true, false, true, || true));
        assert!(!direct_allowed(true, false, false, || false));
    }

    #[test]
    fn pausing_applies_nothing_but_keeps_the_list() {
        let list = vec!["venice.ai".to_string()];
        assert!(effective(true, &list).is_empty());
        assert_eq!(effective(false, &list), &list[..]);
    }

    #[test]
    fn normalizes_what_people_paste() {
        for raw in [
            "venice.ai",
            "https://venice.ai/chat/abc?x=1#y",
            "HTTPS://WWW.Venice.AI:443/",
            "*.venice.ai",
            " user:pw@venice.ai. ",
        ] {
            assert_eq!(normalize_domain(raw).as_deref(), Some("venice.ai"), "{}", raw);
        }
        assert_eq!(normalize_domain("api.venice.ai").as_deref(), Some("api.venice.ai"));
        assert_eq!(normalize_domain("www.es").as_deref(), Some("www.es"));
        assert_eq!(normalize_domain("españa.es").as_deref(), Some("xn--espaa-rta.es"));
        assert_eq!(normalize_domain("bücher.example").as_deref(), Some("xn--bcher-kva.example"));
    }

    #[test]
    fn rejects_non_sites() {
        for raw in [
            "", "localhost", "1.2.3.4", "[::1]", "a b", "foo\"];alert(1)//.com", "-a.com", "a..com",
            "com", "exa_mple.com", "file:///etc/passwd", "javascript:alert(1)",
        ] {
            assert_eq!(normalize_domain(raw), None, "{}", raw);
        }
    }

    #[test]
    fn parses_lists() {
        assert_eq!(
            parse_domains("venice.ai, https://a.com/x\nvenice.ai").unwrap(),
            vec!["venice.ai", "a.com"]
        );
        assert_eq!(parse_domains("venice.ai nope").unwrap_err(), "nope");
    }

    #[test]
    fn matches_only_the_domain_and_its_subdomains() {
        let sites = vec!["venice.ai".to_string()];
        assert!(host_listed(&sites, "venice.ai"));
        assert!(host_listed(&sites, "API.Venice.ai."));
        assert!(!host_listed(&sites, "notvenice.ai"));
        assert!(!host_listed(&sites, "venice.ai.evil.com"));
        assert!(!host_listed(&sites, "hdfull.love"));
    }

    #[test]
    fn never_connects_without_the_warp_interface() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        assert!(connect_bound(&addr, "nowarp0", CONNECT_TIMEOUT).is_err());
    }

    #[test]
    fn rule_covers_webrtc_only_in_the_listed_sites() {
        let v: Value = serde_json::from_str(&policy_content(&["venice.ai".to_string()], 1)).unwrap();
        assert_eq!(
            v["WebRtcIPHandlingUrl"],
            json!([{ "url": "[*.]venice.ai", "handling": "disable_non_proxied_udp" }])
        );
        assert!(v.get("WebRtcIPHandling").is_none());
        assert_eq!(v["ProxySettings"]["ProxyMode"], "pac_script");
    }

    #[test]
    fn encodes_base64() {
        assert_eq!(base64(b"M"), "TQ==");
        assert_eq!(base64(b"Ma"), "TWE=");
        assert_eq!(base64(b"Man"), "TWFu");
    }
}
