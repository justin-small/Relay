//! Song files for the followed Planning Center plan (#631): each plan song ProPresenter does not have yet is built from its lyrics and opened in
//! ProPresenter by the Relay Helper. A song that matches, or might match, one in ProPresenter is left alone, since opening a second copy cannot
//! be undone over the API. The playlist is then built by the link, as before.

use base64::Engine;
use relay_core::caps::{PlanSongs, PLAN_SONGS};
use relay_core::text::same_name;
use relay_core::Host;
use serde_json::{json, Value};

use crate::pclink::{Link, LinkFail};
use crate::songparse;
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

/// A chord row or bar line (`| Gm /// |`), which is for the band. A printed chart can split "Bb" into "b  B", so any row made only of
/// chord letters counts.
fn is_chords(line: &str) -> bool {
    let t = line.trim();
    t.starts_with('|')
        || (!t.is_empty() && t.split_whitespace().all(|w| w.starts_with(['A', 'B', 'C', 'D', 'E', 'F', 'G', 'b', '#', '/']) && w.chars().all(|c| "ABCDEFGmbajdinsuf#0123456789/()|+".contains(c))))
}

/// The words to sing: the sheet's title, chord rows, "(rep)" and the arranger's "Sequence:" notes are left out, and tabs between words become
/// one space.
fn words(text: &str, title: &str) -> String {
    let flat = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase();
    let title = flat(title);
    text.lines()
        .take_while(|l| !l.replace("<b>", "").replace("</b>", "").trim().starts_with("Sequence:"))
        .filter(|l| !is_chords(l) && !l.trim().to_lowercase().starts_with("(rep") && flat(l) != title)
        .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The sections with words in them.
fn sections_of(text: &str, title: &str) -> Option<Vec<Value>> {
    let read = songs::parse_text(&json!({"text": words(text, title), "translation": false})).ok()?;
    let sung: Vec<Value> = read["sections"].as_array()?.iter().filter(|x| x["slides"].as_array().into_iter().flatten().any(|sl| !said(sl, "text").is_empty())).cloned().collect();
    (!sung.is_empty()).then_some(sung)
}

/// One song as the song files take it, or `None` when it has no lyrics to make slides from.
pub fn song_of(s: &Value) -> Option<Value> {
    // The arrangement's typed lyrics first: the printed sheet Planning Center makes of them wraps long lines. Else the PDF.
    let typed = said(s, "lyrics");
    let sheet = || base64::engine::general_purpose::STANDARD.decode(said(s, "pdf")).ok().and_then(|d| songparse::pdf_text(&d).ok());
    let title = said(s, "title");
    let sections = sections_of(&typed, &title).or_else(|| sheet().and_then(|t| sections_of(&t, &title)))?;
    let names: Vec<String> = sections.iter().map(|x| said(x, "name")).collect();
    // An arrangement only when every label in the sequence names a section; a partial one would drop lyrics.
    let labels: Vec<&str> = s["sequence"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    // "Bridge - Solo" is the bridge; an intro or instrumental with no words has no slide to play.
    let order: Option<Vec<&String>> = labels
        .iter()
        .map(|l| l.split(" - ").next().unwrap_or(l))
        .filter(|l| section_for(l, &names).is_some() || !["intro", "interlude", "instrumental", "outro", "turnaround"].contains(&l.trim().to_lowercase().as_str()))
        .map(|l| section_for(l, &names))
        .collect();
    let mut song = json!({
        "name": said(s, "title"), "sections": sections, "author": said(s, "author"), "publisher": said(s, "copyright"),
        // A key ProPresenter cannot hold is left off rather than losing the song.
        "music_key": Some(said(s, "key")).filter(|k| crate::ppfile::key_known(k)).unwrap_or_default(), "ccli_number": s["ccli_number"].as_i64().unwrap_or(0), "show_ccli": s["ccli_number"].as_i64().unwrap_or(0) > 0,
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
    // A song that cannot be made into a file is named, and the others still go.
    let (ready, failed): (Vec<Value>, Vec<Value>) = picked.songs.into_iter().partition(|s| songs::build_files(&json!([s])).is_ok());
    let failed: Vec<String> = failed.iter().map(|s| said(s, "name")).collect();
    let sent = if ready.is_empty() {
        json!({"sent": 0, "files": []})
    } else {
        songs::send(host, &Value::Array(ready)).await.map_err(|e| match e {
            SendError::Helper(_) => LinkFail::Told("no_helper"),
            SendError::Song(_) => LinkFail::Invalid,
        })?
    };
    Ok(json!({"sent": sent["sent"], "files": sent["files"], "already_there": picked.have, "check_pairing": picked.unsure, "no_lyrics": picked.no_lyrics, "failed": failed}))
}
