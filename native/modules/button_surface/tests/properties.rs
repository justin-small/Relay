//! Whatever config.json holds, what comes out of it is safe to draw and press.

use quickcheck::quickcheck;
use relay_module_button_surface::settings::{clean_stored, validate, MAX_BUTTONS};
use serde_json::{json, Value};

fn row((id, label, url, kind, number): (String, String, String, bool, i64)) -> Value {
    json!({"id": id, "label": label, "colour": "", "type": if kind { "companion" } else { "webhook" }, "url": url,
        "page": number, "row": number, "column": number})
}

quickcheck! {
    fn cleaned_settings_are_a_fixed_point_with_unique_ids(companion: String, rows: Vec<(String, String, String, bool, i64)>) -> bool {
        let raw = json!({"companion": companion, "buttons": rows.into_iter().map(row).collect::<Vec<_>>()});
        let clean = clean_stored(&raw);
        let buttons = clean["buttons"].as_array().cloned().unwrap_or_default();
        let mut ids: Vec<&str> = buttons.iter().filter_map(|b| b["id"].as_str()).filter(|i| !i.is_empty()).collect();
        ids.sort_unstable();
        ids.dedup();
        buttons.len() <= MAX_BUTTONS && ids.len() == buttons.len() && clean_stored(&clean) == clean && validate(&clean) == Ok(clean.clone())
    }
}
