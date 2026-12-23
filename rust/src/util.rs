use std::ffi::CString;
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicI32, Ordering};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone)]
pub enum Error {
    Msg(String),
    Interrupt(i32),
}

pub type Res<T> = Result<T, Error>;

impl From<String> for Error {
    fn from(v: String) -> Self {
        Error::Msg(v)
    }
}
impl From<&str> for Error {
    fn from(v: &str) -> Self {
        Error::Msg(v.to_string())
    }
}

pub fn app_err<T>(msg: impl Into<String>) -> Res<T> {
    Err(Error::Msg(msg.into()))
}

static INTERRUPTED: AtomicI32 = AtomicI32::new(0);

extern "C" fn signal_handler(sig: libc::c_int) {
    INTERRUPTED.store(sig, Ordering::SeqCst);
}

pub fn init_signals() {
    unsafe {
        libc::signal(libc::SIGINT, signal_handler as *const () as libc::sighandler_t);
        libc::signal(libc::SIGTERM, signal_handler as *const () as libc::sighandler_t);
    }
}

pub fn interrupt_signal() -> i32 {
    INTERRUPTED.load(Ordering::SeqCst)
}

pub fn check_interrupt() -> Res<()> {
    let sig = INTERRUPTED.load(Ordering::SeqCst);
    if sig != 0 {
        Err(Error::Interrupt(sig))
    } else {
        Ok(())
    }
}

pub fn sleep_ms(ms: u64) -> Res<()> {
    let mut left = ms as i128;
    while left > 0 {
        check_interrupt()?;
        let step = left.min(50) as u64;
        thread::sleep(Duration::from_millis(step));
        left -= step as i128;
    }
    check_interrupt()
}

pub fn sleep_ms_uninterruptible(ms: u64) {
    thread::sleep(Duration::from_millis(ms));
}

pub fn euid() -> u32 {
    unsafe { libc::geteuid() }
}

pub fn isatty(fd: i32) -> bool {
    unsafe { libc::isatty(fd) == 1 }
}

pub fn now_epoch() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub fn now_nanos_for_url() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

fn parse_datetime_parts(s: &str) -> Option<(i32, i32, i32, i32, i32, i32)> {
    let b = s.as_bytes();
    if b.len() < 19 {
        return None;
    }
    let num = |a: usize, z: usize| -> Option<i32> { s.get(a..z)?.parse::<i32>().ok() };
    Some((
        num(0, 4)?,
        num(5, 7)?,
        num(8, 10)?,
        num(11, 13)?,
        num(14, 16)?,
        num(17, 19)?,
    ))
}

pub fn format_local_datetime(epoch: i64) -> String {
    unsafe {
        let mut t = epoch as libc::time_t;
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&mut t, &mut tm).is_null() {
            return String::new();
        }
        let mut buf = [0u8; 64];
        let fmt = b"%Y-%m-%d %H:%M:%S\0";
        let n = libc::strftime(buf.as_mut_ptr() as *mut libc::c_char, buf.len(), fmt.as_ptr() as *const libc::c_char, &tm);
        if n == 0 {
            return String::new();
        }
        String::from_utf8_lossy(&buf[..n]).to_string()
    }
}

pub fn local_time_now() -> String {
    format_local_datetime(now_epoch())
}

pub fn parse_local_datetime(s: &str) -> Option<i64> {
    let (y, mo, d, h, mi, se) = parse_datetime_parts(s)?;
    unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        tm.tm_year = y - 1900;
        tm.tm_mon = mo - 1;
        tm.tm_mday = d;
        tm.tm_hour = h;
        tm.tm_min = mi;
        tm.tm_sec = se;
        tm.tm_isdst = -1;
        let t = libc::mktime(&mut tm);
        if t == -1 {
            None
        } else {
            Some(t as i64)
        }
    }
}

#[derive(Debug, Default)]
pub struct RunResult {
    pub success: bool,
    pub code: Option<i32>,
    pub signal: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub timed_out: bool,
    pub spawn_error: Option<String>,
}

impl RunResult {
    pub fn combined(&self) -> String {
        if self.stderr.is_empty() {
            self.stdout.clone()
        } else if self.stdout.is_empty() {
            self.stderr.clone()
        } else {
            format!("{}{}", self.stdout, self.stderr)
        }
    }
}

fn drain_pipe<R: Read + Send + 'static>(mut r: R) -> thread::JoinHandle<Vec<u8>> {
    thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = r.read_to_end(&mut buf);
        buf
    })
}

fn wait_child(
    child: &mut Child,
    timeout: Option<Duration>,
    out_handle: Option<thread::JoinHandle<Vec<u8>>>,
    err_handle: Option<thread::JoinHandle<Vec<u8>>>,
) -> Res<RunResult> {
    let start = Instant::now();
    let mut timed_out = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break Some(st),
            Ok(None) => {
                let sig = INTERRUPTED.load(Ordering::SeqCst);
                if sig != 0 {
                    let _ = child.kill();
                    let _ = child.wait();
                    if let Some(h) = out_handle {
                        let _ = h.join();
                    }
                    if let Some(h) = err_handle {
                        let _ = h.join();
                    }
                    return Err(Error::Interrupt(sig));
                }
                if let Some(t) = timeout {
                    if start.elapsed() >= t {
                        timed_out = true;
                        let _ = child.kill();
                        let _ = child.wait();
                        break None;
                    }
                }
                thread::sleep(Duration::from_millis(2));
            }
            Err(_) => break None,
        }
    };
    let stdout = out_handle.and_then(|h| h.join().ok()).unwrap_or_default();
    let stderr = err_handle.and_then(|h| h.join().ok()).unwrap_or_default();
    Ok(RunResult {
        success: status.map(|s| s.success()).unwrap_or(false),
        code: status.and_then(|s| s.code().or_else(|| s.signal().map(|sig| 128 + sig))),
        signal: status.and_then(|s| s.signal()),
        stdout: String::from_utf8_lossy(&stdout).to_string(),
        stderr: String::from_utf8_lossy(&stderr).to_string(),
        timed_out,
        spawn_error: None,
    })
}

pub fn run_capture(
    program: &str,
    args: &[String],
    timeout: Duration,
    envs: &[(&str, &str)],
) -> Res<RunResult> {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (k, v) in envs {
        cmd.env(k, v);
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            return Ok(RunResult {
                success: false,
                code: None,
                signal: None,
                stdout: String::new(),
                stderr: String::new(),
                timed_out: false,
                spawn_error: Some(e.to_string()),
            })
        }
    };
    let out_handle = child.stdout.take().map(drain_pipe);
    let err_handle = child.stderr.take().map(drain_pipe);
    wait_child(&mut child, Some(timeout), out_handle, err_handle)
}

pub fn run_capture_secs(program: &str, args: &[String], timeout_secs: u64, envs: &[(&str, &str)]) -> Res<RunResult> {
    run_capture(program, args, Duration::from_secs(timeout_secs), envs)
}

pub fn run_inherit(
    program: &str,
    args: &[String],
    timeout: Option<Duration>,
    envs: &[(&str, &str)],
) -> Res<RunResult> {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit());
    for (k, v) in envs {
        cmd.env(k, v);
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            return Ok(RunResult {
                success: false,
                code: None,
                signal: None,
                stdout: String::new(),
                stderr: String::new(),
                timed_out: false,
                spawn_error: Some(e.to_string()),
            })
        }
    };
    wait_child(&mut child, timeout, None, None)
}

pub fn clean_text(value: &str, limit: usize) -> String {
    let mut cleaned = String::new();
    for ch in value.chars() {
        let code = ch as u32;
        if ch == '\r' || ch == '\n' || ch == '\t' {
            cleaned.push(' ');
        } else if code < 32 || code == 127 {
            continue;
        } else {
            cleaned.push(ch);
        }
    }
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    collapsed.chars().take(limit).collect()
}

pub fn valid_app_id(value: &str) -> bool {
    if value.is_empty() || value.chars().count() > 255 || !value.ends_with(".desktop") {
        return false;
    }
    if value != value.trim() {
        return false;
    }
    if value.chars().any(|c| matches!(c, '/' | '\\' | '\0' | '\r' | '\n')) {
        return false;
    }
    true
}

pub fn valid_plugin_id(value: &str) -> bool {
    if value.is_empty() || value.len() > 128 {
        return false;
    }
    let mut chars = value.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphanumeric() => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

pub fn clean_icon(value: &str) -> String {
    if value.is_empty() || value.chars().count() > 256 {
        return String::new();
    }
    if value.chars().any(|c| (c as u32) < 32 || c as u32 == 127) {
        return String::new();
    }
    if !value
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '+' | '@' | ':' | '/' | '-'))
    {
        return String::new();
    }
    value.to_string()
}

pub fn clean_browser(value: &str) -> String {
    let v = value.trim().to_ascii_lowercase();
    if v.is_empty() || v.chars().count() > 40 {
        return String::new();
    }
    if !v
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    {
        return String::new();
    }
    if !v.chars().next().map(|c| c.is_ascii_lowercase() || c.is_ascii_digit()).unwrap_or(false) {
        return String::new();
    }
    v
}

pub fn valid_ip6(value: &str) -> bool {
    value.contains(':')
        && value
            .chars()
            .all(|c| c.is_ascii_hexdigit() || c == '.' || c == ':')
}

pub fn fnv1a64(data: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in data {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

pub fn read_trim(path: &Path) -> String {
    fs::read_to_string(path).map(|s| s.trim().to_string()).unwrap_or_default()
}

pub fn read_to_string_lossy(path: &Path) -> Option<String> {
    fs::read(path).ok().map(|b| String::from_utf8_lossy(&b).to_string())
}

pub fn file_exists(path: &Path) -> bool {
    fs::metadata(path).is_ok()
}

pub fn same_text_file(path: &Path, content: &str) -> bool {
    match fs::read_to_string(path) {
        Ok(existing) => {
            existing.trim_end_matches('\n') == content.trim_end_matches('\n')
        }
        Err(_) => false,
    }
}

pub fn write_file_atomic(path: &Path, bytes: &[u8], mode: u32) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    let tmp = write_private_temp(path, bytes)?;
    let res = (|| -> std::io::Result<()> {
        fs::set_permissions(&tmp, fs::Permissions::from_mode(mode))?;
        fs::rename(&tmp, path)?;
        Ok(())
    })();
    if res.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    res
}

fn write_private_temp(path: &Path, bytes: &[u8]) -> std::io::Result<std::path::PathBuf> {
    let file_name = path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "tmp".to_string());
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let mut last_err = None;
    for attempt in 0..100u32 {
        let unique = format!(
            ".{}.{}.{}.{}.tmp",
            file_name,
            std::process::id(),
            now,
            attempt
        );
        let tmp = path.with_file_name(unique);
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)
        {
            Ok(mut f) => {
                if let Err(e) = f.write_all(bytes).and_then(|_| f.sync_all()) {
                    let _ = fs::remove_file(&tmp);
                    return Err(e);
                }
                return Ok(tmp);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                last_err = Some(e);
                continue;
            }
            Err(e) => return Err(e),
        }
    }
    Err(last_err.unwrap_or_else(|| std::io::Error::new(std::io::ErrorKind::Other, "could not create temp file")))
}

pub fn copy_times(src: &Path, dst: &Path) -> std::io::Result<()> {
    let meta = fs::metadata(src)?;
    let times = [
        libc::timespec {
            tv_sec: meta.atime() as libc::time_t,
            tv_nsec: meta.atime_nsec() as libc::c_long,
        },
        libc::timespec {
            tv_sec: meta.mtime() as libc::time_t,
            tv_nsec: meta.mtime_nsec() as libc::c_long,
        },
    ];
    let c = CString::new(dst.as_os_str().as_bytes())
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::Other, "invalid path"))?;
    let rc = unsafe {
        libc::utimensat(
            libc::AT_FDCWD,
            c.as_ptr(),
            times.as_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        )
    };
    if rc == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

pub fn copy_file_atomic(src: &Path, dst: &Path, mode: Option<u32>) -> std::io::Result<()> {
    let bytes = fs::read(src)?;
    if let Some(m) = mode {
        write_file_atomic(dst, &bytes, m)
    } else {
        if let Some(parent) = dst.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }
        let tmp = write_private_temp(dst, &bytes)?;
        let res = (|| -> std::io::Result<()> {
            let src_meta = fs::metadata(src)?;
            fs::set_permissions(&tmp, src_meta.permissions())?;
            let _ = copy_times(src, &tmp);
            fs::rename(&tmp, dst)?;
            Ok(())
        })();
        if res.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        res
    }
}

pub fn tr_newlines_space(s: &str) -> String {
    s.replace('\n', " ")
}

pub fn shell_split_first(s: &str) -> (String, String) {
    let trimmed = s.trim_start();
    let mut it = trimmed.splitn(2, char::is_whitespace);
    let first = it.next().unwrap_or("").to_string();
    let rest = it.next().unwrap_or("").trim_start().to_string();
    (first, rest)
}

pub fn chars_limit(s: &str, limit: usize) -> String {
    s.chars().take(limit).collect()
}
