//! What Relay sends while a look is recalled: each of the look's universes, ten times a second, until released. sACN receivers take the higher
//! priority; Art-Net nodes merge Relay with the console as the node is set.

use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use relay_core::net::{Net, UdpOptions};
use tokio::sync::watch;

use crate::packet::{self, Sender, ARTNET_PORT, SACN_PORT, SLOTS};
use crate::settings::{Protocol, Universe};

pub const TRAFFIC: &str = "dmx";
pub const SOURCE_NAME: &str = "Relay";
const PERIOD: Duration = Duration::from_millis(100);
const SEND_FAILED: &str = "Relay could not send the look. Check the network port and the address it is sent to.";

/// A recalled look.
pub struct Look {
    /// `house`, `blackout` or a snapshot's id.
    pub what: String,
    pub name: String,
    pub frames: Vec<(Universe, Box<[u8; SLOTS]>)>,
    pub priority: u8,
    pub send_to: String,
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

/// Send until `stop` says so, then tell sACN receivers the streams have ended. `sent` hears the port Relay sends from, so the monitor can leave
/// Relay's own packets out; `error` hears what went wrong, or `""`.
pub async fn run(net: Net, cid: [u8; 16], look: Arc<Look>, mut stop: watch::Receiver<bool>, sent: impl Fn(u16) + Send, error: impl Fn(&str) + Send) {
    let socket = match net.udp(TRAFFIC, &UdpOptions { broadcast: true, ..UdpOptions::default() }) {
        Ok(s) => s,
        Err(e) => return error(&e.message),
    };
    sent(socket.local_addr().map_or(0, |a| a.port()));
    let from = Sender { cid: &cid, name: SOURCE_NAME, priority: look.priority };
    let mut sequence: u8 = 0;
    let mut tick = tokio::time::interval(PERIOD);
    let mut ending = 0u8;
    loop {
        tokio::select! {
            _ = tick.tick() => {}
            _ = stop.changed(), if ending == 0 => ending = 3,
        }
        // Art-Net sequence 0 means "not used", so it is skipped.
        sequence = sequence.wrapping_add(1).max(1);
        let mut failed = false;
        for (universe, levels) in &look.frames {
            let data = match universe.0 {
                Protocol::ArtNet if ending > 0 => continue,
                Protocol::ArtNet => packet::artnet(universe.1, sequence, levels),
                Protocol::Sacn => packet::sacn(&from, universe.1, sequence, levels, ending > 0),
            };
            failed |= match target(&look.send_to, *universe) {
                Some(to) => socket.send_to(&data, to).await.is_err(),
                None => true,
            };
        }
        error(if failed { SEND_FAILED } else { "" });
        if ending > 0 {
            ending -= 1;
            if ending == 0 {
                return;
            }
        }
    }
}
