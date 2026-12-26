//! The stream the operator expects to go live, checked against YouTube and, when one is paired with it, an encoder (#1224).
//!
//! The live status says whether anything on the channel is live; this says whether the chosen stream is, so a left-over broadcast cannot stand in for
//! today's. It only reads: it starts, stops and changes nothing, on YouTube or in the encoder. What it cannot tell, or heard too long ago, is
//! "not verified", never a guess, and a stream that YouTube calls live is not proof that anyone can see it.
//!
//! Quota: a stream in the list of active broadcasts, which the live status reads anyway, costs nothing more. One that is not in it is asked for by its ID
//! (1 unit): once when it is chosen or leaves the list, on Check now, and around its start time at most every `LOOK_EVERY_S`.

use relay_core::caps::{EncoderFeed, EncoderSeen, ENCODERS};
use relay_core::Host;
use serde_json::{json, Value};

use crate::account::Fail;
use crate::service::{broadcasts_of, has_any, reasons, watch, Broadcast, Service, DAILY, RATE};
use crate::settings::clean_expected;

/// The shortest time between two looks Relay takes by itself.
pub const LOOK_EVERY_S: f64 = 300.0;
/// It looks from this long before the stream's start time ...
pub const BEFORE_S: f64 = 3600.0;
/// ... until this long after it: 4 hours, so 49 units at most for one stream.
pub const AFTER_S: f64 = 3.0 * 3600.0;
/// An answer from YouTube older than this is no longer taken for what is true now.
pub const STALE_S: f64 = 900.0;
/// The same for the event an encoder says it is set to.
pub const HEARD_S: u64 = 120;
/// The most encoders shown.
const MAX_ENCODERS: usize = 32;

/// What the operator chose, as saved.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Choice {
    pub id: String,
    pub title: String,
    /// Its scheduled start (epoch seconds); 0: it has none.
    pub start: f64,
    /// The paired encoder's id, or `""`.
    pub encoder: String,
}

impl Choice {
    pub fn from(settings: &Value) -> Self {
        let c = clean_expected(&settings["expected"]);
        let s = |k: &str| c[k].as_str().unwrap_or("").to_owned();
        Self { id: s("id"), title: s("title"), start: c["start"].as_f64().unwrap_or(0.0), encoder: s("encoder") }
    }
}

/// What YouTube last said about the chosen stream.
#[derive(Clone, Debug, PartialEq)]
struct Sample {
    state: String,
    title: String,
    /// YouTube knows a stream with this ID on the channel.
    found: bool,
    at: f64,
    /// It came from the list of active broadcasts.
    listed: bool,
}

/// The chosen stream and when to ask about it.
#[derive(Debug, Default)]
pub struct Watch {
    id: String,
    sample: Option<Sample>,
    looked_at: f64,
    /// Look at the next check, whatever the time: it was just chosen, or it just left the list.
    prompt: bool,
}

impl Watch {
    pub fn follow(&mut self, id: &str) {
        if self.id != id {
            *self = Self { id: id.to_owned(), prompt: true, ..Self::default() };
        }
    }

    /// The list of active broadcasts was read.
    pub fn listed(&mut self, active: &[Broadcast], at: f64) {
        if let Some(b) = active.iter().find(|b| b.id == self.id) {
            self.sample = Some(Sample { state: b.state.clone(), title: b.title.clone(), found: true, at, listed: true });
            self.prompt = false;
        } else if self.sample.as_ref().is_some_and(|s| s.listed) {
            // It ended, or went back: what the list said no longer holds.
            self.sample = None;
            self.prompt = true;
        }
    }

    /// Whether to ask for it by its ID now. `asked`: somebody pressed Check now.
    pub fn due(&self, start: f64, at: f64, asked: bool) -> bool {
        if self.id.is_empty() || self.sample.as_ref().is_some_and(|s| s.listed) {
            return false;
        }
        if asked || self.prompt {
            return true;
        }
        let ended = self.sample.as_ref().is_some_and(|s| is_over(&s.state));
        !ended && start > 0.0 && (start - BEFORE_S..=start + AFTER_S).contains(&at) && at - self.looked_at >= LOOK_EVERY_S
    }

    pub fn looking(&mut self, at: f64) {
        self.looked_at = at;
        self.prompt = false;
    }

    /// YouTube answered for `id`; `None`: it has no such stream.
    pub fn answer(&mut self, id: &str, b: Option<&Broadcast>, at: f64) {
        if self.id == id {
            self.sample = Some(Sample { state: b.map_or_default(|b| b.state.clone()), title: b.map_or_default(|b| b.title.clone()), found: b.is_some(), at, listed: false });
        }
    }
}

fn is_over(state: &str) -> bool {
    matches!(state, "complete" | "revoked")
}

/// The encoders a caller may see, and the ids of those they may not.
#[derive(Default)]
pub struct Encoders {
    pub shown: Vec<EncoderSeen>,
    pub hidden: Vec<String>,
}

impl Encoders {
    pub async fn for_caller(host: &Host, parts: &axum::http::request::Parts) -> Self {
        let feeds = host.using_all::<EncoderFeed>(ENCODERS);
        let mut out = Self::default();
        if feeds.is_empty() {
            return out;
        }
        let caller = host.caller(parts).await;
        for (_, feed) in feeds {
            let seen = (feed.now)().into_iter().take(MAX_ENCODERS);
            if caller.as_ref().is_some_and(|c| c.can(feed.permission)) {
                out.shown.extend(seen);
            } else {
                out.hidden.extend(seen.map(|e| e.id));
            }
        }
        out
    }
}

impl Service {
    pub fn choice(&self) -> Choice {
        Choice::from(&self.settings())
    }

    /// After the list of active broadcasts was read: note the chosen stream in it, or ask for it when that is due.
    pub(crate) async fn check_expected(&self, active: &[Broadcast], at: f64, asked: bool) {
        let choice = self.choice();
        let due = {
            let mut w = self.expect();
            w.follow(&choice.id);
            w.listed(active, at);
            w.due(choice.start, at, asked)
        };
        if due {
            self.look_up(&choice.id, at).await;
        }
    }

    /// Ask YouTube about the stream that was just chosen, without waiting for the next check.
    pub async fn look_up_choice(&self) {
        let (choice, at) = (self.choice(), crate::now());
        self.expect().follow(&choice.id);
        if !choice.id.is_empty() && self.account.connected() && self.waiting(at).is_none() {
            self.look_up(&choice.id, at).await;
        }
    }

    /// One `liveBroadcasts.list` by ID (1 unit). Without an answer the last one stays, and grows old.
    async fn look_up(&self, id: &str, at: f64) {
        self.expect().looking(at);
        let url = format!("{}/liveBroadcasts?part=id,snippet,status&id={id}", self.api);
        let got = async {
            let token = self.account.token().await?;
            self.account.call(&url, None, &token).await
        }
        .await;
        match got {
            Ok((200, d)) => {
                let found = broadcasts_of(&d);
                self.expect().answer(id, found.iter().find(|b| b.id == id), at);
            }
            Ok((status, d)) => {
                let why = reasons(&d);
                if status == 401 || has_any(&why, &DAILY) || has_any(&why, &RATE) {
                    self.refused(status, &d, at);
                } else {
                    tracing::warn!("youtube: the chosen stream was not looked up: HTTP {status} {:?}", why.iter().take(3).collect::<Vec<_>>());
                }
            }
            Err(Fail::NeedsSignIn(_) | Fail::Problem(_)) => tracing::warn!("youtube: the chosen stream was not looked up: no answer"),
        }
    }

    /// The check as the page shows it. `Null` when no stream is chosen.
    pub fn expected(&self, at: f64, encoders: &Encoders) -> Value {
        let choice = self.choice();
        if choice.id.is_empty() {
            return Value::Null;
        }
        let sample = {
            let w = self.expect();
            w.sample.clone().filter(|_| w.id == choice.id)
        };
        let fresh = self.account.connected() && sample.as_ref().is_some_and(|s| at - s.at <= STALE_S);
        let (verdict, words) = self.platform(sample.as_ref(), fresh, at);
        // Another stream that is live is named, so nobody takes it for this one.
        let others: Vec<Value> = if self.stale(at) {
            Vec::new()
        } else {
            self.broadcasts().iter().filter(|b| b.live && b.id != choice.id).map(|b| json!({"title": b.title, "watch": watch(&b.id)})).collect()
        };
        let title = sample.as_ref().map(|s| s.title.clone()).filter(|t| !t.is_empty()).unwrap_or_else(|| choice.title.clone());
        json!({"id": choice.id, "title": title, "start": if choice.start > 0.0 { json!(choice.start) } else { Value::Null }, "watch": watch(&choice.id),
               "state": sample.as_ref().map_or("", |s| s.state.as_str()), "checked_at": sample.as_ref().map(|s| s.at),
               "verdict": verdict, "words": words, "others": others, "encoder": encoder(&choice, fresh, encoders)})
    }

    fn platform(&self, sample: Option<&Sample>, fresh: bool, at: f64) -> (&'static str, String) {
        if !self.account.connected() {
            return ("unverified", "Not verified: YouTube is not connected.".to_owned());
        }
        let Some(s) = sample.filter(|_| fresh) else {
            let first = if sample.is_some() { "Not verified: YouTube's last answer is over 15 minutes old." } else { "Not verified: YouTube has not answered about this stream yet." };
            return ("unverified", self.waiting(at).map_or_else(|| first.to_owned(), |why| format!("{first} {why}")));
        };
        let (verdict, words) = if !s.found {
            ("missing", "YouTube has no stream with this ID on the connected channel. Choose the stream again.")
        } else if s.state == "live" {
            ("live", "YouTube says this stream is live.")
        } else if is_over(&s.state) {
            ("ended", "YouTube says this stream has ended.")
        } else if matches!(s.state.as_str(), "testing" | "testStarting") {
            ("waiting", "YouTube says this stream is being tested. It is not live.")
        } else if s.state == "liveStarting" {
            ("waiting", "YouTube says this stream is starting. It is not live yet.")
        } else {
            ("waiting", "YouTube says this stream has not started.")
        };
        (verdict, words.to_owned())
    }
}

/// The paired encoder: whether it sends, and separately whether it is set to the chosen stream. `Null` when none is paired.
fn encoder(choice: &Choice, fresh: bool, encoders: &Encoders) -> Value {
    if choice.encoder.is_empty() {
        return Value::Null;
    }
    let unknown = |words: &str| json!({"name": "", "sending": null, "event": "unverified", "words": words});
    if encoders.hidden.contains(&choice.encoder) {
        return unknown("Not shown: your account may not see this encoder.");
    }
    let Some(e) = encoders.shown.iter().find(|e| e.id == choice.encoder) else {
        return unknown("Not verified: the paired encoder is gone, or its module is off.");
    };
    let (event, words) = if e.sending.is_none() {
        ("unverified", "Not verified: Relay is not connected to the encoder.")
    } else if e.heard.is_none_or(|h| h.as_secs() > HEARD_S) {
        ("unverified", "Not verified: the encoder has not said lately which stream it is set to.")
    } else if e.event.is_empty() {
        ("unverified", "Not verified: the encoder does not say which stream it is set to. It may hold only a stream key.")
    } else if !fresh {
        ("unverified", "Not verified: there is no recent answer from YouTube to compare with.")
    } else if e.event == choice.id {
        ("same", "The encoder is set to this stream.")
    } else {
        ("different", "The encoder is set to a different stream.")
    };
    json!({"name": e.name, "sending": e.sending, "event": event, "words": words})
}
