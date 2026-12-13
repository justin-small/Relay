//! Song files for the followed Planning Center plan (#631): each plan song ProPresenter does not have yet is built from its lyrics and opened in
//! ProPresenter by the Relay Helper. A song that matches, or might match, one in ProPresenter is left alone, since opening a second copy cannot
//! be undone over the API. The playlist is then built by the link, as before.

use relay_core::caps::{PlanSongs, PLAN_SONGS};
use relay_core::text::same_name;
use relay_core::Host;
use serde_json::{json, Value};

use crate::pclink::{Link, LinkFail};
use crate::songs::{self, SendError};

/// What came of it: `ready` songs to send, and why the rest were not.
#[derive(Debug, Default)]
pub struct Picked {
    pub songs: Vec<Value>,
    pub have: Vec<String>,
    pub unsure: Vec<String>,
    pub no_lyrics: Vec<String>,
}

fn said(v: &Value, key: &str) -> String {
    v[key].as_str().unwrap_or("").trim().to_owned()
}

/// The section a sequence label means: the same name, or the short form Planning Center uses (`V1`, `C`, `PC`, `B`).
fn section_for<'a>(label: &str, sections: &'a [String]) -> Option<&'a String> {
    let flat = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase();
    let want = flat(label);
    if let Some(found) = sections.iter().find(|s| flat(s) == want) {
        return Some(found);
    }
    let letters: String = want.chars().take_while(|c| c.is_alphabetic()).collect();
    let digits = want.strip_prefix(&letters).unwrap_or("");
    let word = match letters.as_str() {
        "v" => "verse",
        "c" => "chorus",
        "pc" => "prechorus",
        "b" => "bridge",
        "i" => "intro",
        "o" => "outro",
        "t" => "tag",
        _ => return None,
    };
    let full = format!("{word}{digits}");
    // "C" may be printed as "Chorus 1", and "V1" as a bare "Verse".
    let other = match digits {
        "" => format!("{word}1"),
        "1" => word.to_owned(),
        _ => full.clone(),
    };
    sections.iter().find(|s| flat(s) == full).or_else(|| sections.iter().find(|s| flat(s) == other))
}

/// One song as the song files take it, or `None` when it has no lyrics to make slides from.
pub fn song_of(s: &Value) -> Option<Value> {
    // The printed lyric sheet first; the arrangement's typed lyrics when there is none, or it cannot be read.
    let from = |payload: Value| songs::parse_text(&payload).ok().and_then(|r| r["sections"].as_array().filter(|l| !l.is_empty()).cloned());
    let (pdf, lyrics) = (said(s, "pdf"), said(s, "lyrics"));
    let sheet = (!pdf.is_empty()).then(|| from(json!({"pdf_b64": pdf, "translation": false}))).flatten();
    let typed = || (!lyrics.is_empty()).then(|| from(json!({"text": lyrics, "translation": false}))).flatten();
    let sections = sheet.or_else(typed)?;
    let names: Vec<String> = sections.iter().map(|x| said(x, "name")).collect();
    // An arrangement only when every label in the sequence names a section; a partial one would drop lyrics.
    let labels: Vec<&str> = s["sequence"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let order: Option<Vec<&String>> = labels.iter().map(|l| section_for(l, &names)).collect();
    let mut song = json!({
        "name": said(s, "title"), "sections": sections, "author": said(s, "author"), "publisher": said(s, "copyright"),
        "music_key": said(s, "key"), "ccli_number": s["ccli_number"].as_i64().unwrap_or(0), "show_ccli": s["ccli_number"].as_i64().unwrap_or(0) > 0,
    });
    if let Some(order) = order.filter(|o| !o.is_empty()) {
        let name = Some(said(s, "arrangement")).filter(|n| !n.is_empty()).unwrap_or_else(|| "Plan".to_owned());
        song["arrangements"] = json!([{"name": name, "sections": order}]);
        song["selected_arrangement"] = json!(name);
    }
    Some(song)
}

/// Which of the plan's songs to make, from the link's matching rows and the presentations ProPresenter has (`pool`).
pub fn pick(plan_songs: &[Value], rows: &[Value], pool: &[Value]) -> Picked {
    let mut out = Picked::default();
    let mut seen: Vec<String> = Vec::new();
    for s in plan_songs {
        let title = said(s, "title");
        let same = title.to_lowercase();
        if title.is_empty() || seen.contains(&same) {
            continue;
        }
        seen.push(same);
        // "placeholder" is ProPresenter's synced playlist saying it has no presentation for the item, so the library is checked by name.
        let in_library = || pool.iter().any(|p| same_name(&said(p, "name"), &title));
        match rows.iter().find(|r| r["item_id"] == s["id"]).and_then(|r| r["status"].as_str()) {
            Some("matched") => out.have.push(title),
            // Two that fit: the operator pairs one. Making a third copy could not be taken back.
            Some("ambiguous") => out.unsure.push(title),
            _ if in_library() => out.have.push(title),
            _ => match song_of(s) {
                Some(song) => out.songs.push(song),
                None => out.no_lyrics.push(title),
            },
        }
    }
    out
}

/// Build and send the plan's missing songs.
pub async fn make(host: &Host, link: &Link) -> Result<Value, LinkFail> {
    let track = link.track().ok_or(LinkFail::Told("no_plan"))?;
    let plan = track.plan.as_ref().and_then(|p| p["id"].as_str()).ok_or(LinkFail::Told("no_plan"))?.to_owned();
    let source = host.using::<PlanSongs>(PLAN_SONGS).ok_or(LinkFail::Told("no_plan"))?;
    // Matched against what ProPresenter has now, not a cached list: a song added a minute ago must not be made again.
    link.refresh().await?;
    let plan_songs = (source.0)(track.service_type.clone(), plan).await.map_err(|_| LinkFail::Told("no_lyrics_read"))?;
    let picked = pick(&plan_songs, &link.rows(), &link.pool());
    let sent = if picked.songs.is_empty() {
        json!({"sent": 0, "files": []})
    } else {
        songs::send(host, &Value::Array(picked.songs)).await.map_err(|e| match e {
            SendError::Helper(_) => LinkFail::Told("no_helper"),
            SendError::Song(_) => LinkFail::Invalid,
        })?
    };
    Ok(json!({"sent": sent["sent"], "files": sent["files"], "already_there": picked.have, "check_pairing": picked.unsure, "no_lyrics": picked.no_lyrics}))
}
