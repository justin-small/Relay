//! Properties of the port rules that must hold for any input, checked on random ones by quickcheck.

use std::sync::Arc;

use quickcheck::quickcheck;
use relay_server::announce::{clean_label, host_label};
use relay_server::gate::{decoded_path, is_admin_path, refuses, under, Kind, Prefixes, ADMIN_PREFIXES, INTERNAL_PREFIX};
use relay_server::listen::link;
use relay_server::netroute::route_key;
use serde_json::json;

fn prefixes() -> Prefixes {
    Prefixes { listener: vec!["/signage".to_owned()], panel: vec!["/crew".to_owned()] }
}

/// Every byte as `%XX`.
fn encode_all(s: &str) -> String {
    s.bytes().map(|b| format!("%{b:02X}")).collect()
}

quickcheck! {
    fn a_path_with_no_percent_is_read_as_it_is(s: String) -> bool {
        let plain = s.replace('%', "");
        decoded_path(&plain) == plain
    }

    fn a_fully_encoded_path_reads_back_as_the_original(s: String) -> bool {
        decoded_path(&encode_all(&s)) == s
    }

    fn a_prefix_is_under_itself_and_below_itself_but_not_a_longer_name(name: String) -> bool {
        let name: String = name.chars().filter(char::is_ascii_alphanumeric).collect();
        if name.is_empty() {
            return true; // "/" is not a prefix a module reserves; as in Python it would match every path
        }
        let p = vec![format!("/{name}")];
        under(&format!("/{name}"), &p) && under(&format!("/{name}/x"), &p) && !under(&format!("/{name}x"), &p)
    }

    fn the_apps_own_calls_are_refused_on_every_kind_of_socket(suffix: String) -> bool {
        let path = format!("{INTERNAL_PREFIX}/{suffix}");
        let module = Kind::Module(Arc::new(vec![INTERNAL_PREFIX.to_owned()]));
        [Kind::Viewer, Kind::Panel, module].iter().all(|k| refuses(k, &prefixes(), &path))
    }

    fn an_admin_path_never_answers_on_the_viewer_port(which: u8, suffix: String) -> bool {
        let base = ADMIN_PREFIXES[usize::from(which) % ADMIN_PREFIXES.len()];
        let path = format!("{base}/{suffix}");
        is_admin_path(&path) && refuses(&Kind::Viewer, &prefixes(), &path)
    }

    fn a_module_port_answers_exactly_its_own_prefix(path: String) -> bool {
        let own = vec!["/signage".to_owned()];
        let kind = Kind::Module(Arc::new(own.clone()));
        let answers = under(&path, &own) && !under(&path, &[INTERNAL_PREFIX.to_owned()]);
        refuses(&kind, &prefixes(), &path) == !answers
    }

    fn the_panel_never_serves_what_belongs_to_a_module_port(suffix: String) -> bool {
        refuses(&Kind::Panel, &prefixes(), &format!("/signage/{suffix}"))
    }

    fn a_route_key_is_a_mac_or_name_id_without_control_characters(s: String) -> bool {
        match route_key(&json!(s)) {
            Some(k) => (k.starts_with("mac:") || k.starts_with("name:")) && k.len() <= 205 && !k.chars().any(char::is_control),
            None => true,
        }
    }

    fn a_link_leaves_out_only_the_default_port(port: u16) -> bool {
        let https = link("https", "relay.local", port, "/");
        let http = link("http", "relay.local", port, "/");
        (port == 443) == !https.contains(&format!(":{port}/")) && (port == 80) == !http.contains(&format!(":{port}/"))
    }

    fn an_install_name_is_one_short_printable_label(s: String) -> bool {
        let label = clean_label(&s);
        label.len() <= 63 && !label.contains('.') && !label.chars().any(char::is_control)
    }

    fn a_host_label_is_letters_digits_and_hyphens(s: String) -> bool {
        let label = host_label(&s);
        label.starts_with("relay-") && label.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    }
}

// ------------------------------------------------------------------------------------------------ hardening (#691)

mod hardening {
    use quickcheck::quickcheck;
    use relay_server::harden::csp::{hash, inline_scripts, policy};
    use relay_server::harden::hosts::{host_of, origin_ok};
    use relay_server::harden::{Class, Limits, Rate};
    use serde_json::{json, Value};

    quickcheck! {
        fn a_host_header_reads_the_same_whatever_its_case_port_or_dot(name: String, port: u16) -> bool {
            let name: String = name.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
            if name.is_empty() {
                return true;
            }
            let plain = host_of(&name);
            host_of(&format!("{}:{port}", name.to_uppercase())) == plain && host_of(&format!("{name}.")) == plain && host_of(&plain) == plain
        }

        fn any_host_header_reads_without_panic_and_never_keeps_a_port_or_brackets(s: String) -> bool {
            let h = host_of(&s);
            !h.starts_with('[') && !h.ends_with('.')
        }

        fn a_page_is_always_its_own_origin_and_never_another_hosts(host: String, other: String) -> bool {
            let host: String = host.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '.').collect();
            let other: String = other.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '.').collect();
            if host.is_empty() || other.is_empty() || host.eq_ignore_ascii_case(&other) {
                return true;
            }
            origin_ok(&format!("https://{host}"), &host, &[]) && !origin_ok(&format!("https://{other}"), &host, &[])
        }

        fn an_origin_that_is_not_http_or_https_is_never_ok(scheme: String, host: String) -> bool {
            let scheme: String = scheme.chars().filter(char::is_ascii_alphabetic).collect();
            if scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https") {
                return true;
            }
            !origin_ok(&format!("{scheme}://{host}"), &host, std::slice::from_ref(&host))
        }

        fn finding_inline_scripts_never_panics_and_returns_slices_of_the_page(html: String) -> bool {
            inline_scripts(&html).iter().all(|s| html.contains(*s))
        }

        fn every_inline_script_a_page_carries_is_named_in_its_policy(body: String) -> bool {
            let body: String = body.chars().filter(|c| !matches!(c, '<' | '>')).collect();
            let html = format!("<p>x</p><script>{body}</script>");
            let found = inline_scripts(&html);
            found == vec![body.as_str()] && policy(&found).contains(&hash(&body))
        }

        fn limits_read_from_any_json_never_panic_and_never_fall_below_their_floors(raw: String) -> bool {
            let value: Value = serde_json::from_str(&raw).unwrap_or(Value::Null);
            let l = Limits::read(&value);
            l.header_bytes >= 8 * 1024 && l.body_bytes >= 1 && Class::ALL.iter().all(|c| l.rate(*c).count >= 1 && l.rate(*c).window.as_secs() >= 1)
        }

        fn a_zero_or_wrong_typed_limit_is_the_default(n: i64) -> bool {
            let d = Limits::default();
            let wrong = json!({"body_bytes": 0, "conns_total": "none", "rate": {"login": [0, 0], "default": "many"}, "header_timeout_s": n.min(0)});
            let l = Limits::read(&wrong);
            l.body_bytes == d.body_bytes && l.conns_total == d.conns_total && l.login == d.login && l.default == d.default && l.header_timeout == d.header_timeout
        }
    }

    #[test]
    fn a_rate_is_a_count_and_a_window() {
        assert_eq!(Rate::new(3, 60).window.as_secs(), 60);
    }
}

quickcheck! {
    fn a_helper_name_is_squeezed_short_and_never_empty(raw: String) -> bool {
        let name = relay_server::helperhub::clean_name(&serde_json::json!(raw), "Show computer");
        !name.is_empty() && name.chars().count() <= 60 && !name.contains("  ") && !name.contains('\n')
    }

    fn what_a_helper_says_it_can_do_is_only_well_formed_ids(ids: Vec<String>, ops: Vec<String>) -> bool {
        let caps: Vec<_> = ids.iter().map(|id| serde_json::json!({"id": id, "ops": ops})).collect();
        let ok = |s: &str| (1..=32).contains(&s.len()) && s.as_bytes()[0].is_ascii_lowercase() && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
        let cut = relay_server::helperhub::clean_caps(&serde_json::json!(caps));
        cut.len() <= 32 && cut.iter().all(|c| {
            ok(c["id"].as_str().unwrap_or("")) && c["ops"].as_array().is_some_and(|o| o.len() <= 64 && o.iter().all(|o| ok(o.as_str().unwrap_or(""))))
        })
    }
}

#[test]
fn well_formed_capabilities_are_kept() {
    let said = serde_json::json!([{"id": "propresenter", "version": 1, "ops": ["status", "BAD NAME", 5, "open_files"]}, {"id": "Bad Id"}, "junk", {"id": "x".repeat(40)}]);
    assert_eq!(relay_server::helperhub::clean_caps(&said), [serde_json::json!({"id": "propresenter", "version": 1, "ops": ["status", "open_files"]})]);
    let many: Vec<_> = (0..100).map(|i| serde_json::json!({"id": format!("c{i}")})).collect();
    assert_eq!(relay_server::helperhub::clean_caps(&serde_json::json!(many)).len(), 32);
}
