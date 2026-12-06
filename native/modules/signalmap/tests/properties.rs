//! Properties of the patch list that hold for any text: it is read without a panic, keeps within its limits, every row it keeps has a name, and the join keeps
//! every row and counts each once.

use std::collections::{BTreeMap, BTreeSet};

use quickcheck::{quickcheck, TestResult};
use relay_module_signalmap::patch;
use serde_json::json;

quickcheck! {
    fn any_text_is_read_within_its_limits(raw: String) -> bool {
        let (rows, problems) = patch::parse(&raw);
        rows.len() <= patch::MAX_ROWS
            && rows.iter().all(|r| patch::COLUMNS.iter().all(|c| r[c].as_str().is_some_and(|s| s.chars().count() <= patch::MAX_CELL)) && !r["name"].as_str().unwrap().is_empty())
            && problems.len() <= patch::MAX_ROWS + 1
    }

    fn a_name_alone_is_a_row(name: String) -> TestResult {
        let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
        if name.is_empty() || name.chars().any(char::is_control) || name.contains([',', '|']) || name.chars().count() > patch::MAX_CELL || name.eq_ignore_ascii_case("name") {
            return TestResult::discard();
        }
        let (rows, problems) = patch::parse(&format!("1,{name}"));
        TestResult::from_bool(problems.is_empty() && rows.len() == 1 && rows[0]["name"] == json!(name))
    }

    fn the_join_keeps_every_row_and_counts_it_once(names: Vec<String>, live: bool) -> bool {
        let rows: Vec<_> = names.iter().map(|n| json!({"ch": "", "name": n, "port": "", "socket": "", "upstream": ""})).collect();
        let devs = vec![json!({"name": "Box", "reachable": true, "transmit": ["Kick", "Snare"], "subscriptions": []})];
        let j = patch::join(&rows, live.then_some(devs.as_slice()), &BTreeMap::new(), &BTreeSet::new());
        let counted: i64 = j["counts"].as_object().unwrap().values().filter_map(serde_json::Value::as_i64).sum();
        j["rows"].as_array().unwrap().len() == rows.len() && counted as usize == rows.len()
    }
}
