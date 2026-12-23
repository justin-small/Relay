#![allow(clippy::unwrap_used, reason = "a test panics to fail")]
//! Keyword alerts (#839): what matches, when it fires, and that the same words never fire twice. The settings, and properties that hold for any text.

use quickcheck::quickcheck;
use relay_module_talkback::alerts::{clean, contains, marks, rules, words, Alert, Rule, Tracker, DEFAULT_COOLDOWN_S, MAX_ALERTS, MAX_COOLDOWN_S, MAX_NAME_CHARS, MAX_PHRASES, MAX_PHRASE_CHARS};
use relay_module_talkback::settings::{alerts, clean_settings};
use serde_json::{json, Value};

fn lanes() -> Vec<String> {
    vec!["a".to_owned(), "b".to_owned()]
}

fn rule(phrases: &[&str], cooldown: i64) -> Vec<Rule> {
    rules(&clean(Some(&json!([{"id": "x", "name": "X", "phrases": phrases, "cooldown_s": cooldown}])), &lanes()), "a")
}

fn matched(found: &[relay_module_talkback::alerts::Found]) -> Vec<&str> {
    found.iter().map(|f| f.matched.as_str()).collect()
}

/// A finished line with no partial text before it.
fn line(rules: &[Rule], text: &str) -> Vec<String> {
    Tracker::default().finish(rules, text, "", 0.0).into_iter().map(|f| f.matched).collect()
}

#[test]
fn whole_words_whatever_the_case_accents_or_punctuation() {
    let r = rule(&["stand by", "José"], 0);
    assert_eq!(line(&r, "STAND, by!"), ["STAND, by"]);
    assert_eq!(line(&r, "Where is JOSE?"), ["JOSE"]);
    assert_eq!(line(&r, "Jose\u{301} stand\n by"), ["Jose\u{301}", "stand\n by"], "accents typed as marks, any spacing");
    assert_eq!(line(&r, "standby, stands by, stand bye, Joseph, by stand"), Vec::<String>::new());
    assert_eq!(line(&rule(&["go"], 0), "going to the logo, ago"), Vec::<String>::new());
    assert_eq!(line(&rule(&["камера"], 0), "Камера два"), ["Камера"], "not only Latin letters");
    assert_eq!(line(&rule(&["stand", "stand by"], 0), "stand by"), ["stand by"], "the longest phrase, once");
    assert!(contains("please stand by now", "Stand By") && !contains("stand", "stand by") && !contains("anything", "?!"));
}

#[test]
fn marks_are_character_ranges_merged_across_alerts() {
    let all = clean(Some(&json!([{"phrases": ["stand by"]}, {"phrases": ["by two"]}, {"phrases": ["é"]}])), &lanes());
    let r = rules(&all, "a");
    assert_eq!(marks(&r, "😀 stand by two, É"), [[2, 14], [16, 17]]);
    assert_eq!(marks(&r, "nothing"), Vec::<[usize; 2]>::new());
    assert_eq!(marks(&[], "stand by"), Vec::<[usize; 2]>::new());
}

#[test]
fn panel_lines_share_the_cooldown_and_leave_the_line_being_said_alone() {
    let r = rule(&["go"], 10);
    let mut t = Tracker::default();
    assert_eq!(t.aside(&r, "go", 100.0).len(), 1);
    assert!(t.aside(&r, "go", 105.0).is_empty(), "a second panel line inside the cooldown");
    assert_eq!(t.aside(&r, "go", 110.0).len(), 1);
    let r = rule(&["go"], 0);
    assert_eq!(t.partial(&r, "go now", false, 200.0).0.len(), 1);
    assert_eq!(t.aside(&r, "go", 201.0).len(), 1);
    assert!(t.finish(&r, "go now", "go now", 202.0).is_empty(), "the lane's own words still fire once");
}

#[test]
fn a_cooldown_holds_a_second_firing_until_it_has_passed() {
    let r = rule(&["go"], 10);
    let mut t = Tracker::default();
    assert_eq!(matched(&t.finish(&r, "go go", "", 100.0)), ["go"], "said twice at once, fired once");
    assert!(t.finish(&r, "go", "", 109.9).is_empty());
    assert_eq!(t.finish(&r, "go", "", 110.0).len(), 1);
    assert_eq!(line(&rule(&["go"], 0), "go go").len(), 2, "no cooldown, each time");
    // held back by the cooldown while partial, it does not come out when the line finishes later
    let mut t = Tracker::default();
    t.finish(&r, "go", "", 0.0);
    assert!(t.partial(&r, "go now", false, 5.0).0.is_empty());
    assert!(t.finish(&r, "go now", "go now", 50.0).is_empty());
}

#[test]
fn a_match_that_ends_the_partial_text_waits_for_its_last_word() {
    let r = rule(&["go"], 0);
    let mut t = Tracker::default();
    assert_eq!(t.partial(&r, "go", false, 0.0), (vec![], true));
    assert_eq!(t.partial(&r, "going", false, 0.0), (vec![], false), "it was the start of another word");
    let (found, waiting) = t.partial(&r, "going go ", false, 0.0);
    assert_eq!((matched(&found), waiting), (vec!["go"], false), "something followed it");
    let mut t = Tracker::default();
    assert_eq!(matched(&t.partial(&r, "go", true, 0.0).0), ["go"], "nothing followed it");
    assert!(t.partial(&r, "go on", false, 0.0).0.is_empty(), "and it does not fire again");
    // settled, then the word grew after all: the hit stands, and the next real one still fires
    let mut t = Tracker::default();
    t.partial(&r, "go", true, 0.0);
    assert!(t.partial(&r, "gone", false, 0.0).0.is_empty());
    assert_eq!(t.partial(&r, "gone, go.", false, 0.0).0.len(), 1);
}

#[test]
fn what_fired_from_partial_text_does_not_fire_again_when_the_line_finishes() {
    let r = rule(&["go"], 0);
    let mut t = Tracker::default();
    assert_eq!(t.partial(&r, "go, ", false, 0.0).0.len(), 1);
    assert!(t.finish(&r, "Go.", "go, ", 1.0).is_empty());
    assert_eq!(t.finish(&r, "Go.", "", 2.0).len(), 1, "the next line is new words");
    t.partial(&r, "go, ", false, 3.0);
    assert_eq!(matched(&t.finish(&r, "go, GO", "go, ", 4.0)), ["GO"], "only the one not yet fired");
    // the engine corrects the words away: nothing new, and nothing is owed to the next line
    t.partial(&r, "go ", false, 5.0);
    assert!(t.finish(&r, "No.", "go ", 6.0).is_empty());
    assert_eq!(t.finish(&r, "go", "", 7.0).len(), 1);
}

#[test]
fn a_line_cut_short_by_the_engine_does_not_fire_its_tail_twice() {
    let r = rule(&["go"], 0);
    let mut t = Tracker::default();
    assert_eq!(t.partial(&r, "we should go ", false, 0.0).0.len(), 1);
    assert!(t.finish(&r, "we should", "we should go ", 10.0).is_empty(), "the engine kept 'go' for the next line");
    assert!(t.partial(&r, "now ", false, 10.0).0.is_empty());
    assert!(t.finish(&r, "go now", "now ", 11.0).is_empty(), "already fired");
    assert_eq!(t.finish(&r, "go", "", 12.0).len(), 1);
    // carried and newly partial-fired both count against the finished line
    t.partial(&r, "so go ", false, 13.0);
    t.finish(&r, "so", "so go ", 14.0);
    assert_eq!(t.partial(&r, "go ", false, 15.0).0.len(), 1);
    assert!(t.finish(&r, "go go", "go ", 16.0).is_empty());
    // a reset forgets what was owed
    t.partial(&r, "so go ", false, 17.0);
    t.finish(&r, "so", "so go ", 18.0);
    t.reset();
    assert_eq!(t.finish(&r, "go", "", 19.0).len(), 1);
}

#[test]
fn text_cut_from_the_front_of_a_long_partial_stops_counting() {
    let r = rule(&["go"], 0);
    let mut t = Tracker::default();
    assert_eq!(t.partial(&r, "go and wait ", false, 0.0).0.len(), 1);
    t.cut(&r, "go and wait go ", "and wait go ");
    assert_eq!(t.partial(&r, "and wait go ", false, 1.0).0.len(), 1);
}

#[test]
fn a_lane_listens_only_to_enabled_alerts_that_include_it() {
    let all = clean(Some(&json!([{"phrases": ["one"], "lanes": ["b"]}, {"phrases": ["two"], "enabled": false}, {"phrases": ["three"]}])), &lanes());
    let on = |lane| rules(&all, lane).into_iter().map(|r| r.name).collect::<Vec<_>>();
    assert_eq!(on("a"), ["three"]);
    assert_eq!(on("b"), ["one", "three"]);
}

#[test]
fn settings_are_bounded_and_cleaned() {
    assert!(clean_settings(&Value::Null).get("alerts").is_none(), "none until one is added");
    assert!(clean_settings(&json!({"alerts": [{"name": "empty", "phrases": ["?!", " "]}, 7]})).get("alerts").is_none());
    let one = |v: Value| clean(Some(&json!([v])), &lanes()).remove(0);
    let a = one(json!({"phrases": ["  Stand\u{7}  by ", "stand BY", "go"], "cooldown_s": -1}));
    assert_eq!((a.id.as_str(), a.name.as_str(), a.enabled, a.cooldown_s), ("alert-1", "Stand by", true, DEFAULT_COOLDOWN_S));
    assert_eq!(a.phrases, ["Stand by", "go"]);
    assert_eq!(one(json!({"phrases": ["x"], "cooldown_s": MAX_COOLDOWN_S})).cooldown_s, MAX_COOLDOWN_S);
    assert_eq!(one(json!({"phrases": ["x"], "cooldown_s": MAX_COOLDOWN_S + 1})).cooldown_s, DEFAULT_COOLDOWN_S);
    let long = one(json!({"name": "n".repeat(99), "phrases": ["p".repeat(99)]}));
    assert_eq!((long.name.len(), long.phrases[0].len()), (MAX_NAME_CHARS, MAX_PHRASE_CHARS));
    assert_eq!(one(json!({"phrases": (0..30).map(|i| format!("w{i}")).collect::<Vec<_>>()})).phrases.len(), MAX_PHRASES);
    assert_eq!(clean(Some(&json!(vec![json!({"phrases": ["x"]}); 30])), &lanes()).len(), MAX_ALERTS);
    let ids: Vec<String> = clean(Some(&json!([{"id": "alert-2", "phrases": ["x"]}, {"id": "alert-2", "phrases": ["x"]}, {"id": "No", "phrases": ["x"]}])), &lanes()).into_iter().map(|a| a.id).collect();
    assert_eq!(ids, ["alert-2", "alert-3", "alert-4"]);
    // a filter naming only lanes that are gone is turned off, not widened to every lane
    let gone = one(json!({"phrases": ["x"], "lanes": ["z"]}));
    assert_eq!((gone.enabled, gone.lanes.len()), (false, 0));
    assert_eq!(one(json!({"phrases": ["x"], "lanes": ["z", "b", "b"]})).lanes, ["b"]);
    let saved = clean_settings(&json!({"lanes": [{"id": "a"}], "alerts": [{"phrases": ["x"], "lanes": ["a"]}]}));
    assert_eq!(alerts(&saved).iter().map(|a| a.lanes.clone()).collect::<Vec<_>>(), [["a".to_owned()]]);
}

quickcheck! {
    /// Matching never panics, and a match is only ever of words the text has.
    fn matching_never_panics_or_invents_a_match(text: String, partial: String, phrase: String) -> bool {
        let r = rule(&[&phrase], 0);
        let mut t = Tracker::default();
        let early = t.partial(&r, &partial, false, 0.0).0;
        let late = t.finish(&r, &text, &partial, 1.0);
        let said = words(&text);
        let spans_fit = marks(&r, &text).iter().all(|[from, to]| from < to && *to <= text.chars().count());
        let has = |where_: &str, f: &relay_module_talkback::alerts::Found| contains(where_, &f.matched) && contains(&f.matched, &phrase);
        early.iter().all(|f| has(&partial, f)) && late.iter().all(|f| has(&text, f)) && spans_fit && (!said.is_empty() || late.is_empty())
    }

    /// Text without the phrase's words never fires.
    fn text_without_the_phrase_never_fires(text: Vec<u8>) -> bool {
        let text: String = text.iter().map(|b| [' ', 'a', 'b', '.', 'é'][usize::from(*b) % 5]).collect();
        line(&rule(&["zz top"], 0), &text).is_empty() && marks(&rule(&["zz"], 0), &text).is_empty()
    }

    /// Cleaning what is clean changes nothing.
    fn cleaning_alerts_is_idempotent(name: String, phrases: Vec<String>, lane: String, cooldown: i64) -> bool {
        let raw = json!([{"id": name, "name": name, "phrases": phrases, "lanes": [lane, "a"], "cooldown_s": cooldown}, {"phrases": [name], "lanes": [lane]}]);
        let once = clean(Some(&raw), &lanes());
        let again = clean(Some(&json!(once.iter().map(Alert::to_value).collect::<Vec<_>>())), &lanes());
        once == again
    }

    /// However a line arrives in pieces, one saying of a phrase fires once.
    fn a_phrase_said_once_fires_once_however_it_arrives(cuts: Vec<u8>, settles: Vec<bool>) -> bool {
        let r = rule(&["stand by"], 0);
        let whole: Vec<char> = "please stand by now".chars().collect();
        let mut at: Vec<usize> = cuts.iter().map(|c| usize::from(*c) % whole.len()).collect();
        at.sort_unstable();
        at.push(whole.len());
        let mut t = Tracker::default();
        let mut fired = 0;
        for (i, end) in at.iter().enumerate() {
            let so_far: String = whole[..*end].iter().collect();
            fired += t.partial(&r, &so_far, settles.get(i).copied().unwrap_or(false), 0.0).0.len();
        }
        let all: String = whole.iter().collect();
        fired + t.finish(&r, &all, &all, 1.0).len() == 1
    }
}

// ------------------------------------------------------------------ what leaves talkback (#840)
mod outward {
    use quickcheck::quickcheck;
    use relay_module_talkback::outward::{excerpt, runnable, Action, Guard, Kind, ACTION_GAP_S, BURST, MAX_OWN, MAX_VALUE, OWN_WORDS_S, WINDOW_S};
    use serde_json::json;

    #[test]
    fn an_action_is_one_of_three_kinds_with_a_target() {
        let run = Action::clean(&json!({"kind": "run", "target": "obs", "value": format!(" Wide\n{}", "x".repeat(100))})).unwrap();
        assert_eq!((run.kind, run.target.as_str(), run.value.chars().count()), (Kind::Run, "obs", MAX_VALUE - 1));
        assert_eq!(Action::clean(&json!({"kind": "flash", "target": "b1", "value": "ignored"})).unwrap().value, "");
        assert_eq!(Action::clean(&run.to_value()), Some(run));
        assert!(Action::clean(&json!({"kind": "flash", "target": "x".repeat(64)})).is_some(), "the longest target");
        for bad in [json!(null), json!({"kind": "message"}), json!({"kind": "message", "target": ""}), json!({"kind": "flash", "target": "x".repeat(65)}), json!({"kind": "run", "target": "Obs X"})] {
            assert_eq!(Action::clean(&bad), None, "{bad}");
        }
        assert!(runnable("capture-start") && !runnable("alert") && !runnable(""));
    }

    #[test]
    fn the_guard_counts_in_windows_and_forgets_its_own_words() {
        let mut g = Guard::default();
        assert!((0..BURST).all(|_| g.may_send(100.0)));
        assert!(!g.may_send(100.0 + WINDOW_S - 0.1));
        assert!(g.may_send(100.0 + WINDOW_S));
        assert!(g.may_act("a", 100.0) && g.may_act("b", 100.0));
        assert!(!g.may_act("a", 100.0 + ACTION_GAP_S - 0.1));
        assert!(g.may_act("a", 100.0 + ACTION_GAP_S));
        g.own_words("Camera two, STAND BY.", 100.0);
        assert!(g.is_own("stand by", 100.0 + OWN_WORDS_S - 0.1));
        assert!(!g.is_own("stand by", 100.0 + OWN_WORDS_S));
        assert!(!g.is_own("go", 100.0));
        for _ in 1..MAX_OWN {
            g.own_words("something else", 100.0);
        }
        assert!(g.is_own("stand by", 100.0), "a saying is kept until as many have followed it");
        g.own_words("something else", 100.0);
        assert!(!g.is_own("stand by", 100.0), "only so many sayings are kept");
    }

    #[test]
    fn an_excerpt_keeps_the_words_that_matched() {
        assert_eq!(excerpt("short", "short", 10), "short");
        assert_eq!(excerpt("aaaaaaaaaa go bbbbbbbbbb", "go", 6), "a go b");
        assert_eq!(excerpt("go bbbbbbbbbb", "go", 4), "go b");
        assert_eq!(excerpt("bbbbbbbbbb go", "go", 4), "b go");
    }

    quickcheck! {
        fn an_excerpt_is_never_longer_than_asked(line: String, matched: String, max: u8) -> bool {
            excerpt(&line, &matched, usize::from(max)).chars().count() <= usize::from(max)
        }

        fn any_action_read_back_is_the_same(kind: String, target: String, value: String) -> bool {
            [kind.as_str(), "run", "flash"].iter().all(|k| {
                Action::clean(&json!({"kind": k, "target": target, "value": value})).is_none_or(|a| Action::clean(&a.to_value()) == Some(a))
            })
        }
    }
}
