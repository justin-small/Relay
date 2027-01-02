//! Reading one Avantis input's processing ([`crate::channel`]) on a connection of its own, opened for the reading and closed after it.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::{Duration, Instant};

use serde_json::Value;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadHalf, WriteHalf};

use crate::ah;
use crate::channel::{self, Answers, Ask, Buses, Change, Key};
use crate::drivers::{Driver, PACE, TRAFFIC};
use crate::mirror::{State, Strip};
use crate::models::Model;
use crate::service::Desk;

pub const NOT_THIS_DESK: &str = "Relay can read a channel's processing from an Avantis only.";
pub const TURNED_OFF: &str = "Turn on AH-Net for this desk to see its channels.";
pub const NO_ANSWER: &str = "The desk did not answer over AH-Net.";
pub const BUSY: &str = "The desk is still being read. Try again in a moment.";
pub const NOT_TAKEN: &str = "The desk did not take that.";

/// How long the desk has for one round of answers. A value it leaves out is shown as not known.
const ROUND: Duration = Duration::from_secs(2);
/// Several pages looking at one channel share a reading this fresh.
const FRESH: Duration = Duration::from_millis(900);
/// How long a reader waits for those before it.
const QUEUE: Duration = Duration::from_secs(10);

/// One reading at a time, whoever asks: a desk takes few connections, and other people's apps need them.
#[derive(Default)]
pub struct Readings {
    turn: tokio::sync::Mutex<()>,
    last: Mutex<HashMap<(String, u16), (Instant, Value)>>,
    /// The inputs' meters being followed, by desk. A feed ends with the last panel that follows it.
    meters: Mutex<HashMap<String, Weak<Meters>>>,
}

/// Bus readings are kept beside the channels', numbered from here.
const BUS_KEYS: u16 = 1000;
pub const NO_BUS: &str = "Relay cannot tell which of the desk's mixes that is.";
/// Meters older than this are not shown.
const STALE: Duration = Duration::from_secs(2);

impl Readings {
    fn fresh(&self, key: &(String, u16)) -> Option<Value> {
        let mut last = self.last.lock().unwrap_or_else(PoisonError::into_inner);
        last.retain(|_, (at, _)| at.elapsed() < FRESH);
        last.get(key).map(|(_, v)| v.clone())
    }

    /// Read the desk again next time, whatever was read a moment ago: before a change is compared with it, and after one.
    pub fn forget(&self, desk: &Desk) {
        self.last.lock().unwrap_or_else(PoisonError::into_inner).retain(|(id, _), _| id != desk.id());
    }

    pub async fn read(&self, desk: &Desk, n: u16) -> Result<Value, &'static str> {
        let driver = &desk.driver;
        if desk.mirror.model.id != "avantis" {
            return Err(NOT_THIS_DESK);
        }
        if !driver.cfg.ahnet {
            return Err(TURNED_OFF);
        }
        let key = (desk.id().to_owned(), n);
        let _turn = tokio::time::timeout(QUEUE, self.turn.lock()).await.map_err(|_| BUSY)?;
        if let Some(v) = self.fresh(&key) {
            return Ok(v);
        }
        let buses = buses(desk.mirror.model, &desk.mirror.read());
        let v = read(driver, n, &buses).await.ok_or(NO_ANSWER)?;
        self.last.lock().unwrap_or_else(PoisonError::into_inner).insert(key, (Instant::now(), v.clone()));
        Ok(v)
    }

    /// What every input sends to the mix `to` (`mix3`, `smix1`): `{"in1": {"on", "pre", "db"}, …}`.
    pub async fn read_bus(&self, desk: &Desk, to: &str) -> Result<Value, &'static str> {
        let (driver, model) = (&desk.driver, desk.mirror.model);
        if model.id != "avantis" {
            return Err(NOT_THIS_DESK);
        }
        if !driver.cfg.ahnet {
            return Err(TURNED_OFF);
        }
        let bus = bus_of(model, &desk.mirror.read(), to).ok_or(NO_BUS)?;
        let key = (desk.id().to_owned(), BUS_KEYS + bus);
        let _turn = tokio::time::timeout(QUEUE, self.turn.lock()).await.map_err(|_| BUSY)?;
        if let Some(v) = self.fresh(&key) {
            return Ok(v);
        }
        let inputs = u16::try_from(model.count("in")).unwrap_or(96);
        let v = read_bus(driver, bus, inputs).await.ok_or(NO_ANSWER)?;
        self.last.lock().unwrap_or_else(PoisonError::into_inner).insert(key, (Instant::now(), v.clone()));
        Ok(v)
    }

    /// Set values of input `n` in the desk's mixer, reading each back.
    pub async fn write(&self, desk: &Desk, n: u16, changes: &[Change]) -> Result<(), &'static str> {
        if desk.mirror.model.id != "avantis" {
            return Err(NOT_THIS_DESK);
        }
        if !desk.driver.cfg.ahnet {
            return Err(TURNED_OFF);
        }
        let _turn = tokio::time::timeout(QUEUE, self.turn.lock()).await.map_err(|_| BUSY)?;
        let done = write(&desk.driver, n, changes).await;
        self.forget(desk);
        done
    }

    /// Follow the inputs' meters while the answer is held, on one connection for everyone who does. `None` for a desk Relay cannot read them
    /// from this way.
    pub fn meters(&self, desk: &Arc<Desk>) -> Option<Arc<Meters>> {
        if desk.mirror.model.id != "avantis" || !desk.driver.cfg.ahnet {
            return None;
        }
        let mut all = self.meters.lock().unwrap_or_else(PoisonError::into_inner);
        all.retain(|_, m| m.strong_count() > 0);
        if let Some(m) = all.get(desk.id()).and_then(Weak::upgrade).filter(|m| Arc::ptr_eq(&m.driver, &desk.driver)) {
            return Some(m);
        }
        let heard: Arc<Mutex<Option<(Instant, Levels)>>> = Arc::default();
        let (driver, into) = (Arc::clone(&desk.driver), Arc::clone(&heard));
        let task = tokio::spawn(async move {
            loop {
                let _ = follow_meters(&driver, &into).await;
                tokio::time::sleep(driver.tuning.ahnet_retry).await;
            }
        });
        let m = Arc::new(Meters { heard, driver: Arc::clone(&desk.driver), task });
        all.insert(desk.id().to_owned(), Arc::downgrade(&m));
        Some(m)
    }
}

type Levels = Vec<Option<f64>>;

/// The inputs' meters of one desk, read for as long as somebody holds this.
pub struct Meters {
    heard: Arc<Mutex<Option<(Instant, Levels)>>>,
    driver: Arc<Driver>,
    task: tokio::task::JoinHandle<()>,
}

impl Meters {
    /// Input `n`'s level (from 1), before its fader; `None` when the desk has not said lately.
    pub fn level(&self, n: u32) -> Option<f64> {
        let heard = self.heard.lock().unwrap_or_else(PoisonError::into_inner);
        let (at, levels) = heard.as_ref()?;
        let i = usize::try_from(n).ok()?.checked_sub(1)?;
        levels.get(i).copied().flatten().filter(|_| at.elapsed() < STALE)
    }
}

impl Drop for Meters {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn follow_meters(d: &Driver, into: &Mutex<Option<(Instant, Levels)>>) -> Option<()> {
    let stream = d.net.connect_tcp(TRAFFIC, &d.cfg.host, d.tuning.ahnet_port, d.tuning.connect_timeout).await.ok()?;
    let mut link = Link::open(stream, d.tuning.pace).await?;
    let found = link.gather(channel::meters_look_up()).await?;
    let ask = channel::meters_follow(&found)?;
    link.wr.write_all(&ask.bytes).await.ok()?;
    loop {
        // The desk sends about fifty frames a second: one that has stopped is asked again.
        tokio::time::timeout(ROUND, link.more()).await.ok()??;
        while let Some(f) = channel::next(&mut link.buf) {
            if let Some(levels) = channel::input_levels(&f) {
                *into.lock().unwrap_or_else(PoisonError::into_inner) = Some((Instant::now(), levels));
            }
        }
    }
}

/// Where the desk's mixer keeps the mix `key`, from 0: the order of [`buses`]. `None` when that order is not known.
fn bus_of(model: &Model, state: &State, key: &str) -> Option<u16> {
    let have = |kind: &str| -> Vec<String> {
        (1..=model.count(kind)).map(|n| format!("{kind}{n}")).filter(|k| state.strip(k).is_some_and(|s| s.name.is_some())).collect()
    };
    if !have("sgrp").is_empty() {
        return None;
    }
    let (groups, mixes) = (have("grp").len(), have("mix"));
    let at = match mixes.iter().position(|k| k == key) {
        Some(i) => groups + i,
        None => groups + mixes.len() + 2 * have("smix").iter().position(|k| k == key)?,
    };
    u16::try_from(at).ok()
}

/// The mixer buses the strip `to` (`grp2`, `mix3`, `smix1`) takes: both sides of a stereo mix. `None` when the desk's order is not known.
pub fn buses_of(desk: &Desk, to: &str) -> Option<Vec<u16>> {
    let (model, state) = (desk.mirror.model, desk.mirror.read());
    if to.starts_with("grp") {
        // Groups come first among the buses.
        let named = |kind: &str| -> Vec<String> { (1..=model.count(kind)).map(|i| format!("{kind}{i}")).filter(|k| state.strip(k).is_some_and(|s| s.name.is_some())).collect() };
        if !named("sgrp").is_empty() {
            return None;
        }
        return Some(vec![u16::try_from(named("grp").iter().position(|k| k == to)?).ok()?]);
    }
    let first = bus_of(model, &state, to)?;
    Some(if to.starts_with("smix") { vec![first, first + 1] } else { vec![first] })
}

async fn write(d: &Driver, n: u16, changes: &[Change]) -> Result<(), &'static str> {
    let stream = d.net.connect_tcp(TRAFFIC, &d.cfg.host, d.tuning.ahnet_port, d.tuning.connect_timeout).await.map_err(|_| NO_ANSWER)?;
    let mut link = Link::open(stream, d.tuning.pace).await.ok_or(NO_ANSWER)?;
    let found = link.gather(channel::mixer_look_up()).await.ok_or(NO_ANSWER)?;
    for change in changes {
        let (set, back, wanted) = channel::write(n, *change, &found).ok_or(NOT_TAKEN)?;
        link.wr.write_all(&set).await.map_err(|_| NO_ANSWER)?;
        let key = back.key;
        let got = link.gather(vec![back]).await.ok_or(NO_ANSWER)?;
        if got.get(&key) != Some(&wanted) {
            return Err(NOT_TAKEN);
        }
    }
    Ok(())
}

async fn read_bus(d: &Driver, bus: u16, inputs: u16) -> Option<Value> {
    let stream = d.net.connect_tcp(TRAFFIC, &d.cfg.host, d.tuning.ahnet_port, d.tuning.connect_timeout).await.ok()?;
    let mut link = Link::open(stream, d.tuning.pace).await?;
    let found = link.gather(channel::mixer_look_up()).await?;
    let asks = channel::bus_values(bus, inputs, &found);
    let got = if asks.is_empty() { return None } else { link.gather(asks).await? };
    Some(channel::bus_sends(bus, inputs, &got))
}

fn buses(model: &Model, state: &State) -> Buses {
    let named = |kind: &str| -> Vec<String> {
        (1..=model.count(kind)).filter_map(|n| state.strip(&format!("{kind}{n}"))).filter(|s| !state.absent(model, s)).map(Strip::shown).collect()
    };
    let heard = state.strips.iter().any(|s| s.name.is_some());
    let dcas = named("dca");
    // Where stereo groups come among the buses was never seen, so with any of them, or before the desk said what it has, no bus is named.
    if !heard || !named("sgrp").is_empty() {
        return Buses { dcas, ..Buses::default() };
    }
    let mut names = named("grp");
    let groups = names.len();
    names.extend(named("mix"));
    names.extend(named("smix").iter().flat_map(|s| [format!("{s} L"), format!("{s} R")]));
    let there = |i: &u32| state.strip(&format!("grp{i}")).is_some_and(|s| !state.absent(model, s));
    let grps = (1..=model.count("grp")).filter(there).map(|i| i.to_string()).collect();
    Buses { names, groups, grps, dcas }
}

async fn read(d: &Driver, n: u16, buses: &Buses) -> Option<Value> {
    let stream = d.net.connect_tcp(TRAFFIC, &d.cfg.host, d.tuning.ahnet_port, d.tuning.connect_timeout).await.ok()?;
    let mut link = Link::open(stream, d.tuning.pace).await?;
    let found = link.gather(channel::look_ups(n)).await?;
    let mut got = link.gather(channel::values(n, &found)).await?;
    if let Some(ask) = channel::preamp_look_up(n, &got) {
        let socket = link.gather(vec![ask]).await?;
        if let Some(ask) = channel::preamp_read(&socket) {
            got.extend(link.gather(vec![ask]).await?);
        }
    }
    Some(channel::describe(n, &got, buses))
}

struct Link<S> {
    rd: ReadHalf<S>,
    wr: WriteHalf<S>,
    buf: Vec<u8>,
    pace: Duration,
}

impl<S: AsyncRead + AsyncWrite> Link<S> {
    async fn open(stream: S, pace: Duration) -> Option<Self> {
        let (rd, wr) = tokio::io::split(stream);
        let mut link = Self { rd, wr, buf: Vec::new(), pace };
        link.wr.write_all(&ah::ahnet_hello()).await.ok()?;
        tokio::time::timeout(ROUND, link.greeted()).await.ok()??;
        Some(link)
    }

    /// Read some more; `None` when the desk closed the connection. What is kept stays below the longest frame: whole ones are taken off at once.
    async fn more(&mut self) -> Option<()> {
        let mut chunk = [0u8; 4096];
        let n = self.rd.read(&mut chunk).await.ok().filter(|n| *n > 0)?;
        self.buf.extend_from_slice(chunk.get(..n)?);
        Some(())
    }

    async fn greeted(&mut self) -> Option<()> {
        loop {
            if self.buf.windows(8).any(ah::ahnet_hello_ok) {
                return Some(());
            }
            if self.buf.len() > 4096 {
                return None;
            }
            self.more().await?;
        }
    }

    /// Send the asks and collect their answers until all are in or the round is over; `None` when the desk answered none of them or went away.
    async fn gather(&mut self, asks: Vec<Ask>) -> Option<Answers> {
        let mut open: HashSet<Key> = asks.iter().map(|a| a.key).collect();
        let mut got = Answers::new();
        let end = tokio::time::Instant::now() + ROUND;
        let mut batches = asks.chunks(PACE);
        while !open.is_empty() && tokio::time::Instant::now() < end {
            if let Some(batch) = batches.next() {
                let bytes: Vec<u8> = batch.iter().flat_map(|a| a.bytes.iter().copied()).collect();
                tokio::time::timeout_at(end, self.wr.write_all(&bytes)).await.ok()?.ok()?;
            }
            // Between batches, read for a moment only.
            let until = if batches.len() > 0 { end.min(tokio::time::Instant::now() + self.pace) } else { end };
            while !open.is_empty() {
                match tokio::time::timeout_at(until, self.more()).await {
                    Ok(more) => more?,
                    Err(_) => break,
                }
                while let Some(f) = channel::next(&mut self.buf) {
                    // Meters and followed values keep coming: the first of each is enough.
                    if open.remove(&f.key) {
                        got.insert(f.key, f.payload);
                    }
                }
            }
        }
        (!got.is_empty()).then_some(got)
    }
}
