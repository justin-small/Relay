//! The songs ProPresenter logged for CCLI, fetched by the Relay Helper on its computer (#1146): one row per song, for the
//! report after a service. The log is ProPresenter's own; Relay only reads it.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::time::{SystemTime, UNIX_EPOCH};

use relay_core::caps::{HelpersCap, HELPERS};
use relay_core::timewin;
use relay_core::Host;
use serde_json::{json, Value};

/// The longest window that can be asked for; 0 is the whole log.
pub const MAX_DAYS: i64 = 366;

/// The songs shown since `since` (Unix seconds), most recently shown first: `[{title, ccli, times, last}]`.
#[must_use]
pub fn songs(entries: &Value, since: i64) -> Vec<Value> {
    let mut found: BTreeMap<(i64, String), (u64, i64)> = BTreeMap::new();
    for e in entries.as_array().into_iter().flatten() {
        let at = e["at"].as_i64().unwrap_or(0);
        if at < since {
            continue;
        }
        let key = (e["ccli"].as_i64().unwrap_or(0), e["title"].as_str().unwrap_or("").to_owned());
        let row = found.entry(key).or_insert((0, at));
        row.0 += 1;
        row.1 = row.1.max(at);
    }
    let mut rows: Vec<_> = found.into_iter().collect();
    rows.sort_by(|a, b| b.1 .1.cmp(&a.1 .1).then_with(|| a.0.cmp(&b.0)));
    rows.into_iter().map(|((ccli, title), (times, last))| json!({"title": title, "ccli": ccli, "times": times, "last": timewin::iso(last)})).collect()
}

/// A cell a spreadsheet reads as text: a title that looks like a formula is kept from being one.
fn cell(text: &str) -> String {
    let guard = if text.starts_with(['=', '+', '-', '@', '\t', '\r']) { "'" } else { "" };
    format!("\"{guard}{}\"", text.replace('"', "\"\""))
}

#[must_use]
pub fn csv(rows: &[Value]) -> String {
    let mut out = String::from("Title,CCLI number,Times shown,Last shown (UTC)\r\n");
    for r in rows {
        let ccli = r["ccli"].as_i64().filter(|n| *n > 0).map_or_default(|n| n.to_string());
        let _ = write!(out, "{},{ccli},{},{}\r\n", cell(r["title"].as_str().unwrap_or("")), r["times"], r["last"].as_str().unwrap_or(""));
    }
    out
}

/// The songs of the last `days` days, from the lead computer's helper. The error is a sentence for the operator.
pub async fn report(host: &Host, days: i64) -> Result<Vec<Value>, String> {
    let Some(h) = host.using::<HelpersCap>(HELPERS) else {
        return Err("No connected helper can read ProPresenter's CCLI log. Install the Relay Helper on that computer and pair it.".into());
    };
    let answer = crate::songs::ask(host, &h, "ccli_log", json!({})).await.map_err(|e| e.0)?;
    let now = SystemTime::now().duration_since(UNIX_EPOCH).ok().and_then(|d| i64::try_from(d.as_secs()).ok()).unwrap_or(0);
    let since = if days == 0 { i64::MIN } else { now.saturating_sub(days.saturating_mul(86_400)) };
    Ok(songs(&answer["entries"], since))
}
