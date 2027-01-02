//! Stand-ins for the gear and services Relay talks to, so it can be run and tried with no hardware. A development tool: an
//! example target is never built into Relay. See docs/mock-server.md.
//!
//!     cargo run -p relay-server --example relay-mock

#![allow(
    dead_code,
    clippy::type_complexity,
    clippy::wildcard_imports,
    reason = "the included test fakes carry helpers only their tests use, and import with `use super::*` as in their tests"
)]

// The same fakes the modules' tests drive, so there is one copy of each protocol.
#[path = "../../../modules/blackmagic/tests/fake/mod.rs"]
mod atem_fake;
#[path = "../../../modules/cameras/tests/fake/mod.rs"]
mod camera_fake;
#[path = "../../../modules/dante/tests/fake/mod.rs"]
mod dante_fake;
#[path = "../../../modules/audio_mixers/tests/common/fakes.rs"]
mod mixer_fake;
#[path = "../../../modules/obs/tests/fake/mod.rs"]
mod obs_fake;
#[path = "../../../modules/propresenter/tests/fake/mod.rs"]
mod propresenter_fake;
#[path = "../../../modules/reaper/tests/fake/mod.rs"]
mod reaper_fake;
#[path = "../../../modules/unifi/tests/fake/mod.rs"]
mod unifi_fake;

mod checkins;
mod church;
mod device;
mod devices;
mod link;
mod others;
mod page;

use std::sync::Arc;

use device::{Device, Ports};

const HELP: &str = "relay-mock: fake gear and services for Relay.
  --base <port>   the first of the ports used (default 47000); the control page is on it; 0 takes any free ports
  --sq            the Allen & Heath desk is an SQ rather than an Avantis (they share a port)
  --no-mixers     leave out the desks, whose ports are the makers' own
  --osm <port>    where Relay listens for Open Sound Meter (default 9999)
  --church        a full made-up Sunday: a whole plan and team, more OBS scenes and a longer song";

struct Options {
    church: bool,
    base: u16,
    sq: bool,
    mixers: bool,
    osm: u16,
}

fn options(args: impl Iterator<Item = String>) -> Result<Options, String> {
    let mut out = Options { church: false, base: 47000, sq: false, mixers: true, osm: 9999 };
    let mut args = args;
    while let Some(arg) = args.next() {
        let mut port = || args.next().and_then(|v| v.parse::<u16>().ok()).filter(|p| *p == 0 || (1024..=65000).contains(p)).ok_or_else(|| format!("{arg} needs a port, 1024 to 65000."));
        match arg.as_str() {
            "--base" => out.base = port()?,
            "--osm" => out.osm = port()?,
            "--church" => out.church = true,
            "--sq" => out.sq = true,
            "--no-mixers" => out.mixers = false,
            _ => return Err(HELP.to_owned()),
        }
    }
    Ok(out)
}

/// Everything, or what could be started and why the rest could not (a port another program holds, most often).
async fn start(o: &Options) -> (Vec<Device>, Vec<String>) {
    let ports = Ports(o.base);
    let (mut all, mut problems) = (Vec::new(), Vec::new());
    let mut add = |name: &str, got: Result<Vec<Device>, String>| match got {
        Ok(devices) => all.extend(devices),
        Err(e) => problems.push(format!("{name} is not running: {e}")),
    };
    add("OBS", devices::obs(ports, o.church).await);
    add("ProPresenter", devices::propresenter(ports, o.church).await);
    add("REAPER", devices::reaper(ports).await);
    add("Blackmagic", devices::blackmagic(ports).await);
    add("UniFi", devices::unifi(ports).await);
    add("Dante", devices::dante(ports).await);
    if o.mixers {
        add("Audio mixers", devices::mixers(o.sq).await);
    }
    add("Lighting", others::lighting(ports).await);
    add("Wireless mics", others::wireless(ports).await);
    add("Tally Arbiter", others::tally(ports).await);
    add("Sound level", others::sound(ports, o.osm).await);
    add("Webhook", others::webhook(ports).await);
    add("UPS", others::ups(ports).await);
    add("SNMP switch", others::snmp_switch(ports).await);
    add("Planning Center", others::planning_center(ports, o.church).await);
    add("YouTube", others::youtube(ports).await);
    add("Cameras", devices::cameras(ports).await);
    (all, problems)
}

#[tokio::main]
async fn main() -> std::process::ExitCode {
    let o = match options(std::env::args().skip(1)) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("{e}");
            return std::process::ExitCode::FAILURE;
        }
    };
    if rustls::crypto::aws_lc_rs::default_provider().install_default().is_err() {
        eprintln!("a crypto provider was already installed");
    }
    let listener = match tokio::net::TcpListener::bind(("127.0.0.1", o.base)).await {
        Ok(l) => l,
        Err(e) => {
            eprintln!("The control page's port {} is not free ({e}). Is relay-mock already running? --base picks other ports.", o.base);
            return std::process::ExitCode::FAILURE;
        }
    };
    let (devices, problems) = start(&o).await;
    for problem in &problems {
        eprintln!("{problem}");
    }
    println!("Fake devices:");
    for d in &devices {
        let setup: Vec<String> = d.setup.iter().map(|(k, v)| format!("{k}: {v}")).collect();
        println!("  {:<22} [{}]  {}", d.name, d.module, setup.join(", "));
    }
    let env: Vec<String> = devices.iter().flat_map(|d| d.env.iter().map(|(k, v)| format!("{k}={v}"))).collect();
    println!("\nFor Planning Center, YouTube and Dante, start a debug build of Relay with:\n  {} cargo run -p relay-server\n", env.join(" "));
    println!("Control page: http://127.0.0.1:{}/", listener.local_addr().map_or(o.base, |a| a.port()));
    match axum::serve(listener, page::router(Arc::new(devices))).await {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            std::process::ExitCode::FAILURE
        }
    }
}
