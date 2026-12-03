//! Bounded download of an image over http(s) for automatic previews.
//!
//! The hub downloads URLs that merely appeared in terminal output, so this module is a
//! security boundary: only global addresses are ever connected to (the filter lives inside
//! the resolver the HTTP client connects through, so DNS rebinding cannot bypass it), redirects
//! are followed by hand with every hop re-validated, no proxy / cookie / credential is used, and
//! the body is bounded while it streams.
use std::io::Read;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use ureq::config::Config;
use ureq::http::{HeaderMap, Uri, header};
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
use ureq::unversioned::resolver::{ArrayVec, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::{DefaultConnector, NextTimeout};
use ureq::{Agent, Error as UreqError};

/// Largest response body `fetch_image` accepts.
pub const MAX_DOWNLOAD_BYTES: u64 = 16 * 1024 * 1024;

const MAX_REDIRECTS: u32 = 3;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const TOTAL_TIMEOUT: Duration = Duration::from_secs(15);
const RESOLVE_TIMEOUT: Duration = Duration::from_secs(5);
const PNG_MAGIC: &[u8] = b"\x89PNG\r\n\x1a\n";
const JPEG_MAGIC: &[u8] = b"\xff\xd8\xff";
/// Marker text of the io error the resolver returns for a refused address.
const BLOCKED: &str = "address not allowed";

/// What `fetch_with` allows. `fetch_image` always uses `Policy::STRICT`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Policy {
    /// Also allow loopback addresses (tests only).
    pub allow_loopback: bool,
    pub max_bytes: u64,
    pub max_redirects: u32,
    /// Deadline for the whole download, all redirect hops included.
    pub total_timeout: Duration,
}

impl Policy {
    pub const STRICT: Policy = Policy {
        allow_loopback: false,
        max_bytes: MAX_DOWNLOAD_BYTES,
        max_redirects: MAX_REDIRECTS,
        total_timeout: TOTAL_TIMEOUT,
    };
}

/// Download the image at `url` (http or https). Errors are short and safe to log.
pub fn fetch_image(url: &str) -> Result<Vec<u8>, String> {
    fetch_with(url, &Policy::STRICT)
}

// ---------------------------------------------------------------------------------------
// Address classification
// ---------------------------------------------------------------------------------------

/// True when `ip` is a globally routable unicast address. Everything special-purpose is
/// refused: loopback, private, link-local, CGNAT, unspecified, broadcast, multicast,
/// documentation / benchmark / reserved ranges, IPv6 unique-local, and any IPv6 form that
/// embeds a refused IPv4 address.
pub(crate) fn is_global_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_global_v4(v4),
        IpAddr::V6(v6) => is_global_v6(v6),
    }
}

fn is_global_v4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    let blocked = a == 0 // 0.0.0.0/8 (incl. unspecified)
        || a == 10 // RFC 1918
        || (a == 100 && (64..=127).contains(&b)) // CGNAT 100.64/10
        || a == 127 // loopback
        || (a == 169 && b == 254) // link-local
        || (a == 172 && (16..=31).contains(&b)) // RFC 1918
        || (a == 192 && b == 0 && c == 0) // IETF protocol assignments
        || (a == 192 && b == 0 && c == 2) // TEST-NET-1
        || (a == 192 && b == 88 && c == 99) // 6to4 relay anycast
        || (a == 192 && b == 168) // RFC 1918
        || (a == 198 && (b == 18 || b == 19)) // benchmarking
        || (a == 198 && b == 51 && c == 100) // TEST-NET-2
        || (a == 203 && b == 0 && c == 113) // TEST-NET-3
        || a >= 224; // multicast, reserved, broadcast
    !blocked
}

fn is_global_v6(ip: Ipv6Addr) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return is_global_v4(v4);
    }
    let s = ip.segments();
    // Only 2000::/3 is global unicast; this also drops ::/96 (unspecified, loopback and
    // IPv4-compatible), fc00::/7, fe80::/10, ff00::/8 and 64:ff9b::/96.
    if s[0] & 0xe000 != 0x2000 {
        return false;
    }
    if s[0] == 0x2001 && s[1] < 0x0200 {
        return false; // 2001::/23 IETF protocol assignments (Teredo, benchmarking, ORCHID)
    }
    if s[0] == 0x2001 && s[1] == 0x0db8 {
        return false; // documentation
    }
    if s[0] == 0x3fff && s[1] < 0x1000 {
        return false; // documentation 3fff::/20
    }
    if s[0] == 0x2002 {
        // 6to4 embeds an IPv4 address in bits 16..48.
        let v4 = Ipv4Addr::new((s[1] >> 8) as u8, s[1] as u8, (s[2] >> 8) as u8, s[2] as u8);
        return is_global_v4(v4);
    }
    true
}

fn ip_allowed(ip: IpAddr, policy: &Policy) -> bool {
    if is_global_ip(ip) {
        return true;
    }
    if !policy.allow_loopback {
        return false;
    }
    match ip {
        IpAddr::V4(v4) => v4.is_loopback(),
        IpAddr::V6(v6) => v6.is_loopback() || v6.to_ipv4_mapped().is_some_and(|v| v.is_loopback()),
    }
}

// ---------------------------------------------------------------------------------------
// Resolver: the only place addresses come from, and the place they are filtered
// ---------------------------------------------------------------------------------------

#[derive(Debug)]
struct GuardedResolver {
    policy: Policy,
}

impl Resolver for GuardedResolver {
    fn resolve(
        &self,
        uri: &Uri,
        _config: &Config,
        _timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, UreqError> {
        let scheme = uri.scheme_str().unwrap_or("");
        let port = uri
            .port_u16()
            .or(match scheme {
                "http" => Some(80),
                "https" => Some(443),
                _ => None,
            })
            .ok_or(UreqError::HostNotFound)?;
        let host = uri.host().ok_or(UreqError::HostNotFound)?;
        let host = host
            .strip_prefix('[')
            .and_then(|h| h.strip_suffix(']'))
            .unwrap_or(host);
        let candidates: Vec<SocketAddr> = match host.parse::<IpAddr>() {
            Ok(ip) => vec![SocketAddr::new(ip, port)],
            Err(_) => lookup(host, port)?,
        };
        let mut out: ResolvedSocketAddrs =
            ArrayVec::from_fn(|_| SocketAddr::new(Ipv4Addr::UNSPECIFIED.into(), 0));
        for addr in candidates {
            if ip_allowed(addr.ip(), &self.policy) && out.len() < 16 {
                out.push(addr);
            }
        }
        if out.is_empty() {
            return Err(UreqError::Io(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                BLOCKED,
            )));
        }
        Ok(out)
    }
}

/// Blocking DNS lookup bounded by `RESOLVE_TIMEOUT` (the lookup thread is abandoned on timeout).
fn lookup(host: &str, port: u16) -> Result<Vec<SocketAddr>, UreqError> {
    let target = format!("{host}:{port}");
    let (tx, rx) = mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let _ = tx.send(target.to_socket_addrs().map(|i| i.collect::<Vec<_>>()));
    });
    match rx.recv_timeout(RESOLVE_TIMEOUT) {
        Ok(Ok(addrs)) if !addrs.is_empty() => Ok(addrs),
        Ok(_) => Err(UreqError::HostNotFound),
        Err(_) => Err(UreqError::HostNotFound),
    }
}

// ---------------------------------------------------------------------------------------
// URL handling
// ---------------------------------------------------------------------------------------

fn parse_url(raw: &str) -> Result<Uri, String> {
    let raw = raw.trim();
    let raw = raw.split('#').next().unwrap_or(raw);
    if raw.is_empty() || raw.len() > 4096 {
        return Err("invalid url".into());
    }
    let uri: Uri = raw.parse().map_err(|_| "invalid url".to_string())?;
    match uri.scheme_str() {
        Some("http" | "https") => {}
        _ => return Err("unsupported url scheme".into()),
    }
    let authority = uri.authority().ok_or("invalid url")?;
    if authority.as_str().contains('@') {
        return Err("url credentials not allowed".into());
    }
    if authority.host().is_empty() {
        return Err("invalid url".into());
    }
    Ok(uri)
}

/// Resolve a `Location` header value against the URL it came from.
fn join_location(base: &Uri, location: &str) -> Result<String, String> {
    let location = location.trim();
    if location.is_empty() {
        return Err("empty redirect".into());
    }
    let scheme = base.scheme_str().unwrap_or("http");
    let authority = base.authority().map(|a| a.as_str()).unwrap_or("");
    if let Some((s, _)) = location.split_once("://")
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
    {
        return Ok(location.to_string());
    }
    if location.starts_with("//") {
        return Ok(format!("{scheme}:{location}"));
    }
    if location.starts_with('/') {
        return Ok(format!("{scheme}://{authority}{location}"));
    }
    let path = base.path();
    if location.starts_with('?') {
        return Ok(format!("{scheme}://{authority}{path}{location}"));
    }
    let dir = &path[..path.rfind('/').map_or(0, |i| i + 1)];
    let dir = if dir.is_empty() { "/" } else { dir };
    Ok(format!("{scheme}://{authority}{dir}{location}"))
}

// ---------------------------------------------------------------------------------------
// Download
// ---------------------------------------------------------------------------------------

fn build_agent(policy: Policy, remaining: Duration) -> Agent {
    let tls = TlsConfig::builder()
        .provider(TlsProvider::Rustls)
        .root_certs(RootCerts::WebPki)
        .build();
    let config = Agent::config_builder()
        .proxy(None)
        .http_status_as_error(false)
        .max_redirects(0)
        .max_redirects_will_error(false)
        .user_agent(format!("crewdesk-hub/{}", env!("CARGO_PKG_VERSION")))
        .accept("image/png, image/jpeg;q=0.9, image/*;q=0.5")
        .accept_encoding("identity")
        .timeout_connect(Some(CONNECT_TIMEOUT.min(remaining)))
        .timeout_global(Some(remaining))
        .tls_config(tls)
        .build();
    Agent::with_parts(
        config,
        DefaultConnector::default(),
        GuardedResolver { policy },
    )
}

/// A redirect may not downgrade https to http.
fn check_hop(current: &Uri, next: &Uri) -> Result<(), String> {
    if current.scheme_str() == Some("https") && next.scheme_str() == Some("http") {
        return Err("redirect downgrades https to http".into());
    }
    Ok(())
}

fn short_error(e: &UreqError) -> String {
    let text = match e {
        UreqError::Io(io) if io.kind() == std::io::ErrorKind::PermissionDenied => BLOCKED.into(),
        UreqError::Timeout(_) => "timed out".to_string(),
        UreqError::HostNotFound => "host not found".to_string(),
        other => format!("request failed: {other}"),
    };
    text.chars().take(160).collect()
}

fn is_image(bytes: &[u8]) -> bool {
    bytes.starts_with(PNG_MAGIC) || bytes.starts_with(JPEG_MAGIC)
}

fn content_length(headers: &HeaderMap) -> Option<u64> {
    headers
        .get(header::CONTENT_LENGTH)?
        .to_str()
        .ok()?
        .trim()
        .parse()
        .ok()
}

pub(crate) fn fetch_with(url: &str, policy: &Policy) -> Result<Vec<u8>, String> {
    let deadline = Instant::now() + policy.total_timeout;
    let mut current = parse_url(url)?;
    let mut hops = 0u32;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err("timed out".into());
        }
        let agent = build_agent(*policy, remaining);
        let response = agent
            .get(&current.to_string())
            .call()
            .map_err(|e| short_error(&e))?;
        let status = response.status().as_u16();

        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            if hops >= policy.max_redirects {
                return Err("too many redirects".into());
            }
            hops += 1;
            let location = response
                .headers()
                .get(header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .ok_or("redirect without location")?;
            let next = parse_url(&join_location(&current, location)?)?;
            check_hop(&current, &next)?;
            current = next;
            continue;
        }
        if status != 200 {
            return Err(format!("http status {status}"));
        }
        if content_length(response.headers()).is_some_and(|len| len > policy.max_bytes) {
            return Err("response too large".into());
        }

        let (_, body) = response.into_parts();
        let mut reader = body.into_reader().take(policy.max_bytes + 1);
        let mut bytes = Vec::new();
        let mut chunk = [0u8; 16 * 1024];
        loop {
            if Instant::now() >= deadline {
                return Err("timed out".into());
            }
            let n = reader.read(&mut chunk).map_err(|error| {
                // BodyReader wraps ureq timeouts in io::ErrorKind::Other. Recover the
                // typed error so a real read failure keeps its own diagnostic.
                match UreqError::from(error) {
                    UreqError::Timeout(_) => "timed out",
                    UreqError::Io(error) if error.kind() == std::io::ErrorKind::TimedOut => {
                        "timed out"
                    }
                    _ => "read failed",
                }
            })?;
            if n == 0 {
                if Instant::now() >= deadline {
                    return Err("timed out".into());
                }
                break;
            }
            bytes.extend_from_slice(&chunk[..n]);
            if bytes.len() as u64 > policy.max_bytes {
                return Err("response too large".into());
            }
        }
        if !is_image(&bytes) {
            return Err("response is not a PNG or JPEG image".into());
        }
        return Ok(bytes);
    }
}

#[cfg(test)]
#[path = "fetch_tests.rs"]
mod tests;
