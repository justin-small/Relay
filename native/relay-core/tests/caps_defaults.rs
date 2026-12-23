#![allow(clippy::unwrap_used, reason = "a test panics to fail")]
//! What a capability does when a provider says nothing (the trait defaults), how refs are read, and who a `Caller` is: the parts of
//! `caps` and `access` that mutation testing found no test for.

use relay_core::access::Caller;
use relay_core::caps::{channel_id, map_address, parse_item, position_ref, team_of, team_ref, AlertButtons, Channel, ChannelCatalog, Described, DirItem, Directory, PanelDirectory, StreamBoard, StreamEntry, TallyBoard};
use serde_json::{json, Value};

#[test]
fn a_caller_is_shown_by_name_else_username_and_can_only_what_it_holds() {
    let mut c = Caller { username: "jo".into(), ..Caller::default() };
    assert_eq!(c.shown(), "jo");
    c.name = "Jo Smith".into();
    assert_eq!(c.shown(), "Jo Smith");
    c.permissions.insert("crew.use".into());
    assert!(c.can("crew.use"));
    assert!(!c.can("crew.edit"));
}

struct Panels;
impl PanelDirectory for Panels {
    fn known(&self, _: &str) -> bool {
        true
    }
    fn control_key(&self, _: &str) -> Option<String> {
        None
    }
    fn service(&self, _: &str) -> Value {
        json!({})
    }
    fn display_name(&self, _: &str) -> String {
        String::new()
    }
}

struct Board;
impl StreamBoard for Board {
    fn publish(&self, _: &str, _: StreamEntry) -> Result<(), &'static str> {
        Ok(())
    }
    fn clear(&self, _: &str) {}
}
impl TallyBoard for Board {
    fn publish(&self, _: &str, _: Vec<Value>) {}
    fn clear(&self, _: &str) {}
}
impl AlertButtons for Board {
    fn buttons(&self) -> Vec<(String, String)> {
        Vec::new()
    }
    fn exists(&self, _: &str) -> bool {
        true
    }
    fn is_on(&self, _: &str) -> bool {
        true
    }
    fn press(&self, _: &str, _: &str) -> bool {
        true
    }
}

struct Channels;
impl ChannelCatalog for Channels {
    fn by_ref(&self, _: &str) -> Option<Channel> {
        None
    }
    fn audio(&self) -> Vec<Channel> {
        Vec::new()
    }
}

#[test]
fn the_last_on_air_answer_is_held_while_unknown_but_not_for_ever() {
    use relay_core::caps::{HeldAir, ON_AIR_HOLD_S};
    let mut air = HeldAir::default();
    assert_eq!(air.read(None, 0.0), None, "nothing said yet");
    assert_eq!(air.read(Some(true), 1.0), Some(true));
    assert_eq!(air.read(None, 10.0), Some(true));
    assert_eq!(air.read(None, 9.0 + ON_AIR_HOLD_S), Some(true));
    assert_eq!(air.read(None, 10.0 + ON_AIR_HOLD_S), Some(false), "given up on");
    assert_eq!(air.read(Some(true), 2000.0), Some(true));
    assert_eq!(air.read(None, 2001.0), Some(true), "the limit starts again");
}

#[test]
fn a_provider_that_says_nothing_gets_the_quiet_answer() {
    assert_eq!(Panels.timers("p1"), None, "a panel follows the global timers");
    assert_eq!(StreamBoard::on_air(&Board), Some(false), "a board that cannot be read says no");
    assert!(!Board.others_on_air("youtube"));
    assert!(TallyBoard::cameras(&Board).is_empty(), "no cameras");
    assert!(!Board.cancel("any"), "an alert button that cannot cancel says so");
    assert!(Channels.refs("dante").is_empty());
}

struct Dir(Vec<DirItem>);
impl Directory for Dir {
    fn positions(&self) -> Vec<DirItem> {
        self.0.clone()
    }
    fn describe(&self, _: &str, saved: &str) -> Described {
        Described { name: saved.to_owned(), missing: false, unmatched: false }
    }
    fn knows(&self, _: &str) -> bool {
        false
    }
}

fn item(reference: &str, name: &str, missing: bool) -> DirItem {
    DirItem { reference: reference.into(), name: name.into(), parent: String::new(), team: String::new(), missing }
}

#[test]
fn a_position_is_found_by_name_only_when_exactly_one_present_one_has_it() {
    let dir = Dir(vec![
        item("p1", "Band Leader", false),
        item("p2", "Band Leader", true),
        item("p3", "Drums", false),
        item("p4", "Vocals", false),
        item("p5", "vocals", false),
        item("p6", "Gone", true),
    ]);
    assert_eq!(dir.match_name("position", "band leader").as_deref(), Some("p1"), "a missing one with the same name does not count");
    assert_eq!(dir.match_name("position", "Drums").as_deref(), Some("p3"));
    assert_eq!(dir.match_name("position", "Vocals"), None, "two have it");
    assert_eq!(dir.match_name("position", "Gone"), None, "only a missing one");
    assert_eq!(dir.match_name("position", "Nobody"), None);
    assert_eq!(dir.match_name("team", "Drums"), None, "teams are listed apart");
    assert!(dir.item("p1").is_none(), "a provider that does not cache says it never heard");
}

#[test]
fn a_team_or_position_ref_has_three_parts() {
    assert_eq!(parse_item("position:pco:12/34"), Some(("position", "pco", "12/34")));
    assert_eq!(parse_item("team:pco:12"), Some(("team", "pco", "12")));
    assert_eq!(parse_item("team:pco:"), None, "no id");
    assert_eq!(parse_item("team::12"), None, "no provider");
    assert_eq!(parse_item("other:pco:12"), None, "not a team or position");
    assert_eq!(parse_item("team:pco"), None);
    assert_eq!(parse_item("team"), None);
}

#[test]
fn a_positions_team_is_the_part_before_the_slash() {
    assert_eq!(team_of("team:pco:12").as_deref(), Some("team:pco:12"));
    assert_eq!(team_of("position:pco:12/34").as_deref(), Some("team:pco:12"));
    assert_eq!(team_of("position:xyz:7/9").as_deref(), Some("team:xyz:7"), "the provider is kept");
    assert_eq!(team_of("junk"), None);
}

#[test]
fn a_channel_ref_is_channel_relay_and_a_number() {
    assert_eq!(channel_id("channel:relay:5"), Some(5));
    assert_eq!(channel_id("channel:relay:0"), Some(0));
    for bad in ["channel:other:5", "chan:relay:5", "channel:relay:", "channel:relay:5x", "channel:relay:-1", "channel:relay", "channel:relay:5:6", "5", ""] {
        assert_eq!(channel_id(bad), None, "{bad:?}");
    }
}

#[test]
fn a_configured_address_is_an_ip_or_a_host_and_empty_is_neither() {
    assert_eq!(map_address("10.0.0.5"), json!({"ip": "10.0.0.5"}));
    assert_eq!(map_address("  10.0.0.5 "), json!({"ip": "10.0.0.5"}), "spaces are trimmed");
    assert_eq!(map_address("::1"), json!({"ip": "::1"}));
    assert_eq!(map_address("booth.local"), json!({"host": "booth.local"}));
    assert_eq!(map_address(""), json!({}));
    assert_eq!(map_address("   "), json!({}));
}

#[test]
fn a_team_or_position_ref_is_built_from_its_ids() {
    assert_eq!(team_ref("12"), "team:pco:12");
    assert_eq!(position_ref("12", "34"), "position:pco:12/34");
    assert_eq!(parse_item(&position_ref("12", "34")), Some(("position", "pco", "12/34")));
}
