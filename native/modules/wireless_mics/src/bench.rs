//! "Test against my gear" for a Shure receiver (#936). The check opens its own connection, so the one Relay is following is
//! not touched. It only reads: Relay sends a receiver nothing that changes it.

use std::time::{Duration, Instant};

use relay_core::bench::{step, trace, Dir, Frame, Outcome, Tap, TEXT};
use relay_core::Net;
use serde_json::{json, Value};

use crate::shure::{parse, Chan, Receiver};

/// How long the receiver has to answer, and then to finish answering.
const ANSWER: Duration = Duration::from_secs(4);
const SETTLE: Duration = Duration::from_millis(1200);
/// The longest the check waits for someone to touch a transmitter.
pub const MAX_WATCH: u64 = 20;
/// The values that are never a name.
const PLAIN_KEYS: [&str; 5] = ["TX_TYPE", "BATT_CHARGE", "BATT_RUN_TIME", "AUDIO_MUTE", "METER_RATE"];

pub struct Options {
    pub capture: bool,
    /// Seconds to wait for a change made on a transmitter; 0: do not wait.
    pub watch: u64,
}

pub struct Target<'a> {
    pub name: &'a str,
    pub host: &'a str,
    pub port: u16,
    pub channels: usize,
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

pub async fn run(target: Target<'_>, net: Net, options: Options) -> Value {
    let receiver = Receiver::new("bench", target.channels);
    let tap = Tap::new();
    if options.capture {
        receiver.record(std::sync::Arc::clone(&tap));
    }
    receiver.start(net, target.host.to_owned(), target.port);
    let steps = check(&receiver, &target, &options).await;
    receiver.close().await;
    let secrets = [target.host, target.name];
    json!({
        "module": "wireless_mics", "relay": env!("CARGO_PKG_VERSION"), "model": "shure",
        "steps": steps, "trace": trace(render(tap.take()), &secrets),
    })
}

fn channels(receiver: &Receiver, count: usize) -> Vec<Chan> {
    (1..=count).filter_map(|n| receiver.chan(n)).collect()
}

/// What a change made on a transmitter would change (not the meters, which move by themselves).
fn marks(receiver: &Receiver, count: usize) -> Vec<(bool, bool, Option<i64>, String, String)> {
    channels(receiver, count).into_iter().map(|c| (c.present, c.muted, c.battery, c.tx, c.name)).collect()
}

async fn check(receiver: &Receiver, target: &Target<'_>, options: &Options) -> Vec<Value> {
    let count = target.channels;
    if !until(ANSWER, || receiver.connected()).await {
        let why = receiver.error();
        let why = if why.is_empty() { "No answer from the receiver.".to_owned() } else { why };
        return vec![step("Connect", Outcome::Fail, relay_core::bench::scrub(&why, &[target.host, target.name]))];
    }
    let mut steps = vec![step("Connect", Outcome::Pass, "Connected on a connection of its own.")];
    until(ANSWER, || channels(receiver, count).iter().any(|c| !c.tx.is_empty() || c.rf_dbm.is_some())).await;
    tokio::time::sleep(SETTLE).await;
    let got = channels(receiver, count);
    let how_many = |f: fn(&Chan) -> bool| got.iter().filter(|c| f(c)).count();
    let on = how_many(|c| c.present);
    let mut types: Vec<&str> = got.iter().map(|c| c.tx.as_str()).filter(|t| !t.is_empty()).collect();
    types.sort_unstable();
    types.dedup();
    steps.push(if on == 0 {
        step("Transmitters", Outcome::Unexpected, "No transmitter answered. Switch one on and test again.")
    } else {
        step("Transmitters", Outcome::Pass, format!("{on} of {count} channels have one: {}.", types.join(", ")))
    });
    for (label, n) in [("Battery", how_many(|c| c.battery.is_some())), ("Meters", how_many(|c| c.rf_dbm.is_some())), ("Channel names", how_many(|c| !c.name.is_empty()))] {
        steps.push(match (n, on) {
            (0, 0) => step(label, Outcome::Skipped, "Nothing to read with no transmitter on."),
            (0, _) => step(label, Outcome::Unexpected, "The receiver reported none."),
            (n, _) => step(label, Outcome::Pass, format!("Read on {n} channels.")),
        });
    }
    steps.push(if options.watch == 0 {
        step("A change made on a transmitter", Outcome::Skipped, "Not waited for.")
    } else {
        let before = marks(receiver, count);
        if until(Duration::from_secs(options.watch.min(MAX_WATCH)), || marks(receiver, count) != before).await {
            step("A change made on a transmitter", Outcome::Pass, "The receiver reported it.")
        } else {
            step("A change made on a transmitter", Outcome::Unexpected, "Nothing was reported. Mute or switch off a transmitter while the check waits.")
        }
    });
    steps
}

/// Each message as a line of text. A value is kept only for the keys known to hold no name.
pub fn render(frames: Vec<Frame>) -> Vec<(u128, Dir, String)> {
    let mut out = Vec::new();
    let mut held: [Vec<u8>; 2] = [Vec::new(), Vec::new()];
    for f in frames {
        let Some(buf) = held.get_mut(usize::from(f.dir == Dir::Heard)) else { continue };
        buf.extend_from_slice(&f.bytes);
        let (messages, rest) = parse(buf);
        *buf = rest;
        out.extend(messages.iter().map(|words| (f.ms, f.dir, line(words))));
    }
    out
}

fn line(words: &[String]) -> String {
    let word = |i: usize| words.get(i).map_or("", String::as_str);
    // "REP 1 CHAN_NAME {x}" is about a channel; "REP DEVICE_ID {x}" is about the receiver.
    let head = if word(1).parse::<u8>().is_ok() { 3 } else { 2 };
    let plain = word(0) == "SAMPLE" || word(0) == "GET" || PLAIN_KEYS.contains(&word(head - 1));
    let shown = match words.get(..head) {
        Some(start) if !plain && words.len() > head => format!("{} {TEXT}", start.join(" ")),
        _ => words.join(" "),
    };
    format!("< {shown} >")
}
