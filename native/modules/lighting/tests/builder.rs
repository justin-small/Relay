//! The show builder: what it adds to a show file, what it refuses, and that no input makes it panic.

use std::collections::HashMap;

use quickcheck::quickcheck;
use relay_module_lighting::builder::{build, channel_value, read};
use serde_json::json;

const SHOW: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE Workspace>
<Workspace xmlns="http://www.qlcplus.org/Workspace">
 <Engine>
  <Fixture><Universe>0</Universe><Name>Par</Name><ID>0</ID><Address>0</Address><Channels>5</Channels></Fixture>
  <Fixture><Universe>0</Universe><Name>Mover</Name><ID>3</ID><Address>5</Address><Channels>2</Channels></Fixture>
  <Function ID="7" Type="Scene" Name="Old"/>
 </Engine>
 <VirtualConsole/>
</Workspace>
"#;

/// The par is dimmer, red, green, blue, white and a reset QLC+ describes as it does a dimmer; the mover is pan and tilt. The builder leaves the reset,
/// pan and tilt alone.
fn types() -> HashMap<u32, Vec<String>> {
    let par = ["0.#000000", "0.#FF0000", "0.#00FF00", "0.#0000FF", "0.#FFFFFF", "0.#000000"];
    HashMap::from([(0, par.map(str::to_owned).to_vec()), (3, vec!["4".to_owned(), "5".to_owned()])])
}

#[test]
fn reads_the_fixtures_and_functions() {
    let show = read(SHOW).unwrap();
    assert_eq!(show.fixtures.iter().map(|f| (f.id, f.address, f.channels)).collect::<Vec<_>>(), [(0, 0, 5), (3, 5, 2)]);
    assert_eq!(show.functions.iter().map(|f| (f.id, f.name.as_str())).collect::<Vec<_>>(), [(7, "Old")]);
    assert!(read("<Other/>").is_err());
    // Any DTD but QLC+'s own line is refused, so no entity is ever expanded.
    assert!(read(r#"<!DOCTYPE Workspace [<!ENTITY a "b">]><Workspace><Engine></Engine></Workspace>"#).is_err());
}

#[test]
fn adds_a_scene_a_chaser_and_a_show_and_changes_nothing_else() {
    let show = read(SHOW).unwrap();
    let spec = json!({
        "scenes": [{"name": "Red & low", "color": "#ff0000", "level": 50, "fade": 1.5}],
        "chasers": [{"name": "Pulse", "steps": ["Red & low", "Old"], "hold": 2}],
        "show": {"name": "Song", "steps": [{"use": "Pulse", "start": 0, "seconds": 10}, {"use": "Red & low", "start": 4, "seconds": 2}]},
    });
    let out = build(&show, &spec, &types()).unwrap();
    assert!(out.contains(r#"<Function ID="8" Type="Scene" Name="Red &amp; low" Path="Relay">"#));
    assert!(out.contains(r#"<Speed FadeIn="1500""#));
    assert!(out.contains(r#"<FixtureVal ID="0">0,128,1,255,2,0,3,0,4,0</FixtureVal>"#));
    assert!(!out.contains(r#"FixtureVal ID="3""#));
    assert!(out.contains(r#"<Step Number="1" FadeIn="0" Hold="2000" FadeOut="0">7</Step>"#));
    // The scene on the timeline is wrapped in a chaser, on a second track since it overlaps the first step.
    assert!(out.contains(r#"<ShowFunction ID="9" StartTime="0" Duration="10000""#));
    assert!(out.contains(r#"<ShowFunction ID="10" StartTime="4000" Duration="2000""#));
    assert!(out.contains(r#"Name="Track 2""#));
    // Everything the file had is still there, and the result is still a show file.
    let added = out.find(r#"  <Function ID="8""#).unwrap();
    let end = SHOW.find("</Engine>").unwrap();
    assert_eq!(&out[..added], &SHOW[..added]);
    assert!(out.ends_with(&SHOW[end..]));
    assert_eq!(read(&out).unwrap().functions.len(), 5);
}

#[test]
fn every_output_of_a_dimmer_pack_is_set() {
    let pack = HashMap::from([(0, vec!["0.#000000".to_owned(); 4])]);
    let out = build(&read(SHOW).unwrap(), &json!({"scenes": [{"name": "Up", "color": "#ffffff"}]}), &pack).unwrap();
    assert!(out.contains(r#"<FixtureVal ID="0">0,255,1,255,2,255,3,255</FixtureVal>"#));
}

#[test]
fn refuses_what_it_cannot_write() {
    let show = read(SHOW).unwrap();
    let scene = json!({"name": "A", "color": "#ffffff"});
    for spec in [
        json!({}),
        json!({"scenes": [{"name": "Old", "color": "#ffffff"}]}),
        json!({"scenes": [{"name": "A", "color": "red"}]}),
        json!({"scenes": [{"name": "A", "color": "#ffffff", "level": 101}]}),
        json!({"scenes": [{"name": "A", "color": "#ffffff", "fixtures": [3]}]}),
        json!({"chasers": [{"name": "C", "steps": ["Missing"]}]}),
        json!({"chasers": [{"name": "C", "steps": []}]}),
        json!({"scenes": [scene], "show": {"name": "S", "steps": [{"use": "A", "seconds": 0}]}}),
        json!({"scenes": [scene], "show": {"name": "S", "steps": [{"use": "A", "start": -1}]}}),
    ] {
        assert!(build(&show, &spec, &types()).is_err(), "{spec}");
    }
}

#[test]
fn colours_become_channel_values() {
    let white = (255, 255, 255);
    assert_eq!(channel_value("0.#000000", white, 100, true), Some(100));
    assert_eq!(channel_value("0.#FF0000", (200, 0, 0), 100, true), Some(200));
    assert_eq!(channel_value("0.#FF0000", (200, 0, 0), 51, false), Some(40));
    assert_eq!(channel_value("0.#FF7E00", white, 255, true), Some(0));
    assert_eq!(channel_value("0.#FF7E00", (255, 128, 0), 255, true), Some(255));
    assert_eq!(channel_value("5", white, 255, true), None);
    assert_eq!(channel_value("", white, 255, true), None);
}

quickcheck! {
    fn no_file_or_name_panics(text: String, name: String) -> bool {
        let _ = read(&text);
        let _ = read(&SHOW.replace("Old", &text));
        let show = read(SHOW).unwrap();
        match build(&show, &json!({"scenes": [{"name": name, "color": "#102030"}]}), &types()) {
            // Whatever name is accepted still leaves a file that reads back.
            Ok(out) => read(&out).is_ok(),
            Err(_) => true,
        }
    }
}
