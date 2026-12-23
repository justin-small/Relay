#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! The QLC+ program (`tests/test_lighting_qlcplus.py` ported) against a fake QLC+ web API server on loopback: listing buttons and sliders, state, a press,
//! levels, functions, a held connection that follows pushes, the connection test, and failures. No real QLC+.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use relay_core::net::Net;
use relay_module_lighting::backend::{self, Backend, Program};
use tokio::net::TcpListener;
use tokio::sync::broadcast;
use tokio_tungstenite::tungstenite::Message;

mod fake;

struct State {
    /// id to (name, kind, status)
    widgets: Vec<(String, String, String)>,
    functions: BTreeMap<String, (String, String)>,
    received: Vec<String>,
    connections: u32,
}

struct Server {
    port: u16,
    state: Mutex<State>,
    pushes: broadcast::Sender<String>,
    accept: Mutex<Option<tokio::task::JoinHandle<()>>>,
    live: Mutex<Vec<tokio::task::JoinHandle<()>>>,
}

impl Server {
    async fn start() -> Arc<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let w = |a: &str, b: &str, c: &str| (a.to_owned(), b.to_owned(), c.to_owned());
        let state = State {
            widgets: vec![w("1", "Walk-in", "0"), w("2", "Worship", "255"), w("3", "Title", "0"), w("4", "House", "128")]
                .into_iter()
                .enumerate()
                .map(|(i, (id, name, status))| (id, format!("{name}|{}", ["Button", "Button", "Label", "Slider"][i]), status))
                .collect(),
            functions: BTreeMap::from([("7".to_owned(), ("Chase".to_owned(), "Stopped".to_owned())), ("8".to_owned(), ("Wash".to_owned(), "Running".to_owned()))]),
            received: Vec::new(),
            connections: 0,
        };
        let s = Arc::new(Self { port, state: Mutex::new(state), pushes: broadcast::channel(16).0, accept: Mutex::new(None), live: Mutex::new(Vec::new()) });
        let me = Arc::clone(&s);
        *s.accept.lock().unwrap() = Some(tokio::spawn(async move {
            while let Ok((sock, _)) = listener.accept().await {
                let h = tokio::spawn(Arc::clone(&me).serve(sock));
                me.live.lock().unwrap().push(h);
            }
        }));
        s
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn received(&self) -> Vec<String> {
        self.lock().received.clone()
    }

    /// Stop listening and drop every connection.
    fn shut(&self) {
        if let Some(a) = self.accept.lock().unwrap().take() {
            a.abort();
        }
        for h in self.live.lock().unwrap().drain(..) {
            h.abort();
        }
    }

    async fn serve(self: Arc<Self>, sock: tokio::net::TcpStream) {
        let Ok(mut ws) = tokio_tungstenite::accept_async(sock).await else { return };
        self.lock().connections += 1;
        let mut pushes = self.pushes.subscribe();
        loop {
            tokio::select! {
                p = pushes.recv() => {
                    let Ok(p) = p else { continue };
                    if ws.send(Message::text(p)).await.is_err() { return; }
                }
                m = ws.next() => {
                    let Some(Ok(Message::Text(t))) = m else { return };
                    let msg = t.as_str().to_owned();
                    let parts: Vec<&str> = msg.split('|').collect();
                    if parts[0] != "QLC+API" {
                        self.lock().received.push(msg.clone());
                        continue;
                    }
                    let reply = {
                        let mut st = self.lock();
                        match parts[1] {
                            "getFunctionsList" => Some(format!("QLC+API|getFunctionsList|{}", st.functions.iter().map(|(i, f)| format!("{i}|{}", f.0)).collect::<Vec<_>>().join("|"))),
                            "getFunctionStatus" => Some(format!("QLC+API|getFunctionStatus|{}", st.functions[parts[2]].1)),
                            "setFunctionStatus" => {
                                let run = if parts[3] == "1" { "Running" } else { "Stopped" };
                                run.clone_into(&mut st.functions.get_mut(parts[2]).unwrap().1);
                                st.received.push(msg.clone());
                                let _ = self.pushes.send(format!("FUNCTION|{}|{run}", parts[2]));
                                None
                            }
                            "getWidgetSubIdList" => Some("QLC+API|getWidgetSubIdList|0|Color 1".to_owned()),
                            "getWidgetsList" => Some(format!("QLC+API|getWidgetsList|{}", st.widgets.iter().map(|(i, w, _)| format!("{i}|{}", w.split('|').next().unwrap())).collect::<Vec<_>>().join("|"))),
                            "getWidgetType" => Some(format!("QLC+API|getWidgetType|{}|{}", parts[2], st.widgets.iter().find(|w| w.0 == parts[2]).unwrap().1.split('|').nth(1).unwrap())),
                            "getWidgetStatus" => Some(format!("QLC+API|getWidgetStatus|{}|{}", parts[2], st.widgets.iter().find(|w| w.0 == parts[2]).unwrap().2)),
                            _ => None,
                        }
                    };
                    if let Some(r) = reply {
                        if ws.send(Message::text(r)).await.is_err() { return; }
                    }
                }
            }
        }
    }
}

fn open(port: u16, functions: bool) -> Arc<dyn Backend> {
    let p = Program { id: "main".into(), host: "127.0.0.1".into(), port, functions, ..Program::default() };
    (backend::kind("qlcplus").unwrap().open)(p, Net::unrouted(), fake::quick())
}

fn cues(c: Vec<backend::Cue>) -> Vec<(String, String, String)> {
    c.into_iter().map(|c| (c.id, c.name, c.kind.to_owned())).collect()
}

fn t(a: &str, b: &str, c: &str) -> (String, String, String) {
    (a.to_owned(), b.to_owned(), c.to_owned())
}

#[tokio::test]
async fn qlcplus_end_to_end() {
    let server = Server::start().await;
    let b = open(server.port, false);
    let k = backend::kind("qlcplus").unwrap();
    assert_eq!((k.id, k.default_port, k.fields), ("qlcplus", 9999, &["host", "port", "functions"][..]), "known by id");

    assert_eq!(cues(b.list_cues().await.unwrap()), [
        t("1", "Walk-in", "button"),
        t("2", "Worship", "button"),
        t("s4", "House", "slider"),
        t("gm", "Grand master", "slider"),
        t("gm.off", "Grand master off (blackout)", "button"),
        t("gm.full", "Grand master full", "button"),
        t("stop.all", "Stop all functions", "button"),
    ], "labels are left out, a slider is marked");
    assert_eq!(b.state().await.unwrap(), BTreeMap::from([("1".to_owned(), false), ("2".to_owned(), true)]), "255 is on");
    assert_eq!(b.levels().await.unwrap(), BTreeMap::from([("gm".to_owned(), 100), ("s4".to_owned(), 50)]), "a slider reads as a percent");

    // -- press ----------------------------------------------------------------------------------------------------------------------
    server.lock().received.clear();
    b.press("1").await.unwrap();
    assert!(fake::until(3.0, || server.received() == ["1|255"]).await, "one id|255 message: {:?}", server.received());
    assert!(b.press("1|0;x").await.is_err(), "a bad id is refused");
    assert_eq!(server.received().len(), 1, "still one message");
    b.release("1").await.unwrap();
    assert!(fake::until(3.0, || server.received() == ["1|255", "1|0"]).await, "release lets go: {:?}", server.received());
    assert!(b.release("s4").await.is_err(), "only a button is released");

    // -- levels ---------------------------------------------------------------------------------------------------------------------
    server.lock().received.clear();
    b.set_level("s4", 100).await.unwrap();
    b.set_level("s4", 0).await.unwrap();
    assert!(fake::until(3.0, || server.received() == ["4|255", "4|0"]).await, "percent becomes 0 to 255: {:?}", server.received());
    assert!(b.set_level("1", 50).await.is_err(), "a button is not a slider");
    assert!(b.press("s4").await.unwrap_err().0.contains("slider"), "a slider is not pressed");
    b.set_level("s4", 50).await.unwrap();
    assert!(fake::until(3.0, || server.received().last().is_some_and(|m| m == "4|128")).await, "half is 128, rounded as Python rounds");

    // -- functions ------------------------------------------------------------------------------------------------------------------
    assert!(b.list_cues().await.unwrap().iter().all(|c| c.kind != "function"), "off by default");
    let f = open(server.port, true);
    let fns: Vec<(String, String)> = f.list_cues().await.unwrap().into_iter().filter(|c| c.kind == "function").map(|c| (c.id, c.name)).collect();
    assert_eq!(fns, [("f7".to_owned(), "Chase".to_owned()), ("f8".to_owned(), "Wash".to_owned())], "listed when the setting is on");
    let state: BTreeMap<String, bool> = f.state().await.unwrap().into_iter().filter(|(k, _)| k.starts_with('f')).collect();
    assert_eq!(state, BTreeMap::from([("f7".to_owned(), false), ("f8".to_owned(), true)]), "their state is read");
    server.lock().received.clear();
    f.press("f7").await.unwrap();
    f.press("f8").await.unwrap();
    assert!(fake::until(3.0, || server.received() == ["QLC+API|setFunctionStatus|7|1", "QLC+API|setFunctionStatus|8|0"]).await, "a function toggles: {:?}", server.received());

    server.lock().received.clear();
    f.press("stop.all").await.unwrap();
    assert!(fake::until(3.0, || server.received() == ["QLC+API|setFunctionStatus|7|0"]).await, "only what runs is stopped: {:?}", server.received());

    // -- live state follows a push ----------------------------------------------------------------------------------------------------
    assert!(fake::until(3.0, || f.cached_state().is_some()).await, "the held connection is current");
    let held = server.lock().connections;
    server.lock().functions.get_mut("7").unwrap().1 = "Stopped".into();
    let _ = server.pushes.send("FUNCTION|7|Stopped".into());
    assert!(fake::until(3.0, || f.cached_state().is_some_and(|s| !s["f7"])).await, "the copy changed: {:?}", f.cached_state());
    assert_eq!(server.lock().connections, held, "without a new connection");
    server.lock().widgets.push(("5".to_owned(), "Added|Button".to_owned(), "0".to_owned()));
    let mut found = false;
    for _ in 0..100 {
        found = f.list_cues().await.unwrap().iter().any(|c| c.name == "Added");
        if found {
            break;
        }
        tokio::time::sleep(Duration::from_millis(30)).await; // allow-sleep: waiting for the slow rescan
    }
    assert!(found, "a new widget is found on the held connection");
    assert_eq!(server.lock().connections, held, "still without a new connection");
    server.lock().widgets.pop();
    f.close().await;
    f.close().await;
    assert!(f.cached_state().is_none(), "close stops the held connection");

    // -- the test ---------------------------------------------------------------------------------------------------------------------
    let r = b.test().await;
    assert!(r["ok"] == true && r["detail"].as_str().unwrap().contains("2 buttons, 1 slider"), "ok, counts buttons and sliders: {r}");
    let r = f.test().await;
    assert!(r["detail"].as_str().unwrap().contains("2 buttons, 1 slider, 2 functions"), "functions are counted when asked for: {r}");

    // -- failures ---------------------------------------------------------------------------------------------------------------------
    server.shut();
    tokio::time::sleep(Duration::from_millis(50)).await; // allow-sleep: the listener closes with its task
    let r = b.test().await;
    assert!(r["ok"] == false && r["detail"].as_str().unwrap().contains("Could not reach QLC+"), "not reachable is a sentence: {r}");
    assert!(b.press("1").await.unwrap_err().0.contains("Could not reach QLC+"), "press fails with a sentence");
    assert!(b.list_cues().await.is_err());
    let none = (backend::kind("qlcplus").unwrap().open)(Program { id: "main".into(), ..Program::default() }, Net::unrouted(), fake::quick());
    let r = none.test().await;
    assert!(r["ok"] == false && r["detail"].as_str().unwrap().contains("address"), "no host: {r}");
    b.close().await;
}

/// Every other widget QLC+'s web API can drive, and the grand master.
#[tokio::test]
async fn the_other_widgets_and_the_grand_master() {
    let server = Server::start().await;
    let w = |id: &str, name: &str, kind: &str, status: &str| (id.to_owned(), format!("{name}|{kind}"), status.to_owned());
    server.lock().widgets = vec![w("1", "Sermon", "Cue list", "PLAY|2"), w("2", "Page", "Solo frame", "0"), w("3", "Beat", "Audio Triggers", "0"), w("4", "Timer", "Clock", "0"), w("5", "Rain", "Animation", "255")];
    let b = open(server.port, false);
    let ids: Vec<String> = b.list_cues().await.unwrap().into_iter().map(|c| c.id).collect();
    assert_eq!(
        ids,
        ["1.play", "1.next", "1.prev", "1.stop", "2.next-page", "2.prev-page", "2.enable", "2.disable", "3.on", "3.off", "4.start", "4.reset", "m5", "5.c0", "gm", "gm.off", "gm.full", "stop.all"]
    );
    assert_eq!(b.state().await.unwrap(), BTreeMap::from([("1.play".to_owned(), true)]), "a running cue list is lit");

    server.lock().received.clear();
    for id in ids.iter().take(12) {
        b.press(id).await.unwrap();
    }
    b.press("5.c0").await.unwrap();
    b.set_level("m5", 100).await.unwrap();
    b.set_level("gm", 50).await.unwrap();
    b.press("gm.off").await.unwrap();
    let sent = [
        "1|PLAY", "1|NEXT", "1|PREV", "1|STOP", "2|NEXT_PG", "2|PREV_PG", "2|FRAME_DISABLE|1", "2|FRAME_DISABLE|0", "3|255", "3|0", "4|S", "4|R", "5|MATRIX_PUSHBUTTON|0",
        "5|MATRIX_SLIDER_CHANGE|255", "GM_VALUE|128", "GM_VALUE|0",
    ];
    assert!(fake::until(3.0, || server.received() == sent).await, "each action is one message: {:?}", server.received());
    assert_eq!(b.levels().await.unwrap().get("gm"), Some(&0), "the grand master shows what Relay last sent");
    assert!(b.press("gm").await.is_err() && b.press("m5").await.is_err() && b.set_level("1.play", 10).await.is_err());
    b.close().await;
    server.shut();
}

#[tokio::test]
async fn the_held_connection_comes_back_after_a_drop() {
    let server = Server::start().await;
    let f = open(server.port, true);
    f.state().await.unwrap();
    assert!(fake::until(3.0, || f.cached_state().is_some()).await);
    let before = server.lock().connections;
    for h in server.live.lock().unwrap().drain(..) {
        h.abort(); // every held connection drops
    }
    assert!(fake::until(3.0, || f.cached_state().is_none()).await, "the copy is no longer trusted once the link breaks");
    assert!(fake::until(5.0, || f.cached_state().is_some() && server.lock().connections > before).await, "it reconnects by itself");
    f.close().await;
    server.shut();
}
