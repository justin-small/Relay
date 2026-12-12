//! Planning Center Check-Ins reads for parent paging (`checkins.py`): the rooms (Check-Ins locations) and the kids checked in to one room and not yet
//! checked out, with the security code Check-Ins printed on their label.
//!
//! Read-only. Only the fields paging needs are asked for (`fields[CheckIn]`): never medical notes or emergency contacts. The reads go through the
//! `plan.checkins` capability Planning Center offers while it is on.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use futures_util::{StreamExt, TryStreamExt};
use relay_core::caps::{CheckinsReads,Failure, PlanCheckins, PLAN_CHECKINS};
use relay_core::Host;
use serde_json::Value;

pub const PAGE_SIZE: usize = 100;
pub const MAX_PAGES: usize = 10;
/// A room's list is read from Planning Center at most this often.
pub const KIDS_CACHE: Duration = Duration::from_secs(20);
/// "Today": checked in within this many hours.
pub const CHECKED_IN_WITHIN_H: i64 = 12;
pub const CHECK_IN_FIELDS: &str = "first_name,last_name,security_code,created_at,checked_out_at";

/// Planning Center could not be read. The text is a fixed sentence safe to show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unavailable(pub &'static str);

pub fn refusal(f: Failure) -> Unavailable {
    Unavailable(match (f.kind, f.status) {
        ("auth", 403) => "Planning Center accepted the token, but the person who made it does not have access to Check-Ins.",
        ("auth", _) => "Planning Center did not accept the saved application ID and secret.",
        ("rate", _) => "Planning Center is rate limiting this account. Try again in a minute.",
        ("network", _) => "Could not reach Planning Center. Check this machine's internet connection.",
        ("off", _) => "Planning Center is off.",
        _ => "Planning Center could not be read right now.",
    })
}

/// A security code as shown on screen: letters and digits only, upper case, at most 8.
pub fn clean_code(raw: &str) -> String {
    raw.chars().filter(char::is_ascii_alphanumeric).collect::<String>().to_ascii_uppercase().chars().take(8).collect()
}

/// "Emma S.": the first name and the last name's initial, for the room's own list.
pub fn short_name(first: &str, last: &str) -> String {
    let first: String = first.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(40).collect();
    let last = last.split_whitespace().collect::<Vec<_>>().join(" ");
    match (first.is_empty(), last.chars().next()) {
        (false, Some(c)) => format!("{first} {}.", c.to_uppercase()),
        (false, None) => first,
        (true, _) => "(no name)".to_owned(),
    }
}

fn s(v: &Value) -> String {
    match v {
        Value::String(t) => t.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

/// Every page of a read, up to [`MAX_PAGES`].
async fn pages(reads: &dyn CheckinsReads, path: &str, params: &[(&str, &str)]) -> Result<Vec<Value>, Failure> {
    let mut rows = Vec::new();
    for page in 0..MAX_PAGES {
        let mut q: Vec<(String, String)> = params.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect();
        q.push(("per_page".into(), PAGE_SIZE.to_string()));
        q.push(("offset".into(), (page * PAGE_SIZE).to_string()));
        let doc = reads.get(path.to_owned(), q).await?;
        let got = doc["data"].as_array().cloned().unwrap_or_default();
        let n = got.len();
        rows.extend(got);
        if n < PAGE_SIZE {
            break;
        }
    }
    Ok(rows)
}

/// How many events' rooms are asked for at once.
const EVENTS_AT_ONCE: usize = 4;

/// Every room in every event that is not archived, as `{"id", "name", "event"}`, by event then name. Folders are left out: kids are checked in to the
/// rooms inside them.
pub async fn locations(reads: &dyn CheckinsReads) -> Result<Vec<Value>, Unavailable> {
    let mut out: Vec<(String, String, Value)> = Vec::new();
    let events = pages(reads, "/check-ins/v2/events", &[("filter", "not_archived")]).await.map_err(refusal)?;
    // A few events at once: each is its own request, and Planning Center limits how many an account makes.
    let asked: Vec<_> = events
        .into_iter()
        .map(|ev| async move {
            let rooms = pages(reads, &format!("/check-ins/v2/events/{}/locations", s(&ev["id"])), &[]).await.map_err(refusal)?;
            Ok::<_, Unavailable>((ev, rooms))
        })
        .collect();
    let mut read = futures_util::stream::iter(asked).buffered(EVENTS_AT_ONCE);
    while let Some((ev, rooms)) = read.try_next().await? {
        let ename: String = s(&ev["attributes"]["name"]).chars().take(80).collect();
        for r in rooms {
            let a = &r["attributes"];
            let kind = if s(&a["kind"]).is_empty() { "Location".to_owned() } else { s(&a["kind"]) };
            let rid = s(&r["id"]);
            if kind.to_lowercase() == "folder" || rid.is_empty() {
                continue;
            }
            let name: String = s(&a["name"]).chars().take(80).collect();
            out.push((ename.to_lowercase(), name.to_lowercase(), serde_json::json!({"id": rid, "name": name, "event": ename})));
        }
    }
    out.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
    Ok(out.into_iter().map(|x| x.2).collect())
}

/// The kids (not volunteers) checked in to one room in the last [`CHECKED_IN_WITHIN_H`] hours and not checked out, as `{"id", "name", "code"}`, by name.
/// `now` is epoch seconds.
pub async fn kids_in(reads: &dyn CheckinsReads, location_id: &str, now: i64) -> Result<Vec<Value>, Unavailable> {
    let since = jiff::Timestamp::from_second(now - CHECKED_IN_WITHIN_H * 3600).map_or_else(|_| String::new(), |t| t.strftime("%Y-%m-%dT%H:%M:%SZ").to_string());
    let rows = pages(
        reads,
        "/check-ins/v2/check_ins",
        &[("filter", "attendee,not_checked_out"), ("where[location_ids]", location_id), ("where[created_at][gte]", &since), ("fields[CheckIn]", CHECK_IN_FIELDS), ("order", "first_name")],
    )
    .await
    .map_err(refusal)?;
    let mut out: Vec<(String, String, Value)> = Vec::new();
    for r in rows {
        let a = &r["attributes"];
        let code = clean_code(&s(&a["security_code"]));
        let id = s(&r["id"]);
        let out_at = &a["checked_out_at"];
        if id.is_empty() || code.is_empty() || !(out_at.is_null() || out_at == "" || out_at == &Value::Bool(false)) {
            continue;
        }
        let name = short_name(&s(&a["first_name"]), &s(&a["last_name"]));
        out.push((name.to_lowercase(), code.clone(), serde_json::json!({"id": id, "name": name, "code": code})));
    }
    out.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
    Ok(out.into_iter().map(|x| x.2).collect())
}

/// Each room's list, read at most every [`KIDS_CACHE`] so a room of phones polling does not use up the account's rate limit. A failed read keeps the last
/// good list and says why.
pub struct Cache {
    rooms: Mutex<HashMap<String, (Instant, Vec<Value>)>>,
    /// Reads under way, by room: a room of phones asking at once costs one read.
    flights: Mutex<HashMap<String, Flight>>,
    ttl: Duration,
}

type Flight = Arc<tokio::sync::OnceCell<Result<Vec<Value>, Unavailable>>>;

impl Cache {
    pub fn new(ttl: Duration) -> Self {
        Self { rooms: Mutex::new(HashMap::new()), flights: Mutex::new(HashMap::new()), ttl }
    }

    pub fn clear(&self) {
        self.rooms.lock().unwrap_or_else(PoisonError::into_inner).clear();
    }

    pub async fn kids(&self, reads: &dyn CheckinsReads, location_id: &str, now: i64) -> Result<Vec<Value>, Unavailable> {
        if let Some((at, rows)) = self.rooms.lock().unwrap_or_else(PoisonError::into_inner).get(location_id) {
            if at.elapsed() < self.ttl {
                return Ok(rows.clone());
            }
        }
        let flight = {
            let mut flights = self.flights.lock().unwrap_or_else(PoisonError::into_inner);
            flights.retain(|_, f| Arc::strong_count(f) > 1);
            Arc::clone(flights.entry(location_id.to_owned()).or_default())
        };
        let read = || async {
            let rows = kids_in(reads, location_id, now).await?;
            self.rooms.lock().unwrap_or_else(PoisonError::into_inner).insert(location_id.to_owned(), (Instant::now(), rows.clone()));
            Ok(rows)
        };
        flight.get_or_init(read).await.clone()
    }

    /// The last list read for the room, without asking Planning Center.
    pub fn known(&self, location_id: &str) -> Vec<Value> {
        self.rooms.lock().unwrap_or_else(PoisonError::into_inner).get(location_id).map_or_default(|h| h.1.clone())
    }
}

/// The reads Planning Center offers while it is on and has a token, or the sentence for why not.
pub fn reads(host: &Host) -> Option<Arc<PlanCheckins>> {
    host.using::<PlanCheckins>(PLAN_CHECKINS)
}
