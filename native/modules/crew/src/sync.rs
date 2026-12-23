//! Keeping crew's saved names in step with Planning Center (`Crew._scan`, `people.scan`, `people.record_positions`, `refs.refresh`): accounts are matched to the people
//! on the followed plans, each person's usual position is learned, and saved team and position names are adopted by ref and kept current.

use std::collections::{BTreeMap, BTreeSet};

use relay_core::caps::{position_ref, Directory, LinkTrack, PCO};
use serde_json::Value;
use sqlx::{Row, SqlitePool};

use crate::people::{best_match, Person};
use crate::store::Result;

/// The four places that save a team or position: their table, the column that holds it, its ref column, and the kinds of ref a typed name may match.
/// Written out as plain statements, one set per table, so no SQL is built from names.
const NAMES: [(&str, &str, &[&str]); 4] = [
    ("select distinct team as name from crew_calltimes where team_ref = '' and team != ''", "calltimes", &["team"]),
    ("select distinct position as name from crew_checklists where position_ref = '' and position != ''", "checklists", &["team", "position"]),
    ("select distinct position as name from crew_checklist_leads where position_ref = '' and position != ''", "leads", &["team", "position"]),
    ("select distinct position as name from crew_resources where position_ref = '' and position != ''", "resources", &["team", "position"]),
];

/// Fill in the ref of every saved name that matches exactly one team or position. Returns how many names.
pub async fn adopt(pool: &SqlitePool, dir: &dyn Directory) -> Result<usize> {
    let mut done = 0;
    for (select, which, kinds) in NAMES {
        let names: Vec<String> = sqlx::query_scalar(select).fetch_all(pool).await?;
        for name in names {
            let Some(found) = kinds.iter().find_map(|k| dir.match_name(k, &name)) else { continue };
            let shown = dir.item(&found).map_or_else(|| name.clone(), |i| i.name);
            let q = match which {
                "calltimes" => "update crew_calltimes set team_ref = ?, team = ? where team_ref = '' and team = ?",
                "checklists" => "update crew_checklists set position_ref = ?, position = ? where position_ref = '' and position = ?",
                // a lead is keyed by (user, ref, name): one who already leads the matched one keeps that row
                "leads" => "update or ignore crew_checklist_leads set position_ref = ?, position = ? where position_ref = '' and position = ?",
                _ => "update crew_resources set position_ref = ?, position = ? where position_ref = '' and position = ?",
            };
            sqlx::query(q).bind(&found).bind(&shown).bind(&name).execute(pool).await?;
            if which == "leads" {
                sqlx::query("delete from crew_checklist_leads where position_ref = '' and position = ?").bind(&name).execute(pool).await?;
            }
            done += 1;
        }
    }
    Ok(done)
}

/// Adopt names that now match, then bring saved names up to date: a team or position renamed in Planning Center is renamed in every saved call time,
/// checklist, lead and resource.
pub async fn refresh(pool: &SqlitePool, dir: &dyn Directory) -> Result<()> {
    adopt(pool, dir).await?;
    for found in dir.teams().into_iter().chain(dir.positions()) {
        for q in [
            "update crew_calltimes set team = ? where team_ref = ? and team != ?",
            "update crew_checklists set position = ? where position_ref = ? and position != ?",
            "update or ignore crew_checklist_leads set position = ? where position_ref = ? and position != ?",
            "update crew_resources set position = ? where position_ref = ? and position != ?",
        ] {
            sqlx::query(q).bind(&found.name).bind(&found.reference).bind(&found.name).execute(pool).await?;
        }
    }
    Ok(())
}

/// Learn each linked person's usual position from today's plans: one more time per person and position per day. Returns how many people were counted.
pub async fn record_positions(pool: &SqlitePool, tracks: &[LinkTrack], today: &str) -> Result<usize> {
    let linked: BTreeMap<String, i64> = sqlx::query("select external_id, user_id from person_links where provider = ?").bind(PCO).fetch_all(pool).await?.iter().map(|r| (r.get("external_id"), r.get("user_id"))).collect();
    let mut seen: BTreeMap<(i64, String), String> = BTreeMap::new();
    for m in tracks.iter().flat_map(|t| t.team.iter()) {
        let text = |k: &str| m[k].as_str().unwrap_or("");
        let Some(uid) = linked.get(text("person")) else { continue };
        if text("status") != "declined" && !text("team_id").is_empty() && !text("position_id").is_empty() {
            seen.insert((*uid, position_ref(text("team_id"), text("position_id"))), text("position").to_owned());
        }
    }
    for ((uid, reference), name) in &seen {
        sqlx::query(
            "insert into crew_position_history (user_id, position_ref, name, times, last_seen) values (?, ?, ?, 1, ?) on conflict (user_id, position_ref) do update set name = excluded.name, \
             times = times + (case when substr(last_seen, 1, 10) = substr(excluded.last_seen, 1, 10) then 0 else 1 end), last_seen = excluded.last_seen",
        )
        .bind(uid)
        .bind(reference)
        .bind(name)
        .bind(today)
        .execute(pool)
        .await?;
    }
    Ok(seen.keys().map(|k| k.0).collect::<BTreeSet<_>>().len())
}

/// Match accounts with no link yet against `found` (people on the followed plans). Returns who was matched, as `(user id, suggested a spelling)`.
/// Never moves an existing link.
pub async fn scan(pool: &SqlitePool, found: &[Person]) -> Result<Vec<(i64, bool)>> {
    let found: Vec<Person> = found.iter().filter(|p| !p.id.is_empty() && !p.name.is_empty()).cloned().collect();
    if found.is_empty() {
        return Ok(Vec::new());
    }
    let held: Vec<(i64, String)> = sqlx::query("select user_id, external_id from person_links where provider = ?").bind(PCO).fetch_all(pool).await?.iter().map(|r| (r.get("user_id"), r.get("external_id"))).collect();
    let mut taken: BTreeSet<String> = held.iter().map(|h| h.1.clone()).collect();
    let mine: BTreeSet<i64> = held.iter().map(|h| h.0).collect();
    let mut matched = Vec::new();
    for r in sqlx::query("select id, name from users where disabled = 0").fetch_all(pool).await? {
        let (uid, name): (i64, String) = (r.get("id"), r.get("name"));
        if mine.contains(&uid) {
            continue;
        }
        let mut not_them = taken.clone();
        not_them.extend(sqlx::query_scalar::<_, String>("select external_id from crew_unlinked where user_id = ?").bind(uid).fetch_all(pool).await?);
        let Some(person) = best_match(&name, &found, &not_them) else { continue };
        let dismissed: Option<String> = sqlx::query_scalar("select name from person_link_dismissed where user_id = ? and provider = ?").bind(uid).bind(PCO).fetch_optional(pool).await?;
        let differs = person.name.trim() != name.trim() && Some(&person.name) != dismissed.as_ref();
        let linked = sqlx::query(
            "insert into person_links (user_id, provider, external_id, name, matched_by, confirmed_by, suggested_name, at) values (?, ?, ?, ?, 'name', null, ?, strftime('%Y-%m-%dT%H:%M:%SZ', 'now')) \
             on conflict do nothing",
        )
        .bind(uid)
        .bind(PCO)
        .bind(&person.id)
        .bind(&person.name)
        .bind(differs.then_some(person.name.as_str()))
        .execute(pool)
        .await?
        .rows_affected();
        if linked == 0 {
            continue;
        }
        taken.insert(person.id.clone());
        matched.push((uid, differs));
    }
    Ok(matched)
}

/// The people on the followed plans, as the matching reads them.
pub fn people_of(raw: &[Value]) -> Vec<Person> {
    raw.iter().filter_map(|p| Some(Person { id: p["id"].as_str().map(str::to_owned).or_else(|| p["id"].as_i64().map(|n| n.to_string()))?, name: p["name"].as_str()?.to_owned() })).collect()
}
