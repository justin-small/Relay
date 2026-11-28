//! The pager (`Crew._pager`): once every five seconds, notify the rules whose moment is now.

use std::time::Duration;

use relay_core::caps::{DirectoryCap, LinkTrack, PlanLink, DIRECTORY, PLAN_LINK};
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
