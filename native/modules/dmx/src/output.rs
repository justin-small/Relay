//! What Relay sends while a look is recalled: each of the look's universes, ten times a second, until released. sACN receivers take the higher
//! priority; Art-Net nodes merge Relay with the console as the node is set. One task does all the sending: a change of look is handed to it, so a
//! universe in both looks never goes back to the console in between.

use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use relay_core::net::{Net, UdpOptions};
use tokio::net::UdpSocket; // allow-socket: the type of the sockets Net opens
use tokio::sync::watch;

use crate::packet::{self, Sender, ARTNET_PORT, SACN_PORT, SLOTS};
use crate::settings::{Protocol, Universe};

pub const TRAFFIC: &str = "dmx";
pub const SOURCE_NAME: &str = "Relay";
const PERIOD: Duration = Duration::from_millis(100);
const SEND_FAILED: &str = "Relay could not send the look. Check the network port and the address it is sent to.";
/// How many times an sACN receiver is told a stream has ended.
const ENDINGS: u8 = 3;

/// A recalled look.
pub struct Look {
    /// `house`, `blackout` or a snapshot's id.
    pub what: String,
    pub name: String,
    pub frames: Vec<(Universe, Box<[u8; SLOTS]>)>,
    pub priority: u8,
    pub send_to: String,
}

/// What to send now, and the socket to send it from (`None`: the task opens one, and keeps trying).
#[derive(Clone)]
pub struct Order {
    pub look: Arc<Look>,
    pub socket: Option<Arc<UdpSocket>>,
}

/// A socket to send looks from.
pub fn open(net: &Net) -> Result<Arc<UdpSocket>, String> {
    net.udp(TRAFFIC, &UdpOptions { broadcast: true, ..UdpOptions::default() }).map(Arc::new).map_err(|e| e.message)
}

/// Where one universe's packet goes.
fn target(send_to: &str, (proto, number): Universe) -> Option<SocketAddr> {
    let [hi, lo] = number.to_be_bytes();
    let (port, own) = match proto {
        Protocol::ArtNet => (ARTNET_PORT, Ipv4Addr::BROADCAST),
        Protocol::Sacn => (SACN_PORT, Ipv4Addr::new(239, 255, hi, lo)),
    };
    let address = if send_to.is_empty() { own } else { send_to.parse().ok()? };
    Some(SocketAddr::from((address, port)))
}

/// An sACN universe no longer sent: the look it was in, its place there, and how many end packets are still to go.
type Ending = (Arc<Look>, usize, u8);

/// The sACN universes of `old` that `new` does not send to the same place.
fn dropped<'a>(old: &'a Arc<Look>, new: Option<&'a Look>) -> impl Iterator<Item = Ending> + 'a {
    old.frames.iter().enumerate().filter_map(move |(i, (universe, _))| {
        let kept = new.is_some_and(|n| n.send_to == old.send_to && n.frames.iter().any(|f| f.0 == *universe));
        (universe.0 == Protocol::Sacn && !kept).then(|| (Arc::clone(old), i, ENDINGS))
    })
}

/// Send what `orders` says until it says `None`, then tell sACN receivers the streams have ended. `sent` hears the port Relay sends from, so the
/// monitor can leave Relay's own packets out; `error` hears what went wrong, or `""`.
pub async fn run(net: Net, cid: [u8; 16], mut orders: watch::Receiver<Option<Order>>, sent: impl Fn(u16) + Send, error: impl Fn(&str) + Send) {
    let mut look: Option<Arc<Look>> = None;
    let mut socket: Option<Arc<UdpSocket>> = None;
    let mut ending: Vec<Ending> = Vec::new();
    let mut sequence: u8 = 0;
    let mut tick = tokio::time::interval(PERIOD);
    // Whether there is an order to take up, and whether more can come.
    let (mut fresh, mut listening) = (true, true);
    loop {
        tokio::select! {
            _ = tick.tick() => {}
            changed = orders.changed(), if listening => {
                listening = changed.is_ok();
                fresh = true;
            }
        }
        if std::mem::take(&mut fresh) {
            let order = if listening { orders.borrow_and_update().clone() } else { None };
            let new = order.as_ref().map(|o| Arc::clone(&o.look));
            // A universe the new look sends again is not ended.
            ending.retain(|(old, i, _)| !new.as_ref().is_some_and(|n| n.send_to == old.send_to && old.frames.get(*i).is_some_and(|f| n.frames.iter().any(|x| x.0 == f.0))));
            if let Some(old) = &look {
                ending.extend(dropped(old, new.as_deref()));
            }
            look = new;
            if let Some(s) = order.and_then(|o| o.socket) {
                sent(s.local_addr().map_or(0, |a| a.port()));
                socket = Some(s);
            } else if look.is_some() {
                socket = None;
            }
        }
        if socket.is_none() {
            match open(&net) {
                Ok(s) => {
                    sent(s.local_addr().map_or(0, |a| a.port()));
                    socket = Some(s);
                }
                Err(e) => {
                    error(&e);
                    if look.is_none() {
                        return;
                    }
                    continue;
                }
            }
        }
        let Some(out) = &socket else { continue };
        // Art-Net sequence 0 means "not used", so it is skipped.
        sequence = sequence.wrapping_add(1).max(1);
        let mut failed = false;
        let now = look.iter().flat_map(|l| (0..l.frames.len()).map(move |i| (l, i, false)));
        for (from_look, i, ended) in now.chain(ending.iter().map(|(l, i, _)| (l, *i, true))) {
            let Some((universe, levels)) = from_look.frames.get(i) else { continue };
            let from = Sender { cid: &cid, name: SOURCE_NAME, priority: from_look.priority };
            let data = match universe.0 {
                Protocol::ArtNet => packet::artnet(universe.1, sequence, levels),
                Protocol::Sacn => packet::sacn(&from, universe.1, sequence, levels, ended),
            };
            failed |= match target(&from_look.send_to, *universe) {
                Some(to) => out.send_to(&data, to).await.is_err(),
                None => true,
            };
        }
        error(if failed { SEND_FAILED } else { "" });
        ending.retain_mut(|e| {
            e.2 = e.2.saturating_sub(1);
            e.2 > 0
        });
        if look.is_none() && ending.is_empty() {
            return;
        }
    }
}
