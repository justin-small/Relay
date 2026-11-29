//! The crew templates (`app/modules/crew/templates`) render in minijinja the way the crew module hands them a context (#683): the crew page with its tabs
//! and tools, the join page and a notification's own link, with the module's tab templates included from other files.

use std::path::{Path, PathBuf};

use relay_server::pages::Pages;
use serde_json::json;

fn app_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../app")
}

fn tabs() -> serde_json::Value {
    json!([
        {"id": "chat", "title": "Chat", "template": "crew/chat.html"},
        {"id": "checklists", "title": "Checklists", "template": "crew/checklists.html"},
        {"id": "resources", "title": "Resources", "template": "crew/resources.html"},
        {"id": "activity", "title": "Activity", "template": "crew/activity.html"},
        {"id": "nosound", "title": "No sound?", "template": "crew/nosound.html"},
    ])
}

#[test]
fn the_crew_page_draws_its_tabs_its_tools_and_who_is_signed_in() {
    let pages = Pages::new(&app_dir());
    let html = pages
        .render(
            "crew/crew.html",
            &json!({"app_name": "Sunday Crew", "show_plan": true, "user": {"id": 2, "name": "Ben Member", "username": "ben", "role": "member"}, "crew_role": "FOH",
                    "tools": [{"title": "Crew", "note": "", "path": "/crew"}, {"title": "Intercom", "note": "Talk to the booth", "path": "/intercom"}],
                    "tabs": tabs(), "module_scripts": ["crew/chat.js", "crew/checklists.js"], "module_styles": ["crew/crew.css"]}),
        )
        .expect("the crew page renders");
    assert!(html.contains("<title>Sunday Crew</title>"));
    assert!(html.contains("Hello, Ben"), "the first name greets");
    assert!(html.contains(">BM</button>"), "the initials are in the settings button");
    for id in ["chat", "checklists", "resources", "nosound"] {
        assert!(html.contains(&format!("id=\"tab-{id}\"")), "a bar tab for {id}");
    }
    assert!(html.contains("data-open=\"activity\""), "the activity tab is behind Settings, not on the bar");
    assert!(html.contains("href=\"/intercom\"") && html.contains("Talk to the booth"), "another module's tool is linked");
    assert!(!html.contains("href=\"/crew\"><span><b>Crew"), "the crew page does not link to itself");
    assert!(html.contains("window.RELAY_CREW = { plan: true }"));
    assert!(html.contains("id=\"panel-chat\""), "each tab's own template is drawn inside its panel");
}

#[test]
fn the_join_page_and_a_notifications_own_link_render() {
    let pages = Pages::new(&app_dir());
    let join = pages.render("crew/join.html", &json!({"app_name": "Sunday Crew", "crew_url": "https://10.0.0.5:8443/crew", "have_cert": true})).expect("join renders");
    assert!(join.contains("Join Sunday Crew") && join.contains("/crew-join/relay.crt") && join.contains("https://10.0.0.5:8443/crew"));
    let no_cert = pages.render("crew/join.html", &json!({"app_name": "Sunday Crew", "crew_url": "", "have_cert": false})).expect("join renders without a certificate");
    assert!(!no_cert.contains("Download the certificate"));

    let note = |ctx: serde_json::Value| pages.render("crew/notification.html", &ctx).expect("notification renders");
    let open = note(json!({"app_name": "Crew", "found": true, "message": "Load in <now>", "sender": "Ada", "sent_ts": 1_795_000_000, "confirmed": false}));
    assert!(open.contains("NOTIFICATION") && open.contains("From Ada") && open.contains("Load in &lt;now&gt;"), "the message is text, never markup");
    assert!(open.contains("urgent"), "an unread one buzzes");
    let read = note(json!({"app_name": "Crew", "found": true, "message": "Load in", "sender": "", "sent_ts": 1_795_000_000, "confirmed": true}));
    assert!(read.contains("READ") && read.contains("From the booth") && !read.contains("urgent"));
    let gone = note(json!({"app_name": "Crew", "found": false, "message": "", "sender": "", "sent_ts": 0, "confirmed": false}));
    assert!(!gone.contains("NOTIFICATION"));
}
