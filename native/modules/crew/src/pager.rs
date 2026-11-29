//! The pager (`Crew._pager`): once every five seconds, notify the rules whose moment is now.

use std::time::Duration;

use relay_core::caps::{DirectoryCap, LinkTrack, PlanCap, PlanLink, DIRECTORY, PLAN, PLAN_LINK};
use relay_core::Host;
use serde_json::Value;
use sqlx::SqlitePool;

use crate::calltimes;

pub const EVERY: Duration = Duration::from_secs(5);

fn now() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

/// Look at the rules once: the ones whose moment is `at`. Returns how many people were notified in all.
pub async fn once(host: &Host, pool: &SqlitePool, at: f64) -> usize {
    let tracks: Vec<LinkTrack> = host.using::<PlanLink>(PLAN_LINK).map(|l| (l.tracks)()).unwrap_or_default();
    if tracks.is_empty() {
        return 0;
    }
    let dir = host.using::<DirectoryCap>(DIRECTORY);
    if let Some(d) = &dir {
        d.0.refresh().await;
    }
    let schedules = host.settings("schedules").unwrap_or(Value::Null);
    match calltimes::run(pool, dir.as_ref().map(|d| &*d.0), &schedules, &tracks, at).await {
        Ok(sent) => {
            for (rule, team, people) in &sent {
                host.record("crew.calltime", &format!("Sent a scheduled call-time notification to {people} on {team}"), &rule.to_string()).await;
            }
            sent.iter().map(|s| s.2).sum()
        }
        Err(e) => {
            tracing::warn!("crew: call times failed: {}", e.text);
            0
        }
    }
}

pub async fn run(host: Host, pool: SqlitePool) {
    loop {
        once(&host, &pool, now()).await;
        tokio::time::sleep(EVERY).await;
    }
}

/// Planning Center's followed plans changed (or an admin asked): match accounts to the people on them, learn usual positions and bring saved team and
/// position names up to date (`Crew._scan`). `seen` is the last list of people matched, so an unchanged list is not matched again; `force` ignores it.
/// Returns how many accounts were matched.
pub async fn sync_now(host: &Host, pool: &SqlitePool, seen: &std::sync::Mutex<String>, force: bool) -> usize {
    let dir = host.using::<DirectoryCap>(DIRECTORY);
    if let Some(d) = &dir {
        d.0.refresh().await;
        if let Err(e) = crate::sync::refresh(pool, &*d.0).await {
            tracing::warn!("crew: could not bring saved names up to date: {}", e.text);
        }
    }
    let tracks: Vec<LinkTrack> = host.using::<PlanLink>(PLAN_LINK).map(|l| (l.tracks)()).unwrap_or_default();
    if let Err(e) = crate::sync::record_positions(pool, &tracks, &today(pool).await).await {
        tracing::warn!("crew: could not learn usual positions: {}", e.text);
    }
    let found = host.using::<PlanCap>(PLAN).map(|p| crate::sync::people_of(&(p.people)())).unwrap_or_default();
    let mut sig: Vec<String> = found.iter().map(|p| format!("{}\u{0}{}", p.id, p.name)).collect();
    sig.sort();
    let sig = sig.join("\u{1}");
    {
        let mut last = seen.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if found.is_empty() || (!force && *last == sig) {
            return 0;
        }
        last.clone_from(&sig);
    }
    match crate::sync::scan(pool, &found).await {
        Ok(matched) => {
            for (uid, suggested) in &matched {
                host.record("crew.match", &format!("Matched a crew account to Planning Center{}", if *suggested { " (a different spelling is suggested)" } else { "" }), &uid.to_string()).await;
            }
            if !matched.is_empty() {
                // Newly matched people have a usual position from today's plan too, not only from the next time the plan changes.
                if let Err(e) = crate::sync::record_positions(pool, &tracks, &today(pool).await).await {
                    tracing::warn!("crew: could not learn usual positions: {}", e.text);
                }
            }
            matched.len()
        }
        Err(e) => {
            tracing::warn!("crew: could not match names to Planning Center: {}", e.text);
            0
        }
    }
}

async fn today(pool: &SqlitePool) -> String {
    sqlx::query_scalar("select strftime('%Y-%m-%d', 'now')").fetch_one(pool).await.unwrap_or_default()
}
