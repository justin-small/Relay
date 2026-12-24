//! The Host allow-list and the Origin check (#691).
//!
//! DNS rebinding: a hostile page points its own name at the LAN address, and the browser then lets that page talk to the panel as
//! "same origin". The request still carries the hostile name in `Host`, so a Relay that answers only to names it knows refuses it.
//! The list is the addresses Relay knows (loopback, this machine's LAN addresses, its host name, the configured admin name, the
//! names on the panel certificate) plus whatever the operator adds in `security.allowed_hosts`.
//!
//! Cross-site requests: a browser sends `Origin` on every cross-origin write and every websocket upgrade. The page's own origin is
//! the host it was served from, so `Origin` must name the same authority as `Host` (or one the operator listed). A client that
//! sends no `Origin` is not a browser page and is not a cross-site risk, so it passes.

use std::collections::BTreeSet;
use std::sync::RwLock;

/// `Host: Relay.local:8443` → `relay.local`; `[::1]:8080` → `::1`; a trailing dot is dropped.
pub fn host_of(authority: &str) -> String {
    let a = authority.trim();
    let name = if let Some(rest) = a.strip_prefix('[') {
        // A second bracket is no address: read it as nothing, which no list allows.
        rest.split(']').next().filter(|n| !n.starts_with('[')).unwrap_or("")
    } else if a.matches(':').count() > 1 {
        // A bare IPv6 address with no brackets and no port.
        a
    } else {
        a.rsplit_once(':').map_or(a, |(h, p)| if p.chars().all(|c| c.is_ascii_digit()) { h } else { a })
    };
    name.trim_end_matches('.').to_ascii_lowercase()
}

#[derive(Default)]
pub struct Hosts {
    names: RwLock<BTreeSet<String>>,
}

impl Hosts {
    /// Replace the list. Loopback is always on it.
    pub fn set<I: IntoIterator<Item = String>>(&self, names: I) {
        let mut set: BTreeSet<String> = ["localhost", "127.0.0.1", "::1"].map(str::to_owned).into_iter().collect();
        set.extend(names.into_iter().map(|n| host_of(&n)).filter(|n| !n.is_empty()));
        if let Ok(mut slot) = self.names.write() {
            *slot = set;
        }
    }

    pub fn allows(&self, authority: &str) -> bool {
        let name = host_of(authority);
        self.names.read().map_or(true, |s| s.contains(&name))
    }

    pub fn list(&self) -> Vec<String> {
        self.names.read().map_or_default(|s| s.iter().cloned().collect())
    }

    /// True until the first `set`: a server being built answers before its network is read, and the tests that do not care about
    /// hosts never set one. (`set` always includes loopback, so a list in use is never empty.)
    pub fn open(&self) -> bool {
        self.names.read().map_or(true, |s| s.is_empty())
    }
}

/// Is `origin` (a request's `Origin` header) the page's own origin, or one the operator allowed?
pub fn origin_ok(origin: &str, host_header: &str, extra: &[String]) -> bool {
    let origin = origin.trim();
    if origin.eq_ignore_ascii_case("null") {
        return false;
    }
    let Some((scheme, authority)) = origin.split_once("://") else { return false };
    if !(scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")) {
        return false;
    }
    let authority = authority.trim_end_matches('/');
    if authority.eq_ignore_ascii_case(host_header.trim()) {
        return true;
    }
    extra.iter().any(|e| e.trim().trim_end_matches('/').eq_ignore_ascii_case(origin.trim_end_matches('/')))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts_lose_their_port_case_brackets_and_trailing_dot() {
        assert_eq!(host_of("Relay.Local:8443"), "relay.local");
        assert_eq!(host_of("[::1]:8080"), "::1");
        assert_eq!(host_of("relay.local."), "relay.local");
        assert_eq!(host_of("192.168.1.5"), "192.168.1.5");
        assert_eq!(host_of("fe80::1"), "fe80::1");
        assert_eq!(host_of("[["), "");
    }

    #[test]
    fn an_origin_must_be_the_page_itself_or_listed() {
        assert!(origin_ok("https://relay.local:8443", "relay.local:8443", &[]));
        assert!(!origin_ok("https://evil.example", "relay.local:8443", &[]));
        assert!(!origin_ok("https://relay.local", "relay.local:8443", &[]), "another port is another origin");
        assert!(!origin_ok("null", "relay.local", &[]));
        assert!(!origin_ok("file:///x", "relay.local", &[]));
        assert!(origin_ok("https://tunnel.example.org", "relay.local", &["https://tunnel.example.org/".to_owned()]));
    }
}
