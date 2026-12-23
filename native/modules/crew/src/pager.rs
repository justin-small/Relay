//! The pager (`Crew._pager`): once every five seconds, notify the rules whose moment is now.

use std::time::Duration;

use relay_core::caps::{DirectoryCap, LinkTrack, PlanCap, PlanLink, DIRECTORY, PLAN, PLAN_LINK};
use relay_core::Host;
use serde_json::Value;
use sqlx::SqlitePool;

use crate::calltimes;
use relay_core::caps::{PresenceCap, PRESENCE};

pub const EVERY: Duration = Duration::from_secs(5);

fn now() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

/// Look at the rules once: the ones whose moment is `at`. Returns how many people were notified in all.
pub async fn once(host: &Host, pool: &SqlitePool, at: f64) -> usize {
    let tracks: Vec<LinkTrack> = host.using::<PlanLink>(PLAN_LINK).map_or_default(|l| (l.tracks)());
    if tracks.is_empty() {
        return 0;
    }
    let dir = host.using::<DirectoryCap>(DIRECTORY);
    if let Some(d) = &dir {
        d.0.refresh().await;
    }
    let schedules = host.settings("schedules").unwrap_or(Value::Null);
    let plan = host.using::<PlanCap>(PLAN);
    match calltimes::run(pool, dir.as_ref().map(|d| &*d.0), &schedules, host.settings("timezone").and_then(|z| z.as_str().map(str::to_owned)).as_deref().unwrap_or(""), &tracks, at, plan.as_ref().map(|p| &*p.times)).await {
        Ok(sent) => {
            for (rule, team, people) in sent.iter().filter(|s| s.2 > 0) {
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

/// Fire the pushes that are due, once: the key is read (made on first use) and each person not yet confirmed gets the next push of the schedule.
pub async fn push_due(host: &Host, pool: &SqlitePool, sender: &crate::webpush::Sender, at: f64) -> usize {
    let secrets = host.using::<relay_core::caps::SecretsCap>(relay_core::caps::SECRETS);
    let waiting: i64 = sqlx::query_scalar("select count(*) from crew_notification_recipients where confirmed_at is null and pushes < ?")
        .bind(crate::notifications::SCHEDULE_S.len() as i64)
        .fetch_one(pool)
        .await
        .unwrap_or(0);
    if waiting == 0 {
        return 0; // nothing is open: the key is not even read
    }
    let key = match crate::notifications::vapid_key(pool, secrets.as_ref().map(|s| &*s.0)).await {
        Ok(k) => k,
        Err(e) => {
            tracing::warn!("crew: the notification key is not available: {}", e.text);
            return 0;
        }
    };
    crate::notifications::tick(pool, &key, sender, at).await.unwrap_or_else(|e| {
        tracing::warn!("crew: notifications tick failed: {}", e.text);
        0
    })
}

/// Once a second fire due pushes; every fifth second look at the call times (a call time has a minute's grace). The two run side by side: a push
/// service that does not answer must not make a call time's minute pass.
pub async fn run(host: Host, pool: SqlitePool, sender: crate::webpush::Sender) {
    let pushes = async {
        loop {
            push_due(&host, &pool, &sender, now()).await;
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    };
    let times = async {
        let mut beat: u64 = 0;
        loop {
            let at = now();
            once(&host, &pool, at).await;
            if beat.is_multiple_of(3) {
                wifi(&host, &pool, at).await; // the controller is read every 30 seconds by default
            }
            beat += 1;
            tokio::time::sleep(EVERY).await;
        }
    };
    tokio::join!(pushes, times);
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
    let tracks: Vec<LinkTrack> = host.using::<PlanLink>(PLAN_LINK).map_or_default(|l| (l.tracks)());
    if let Err(e) = crate::sync::record_positions(pool, &tracks, &today(pool).await).await {
        tracing::warn!("crew: could not learn usual positions: {}", e.text);
    }
    let found = host.using::<PlanCap>(PLAN).map_or_default(|p| crate::sync::people_of(&(p.people)()));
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

/// Wi-Fi check-in (#356): mark arrived everyone whose device the network controller sees. Does nothing while no controller module is on.
pub async fn wifi(host: &Host, pool: &SqlitePool, at: f64) -> usize {
    let Some(presence) = host.using::<PresenceCap>(PRESENCE) else { return 0 };
    let clients = presence.0.online();
    if clients.is_empty() {
        return 0;
    }
    let tracks: Vec<LinkTrack> = host.using::<PlanLink>(PLAN_LINK).map_or_default(|l| (l.tracks)());
    let key = crate::checkin::plan_key(&tracks, at);
    match crate::devices::arrive_present(pool, &clients, &key, at).await {
        Ok(new) => {
            for uid in &new {
                host.record("crew.checkin", "Checked in at the church (Wi-Fi)", &uid.to_string()).await;
            }
            new.len()
        }
        Err(e) => {
            tracing::warn!("crew: Wi-Fi check-in failed: {}", e.text);
            0
        }
    }
}
