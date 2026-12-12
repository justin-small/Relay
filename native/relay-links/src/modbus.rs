//! Modbus TCP and Modbus RTU over a serial `Link` (`app/modbus.py`). The client does the framing and nothing else.
//!
//! Functions: read coils (1), discrete inputs (2), holding registers (3), input registers (4), write one coil (5), one
//! register (6), several coils (15) and several registers (16). Addresses are the protocol's, from 0.

use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};

use crate::{int_of, text_of, Error};
use crate::serial::Link;

pub const READ_COILS: u8 = 1;
pub const READ_DISCRETE: u8 = 2;
pub const READ_HOLDING: u8 = 3;
pub const READ_INPUT: u8 = 4;
pub const WRITE_COIL: u8 = 5;
pub const WRITE_REGISTER: u8 = 6;
pub const WRITE_COILS: u8 = 15;
pub const WRITE_REGISTERS: u8 = 16;
/// A read of coils or discrete inputs.
pub const MAX_BITS: usize = 2000;
/// A read of registers.
pub const MAX_REGISTERS: usize = 125;
pub const MAX_WRITE_BITS: usize = 1968;
pub const MAX_WRITE_REGISTERS: usize = 123;
/// Quiet time before a request on a serial line (RTU wants 3.5 characters).
const GAP: Duration = Duration::from_millis(5);

fn exception(code: u8) -> &'static str {
    match code {
        1 => "The device does not support that function.",
        2 => "The device does not have that address.",
        3 => "The device refused that value.",
        4 => "The device failed while doing it.",
        5 => "The device accepted the request and is still working on it.",
        6 => "The device is busy.",
        8 => "The device had a memory error.",
        10 => "The gateway has no path to the device.",
        11 => "The device behind the gateway did not answer.",
        _ => "The device refused the request.",
    }
}

/// A request that failed. `code` is the device's exception code, if it sent one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    pub message: String,
    pub code: Option<u8>,
}

fn fail(message: &str) -> Failure {
    Failure { message: message.to_owned(), code: None }
}

/// The Modbus RTU CRC of `data` (appended low byte first).
pub fn crc16(data: &[u8]) -> u16 {
    let mut crc: u16 = 0xFFFF;
    for byte in data {
        crc ^= u16::from(*byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 { (crc >> 1) ^ 0xA001 } else { crc >> 1 };
        }
    }
    crc
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Framing {
    Tcp,
    Rtu,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub framing: Framing,
    pub unit: u8,
    pub timeout: f64,
    pub retries: u8,
}

impl Settings {
    /// Modbus settings from what an operator typed (`clean_modbus`).
    pub fn clean(raw: &Value) -> Result<Self, Error> {
        let framing = match text_of(raw.get("framing")).to_lowercase().as_str() {
            "" | "tcp" => Framing::Tcp,
            "rtu" => Framing::Rtu,
            _ => return Err(Error::new("Modbus framing is tcp or rtu.")),
        };
        let numbers = || Error::new("Unit, timeout and retries must be numbers.");
        let int = |key: &str, d: i64| raw.get(key).map_or(Some(d), int_of).ok_or_else(numbers);
        let (unit, retries) = (int("unit", 1)?, int("retries", 1)?);
        let timeout = match raw.get("timeout") {
            None => 1.0,
            Some(Value::String(s)) => s.trim().parse().map_err(|_| numbers())?,
            Some(v) => v.as_f64().ok_or_else(numbers)?,
        };
        let unit = u8::try_from(unit).map_err(|_| Error::new("The unit id is from 0 to 255."))?;
        if !(0.05..=30.0).contains(&timeout) {
            return Err(Error::new("The timeout is from 0.05 to 30 seconds."));
        }
        if !(0..=5).contains(&retries) {
            return Err(Error::new("Retries are from 0 to 5."));
        }
        Ok(Self { framing, unit, timeout, retries: retries as u8 })
    }

    pub fn to_json(&self) -> Value {
        let framing = if self.framing == Framing::Tcp { "tcp" } else { "rtu" };
        json!({"framing": framing, "unit": self.unit, "timeout": self.timeout, "retries": self.retries})
    }
}

/// The frame that carries `pdu` to `unit`. `tid` is only used by Modbus TCP.
pub fn frame(framing: Framing, tid: u16, unit: u8, pdu: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(pdu.len() + 7);
    match framing {
        Framing::Tcp => {
            out.extend(tid.to_be_bytes());
            out.extend([0, 0]);
            out.extend((pdu.len() as u16 + 1).to_be_bytes());
            out.push(unit);
            out.extend(pdu);
        }
        Framing::Rtu => {
            out.push(unit);
            out.extend(pdu);
            let crc = crc16(&out);
            out.extend(crc.to_le_bytes());
        }
    }
    out
}

/// A Modbus TCP header: (transaction id, bytes of PDU that follow, unit).
pub fn tcp_header(head: [u8; 7]) -> Result<(u16, usize, u8), Failure> {
    let word = |i: usize| u16::from_be_bytes([head[i], head[i + 1]]);
    let length = word(4) as usize;
    if word(2) != 0 || !(2..=254).contains(&length) {
        return Err(fail("The device sent something that is not Modbus."));
    }
    Ok((word(0), length - 1, head[6]))
}

/// What a reply PDU says about the request that was sent: the reply, or why it is not an answer.
pub fn answer(reply: Vec<u8>, asked: u8) -> Result<Vec<u8>, Failure> {
    let Some(&function) = reply.first() else { return Err(fail("The reply was empty.")) };
    if function & 0x80 != 0 {
        let code = reply.get(1).copied().unwrap_or(0);
        return Err(Failure { message: exception(code).to_owned(), code: Some(code) });
    }
    if function != asked {
        return Err(fail("The device answered a different question."));
    }
    Ok(reply)
}

const WRONG_SIZE: &str = "The reply was the wrong size.";

/// The bits of a read-coils or read-inputs reply to a request for `count`.
pub fn bits_of(reply: &[u8], count: usize) -> Result<Vec<bool>, Failure> {
    let ok = reply.len() >= 2 && usize::from(reply[1]) == reply.len() - 2 && usize::from(reply[1]) >= count.div_ceil(8);
    if !ok {
        return Err(fail(WRONG_SIZE));
    }
    Ok((0..count).map(|i| reply[2 + i / 8] >> (i % 8) & 1 == 1).collect())
}

/// The registers of a reply to a request for `count`.
pub fn words_of(reply: &[u8], count: usize) -> Result<Vec<u16>, Failure> {
    if reply.len() != 2 + count * 2 || usize::from(reply[1]) != count * 2 {
        return Err(fail(WRONG_SIZE));
    }
    Ok(reply[2..].as_chunks::<2>().0.iter().map(|w| u16::from_be_bytes(*w)).collect())
}

fn pack_bits(bits: &[bool]) -> Vec<u8> {
    let mut out = vec![0u8; bits.len().div_ceil(8)];
    for (i, _) in bits.iter().enumerate().filter(|(_, b)| **b) {
        out[i / 8] |= 1 << (i % 8);
    }
    out
}

fn span(address: u16, count: usize, most: usize) -> Result<(), Failure> {
    if usize::from(address) + count.max(1) - 1 > 0xFFFF {
        return Err(fail("That runs past the last Modbus address."));
    }
    if !(1..=most).contains(&count) {
        return Err(fail(&format!("Ask for 1 to {most} at a time.")));
    }
    Ok(())
}

fn request(function: u8, a: u16, b: u16) -> Vec<u8> {
    let mut pdu = vec![function];
    pdu.extend(a.to_be_bytes());
    pdu.extend(b.to_be_bytes());
    pdu
}

/// Answers to earlier requests skipped while waiting for one.
const MAX_STALE: usize = 64;
const SILENT: &str = "The device did not answer in time.";

/// Modbus over one Link. A request that times out or comes back damaged is sent again `retries` times.
pub struct Client {
    link: Arc<Link>,
    settings: Settings,
    tid: AtomicU16,
}

impl Client {
    pub fn new(link: Arc<Link>, settings: Settings) -> Self {
        Self { link, settings, tid: AtomicU16::new(0) }
    }

    pub fn link(&self) -> &Arc<Link> {
        &self.link
    }

    fn limit(&self) -> Duration {
        Duration::from_secs_f64(self.settings.timeout)
    }

    async fn exactly(&self, n: usize) -> Result<Vec<u8>, Failure> {
        self.link.read_exactly(n, self.limit()).await.map_err(|e| fail(&e.0))
    }

    /// One deadline for the whole answer: late replies to other requests must not put it off.
    async fn read_tcp(&self, tid: u16, unit: u8) -> Result<Vec<u8>, Failure> {
        tokio::time::timeout(self.limit(), self.read_tcp_frames(tid, unit)).await.map_err(|_| fail(SILENT))?
    }

    async fn read_tcp_frames(&self, tid: u16, unit: u8) -> Result<Vec<u8>, Failure> {
        for _ in 0..=MAX_STALE {
            let head: [u8; 7] = self.exactly(7).await?.try_into().map_err(|_| fail(WRONG_SIZE))?;
            let (got, length, from) = match tcp_header(head) {
                Ok(h) => h,
                Err(e) => {
                    self.link.clear();
                    return Err(e);
                }
            };
            let pdu = self.exactly(length).await?;
            if got != tid {
                continue; // an answer to an earlier request that was given up on
            }
            if from != unit {
                return Err(fail("A different device answered."));
            }
            return Ok(pdu);
        }
        Err(fail(SILENT))
    }

    async fn read_rtu(&self, unit: u8) -> Result<Vec<u8>, Failure> {
        let mut got = self.exactly(2).await?;
        let function = got[1];
        if function & 0x80 != 0 {
            got.extend(self.exactly(3).await?);
        } else if (READ_COILS..=READ_INPUT).contains(&function) {
            let count = self.exactly(1).await?;
            let n = usize::from(count[0]);
            got.extend(count);
            got.extend(self.exactly(n + 2).await?);
        } else {
            got.extend(self.exactly(6).await?);
        }
        let body = got.len() - 2;
        if crc16(&got[..body]) != u16::from_le_bytes([got[body], got[body + 1]]) {
            self.link.clear();
            return Err(fail("The reply was damaged on the way."));
        }
        if got[0] != unit {
            return Err(fail("A different device answered."));
        }
        Ok(got[1..body].to_vec())
    }

    async fn once(&self, unit: u8, pdu: &[u8]) -> Result<Vec<u8>, Failure> {
        let _line = self.link.exchange().await;
        self.link.clear();
        if self.settings.framing == Framing::Rtu {
            tokio::time::sleep(GAP).await; // allow-sleep: RTU's quiet time between frames
        }
        let tid = self.tid.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
        self.link.send(&frame(self.settings.framing, tid, unit, pdu)).await.map_err(|e| fail(&e.0))?;
        let reply = match self.settings.framing {
            Framing::Tcp => self.read_tcp(tid, unit).await?,
            Framing::Rtu => self.read_rtu(unit).await?,
        };
        answer(reply, pdu[0])
    }

    async fn call(&self, pdu: Vec<u8>, unit: Option<u8>) -> Result<Vec<u8>, Failure> {
        let unit = unit.unwrap_or(self.settings.unit);
        let mut last = fail("The request failed.");
        for _ in 0..=self.settings.retries {
            match self.once(unit, &pdu).await {
                Ok(reply) => return Ok(reply),
                // The device said no; asking again will not change its mind.
                Err(e) if e.code.is_some() => return Err(e),
                Err(e) => {
                    // Nothing to retry until the link is back.
                    let gone = e.message == "Not connected." || e.message == "The connection was lost.";
                    last = e;
                    if gone {
                        break;
                    }
                }
            }
        }
        Err(last)
    }

    async fn read_bits(&self, function: u8, address: u16, count: usize, unit: Option<u8>) -> Result<Vec<bool>, Failure> {
        span(address, count, MAX_BITS)?;
        bits_of(&self.call(request(function, address, count as u16), unit).await?, count)
    }

    async fn read_words(&self, function: u8, address: u16, count: usize, unit: Option<u8>) -> Result<Vec<u16>, Failure> {
        span(address, count, MAX_REGISTERS)?;
        words_of(&self.call(request(function, address, count as u16), unit).await?, count)
    }

    pub async fn read_coils(&self, address: u16, count: usize, unit: Option<u8>) -> Result<Vec<bool>, Failure> {
        self.read_bits(READ_COILS, address, count, unit).await
    }

    pub async fn read_discrete_inputs(&self, address: u16, count: usize, unit: Option<u8>) -> Result<Vec<bool>, Failure> {
        self.read_bits(READ_DISCRETE, address, count, unit).await
    }

    pub async fn read_holding_registers(&self, address: u16, count: usize, unit: Option<u8>) -> Result<Vec<u16>, Failure> {
        self.read_words(READ_HOLDING, address, count, unit).await
    }

    pub async fn read_input_registers(&self, address: u16, count: usize, unit: Option<u8>) -> Result<Vec<u16>, Failure> {
        self.read_words(READ_INPUT, address, count, unit).await
    }

    fn echoed(reply: &[u8], first: u16, second: Option<u16>) -> Result<(), Failure> {
        let word = |i: usize| u16::from_be_bytes([reply[i], reply[i + 1]]);
        if reply.len() != 5 || word(1) != first || second.is_some_and(|s| word(3) != s) {
            return Err(fail(WRONG_SIZE));
        }
        Ok(())
    }

    pub async fn write_coil(&self, address: u16, on: bool, unit: Option<u8>) -> Result<(), Failure> {
        let reply = self.call(request(WRITE_COIL, address, if on { 0xFF00 } else { 0 }), unit).await?;
        Self::echoed(&reply, address, None)
    }

    pub async fn write_register(&self, address: u16, value: u16, unit: Option<u8>) -> Result<(), Failure> {
        let reply = self.call(request(WRITE_REGISTER, address, value), unit).await?;
        Self::echoed(&reply, address, None)
    }

    pub async fn write_coils(&self, address: u16, values: &[bool], unit: Option<u8>) -> Result<(), Failure> {
        span(address, values.len(), MAX_WRITE_BITS)?;
        let data = pack_bits(values);
        let mut pdu = request(WRITE_COILS, address, values.len() as u16);
        pdu.push(data.len() as u8);
        pdu.extend(data);
        Self::echoed(&self.call(pdu, unit).await?, address, Some(values.len() as u16))
    }

    pub async fn write_registers(&self, address: u16, values: &[u16], unit: Option<u8>) -> Result<(), Failure> {
        span(address, values.len(), MAX_WRITE_REGISTERS)?;
        let mut pdu = request(WRITE_REGISTERS, address, values.len() as u16);
        pdu.push((values.len() * 2) as u8);
        for v in values {
            pdu.extend(v.to_be_bytes());
        }
        Self::echoed(&self.call(pdu, unit).await?, address, Some(values.len() as u16))
    }
}
