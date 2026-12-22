//! The settings and cue pages (`tests/test_lighting.py`, `test_lighting_screen.py`, `test_lighting_vista.py`, `test_lighting_lightkey.py` ported): bounded and
//! cleaned, a button's look from the shared layout schema, a page saved before #421 moved onto the grid, keys, programs and passwords.

use std::collections::HashMap;

use relay_module_lighting::layout;
use relay_module_lighting::settings::{clean_pages, clean_program, clean_programs, clean_settings, cue_ref, is_slider, new_key, passwords, public, retired_of, route, runtime_programs, with_fresh_ids};
use serde_json::{json, Value};

fn cue_of(pages: &[Value], page: usize, cue: usize) -> &Value {
    &pages[page]["cues"][cue]
}

#[test]
fn a_buttons_look_is_cleaned_by_the_layout_schema() {
    let pages = clean_pages(&json!([{"id": "p", "name": "P", "cols": 4, "rows": 3, "cues": [
        {"id": "a", "name": "A", "x": 0, "y": 0, "w": 99, "h": 0, "style": {"label": "  Walk  in ", "shape": "triangle", "bg": "red", "fg": "#ABCDEF"}}]}]), None);
    let c = cue_of(&pages, 0, 0);
    assert_eq!((c["style"]["shape"].clone(), c["style"]["bg"].clone(), c["style"]["fg"].clone()), (json!("rounded"), json!("#2b5fd9"), json!("#abcdef")), "an unknown shape and a bad colour fall back to the cue look");
    assert_eq!((c["style"]["label"].clone(), c["w"].clone(), c["h"].clone()), (json!("Walk in"), json!(4), json!(1)), "the label is tidied and the place stays inside the grid");
    let css = clean_pages(&json!([{"name": "P", "cues": [{"id": "a", "style": {"bg": "#fff;}x{"}}]}]), None);
    assert_eq!(css[0]["cues"][0]["style"]["bg"], json!("#2b5fd9"), "a colour can never carry css");
    let key_order: Vec<&str> = pages[0].as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(key_order, ["id", "name", "key_on", "key", "cols", "rows", "cues"], "keys in the order Python wrote them");
    let cue_order: Vec<&str> = c.as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(cue_order, ["id", "name", "x", "y", "w", "h", "style"]);
    let style_order: Vec<&str> = c["style"].as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(style_order, ["label", "shape", "bg", "fg", "pressed", "icon"]);
}

#[test]
fn a_page_saved_before_421_moves_onto_the_grid() {
    let old = clean_pages(&json!([{"id": "g", "name": "Grid", "cues": [
        {"id": "a", "name": "A", "label": "AAA", "shape": "circle", "color": "#112233", "text_color": "#445566", "w": 2, "h": 1},
        {"id": "b", "name": "B", "w": 1, "h": 2}, {"id": "c", "name": "C"}]}]), None);
    let a = &old[0]["cues"][0]["style"];
    assert_eq!((a["label"].clone(), a["shape"].clone(), a["bg"].clone(), a["fg"].clone()), (json!("AAA"), json!("circle"), json!("#112233"), json!("#445566")), "its flat look is kept");
    let places: Vec<(i64, i64, i64, i64)> = old[0]["cues"].as_array().unwrap().iter().map(|c| (c["x"].as_i64().unwrap(), c["y"].as_i64().unwrap(), c["w"].as_i64().unwrap(), c["h"].as_i64().unwrap())).collect();
    assert_eq!(places, [(0, 0, 2, 1), (2, 0, 1, 2), (3, 0, 1, 1)], "a grid page lays out in four columns, in order");
    assert_eq!((old[0]["cols"].clone(), old[0]["rows"].clone()), (json!(4), json!(3)), "its grid is four by at least three");

    let free = clean_pages(&json!([{"id": "f", "name": "Free", "free": true, "cues": [
        {"id": "a", "name": "A", "x": 50, "y": 50, "fw": 25, "fh": 50}, {"id": "b", "name": "B", "x": 50, "y": 50}]}]), None);
    let first = &free[0]["cues"][0];
    assert_eq!((free[0]["cols"].clone(), free[0]["rows"].clone(), first["x"].clone(), first["y"].clone(), first["w"].clone(), first["h"].clone()), (json!(8), json!(6), json!(4), json!(3), json!(2), json!(3)), "a free page goes to the nearest cells of an eight by six grid");
    let second = &free[0]["cues"][1];
    assert!(second["x"] != json!(4) || second["y"] != json!(3), "two free buttons on the same spot do not overlap after");
    assert!(free[0].get("free").is_none(), "the free option is gone");
}

#[test]
fn a_pages_key() {
    let key = "a".repeat(32);
    let pages = clean_pages(&json!([{"id": "p1", "name": "Worship", "key": key, "key_on": true, "cues": [{"id": "a", "name": "Walk-in"}]}]), None);
    assert_eq!((pages[0]["key"].clone(), pages[0]["key_on"].clone()), (json!(key), json!(true)), "a valid key is kept");
    let bad = clean_pages(&json!([{"id": "p1", "name": "W", "key": "short", "key_on": true}]), None);
    assert_eq!((bad[0]["key"].clone(), bad[0]["key_on"].clone()), (json!(""), json!(false)), "a bad key is dropped, and with it the switch");
    let saved = HashMap::from([("p1".to_owned(), "c".repeat(32))]);
    assert_eq!(clean_pages(&json!([{"id": "p1", "name": "W", "key": "b".repeat(32)}]), Some(&saved))[0]["key"], json!("c".repeat(32)), "what an editor sends cannot set the key");
    let (k1, k2) = (new_key(), new_key());
    assert!(k1.len() == 32 && k1 != k2 && k1.bytes().all(|b| b.is_ascii_hexdigit()), "the key is 128 bits of hex");
    let p = public(&json!({"pages": pages}));
    assert!(p["pages"].as_array().unwrap().iter().all(|p| p.get("key").is_none() && p["has_key"] == json!(true)), "public never carries a key");
}

#[test]
fn settings_and_pages_are_cleaned() {
    let s = clean_settings(&json!({"backend": "vista", "host": " 10.0.0.5 ", "port": 70000, "password": "pw",
        "pages": [{"name": " Worship  ", "cues": [{"id": "b", "name": "Verse"}, {"id": "b"}, {"id": "bad id"}]}, {"name": ""}, "junk"]}));
    assert_eq!((s["programs"][0]["host"].clone(), s["programs"][0]["port"].clone()), (json!("10.0.0.5"), json!(0)), "host trimmed, bad port dropped");
    assert_eq!((s["programs"].as_array().unwrap().len(), s["programs"][0]["id"].clone()), (1, json!("main")), "the flat settings from before #484 become the first program, main");
    let pages: Vec<(String, Vec<(String, String)>)> = s["pages"].as_array().unwrap().iter().map(|p| (p["name"].as_str().unwrap().to_owned(), p["cues"].as_array().unwrap().iter().map(|c| (c["id"].as_str().unwrap().to_owned(), c["name"].as_str().unwrap().to_owned())).collect())).collect();
    assert_eq!(pages, [("Worship".to_owned(), vec![("b".to_owned(), "Verse".to_owned())])], "one named page, duplicate and bad cue ids dropped");
    assert!(!s["pages"][0]["id"].as_str().unwrap().is_empty(), "a page gets an id");
    assert_eq!(clean_settings(&json!("x"))["programs"], json!([]), "junk settings are empty");
    let publics = public(&s);
    let one = &publics["programs"][0];
    assert!(one.get("password").is_none() && one["has_password"] == json!(true), "public strips the password");
    assert!(publics.get("passwords").is_none());
    assert_eq!(serde_json::from_str::<Value>(s["passwords"].as_str().unwrap()).unwrap(), json!({"main": "pw"}), "the password is stored apart, to be sealed");
    assert_eq!(s["passwords"], json!("{\"main\": \"pw\"}"), "in the form Python wrote");

    let many = clean_settings(&json!({"programs": [{"backend": "vista", "name": "Sanctuary"}, {"backend": "lightkey"}, {"id": "main", "backend": "qlcplus"}, "junk"]}));
    let named: Vec<(String, String)> = many["programs"].as_array().unwrap().iter().map(|p| (p["id"].as_str().unwrap().to_owned(), p["name"].as_str().unwrap().to_owned())).collect();
    assert_eq!(named, [("main".to_owned(), "Sanctuary".to_owned()), ("p2".to_owned(), "Lightkey (OSC, macOS)".to_owned()), ("p3".to_owned(), "QLC+ (web API)".to_owned())], "several programs get unique ids and names");
}

#[test]
fn passwords_belong_to_their_program_and_non_ascii_is_escaped_as_python_does() {
    let raw = json!({"programs": [{"id": "main", "backend": "vista"}, {"id": "p2", "backend": "vista"}], "passwords": "{\"main\": \"one\", \"gone\": \"x\", \"p2\": \"two\"}"});
    let running = runtime_programs(&raw);
    assert_eq!(running.iter().map(|p| p["password"].as_str().unwrap().to_owned()).collect::<Vec<_>>(), ["one", "two"], "each program gets its own");
    assert_eq!(passwords(&json!("not json")).len(), 0);
    assert_eq!(passwords(&json!({"main": "pw", "Bad Id": "x", "p2": ""})).len(), 1, "an invalid program id and an empty password are dropped");
    let accented = clean_settings(&json!({"programs": [{"id": "main", "backend": "vista", "password": "caf\u{e9}\"\\"}]}));
    assert_eq!(accented["passwords"], json!(r#"{"main": "caf\u00e9\"\\"}"#), "json.dumps's escapes, so a file either side wrote reads the same");
    let again = runtime_programs(&accented);
    assert_eq!(again[0]["password"], json!("caf\u{e9}\"\\"));
}

#[test]
fn a_programs_fields() {
    let c = |v: Value| clean_program(&v);
    assert_eq!((c(json!({"console": " sl "}))["console"].clone(), c(json!({"console": "bad type!"}))["console"].clone(), c(json!({}))["console"].clone()), (json!("sl"), json!("EX"), json!("EX")), "console type is cleaned");
    assert_eq!(c(json!({"console": "SL2"}))["console"], json!("SL2"));
    let fades: Vec<Value> = [json!({"fade": 1.5}), json!({"fade": 0}), json!({}), json!({"fade": -1}), json!({"fade": 99999}), json!({"fade": true}), json!({"fade": "2"})].into_iter().map(|v| c(v)["fade"].clone()).collect();
    assert_eq!(fades, [json!(1.5), json!(0.0), json!(""), json!(""), json!(""), json!(""), json!("")], "fade is kept, rounded, or blank");
    assert_eq!(c(json!({"port": 1234}))["port"], json!(1234));
    assert_eq!((c(json!({"port": true}))["port"].clone(), c(json!({"port": 1.5}))["port"].clone(), c(json!({"port": -1}))["port"].clone()), (json!(0), json!(0), json!(0)));
    assert_eq!(c(json!({"host": "no spaces/please"}))["host"], json!(""));
    assert_eq!(c(json!({"host": "-bad"}))["host"], json!(""));
    assert_eq!(c(json!({"host": "lights.local"}))["host"], json!("lights.local"));
    assert_eq!(c(json!({"backend": "bad id!"}))["backend"], json!(""));
    assert_eq!(c(json!({"id": "Main"}))["id"], json!(""), "a program id is lower case");
}

#[test]
fn programs_are_bounded_with_unique_ids() {
    let many: Vec<Value> = (0..12).map(|_| json!({"backend": "vista"})).collect();
    let ids: Vec<String> = clean_programs(&Value::Array(many)).iter().map(|p| p["id"].as_str().unwrap().to_owned()).collect();
    assert_eq!(ids, ["main", "p2", "p3", "p4", "p5", "p6", "p7", "p8"], "at most eight");
    assert_eq!(clean_programs(&json!([{"id": "a", "name": "  "}])), clean_programs(&json!([{"id": "a"}])));
    assert_eq!(clean_programs(&json!([{}]))[0]["name"], json!("Lighting program"));
    assert_eq!(cue_ref("p2", "7", false), "p2:7");
    assert_eq!(cue_ref("main", "7", true), "7");
}

#[test]
fn the_grid_places_each_item_once() {
    assert_eq!(layout::number(&json!(true), 0, 5, 3), 3, "a boolean is not a number");
    assert_eq!(layout::number(&json!(9.9), 0, 5, 3), 5);
    assert_eq!(layout::number(&json!(-2.7), -10, 5, 3), -2, "a fraction is cut toward zero");
    let items: Vec<_> = (0..5).map(|i| {
        let mut m = serde_json::Map::new();
        m.insert("id".into(), json!(i));
        m.insert("w".into(), json!(2));
        m.insert("h".into(), json!(1));
        m
    }).collect();
    let placed = layout::place(items, 2, 2);
    assert_eq!(placed.len(), 2, "a grid with no room left drops the rest");
    assert_eq!((layout::from_percent(&json!(50), &json!(50), &json!(25), &json!(20), 8, 6)), (4, 3, 2, 1));
    assert_eq!(layout::from_percent(&json!(12.5), &json!(0), &json!(0), &json!(0), 4, 4).0, 0, "a half goes to the even cell, as Python rounds");
}

#[test]
fn removing_the_first_program_never_hands_its_cues_to_the_next() {
    let two = json!({"programs": [{"id": "main", "backend": "qlcplus"}, {"id": "p2", "backend": "qlcplus"}], "bare": "main"});
    assert_eq!(route(&two, "1"), Some(("main".to_owned(), "1".to_owned())));
    let one = clean_settings(&json!({"programs": [{"id": "p2", "backend": "qlcplus"}], "bare": "main", "retired": ["main"]}));
    assert_eq!(route(&one, "1"), None, "the removed program's cue is refused");
    assert_eq!(route(&one, "p2:1"), Some(("p2".to_owned(), "1".to_owned())));
    let added = with_fresh_ids(vec![json!({"id": "p2"}), json!({"backend": "qlcplus"}), json!({"id": "main"})], &[json!({"id": "p2"})], &retired_of(&one));
    assert!(added.iter().all(|p| p["id"] != "main"), "a removed id is never given out again: {added:?}");
}

#[test]
fn a_lightkey_cue_of_the_first_program_keeps_its_colon() {
    let settings = json!({"programs": [{"id": "main", "backend": "lightkey"}]});
    assert_eq!(route(&settings, "Page:Cue"), Some(("main".to_owned(), "Page:Cue".to_owned())));
}

#[test]
fn a_level_is_not_a_button() {
    for (cue, slider) in [(json!({"id": "s14"}), true), (json!({"id": "p2:s14"}), true), (json!({"id": "gm"}), true), (json!({"id": "14"}), false),
        (json!({"id": "Page:Smoke"}), false), (json!({"id": "7", "kind": "slider"}), true), (json!({"id": "s1", "kind": "button"}), false)]
    {
        assert_eq!(is_slider(&cue), slider, "{cue}");
    }
}
