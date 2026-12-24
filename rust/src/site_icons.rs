//! Icons for the Chrome site list, taken from each site itself.
//!
//! Downloads are bound to the WARP interface: they never use the normal
//! address, cannot reach the local network and involve no third-party icon
//! service. Only common bitmap formats are kept.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Map, Value};

use crate::config::Ctx;
use crate::util::{run_capture_secs, write_file_atomic};

const EXTENSIONS: [&str; 5] = ["png", "ico", "jpg", "gif", "webp"];
const MAX_ICON: usize = 512 * 1024;
const RETRY_AFTER: Duration = Duration::from_secs(600);

fn icon_dir(ctx: &Ctx) -> PathBuf {
    ctx.cfg.state_dir.join("site-icons")
}

fn cached(dir: &Path, site: &str) -> Option<PathBuf> {
    EXTENSIONS
        .iter()
        .map(|ext| dir.join(format!("{}.{}", site, ext)))
        .find(|p| p.is_file())
}

/// Maps each site that has an icon to its local file.
pub fn icons_json(ctx: &Ctx, sites: &[String]) -> Value {
    let dir = icon_dir(ctx);
    let mut out = Map::new();
    for site in sites {
        if let Some(path) = cached(&dir, site) {
            out.insert(site.clone(), Value::String(path.to_string_lossy().to_string()));
        }
    }
    Value::Object(out)
}

fn image_extension(data: &[u8]) -> Option<&'static str> {
    if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("png")
    } else if data.starts_with(&[0, 0, 1, 0]) {
        Some("ico")
    } else if data.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("jpg")
    } else if data.starts_with(b"GIF8") {
        Some("gif")
    } else if data.len() > 12 && data.starts_with(b"RIFF") && &data[8..12] == b"WEBP" {
        Some("webp")
    } else {
        None
    }
}

/// Value of one attribute of an HTML tag, quoted or not.
fn attribute(tag: &str, name: &str) -> Option<String> {
    // ASCII lowercasing keeps byte offsets valid for the original text.
    let lower = tag.to_ascii_lowercase();
    let mut from = 0;
    while let Some(pos) = lower[from..].find(name) {
        let start = from + pos;
        from = start + name.len();
        let boundary = lower[..start]
            .chars()
            .next_back()
            .map(|c| c.is_whitespace() || c == '"' || c == '\'' || c == '/')
            .unwrap_or(false);
        let rest = tag[from..].trim_start();
        let value = match rest.strip_prefix('=') {
            Some(v) if boundary => v.trim_start(),
            _ => continue,
        };
        let value = match value.chars().next()? {
            q @ ('"' | '\'') => value[1..].split(q).next()?,
            _ => value.split(|c: char| c.is_whitespace() || c == '>').next()?,
        };
        return Some(value.trim().replace("&amp;", "&"));
    }
    None
}

fn resolve(base: &str, href: &str) -> Option<String> {
    let rest = base.strip_prefix("https://")?;
    let rest = rest.split(['?', '#']).next()?;
    let (host, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let scheme = href.split(['/', '?', '#']).next()?.contains(':');
    if href.is_empty() || (scheme && !href.to_ascii_lowercase().starts_with("https://")) {
        None
    } else if scheme {
        Some(href.to_string())
    } else if href.starts_with("//") {
        Some(format!("https:{}", href))
    } else if href.starts_with('/') {
        Some(format!("https://{}{}", host, href))
    } else {
        Some(format!("https://{}{}{}", host, &path[..=path.rfind('/')?], href))
    }
}

/// Icon addresses declared by a page, best first, ending in `/favicon.ico`.
fn candidates(html: &str, base: &str) -> Vec<String> {
    let lower = html.to_ascii_lowercase();
    let mut found: Vec<(u32, String)> = Vec::new();
    let mut from = 0;
    while let Some(pos) = lower[from..].find("<link") {
        let start = from + pos;
        let end = lower[start..].find('>').map(|e| start + e).unwrap_or(lower.len());
        from = end;
        let tag = &html[start..end];
        let rel = attribute(tag, "rel").unwrap_or_default().to_ascii_lowercase();
        let apple = rel.starts_with("apple-touch-icon");
        if !apple && !rel.split_whitespace().any(|r| r == "icon") {
            continue;
        }
        let href = match attribute(tag, "href").and_then(|h| resolve(base, &h)) {
            Some(h) => h,
            None => continue,
        };
        let kind = attribute(tag, "type").unwrap_or_default();
        let path = href.split(['?', '#']).next().unwrap_or("").to_ascii_lowercase();
        if kind.contains("svg") || path.ends_with(".svg") {
            continue;
        }
        let size: u32 = attribute(tag, "sizes")
            .and_then(|s| s.split(['x', 'X']).next().and_then(|n| n.parse().ok()))
            .unwrap_or(if apple { 180 } else { 32 });
        // Shown at about 20 px on a scaled screen: 48 or a bit more is ideal.
        let score = if size >= 48 { size - 48 } else { 1000 + (48 - size) };
        found.push((score, href));
    }
    found.sort_by_key(|(score, _)| *score);
    let mut out: Vec<String> = Vec::new();
    for url in found
        .into_iter()
        .map(|(_, u)| u)
        .take(3)
        .chain(resolve(base, "/favicon.ico"))
    {
        if !out.contains(&url) {
            out.push(url);
        }
    }
    out
}

/// Downloads through WARP only; returns the body and the final address.
fn download(url: &str, iface: &str, tmp: &Path) -> Option<(Vec<u8>, String)> {
    let _ = fs::remove_file(tmp);
    let args: Vec<String> = [
        "-sL", "--proto", "=https", "--proto-redir", "=https", "--max-redirs", "5",
        "--max-time", "10", "--max-filesize", "3000000", "--noproxy", "*",
        "-A", "Mozilla/5.0", "--interface", iface, "-w", "%{url_effective}", "-o",
    ]
    .iter()
    .map(|s| s.to_string())
    .chain([tmp.to_string_lossy().to_string(), "--".to_string(), url.to_string()])
    .collect();
    let r = run_capture_secs("curl", &args, 12, &[]).ok()?;
    let body = fs::read(tmp).ok();
    let _ = fs::remove_file(tmp);
    if !r.success {
        return None;
    }
    Some((body?, r.stdout.trim().to_string()))
}

fn fetch(site: &str, iface: &str, dir: &Path) -> bool {
    let tmp = dir.join(format!(".{}.tmp", site));
    let page = download(&format!("https://{}/", site), iface, &tmp)
        .or_else(|| download(&format!("https://www.{}/", site), iface, &tmp));
    let (html, base) = match page {
        Some((body, url)) => (String::from_utf8_lossy(&body).to_string(), url),
        None => return false,
    };
    for url in candidates(&html, &base) {
        let data = match download(&url, iface, &tmp) {
            Some((d, _)) if d.len() <= MAX_ICON => d,
            _ => continue,
        };
        if let Some(ext) = image_extension(&data) {
            return write_file_atomic(&dir.join(format!("{}.{}", site, ext)), &data, 0o600).is_ok();
        }
    }
    false
}

/// Fetches missing icons in the background, one batch at a time.
#[derive(Default)]
pub struct IconFetcher {
    running: Arc<AtomicBool>,
    failed: Arc<Mutex<HashMap<String, Instant>>>,
}

impl IconFetcher {
    pub fn update(&self, ctx: &Ctx, sites: &[String]) {
        if self.running.load(Ordering::Acquire) {
            return;
        }
        let dir = icon_dir(ctx);
        let iface = ctx.cfg.warp_if.clone();
        if iface.is_empty() || !Path::new("/sys/class/net").join(&iface).exists() {
            return;
        }
        let missing: Vec<String> = {
            let failed = match self.failed.lock() {
                Ok(f) => f,
                Err(_) => return,
            };
            sites
                .iter()
                .filter(|s| cached(&dir, s).is_none())
                .filter(|s| failed.get(*s).map(|t| t.elapsed() > RETRY_AFTER).unwrap_or(true))
                .cloned()
                .collect()
        };
        if missing.is_empty() || fs::create_dir_all(&dir).is_err() {
            return;
        }
        self.running.store(true, Ordering::Release);
        let (running, failed) = (self.running.clone(), self.failed.clone());
        std::thread::spawn(move || {
            for site in missing {
                if !fetch(&site, &iface, &dir) {
                    if let Ok(mut f) = failed.lock() {
                        f.insert(site, Instant::now());
                    }
                }
            }
            running.store(false, Ordering::Release);
        });
    }
}

/// Drops the icon of a site that left the list.
pub fn forget(ctx: &Ctx, site: &str) {
    while let Some(path) = cached(&icon_dir(ctx), site) {
        if fs::remove_file(path).is_err() {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_declared_icons_and_falls_back() {
        let html = r#"<LINK rel="icon" type="image/svg+xml" href="/a.svg">
            <link rel=icon sizes=16x16 href=/s.png><link data-href="/no" href='img/b.png?x=1&amp;y=2' sizes="64x64" rel='shortcut icon'>
            <link rel="mask-icon" href="/m.png"><link rel="stylesheet" href="/icon.css">
            <link rel="apple-touch-icon" href="//cdn.example.com/t.png"><link rel="icon" href="data:image/png;base64,AA">"#;
        assert_eq!(
            candidates(html, "https://example.com/app/index.html?q=/z"),
            vec![
                "https://example.com/app/img/b.png?x=1&y=2",
                "https://cdn.example.com/t.png",
                "https://example.com/s.png",
                "https://example.com/favicon.ico",
            ]
        );
        assert_eq!(candidates("<link rel=\"icon", "https://a.com"), vec!["https://a.com/favicon.ico"]);
    }

    #[test]
    fn only_follows_https() {
        assert_eq!(resolve("https://a.com/", "http://a.com/x.png"), None);
        assert_eq!(resolve("https://a.com/", "file:///etc/passwd"), None);
        assert_eq!(resolve("http://a.com/", "/x.png"), None);
        assert_eq!(resolve("https://a.com", "x.png").as_deref(), Some("https://a.com/x.png"));
    }

    #[test]
    fn accepts_bitmaps_only() {
        assert_eq!(image_extension(b"\x89PNG\r\n\x1a\nxx"), Some("png"));
        assert_eq!(image_extension(&[0, 0, 1, 0, 1]), Some("ico"));
        assert_eq!(image_extension(b"<svg xmlns="), None);
        assert_eq!(image_extension(b"<!DOCTYPE html>"), None);
    }
}
