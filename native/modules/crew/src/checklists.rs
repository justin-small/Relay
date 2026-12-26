//! Crew checklists per position (`checklists.py`, #232). An operator, or a team lead for their own position, writes a checklist template for a Planning
//! Center team or position or for everyone serving. Each person sees the templates for the teams they serve on today plus the all-crew ones, ticks
//! items on their phone, and the operator watches the progress. A tick belongs to the plan it was for, so every service starts with a fresh list.

use std::collections::{BTreeMap, BTreeSet};

use relay_core::access::Caller;
use relay_core::caps::{Directory, LinkTrack, PositionCheck};
use relay_core::text::squeeze;
use serde_json::{json, Value};
use sqlx::{Row, SqlitePool};

use crate::plan;
use crate::refs::{clean_pick, flags, same_item};
use crate::store::{Invalid, Result};

pub const TITLE_MAX: usize = 60;
pub const ITEM_MAX: usize = 140;
pub const POSITION_MAX: usize = 80;
pub const ITEMS_MAX: usize = 40;
pub const LISTS_MAX: i64 = 100;
pub const KEEP_DAYS: i64 = 180;
/// A checklist is for a team or for one position of it.
pub const PICK: [&str; 2] = ["team", "position"];

type Dir<'a> = Option<&'a dyn Directory>;

fn text(raw: &Value, limit: usize, what: &str, required: bool) -> Result<String> {
    if !matches!(raw, Value::Null | Value::String(_)) {
        return Err(Invalid::new(&format!("{what} is text.")));
    }
    let t = squeeze(raw.as_str().unwrap_or(""));
    if required && t.is_empty() {
        return Err(Invalid::new(&format!("Give the {}.", what.to_lowercase())));
    }
    if t.chars().count() > limit {
        return Err(Invalid::new(&format!("{what} is at most {limit} characters.")));
    }
    Ok(t)
}

/// A template from the page, checked: `{"title", "position", "position_ref", "items": [text]}`.
pub fn clean(dir: Dir<'_>, payload: &Value) -> Result<Value> {
    if !payload.is_object() {
        return Err(Invalid::new("Send the checklist as an object."));
    }
    let Some(list) = payload["items"].as_array() else { return Err(Invalid::new("Give the checklist's items as a list.")) };
    let mut items = Vec::new();
    for i in list.iter().filter(|i| !i.as_str().is_some_and(|s| s.trim().is_empty())) {
        items.push(text(i, ITEM_MAX, "An item", true)?);
    }
    if items.is_empty() {
        return Err(Invalid::new("A checklist needs at least one item."));
    }
    if items.len() > ITEMS_MAX {
        return Err(Invalid::new(&format!("A checklist has at most {ITEMS_MAX} items.")));
    }
    let (reference, name) = clean_pick(dir, &payload["position_ref"], &payload["position"], &PICK, POSITION_MAX, "Position", false)?;
    Ok(json!({"title": text(&payload["title"], TITLE_MAX, "Title", true)?, "position": name, "position_ref": reference, "items": items}))
}

// ------------------------------------------------------------------------------------------------------------ who may edit
/// The teams and positions this person leads: `(ref, name)` with Planning Center's current name.
pub async fn lead_rows(pool: &SqlitePool, dir: Dir<'_>, user_id: i64) -> Result<Vec<(String, String)>> {
    let rows = sqlx::query("select position, position_ref from crew_checklist_leads where user_id = ?").bind(user_id).fetch_all(pool).await?;
    Ok(rows.iter().map(|r| (r.get::<String, _>("position_ref"), flags(dir, &r.get::<String, _>("position_ref"), &r.get::<String, _>("position")).name)).collect())
}

pub async fn leads_of(pool: &SqlitePool, dir: Dir<'_>, user_id: i64) -> Result<Vec<String>> {
    let mut names: Vec<String> = lead_rows(pool, dir, user_id).await?.into_iter().map(|r| r.1).collect();
    names.sort_by_key(|n| n.to_lowercase());
    Ok(names)
}

/// Operators (`perm`) edit everything; a team lead edits only their own positions. Leads are named once and lead a position's checklists and resources.
pub async fn can_edit(pool: &SqlitePool, dir: Dir<'_>, user: &Caller, position: &str, perm: &str, position_ref: &str) -> Result<bool> {
    if user.can(perm) {
        return Ok(true);
    }
    if position.is_empty() && position_ref.is_empty() {
        return Ok(false);
    }
    Ok(lead_rows(pool, dir, user.id).await?.iter().any(|(r, n)| same_item(position_ref, position, r, n)))
}

pub async fn list_leads(pool: &SqlitePool, dir: Dir<'_>) -> Result<Vec<Value>> {
    let rows = sqlx::query(
        "select l.user_id, u.name, l.position, l.position_ref from crew_checklist_leads l join users u on u.id = l.user_id order by lower(l.position), lower(u.name)",
    )
    .fetch_all(pool)
    .await?;
    Ok(rows
        .iter()
        .map(|r| {
            let f = flags(dir, &r.get::<String, _>("position_ref"), &r.get::<String, _>("position"));
            json!({"user_id": r.get::<i64, _>("user_id"), "name": r.get::<String, _>("name"), "position": f.name, "position_ref": r.get::<String, _>("position_ref"),
                   "missing": f.missing, "unmatched": f.unmatched})
        })
        .collect())
}

pub async fn add_lead(pool: &SqlitePool, dir: Dir<'_>, user_id: &Value, position: &Value, position_ref: &Value) -> Result<()> {
    let (reference, name) = clean_pick(dir, position_ref, position, &PICK, POSITION_MAX, "Position", true)?;
    let uid = user_id.as_i64().filter(|_| !user_id.is_boolean());
    let known = match uid {
        Some(u) => sqlx::query_scalar::<_, i64>("select id from users where id = ?").bind(u).fetch_optional(pool).await?.is_some(),
        None => false,
    };
    if !known {
        return Err(Invalid::with(404, "No such person."));
    }
    sqlx::query("insert into crew_checklist_leads (user_id, position, position_ref) values (?, ?, ?) on conflict do nothing").bind(uid).bind(name).bind(reference).execute(pool).await?;
    Ok(())
}

pub async fn remove_lead(pool: &SqlitePool, user_id: i64, position: &str, position_ref: &str) -> Result<()> {
    sqlx::query("delete from crew_checklist_leads where user_id = ? and position_ref = ? and (? != '' or position = ?)")
        .bind(user_id)
        .bind(position_ref)
        .bind(position_ref)
        .bind(position)
        .execute(pool)
        .await?;
    Ok(())
}

// ------------------------------------------------------------------------------------------------------------- templates
pub async fn templates(pool: &SqlitePool, dir: Dir<'_>) -> Result<Vec<Value>> {
    let lists = sqlx::query("select id, title, position, position_ref from crew_checklists order by position = '' desc, lower(position), lower(title), id").fetch_all(pool).await?;
    let mut items: BTreeMap<i64, Vec<Value>> = BTreeMap::new();
    for r in sqlx::query("select id, checklist_id, text from crew_checklist_items order by checklist_id, sort, id").fetch_all(pool).await? {
        items.entry(r.get("checklist_id")).or_default().push(json!({"id": r.get::<i64, _>("id"), "text": r.get::<String, _>("text")}));
    }
    Ok(lists
        .iter()
        .map(|c| {
            let id: i64 = c.get("id");
            let reference: String = c.get("position_ref");
            let f = flags(dir, &reference, &c.get::<String, _>("position"));
            json!({"id": id, "title": c.get::<String, _>("title"), "items": items.remove(&id).unwrap_or_default(), "position_ref": reference,
                   "pick": {"ref": reference, "name": f.name}, "position": f.name, "missing": f.missing, "unmatched": f.unmatched})
        })
        .collect())
}

pub async fn get(pool: &SqlitePool, dir: Dir<'_>, list_id: i64) -> Result<Option<Value>> {
    Ok(templates(pool, dir).await?.into_iter().find(|t| t["id"] == list_id))
}

/// Create a template, or replace one. An item whose text is unchanged keeps its id, so a person's tick for this service survives an edit.
pub async fn save(pool: &SqlitePool, data: &Value, list_id: Option<i64>) -> Result<i64> {
    let mut tx = relay_core::db::write(pool).await?;
    let (title, position, reference) = (data["title"].as_str().unwrap_or(""), data["position"].as_str().unwrap_or(""), data["position_ref"].as_str().unwrap_or(""));
    let (id, old): (i64, Vec<(i64, String)>) = match list_id {
        None => {
            let n: i64 = sqlx::query_scalar("select count(*) from crew_checklists").fetch_one(&mut *tx).await?;
            if n >= LISTS_MAX {
                return Err(Invalid::new(&format!("There can be at most {LISTS_MAX} checklists.")));
            }
            let id = sqlx::query_scalar("insert into crew_checklists (title, position, position_ref, updated_at) values (?, ?, ?, strftime('%Y-%m-%dT%H:%M:%SZ', 'now')) returning id")
                .bind(title)
                .bind(position)
                .bind(reference)
                .fetch_one(&mut *tx)
                .await?;
            (id, Vec::new())
        }
        Some(id) => {
            if sqlx::query_scalar::<_, i64>("select id from crew_checklists where id = ?").bind(id).fetch_optional(&mut *tx).await?.is_none() {
                return Err(Invalid::with(404, "No such checklist."));
            }
            sqlx::query("update crew_checklists set title = ?, position = ?, position_ref = ?, updated_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now') where id = ?")
                .bind(title)
                .bind(position)
                .bind(reference)
                .bind(id)
                .execute(&mut *tx)
                .await?;
            let old = sqlx::query("select id, text from crew_checklist_items where checklist_id = ? order by sort, id").bind(id).fetch_all(&mut *tx).await?;
            (id, old.iter().map(|r| (r.get("id"), r.get("text"))).collect())
        }
    };
    let mut keep: Vec<i64> = Vec::new();
    for (n, item) in data["items"].as_array().into_iter().flatten().filter_map(Value::as_str).enumerate() {
        let hit = old.iter().find(|(oid, text)| text == item && !keep.contains(oid)).map(|o| o.0);
        if let Some(h) = hit {
            keep.push(h);
            sqlx::query("update crew_checklist_items set sort = ? where id = ?").bind(n as i64).bind(h).execute(&mut *tx).await?;
        } else {
            let new: i64 = sqlx::query_scalar("insert into crew_checklist_items (checklist_id, sort, text) values (?, ?, ?) returning id").bind(id).bind(n as i64).bind(item).fetch_one(&mut *tx).await?;
            keep.push(new);
        }
    }
    for (oid, _) in &old {
        if !keep.contains(oid) {
            sqlx::query("delete from crew_checklist_items where id = ?").bind(oid).execute(&mut *tx).await?;
        }
    }
    tx.commit().await?;
    Ok(id)
}

pub async fn delete(pool: &SqlitePool, list_id: i64) -> Result<()> {
    sqlx::query("delete from crew_checklists where id = ?").bind(list_id).execute(pool).await?;
    Ok(())
}

// ------------------------------------------------------------------------------------------------- another module's check
/// The accounts of the people on today's plan in a team or position.
pub async fn members(pool: &SqlitePool, tracks: &[LinkTrack], reference: &str, name: &str) -> Result<Vec<i64>> {
    let links: BTreeMap<String, i64> = sqlx::query("select external_id, user_id from person_links where provider = 'pco'").fetch_all(pool).await?.iter().map(|r| (r.get("external_id"), r.get("user_id"))).collect();
    let ids: BTreeSet<i64> = plan::active_members(tracks, None).filter(|m| plan::holds(m, reference, name)).filter_map(|m| links.get(m["person"].as_str().unwrap_or("")).copied()).collect();
    Ok(ids.into_iter().collect())
}

/// Write the one checklist a module keeps (`check.source`) for a position, then tick what passed for the people in it today and untick what failed.
/// `false` when no position is named.
pub async fn write_check(pool: &SqlitePool, dir: Dir<'_>, check: &PositionCheck, day: (&str, &[LinkTrack]), now: f64) -> Result<bool> {
    let (key, tracks) = day;
    let name = flags(dir, &check.position_ref, &check.position).name;
    if check.source.is_empty() || (check.position_ref.is_empty() && name.is_empty()) || check.items.is_empty() {
        return Ok(false);
    }
    let cut = |s: &str, most: usize| squeeze(s).chars().take(most).collect::<String>();
    let items: Vec<(String, bool)> = check.items.iter().take(ITEMS_MAX).map(|(text, ok)| (cut(text, ITEM_MAX), *ok)).collect();
    let data = json!({"title": cut(&check.title, TITLE_MAX), "position": name, "position_ref": check.position_ref,
                      "items": items.iter().map(|i| &i.0).collect::<Vec<_>>()});
    let old: Option<i64> = sqlx::query_scalar("select id from crew_checklists where source = ? order by id limit 1").bind(&check.source).fetch_optional(pool).await?;
    let id = save(pool, &data, old).await?;
    sqlx::query("update crew_checklists set source = ? where id = ?").bind(&check.source).bind(id).execute(pool).await?;
    let saved: Vec<i64> = sqlx::query_scalar("select id from crew_checklist_items where checklist_id = ? order by sort, id").bind(id).fetch_all(pool).await?;
    let people = members(pool, tracks, &check.position_ref, &name).await?;
    for (item, (_, ok)) in saved.iter().zip(&items) {
        if !ok {
            sqlx::query("delete from crew_checklist_done where plan_id = ? and item_id = ?").bind(key).bind(item).execute(pool).await?;
            continue;
        }
        for user in &people {
            sqlx::query("insert into crew_checklist_done (plan_id, item_id, user_id, done_at) values (?, ?, ?, strftime('%Y-%m-%dT%H:%M:%SZ', ?, 'unixepoch')) on conflict do nothing")
                .bind(key)
                .bind(item)
                .bind(user)
                .bind(now)
                .execute(pool)
                .await?;
        }
    }
    Ok(true)
}

// ---------------------------------------------------------------------------------------------------- what a person sees
/// This person's Planning Center id (`directory.external_id`).
pub async fn external_id(pool: &SqlitePool, user_id: i64) -> Result<Option<String>> {
    Ok(sqlx::query_scalar("select external_id from person_links where user_id = ? and provider = 'pco'").bind(user_id).fetch_optional(pool).await?)
}

/// This person's checklists for the plan, each item with when they ticked it (`null` while open).
pub async fn mine(pool: &SqlitePool, dir: Dir<'_>, user_id: i64, key: &str, tracks: &[LinkTrack]) -> Result<Vec<Value>> {
    let pid = external_id(pool, user_id).await?;
    let teams = plan::held(pid.as_deref(), tracks);
    let done: BTreeMap<i64, i64> = sqlx::query("select item_id, cast(strftime('%s', done_at) as integer) as at from crew_checklist_done where plan_id = ? and user_id = ?")
        .bind(key)
        .bind(user_id)
        .fetch_all(pool)
        .await?
        .iter()
        .map(|r| (r.get("item_id"), r.get("at")))
        .collect();
    Ok(templates(pool, dir)
        .await?
        .into_iter()
        .filter(|t| plan::applies(t["position"].as_str().unwrap_or(""), t["position_ref"].as_str().unwrap_or(""), &teams))
        .map(|t| {
            let items: Vec<Value> = t["items"].as_array().into_iter().flatten().map(|i| json!({"id": i["id"], "text": i["text"], "done_ts": done.get(&i["id"].as_i64().unwrap_or(0))})).collect();
            json!({"id": t["id"], "title": t["title"], "position": t["position"], "items": items})
        })
        .collect())
}

/// Tick or untick one item, only if it is on one of this person's lists.
pub async fn tick(pool: &SqlitePool, dir: Dir<'_>, user_id: i64, item_id: i64, on: &Value, day: (&str, &[LinkTrack]), now: f64) -> Result<()> {
    let (key, tracks) = day;
    let Some(on) = on.as_bool() else { return Err(Invalid::new("Say whether the item is done.")) };
    let lists = mine(pool, dir, user_id, key, tracks).await?;
    if !lists.iter().flat_map(|t| t["items"].as_array().into_iter().flatten()).any(|i| i["id"] == item_id) {
        return Err(Invalid::with(404, "That item is not on your checklists."));
    }
    sqlx::query("delete from crew_checklist_done where done_at < strftime('%Y-%m-%dT%H:%M:%SZ', ?, 'unixepoch')").bind(now - (KEEP_DAYS * 86400) as f64).execute(pool).await?;
    if on {
        sqlx::query("insert into crew_checklist_done (plan_id, item_id, user_id, done_at) values (?, ?, ?, strftime('%Y-%m-%dT%H:%M:%SZ', ?, 'unixepoch')) on conflict do nothing")
            .bind(key)
            .bind(item_id)
            .bind(user_id)
            .bind(now)
            .execute(pool)
            .await?;
    } else {
        sqlx::query("delete from crew_checklist_done where plan_id = ? and item_id = ? and user_id = ?").bind(key).bind(item_id).bind(user_id).execute(pool).await?;
    }
    Ok(())
}

// ------------------------------------------------------------------------------------------------- the operator's board
/// Services that have ticks kept, newest first: `{plan, ts}`.
pub async fn plans(pool: &SqlitePool) -> Result<Vec<Value>> {
    let rows = sqlx::query("select plan_id, cast(strftime('%s', max(done_at)) as integer) as at from crew_checklist_done group by plan_id order by max(done_at) desc limit 30").fetch_all(pool).await?;
    Ok(rows.iter().map(|r| json!({"plan": r.get::<String, _>("plan_id"), "ts": r.get::<i64, _>("at")})).collect())
}

/// Progress per person for a plan (today's by default): everyone on today's plan with a crew account, or, for a past plan, whoever ticked something.
pub async fn board(pool: &SqlitePool, dir: Dir<'_>, tracks: &[LinkTrack], today: &str, plan_key: Option<&str>) -> Result<Value> {
    let key = plan_key.filter(|k| !k.is_empty()).unwrap_or(today).to_owned();
    let tpls = templates(pool, dir).await?;
    let mut done: BTreeMap<i64, BTreeMap<i64, i64>> = BTreeMap::new();
    for r in sqlx::query("select user_id, item_id, cast(strftime('%s', done_at) as integer) as at from crew_checklist_done where plan_id = ?").bind(&key).fetch_all(pool).await? {
        done.entry(r.get("user_id")).or_default().insert(r.get("item_id"), r.get("at"));
    }
    let names: BTreeMap<i64, String> = sqlx::query("select id, name from users").fetch_all(pool).await?.iter().map(|r| (r.get("id"), r.get("name"))).collect();
    let links: BTreeMap<String, i64> = sqlx::query("select external_id, user_id from person_links where provider = 'pco'").fetch_all(pool).await?.iter().map(|r| (r.get("external_id"), r.get("user_id"))).collect();
    let mut who: BTreeMap<i64, Vec<&Value>> = BTreeMap::new();
    if key == today {
        for m in plan::active_members(tracks, None) {
            if let Some(uid) = links.get(m["person"].as_str().unwrap_or("")) {
                who.entry(*uid).or_default().push(m);
            }
        }
    }
    for uid in done.keys() {
        if !who.contains_key(uid) {
            let pid = links.iter().find(|(_, u)| *u == uid).map(|(p, _)| p.as_str());
            who.insert(*uid, if key == today { plan::held(pid, tracks) } else { Vec::new() });
        }
    }
    let empty = BTreeMap::new();
    let mut out: Vec<Value> = Vec::new();
    for (uid, teams) in &who {
        let mine = done.get(uid).unwrap_or(&empty);
        let mut lists = Vec::new();
        for t in &tpls {
            let ids: Vec<i64> = t["items"].as_array().into_iter().flatten().filter_map(|i| i["id"].as_i64()).collect();
            if plan::applies(t["position"].as_str().unwrap_or(""), t["position_ref"].as_str().unwrap_or(""), teams) || ids.iter().any(|i| mine.contains_key(i)) {
                let ticked: Vec<i64> = ids.iter().filter_map(|i| mine.get(i).copied()).collect();
                let open: Vec<&Value> = t["items"].as_array().into_iter().flatten().filter(|i| !mine.contains_key(&i["id"].as_i64().unwrap_or(0))).map(|i| &i["text"]).collect();
                lists.push(json!({"id": t["id"], "title": t["title"], "total": ids.len(), "done": ticked.len(), "last_ts": ticked.iter().max(), "open": open}));
            }
        }
        if !lists.is_empty() {
            let team_names: BTreeSet<&str> = teams.iter().filter_map(|m| m["team"].as_str()).collect();
            out.push(json!({"user_id": uid, "name": names.get(uid).map_or("Someone", String::as_str), "teams": team_names, "lists": lists}));
        }
    }
    out.sort_by_key(|r| r["name"].as_str().unwrap_or("").to_lowercase());
    let sum = |field: &str| -> i64 { out.iter().flat_map(|r| r["lists"].as_array().into_iter().flatten()).filter_map(|l| l[field].as_i64()).sum() };
    Ok(json!({"plan": key, "today": key == today, "people": out, "plans": plans(pool).await?, "done": sum("done"), "total": sum("total")}))
}
