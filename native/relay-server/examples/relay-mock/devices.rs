//! The fakes the modules' own tests use, put on fixed ports with what the control page can show and change.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use serde_json::{json, Value};

use crate::church;
use crate::device::{toggle, Action, Device, Ports};
use crate::link::Link;
use crate::{atem_fake as bm, camera_fake as camera, dante_fake as dante,mixer_fake as mixers, obs_fake as obs, propresenter_fake as pp, reaper_fake as reaper, unifi_fake as unifi};
use mixers::Arg;

const OBS_PASSWORD: &str = "relaymock";

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the fake ATEM has on each bus of its one mix, and what Relay sent it.
struct Buses {
    program: u16,
    preview: u16,
    heard: Vec<String>,
}

impl Buses {
    /// Apply Relay's commands. A cut and an auto transition both swap the buses, as the ATEM does.
    fn take(&mut self, commands: Vec<(String, Vec<u8>)>) -> bool {
        let mut changed = false;
        for (name, data) in commands {
            let source = data.get(2..4).and_then(|b| b.try_into().ok()).map(u16::from_be_bytes);
            match (name.as_str(), source) {
                ("CPgI", Some(n)) => self.program = n,
                ("CPvI", Some(n)) => self.preview = n,
                ("DCut" | "DAut", _) => std::mem::swap(&mut self.program, &mut self.preview),
                _ => {}
            }
            changed |= matches!(name.as_str(), "CPgI" | "CPvI" | "DCut" | "DAut");
            self.heard.push(name);
        }
        let old = self.heard.len().saturating_sub(50);
        self.heard.drain(..old);
        changed
    }

    /// The program, preview and tally as the switcher reports them.
    fn report(&self) -> Vec<Vec<u8>> {
        let bus = |name, n: u16| {
            let [hi, lo] = n.to_be_bytes();
            bm::p::command(name, &[0, 0, hi, lo])
        };
        let tally: Vec<(u16, u8)> = (1..=3).map(|i| (i, u8::from(i == self.program) | (u8::from(i == self.preview) << 1))).collect();
        vec![bus("PrgI", self.program), bus("PrvI", self.preview), bm::tally_cmd(&tally)]
    }
}

/// An OSC value as the control page shows it.
fn shown(v: Option<Arg>) -> Value {
    match v {
        Some(Arg::Int(i)) => json!(i),
        Some(Arg::Float(f)) => json!(f),
        _ => Value::Null,
    }
}

pub async fn obs(ports: Ports, church: bool) -> Result<Vec<Device>, String> {
    let fake = obs::Fake::start(OBS_PASSWORD).await;
    if church {
        let mut s = fake.lock();
        s.scenes = church::SCENES.map(str::to_owned).to_vec();
        "Message".clone_into(&mut s.program);
    }
    let link = Link::tcp(ports.at(1), fake.port).await?;
    let (see, act) = (Arc::clone(&fake), Arc::clone(&fake));
    Ok(vec![Device::new("obs", "OBS Studio", "OBS")
        .setup(&[("Host", "127.0.0.1"), ("Port", &link.port.to_string()), ("Password", OBS_PASSWORD)])
        .link(link)
        .state(move || {
            let mut s = see.lock();
            let old = s.requests.len().saturating_sub(100);
            s.requests.drain(..old);
            json!({"program": s.program, "scenes": s.scenes, "stream": s.stream["outputActive"], "record": s.record["outputActive"], "cpu": s.stats["cpuUsage"]})
        })
        .actions(&[Action::field("scene", "Switch scene", "scene name"), Action::button("stream", "Stream on/off"), Action::button("record", "Record on/off"), Action::field("cpu", "Set CPU use", "percent")], move |action, value| {
            match action {
                "scene" => {
                    let mut s = act.lock();
                    if !s.scenes.iter().any(|n| n == value) {
                        return Err(format!("There is no scene called {value}."));
                    }
                    value.clone_into(&mut s.program);
                    drop(s);
                    act.event("CurrentProgramSceneChanged", json!({"sceneName": value}));
                }
                "stream" => {
                    let on = toggle(&mut act.lock().stream["outputActive"]);
                    act.event("StreamStateChanged", json!({"outputActive": on, "outputState": if on { "OBS_WEBSOCKET_OUTPUT_STARTED" } else { "OBS_WEBSOCKET_OUTPUT_STOPPED" }}));
                }
                "record" => {
                    toggle(&mut act.lock().record["outputActive"]);
                }
                _ => act.lock().stats["cpuUsage"] = json!(value.trim().parse::<f64>().map_err(|_| "Type a number.".to_owned())?),
            }
            Ok(())
        })])
}

pub async fn propresenter(ports: Ports, church: bool) -> Result<Vec<Device>, String> {
    let fake = pp::Fake::start().await;
    if church {
        fake.lock().song(church::SONG, "Songs", church::slides());
    } else {
        fake.lock().default_song();
    }
    let link = Link::tcp(ports.at(2), fake.port).await?;
    let (see, act) = (Arc::clone(&fake), Arc::clone(&fake));
    Ok(vec![Device::new("propresenter", "ProPresenter", "ProPresenter")
        .setup(&[("Host", "127.0.0.1"), ("Port", &link.port.to_string())])
        .link(link)
        .state(move || {
            let mut s = see.lock();
            let old = s.requests.len().saturating_sub(100);
            s.requests.drain(..old);
            // What was asked of a ProPresenter message, with what it was told to show (parent paging's codes).
            let messages: Vec<String> = s.requests.iter().filter(|r| r.1.starts_with("/v1/message/")).map(|r| format!("{} {} {}", r.0, r.1, String::from_utf8_lossy(&r.2))).collect();
            json!({"presentation": s.presentation.as_ref().map(|p| p.name.clone()), "slide": s.index, "slides": s.texts(), "stage message": s.stage, "messages": messages})
        })
        .actions(&[Action::button("next", "Next slide"), Action::button("previous", "Previous slide"), Action::button("song", "Put the song up"), Action::button("clear", "Clear"), Action::field("present", "Show a presentation", "name"), Action::field("select", "Highlight without showing", "name")], move |action, value| {
            {
                let mut s = act.lock();
                let last = s.texts().len().saturating_sub(1);
                match action {
                    "next" => s.index = s.index.map(|i| (i + 1).min(last)),
                    "previous" => s.index = s.index.map(|i| i.saturating_sub(1)),
                    "song" => s.default_song(),
                    "clear" => s.clear(),
                    "select" => s.selected = Some(value.trim().to_owned()).filter(|n| !n.is_empty()),
                    _ => {
                        let name = value.trim();
                        if name.is_empty() {
                            return Err("Type a name.".into());
                        }
                        s.present(&format!("P-{name}"), name);
                    }
                }
                s.pending.clear();
            }
            act.push(&["presentation/current", "presentation/slide_index", "status/slide"]);
            Ok(())
        })])
}

pub async fn reaper(ports: Ports) -> Result<Vec<Device>, String> {
    // With no fixed ports (--base 0), any free one for Relay to listen on.
    let relay_listens = match ports.at(4) {
        0 => std::net::UdpSocket::bind("127.0.0.1:0").and_then(|s| s.local_addr()).map_err(|e| e.to_string())?.port(),
        port => port,
    };
    // Its feedback goes through a link too, so offline stops it.
    let back = Link::udp(0, relay_listens).await?;
    let fake = reaper::Fake::start(back.port).await;
    let link = Link::udp(ports.at(3), fake.port).await?;
    let (see, act) = (Arc::clone(&fake), Arc::clone(&fake));
    Ok(vec![Device::new("reaper", "REAPER", "REAPER")
        .setup(&[("Host", "127.0.0.1"), ("Port", &link.port.to_string()), ("Listen port", &relay_listens.to_string())])
        .link(link)
        .link(back)
        .state(move || {
            let mut s = see.lock();
            let old = s.got.len().saturating_sub(100);
            s.got.drain(..old);
            json!({"recording": s.recording, "markers": s.markers.iter().map(|m| m.1.clone()).collect::<Vec<_>>(),
                "tracks": s.tracks.iter().map(|(n, (name, armed))| json!({"track": n, "name": name, "armed": *armed > 0.0})).collect::<Vec<_>>()})
        })
        .actions(&[Action::button("record", "Record on/off"), Action::field("arm", "Arm or disarm a track", "track number"), Action::button("silent", "Stop or resume answering")], move |action, value| {
            match action {
                "record" => {
                    let on = {
                        let mut s = act.lock();
                        s.recording = !s.recording;
                        s.recording
                    };
                    let f = |v: bool| vec![reaper::Arg::Float(if v { 1.0 } else { 0.0 })];
                    act.say(&[("/record", f(on)), ("/play", f(on)), ("/stop", f(!on))]);
                }
                "arm" => {
                    let n: u32 = value.trim().parse().map_err(|_| "Type a track number.".to_owned())?;
                    let armed = {
                        let mut s = act.lock();
                        let t = s.tracks.get_mut(&n).ok_or("There is no such track.")?;
                        t.1 = if t.1 > 0.0 { 0.0 } else { 1.0 };
                        t.1 as f32
                    };
                    act.say(&[(&format!("/track/{n}/recarm"), vec![reaper::Arg::Float(armed)])]);
                }
                _ => {
                    let mut s = act.lock();
                    s.silent = !s.silent;
                }
            }
            Ok(())
        })])
}

pub async fn blackmagic(ports: Ports) -> Result<Vec<Device>, String> {
    let mut out = Vec::new();

    let switcher = bm::Switcher::start().await;
    let link = Link::udp(ports.at(10), switcher.port).await?;
    let buses = Arc::new(Mutex::new(Buses { program: 1, preview: 2, heard: Vec::new() }));
    // The tests send the state themselves; here it goes out after each new connection, with a ping to keep it alive, and Relay's commands change it.
    let (alive, held) = (Arc::clone(&switcher), Arc::clone(&buses));
    tokio::spawn(async move {
        let mut dumped = 0;
        loop {
            tokio::time::sleep(Duration::from_millis(100)).await;
            let (hellos, got) = {
                let mut s = alive.state();
                (s.hellos, std::mem::take(&mut s.got))
            };
            let changed = lock(&held).take(got);
            if hellos != dumped {
                tokio::time::sleep(Duration::from_millis(300)).await;
                alive.dump();
                dumped = hellos;
                let report = lock(&held).report();
                alive.push(&report, None);
            } else if dumped > 0 {
                let report = if changed { lock(&held).report() } else { Vec::new() };
                alive.push(&report, None);
            }
        }
    });
    let (see, act, seen, set) = (Arc::clone(&switcher), Arc::clone(&switcher), Arc::clone(&buses), buses);
    out.push(Device::new("atem", "ATEM switcher", "Blackmagic")
        .setup(&[("Type", "ATEM"), ("Host", "127.0.0.1"), ("Port", &link.port.to_string())])
        .link(link)
        .state(move || {
            let mut s = see.state();
            let acks = s.acks.len().saturating_sub(50);
            s.acks.drain(..acks);
            let b = lock(&seen);
            json!({"connections": s.hellos, "program": b.program, "preview": b.preview, "commands from Relay": b.heard})
        })
        .actions(&[Action::field("program", "Cut to input", "1, 2 or 3")], move |_, value| {
            let n: u16 = value.trim().parse().ok().filter(|n| (1..=3).contains(n)).ok_or("Type 1, 2 or 3.")?;
            let report = {
                let mut b = lock(&set);
                b.program = n;
                b.report()
            };
            act.push(&report, None);
            Ok(())
        }));

    let deck = bm::Deck::start().await;
    deck.state().status = "stopped".into();
    deck.state().clips = vec![("Take one.mov".into(), 10), ("Take two.mov".into(), 10)];
    let link = Link::tcp(ports.at(11), deck.port).await?;
    let (see, act) = (Arc::clone(&deck), Arc::clone(&deck));
    out.push(Device::new("hyperdeck", "HyperDeck recorder", "Blackmagic")
        .setup(&[("Type", "HyperDeck"), ("Host", "127.0.0.1"), ("Port", &link.port.to_string())])
        .link(link)
        .state(move || {
            let mut s = see.state();
            let old = s.seen.len().saturating_sub(50);
            s.seen.drain(..old);
            json!({"status": s.status, "clips": s.clips.iter().map(|c| c.0.clone()).collect::<Vec<_>>(), "commands from Relay": s.seen})
        })
        .actions(&[Action::field("clip", "Add a clip", "file name")], move |_, value| {
            let name = value.trim();
            if name.is_empty() {
                return Err("Type a file name.".into());
            }
            act.state().clips.push((name.to_owned(), 10));
            Ok(())
        }));

    let hub = bm::Hub::start().await;
    let link = Link::tcp(ports.at(12), hub.port).await?;
    let (see, act) = (Arc::clone(&hub), Arc::clone(&hub));
    out.push(Device::new("videohub", "Videohub router", "Blackmagic")
        .setup(&[("Type", "Videohub"), ("Host", "127.0.0.1"), ("Port", &link.port.to_string())])
        .link(link)
        .state(move || {
            let mut s = see.state();
            let old = s.seen.len().saturating_sub(50);
            s.seen.drain(..old);
            json!({"routing (output: input)": s.routing})
        })
        .actions(&[Action::field("route", "Route output 3 from input", "1, 2 or 3")], move |_, value| {
            let n: i64 = value.trim().parse().ok().filter(|n| (1..=3).contains(n)).ok_or("Type 1, 2 or 3.")?;
            // Relay hears of it when it next connects: this fake pushes nothing on its own.
            act.state().routing.insert(2, n - 1);
            Ok(())
        }));
    Ok(out)
}

pub async fn unifi(ports: Ports) -> Result<Vec<Device>, String> {
    let console = unifi::console().await;
    let link = Link::tcp(ports.at(20), console.port).await?;
    let (fp, state, see) = (console.fp.clone(), Arc::clone(&console.state), Arc::clone(&console.state));
    Ok(vec![Device::new("unifi", "UniFi console", "UniFi")
        .setup(&[("Host", "127.0.0.1"), ("Port", &link.port.to_string()), ("API key", unifi::KEY), ("Certificate fingerprint", &fp)])
        .link(link)
        .state(move || {
            let mut seen = see.seen.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let old = seen.len().saturating_sub(20);
            seen.drain(..old);
            let clients = see.clients.lock().unwrap_or_else(std::sync::PoisonError::into_inner).iter().map(|c| c["display_name"].clone()).collect::<Vec<Value>>();
            json!({"clients": clients, "recent requests": *seen})
        })
        .actions(&[Action::field("remove", "Disconnect a client", "client name"), Action::button("restore", "Reconnect all clients")], move |action, value| {
            let mut clients = state.clients.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if action == "restore" {
                *clients = unifi::clients();
            } else {
                let before = clients.len();
                clients.retain(|c| c["display_name"].as_str() != Some(value.trim()));
                if before == clients.len() {
                    return Err("No client has that name.".into());
                }
            }
            Ok(())
        })])
}

/// The desks keep their makers' ports, so none has to be typed. The two with high ports take another when theirs is refused.
pub async fn mixers(sq: bool) -> Result<Vec<Device>, String> {
    let mut out = Vec::new();
    // Channel 1 as the desk holds it: an SQ answers for its values, an Avantis only takes them.
    let (strips, mut held): (mixers::Strips, _) = (Arc::default(), Arc::new(Mutex::new(HashMap::new())));
    let names = mixers::avantis_names();
    let (name, model, wire) = if sq {
        let desk = mixers::sq().await;
        held = desk.values;
        ("Allen & Heath SQ", "an SQ", desk.wire)
    } else {
        ("Allen & Heath Avantis", "Avantis", mixers::avantis_desk(Arc::clone(&strips), Arc::clone(&names)).await)
    };
    let link = Link::tcp_near(51325, wire.port).await?;
    let wire = Arc::new(wire);
    let see = Arc::clone(&wire);
    // Only an Avantis holds names here; Relay asks for them when it connects.
    let renames = [Action::field("rename", "Rename channel 1", "name")];
    out.push(Device::new("allen_heath", name, "Audio mixers")
        .setup(&[("Model", model), ("Host", "127.0.0.1"), ("Port", &link.port.to_string())])
        .link(link)
        .state(move || {
            let mut got = mixers::lock(&see.got);
            let old = got.len().saturating_sub(96);
            got.drain(..old);
            let (muted, fader) = if sq {
                let held = lock(&held);
                let level = held.get(&mixers::ah::param(mixers::ah::sq_level_base("in"), 0)).map(|v| mixers::ah::sq_db(v.0, v.1));
                (held.get(&(0, 0)).map(|v| v.1 == 1), level)
            } else {
                // The tests' desk is on MIDI channel 1 and one added by hand on the factory's 12.
                let strips = lock(&strips);
                let one = strips.get(&(0, 0)).or_else(|| strips.get(&(11, 0)));
                (one.map(|s| s.0), one.and_then(|s| s.1).map(|v| mixers::ah::ah_db(i64::from(v))))
            };
            json!({"connections": see.connections(), "channel 1 muted": muted, "channel 1 fader (dB)": fader, "last bytes from Relay": got.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(" ")})
        })
        .actions(if sq { &[] } else { &renames }, move |_, value| {
            let mut names = mixers::lock(&names);
            for midi in [0, 11] {
                names.insert((midi, 0), value.trim().as_bytes().to_vec());
            }
            Ok(())
        }));

    let cl = Arc::new(mixers::yamaha_cl().await);
    let link = Link::tcp_near(49280, cl.wire.port).await?;
    let (see, act) = (Arc::clone(&cl), Arc::clone(&cl));
    out.push(Device::new("yamaha", "Yamaha CL5", "Audio mixers")
        .setup(&[("Model", "Yamaha CL5"), ("Host", "127.0.0.1"), ("Port", &link.port.to_string())])
        .link(link)
        .state(move || {
            let mut s = mixers::lock(&see.state);
            let old = s.lines.len().saturating_sub(20);
            s.lines.drain(..old);
            let one = |what: &str| s.params.get(&(format!("MIXER:Current/InCh/{what}"), 0, 0));
            json!({"scene": s.scene, "channel 1 name": one("Label/Name"), "channel 1 on": one("Fader/On"), "channel 1 fader (1/100 dB)": one("Fader/Level"), "recent lines from Relay": s.lines})
        })
        .actions(&[Action::field("rename", "Rename channel 1", "name"), Action::button("mute", "Mute/unmute channel 1")], move |action, value| {
            let (what, v) = {
                let mut s = mixers::lock(&act.state);
                let (what, v) = if action == "rename" {
                    ("MIXER:Current/InCh/Label/Name", format!("\"{}\"", value.replace('"', "")))
                } else {
                    let on = s.params.get(&("MIXER:Current/InCh/Fader/On".to_owned(), 0, 0)).is_some_and(|v| v == "1");
                    ("MIXER:Current/InCh/Fader/On", if on { "0".to_owned() } else { "1".to_owned() })
                };
                s.params.insert((what.to_owned(), 0, 0), v.clone());
                (what, v)
            };
            act.notify(&format!("NOTIFY set {what} 0 0 {v}"));
            Ok(())
        }));

    for (id, name, wing, port) in [("x32", "Behringer X32", false, 10023), ("wing", "Behringer WING", true, 2223)] {
        let desk = Arc::new(mixers::Osc::start(wing).await);
        // A WING says nothing until it is asked about something it holds, so it holds what a small desk would.
        if wing {
            desk.set("/ch/1/name", Arg::from("Pastor"));
            desk.set("/ch/1/mute", Arg::Int(0));
            desk.set("/ch/1/fdr", Arg::Float(-10.0));
            desk.set("/$ctl/lib/$actidx", Arg::Int(2));
            if let Some(meters) = &desk.meters {
                meters.set((0xA0, 0), [-12.0; 4]);
            }
        } else {
            desk.set("/ch/01/config/name", Arg::from("Pastor"));
            desk.set("/ch/01/mix/on", Arg::Int(1));
            desk.set("/ch/01/mix/fader", Arg::Float(0.75));
        }
        let link = Link::udp(port, desk.port).await?;
        let (see, act) = (Arc::clone(&desk), Arc::clone(&desk));
        let runtime = tokio::runtime::Handle::current();
        let mut device = Device::new(id, name, "Audio mixers").setup(&[("Model", name), ("Host", "127.0.0.1")]).link(link);
        if let Some(meters) = &desk.meters {
            device = device.link(Link::tcp(2222, meters.port).await?);
        }
        out.push(device
            .state(move || {
                let mut got = mixers::lock(&see.got);
                let old = got.len().saturating_sub(20);
                got.drain(..old);
                let (mute, what, fader) = if wing { ("/ch/1/mute", "channel 1 mute", "/ch/1/fdr") } else { ("/ch/01/mix/on", "channel 1 on", "/ch/01/mix/fader") };
                json!({what: shown(see.value(mute)), "channel 1 fader": shown(see.value(fader)), "recent addresses from Relay": got.iter().map(|g| g.0.clone()).collect::<Vec<_>>()})
            })
            .actions(&[Action::field("name", "Rename channel 1", "name")], move |_, value| {
                let (desk, address, name) = (Arc::clone(&act), if wing { "/ch/1/name" } else { "/ch/01/config/name" }, value.to_owned());
                desk.set(address, Arg::from(name.as_str()));
                runtime.spawn(async move { desk.say(address, &[Arg::from(name.as_str())]).await });
                Ok(())
            }));
    }
    Ok(out)
}

/// A stage box that Relay finds by asking this responder instead of the network (debug builds only, see docs/mock-server.md).
pub async fn dante(ports: Ports) -> Result<Vec<Device>, String> {
    let device = dante::FakeDevice::start(&[(1, "01@Mock-Console"), (2, "")]).await;
    let arc = Link::udp(ports.at(61), device.port).await?;
    let answer = dante::announcement("Mock-Stagebox", "mock-stagebox", arc.port, [127, 0, 0, 1], &["01", "02"]);
    let (responder, task) = dante::responder(answer).await;
    std::mem::forget(task);
    let mdns = Link::udp(ports.at(60), responder.port()).await?;
    let (see, act) = (Arc::clone(&device), Arc::clone(&device));
    let _ = mdns;
    Ok(vec![Device::new("dante", "Dante stage box", "Dante")
        .setup(&[("Found by itself", "as Mock-Stagebox, once Relay has the variable below")])
        .env("RELAY_FAKE_DANTE_MDNS", &format!("127.0.0.1:{}", mdns.port))
        .link(arc)
        .state(move || {
            let s = see.lock();
            json!({"clock leader": s.leader, "locked": s.locked, "errors": s.errors, "subscriptions": s.subs.iter().map(|(c, (src, _))| (c.to_string(), src.clone())).collect::<std::collections::BTreeMap<_, _>>()})
        })
        .actions(&[Action::button("lock", "Clock lock on/off"), Action::field("subscribe", "Set receive channel 2", "channel@device, or empty")], move |action, value| {
            if action == "lock" {
                let mut s = act.lock();
                s.locked = !s.locked;
            } else {
                act.subscribe(2, value.trim());
            }
            Ok(())
        })])
}

pub async fn cameras(ports: Ports) -> Result<Vec<Device>, String> {
    let failed = |e: std::io::Error| e.to_string();
    let video = Link::tcp(ports.at(80), camera::rtsp_camera(0).await.map_err(failed)?).await?;
    let stream = format!("rtsp://127.0.0.1:{}/stream", video.port);
    let (service, moved) = camera::onvif_camera(0, stream.clone(), None).await.map_err(failed)?;
    let inner = service.split(['/', ':']).nth(4).and_then(|p| p.parse().ok()).ok_or("the fake ONVIF camera has no port")?;
    let onvif = Link::tcp(ports.at(81), inner).await?;
    let (inner, told) = camera::visca_camera(0).await.map_err(failed)?;
    let visca = Link::udp(ports.at(82), inner).await?;
    Ok(vec![
        Device::new("camera_rtsp", "RTSP camera", "Cameras").setup(&[("Address", &stream)]).link(video),
        Device::new("camera_onvif", "ONVIF PTZ camera", "Cameras")
            .setup(&[("ONVIF address", &format!("http://127.0.0.1:{}/onvif/device_service", onvif.port))])
            .link(onvif)
            .state(move || json!({"commands from Relay": camera::heard(&moved)})),
        Device::new("camera_visca", "VISCA PTZ camera", "Cameras")
            .setup(&[("PTZ", "VISCA over IP"), ("PTZ address", &format!("127.0.0.1:{}", visca.port))])
            .link(visca)
            .state(move || json!({"commands from Relay": camera::heard(&told)})),
    ])
}
