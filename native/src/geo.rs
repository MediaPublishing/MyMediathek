//! App-only proxy ("Deutschland-Zugang"): routes geo-blocked programmes through a proxy the
//! person enters (for example the SOCKS5 or HTTP access of their VPN provider). Nothing on the
//! rest of the computer changes. The built-in player reaches proxied streams through a small
//! relay that listens only on 127.0.0.1 and forwards only to public web addresses.

use crate::net;
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        OnceLock, RwLock,
    },
    thread,
    time::Duration,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Off,
    /// Only for programmes that are blocked at the real location.
    Auto,
    /// Everything that is played or downloaded.
    Always,
}

impl Mode {
    pub fn from_code(code: &str) -> Self {
        match code {
            "off" => Self::Off,
            "always" => Self::Always,
            _ => Self::Auto,
        }
    }
}

struct Config {
    url: String,
    mode: Mode,
}

static CONFIG: RwLock<Config> = RwLock::new(Config {
    url: String::new(),
    mode: Mode::Off,
});
static RELAY_PORT: OnceLock<Option<u16>> = OnceLock::new();

pub fn valid_proxy_url(url: &str) -> bool {
    let u = url.trim();
    ["socks5://", "socks5h://", "socks4://", "http://", "https://"]
        .iter()
        .any(|p| u.starts_with(p) && u.len() > p.len() + 3)
}

pub fn configure(url: &str, mode: &str) {
    if let Ok(mut c) = CONFIG.write() {
        c.url = url.trim().to_owned();
        c.mode = if valid_proxy_url(url) { Mode::from_code(mode) } else { Mode::Off };
    }
}

/// The proxy address when the proxy is switched on.
pub fn active() -> Option<String> {
    let c = CONFIG.read().ok()?;
    (c.mode != Mode::Off && !c.url.is_empty()).then(|| c.url.clone())
}

pub fn always() -> bool {
    CONFIG.read().is_ok_and(|c| c.mode == Mode::Always && !c.url.is_empty())
}

pub fn agent(proxy: &str, timeout: Option<Duration>) -> Result<ureq::Agent, String> {
    let proxy = ureq::Proxy::new(proxy).map_err(|e| format!("Proxy-Adresse ungültig: {e}"))?;
    let config = ureq::Agent::config_builder()
        .proxy(Some(proxy))
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .timeout_global(timeout)
        .max_redirects(5)
        .http_status_as_error(false)
        .build();
    Ok(config.into())
}

/// Country code seen by websites through the proxy (Cloudflare trace).
pub fn test_proxy(proxy: &str) -> Result<String, String> {
    let agent = agent(proxy, Some(Duration::from_secs(12)))?;
    let mut text = String::new();
    agent
        .get("https://www.cloudflare.com/cdn-cgi/trace")
        .call()
        .map_err(|e| format!("Proxy nicht erreichbar: {e}"))?
        .into_body()
        .into_reader()
        .take(8 * 1024)
        .read_to_string(&mut text)
        .map_err(|e| e.to_string())?;
    text.lines()
        .find_map(|l| l.strip_prefix("loc="))
        .map(|c| c.trim().to_ascii_uppercase())
        .ok_or_else(|| "Land nicht erkennbar".into())
}

fn encode(s: &str) -> String {
    url::form_urlencoded::byte_serialize(s.as_bytes()).collect()
}

fn relay_port() -> Option<u16> {
    *RELAY_PORT.get_or_init(|| {
        let listener = TcpListener::bind("127.0.0.1:0").ok()?;
        let port = listener.local_addr().ok()?.port();
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                thread::spawn(move || {
                    let _ = serve(stream);
                });
            }
        });
        Some(port)
    })
}

/// Local address that plays `target` through the proxy.
pub fn relay_url(target: &str) -> Option<String> {
    active()?;
    let port = relay_port()?;
    Some(format!("http://127.0.0.1:{port}/r/media.{}?u={}", media_ext(target), encode(target)))
}

/// File-type hint for the player, taken from the original address.
fn media_ext(target: &str) -> String {
    let path = target.split(['?', '#']).next().unwrap_or("");
    if target.contains("fmt=vtt") || path.contains("/timedtext") {
        return "vtt".into();
    }
    if path.ends_with(".m3u8") || target.contains("/manifest/") || target.contains("/playlist/") {
        return "m3u8".into();
    }
    Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .filter(|e| e.len() <= 5 && e.chars().all(|c| c.is_ascii_alphanumeric()))
        .map(str::to_ascii_lowercase)
        .unwrap_or_else(|| if path.contains("/videoplayback") { "ts".into() } else { "mp4".into() })
}

/// The original address behind a relay address.
pub fn original_url(url: &str) -> Option<String> {
    if !url.starts_with("http://127.0.0.1:") || !url.contains("/r/media.") {
        return None;
    }
    let query = url.split_once('?')?.1;
    url::form_urlencoded::parse(query.as_bytes())
        .find(|(k, _)| k == "u")
        .map(|(_, v)| v.into_owned())
}

fn is_playlist(target: &str, content_type: &str) -> bool {
    content_type.contains("mpegurl")
        || target.split('?').next().unwrap_or("").ends_with(".m3u8")
        || target.contains("/manifest/hls")
}

/// Rewrites every address in an HLS playlist so segments also go through the relay.
pub fn rewrite_playlist(body: &str, base: &str, port: u16) -> String {
    let base = url::Url::parse(base).ok();
    let wrap = |raw: &str| -> String {
        let absolute = base
            .as_ref()
            .and_then(|b| b.join(raw).ok())
            .map(|u| u.to_string())
            .unwrap_or_else(|| raw.to_owned());
        format!("http://127.0.0.1:{port}/r/media.{}?u={}", media_ext(&absolute), encode(&absolute))
    };
    let mut out = String::with_capacity(body.len() * 2);
    for line in body.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            out.push('\n');
            continue;
        }
        if trimmed.starts_with('#') {
            if let Some(start) = trimmed.find("URI=\"") {
                let rest = &trimmed[start + 5..];
                if let Some(end) = rest.find('"') {
                    out.push_str(&trimmed[..start + 5]);
                    out.push_str(&wrap(&rest[..end]));
                    out.push_str(&rest[end..]);
                    out.push('\n');
                    continue;
                }
            }
            out.push_str(trimmed);
        } else {
            out.push_str(&wrap(trimmed));
        }
        out.push('\n');
    }
    out
}

fn respond_error(stream: &mut TcpStream, code: u16, msg: &str) -> std::io::Result<()> {
    write!(
        stream,
        "HTTP/1.1 {code} {msg}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    )
}

fn serve(mut stream: TcpStream) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(20)))?;
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut request_line = String::new();
    reader.read_line(&mut request_line)?;
    let mut range = None;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 || line == "\r\n" || line == "\n" {
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            if k.eq_ignore_ascii_case("range") {
                range = Some(v.trim().to_owned());
            }
        }
    }
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let path = parts.next().unwrap_or("");
    let head = method == "HEAD";
    if method != "GET" && !head {
        return respond_error(&mut stream, 405, "Method Not Allowed");
    }
    let Some(target) = original_url(&format!("http://127.0.0.1:0{path}")) else {
        return respond_error(&mut stream, 404, "Not Found");
    };
    if net::validate_public_url(&target, false).is_err() {
        return respond_error(&mut stream, 403, "Forbidden");
    }
    let Some(proxy) = active() else {
        return respond_error(&mut stream, 503, "Proxy Off");
    };
    let Ok(agent) = agent(&proxy, None) else {
        return respond_error(&mut stream, 502, "Bad Proxy");
    };
    let mut req = agent.get(&target).header("User-Agent", "Mozilla/5.0 (Macintosh) MyMediathek/0.3");
    if let Some(r) = &range {
        req = req.header("Range", r);
    }
    let Ok(response) = req.call() else {
        return respond_error(&mut stream, 502, "Upstream Error");
    };
    let status = response.status().as_u16();
    let header = |name: &str| {
        response
            .headers()
            .get(name)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned)
    };
    let content_type = header("content-type").unwrap_or_else(|| "application/octet-stream".into());
    if is_playlist(&target, &content_type) && status < 300 {
        let port = relay_port().unwrap_or(0);
        let mut body = String::new();
        response
            .into_body()
            .into_reader()
            .take(16 * 1024 * 1024)
            .read_to_string(&mut body)?;
        let body = rewrite_playlist(&body, &target, port);
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: application/vnd.apple.mpegurl\r\nContent-Length: {}\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n",
            body.len()
        )?;
        if !head {
            stream.write_all(body.as_bytes())?;
        }
        return Ok(());
    }
    if header("content-length").is_none() && range.is_none() {
        // Unknown length (chunked upstream): buffer the piece so the player gets an exact length.
        let mut body = Vec::new();
        response
            .into_body()
            .into_reader()
            .take(96 * 1024 * 1024)
            .read_to_end(&mut body)?;
        write!(
            stream,
            "HTTP/1.1 {status} OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        )?;
        if !head {
            stream.write_all(&body)?;
        }
        return Ok(());
    }
    let mut out = format!("HTTP/1.1 {status} OK\r\nContent-Type: {content_type}\r\nConnection: close\r\n");
    for name in ["content-length", "content-range", "accept-ranges"] {
        if let Some(v) = header(name) {
            out.push_str(&format!("{name}: {v}\r\n"));
        }
    }
    out.push_str("\r\n");
    stream.write_all(out.as_bytes())?;
    if head {
        return Ok(());
    }
    let mut body = response.into_body().into_reader();
    let mut buf = vec![0u8; 128 * 1024];
    loop {
        let n = body.read(&mut buf)?;
        if n == 0 {
            break;
        }
        stream.write_all(&buf[..n])?;
    }
    Ok(())
}

/// Downloads `target` through the proxy into `dest` (plain files; HLS goes through the relay).
pub fn download_via_proxy(
    target: &str,
    dest: &Path,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(u64, Option<u64>),
) -> Result<(), String> {
    net::validate_public_url(target, false)?;
    let proxy = active().ok_or("Proxy ist ausgeschaltet.")?;
    let response = agent(&proxy, None)?
        .get(target)
        .call()
        .map_err(|e| format!("Download über Proxy fehlgeschlagen: {e}"))?;
    if response.status().as_u16() >= 400 {
        return Err(format!("Download über Proxy fehlgeschlagen (HTTP {})", response.status().as_u16()));
    }
    let total = response
        .headers()
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse().ok());
    let mut reader = response.into_body().into_reader();
    let mut file = std::fs::File::create(dest).map_err(|e| e.to_string())?;
    let mut buf = vec![0u8; 128 * 1024];
    let mut done = 0u64;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err("Abgebrochen".into());
        }
        let n = reader.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        done += n as u64;
        on_progress(done, total);
    }
    Ok(())
}

pub fn is_country_block(error: &str) -> bool {
    let e = error.to_lowercase();
    ["in deinem land", "in your country", "not available in your country", "geo", "nicht zur verfügung"]
        .iter()
        .any(|w| e.contains(w))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proxy_urls_and_playlist_rewrite() {
        assert!(valid_proxy_url("socks5://user:pw@de.example.net:1080"));
        assert!(!valid_proxy_url("de.example.net:1080"));
        let body = "#EXTM3U\n#EXT-X-MEDIA:TYPE=AUDIO,URI=\"audio/a.m3u8\"\nseg1.ts\nhttps://cdn.example.com/x/seg2.ts\n";
        let out = rewrite_playlist(body, "https://cdn.example.com/x/master.m3u8", 4000);
        assert!(out.contains("URI=\"http://127.0.0.1:4000/r/media.m3u8?u=https%3A%2F%2Fcdn.example.com%2Fx%2Faudio%2Fa.m3u8\""));
        assert!(out.contains("http://127.0.0.1:4000/r/media.ts?u=https%3A%2F%2Fcdn.example.com%2Fx%2Fseg1.ts"));
        let relay = "http://127.0.0.1:4000/r/media.ts?u=https%3A%2F%2Fcdn.example.com%2Fx%2Fseg1.ts";
        assert_eq!(original_url(relay).as_deref(), Some("https://cdn.example.com/x/seg1.ts"));
        assert!(is_country_block("Der Uploader stellt dieses Video in deinem Land nicht zur Verfügung"));
    }

    /// Minimal CONNECT proxy for the live relay test.
    fn start_connect_proxy() -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        thread::spawn(move || {
            for client in listener.incoming().flatten() {
                thread::spawn(move || {
                    let mut reader = BufReader::new(client.try_clone().unwrap());
                    let mut first = String::new();
                    reader.read_line(&mut first).unwrap();
                    loop {
                        let mut l = String::new();
                        if reader.read_line(&mut l).unwrap_or(0) == 0 || l == "\r\n" {
                            break;
                        }
                    }
                    let host = first.split_whitespace().nth(1).unwrap().to_owned();
                    let upstream = TcpStream::connect(host).unwrap();
                    let mut c = client;
                    c.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n").unwrap();
                    let (mut c2, mut u2) = (c.try_clone().unwrap(), upstream.try_clone().unwrap());
                    let mut u = upstream;
                    thread::spawn(move || {
                        let _ = std::io::copy(&mut u2, &mut c2);
                    });
                    let _ = std::io::copy(&mut reader, &mut u);
                });
            }
        });
        port
    }

    /// `cargo test -- --ignored relay_live`
    #[test]
    #[ignore]
    fn relay_live() {
        let port = start_connect_proxy();
        configure(&format!("http://127.0.0.1:{port}"), "always");
        assert_eq!(test_proxy(&active().unwrap()).unwrap().len(), 2);
        let tool = crate::youtube::find_tool().unwrap();
        let r = crate::youtube::resolve(&tool, "https://www.youtube.com/watch?v=LczzrIWZoKI", "").unwrap();
        assert!(r.stream.starts_with("http://127.0.0.1:"), "{}", r.stream);
        let out = std::process::Command::new("ffprobe")
            .args(["-v", "error", "-show_entries", "stream=codec_type", "-of", "csv=p=0", &r.stream])
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        eprintln!("ffprobe err: {}", String::from_utf8_lossy(&out.stderr).chars().take(600).collect::<String>()); eprintln!("url {}", r.stream.chars().take(120).collect::<String>()); eprintln!("ffprobe: {}", text.replace('\n', " "));
        assert!(text.contains("video") && text.contains("audio"));
    }
}
