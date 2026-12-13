#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! Which plan songs get a new ProPresenter song, and what goes in it (#631).

use relay_module_propresenter::plsongs::{pick, song_of};
use relay_module_propresenter::songs::build_files;
use serde_json::{json, Value};

const LYRICS: &str = "Verse 1\nLine one\nLine two\n\nChorus\nSing it out";

fn plan_song(id: &str, title: &str, lyrics: &str) -> Value {
    json!({"id": id, "title": title, "lyrics": lyrics, "sequence": ["V1", "C", "V1"], "arrangement": "Sunday", "key": "G", "author": "A Writer", "copyright": "A Press", "ccli_number": 1234})
}

#[test]
fn a_song_keeps_sections_arrangement_and_ccli() {
    let song = song_of(&plan_song("1", "New Song", LYRICS)).unwrap();
    assert_eq!(song["sections"].as_array().unwrap().iter().map(|s| s["name"].clone()).collect::<Vec<_>>(), [json!("Verse 1"), json!("Chorus")]);
    assert_eq!(song["arrangements"], json!([{"name": "Sunday", "sections": ["Verse 1", "Chorus", "Verse 1"]}]));
    assert_eq!((song["ccli_number"].clone(), song["music_key"].clone()), (json!(1234), json!("G")));
    assert_eq!(build_files(&json!([song])).unwrap()[0]["name"], "New Song.pro", "and it is a file ProPresenter can open");

    let mut unknown = plan_song("1", "New Song", LYRICS);
    unknown["sequence"] = json!(["V1", "Vamp"]);
    assert!(song_of(&unknown).unwrap().get("arrangements").is_none(), "a label with no section: no arrangement, so nothing is dropped");
    assert!(song_of(&plan_song("1", "Bare", "  ")).is_none());

    // an unreadable sheet does not matter when the lyrics are typed
    let mut unreadable = plan_song("1", "New Song", LYRICS);
    unreadable["pdf"] = json!("aGVsbG8=");
    assert_eq!(song_of(&unreadable).unwrap()["sections"].as_array().unwrap().len(), 2);
}

#[test]
fn chords_and_band_notes_stay_off_the_slides() {
    let chart = "Intro\n| Gm /// | Eb /// |\n\nVerse 1\nGm        Eb\nIn\tthe bleak\nb  B   F/A\nA dad and a bee\n\nSequence:\nV1 - solo";
    let mut song = plan_song("1", "New Song", chart);
    song["sequence"] = json!(["Intro", "Verse 1 - Solo", "Outro", "V1"]);
    let song = song_of(&song).unwrap();
    assert_eq!(song["sections"].as_array().unwrap().len(), 1, "{song}");
    assert_eq!(song["sections"][0]["slides"][0]["text"], "In the bleak\nA dad and a bee");
    assert_eq!(song["arrangements"][0]["sections"], json!(["Verse 1", "Verse 1"]));
}

#[test]
fn only_songs_propresenter_lacks_are_made() {
    let songs = [
        plan_song("1", "Matched", LYRICS),
        plan_song("2", "Two Fit", LYRICS),
        plan_song("3", "In Library", LYRICS),
        plan_song("4", "New Song", LYRICS),
        plan_song("5", "No Words", ""),
        plan_song("6", "New Song", LYRICS),
    ];
    let rows = [
        json!({"item_id": "1", "status": "matched"}),
        json!({"item_id": "2", "status": "ambiguous"}),
        json!({"item_id": "3", "status": "placeholder"}),
        json!({"item_id": "4", "status": "unmatched"}),
        json!({"item_id": "5", "status": "unmatched"}),
    ];
    let got = pick(&songs, &rows, &[json!({"uuid": "u", "name": "in library"})]);
    assert_eq!(got.songs.iter().map(|s| s["name"].clone()).collect::<Vec<_>>(), [json!("New Song")], "a song twice in the plan is made once");
    assert_eq!((got.have, got.unsure, got.no_lyrics), (vec!["Matched".to_owned(), "In Library".to_owned()], vec!["Two Fit".to_owned()], vec!["No Words".to_owned()]));
}
