//! The unrouted network (`Net::unrouted`), which tests and a server without its router use.

use relay_core::net::UdpOptions;
use relay_core::Net;

/// A listener that reopens its port does so before the task holding the old socket has let go of it.
#[tokio::test]
async fn a_reused_udp_port_opens_while_the_old_socket_is_still_open() {
    let net = Net::unrouted();
    let reuse = |port| UdpOptions { port, reuse: true, ..UdpOptions::default() };
    let old = net.udp("test", &reuse(0)).expect("a socket");
    let port = old.local_addr().expect("an address").port();
    assert!(net.udp("test", &reuse(port)).is_ok(), "both ask to reuse the port");
    let alone = net.udp("test", &UdpOptions { port, ..UdpOptions::default() });
    assert!(alone.is_err(), "a socket that does not ask is still refused");
}
