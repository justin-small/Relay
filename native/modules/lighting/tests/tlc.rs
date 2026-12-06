#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! ShowXpress / TheLightingController (`tests/test_lighting_tlc.py` ported) against a fake Live API server on loopback: login and a wrong password, the list
//! (XML read safely), toggling and flash buttons, release, faders, pushed changes on the held connection, and failures. No real controller.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use relay_core::net::Net;
use relay_module_lighting::backend::{self, Backend, Cue, Program};
use relay_module_lighting::tlc::{button_id, parse_list, percent};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::broadcast;

mod fake;

const PASSWORD: &str = "sesame";

struct State {
    buttons: Vec<(String, bool)>,
    flash: Vec<String>,
    faders: BTreeMap<String, (String, i64)>,
    received: Vec<String>,
    logins: u32,
}

struct Server {
    port: u16,
    state: Mutex<State>,
    pushes: broadcast::Sender<String>,
    tasks: Mutex<Vec<tokio::task::JoinHandle<()>>>,
}

impl Server {
    async fn start() -> Arc<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let state = State {
            buttons: vec![("Walk-in".into(), false), ("Worship Wash".into(), true), ("Strobe".into(), false)],
            flash: vec!["Strobe".into()],
            faders: BTreeMap::from([("3".to_owned(), ("Master".to_owned(), -50))]),
            received: Vec::new(),
            logins: 0,
        };
        let s = Arc::new(Self { port, state: Mutex::new(state), pushes: broadcast::channel(16).0, tasks: Mutex::new(Vec::new()) });
        let me = Arc::clone(&s);
        let accept = tokio::spawn(async move {
            while let Ok((sock, _)) = listener.accept().await {
                let h = tokio::spawn(Arc::clone(&me).serve(sock));
                me.tasks.lock().unwrap().push(h);
            }
        });
        s.tasks.lock().unwrap().push(accept);
        s
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn received(&self) -> Vec<String> {
        self.lock().received.clone()
    }

    fn shut(&self) {
        for h in self.tasks.lock().unwrap().drain(..) {
            h.abort();
        }
    }

    fn xml(&self) -> String {
        let st = self.lock();
        let btns: String = st.buttons.iter().enumerate().map(|(i, (n, on))| format!("<button column=\"{i}\" line=\"0\" type=\"0\" flash=\"{}\" color=\"#ff0000\" pressed=\"{}\">{n}</button>", u8::from(st.flash.contains(n)), u8::from(*on))).collect();
        let bad = "<button column=\"9\" line=\"9\" type=\"0\" flash=\"0\" pressed=\"0\">Pipe|Name</button>";
        let f: String = st.faders.iter().map(|(i, v)| format!("<fader index=\"{i}\" value=\"{}\">{}</fader>", v.1, v.0)).collect();
        format!("<buttons><page name=\"Main &amp; Co\">{btns}{bad}</page>{f}</buttons>")
    }

    async fn serve(self: Arc<Self>, mut sock: tokio::net::TcpStream) {
        let mut pushes = self.pushes.subscribe();
        let (mut buf, mut logged) = (Vec::<u8>::new(), false);
        loop {
            while let Some(at) = buf.windows(2).position(|w| w == b"\r\n") {
                let line = String::from_utf8_lossy(&buf[..at]).into_owned();
                buf.drain(..at + 2);
                let parts: Vec<&str> = line.split('|').collect();
                let out: Option<String> = if parts[0] == "HELLO" {
                    if parts.len() == 3 && parts[2] == PASSWORD {
                        logged = true;
                        self.lock().logins += 1;
                        Some("HELLO\r\n".into())
                    } else {
                        Some("ERROR|BAD PASSWORD\r\n".into())
                    }
                } else if !logged {
                    Some("ERROR|NOT LOGGED\r\n".into())
                } else if parts[0] == "BUTTON_LIST" {
                    Some(format!("BUTTON_LIST|{}\r\n", self.xml()))
                } else {
                    let mut st = self.lock();
                    st.received.push(line.clone());
                    if parts[0] == "BUTTON_PRESS" || parts[0] == "BUTTON_RELEASE" {
                        if let Some(b) = st.buttons.iter_mut().find(|b| b.0 == parts[1]) {
                            b.1 = parts[0] == "BUTTON_PRESS";
                        }
                    } else if parts[0] == "FADER_CHANGE" {
                        if let Some(f) = st.faders.get_mut(parts[1]) {
                            f.1 = parts[2].parse().unwrap();
                        }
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
                    let Ok(p) = p else { continue };
                    if logged && sock.write_all(p.as_bytes()).await.is_err() { return; }
                }
                n = sock.read(&mut chunk) => match n {
                    Ok(0) | Err(_) => return,
                    Ok(n) => buf.extend_from_slice(&chunk[..n]),
                }
            }
        }
    }
}

fn open(port: u16, password: &str) -> Arc<dyn Backend> {
    let p = Program { id: "main".into(), host: "127.0.0.1".into(), port, password: password.into(), ..Program::default() };
    (backend::kind("thelightingcontroller").unwrap().open)(p, Net::unrouted(), fake::quick())
}

fn shown(c: &[Cue]) -> Vec<(String, String)> {
    c.iter().map(|c| (c.name.clone(), c.kind.to_owned())).collect()
}

fn b(name: &str, kind: &str) -> (String, String) {
    (name.to_owned(), kind.to_owned())
}

#[test]
fn the_list_is_read_safely() {
    let (btns, faders) = parse_list("<!DOCTYPE x [<!ENTITY e \"boom\">]><buttons><button pressed=\"1\">&e;&amp;A</button><button>\n</button><fader index=\"x\" value=\"1\">bad</fader></buttons>");
    assert_eq!(btns.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), ["&e;&A"], "an entity is not followed, an empty name is dropped");
    assert!(btns[0].pressed && faders.is_empty(), "a bad fader is dropped");
    let (btns, faders) = parse_list("<buttons><button flash='1' pressed=\"0\">One &#38; Two</button><button/><fader index=\"2\" value=\"-30.7\">Wash</fader><fader index=\"\" value=\"1\">no</fader><!-- <button>hidden</button> --></buttons>");
    assert_eq!(btns.iter().map(|x| (x.name.as_str(), x.flash, x.pressed)).collect::<Vec<_>>(), [("One & Two", true, false)], "single quotes, a character reference, an empty self-closed button, a comment");
    assert_eq!(faders.iter().map(|f| (f.index, f.value, f.name.as_str())).collect::<Vec<_>>(), [(2, -30, "Wash")], "a fraction is cut toward zero; a fader with no index is dropped");
    let (btns, _) = parse_list("<button>Pipe|Name</button><button>Line\nBreak</button><button>Fine</button>");
    assert_eq!(btns.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), ["Fine"], "a name that cannot be addressed is left out");
    let (btns, _) = parse_list(&format!("<button>{}</button>", "x".repeat(200_000)));
    assert!(btns.is_empty() || btns[0].name.len() <= 100_000, "no more than 100 KB is read");
    assert_eq!((percent(-100), percent(0), percent(50), percent(-50), percent(-250)), (0, 100, 100, 50, 0));
    let id = button_id("Walk-in");
    assert!(id.len() == 11 && id.starts_with('b') && id[1..].bytes().all(|c| c.is_ascii_hexdigit()), "an id is b and ten hex digits: {id}");
    assert_eq!(id, button_id("Walk-in"));
    assert_ne!(id, button_id("Walk-In"));
}

#[tokio::test]
async fn the_controller_end_to_end() {
    let server = Server::start().await;
    let c = open(server.port, PASSWORD);
    let ids: Vec<String> = ["Walk-in", "Worship Wash", "Strobe"].iter().map(|n| button_id(n)).collect();
    let k = backend::kind("thelightingcontroller").unwrap();
    assert_eq!((k.default_port, k.fields), (7348, &["host", "port", "password"][..]), "known by id");

    let cues = c.list_cues().await.unwrap();
    assert_eq!(shown(&cues), [b("Walk-in", "button"), b("Worship Wash", "button"), b("Strobe", "button"), b("Master", "slider")], "buttons then faders; an unaddressable name is left out");
    assert!(cues.iter().all(|c| c.id.len() <= 64 && c.id.replace('s', "").bytes().all(|b| b.is_ascii_alphanumeric())), "ids are short plain text");
    assert_eq!(cues[0].id, ids[0], "a button's id comes from its name");
    assert_eq!(c.state().await.unwrap(), BTreeMap::from([(ids[0].clone(), false), (ids[1].clone(), true), (ids[2].clone(), false)]), "state");
    assert_eq!(c.levels().await.unwrap(), BTreeMap::from([("s3".to_owned(), 50)]), "a fader's -100..0 is 0..100 percent");

    // -- press ----------------------------------------------------------------------------------------------------------------------
    server.lock().received.clear();
    for id in &ids {
        c.press(id).await.unwrap();
    }
    assert!(fake::until(3.0, || server.received().len() == 4).await, "{:?}", server.received());
    assert_eq!(server.received(), ["BUTTON_PRESS|Walk-in", "BUTTON_RELEASE|Worship Wash", "BUTTON_PRESS|Strobe", "BUTTON_RELEASE|Strobe"], "an off button is pressed, an on one released, a flash one pressed and let go");
    server.lock().received.clear();
    c.release(&ids[0]).await.unwrap();
    assert!(fake::until(3.0, || server.received() == ["BUTTON_RELEASE|Walk-in"]).await, "release: {:?}", server.received());
    assert!(c.press("s3").await.unwrap_err().0.contains("fader"), "a fader is not pressed");
    assert!(c.press("bdeadbeef00").await.unwrap_err().0.contains("no longer"), "a button that is gone is refused");

    // -- faders ---------------------------------------------------------------------------------------------------------------------
    server.lock().received.clear();
    c.set_level("s3", 100).await.unwrap();
    c.set_level("s3", 0).await.unwrap();
    assert!(fake::until(3.0, || server.received() == ["FADER_CHANGE|3|0", "FADER_CHANGE|3|-100"]).await, "percent becomes -100..0: {:?}", server.received());
    assert!(c.set_level(&ids[0], 5).await.unwrap_err().0.contains("fader"), "a button is not a fader");

    // -- the held connection follows pushes ---------------------------------------------------------------------------------------------
    {
        let mut st = server.lock();
        st.buttons[0].1 = false;
        st.buttons[1].1 = true;
    }
    c.state().await.unwrap();
    assert!(fake::until(3.0, || c.cached_state().is_some()).await, "live");
    let held = server.lock().logins;
    let _ = server.pushes.send("BUTTON_PRESS|Walk-in\r\nFADER_CHANGE|3|-20\r\n".into());
    assert!(fake::until(3.0, || c.cached_state().is_some_and(|s| s[&ids[0]])).await, "a pushed press reaches the copy");
    assert!(fake::until(3.0, || server.lock().logins == held).await);
    let levels = tokio::time::timeout(Duration::from_secs(2), c.levels()).await.unwrap().unwrap();
    assert_eq!(levels["s3"], 80, "a pushed fader move reaches the copy");
    let _ = server.pushes.send("BUTTON_RELEASE|Walk-in\r\n".into());
    assert!(fake::until(3.0, || c.cached_state().is_some_and(|s| !s[&ids[0]])).await, "a pushed release too");
    server.lock().buttons[2].1 = true;
    let _ = server.pushes.send("INTERFACE_CHANGE\r\n".into());
    assert!(fake::until(3.0, || c.cached_state().is_some_and(|s| s[&ids[2]])).await, "an interface change re-reads the list");
    server.lock().buttons[2].1 = false;
    assert!(fake::until(3.0, || c.cached_state().is_some_and(|s| !s[&ids[2]])).await, "quiet makes it re-read on its own");
    c.close().await;
    c.close().await;
    assert!(c.cached_state().is_none(), "close stops it");

    // -- the test ---------------------------------------------------------------------------------------------------------------------
    let r = c.test().await;
    assert!(r["ok"] == true && r["detail"].as_str().unwrap().contains("3 buttons and 1 fader"), "ok, counts: {r}");

    // -- failures ---------------------------------------------------------------------------------------------------------------------
    let bad = open(server.port, "wrong");
    let r = bad.test().await;
    assert!(r["ok"] == false && r["detail"].as_str().unwrap().contains("password"), "a wrong password says so: {r}");
    assert!(bad.press(&ids[0]).await.unwrap_err().0.contains("password"), "so does a press");
    let none = (backend::kind("thelightingcontroller").unwrap().open)(Program { id: "main".into(), ..Program::default() }, Net::unrouted(), fake::quick());
    let r = none.test().await;
    assert!(r["ok"] == false && r["detail"].as_str().unwrap().contains("address"), "no host: {r}");
    server.shut();
    tokio::time::sleep(Duration::from_millis(50)).await; // allow-sleep: the listener closes with its task
    let r = c.test().await;
    assert!(r["ok"] == false && r["detail"].as_str().unwrap().contains("Could not reach"), "not reachable is a sentence: {r}");
    assert!(c.press(&ids[0]).await.is_err(), "a press fails with one");
}

#[tokio::test]
async fn the_held_connection_waits_longer_after_each_failure_and_comes_back() {
    let server = Server::start().await;
    let c = open(server.port, PASSWORD);
    c.state().await.unwrap();
    assert!(fake::until(3.0, || c.cached_state().is_some()).await);
    let before = server.lock().logins;
    for h in server.tasks.lock().unwrap().drain(1..) {
        h.abort(); // every held connection drops, the listener stays
    }
    assert!(fake::until(3.0, || c.cached_state().is_none()).await, "the copy is not trusted once the link breaks");
    assert!(fake::until(5.0, || c.cached_state().is_some() && server.lock().logins > before).await, "it logs in again by itself");
    c.close().await;
    server.shut();
}

#[test]
fn attributes_and_references_are_read_exactly() {
    let (b, _) = parse_list("<button pressed=1 flash=\"1\" color = '#fff'>A &lt; B &gt; C &quot;D&quot; &apos;E&apos; F&nbsp;G &#x41;&#66; &bogus; &amp</button>");
    assert_eq!(b.len(), 1);
    assert_eq!(b[0].name, "A < B > C \"D\" 'E' F\u{a0}G AB &bogus; &amp", "every reference the list may carry");
    assert!(b[0].pressed && b[0].flash, "unquoted and quoted values, spaces around =");
    let (b, _) = parse_list("<button pressed=\"0\" flash=\"0\">N</button><button pressed=\"1\">M</button>");
    assert_eq!((b[0].pressed, b[0].flash, b[1].pressed, b[1].flash), (false, false, true, false));
    let (b, _) = parse_list("<BUTTON PRESSED=\"1\">Up</BUTTON>");
    assert_eq!((b.len(), b[0].pressed), (1, true), "tag and attribute names are case-blind");
    let (b, _) = parse_list("<button\tpressed=\"1\"\n flash=\"1\">T</button>");
    assert_eq!((b[0].pressed, b[0].flash), (true, true), "any whitespace separates attributes");
    let (_, f) = parse_list("<fader value=\"5\" index=\"7\">X</fader><fader index=\" 8 \" value=\"\">Y</fader><fader index=\"9\">Z</fader><fader index=\"1\" value=\"inf\">W</fader>");
    assert_eq!(f.iter().map(|x| (x.index, x.value)).collect::<Vec<_>>(), [(7, 5), (8, 0), (9, 0)], "a blank value is 0, an infinite one drops the fader");
    let (b, _) = parse_list("<button>one<b>two</b>three</button>");
    assert_eq!(b[0].name, "onetwothree", "text inside nested tags is the name");
    let (b, _) = parse_list("<button>a < b</button>");
    assert_eq!(b[0].name, "a < b", "a bare < is text");
}

#[tokio::test]
async fn a_press_checks_the_whole_cue_id() {
    let server = Server::start().await;
    let c = open(server.port, PASSWORD);
    // "s" followed by anything but digits is not a fader, so it is looked up as a button that is not there.
    assert!(c.press("sx").await.unwrap_err().0.contains("no longer"));
    assert!(c.press("s").await.unwrap_err().0.contains("no longer"));
    assert!(c.set_level("s", 5).await.unwrap_err().0.contains("not a fader"));
    assert!(c.set_level("sx", 5).await.unwrap_err().0.contains("not a fader"));
    assert!(c.set_level("s3x", 5).await.unwrap_err().0.contains("not a fader"));
    server.shut();
}
