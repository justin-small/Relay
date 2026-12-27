//! Reading one Avantis input's processing ([`crate::channel`]) on a connection of its own, opened for the reading and closed after it.

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde_json::Value;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadHalf, WriteHalf};

use crate::ah;
use crate::channel::{self, Answers, Ask, Buses, Key};
use crate::drivers::{Driver, PACE, TRAFFIC};
use crate::mirror::{State, Strip};
use crate::models::Model;
use crate::service::Desk;

pub const NOT_THIS_DESK: &str = "Relay can read a channel's processing from an Avantis only.";
pub const TURNED_OFF: &str = "Turn on AH-Net for this desk to see its channels.";
pub const NO_ANSWER: &str = "The desk did not answer over AH-Net.";
pub const BUSY: &str = "The desk is still being read. Try again in a moment.";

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
}

impl Readings {
    fn fresh(&self, key: &(String, u16)) -> Option<Value> {
        let mut last = self.last.lock().unwrap_or_else(PoisonError::into_inner);
        last.retain(|_, (at, _)| at.elapsed() < FRESH);
        last.get(key).map(|(_, v)| v.clone())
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
    Buses { names, groups, dcas }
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
