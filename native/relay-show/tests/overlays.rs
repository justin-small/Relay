#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! The overlay rules, as `tests/test_overlay*.py` check them in Python.

use quickcheck::quickcheck;
use relay_show::overlays::{clean_list, defaults, resolve, slug, valid_id, validate};
use serde_json::{json, Map, Value};

fn map(v: Value) -> Map<String, Value> {
    v.as_object().cloned().unwrap()
}

#[test]
fn a_preset_is_only_defaults_and_popon_shows_finals() {
    let r = resolve(&map(json!({"preset": "SLATE", "font": "90", "mode": "popon", "safe": "99", "matte": "yes"})));
    assert_eq!((r["font"].clone(), r["align"].clone(), r["bg"].clone(), r["safe"].clone()), (json!(90), json!("left"), json!("#000000"), json!(45.0)));
    assert_eq!((r["finals"].clone(), r["matte"].clone(), r["plate"].clone()), (json!(true), json!(true), json!(0.0)));
    assert_eq!(resolve(&Map::new()), defaults());
}

#[test]
fn bad_values_keep_the_default() {
    let r = resolve(&map(json!({"lines": "many", "font": "inf", "plate": "nan", "color": "#12345", "bg": "url(x)", "lang": "KLINGON", "stream": "x"})));
    assert_eq!(r, defaults());
    assert_eq!(resolve(&map(json!({"bg": "abc", "lines": 99.9, "w": -4})))["bg"], "#ABC");
    assert_eq!(resolve(&map(json!({"bg": "Navy"})))["bg"], "Navy");
}

#[test]
fn names_make_ids_that_do_not_collide() {
    assert_eq!(slug("  Stream – Spanish! "), "stream-spanish");
    assert_eq!(slug("日本"), "overlay");
    assert_eq!(validate(&map(json!({"name": ""})), &[], None), Err("name"));
    assert_eq!(validate(&map(json!({"name": "x".repeat(61)})), &[], None), Err("name_long"));
    assert_eq!(validate(&map(json!({"name": "a", "id": "No Spaces"})), &[], None), Err("id"));
    let long = "a".repeat(40);
    let made = validate(&map(json!({"name": long})), std::slice::from_ref(&long), None).unwrap();
    assert_eq!(made["id"], format!("{}-2", "a".repeat(37)));
    let listed = clean_list(&json!([{"id": "a", "name": "A"}, 3, {"name": ""}, {"id": "a", "name": "again"}]));
    assert_eq!(listed, [json!({"id": "a", "name": "A", "settings": {}})]);
}

quickcheck! {
    /// Nothing typed into a URL reaches the page unchecked, and cleaning is stable.
    fn whatever_is_typed_resolves_to_safe_values(key: u8, value: String) -> bool {
        let keys: Vec<String> = defaults().keys().cloned().collect();
        let key = &keys[usize::from(key) % keys.len()];
        let r = resolve(&Map::from_iter([(key.clone(), json!(value))]));
        let safe = r.values().filter_map(Value::as_str).all(|s| s.chars().all(|c| c.is_ascii_alphanumeric() || c == '#' || c == '_' || c == '-'));
        safe && resolve(&r) == r
    }

    fn a_slug_is_always_a_valid_id(name: String) -> bool {
        valid_id(&slug(&name))
    }
}
