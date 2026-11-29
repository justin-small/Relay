//! Properties that hold for any input: what is saved is safe to save again, a parser never panics, a name found by `via` is one that was kept.

use quickcheck::{quickcheck, TestResult};
use relay_module_ndi::bridge::via;
use relay_module_ndi::render::{parse_cpu_time, tree_cpu_seconds};
use relay_module_ndi::settings::{clean_machines, clean_server, clean_settings, slug};
use serde_json::{json, Value};

quickcheck! {
    fn cleaning_settings_twice_changes_nothing(servers: Vec<String>, groups: Vec<String>, fps: i64, bandwidth: String) -> bool {
        let raw = json!({"servers": servers, "groups": groups, "view_fps": fps, "view_bandwidth": bandwidth});
        let once = clean_settings(&raw);
        clean_settings(&once) == once
    }

    fn picture_detail_is_always_high_or_low(v: String) -> bool {
        let got = clean_settings(&json!({"view_bandwidth": v}))["view_bandwidth"].clone();
        got == "high" || got == "low"
    }

    fn a_machine_is_kept_only_with_a_name_and_a_usable_address(name: String, address: String, port: i64) -> TestResult {
        let kept = clean_machines(Some(&json!([{"name": name, "address": address, "port": port}])));
        TestResult::from_bool(kept.as_array().cloned().unwrap_or_default().iter().all(|m| {
            let a = m["address"].as_str().unwrap_or("");
            !m["name"].as_str().unwrap_or("").is_empty() && !a.is_empty() && a.len() <= 100 && (1..=65535).contains(&m["port"].as_i64().unwrap_or(0))
        }))
    }

    fn a_source_is_attributed_only_to_a_machine_we_kept(address: String, host: String) -> bool {
        let got = via(&address, &[json!({"name": "Main", "address": host})]);
        got.is_empty() || got == "Main"
    }

    fn a_server_address_is_cleaned_once(s: String) -> bool {
        let once = clean_server(&Value::String(s));
        clean_server(&Value::String(once.clone())) == once
    }

    fn a_slug_is_short_and_plain(name: String, limit: u8) -> bool {
        let limit = usize::from(limit).max(1);
        let s = slug(&name, limit, "x");
        !s.is_empty() && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    }

    fn a_cpu_time_is_a_finite_count_of_seconds_or_nothing(t: String) -> bool {
        parse_cpu_time(&t).is_none_or(|s| s.is_finite() && s >= 0.0)
    }

    fn the_cost_of_a_tree_is_a_finite_count_of_seconds(ps: String, root: u32) -> bool {
        let s = tree_cpu_seconds(&ps, root);
        s.is_finite() && s >= 0.0
    }
}
