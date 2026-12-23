//! The engine's own HTTP (fetching a .torrent by URL) under the egress policy,
//! and the interface list. Everything that carries our address outward goes the
//! way the policy says or not at all.

use std::net::IpAddr;
use std::time::Duration;
use ztorrent_core::NetInterface;
use ztorrent_core::egress::EgressPolicy;

/// A .torrent is read into memory; anything larger is not one anybody meant.
pub const MAX_TORRENT_BYTES: u64 = 16 * 1024 * 1024;

/// Every non-internal IPv4 interface, for the Preferences dropdown.
pub fn list_interfaces() -> Vec<NetInterface> {
    let mut out: Vec<NetInterface> = if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter(|i| !i.is_loopback() && i.ip().is_ipv4())
        .map(|i| NetInterface { name: i.name.clone(), address: i.ip().to_string() })
        .collect();
    out.dedup();
    out
}

/// Current address of a bound interface, re-read rather than remembered: a VPN
/// that reconnects usually comes back on a different one. None means it is
/// gone, which is the signal to stop connecting entirely.
pub fn bind_address(name: &str) -> Option<IpAddr> {
    if_addrs::get_if_addrs()
        .ok()?
        .into_iter()
        .find(|i| i.name == name && i.ip().is_ipv4() && !i.is_loopback())
        .map(|i| i.ip())
}

pub fn interface_gone(name: &str) -> String {
    format!("bound interface {name} has no address -- refusing to connect")
}

fn encode_userinfo(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// A client that dials under the policy. Built per request, so the bound
/// address is read at the moment of the request, never cached.
pub fn client(policy: Option<&EgressPolicy>, version: &str) -> Result<reqwest::blocking::Client, String> {
    builder(policy, version)?.build().map_err(|e| e.to_string())
}

fn builder(policy: Option<&EgressPolicy>, version: &str) -> Result<reqwest::blocking::ClientBuilder, String> {
    // No system or environment proxy: only the one the user set in ztorrent.
    let mut b = reqwest::blocking::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(30))
        .user_agent(format!("ztorrent/{version}"));
    if let Some(p) = policy {
        if let Some(name) = &p.bind {
            match bind_address(name) {
                Some(ip) => b = b.local_address(ip),
                None => return Err(interface_gone(name)),
            }
        }
        if let Some(px) = &p.proxy {
            let auth = match &px.username {
                Some(u) => format!("{}:{}@", encode_userinfo(u), encode_userinfo(&px.password)),
                None => String::new(),
            };
            // socks5h: the proxy resolves the name, so no DNS lookup leaks locally.
            let url = format!("socks5h://{auth}{}:{}", px.host, px.port);
            b = b.proxy(reqwest::Proxy::all(url).map_err(|e| e.to_string())?);
        }
    }
    Ok(b)
}

/// Where a web seed really keeps a torrent's files, when it answers for them by
/// sending the reader to another server, as the Internet Archive does.
///
/// libtorrent follows such an answer one file at a time and takes the new server
/// to have only that file. A piece that spans two files then has no source, and
/// the download stops just short of the end. Given the new server as a web seed
/// in its own right, it has every piece.
///
/// `file` is the path of one file in the torrent, its top folder included. The
/// new server is not contacted here, and is only taken from the same site: a
/// torrent must not get to point this at any address it likes.
pub fn web_seed_home(seed: &str, file: &str, policy: Option<&EgressPolicy>, version: &str) -> Option<String> {
    let parts: Vec<&str> = file.split(['/', '\\']).filter(|s| !s.is_empty()).collect();
    let mut url = reqwest::Url::parse(seed).ok().filter(|u| matches!(u.scheme(), "http" | "https"))?;
    url.path_segments_mut().ok()?.pop_if_empty().extend(&parts);
    let client = builder(policy, version).ok()?.redirect(reqwest::redirect::Policy::none()).build().ok()?;
    let res = client.get(url.clone()).header("Range", "bytes=0-0").send().ok()?;
    if !res.status().is_redirection() {
        return None;
    }
    let to = url.join(res.headers().get("Location")?.to_str().ok()?).ok()?;
    home_of(&url, to, &parts)
}

/// The folder `to` serves the torrent from, if it is the same file on the same site.
fn home_of(from: &reqwest::Url, mut to: reqwest::Url, parts: &[&str]) -> Option<String> {
    if !same_site(from.host_str()?, to.host_str()?) || (from.scheme() == "https" && to.scheme() != "https") {
        return None;
    }
    if !matches!(to.scheme(), "http" | "https") || to.query().is_some() {
        return None;
    }
    let path: Vec<String> = to.path_segments()?.map(decode).collect();
    if parts.is_empty() || !path.ends_with(&parts.iter().map(|s| s.to_string()).collect::<Vec<_>>()) {
        return None;
    }
    {
        let mut segments = to.path_segments_mut().ok()?;
        parts.iter().for_each(|_| {
            segments.pop();
        });
        segments.push("");
    }
    to.set_fragment(None);
    Some(to.into())
}

/// The same host, or two names under one domain. Addresses only match themselves.
fn same_site(a: &str, b: &str) -> bool {
    let domain = |h: &str| {
        let labels: Vec<&str> = h.rsplit('.').take(2).collect();
        let named = labels.len() == 2 && labels[0].chars().any(|c| c.is_ascii_alphabetic());
        named.then(|| labels.join(".").to_ascii_lowercase())
    };
    a.eq_ignore_ascii_case(b) || domain(a).is_some_and(|d| domain(b) == Some(d))
}

fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let (mut out, mut i) = (Vec::with_capacity(b.len()), 0);
    while i < b.len() {
        let hex = (b[i] == b'%').then(|| b.get(i + 1..i + 3)).flatten().and_then(|h| std::str::from_utf8(h).ok());
        match hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
            Some(c) => {
                out.push(c);
                i += 3;
            }
            None => {
                out.push(b[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn fetch_torrent(url: &str, policy: Option<&EgressPolicy>, version: &str) -> Result<Vec<u8>, String> {
    let client = client(policy, version)?;
    let res = client.get(url).send().map_err(describe)?;
    if !res.status().is_success() {
        return Err(format!("HTTP {}", res.status().as_u16()));
    }
    if res.content_length().is_some_and(|n| n > MAX_TORRENT_BYTES) {
        return Err("the file is too large to be a torrent".into());
    }
    use std::io::Read;
    let mut buf = Vec::new();
    res.take(MAX_TORRENT_BYTES + 1).read_to_end(&mut buf).map_err(|e| e.to_string())?;
    if buf.len() as u64 > MAX_TORRENT_BYTES {
        return Err("the file is too large to be a torrent".into());
    }
    Ok(buf)
}

fn describe(err: reqwest::Error) -> String {
    use std::error::Error;
    let mut msg = err.to_string();
    let mut src = err.source();
    while let Some(s) = src {
        msg = format!("{msg}: {s}");
        src = s.source();
    }
    msg
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    fn home(from: &str, to: &str, parts: &[&str]) -> Option<String> {
        home_of(&reqwest::Url::parse(from).unwrap(), reqwest::Url::parse(to).unwrap(), parts)
    }

    #[test]
    fn a_redirected_web_seed_is_found_on_its_own_site_only() {
        let from = "https://archive.org/download/Film/a%20b.gif";
        let parts = ["Film", "a b.gif"];
        assert_eq!(
            home(from, "https://dn7.ca.archive.org/0/items/Film/a%20b.gif", &parts).as_deref(),
            Some("https://dn7.ca.archive.org/0/items/")
        );
        assert_eq!(home(from, "https://elsewhere.example/0/items/Film/a%20b.gif", &parts), None, "another site");
        assert_eq!(home(from, "https://127.0.0.1/Film/a%20b.gif", &parts), None, "this computer");
        assert_eq!(home(from, "http://dn7.ca.archive.org/0/Film/a%20b.gif", &parts), None, "no longer encrypted");
        assert_eq!(home(from, "https://archive.org/login", &parts), None, "another file");
        assert_eq!(home("http://10.0.0.1/Film/a", "http://10.9.0.1/Film/a", &["Film", "a"]), None, "addresses");
        assert!(!same_site("1.2.0.1", "9.9.0.1") && !same_site("com", "example.com") && same_site("A.b.c", "d.B.c"));
    }

    #[test]
    fn a_web_seed_is_asked_once_for_one_byte_and_not_followed() {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = server.local_addr().unwrap().port();
        let asked = std::thread::spawn(move || {
            let (mut c, _) = server.accept().unwrap();
            let mut buf = [0u8; 4096];
            let n = c.read(&mut buf).unwrap();
            c.write_all(b"HTTP/1.1 302 Found\r\nLocation: /real/Film/a%20b.gif\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
            String::from_utf8_lossy(&buf[..n]).to_ascii_lowercase()
        });
        let found = web_seed_home(&format!("http://127.0.0.1:{port}/download/"), "Film\\a b.gif", None, "test");
        assert_eq!(found, Some(format!("http://127.0.0.1:{port}/real/")));
        let asked = asked.join().unwrap();
        assert!(asked.starts_with("get /download/film/a%20b.gif ") && asked.contains("range: bytes=0-0"), "{asked}");
    }
}
