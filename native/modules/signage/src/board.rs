//! The widgets signage offers to Boards (`board_widgets`, `board_data` and `board_press` of `__init__.py`): what is taken over now, and a
//! button that returns every screen to its playlist.

use std::collections::BTreeMap;
use std::sync::Arc;

use relay_core::caps::Pressing;
use relay_core::module::Host;
use serde_json::{json, Map, Value};

use crate::Service;

pub fn definitions() -> Vec<Value> {
    vec![
        json!({"type": "signage.takeovers", "name": "Signage takeovers", "group": "Signage", "kind": "list", "w": 4, "h": 2, "style": {"icon": "play", "label": "Signage"},
            "fields": [{"key": "_", "type": "note", "label": "Which signage screens or groups are showing an alert push, a pushed picture or video, or a live view instead of their playlist."}]}),
        json!({"type": "signage.return", "name": "Return signage to playlist", "group": "Signage", "kind": "button", "w": 3, "h": 1,
            "style": {"icon": "arrow", "label": "Return to playlist", "bg": "#1e3a8a", "pressed": "#3b5bdb"}, "press_permission": "signage.manage",
            "fields": [{"key": "_", "type": "note", "label": "Ends every takeover. Lit while something is taken over."}]}),
    ]
}

fn names(rows: &[Value]) -> BTreeMap<i64, String> {
    rows.iter().filter_map(|r| Some((r["id"].as_i64()?, r["name"].as_str()?.to_owned()))).collect()
}

/// Which screens a takeover row covers, as words.
fn covers(row: &Value, screens: &BTreeMap<i64, String>, groups: &BTreeMap<i64, String>) -> String {
    let id = row["target_id"].as_i64().unwrap_or(0);
    let gone = || "(gone)".to_owned();
    match row["target"].as_str() {
        Some("all") => "All screens".to_owned(),
        Some("group") => format!("Group {}", groups.get(&id).cloned().unwrap_or_else(gone)),
        _ => screens.get(&id).cloned().unwrap_or_else(gone),
    }
}

/// What each signage item on a board shows now: `{item id: data}`. A database that cannot be read shows nothing taken over.
pub async fn data(service: Arc<Service>, items: Vec<Value>) -> Value {
    let st = &service.store;
    let look = async { crate::store::Result::Ok((st.takeover_rows().await?, st.screens().await?, st.groups().await?)) };
    let (taken, screens, groups) = look.await.unwrap_or_default();
    let (screens, groups) = (names(&screens), names(&groups));
    let mut out = Map::new();
    for it in &items {
        let Some(id) = it["id"].as_str() else { continue };
        match it["type"].as_str() {
            Some("signage.takeovers") => {
                let mut rows: Vec<Value> = taken.iter().map(|r| json!({"text": format!("{}: {}", covers(r, &screens, &groups), r["label"].as_str().unwrap_or("")), "current": true})).collect();
                if rows.is_empty() {
                    rows.push(json!({"text": "Every screen is playing its playlist"}));
                }
                out.insert(id.to_owned(), json!({"rows": rows}));
            }
            Some("signage.return") => {
                out.insert(id.to_owned(), json!({"lit": !taken.is_empty()}));
            }
            _ => {}
        }
    }
    Value::Object(out)
}

pub async fn press(service: Arc<Service>, host: Host, p: Pressing) -> Value {
    if p.item["type"] != "signage.return" {
        return json!({"ok": false, "error": "That button is off."});
    }
    match service.store.takeover_clear_all().await {
        Ok(n) => {
            host.note(&p.parts, "signage.takeover_clear_all", "Returned every signage screen to its playlist from a board", "", Some(json!({"cleared": n}))).await;
            json!({"ok": true})
        }
        Err(_) => json!({"ok": false, "error": "Signage could not reach its database."}),
    }
}
