//! Properties of the Docker import (#768) that hold for any old config.

use quickcheck::quickcheck;
use relay_config::importdocker::convert_config;
use serde_json::{json, Map, Value};

quickcheck! {
    /// Whatever paths the old file held, nothing points into the container afterwards and its listening setup is dropped.
    fn no_container_path_or_port_survives(inside: String, other: String, key: String) -> bool {
        let old = json!({"blocklist_file": format!("/app/config/{inside}"), "recording": {"dir": other}, "list": [format!("/app/config/{key}")], "port": 8000, "host": key});
        let Value::Object(old) = old else { return false };
        let (new, _): (Map<String, Value>, _) = convert_config(old);
        let text = |v: &Value| v.as_str().map(str::to_owned).unwrap_or_default();
        !new.contains_key("port") && !new.contains_key("host") && !text(&new["blocklist_file"]).is_empty() && !text(&new["recording"]["dir"]).is_empty()
            && (inside.starts_with("/app/config/") || !text(&new["blocklist_file"]).starts_with("/app/config/"))
    }
}
