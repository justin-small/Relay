//! The rtpMIDI session, as the side that invites: invite the control port and then the data port, keep the clocks synchronised,
//! and invite again whenever the other machine goes away.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use relay_core::net::{resolve_v4, UdpOptions};
use relay_core::Host;
use tokio::sync::mpsc;

use crate::wire::{self, Session};
use crate::KEY;

const LABEL: &str = "Relay";

/// How the session waits; tests shorten these.
#[derive(Clone, Copy, Debug)]
pub struct Timing {
    /// Between invitations, and for each answer.
    pub invite: Duration,
    /// Between clock syncs.
    pub sync: Duration,
    /// With no clock answer for this long, the peer is gone.
    pub lost: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self { invite: Duration::from_secs(2), sync: Duration::from_secs(10), lost: Duration::from_secs(35) }
    }
}

/// What the admin page is told of the link.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Link {
    #[default]
    Waiting,
    Up,
    Refused,
    Unreachable,
}

pub type Status = Arc<Mutex<Link>>;

fn set(status: &Status, link: Link) {
    *status.lock().unwrap_or_else(PoisonError::into_inner) = link;
}

/// 100 µs ticks, the session's clock.
fn now() -> u64 {
    u64::try_from(SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_micros() / 100)).unwrap_or(0)
}

#[allow(clippy::cast_possible_truncation, reason = "session ids and RTP times are the low 32 bits")]
fn low(n: u64) -> u32 {
    n as u32
}

/// Run until the sender of `send` is dropped. Each item of `send` is one key's MIDI messages; those that arrive while the link
/// is down are dropped, so a stale key is never sent late.
pub async fn run(host: Host, peer: String, port: u16, timing: Timing, status: Status, mut send: mpsc::Receiver<Vec<Vec<u8>>>) {
    loop {
        set(&status, Link::Waiting);
        match session(&host, &peer, port, timing, &status, &mut send).await {
            Ok(()) => return,
            Err(link) => set(&status, link),
        }
        let wait = tokio::time::sleep(timing.invite);
        tokio::pin!(wait);
        loop {
            tokio::select! {
                () = &mut wait => break,
                m = send.recv() => if m.is_none() { return },
            }
        }
    }
}

/// One session, from invitation to loss. `Ok` when the module is stopping.
async fn session(host: &Host, peer: &str, port: u16, timing: Timing, status: &Status, send: &mut mpsc::Receiver<Vec<Vec<u8>>>) -> Result<(), Link> {
    let data_port = port.checked_add(1).ok_or(Link::Unreachable)?;
    let control_to = resolve_v4(peer, port).await.map_err(|_| Link::Unreachable)?;
    let data_to = std::net::SocketAddr::new(control_to.ip(), data_port);
    let open = || host.net().udp(KEY, &UdpOptions::default()).map_err(|_| Link::Unreachable);
    let (control, data) = (open()?, open()?);
    let (token, ssrc) = (low(now()), low(now().rotate_left(17)) ^ std::process::id());
    let mut buf = [0u8; 512];
    for (socket, to) in [(&control, control_to), (&data, data_to)] {
        socket.send_to(&wire::invite(*b"IN", token, ssrc, LABEL), to).await.map_err(|_| Link::Unreachable)?;
        let answer = tokio::time::timeout(timing.invite, async {
            loop {
                let (n, from) = socket.recv_from(&mut buf).await.map_err(|_| Link::Unreachable)?;
                match (from.ip() == to.ip()).then(|| wire::session(buf.get(..n).unwrap_or_default())).flatten() {
                    Some(Session::Accepted { token: t }) if t == token => return Ok(()),
                    Some(Session::Refused { token: t }) if t == token => return Err(Link::Refused),
                    _ => {}
                }
            }
        });
        answer.await.map_err(|_| Link::Waiting)??;
    }
    set(status, Link::Up);
    let mut heard = Instant::now();
    let mut seq: u16 = 0;
    let mut sync = tokio::time::interval(timing.sync);
    let mut other = [0u8; 512];
    loop {
        let (on_data, n, from) = tokio::select! {
            _ = sync.tick() => {
                if heard.elapsed() > timing.lost {
                    return Err(Link::Waiting);
                }
                data.send_to(&wire::clock(ssrc, 0, [now(), 0, 0]), data_to).await.map_err(|_| Link::Unreachable)?;
                continue;
            }
            messages = send.recv() => {
                let Some(messages) = messages else {
                    let bye = wire::invite(*b"BY", token, ssrc, LABEL);
                    if control.send_to(&bye, control_to).await.is_err() {
                        tracing::debug!("the rtpMIDI goodbye was not sent");
                    }
                    return Ok(());
                };
                seq = seq.wrapping_add(1);
                data.send_to(&wire::rtp(seq, low(now()), ssrc, &messages), data_to).await.map_err(|_| Link::Unreachable)?;
                continue;
            }
            got = control.recv_from(&mut buf) => match got { Ok((n, from)) => (false, n, from), Err(_) => continue },
            got = data.recv_from(&mut other) => match got { Ok((n, from)) => (true, n, from), Err(_) => continue },
        };
        if from.ip() != control_to.ip() {
            continue;
        }
        let packet = if on_data { other.get(..n) } else { buf.get(..n) };
        match wire::session(packet.unwrap_or_default()) {
            Some(Session::Bye) => return Err(Link::Waiting),
            Some(Session::Clock { count: 0, times }) => {
                heard = Instant::now();
                data.send_to(&wire::clock(ssrc, 1, [times[0], now(), 0]), data_to).await.map_err(|_| Link::Unreachable)?;
            }
            Some(Session::Clock { count: 1, times }) => {
                heard = Instant::now();
                data.send_to(&wire::clock(ssrc, 2, [times[0], times[1], now()]), data_to).await.map_err(|_| Link::Unreachable)?;
            }
            Some(Session::Clock { .. }) => heard = Instant::now(),
            _ => {}
        }
    }
}
