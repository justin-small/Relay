//! "Test against my gear" for a sound desk (#936). The check opens its own connection with a mirror of its own, so the desk
//! Relay is following is not touched. Only the write check changes the desk: it mutes or unmutes the one channel the operator
//! chose and confirmed, then puts it back.

use std::fmt::Write as _;
use std::sync::Arc;
use std::time::{Duration, Instant};

use relay_core::bench::{step, trace, Dir, Frame, Outcome, Tap, TEXT};
use relay_core::Net;
use serde_json::{json, Value};

use crate::ah::{Midi, MidiParser, SYSEX};
use crate::drivers::{make, Cfg, Driver, Tuning};
use crate::mirror::Mirror;
use crate::models::Model;
use crate::osc::{self, Arg};

/// How long the desk has to answer, and then to finish answering.
const ANSWER: Duration = Duration::from_secs(4);
const SETTLE: Duration = Duration::from_millis(700);
/// How long a UDP desk has for everything it is asked, so a late answer is not taken for a change made on the desk.
const LOADED: Duration = Duration::from_secs(15);
/// How long the desk is left changed, so the operator can see it.
const SHOWN: Duration = Duration::from_millis(1500);
/// The longest the check waits for someone to touch the desk.
pub const MAX_WATCH: u64 = 20;

pub struct Options {
    pub capture: bool,
    /// Seconds to wait for a change made on the desk; 0: do not wait.
    pub watch: u64,
    /// The channel to mute and unmute, and whether the desk Relay follows says it is muted now.
    pub write: Option<(String, Option<bool>)>,
}

async fn until(limit: Duration, mut done: impl FnMut() -> bool) -> bool {
    let began = Instant::now();
    loop {
        if done() {
            return true;
        }
        if began.elapsed() >= limit {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

pub async fn run(cfg: Cfg, model: &'static Model, net: Net, tuning: Tuning, options: Options) -> Value {
    let (host, name) = (cfg.host.clone(), cfg.name.clone());
    let secrets = [host.as_str(), name.as_str()];
    let mirror = Mirror::new(model);
    let driver = make(cfg, Arc::clone(&mirror), net, tuning);
    let tap = Tap::new();
    if options.capture {
        driver.record(Arc::clone(&tap));
    }
    driver.start();
    let steps = check(&driver, &mirror, &options).await;
    let product = relay_core::bench::scrub(&mirror.product(), &secrets);
    driver.stop().await;
    json!({
        "module": "audio_mixers", "relay": env!("CARGO_PKG_VERSION"), "model": model.id, "product": product,
        "steps": steps, "trace": trace(render(model.family, tap.take()), &secrets),
    })
}

/// How many strips have a name, a mute state and a fader level.
fn counts(mirror: &Mirror) -> (usize, usize, usize, usize) {
    let state = mirror.read();
    let count = |f: fn(&crate::mirror::Strip) -> bool| state.strips.iter().filter(|s| f(s)).count();
    (count(|s| s.name.is_some()), count(|s| s.muted.is_some()), count(|s| s.db.is_some()), count(|s| s.meter.is_some()))
}

/// What a change made on the desk would change.
fn marks(mirror: &Mirror) -> String {
    let state = mirror.read();
    state.strips.iter().fold(format!("{:?}", state.scene), |mut out, s| {
        let _ = write!(out, "|{:?}{:?}{:?}", s.name, s.muted, s.db);
        out
    })
}

async fn check(driver: &Arc<Driver>, mirror: &Arc<Mirror>, options: &Options) -> Vec<Value> {
    let model = mirror.model;
    if !until(ANSWER, || driver.connected()).await {
        let why = driver.error();
        let why = if why.is_empty() { "No answer from the desk.".to_owned() } else { why };
        let secrets = [driver.cfg.host.as_str(), driver.cfg.name.as_str()];
        return vec![step("Connect", Outcome::Fail, relay_core::bench::scrub(&why, &secrets))];
    }
    let mut steps = vec![step("Connect", Outcome::Pass, "Connected on a connection of its own.")];
    until(ANSWER, || counts(mirror) != (0, 0, 0, 0)).await;
    tokio::time::sleep(SETTLE).await;
    until(LOADED, || !driver.loading()).await;
    // A WING's meters are asked for on a second connection, once the first is up.
    if model.meters {
        until(ANSWER, || counts(mirror).3 > 0).await;
    }
    let (names, mutes, levels, meters) = counts(mirror);

    steps.push(match (mirror.product().is_empty(), matches!(model.family, "yamaha" | "x32")) {
        (false, _) => step("Model", Outcome::Pass, "The desk said what it is."),
        (true, true) => step("Model", Outcome::Unexpected, "The desk did not say what it is."),
        (true, false) => step("Model", Outcome::Skipped, "This desk is not asked what it is."),
    });
    steps.push(match (names, model.name_len) {
        (_, 0) => step("Channel names", Outcome::Skipped, "This desk has no names over its control protocol."),
        (0, _) => step("Channel names", Outcome::Fail, "No channel name came back."),
        (n, _) => step("Channel names", Outcome::Pass, format!("{n} channels named.")),
    });
    // An Avantis, dLive, GLD or Qu is never asked for a mute or a fader: the protocol has no question for them.
    steps.push(match (mutes + levels, model.family) {
        (0, "ah") => step("Mutes and faders", Outcome::Skipped, "This desk cannot be asked for them."),
        (0, _) => step("Mutes and faders", Outcome::Fail, "No mute or fader came back."),
        _ => step("Mutes and faders", Outcome::Pass, format!("{mutes} mutes and {levels} faders read.")),
    });
    steps.push(match (model.meters, meters) {
        (false, _) => step("Meters", Outcome::Skipped, "Relay reads no meters from this desk."),
        (true, 0) => step("Meters", Outcome::Fail, "No meter reading arrived."),
        (true, n) => step("Meters", Outcome::Pass, format!("{n} channels metered.")),
    });
    steps.push(match mirror.scene() {
        Some(n) => step("Scene", Outcome::Pass, format!("Scene {n}.")),
        None => step("Scene", Outcome::Skipped, "The desk has not said which scene is current."),
    });

    steps.push(if options.watch == 0 {
        step("A change made on the desk", Outcome::Skipped, "Not waited for.")
    } else {
        let before = marks(mirror);
        if until(Duration::from_secs(options.watch.min(MAX_WATCH)), || marks(mirror) != before).await {
            step("A change made on the desk", Outcome::Pass, "The desk reported it.")
        } else {
            step("A change made on the desk", Outcome::Unexpected, "Nothing was reported. Move a fader or press a mute while the check waits.")
        }
    });
    steps.push(match &options.write {
        Some((key, muted)) => write_check(driver, mirror, key, *muted).await,
        None => step("Mute a test channel", Outcome::Skipped, "No test channel was chosen."),
    });
    steps
}

async fn write_check(driver: &Driver, mirror: &Mirror, key: &str, live: Option<bool>) -> Value {
    const LABEL: &str = "Mute a test channel";
    let muted = || mirror.strip(key).and_then(|s| s.muted);
    // What to put back: the desk's own word, else what the followed desk last knew. Unknown is not unmuted.
    let Some(before) = muted().or(live) else {
        return step(LABEL, Outcome::Skipped, format!("Relay does not know whether {key} is muted, so it was left alone. Mute or unmute it on the desk, then run the test again."));
    };
    let said = driver.mute(key, !before);
    if !said.is_empty() {
        return step(LABEL, Outcome::Fail, said);
    }
    let changed = until(ANSWER, || muted() == Some(!before)).await;
    tokio::time::sleep(SHOWN).await;
    let said = driver.mute(key, before);
    let restored = said.is_empty() && until(ANSWER, || muted() == Some(before)).await;
    let left = if before { "muted" } else { "unmuted" };
    if !restored {
        return step(LABEL, Outcome::Fail, format!("{key} may not be {left} again: check it on the desk."));
    }
    if mirror.model.family == "ah" {
        step(LABEL, Outcome::Check, format!("Sent to {key}, then {left} again. This desk does not answer: did you see it change?"))
    } else if changed {
        step(LABEL, Outcome::Pass, format!("{key} changed and was read back, then {left} again."))
    } else {
        step(LABEL, Outcome::Unexpected, format!("The desk did not report {key} changing. It is {left}."))
    }
}

// -- the trace ------------------------------------------------------------------------------------------------------------------

/// Each message as a line of text, with every free-text field (a channel, scene or desk name) left out.
pub fn render(family: &str, frames: Vec<Frame>) -> Vec<(u128, Dir, String)> {
    let mut out = Vec::new();
    // A TCP read may end in the middle of a message, so each direction keeps its own parser.
    let mut midi = [MidiParser::new(), MidiParser::new()];
    let mut text: [Vec<u8>; 2] = [Vec::new(), Vec::new()];
    for f in frames {
        let side = usize::from(f.dir == Dir::Heard);
        match family {
            "ah" | "sq" => {
                if let Some(parser) = midi.get_mut(side) {
                    out.extend(parser.feed(&f.bytes).iter().map(|e| (f.ms, f.dir, midi_line(e))));
                }
            }
            "yamaha" => {
                let Some(buf) = text.get_mut(side) else { continue };
                buf.extend_from_slice(&f.bytes);
                while let Some(end) = buf.iter().position(|b| *b == b'\n') {
                    let line: Vec<u8> = buf.drain(..=end).collect();
                    out.push((f.ms, f.dir, rcp_line(&String::from_utf8_lossy(&line))));
                }
            }
            _ => out.extend(osc::parse(&f.bytes).iter().map(|(address, args)| (f.ms, f.dir, osc_line(address, args)))),
        }
    }
    out
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(" ")
}

fn midi_line(event: &Midi) -> String {
    match event {
        Midi::Note { ch, note, vel } => format!("note ch={ch} n={note} vel={vel}"),
        Midi::Cc { ch, ctl, val } => format!("cc ch={ch} ctl={ctl} val={val}"),
        Midi::Pc { ch, program } => format!("program ch={ch} {program}"),
        Midi::Sysex(frame) => {
            // Header, MIDI channel, command, strip: what follows a name (0x02 the answer, 0x03 the set) is the name.
            let head = SYSEX.len() + 3 + usize::from(frame.first() == Some(&0xF0) && SYSEX.first() != Some(&0xF0));
            let command = frame.iter().skip(SYSEX.len()).nth(1);
            match (command, frame.get(..head)) {
                (Some(0x02 | 0x03), Some(start)) => format!("sysex {} {TEXT}", hex(start)),
                (Some(0x02 | 0x03), None) => format!("sysex {TEXT}"),
                _ => format!("sysex {}", hex(frame)),
            }
        }
    }
}

/// A Yamaha RCP line: quoted strings are names, and so is any word that is not a plain keyword or number.
fn rcp_line(line: &str) -> String {
    let plain = |w: &str| w.chars().all(|c| c.is_ascii_alphanumeric() || "_:/.-".contains(c));
    // With an escaped quote the parts can no longer be told apart, so nothing after the first quote is kept.
    let line = match line.split_once('"') {
        Some((before, _)) if line.contains('\\') => format!("{before}\"\""),
        _ => line.to_owned(),
    };
    line.split('"')
        .enumerate()
        .map(|(i, part)| if i % 2 == 1 { TEXT.to_owned() } else { part.split_whitespace().map(|w| if plain(w) { w } else { TEXT }).collect::<Vec<_>>().join(" ") })
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn osc_line(address: &str, args: &[Arg]) -> String {
    args.iter().fold(address.to_owned(), |mut line, a| {
        match a {
            Arg::Int(i) => {
                let _ = write!(line, " {i}");
            }
            Arg::Float(f) => {
                let _ = write!(line, " {f}");
            }
            Arg::Blob(b) => {
                let _ = write!(line, " <{} bytes>", b.len());
            }
            Arg::Bool(b) => {
                let _ = write!(line, " {b}");
            }
            Arg::Str(_) => {
                let _ = write!(line, " {TEXT}");
            }
        }
        line
    })
}
