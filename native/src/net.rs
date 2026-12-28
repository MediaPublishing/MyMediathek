//! Safe HTTP helpers with explicit SSRF protection for untrusted catalog URLs.

use std::{
    fs::{self, File},
    io::{self, Read, Write},
    net::{IpAddr, Ipv4Addr, Ipv6Addr, ToSocketAddrs},
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
use url::Url;

const MAX_REDIRECTS: usize = 5;

/// True when `s` is a valid HTTP or HTTPS URL.
pub fn is_web(s: &str) -> bool {
    Url::parse(s)
        .ok()
        .is_some_and(|u| matches!(u.scheme(), "http" | "https") && u.has_host())
}

/// Returns true only for globally routable public IP addresses.
/// Blocks loopback, RFC1918 private, link-local, ULA, CGNAT, multicast, broadcast,
/// unspecified, and IPv4-mapped private IPv6 addresses.
pub fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_public_v4(v4),
        IpAddr::V6(v6) => is_public_v6(v6),
    }
}

fn is_public_v4(ip: Ipv4Addr) -> bool {
    let [a, b, _, _] = ip.octets();
    let cgnat = a == 100 && (64..=127).contains(&b);
    let benchmarking = a == 198 && (b == 18 || b == 19);
    let reserved = a >= 240;
    let this_net = a == 0;
    !ip.is_private()
        && !ip.is_loopback()
        && !ip.is_link_local()
        && !ip.is_broadcast()
        && !ip.is_documentation()
        && !ip.is_multicast()
        && !ip.is_unspecified()
        && !cgnat
        && !benchmarking
        && !reserved
        && !this_net
}

fn is_public_v6(ip: Ipv6Addr) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return is_public_v4(v4);
    }
    let segments = ip.segments();
    let unique_local = (segments[0] & 0xfe00) == 0xfc00;
    let link_local = (segments[0] & 0xffc0) == 0xfe80;
    let documentation = segments[0] == 0x2001 && segments[1] == 0x0db8;
    !ip.is_loopback()
        && !ip.is_unspecified()
        && !ip.is_multicast()
        && !unique_local
        && !link_local
        && !documentation
}

/// Validates scheme (`http`/`https`, or `https` only) and ensures all resolved IPs are public.
pub fn validate_public_url(raw: &str, https_only: bool) -> Result<Url, String> {
    let parsed = Url::parse(raw).map_err(|_| "Ungültige Webadresse.".to_owned())?;
    let allowed = if https_only {
        parsed.scheme() == "https"
    } else {
        matches!(parsed.scheme(), "http" | "https")
    };
    if !allowed {
        return Err("Nicht erlaubtes Protokoll.".into());
    }
    let host = parsed
        .host_str()
        .ok_or_else(|| "Fehlender Hostname.".to_owned())?;
    if host.eq_ignore_ascii_case("localhost") || host.ends_with(".local") {
        return Err("Lokale Adressen sind nicht erlaubt.".into());
    }
    if let Ok(ip) = host.trim_matches(['[', ']']).parse::<IpAddr>() {
        if !is_public_ip(ip) {
            return Err("Private oder lokale IP-Adresse blockiert.".into());
        }
        return Ok(parsed);
    }
    let port = parsed.port_or_known_default().unwrap_or(443);
    let addrs = (host, port)
        .to_socket_addrs()
        .map_err(|_| "Adresse konnte nicht aufgelöst werden.".to_owned())?;
    let mut any = false;
    for addr in addrs {
        any = true;
        if !is_public_ip(addr.ip()) {
            return Err("Zieladresse verweist auf ein lokales Netz.".into());
        }
    }
    if !any {
        return Err("Keine Zieladresse gefunden.".into());
    }
    Ok(parsed)
}

pub(crate) fn build_agent(timeout: Duration, public_only: bool) -> ureq::Agent {
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        .max_redirects(0)
        .http_status_as_error(false)
        .build();
    if public_only {
        ureq::Agent::with_parts(
            config,
            ureq::unversioned::transport::DefaultConnector::default(),
            PublicOnlyResolver,
        )
    } else {
        config.into()
    }
}

/// Custom DNS resolver that pins only globally routable public IP addresses into
/// `ureq`'s TCP connector, preventing TOCTOU DNS-rebinding SSRF attacks.
#[derive(Debug)]
struct PublicOnlyResolver;

impl ureq::unversioned::resolver::Resolver for PublicOnlyResolver {
    fn resolve(
        &self,
        uri: &ureq::http::Uri,
        config: &ureq::config::Config,
        timeout: ureq::unversioned::transport::NextTimeout,
    ) -> Result<ureq::unversioned::resolver::ResolvedSocketAddrs, ureq::Error> {
        let resolved = ureq::unversioned::resolver::DefaultResolver::default()
            .resolve(uri, config, timeout)?;
        if resolved.is_empty() || resolved.iter().any(|addr| !is_public_ip(addr.ip())) {
            return Err(ureq::Error::HostNotFound);
        }
        Ok(resolved)
    }
}

fn get_following_public_redirects(
    initial_url: &str,
    https_only: bool,
    timeout: Duration,
    user_agent: Option<&str>,
    extra_header: Option<(&str, &str)>,
) -> Result<ureq::http::Response<ureq::Body>, String> {
    let agent = build_agent(timeout, true);
    let mut current = validate_public_url(initial_url, https_only)?;
    for _ in 0..=MAX_REDIRECTS {
        let mut req = agent.get(current.as_str());
        if let Some(ua) = user_agent {
            req = req.header("User-Agent", ua);
        }
        if let Some((k, v)) = extra_header {
            req = req.header(k, v);
        }
        let response = req.call().map_err(|e| format!("Netzwerkfehler: {e}"))?;
        let status = response.status().as_u16();
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            let location = response
                .headers()
                .get("location")
                .and_then(|v| v.to_str().ok())
                .ok_or_else(|| "Ungültige Weiterleitung.".to_owned())?;
            let next = current
                .join(location)
                .map_err(|_| "Ungültige Zieladresse in Weiterleitung.".to_owned())?;
            current = validate_public_url(next.as_str(), https_only)?;
            continue;
        }
        if (200..300).contains(&status) {
            return Ok(response);
        }
        return Err(format!("Server antwortete mit Status {status}."));
    }
    Err("Zu viele Weiterleitungen.".into())
}

/// Checks whether a public video/stream URL is still reachable (HTTP 2xx) without downloading it.
/// Uses HTTP HEAD first and falls back to a 1-byte Range GET when a server rejects HEAD (405/501).
pub fn check_public_url_alive(initial_url: &str, timeout: Duration) -> bool {
    let agent = build_agent(timeout, true);
    let Ok(mut current) = validate_public_url(initial_url, false) else {
        return false;
    };
    for _ in 0..=MAX_REDIRECTS {
        let Ok(response) = agent
            .head(current.as_str())
            .header("User-Agent", "MyMediathek/0.2")
            .call()
        else {
            return false;
        };
        let status = response.status().as_u16();
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            let Some(location) = response
                .headers()
                .get("location")
                .and_then(|v| v.to_str().ok())
            else {
                return false;
            };
            let Ok(next) = current.join(location) else {
                return false;
            };
            let Ok(valid) = validate_public_url(next.as_str(), false) else {
                return false;
            };
            current = valid;
            continue;
        }
        if (200..300).contains(&status) {
            return true;
        }
        if matches!(status, 405 | 501) {
            return agent
                .get(current.as_str())
                .header("User-Agent", "MyMediathek/0.2")
                .header("Range", "bytes=0-0")
                .call()
                .map(|r| (200..300).contains(&r.status().as_u16()))
                .unwrap_or(false);
        }
        return false;
    }
    false
}

/// Fetches a public URL into memory with strict size, timeout, and SSRF checks.
pub fn fetch_public_bytes(
    url: &str,
    max_bytes: u64,
    timeout: Duration,
    user_agent: &str,
) -> Result<Vec<u8>, String> {
    let response = get_following_public_redirects(url, false, timeout, Some(user_agent), None)?;
    if let Some(len) = response
        .headers()
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<u64>().ok())
    {
        if len > max_bytes {
            return Err("Antwort überschreitet das Größenlimit.".into());
        }
    }
    let mut out = Vec::new();
    let mut reader = response.into_body().into_reader().take(max_bytes + 1);
    reader
        .read_to_end(&mut out)
        .map_err(|e| format!("Lesefehler: {e}"))?;
    if out.len() as u64 > max_bytes {
        return Err("Antwort überschreitet das Größenlimit.".into());
    }
    Ok(out)
}

/// Streams a public URL directly to a file with optional cancellation and progress callbacks.
pub fn download_to_file(
    url: &str,
    dest: &Path,
    https_only: bool,
    timeout: Duration,
    extra_header: Option<(&str, &str)>,
    cancel: Option<&AtomicBool>,
    mut on_progress: impl FnMut(u64, Option<u64>),
) -> Result<(), String> {
    let response = get_following_public_redirects(
        url,
        https_only,
        timeout,
        Some("MyMediathek/0.1"),
        extra_header,
    )?;
    let total = response
        .headers()
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<u64>().ok());
    let mut reader = response.into_body().into_reader();
    let mut file = File::create(dest).map_err(|e| e.to_string())?;
    let mut buf = [0u8; 64 * 1024];
    let mut downloaded = 0u64;
    on_progress(0, total);
    loop {
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            drop(file);
            let _ = fs::remove_file(dest);
            return Err("Abgebrochen".into());
        }
        let read = reader.read(&mut buf).map_err(|e| e.to_string())?;
        if read == 0 {
            break;
        }
        file.write_all(&buf[..read]).map_err(|e| e.to_string())?;
        downloaded += read as u64;
        on_progress(downloaded, total);
    }
    file.flush().map_err(|e| e.to_string())?;
    Ok(())
}

/// Posts a JSON payload to the configured feedback endpoint (`https://` or local `http://127.0.0.1`).
pub fn post_json(endpoint: &str, body: &[u8], timeout: Duration) -> Result<(u16, String), String> {
    if !endpoint.starts_with("https://") && !endpoint.starts_with("http://127.0.0.1") {
        return Err("Ungültige Empfangsadresse.".into());
    }
    let agent = build_agent(timeout, false);
    let response = agent
        .post(endpoint)
        .header("Content-Type", "application/json")
        .send(body)
        .map_err(|_| "Keine Verbindung zum Empfang".to_owned())?;
    let status = response.status().as_u16();
    let mut text = String::new();
    let _ = response
        .into_body()
        .into_reader()
        .take(64 * 1024)
        .read_to_string(&mut text);
    Ok((status, text))
}

/// Safely moves `temp` to `dest`, falling back to copy + remove on cross-device or exFAT mounts.
pub fn finalize_file(temp: &Path, dest: &Path) -> io::Result<()> {
    match fs::rename(temp, dest) {
        Ok(()) => Ok(()),
        Err(_) => {
            fs::copy(temp, dest)?;
            let _ = fs::remove_file(temp);
            Ok(())
        }
    }
}

/// Detects the current 2-letter ISO country code via Cloudflare's lightweight trace endpoint
/// so geo-blocked streams can be hidden automatically without storing any user identity.
pub fn detect_country() -> Option<String> {
    let bytes = fetch_public_bytes(
        "https://www.cloudflare.com/cdn-cgi/trace",
        8 * 1024,
        Duration::from_secs(4),
        "MyMediathek/0.1",
    )
    .ok()?;
    parse_trace_country(&String::from_utf8_lossy(&bytes))
}

fn parse_trace_country(trace: &str) -> Option<String> {
    trace.lines().find_map(|line| {
        let code = line.strip_prefix("loc=")?.trim().to_ascii_uppercase();
        (code.len() == 2 && code.bytes().all(|b| b.is_ascii_uppercase())).then_some(code)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_private_and_loopback_ips() {
        assert!(!is_public_ip("127.0.0.1".parse().unwrap()));
        assert!(!is_public_ip("10.0.0.1".parse().unwrap()));
        assert!(!is_public_ip("192.168.1.5".parse().unwrap()));
        assert!(!is_public_ip("169.254.169.254".parse().unwrap()));
        assert!(!is_public_ip("100.64.0.1".parse().unwrap()));
        assert!(!is_public_ip("::1".parse().unwrap()));
        assert!(!is_public_ip("fc00::1".parse().unwrap()));
        assert!(!is_public_ip("::ffff:127.0.0.1".parse().unwrap()));
        assert!(is_public_ip("93.184.216.34".parse().unwrap()));
        assert!(is_public_ip(
            "2606:2800:220:1:248:1893:25c8:1946".parse().unwrap()
        ));
    }

    #[test]
    fn rejects_ssrf_urls() {
        assert!(validate_public_url("http://127.0.0.1:8080/admin", false).is_err());
        assert!(validate_public_url("http://localhost/secret", false).is_err());
        assert!(validate_public_url("http://169.254.169.254/latest/meta-data/", false).is_err());
        assert!(validate_public_url("file:///etc/passwd", false).is_err());
        assert!(validate_public_url("http://93.184.216.34/", true).is_err());
        assert!(validate_public_url("https://93.184.216.34/", true).is_ok());
        assert!(!check_public_url_alive(
            "http://127.0.0.1/video.mp4",
            Duration::from_secs(1)
        ));
        assert!(!check_public_url_alive(
            "file:///etc/passwd",
            Duration::from_secs(1)
        ));
    }

    #[test]
    fn finalize_file_moves_atomically() {
        let dir = std::env::temp_dir().join(format!("mymediathek-net-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let src = dir.join("video.part");
        let dst = dir.join("video.mp4");
        fs::write(&src, b"test-video-bytes").unwrap();
        finalize_file(&src, &dst).unwrap();
        assert!(!src.exists());
        assert_eq!(fs::read(&dst).unwrap(), b"test-video-bytes");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn parses_cloudflare_trace_country_code() {
        let sample = "fl=123\nh=www.cloudflare.com\nloc=us\ntls=TLSv1.3\n";
        assert_eq!(parse_trace_country(sample).as_deref(), Some("US"));
        assert_eq!(parse_trace_country("loc=XX1\n"), None);
        assert_eq!(parse_trace_country("no-loc-here\n"), None);
    }
}
