//! `relay://<page>` links (#789): which of them name a page of the panel.
//!
//! Any web page can open one, so a link only chooses a page from this list and never carries anything else: no
//! path, query, fragment or sign-in, and no action. The panel's own sign-in and permissions still apply.

use tauri::Url;

const SCHEME: &str = "relay";

/// The panel pages a link may open: core's (`data-page` in app/templates/admin.html), then the modules'
/// (`AdminPage` ids). tests/test_deep_links.py keeps this list in step with both.
const PAGES: &[&str] = &[
    // core
    "account", "aimodels", "alerts", "appearance", "audio", "audiobus", "audit", "blocklist", "boards", "connections",
    "credentials", "health", "helpers", "modules", "network", "overlay", "panels", "recordings", "schedules",
    "screens", "security", "spare", "targets", "urls", "users",
    // modules
    "alertevents", "audio_mixers", "blackmagic", "crew", "dante", "intercom", "intercom-phones", "intercom-remote",
    "lighting", "ndi", "obs", "opensoundmeter", "parentpaging", "planningcenter", "ppcontrol", "pplive", "ppsongs",
    "prodmeshrta", "propresenter", "reaper", "remoteaccess", "signage", "signageweb", "signalmap", "talkback",
    "tallyarbiter", "unifi", "unifi_av", "unifi_console", "unifi_wifi", "wirelessmics", "youtube",
];

/// Whether a command line argument is a link of ours, allowed or not.
pub fn is_link(arg: &str) -> bool {
    arg.split_once(':').is_some_and(|(scheme, _)| scheme.eq_ignore_ascii_case(SCHEME))
}

/// The page `url` names, or `None` for a link to ignore. Windows may add a trailing slash.
pub fn page(url: &Url) -> Option<&'static str> {
    let bare = url.scheme() == SCHEME
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none()
        && url.query().is_none()
        && url.fragment().is_none()
        && matches!(url.path(), "" | "/");
    let host = url.host_str().filter(|_| bare)?;
    PAGES.iter().copied().find(|p| *p == host)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(link: &str) -> Option<&'static str> {
        Url::parse(link).ok().and_then(|u| page(&u))
    }

    #[test]
    fn a_listed_page_opens() {
        for p in PAGES {
            assert_eq!(of(&format!("relay://{p}")), Some(*p));
            assert_eq!(of(&format!("relay://{p}/")), Some(*p));
        }
        assert_eq!(of("RELAY://alerts"), Some("alerts"));
    }

    #[test]
    fn everything_else_is_ignored() {
        for link in [
            "relay://", "relay:alerts", "relay:///alerts", "relay://nothing", "relay://ALERTS", "relay://alerts/send",
            "relay://alerts//", "relay://alerts?send=1", "relay://alerts?", "relay://alerts#users", "relay://a@alerts",
            "relay://a:b@alerts", "relay://alerts:80", "relay://alerts.evil.test", "https://alerts", "relays://alerts",
        ] {
            assert_eq!(of(link), None, "{link}");
        }
    }

    #[test]
    fn links_are_told_from_other_arguments() {
        assert!(is_link("relay://nothing"));
        assert!(is_link("Relay:x"));
        assert!(!is_link("--minimized"));
        assert!(!is_link("C:\\Relay\\relay.exe"));
    }
}
