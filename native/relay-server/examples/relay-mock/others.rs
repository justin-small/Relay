//! Fakes for the integrations whose tests have no reusable one: lighting programs, wireless receivers, Tally Arbiter, the
//! RTA analyser, Open Sound Meter, alert webhooks, a UPS and a switch over SNMP, Planning Center and YouTube.

use std::collections::{BTreeMap, VecDeque};
use std::ops::Bound;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use relay_core::snmp::{self, Value as Snmp};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::sync::broadcast;
use tokio_tungstenite::tungstenite::Message;

use crate::checkins::CheckIns;
use crate::device::{Action, Device, Ports};
use crate::link::Link;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn note(log: &Mutex<VecDeque<String>>, line: String) {
    let mut log = lock(log);
    log.push_back(line);
    while log.len() > 20 {
        log.pop_front();
    }
}

type Log = Arc<Mutex<VecDeque<String>>>;
type Push = broadcast::Sender<String>;

/// Accept on any port and hand each connection to `serve`.
async fn listen<F, Fut>(serve: F) -> Result<u16, String>
where
    F: Fn(TcpStream) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = ()> + Send + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0").await.map_err(|e| e.to_string())?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    tokio::spawn(async move {
        while let Ok((sock, _)) = listener.accept().await {
            tokio::spawn(serve(sock));
        }
    });
    Ok(port)
}

// ------------------------------------------------------------------------------------------------------------- TheLightingController
#[derive(Default)]
struct Tlc {
    buttons: Vec<(String, bool)>,
    master: i64,
}

fn tlc_xml(s: &Tlc) -> String {
    let buttons: String = s.buttons.iter().enumerate().map(|(i, (n, on))| format!("<button column=\"{i}\" line=\"0\" type=\"0\" flash=\"0\" color=\"#ff0000\" pressed=\"{}\">{n}</button>", u8::from(*on))).collect();
    format!("<buttons><page name=\"Main\">{buttons}</page><fader index=\"3\" value=\"{}\">Master</fader></buttons>", s.master)
}

async fn tlc_serve(mut sock: TcpStream, state: Arc<Mutex<Tlc>>, push: Push, log: Log) {
    let (mut pushes, mut buf, mut logged) = (push.subscribe(), Vec::<u8>::new(), false);
    loop {
        while let Some(at) = buf.windows(2).position(|w| w == b"\r\n") {
            let line = String::from_utf8_lossy(&buf[..at]).into_owned();
            buf.drain(..at + 2);
            let parts: Vec<&str> = line.split('|').collect();
            let out = if parts[0] == "HELLO" {
                logged = parts.len() == 3 && parts[2] == "relaymock";
                Some(if logged { "HELLO\r\n".to_owned() } else { "ERROR|BAD PASSWORD\r\n".to_owned() })
            } else if !logged {
                Some("ERROR|NOT LOGGED\r\n".to_owned())
            } else if parts[0] == "BUTTON_LIST" {
                Some(format!("BUTTON_LIST|{}\r\n", tlc_xml(&lock(&state))))
            } else {
                note(&log, line.clone());
                let mut s = lock(&state);
                match (parts[0], parts.get(1), parts.get(2)) {
                    ("BUTTON_PRESS" | "BUTTON_RELEASE", Some(name), _) => {
                        if let Some(b) = s.buttons.iter_mut().find(|b| b.0 == *name) {
                            b.1 = parts[0] == "BUTTON_PRESS";
                        }
                    }
                    ("FADER_CHANGE", _, Some(v)) => s.master = v.parse().unwrap_or(s.master),
                    _ => {}
                }
                None
            };
            if let Some(out) = out {
                if sock.write_all(out.as_bytes()).await.is_err() {
                    return;
                }
            }
        }
        let mut chunk = [0u8; 4096];
        tokio::select! {
            p = pushes.recv() => {
                if let Ok(p) = p {
                    if logged && sock.write_all(p.as_bytes()).await.is_err() { return; }
                }
            }
            n = sock.read(&mut chunk) => match n {
                Ok(0) | Err(_) => return,
                Ok(n) if buf.len() < 65536 => buf.extend_from_slice(&chunk[..n]),
                Ok(_) => return,
            }
        }
    }
}

// --------------------------------------------------------------------------------------------------------------------------- QLC+
struct Qlc {
    /// id to (name, type, status)
    widgets: Vec<(&'static str, &'static str, &'static str, String)>,
    functions: BTreeMap<String, (String, bool)>,
}

fn running(on: bool) -> &'static str {
    if on {
        "Running"
    } else {
        "Stopped"
    }
}

fn qlc_answer(state: &Mutex<Qlc>, push: &Push, parts: &[&str]) -> Option<String> {
    let mut s = lock(state);
    let arg = parts.get(2).copied().unwrap_or("");
    let widget = |s: &Qlc| s.widgets.iter().find(|w| w.0 == arg).cloned();
    match parts.get(1).copied()? {
        "getFunctionsList" => Some(format!("QLC+API|getFunctionsList|{}", s.functions.iter().map(|(i, f)| format!("{i}|{}", f.0)).collect::<Vec<_>>().join("|"))),
        "getFunctionStatus" => s.functions.get(arg).map(|f| format!("QLC+API|getFunctionStatus|{}", running(f.1))),
        "setFunctionStatus" => {
            let on = parts.get(3) == Some(&"1");
            s.functions.get_mut(arg)?.1 = on;
            let _ = push.send(format!("FUNCTION|{arg}|{}", running(on)));
            None
        }
        "getWidgetsList" => Some(format!("QLC+API|getWidgetsList|{}", s.widgets.iter().map(|w| format!("{}|{}", w.0, w.1)).collect::<Vec<_>>().join("|"))),
        "getWidgetType" => widget(&s).map(|w| format!("QLC+API|getWidgetType|{arg}|{}", w.2)),
        "getWidgetStatus" => widget(&mut s).map(|w| format!("QLC+API|getWidgetStatus|{arg}|{}", w.3)),
        _ => None,
    }
}

async fn qlc_serve(sock: TcpStream, state: Arc<Mutex<Qlc>>, push: Push, log: Log) {
    let Ok(mut ws) = tokio_tungstenite::accept_async(sock).await else { return };
    let mut pushes = push.subscribe();
    loop {
        tokio::select! {
            p = pushes.recv() => {
                if let Ok(p) = p {
                    if ws.send(Message::text(p)).await.is_err() { return; }
                }
            }
            m = ws.next() => {
                let Some(Ok(Message::Text(t))) = m else { return };
                let parts: Vec<&str> = t.as_str().split('|').collect();
                if parts[0] != "QLC+API" {
                    note(&log, t.as_str().to_owned());
                    if let Some(w) = lock(&state).widgets.iter_mut().find(|w| w.0 == parts[0]) {
                        parts.get(1).copied().unwrap_or("0").clone_into(&mut w.3);
                    }
                    continue;
                }
                if let Some(r) = qlc_answer(&state, &push, &parts) {
                    if ws.send(Message::text(r)).await.is_err() { return; }
                }
            }
        }
    }
}

pub async fn lighting(ports: Ports) -> Result<Vec<Device>, String> {
    let mut out = Vec::new();

    let state = Arc::new(Mutex::new(Tlc { buttons: ["Walk-in", "Worship Wash", "Strobe"].iter().map(|n| ((*n).to_owned(), false)).collect(), master: 100 }));
    let (push, log): (Push, Log) = (broadcast::channel(16).0, Log::default());
    let (s, p, l) = (Arc::clone(&state), push.clone(), Arc::clone(&log));
    let inner = listen(move |sock| tlc_serve(sock, Arc::clone(&s), p.clone(), Arc::clone(&l))).await?;
    let link = Link::tcp(ports.at(30), inner).await?;
    let see = Arc::clone(&state);
    out.push(Device::new("tlc", "TheLightingController", "Lighting")
        .setup(&[("Program", "TheLightingController"), ("Host", "127.0.0.1"), ("Port", &link.port.to_string()), ("Password", "relaymock")])
        .link(link)
        .state(move || {
            let s = lock(&see);
            json!({"buttons on": s.buttons.iter().filter(|b| b.1).map(|b| b.0.clone()).collect::<Vec<_>>(), "master": s.master, "recent commands": *lock(&log)})
        })
        .actions(&[Action::button("add", "Add a Blackout button")], move |_, _| {
            lock(&state).buttons.push(("Blackout".to_owned(), false));
            Ok(())
        }));

    let state = Arc::new(Mutex::new(Qlc {
        widgets: vec![("1", "Walk-in", "Button", "0".into()), ("2", "Worship", "Button", "255".into()), ("4", "House", "Slider", "128".into())],
        functions: BTreeMap::from([("7".to_owned(), ("Chase".to_owned(), false)), ("8".to_owned(), ("Wash".to_owned(), true))]),
    }));
    let (push, log): (Push, Log) = (broadcast::channel(16).0, Log::default());
    let (s, p, l) = (Arc::clone(&state), push.clone(), Arc::clone(&log));
    let inner = listen(move |sock| qlc_serve(sock, Arc::clone(&s), p.clone(), Arc::clone(&l))).await?;
    let link = Link::tcp(ports.at(31), inner).await?;
    let see = Arc::clone(&state);
    out.push(Device::new("qlcplus", "QLC+", "Lighting")
        .setup(&[("Program", "QLC+"), ("Host", "127.0.0.1"), ("Port", &link.port.to_string())])
        .link(link)
        .state(move || {
            let s = lock(&see);
            json!({"widgets": s.widgets.iter().map(|w| format!("{}: {}", w.1, w.3)).collect::<Vec<_>>(),
                "functions running": s.functions.values().filter(|f| f.1).map(|f| f.0.clone()).collect::<Vec<_>>(), "recent commands": *lock(&log)})
        })
        .actions(&[Action::button("add", "Add a Blackout button")], move |_, _| {
            let mut s = lock(&state);
            if s.widgets.len() < 16 {
                s.widgets.push(("5", "Blackout", "Button", "0".into()));
            }
            Ok(())
        }));

    // Lightkey and Vista are told things over OSC and answer nothing: show what arrives.
    for (id, name, offset) in [("lightkey", "Lightkey", 32), ("vista", "Vista", 33)] {
        let sock = UdpSocket::bind("127.0.0.1:0").await.map_err(|e| e.to_string())?;
        let link = Link::udp(ports.at(offset), sock.local_addr().map_err(|e| e.to_string())?.port()).await?;
        let log = Log::default();
        let l = Arc::clone(&log);
        tokio::spawn(async move {
            let mut buf = vec![0u8; 4096];
            while let Ok((n, _)) = sock.recv_from(&mut buf).await {
                for (address, args) in crate::mixer_fake::osc::parse(&buf[..n]) {
                    note(&l, format!("{address} {args:?}"));
                }
            }
        });
        out.push(Device::new(id, name, "Lighting")
            .setup(&[("Program", name), ("Host", "127.0.0.1"), ("Port", &link.port.to_string())])
            .link(link)
            .state(move || json!({"received": *lock(&log)})));
    }
    Ok(out)
}

// -------------------------------------------------------------------------------------------------------------- a Shure receiver
#[derive(Default)]
struct Shure {
    values: BTreeMap<(String, String), String>,
}

async fn shure_serve(mut sock: TcpStream, state: Arc<Mutex<Shure>>, push: Push) {
    let (mut pushes, mut buf) = (push.subscribe(), String::new());
    let mut chunk = [0u8; 1024];
    loop {
        tokio::select! {
            p = pushes.recv() => {
                if let Ok(p) = p {
                    if sock.write_all(p.as_bytes()).await.is_err() { return; }
                }
            }
            got = sock.read(&mut chunk) => {
                let n = got.unwrap_or(0);
                if n == 0 || buf.len() > 65536 { return; }
                buf.push_str(&String::from_utf8_lossy(&chunk[..n]));
                while let Some(end) = buf.find('>') {
                    let message: String = buf.drain(..=end).collect();
                    let words: Vec<&str> = message.trim().trim_start_matches('<').trim_end_matches('>').split_whitespace().collect();
                    let reply = match words.as_slice() {
                        ["GET", ch, what] => lock(&state).values.get(&((*ch).to_owned(), (*what).to_owned())).map(|v| format!("< REP {ch} {what} {v} >")),
                        ["SET", ch, "METER_RATE", ..] => Some(format!("< SAMPLE {ch} ALL XB 060 040 >")),
                        _ => None,
                    };
                    if let Some(reply) = reply {
                        if sock.write_all(reply.as_bytes()).await.is_err() { return; }
                    }
                }
            }
        }
    }
}

pub async fn wireless(ports: Ports) -> Result<Vec<Device>, String> {
    let state = Arc::new(Mutex::new(Shure::default()));
    for (ch, name, battery) in [("1", "Pastor", "080"), ("2", "Vocal 1", "045")] {
        for (what, v) in [("TX_TYPE", "QLXD2".to_owned()), ("BATT_CHARGE", battery.to_owned()), ("BATT_RUN_TIME", "00240".to_owned()), ("AUDIO_MUTE", "OFF".to_owned()), ("CHAN_NAME", format!("{{{name}}}"))] {
            lock(&state).values.insert((ch.to_owned(), what.to_owned()), v);
        }
    }
    let push: Push = broadcast::channel(16).0;
    let (s, p) = (Arc::clone(&state), push.clone());
    let inner = listen(move |sock| shure_serve(sock, Arc::clone(&s), p.clone())).await?;
    let link = Link::tcp(ports.at(40), inner).await?;
    let see = Arc::clone(&state);
    Ok(vec![Device::new("shure", "Shure receiver", "Wireless mics")
        .setup(&[("Host", "127.0.0.1"), ("Port", &link.port.to_string()), ("Channels", "2")])
        .link(link)
        .state(move || json!(lock(&see).values.iter().map(|((c, w), v)| format!("{c} {w} {v}")).collect::<Vec<_>>()))
        .actions(&[Action::field("battery", "Channel 1 battery", "percent"), Action::button("mute", "Channel 1 mute on/off")], move |action, value| {
            let (what, v) = if action == "battery" {
                let n: u8 = value.trim().parse().ok().filter(|n| *n <= 100).ok_or("Type 0 to 100.")?;
                ("BATT_CHARGE", format!("{n:03}"))
            } else {
                let on = lock(&state).values.get(&("1".into(), "AUDIO_MUTE".into())).is_some_and(|v| v == "ON");
                ("AUDIO_MUTE", if on { "OFF".to_owned() } else { "ON".to_owned() })
            };
            lock(&state).values.insert(("1".into(), what.into()), v.clone());
            let _ = push.send(format!("< REP 1 {what} {v} >"));
            Ok(())
        })])
}

// --------------------------------------------------------------------------------------------------------------- Tally Arbiter
struct Arbiter {
    program: String,
}

/// Socket.IO event: `42["name", ...]`.
fn event(name: &str, arg: &Value) -> String {
    format!("42{}", json!([name, arg]))
}

fn device_states(state: &Mutex<Arbiter>, device: &str) -> String {
    let on = lock(state).program == device;
    let rows = json!([{"deviceId": device, "busId": "pg", "sources": if on { json!(["s1"]) } else { json!([]) }},
                      {"deviceId": device, "busId": "pv", "sources": []}]);
    event("device_states", &rows)
}

async fn arbiter_serve(sock: TcpStream, state: Arc<Mutex<Arbiter>>, push: Push) {
    let Ok(ws) = tokio_tungstenite::accept_async(sock).await else { return };
    let (mut sink, mut stream) = ws.split();
    let mut pushes = push.subscribe();
    let mut asked: Vec<String> = Vec::new();
    let mut ping = tokio::time::interval(Duration::from_secs(10));
    if sink.send(Message::text(r#"0{"sid":"mock","pingInterval":25000,"pingTimeout":20000}"#)).await.is_err() {
        return;
    }
    loop {
        let replies: Vec<String> = tokio::select! {
            _ = ping.tick() => vec!["2".to_owned()],
            changed = pushes.recv() => {
                if changed.is_err() { return; }
                asked.iter().map(|d| device_states(&state, d)).collect()
            }
            got = stream.next() => {
                let Some(Ok(Message::Text(t))) = got else { return };
                let text = t.as_str();
                if text.starts_with("40") {
                    vec![r#"40{"sid":"mock"}"#.to_owned()]
                } else {
                    let message: Value = text.strip_prefix("42").and_then(|j| serde_json::from_str(j).ok()).unwrap_or_default();
                    match message[0].as_str() {
                        Some("devices") => vec![event("devices", &json!([{"id": "d1", "name": "Wide"}, {"id": "d2", "name": "Pastor"}]))],
                        Some("bus_options") => vec![event("bus_options", &json!([{"id": "pv", "type": "preview"}, {"id": "pg", "type": "program"}]))],
                        Some("listenerclient_connect") => {
                            let device = message[1]["deviceId"].as_str().unwrap_or("").to_owned();
                            let reply = device_states(&state, &device);
                            asked.push(device);
                            vec![reply]
                        }
                        _ => Vec::new(),
                    }
                }
            }
        };
        for reply in replies {
            if sink.send(Message::text(reply)).await.is_err() {
                return;
            }
        }
    }
}

pub async fn tally(ports: Ports) -> Result<Vec<Device>, String> {
    let state = Arc::new(Mutex::new(Arbiter { program: "d1".into() }));
    let push: Push = broadcast::channel(16).0;
    let (s, p) = (Arc::clone(&state), push.clone());
    let inner = listen(move |sock| arbiter_serve(sock, Arc::clone(&s), p.clone())).await?;
    let link = Link::tcp(ports.at(41), inner).await?;
    let see = Arc::clone(&state);
    Ok(vec![Device::new("tally_arbiter", "Tally Arbiter", "Tally Arbiter")
        .setup(&[("Host", "127.0.0.1"), ("Port", &link.port.to_string())])
        .link(link)
        .state(move || json!({"on program": lock(&see).program, "devices": {"d1": "Wide", "d2": "Pastor"}}))
        .actions(&[Action::field("program", "Put on program", "d1 or d2")], move |_, value| {
            let device = value.trim();
            if !matches!(device, "d1" | "d2") {
                return Err("Type d1 or d2.".into());
            }
            device.clone_into(&mut lock(&state).program);
            let _ = push.send(String::new());
            Ok(())
        })])
}

// ----------------------------------------------------------------------------------------------------- the RTA and sound level
async fn rta_serve(sock: TcpStream, level: Arc<Mutex<f64>>, silent: Arc<AtomicBool>) {
    let Ok(ws) = tokio_tungstenite::accept_async(sock).await else { return };
    let (mut sink, mut stream) = ws.split();
    let mut tick = tokio::time::interval(Duration::from_millis(500));
    loop {
        tokio::select! {
            _ = tick.tick() => {
                let spl = *lock(&level);
                let bands: Vec<f64> = (0..31).map(|i| spl - 20.0 - f64::from((i - 12i32).abs())).collect();
                // The shape ProdMesh Remote RTA sends (read from a real one, 2026-12-21).
                let message = json!({"alarm": {"state": 0}, "bands_db": bands, "fast_db": spl, "slow_db": spl, "leq_db": spl, "mode": "acoustic", "weighting": "A",
                    "signal": {"enabled": true, "state": if silent.load(Ordering::SeqCst) { "silent" } else { "ok" }, "silent_for_s": 0, "threshold_db": -60}});
                if sink.send(Message::text(message.to_string())).await.is_err() { return; }
            }
            got = stream.next() => if !matches!(got, Some(Ok(_))) { return },
        }
    }
}

fn read_level(value: &str) -> Result<f64, String> {
    value.trim().parse::<f64>().ok().filter(|v| (0.0..=150.0).contains(v)).ok_or_else(|| "Type a level in dB, 0 to 150.".to_owned())
}

pub async fn sound(ports: Ports, osm_port: u16) -> Result<Vec<Device>, String> {
    let level = Arc::new(Mutex::new(78.0));
    let l = Arc::clone(&level);
    let silent = Arc::new(AtomicBool::new(false));
    let q = Arc::clone(&silent);
    let inner = listen(move |sock| rta_serve(sock, Arc::clone(&l), Arc::clone(&q))).await?;
    let link = Link::tcp(ports.at(42), inner).await?;
    let (see, act) = (Arc::clone(&level), Arc::clone(&level));
    let rta = Device::new("rta", "ProdMesh RTA analyser", "ProdMesh RTA")
        .setup(&[("Address", &format!("ws://127.0.0.1:{}", link.port))])
        .link(link)
        .state(move || json!({"level (dB)": *lock(&see)}))
        .actions(&[Action::field("level", "Set level", "dB"), Action::button("silence", "Signal lost/back")], move |action, value| {
            if action == "silence" {
                silent.fetch_xor(true, Ordering::SeqCst);
            } else {
                *lock(&act) = read_level(value)?;
            }
            Ok(())
        });

    // Open Sound Meter sends and Relay listens, so this one is a sender: a reading each second.
    let level = Arc::new(Mutex::new(Some(82.0)));
    let l = Arc::clone(&level);
    let sock = UdpSocket::bind("127.0.0.1:0").await.map_err(|e| e.to_string())?;
    let way = Link::udp(0, osm_port).await?;
    let to = way.port;
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(1));
        loop {
            tick.tick().await;
            let now = *lock(&l);
            if let Some(v) = now {
                let _ = sock.send_to(json!({"spl": v, "laeq": v - 2.0}).to_string().as_bytes(), ("127.0.0.1", to)).await;
            }
        }
    });
    let (see, act) = (Arc::clone(&level), level);
    let osm = Device::new("open_sound_meter", "Open Sound Meter", "Open Sound Meter")
        .setup(&[("Port", &osm_port.to_string()), ("Group", "leave empty")])
        .link(way)
        .state(move || json!({"sending (dB)": *lock(&see)}))
        .actions(&[Action::field("level", "Set level", "dB"), Action::button("stop", "Stop sending")], move |action, value| {
            *lock(&act) = if action == "stop" { None } else { Some(read_level(value)?) };
            Ok(())
        });
    Ok(vec![rta, osm])
}

// ------------------------------------------------------------------------------------------------------- a UPS and a switch (SNMP)
/// The only port network discovery asks.
const SNMP_PORT: u16 = 161;

type Table = BTreeMap<Vec<u32>, Snmp>;

/// What a device holding `table` answers to an SNMP v2c read for the community `public`; nothing to any other.
fn snmp_answer(table: &Table, data: &[u8]) -> Option<Vec<u8>> {
    let (next, community, id, oids) = snmp::read_request(data)?;
    if community != "public" {
        return None;
    }
    let binds: Vec<(&[u32], &Snmp)> = oids
        .iter()
        .map(|oid| {
            let found = if next { table.range::<[u32], _>((Bound::Excluded(oid.as_slice()), Bound::Unbounded)).next() } else { table.get_key_value(oid) };
            found.map_or((oid.as_slice(), &Snmp::Missing), |(o, v)| (o.as_slice(), v))
        })
        .collect();
    Some(snmp::response(&community, id, &binds))
}

fn bytes(text: &str) -> Snmp {
    Snmp::Bytes(text.as_bytes().to_vec())
}

#[derive(Clone, Copy)]
struct Ups {
    source: &'static str,
    charge: i64,
    low: bool,
}

/// The standard UPS-MIB (RFC 1628) variables Relay reads.
fn ups_table(u: Ups) -> Table {
    let oid = |rest: &[u32]| [&[1, 3, 6, 1, 2, 1, 33, 1][..], rest].concat();
    let source = match u.source {
        "battery" => 5,
        "bypass" => 4,
        _ => 3,
    };
    BTreeMap::from([
        (oid(&[1, 2, 0]), bytes("Mock UPS 1500")),
        (oid(&[2, 1, 0]), Snmp::Int(if u.low { 3 } else { 2 })),
        (oid(&[2, 3, 0]), Snmp::Int(u.charge / 2)),
        (oid(&[2, 4, 0]), Snmp::Int(u.charge)),
        (oid(&[4, 1, 0]), Snmp::Int(source)),
        (oid(&[4, 4, 1, 5, 1]), Snmp::Int(35)),
    ])
}

pub async fn ups(ports: Ports) -> Result<Vec<Device>, String> {
    let state = Arc::new(Mutex::new(Ups { source: "mains", charge: 100, low: false }));
    let s = Arc::clone(&state);
    let link = Link::answering(ports.at(90), move |data| snmp_answer(&ups_table(*lock(&s)), data)).await?;
    let see = Arc::clone(&state);
    Ok(vec![Device::new("ups", "UPS", "UPS")
        .setup(&[("Address", "127.0.0.1"), ("Port", &link.port.to_string()), ("Community", "public")])
        .link(link)
        .state(move || {
            let u = *lock(&see);
            json!({"power source": u.source, "charge (%)": u.charge, "battery low": u.low})
        })
        .actions(&[Action::field("source", "Power source", "mains, battery or bypass"), Action::field("charge", "Battery charge", "percent"), Action::button("low", "Battery low on/off")], move |action, value| {
            let mut u = lock(&state);
            match action {
                "source" => u.source = ["mains", "battery", "bypass"].into_iter().find(|s| *s == value.trim()).ok_or("Type mains, battery or bypass.")?,
                "charge" => u.charge = value.trim().parse().ok().filter(|n| (0..=100).contains(n)).ok_or("Type 0 to 100.")?,
                _ => u.low = !u.low,
            }
            Ok(())
        })])
}

/// The switch: what discovery reads of a device, with two ports in its address table and a camera heard on port 3.
fn switch_table() -> Table {
    let system = |n| vec![1, 3, 6, 1, 2, 1, 1, n, 0];
    let mac = |port: u32| (vec![1, 3, 6, 1, 2, 1, 2, 2, 1, 6, port], Snmp::Bytes(vec![0x02, 0, 0, 0x4d, 0x4b, port.to_le_bytes()[0]]));
    // lldpRemTable, indexed by time mark, local port and neighbour number.
    let lldp = |column| vec![1, 0, 8802, 1, 1, 2, 1, 4, 1, 1, column, 0, 3, 1];
    BTreeMap::from([
        (system(1), bytes("Mock 8-port switch")),
        (system(5), bytes("mock-switch")),
        (system(7), Snmp::Int(2)),
        mac(1),
        mac(2),
        (lldp(7), bytes("eth0")),
        (lldp(9), bytes("mock-camera")),
    ])
}

pub async fn snmp_switch(ports: Ports) -> Result<Vec<Device>, String> {
    let answer = |data: &[u8]| snmp_answer(&switch_table(), data);
    // Port 161 on loopback only. macOS and Linux refuse it to an ordinary user; the switch then runs where Relay never asks.
    let (link, range) = match Link::answering(SNMP_PORT, answer).await {
        Ok(link) => (link, "127.0.0.1".to_owned()),
        Err(e) => (Link::answering(ports.at(91), answer).await?, format!("none: Relay cannot find this switch, as discovery asks port 161 only and {e}")),
    };
    Ok(vec![Device::new("snmp_switch", "SNMP switch", "Network discovery")
        .setup(&[("Range to search", &range), ("Community", "public"), ("Port", &link.port.to_string())])
        .link(link)
        .state(|| json!({"MAC table": ["port 1: 02:00:00:4d:4b:01", "port 2: 02:00:00:4d:4b:02"], "LLDP neighbours": ["port 3: mock-camera, its eth0"]}))])
}

// ------------------------------------------------------------------------------------------------------------------ plain HTTP
struct Request {
    method: String,
    path: String,
}

/// One request, one JSON answer, then the connection closes: enough for the cloud stand-ins and a webhook.
async fn http_serve(mut sock: TcpStream, answer: Arc<dyn Fn(&Request, &str) -> (u16, Value) + Send + Sync>) {
    let (mut buf, mut chunk) = (Vec::new(), [0u8; 4096]);
    let head_end = loop {
        let n = sock.read(&mut chunk).await.unwrap_or(0);
        if n == 0 || buf.len() > 1 << 20 {
            return;
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
    let mut first = head.lines().next().unwrap_or("").split(' ');
    let request = Request { method: first.next().unwrap_or("").to_owned(), path: first.next().unwrap_or("").to_owned() };
    let want: usize = head.lines().filter_map(|l| l.split_once(':')).find(|(k, _)| k.eq_ignore_ascii_case("content-length")).and_then(|(_, v)| v.trim().parse().ok()).unwrap_or(0);
    while buf.len() < head_end + want.min(1 << 20) {
        let n = sock.read(&mut chunk).await.unwrap_or(0);
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
    }
    let (status, doc) = answer(&request, &String::from_utf8_lossy(&buf[head_end..]));
    let text = doc.to_string();
    let out = format!("HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}", text.len());
    let _ = sock.write_all(out.as_bytes()).await;
}

async fn http(port: u16, answer: impl Fn(&Request, &str) -> (u16, Value) + Send + Sync + 'static) -> Result<Arc<Link>, String> {
    let answer: Arc<dyn Fn(&Request, &str) -> (u16, Value) + Send + Sync> = Arc::new(answer);
    let inner = listen(move |sock| http_serve(sock, Arc::clone(&answer))).await?;
    Link::tcp(port, inner).await
}

pub async fn webhook(ports: Ports) -> Result<Vec<Device>, String> {
    let log = Log::default();
    let l = Arc::clone(&log);
    let link = http(ports.at(70), move |r, body| {
        note(&l, format!("{} {} {body}", r.method, r.path));
        (200, json!({"ok": true}))
    })
    .await?;
    Ok(vec![Device::new("webhook", "Webhook receiver", "Alert events out")
        .setup(&[("Address", &format!("http://127.0.0.1:{}/relay", link.port))])
        .link(link)
        .state(move || json!({"received": *lock(&log)}))])
}

// ------------------------------------------------------------------------------------------------------------- Planning Center
fn resource(id: &str, kind: &str, attributes: Value) -> Value {
    json!({"id": id, "type": kind, "attributes": attributes, "relationships": {}, "links": {}})
}

fn listing(data: Vec<Value>) -> Value {
    json!({"meta": {"total_count": data.len(), "count": data.len()}, "data": data, "included": [], "links": {}})
}

/// A time `hours` from now, as Planning Center writes it.
fn hours_from_now(hours: i64) -> String {
    jiff::Timestamp::now().checked_add(jiff::SignedDuration::from_hours(hours)).map_or_default(|t| t.strftime("%Y-%m-%dT%H:%M:%SZ").to_string())
}

/// One item's LIVE times, as minutes from now.
fn item_time(id: &str, item: &str, from: i64, to: Option<i64>) -> Value {
    let at = |minutes: i64| jiff::Timestamp::now().checked_add(jiff::SignedDuration::from_mins(minutes)).map_or_default(|t| t.strftime("%Y-%m-%dT%H:%M:%SZ").to_string());
    let mut time = resource(id, "ItemTime", json!({"live_start_at": at(from), "live_end_at": to.map(at), "exclude": false}));
    time["relationships"] = json!({"item": {"data": {"id": item, "type": "Item"}}, "plan_time": {"data": {"id": "901", "type": "PlanTime"}}});
    time
}

fn planning_center_answer(path: &str, service_type: &str) -> (u16, Value) {
    let path = path.split('?').next().unwrap_or("");
    let parts: Vec<&str> = path.trim_matches('/').split('/').collect();
    // Two hours off, but still today: after 22:00 UTC that would be tomorrow, and Relay would show no plan for today.
    let start = hours_from_now(2).min(jiff::Timestamp::now().strftime("%Y-%m-%dT23:59:00Z").to_string());
    let plan = resource("900", "Plan", json!({"title": "Mock Sunday", "series_title": "Testing", "dates": "Today", "short_dates": "Today", "sort_date": start, "service_time_count": 1}));
    let time = resource("901", "PlanTime", json!({"time_type": "service", "starts_at": start, "ends_at": hours_from_now(3), "name": "Service"}));
    let item = |id: &str, seq: u32, kind: &str, title: &str, length: u32| resource(id, "Item", json!({"title": title, "item_type": kind, "sequence": seq, "length": length, "service_position": "during", "description": ""}));
    let doc = match parts.as_slice() {
        ["services", "v2"] => json!({"data": resource("1", "Organization", json!({"name": "Mock Church", "time_zone": "UTC"}))}),
        ["services", "v2", "me"] => json!({"data": resource("2", "Person", json!({"first_name": "Mock", "last_name": "Operator", "full_name": "Mock Operator"}))}),
        ["services", "v2", "service_types"] => listing(vec![resource("100", "ServiceType", json!({"name": service_type}))]),
        ["services", "v2", "service_types", _, "plans"] => listing(vec![plan]),
        ["services", "v2", "service_types", _, "plans", _] => json!({"data": plan, "included": [time]}),
        ["services", "v2", "service_types", _, "plans", _, "plan_times"] => listing(vec![time]),
        // The song has run and the message is LIVE, for the crew chart and the timing report.
        ["services", "v2", "service_types", _, "plans", _, "items"] => {
            let mut song = item("2", 2, "song", "Great Song", 300);
            song["relationships"] = json!({"song": {"data": {"id": "20", "type": "Song"}}, "arrangement": {"data": {"id": "21", "type": "Arrangement"}}});
            let mut doc = listing(vec![item("1", 1, "header", "Worship", 0), song, item("3", 3, "item", "Message", 1800)]);
            doc["included"] = json!([item_time("32", "2", -10, Some(-4)), item_time("33", "3", -4, None)]);
            doc
        }
        ["services", "v2", "service_types", _, "plans", _, "live"] => json!({
            "data": {"id": "900", "type": "Live", "attributes": {}, "relationships": {"current_item_time": {"data": {"id": "33", "type": "ItemTime"}}}},
            "included": [item_time("33", "3", -4, None)]
        }),
        ["services", "v2", "service_types", _, "plan_note_categories"] => listing(vec![resource("30", "PlanNoteCategory", json!({"name": "Parking", "sequence": 1}))]),
        ["services", "v2", "service_types", _, "plans", _, "notes"] => {
            let mut note = resource("31", "PlanNote", json!({"category_name": "Parking", "content": "Band parks in lot B."}));
            note["relationships"] = json!({"plan_note_category": {"data": {"id": "30", "type": "PlanNoteCategory"}}});
            listing(vec![note])
        }
        ["services", "v2", "songs", _, "arrangements", _] => json!({"data": resource("21", "Arrangement", json!({
            "name": "Original", "chord_chart_key": "G", "lyrics": "A great song",
            "chord_chart": "VERSE 1\nG              C\nA great song for Sunday\n       D              G\nSung the whole way through"}))}),
        ["services", "v2", "service_types", _, "plans", _, "team_members"] => listing(vec![resource("3", "PlanPerson", json!({"name": "Pat Mock", "team_position_name": "Vocals", "status": "C"}))]),
        ["publishing", "v2", "channels"] => listing(vec![resource("200", "Channel", json!({"name": "Live", "activate_episode_times": true, "church_center_url": ""}))]),
        _ => listing(Vec::new()),
    };
    (200, doc)
}

pub async fn planning_center(ports: Ports, church: bool) -> Result<Vec<Device>, String> {
    let log = Log::default();
    let l = Arc::clone(&log);
    let service_type = Arc::new(Mutex::new("Sunday Morning".to_owned()));
    let named = Arc::clone(&service_type);
    let check_ins = Arc::new(Mutex::new(CheckIns::seeded()));
    let (asked, held) = (Arc::clone(&check_ins), Arc::clone(&check_ins));
    let link = http(ports.at(50), move |r, _| {
        if r.path.starts_with("/check-ins/") {
            return lock(&asked).answer(&r.method, &r.path);
        }
        note(&l, format!("{} {}", r.method, r.path));
        let full = if church { crate::church::planning_center(&r.path) } else { None };
        full.map_or_else(|| planning_center_answer(&r.path, &lock(&named)), |doc| (200, doc))
    })
    .await?;
    Ok(vec![Device::new("planning_center", "Planning Center", "Planning Center")
        .setup(&[("Application ID", "mock"), ("Secret", "mock")])
        .env("RELAY_FAKE_PLANNING_CENTER", &format!("http://127.0.0.1:{}", link.port))
        .link(link)
        .state(move || {
            let mut state = lock(&held).state();
            state["recent requests"] = json!(*lock(&log));
            state
        })
        .actions(
            &[
                Action::field("service_type", "Rename the service type", "name"),
                Action::field("add_event", "Add a Check-Ins event", "name"),
                Action::field("add_room", "Add a room", "name, or event / name"),
                Action::field("check_in", "Check someone in", "First Last, room (, volunteer)"),
                Action::field("check_out", "Check someone out", "First Last"),
                Action::field("remove_kid", "Remove a check-in", "First Last"),
                Action::field("remove_room", "Remove a room", "name"),
            ],
            move |action, value| {
                if action == "service_type" {
                    value.trim().clone_into(&mut lock(&service_type));
                    return Ok(());
                }
                lock(&check_ins).act(action, value)
            },
        )])
}

// --------------------------------------------------------------------------------------------------------------------- YouTube
#[derive(Default)]
struct Channel {
    live: bool,
    viewers: u32,
}

fn youtube_answer(channel: &Mutex<Channel>, path: &str) -> (u16, Value) {
    let c = lock(channel);
    let scopes = "https://www.googleapis.com/auth/youtube https://www.googleapis.com/auth/youtube.readonly https://www.googleapis.com/auth/youtube.force-ssl";
    let route = path.split('?').next().unwrap_or("");
    let broadcast = json!({"id": "mockLive001", "snippet": {"title": "Mock service"}, "status": {"lifeCycleStatus": "live", "privacyStatus": "public"}});
    let doc = match route {
        "/device/code" => json!({"device_code": "mock-device", "user_code": "MOCK-CODE", "verification_url": "https://example.invalid/device", "interval": 1, "expires_in": 600}),
        "/token" => json!({"access_token": "mock-access", "refresh_token": "mock-refresh", "expires_in": 3600, "scope": scopes, "token_type": "Bearer"}),
        "/revoke" => json!({}),
        "/youtube/v3/channels" => json!({"items": [{"id": "UCmock", "snippet": {"title": "Mock Church"}}]}),
        "/youtube/v3/liveBroadcasts" if path.contains("broadcastStatus=active") => json!({"items": if c.live { vec![broadcast] } else { Vec::new() }}),
        "/youtube/v3/videos" => json!({"items": [{"id": "mockLive001", "liveStreamingDetails": {"concurrentViewers": c.viewers.to_string()}}]}),
        _ => json!({"items": []}),
    };
    (200, doc)
}

pub async fn youtube(ports: Ports) -> Result<Vec<Device>, String> {
    let channel = Arc::new(Mutex::new(Channel { live: false, viewers: 42 }));
    let c = Arc::clone(&channel);
    let link = http(ports.at(51), move |r, _| youtube_answer(&c, &r.path)).await?;
    let see = Arc::clone(&channel);
    Ok(vec![Device::new("youtube", "YouTube", "YouTube")
        .setup(&[("Client ID", "mock"), ("Client secret", "mock"), ("Then", "press Connect; it signs in by itself")])
        .env("RELAY_FAKE_GOOGLE", &format!("http://127.0.0.1:{}", link.port))
        .link(link)
        .state(move || {
            let c = lock(&see);
            json!({"live": c.live, "viewers": c.viewers})
        })
        .actions(&[Action::button("live", "Go live / end"), Action::field("viewers", "Set viewers", "number")], move |action, value| {
            if action == "live" {
                let mut c = lock(&channel);
                c.live = !c.live;
            } else {
                lock(&channel).viewers = value.trim().parse().map_err(|_| "Type a number.".to_owned())?;
            }
            Ok(())
        })])
}
