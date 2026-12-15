//! What a send into a mix is said to do on the signal path (#931).

use relay_module_audio_mixers::mirror::Strip;
use relay_module_audio_mixers::models::OFF_DB;
use relay_module_audio_mixers::trace::judge;

fn strip(key: &str, muted: Option<bool>, db: Option<f64>) -> Strip {
    Strip { muted, db, ..Strip::new(key) }
}

fn state(connected: bool, input: &Strip, mix: &Strip, on: bool, level: Option<f64>) -> &'static str {
    judge("FOH", connected, input, mix, on, level).0
}

#[test]
fn a_mute_a_fader_or_a_silent_desk_is_said() {
    let (live, mix) = (strip("in1", Some(false), Some(0.0)), strip("mix1", Some(false), Some(0.0)));
    assert_eq!(state(true, &live, &mix, true, Some(0.0)), "ok");
    assert_eq!(state(false, &live, &mix, true, Some(0.0)), "offline");
    assert_eq!(state(true, &strip("in1", Some(true), None), &mix, true, None), "muted");
    assert_eq!(state(true, &live, &strip("mix1", Some(true), None), true, None), "muted");
    assert_eq!(state(true, &live, &mix, false, None), "broken");
    assert_eq!(state(true, &live, &mix, true, Some(OFF_DB)), "muted");
    assert_eq!(state(true, &strip("in1", Some(false), Some(OFF_DB)), &mix, true, None), "muted");
    assert_eq!(state(true, &strip("in1", None, None), &mix, true, None), "unknown", "a mute the desk has not said is not guessed");
}
