//! The Content-Security-Policy for HTML pages (#691).
//!
//! Relay's pages are its own scripts and styles; the exceptions are a handful of small inline `<script>` blocks (the theme flash
//! guard, the data a page hands its script). Rather than allow all inline script, the policy lists the SHA-256 of each inline script
//! the page really carries, so an injected script has no hash and does not run. Inline `style` attributes are everywhere in the
//! templates, so styles allow `'unsafe-inline'`; the script rule is the one that stops injection.

use base64::Engine;
use sha2::{Digest, Sha256};

/// The body of each inline script in `html` that the browser would run (a `src` script, JSON data and templates are not).
pub fn inline_scripts(html: &str) -> Vec<&str> {
    let lower = html.to_ascii_lowercase();
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(open) = lower[at..].find("<script") {
        let tag_start = at + open;
        // `<scripts` or `<script-x` is not a script tag.
        let after = lower.as_bytes().get(tag_start + 7).copied().unwrap_or(b'>');
        if !(after == b'>' || after.is_ascii_whitespace() || after == b'/') {
            at = tag_start + 7;
            continue;
        }
        let Some(tag_end) = lower[tag_start..].find('>').map(|i| tag_start + i) else { break };
        let attrs = &lower[tag_start + 7..tag_end];
        let body_start = tag_end + 1;
        let Some(close) = lower[body_start..].find("</script").map(|i| body_start + i) else { break };
        at = close + 8;
        if attrs.contains("src=") {
            continue;
        }
        if let Some(t) = attrs.split("type=").nth(1) {
            let t = t.trim_start_matches(['"', '\'']);
            let kind = t.split(['"', '\'', ' ', '>']).next().unwrap_or("");
            if !(kind.is_empty() || kind == "module" || kind.contains("javascript") || kind.contains("ecmascript")) {
                continue;
            }
        }
        found.push(&html[body_start..close]);
    }
    found
}

pub fn hash(script: &str) -> String {
    format!("'sha256-{}'", base64::engine::general_purpose::STANDARD.encode(Sha256::digest(script.as_bytes())))
}

/// The policy for a page whose inline scripts are `scripts`.
pub fn policy(scripts: &[&str]) -> String {
    let mut hashes: Vec<String> = scripts.iter().map(|s| hash(s)).collect();
    hashes.sort();
    hashes.dedup();
    let script_src = if hashes.is_empty() { "'self'".to_owned() } else { format!("'self' {}", hashes.join(" ")) };
    format!(
        "default-src 'self'; script-src {script_src}; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; media-src 'self' data: blob:; \
         font-src 'self' data:; connect-src 'self'; worker-src 'self' blob:; frame-src 'self'; object-src 'none'; base-uri 'self'; \
         form-action 'self'; frame-ancestors 'self'"
    )
}

/// A policy source for every port of the name in a request's `Host`: Relay's own pages on its other ports. `None` for a name a policy
/// cannot hold: an IPv6 address, or anything that is not a plain name.
pub fn any_port_of(host: &str) -> Option<String> {
    let name = super::hosts::host_of(host);
    let plain = !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-');
    plain.then(|| format!("{name}:*"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_plain_name_becomes_a_source_with_any_port() {
        assert_eq!(any_port_of("10.0.0.5:8080").as_deref(), Some("10.0.0.5:*"));
        assert_eq!(any_port_of("Relay.local").as_deref(), Some("relay.local:*"));
        for bad in ["", ":80", "[fe80::1]:80", "*", "a b", "a;script-src *", "a,b", "'self'", "a/b"] {
            assert_eq!(any_port_of(bad), None, "{bad}");
        }
    }

    #[test]
    fn only_scripts_the_browser_would_run_are_hashed() {
        let html = r#"<script src="/a.js"></script><script>var a=1;</script><script id="d" type="application/json">{"x":1}</script>
            <script type="module">import 'x';</script><SCRIPT>b()</SCRIPT><scripts>no</scripts>"#;
        assert_eq!(inline_scripts(html), vec!["var a=1;", "import 'x';", "b()"]);
    }

    #[test]
    fn the_policy_names_each_inline_script_once_and_allows_no_other() {
        let p = policy(&["a()", "a()", "b()"]);
        assert_eq!(p.matches("sha256-").count(), 2);
        assert!(p.contains("script-src 'self' 'sha256-"));
        assert!(!p.contains("script-src 'self' 'unsafe-inline'"));
        assert!(policy(&[]).contains("script-src 'self';"));
    }
}
