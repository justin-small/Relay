//! `--church`: a whole Sunday service in place of the one-song plan, so Relay's pages are as full as a real church's. The visual
//! tests run against it (docs/visual-testing.md). Every name and word here is made up.

use serde_json::{json, Value};

/// Name, position, team, and whether they confirmed (C), have not answered (U) or declined (D).
const PEOPLE: [(&str, &str, &str, &str); 11] = [
    ("Sarah Lindqvist", "Worship Leader", "Vocals", "C"),
    ("Marcus Adeyemi", "Vocals", "Vocals", "C"),
    ("Priya Raman", "Vocals", "Vocals", "C"),
    ("Kim Alvarez", "Drums", "Band", "C"),
    ("Jordan Reyes", "Bass", "Band", "C"),
    ("Eli Brookside", "Keys", "Band", "U"),
    ("Noah Kimura", "Electric Guitar", "Band", "C"),
    ("Grace Oyelaran", "Front of House", "Production", "C"),
    ("Ben Walkowski", "ProPresenter", "Production", "C"),
    ("Ava Thornbury", "Camera 1", "Production", "D"),
    ("Daniel Moorcroft", "Host", "Speaking", "C"),
];

/// Title, kind, seconds, and where in the service.
const ITEMS: [(&str, &str, u32, &str); 11] = [
    ("Pre-service countdown", "item", 300, "pre"),
    ("Welcome and announcements", "item", 240, "during"),
    ("Morning Light", "song", 300, "during"),
    ("River of Mercy", "song", 330, "during"),
    ("Every Good Gift", "song", 360, "during"),
    ("Pastoral prayer", "item", 180, "during"),
    ("Message", "header", 0, "during"),
    ("Sermon: No Condemnation", "item", 2100, "during"),
    ("Response song: Come Home", "song", 270, "during"),
    ("Benediction", "item", 90, "during"),
    ("Postlude", "item", 300, "post"),
];
/// The item that is LIVE: the sermon.
const LIVE: usize = 7;

pub const SCENES: [&str; 5] = ["Walk-in", "Worship", "Message", "Announcements", "End card"];

pub const SONG: &str = "Morning Light";

pub fn slides() -> Vec<(&'static str, Vec<&'static str>)> {
    vec![
        ("Verse 1", vec!["First line of the first verse\nsecond line of the first verse", "Third line of the first verse\nfourth line of the first verse"]),
        ("Chorus", vec!["Everyone sings the chorus\nall of the room together", "The chorus comes around\nand ends on this line"]),
        ("Verse 2", vec!["First line of the second verse\nsecond line of the second verse"]),
    ]
}

/// The minute this church was opened in. Every time in the plan counts from it, so the service goes on as time passes.
fn opened() -> jiff::Timestamp {
    static OPENED: std::sync::OnceLock<jiff::Timestamp> = std::sync::OnceLock::new();
    *OPENED.get_or_init(|| jiff::Timestamp::from_second(jiff::Timestamp::now().as_second() / 60 * 60).unwrap_or_default())
}

/// A time `minutes` from then, as Planning Center writes it.
fn at(minutes: i64) -> String {
    opened().checked_add(jiff::SignedDuration::from_mins(minutes)).map_or_default(|t| t.strftime("%Y-%m-%dT%H:%M:%SZ").to_string())
}

/// How many minutes ago the service began.
const BEGAN: i64 = 30;

/// The church is where it was between two and three in the afternoon when it opened: a service near midnight would be another day's.
fn zone() -> String {
    format!("Etc/GMT{:+}", opened().as_second() / 3600 % 24 - 14)
}

fn entry(id: &str, kind: &str, attributes: &Value, relationships: &Value) -> Value {
    json!({"id": id, "type": kind, "attributes": attributes, "relationships": relationships, "links": {}})
}

fn listing(data: &[Value], included: &[Value]) -> Value {
    json!({"meta": {"total_count": data.len(), "count": data.len()}, "data": data, "included": included, "links": {}})
}

/// The LIVE times of one item, as minutes from now.
fn item_time(plan: &str, index: usize, from: Option<i64>, to: Option<i64>) -> Value {
    entry(
        &format!("{plan}{index}9"),
        "ItemTime",
        &json!({"exclude": false, "live_start_at": from.map(at), "live_end_at": to.map(at)}),
        &json!({"item": {"data": {"type": "Item", "id": format!("{plan}{index}")}}, "plan_time": {"data": {"type": "PlanTime", "id": format!("{plan}02")}}}),
    )
}

fn items(plan: &str) -> Value {
    let (mut data, mut included, mut minute) = (Vec::new(), Vec::new(), -BEGAN);
    for (i, (title, kind, seconds, position)) in ITEMS.iter().enumerate() {
        let id = format!("{plan}{i}");
        let song = *kind == "song";
        let links = if song {
            json!({"song": {"data": {"id": format!("2{i}"), "type": "Song"}}, "arrangement": {"data": {"id": format!("3{i}"), "type": "Arrangement"}}})
        } else {
            json!({})
        };
        let key = song.then_some("D");
        data.push(entry(&id, "Item", &json!({"title": title, "item_type": kind, "length": seconds, "sequence": i + 1, "service_position": position, "description": "", "key_name": key}), &links));
        if song {
            let note = json!({"category_name": "Vocals", "content": "Sarah leads; Marcus sings harmony on the chorus"});
            included.push(entry(&format!("{id}8"), "ItemNote", &note, &json!({"item": {"data": {"type": "Item", "id": id}}})));
        }
        if *position == "during" && *kind != "header" && i <= LIVE {
            let end = minute + i64::from(*seconds) / 60;
            included.push(item_time(plan, i, Some(minute), (i < LIVE).then_some(end)));
            minute = end;
        }
    }
    listing(&data, &included)
}

fn team() -> Value {
    let teams = ["Vocals", "Band", "Production", "Speaking"];
    let team_id = |name: &str| teams.iter().position(|t| *t == name).map(|i| format!("4{i}"));
    let people: Vec<Value> = PEOPLE
        .iter()
        .enumerate()
        .map(|(i, (name, position, team, status))| {
            entry(
                &format!("6{i}"),
                "PlanPerson",
                &json!({"name": name, "status": status, "team_position_name": position, "photo_thumbnail": ""}),
                &json!({"team": {"data": {"type": "Team", "id": team_id(team)}}, "person": {"data": {"type": "Person", "id": (500 + i).to_string()}}, "times": {"data": []}}),
            )
        })
        .collect();
    let teams: Vec<Value> = teams.iter().enumerate().map(|(i, name)| entry(&format!("4{i}"), "Team", &json!({"name": name}), &json!({}))).collect();
    listing(&people, &teams)
}

/// A service type's plan for today, with its rehearsal and its service.
fn plan(service_type: &str) -> (Value, Vec<Value>) {
    let (id, start) = (format!("{service_type}00"), -BEGAN);
    let time = |suffix: &str, kind: &str, name: &str, from: i64, to: i64, live: Option<String>| {
        entry(&format!("{id}{suffix}"), "PlanTime", &json!({"time_type": kind, "name": name, "starts_at": at(from), "ends_at": at(to), "live_starts_at": live, "live_ends_at": null}), &json!({}))
    };
    let times = vec![time("01", "rehearsal", "Run-through", start - 120, start - 60, None), time("02", "service", "Service", start, start + 75, Some(at(start)))];
    let about = json!({"title": "No Condemnation", "series_title": "Life in the Spirit", "dates": "Today", "short_dates": "Today", "sort_date": at(start), "service_time_count": 1});
    let refs: Vec<Value> = times.iter().map(|t| json!({"type": "PlanTime", "id": t["id"]})).collect();
    (entry(&id, "Plan", &about, &json!({"plan_times": {"data": refs}})), times)
}

/// What Planning Center answers for this church, or `None` where the plain stand-in's answer will do.
pub fn planning_center(path: &str) -> Option<Value> {
    let parts: Vec<&str> = path.split('?').next().unwrap_or("").trim_matches('/').split('/').collect();
    let doc = match parts.as_slice() {
        ["services", "v2"] => json!({"data": entry("1", "Organization", &json!({"name": "Grace Hill Church", "time_zone": zone()}), &json!({}))}),
        ["services", "v2", "me"] => {
            json!({"data": entry("507", "Person", &json!({"first_name": "Grace", "last_name": "Oyelaran", "full_name": "Grace Oyelaran"}), &json!({}))})
        }
        ["services", "v2", "service_types"] => {
            let named = [("7", "Sunday 9:30"), ("8", "Sunday 11:15"), ("9", "Wednesday Youth")];
            listing(&named.map(|(id, name)| entry(id, "ServiceType", &json!({"name": name}), &json!({}))), &[])
        }
        ["services", "v2", "service_types", st, "plans"] => {
            let (plan, times) = plan(st);
            listing(&[plan], &times)
        }
        ["services", "v2", "service_types", st, "plans", _] => {
            let (plan, times) = plan(st);
            json!({"data": plan, "included": times})
        }
        ["services", "v2", "service_types", st, "plans", _, "plan_times"] => listing(&plan(st).1, &[]),
        ["services", "v2", "service_types", _, "plans", id, "items"] => items(id),
        ["services", "v2", "service_types", _, "plans", id, "live"] => {
            let links = json!({
                "controller": {"data": {"type": "Person", "id": "507"}},
                "current_item_time": {"data": {"type": "ItemTime", "id": format!("{id}{LIVE}9")}},
                "next_item_time": {"data": {"type": "ItemTime", "id": format!("{id}{}9", LIVE + 1)}}});
            json!({"data": entry(id, "Live", &json!({"title": "No Condemnation"}), &links),
                "included": [entry("507", "Person", &json!({"full_name": "Grace Oyelaran"}), &json!({})), item_time(id, LIVE, Some(-6), None), item_time(id, LIVE + 1, None, None)]})
        }
        ["services", "v2", "service_types", _, "plans", _, "team_members"] => team(),
        ["services", "v2", "service_types", _, "plans", _, "needed_positions"] => {
            let links = json!({"team": {"data": {"type": "Team", "id": "42"}}, "time": {"data": null}});
            listing(&[entry("70", "NeededPosition", &json!({"quantity": 1, "team_position_name": "Camera 2"}), &links)], &[entry("42", "Team", &json!({"name": "Production"}), &json!({}))])
        }
        _ => return None,
    };
    Some(doc)
}
