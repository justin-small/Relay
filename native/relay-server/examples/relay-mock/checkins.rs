//! Planning Center Check-Ins, as far as parent paging reads it: events, their rooms and who is checked in. The control page adds, checks out and
//! removes them, and every request and change is printed. Writes over HTTP are refused, as the real one refused them (docs/mock-server.md).

use std::collections::VecDeque;

use serde_json::{json, Value};

/// How many log lines the control page keeps; all of them are printed.
const LOG_KEPT: usize = 100;

struct Room {
    id: u32,
    event: u32,
    name: String,
}

struct Kid {
    id: u32,
    room: u32,
    name: String,
    code: String,
    volunteer: bool,
    created_at: String,
    checked_out_at: Option<String>,
}

pub struct CheckIns {
    next: u32,
    events: Vec<(u32, String)>,
    rooms: Vec<Room>,
    kids: Vec<Kid>,
    log: VecDeque<String>,
}

fn now() -> String {
    jiff::Timestamp::now().strftime("%Y-%m-%dT%H:%M:%SZ").to_string()
}

fn rows(data: &[Value], offset: usize, per_page: usize) -> Value {
    let page: Vec<&Value> = data.iter().skip(offset).take(per_page).collect();
    json!({"meta": {"total_count": data.len(), "count": page.len()}, "data": page, "included": [], "links": {}})
}

impl CheckIns {
    /// One event with two rooms, a child in each and a volunteer.
    pub fn seeded() -> Self {
        let mut c = Self { next: 5000, events: Vec::new(), rooms: Vec::new(), kids: Vec::new(), log: VecDeque::new() };
        let seeded = [("add_event", "Kids Sunday"), ("add_room", "Nursery"), ("add_room", "Preschool"), ("check_in", "Ada Mock, Nursery"), ("check_in", "Ben Mock, Preschool"), ("check_in", "Vic Mock, Nursery, volunteer")];
        for (action, value) in seeded {
            if let Err(e) = c.act(action, value) {
                c.say(format!("seed {action} {value}: {e}"));
            }
        }
        c
    }

    fn say(&mut self, line: String) {
        let line = format!("{} {line}", now());
        println!("check-ins: {line}");
        self.log.push_back(line);
        while self.log.len() > LOG_KEPT {
            self.log.pop_front();
        }
    }

    fn id(&mut self) -> u32 {
        self.next += 1;
        self.next
    }

    fn room_named(&self, name: &str) -> Result<u32, String> {
        self.rooms.iter().find(|r| r.name.eq_ignore_ascii_case(name.trim())).map(|r| r.id).ok_or_else(|| format!("There is no room called {name}."))
    }

    /// A change from the control page.
    pub fn act(&mut self, action: &str, value: &str) -> Result<(), String> {
        let value = value.trim();
        if value.is_empty() {
            return Err("Type a name.".into());
        }
        match action {
            "add_event" => {
                let id = self.id();
                self.events.push((id, value.to_owned()));
                self.say(format!("added event {id} {value}"));
            }
            // "Room", in the first event, or "Event / Room".
            "add_room" => {
                let (event, name) = match value.split_once('/') {
                    Some((e, n)) => (self.events.iter().find(|x| x.1.eq_ignore_ascii_case(e.trim())), n.trim()),
                    None => (self.events.first(), value),
                };
                let event = event.map(|x| x.0).ok_or("There is no such event.")?;
                let id = self.id();
                self.rooms.push(Room { id, event, name: name.to_owned() });
                self.say(format!("added room {id} {name}"));
            }
            // "First Last, Room" with ", volunteer" for a helper.
            "check_in" => {
                let mut parts = value.split(',').map(str::trim);
                let (name, room) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
                let volunteer = parts.next().is_some_and(|k| k.eq_ignore_ascii_case("volunteer"));
                let room = self.room_named(room)?;
                let id = self.id();
                let code = format!("K{:03}", id % 1000);
                self.say(format!("checked in {id} {name} to room {room}, code {code}{}", if volunteer { ", volunteer" } else { "" }));
                self.kids.push(Kid { id, room, name: name.to_owned(), code, volunteer, created_at: now(), checked_out_at: None });
            }
            "check_out" => {
                let kid = self.kids.iter_mut().find(|k| k.checked_out_at.is_none() && k.name.eq_ignore_ascii_case(value)).ok_or("Nobody by that name is checked in.")?;
                kid.checked_out_at = Some(now());
                let id = kid.id;
                self.say(format!("checked out {id} {value}"));
            }
            "remove_kid" => {
                let before = self.kids.len();
                self.kids.retain(|k| !k.name.eq_ignore_ascii_case(value));
                if self.kids.len() == before {
                    return Err("Nobody by that name has a check-in.".into());
                }
                self.say(format!("removed check-ins of {value}"));
            }
            "remove_room" => {
                let room = self.room_named(value)?;
                self.rooms.retain(|r| r.id != room);
                self.kids.retain(|k| k.room != room);
                self.say(format!("removed room {room} {value}"));
            }
            _ => return Err(format!("There is no action called {action}.")),
        }
        Ok(())
    }

    /// One request under `/check-ins/v2`, with its query.
    pub fn answer(&mut self, method: &str, target: &str) -> (u16, Value) {
        let (status, doc) = self.read(method, target);
        let found = doc["data"].as_array().map_or(0, Vec::len);
        self.say(format!("{method} {target} -> {status}, {found} rows"));
        (status, doc)
    }

    fn read(&self, method: &str, target: &str) -> (u16, Value) {
        if method != "GET" {
            return (403, json!({"errors": [{"status": "403", "title": "Forbidden"}]}));
        }
        let Ok(url) = url::Url::parse("http://mock").and_then(|base| base.join(target)) else {
            return (400, json!({"errors": []}));
        };
        let query = |name: &str| url.query_pairs().find(|(k, _)| k == name).map(|(_, v)| v.into_owned());
        let parts: Vec<&str> = url.path().trim_matches('/').split('/').collect();
        let data: Vec<Value> = match parts.as_slice() {
            ["check-ins", "v2", "events"] => self.events.iter().map(|(id, name)| json!({"id": id.to_string(), "type": "Event", "attributes": {"name": name}})).collect(),
            ["check-ins", "v2", "events", event, "locations"] => self
                .rooms
                .iter()
                .filter(|r| r.event.to_string() == *event)
                .map(|r| json!({"id": r.id.to_string(), "type": "Location", "attributes": {"name": r.name, "kind": "Location"}}))
                .collect(),
            ["check-ins", "v2", "check_ins"] => {
                let filter = query("filter").unwrap_or_default();
                let wants = |f: &str| filter.split(',').any(|x| x == f);
                let room = query("where[location_ids]");
                let since = query("where[created_at][gte]").unwrap_or_default();
                self.kids
                    .iter()
                    .filter(|k| !wants(if k.volunteer { "attendee" } else { "volunteer" }))
                    .filter(|k| !(wants("not_checked_out") && k.checked_out_at.is_some()))
                    .filter(|k| room.as_ref().is_none_or(|r| *r == k.room.to_string()) && k.created_at >= since)
                    .map(|k| {
                        let (first, last) = k.name.split_once(' ').unwrap_or((&k.name, ""));
                        json!({"id": k.id.to_string(), "type": "CheckIn", "attributes": {"first_name": first, "last_name": last, "security_code": k.code,
                            "kind": if k.volunteer { "Volunteer" } else { "Regular" }, "created_at": k.created_at, "checked_out_at": k.checked_out_at}})
                    })
                    .collect()
            }
            _ => return (404, json!({"errors": [{"status": "404", "title": "Not Found"}]})),
        };
        let number = |name: &str, or: usize| query(name).and_then(|v| v.parse().ok()).unwrap_or(or);
        (200, rows(&data, number("offset", 0), number("per_page", 25)))
    }

    /// What the control page shows.
    pub fn state(&self) -> Value {
        let room = |id: u32| self.rooms.iter().find(|r| r.id == id).map_or("", |r| &r.name);
        json!({
            "events": self.events.iter().map(|e| &e.1).collect::<Vec<_>>(),
            "rooms": self.rooms.iter().map(|r| &r.name).collect::<Vec<_>>(),
            "checked in": self.kids.iter().filter(|k| k.checked_out_at.is_none()).map(|k| format!("{}, {}, {}", k.name, room(k.room), k.code)).collect::<Vec<_>>(),
            "check-ins log": self.log,
        })
    }
}
