//! PTZ: one set of presets and moves whatever the camera speaks (ONVIF, VISCA over IP or NDI), and the tally interlock that keeps a camera
//! on Program from being moved by accident.

use std::sync::Arc;
use std::time::Duration;

use relay_core::caps::{PtzCameras, PtzMove, TallyCap, PTZ_NDI, TALLY};
use relay_core::net::{resolve_v4, Net, UdpOptions};
use relay_core::text::same_name;
use serde_json::{json, Value};

use crate::forward::TRAFFIC;
use crate::service::Service;
use crate::settings::{self, Camera, Preset};
use crate::{onvif, KEY};

const VISCA_PORT: u16 = 52381;
const ANSWER: Duration = Duration::from_secs(1);
/// A move nobody stops (the page closed mid-press) ends by itself; the page sends a held move again before then.
const LONGEST_MOVE: Duration = Duration::from_secs(5);
/// A lost stop leaves a camera moving, so it is sent this often.
const STOP_TRIES: u8 = 3;

pub const NO_PTZ: &str = "That camera has no PTZ control set up.";
pub const ON_PROGRAM: &str = "That camera is on Program, so it was not moved.";
pub const MOVED_ON_PROGRAM: &str = "That camera is on Program.";
pub const TALLY_UNKNOWN: &str = "Relay does not know whether that camera is on Program.";
const NO_CAMERA: &str = "That camera is not on the list.";
const NO_PRESET: &str = "That camera has no preset of that name.";
const NOT_TAKEN: &str = "The camera did not take the command.";

/// Whether a move may go ahead. `Ok(Some(..))` is a warning to show with it.
///
/// # Errors
/// The camera is on Program, blocking is on and nobody overrode it.
pub fn gate(interlock: &str, on_program: bool, force: bool) -> Result<Option<&'static str>, &'static str> {
    match (on_program, interlock) {
        (false, _) | (true, "off") => Ok(None),
        (true, "warn") => Ok(Some(MOVED_ON_PROGRAM)),
        (true, _) if force => Ok(Some(MOVED_ON_PROGRAM)),
        (true, _) => Err(ON_PROGRAM),
    }
}

/// `"Stage Left / Wide"` (or `Stage Left/Wide`) as camera and preset.
pub fn split(value: &str) -> Option<(&str, &str)> {
    let (camera, preset) = value.rsplit_once('/')?;
    let (camera, preset) = (camera.trim(), preset.trim());
    (!camera.is_empty() && !preset.is_empty()).then_some((camera, preset))
}

/// The preset called `name`, or with that number; `#3` is only ever number 3.
pub fn find<'a>(presets: &'a [Preset], name: &str) -> Option<&'a Preset> {
    let numbered = |n: &str| n.parse().ok().and_then(|n: u8| presets.iter().find(|p| p.number == n));
    match name.strip_prefix('#') {
        Some(n) => numbered(n),
        None => presets.iter().find(|p| same_name(&p.name, name)).or_else(|| numbered(name)),
    }
}

/// The VISCA command bytes of a move (camera address 1).
pub fn visca(command: PtzMove) -> Vec<Vec<u8>> {
    fn direction(speed: f32, forward: u8, back: u8) -> u8 {
        if speed > 0.0 {
            forward
        } else if speed < 0.0 {
            back
        } else {
            3
        }
    }
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "clamped to the speed range first")]
    fn scaled(speed: f32, top: f32) -> u8 {
        (speed.abs().min(1.0) * top).round().max(1.0) as u8
    }
    match command {
        PtzMove::Recall(n) => vec![vec![0x81, 0x01, 0x04, 0x3F, 0x02, n.min(127), 0xFF]],
        PtzMove::Store(n) => vec![vec![0x81, 0x01, 0x04, 0x3F, 0x01, n.min(127), 0xFF]],
        PtzMove::Drive { pan, tilt, zoom } => {
            let zoom_byte = if zoom > 0.0 {
                0x20 | scaled(zoom, 7.0)
            } else if zoom < 0.0 {
                0x30 | scaled(zoom, 7.0)
            } else {
                0
            };
            vec![
                vec![0x81, 0x01, 0x06, 0x01, scaled(pan, 24.0), scaled(tilt, 20.0), direction(pan, 2, 1), direction(tilt, 1, 2), 0xFF],
                vec![0x81, 0x01, 0x04, 0x07, zoom_byte, 0xFF],
            ]
        }
    }
}

/// A VISCA-over-IP packet: type, length, sequence number, payload.
pub fn packet(kind: u16, sequence: u32, payload: &[u8]) -> Vec<u8> {
    let length = u16::try_from(payload.len()).unwrap_or(0);
    [&kind.to_be_bytes()[..], &length.to_be_bytes(), &sequence.to_be_bytes(), payload].concat()
}

/// `host` or `host:port`, the port defaulting to VISCA's.
fn visca_address(text: &str) -> Option<(&str, u16)> {
    match text.rsplit_once(':') {
        Some((host, port)) => Some((host, port.parse().ok()?)),
        None => (!text.is_empty()).then_some((text, VISCA_PORT)),
    }
}

/// Send a move to a VISCA-over-IP camera at `host[:port]` and wait for it to take each command.
///
/// # Errors
/// A fixed sentence.
pub async fn send_visca(net: &Net, address: &str, command: PtzMove) -> Result<(), &'static str> {
    const SILENT: &str = "The camera did not answer.";
    let (host, port) = visca_address(address).ok_or(NOT_TAKEN)?;
    let target = resolve_v4(host, port).await.map_err(|_| SILENT)?;
    let socket = net.udp(TRAFFIC, &UdpOptions::default()).map_err(|_| SILENT)?;
    let mut buffer = [0u8; 64];
    for (sequence, payload) in (1u32..).zip(visca(command)) {
        // Sony cameras drop a sequence they have seen, so each command resets the count first.
        socket.send_to(&packet(0x0200, 0, &[0x01]), target).await.map_err(|_| SILENT)?;
        socket.send_to(&packet(0x0100, sequence, &payload), target).await.map_err(|_| SILENT)?;
        let deadline = tokio::time::Instant::now() + ANSWER;
        loop {
            let Ok(Ok((n, _))) = tokio::time::timeout_at(deadline, socket.recv_from(&mut buffer)).await else { return Err(SILENT) };
            // A command gets an ACK and then a completion, so one may still be on its way when the next is sent: it carries the
            // old number. A camera that numbers nothing sends zero.
            if buffer.get(4..8).is_some_and(|s| s != sequence.to_be_bytes() && s != [0; 4]) {
                continue;
            }
            // `90 4y`/`90 5y` accept, `90 6y` refuses; the reset's own reply is shorter.
            match buffer.get(8..n).and_then(|p| p.get(1)).map(|b| b >> 4) {
                Some(4 | 5) => break,
                Some(6) => return Err(NOT_TAKEN),
                _ => {}
            }
        }
    }
    Ok(())
}

/// The camera's ONVIF device service: as typed, or the usual place on the video's host.
fn onvif_address(camera: &Camera) -> Option<String> {
    if !camera.ptz.address.is_empty() {
        return Some(camera.ptz.address.clone());
    }
    let url = url::Url::parse(&camera.url).ok()?;
    Some(format!("http://{}/onvif/device_service", url.host_str()?))
}

/// Why a move did not happen, and whether an override would let it.
#[derive(Debug)]
pub struct Refused {
    pub why: &'static str,
    pub program: bool,
}

impl From<&'static str> for Refused {
    fn from(why: &'static str) -> Self {
        Self { why, program: false }
    }
}

/// Whether the camera is on Program. `None` when it has a tally number that no switcher is reporting.
fn on_program(service: &Service, camera: &Camera) -> Option<bool> {
    if camera.tally <= 0 {
        return Some(false);
    }
    let listed = service.host.using::<TallyCap>(TALLY).map_or_default(|t| t.0.cameras());
    let mut mine = listed.iter().filter(|t| t["n"].as_i64() == Some(camera.tally)).peekable();
    mine.peek()?;
    Some(mine.any(|t| t["program"] == true))
}

/// The interlock's answer for this camera now. A tally that is not known lets the move through with a warning.
fn check(service: &Service, camera: &Camera, force: bool) -> Result<Option<&'static str>, Refused> {
    let interlock = camera.ptz.interlock.as_str();
    match on_program(service, camera) {
        None => Ok((interlock != "off").then_some(TALLY_UNKNOWN)),
        Some(program) => gate(interlock, program, force).map_err(|why| Refused { why, program: true }),
    }
}

fn camera(service: &Service, id: &str) -> Result<Camera, &'static str> {
    let camera = service.cameras().into_iter().find(|c| c.id == id).ok_or(NO_CAMERA)?;
    if camera.ptz.kind.is_empty() {
        return Err(NO_PTZ);
    }
    Ok(camera)
}

/// Send to the camera, whatever it speaks. `token` is ONVIF's name for a preset; a `Store` answers the new one.
async fn send(service: &Service, camera: &Camera, command: PtzMove, token: &str) -> Result<String, &'static str> {
    let net = service.host.net();
    match camera.ptz.kind.as_str() {
        "visca" => {
            let address = if camera.ptz.address.is_empty() {
                url::Url::parse(&camera.url).ok().and_then(|u| u.host_str().map(str::to_owned)).ok_or(NO_PTZ)?
            } else {
                camera.ptz.address.clone()
            };
            send_visca(net, &address, command).await.map(|()| String::new())
        }
        "onvif" => {
            let device = onvif_address(camera).ok_or(NO_PTZ)?;
            let password = service.password_of(&camera.id);
            onvif::ptz(net, &device, &camera.username, &password, command, token).await
        }
        _ => {
            let ndi = service.host.using::<PtzCameras>(PTZ_NDI).ok_or("Switch the NDI module on to move NDI cameras.")?;
            if (ndi.send)(camera.ptz.address.clone(), command).await {
                Ok(String::new())
            } else {
                Err(NOT_TAKEN)
            }
        }
    }
}

/// Go to a saved preset.
///
/// # Errors
/// See [`Refused`].
pub async fn recall(service: &Service, id: &str, preset: &str, force: bool) -> Result<Option<&'static str>, Refused> {
    let camera = camera(service, id)?;
    let preset = find(&camera.ptz.presets, preset).ok_or(NO_PRESET)?;
    let warning = check(service, &camera, force)?;
    let lane = service.lane(id);
    let mut moves = lane.lock().await;
    send(service, &camera, PtzMove::Recall(preset.number), &preset.token).await?;
    // A move's automatic stop must not cut the recall short.
    *moves += 1;
    Ok(warning)
}

/// Send a stop until the camera takes it.
async fn halt(service: &Service, camera: &Camera) -> Result<(), &'static str> {
    let still = PtzMove::Drive { pan: 0.0, tilt: 0.0, zoom: 0.0 };
    let mut done = send(service, camera, still, "").await;
    for _ in 1..STOP_TRIES {
        if done.is_ok() {
            break;
        }
        done = send(service, camera, still, "").await;
    }
    done.map(|_| ())
}

/// Move while a button is held. All zero stops, which is never held back. One camera is sent to in the order asked.
///
/// # Errors
/// See [`Refused`].
pub async fn drive(service: &Arc<Service>, id: &str, pan: f32, tilt: f32, zoom: f32, force: bool) -> Result<Option<&'static str>, Refused> {
    let camera = camera(service, id)?;
    let speed = |v: f32| if v.is_finite() { v.clamp(-1.0, 1.0) } else { 0.0 };
    let (pan, tilt, zoom) = (speed(pan), speed(tilt), speed(zoom));
    let still = pan == 0.0 && tilt == 0.0 && zoom == 0.0;
    let warning = if still { None } else { check(service, &camera, force)? };
    let lane = service.lane(id);
    let mut moves = lane.lock().await;
    if still {
        halt(service, &camera).await?;
        // Only a stop the camera took retires the automatic one.
        *moves += 1;
        return Ok(warning);
    }
    *moves += 1;
    let generation = *moves;
    let sent = send(service, &camera, PtzMove::Drive { pan, tilt, zoom }, "").await;
    drop(moves);
    // Even a move that failed may have reached the camera in part.
    let service = Arc::clone(service);
    tokio::spawn(async move {
        tokio::time::sleep(LONGEST_MOVE).await;
        let moves = lane.lock().await;
        if *moves == generation {
            let _ = halt(&service, &camera).await;
        }
    });
    sent?;
    Ok(warning)
}

fn keep(service: &Service, id: &str, presets: &[Preset]) -> Result<(), &'static str> {
    let presets = presets.iter().map(|p| json!({"number": p.number, "name": p.name, "token": p.token})).collect::<Value>();
    // One step, so a camera added or changed meanwhile is not undone.
    let change = |saved: &mut Value| {
        let entry = saved["cameras"].as_array_mut().and_then(|all| all.iter_mut().find(|c| c["id"] == id)).ok_or(NO_CAMERA)?;
        entry["presets"] = presets;
        *saved = settings::clean(saved);
        Ok(())
    };
    service.host.update_settings(KEY, change).map_err(|_| "The settings could not be saved.")?
}

/// Save where the camera points now as preset `number`.
///
/// # Errors
/// A fixed sentence.
pub async fn store(service: &Service, id: &str, number: u8, name: &str) -> Result<(), &'static str> {
    if !(1..=settings::MAX_PRESET).contains(&number) {
        return Err("Preset numbers run from 1 to 99.");
    }
    let camera = camera(service, id)?;
    let mut presets = camera.ptz.presets.clone();
    let old = presets.iter().position(|p| p.number == number).map(|i| presets.remove(i));
    if presets.len() >= settings::MAX_PRESETS {
        return Err("That camera's preset list is full.");
    }
    let token = {
        let lane = service.lane(id);
        let _ordered = lane.lock().await;
        send(service, &camera, PtzMove::Store(number), old.as_ref().map_or("", |p| &p.token)).await?
    };
    let name = if name.trim().is_empty() { old.map_or_else(|| format!("Preset {number}"), |p| p.name) } else { name.trim().to_owned() };
    presets.push(Preset { number, name, token });
    presets.sort_by_key(|p| p.number);
    keep(service, id, &presets)
}

/// Take a preset off Relay's list (the camera keeps the position).
///
/// # Errors
/// A fixed sentence.
pub fn forget(service: &Service, id: &str, number: u8) -> Result<(), &'static str> {
    let mut presets = camera(service, id)?.ptz.presets;
    presets.retain(|p| p.number != number);
    keep(service, id, &presets)
}

/// Add the presets an ONVIF camera already has.
///
/// # Errors
/// A fixed sentence.
pub async fn import(service: &Service, id: &str) -> Result<(), &'static str> {
    let camera = camera(service, id)?;
    if camera.ptz.kind != "onvif" {
        return Err("Only an ONVIF camera can list its presets.");
    }
    let device = onvif_address(&camera).ok_or(NO_PTZ)?;
    let found = onvif::presets(service.host.net(), &device, &camera.username, &service.password_of(id)).await?;
    let mut presets = camera.ptz.presets.clone();
    for (token, name) in found {
        let free = (1..=settings::MAX_PRESET).find(|n| !presets.iter().any(|p| p.number == *n));
        let Some(number) = free.filter(|_| presets.len() < settings::MAX_PRESETS && !presets.iter().any(|p| p.token == token)) else { continue };
        presets.push(Preset { number, name: if name.is_empty() { format!("Preset {number}") } else { name }, token });
    }
    presets.sort_by_key(|p| p.number);
    keep(service, id, &presets)
}

/// `Camera / Preset` for every preset of every PTZ camera.
pub fn choices(cameras: &[Camera]) -> Vec<String> {
    cameras.iter().filter(|c| !c.ptz.kind.is_empty()).flat_map(|c| c.ptz.presets.iter().map(move |p| format!("{} / {}", c.name, p.name))).collect()
}

/// What a slide tag or an automation rule asks: recall `Camera / Preset`. Neither can override the interlock.
///
/// # Errors
/// A fixed sentence.
pub async fn by_name(service: &Service, value: &str) -> Result<String, &'static str> {
    let (name, preset) = split(value).ok_or("Name the camera and preset, like Stage Left / Wide.")?;
    let camera = service.cameras().into_iter().find(|c| same_name(&c.name, name)).ok_or(NO_CAMERA)?;
    let warning = recall(service, &camera.id, preset, false).await.map_err(|r| r.why)?;
    Ok(warning.map_or_else(|| format!("Moved {} to {preset}.", camera.name), |w| format!("Moved {} to {preset}. {w}", camera.name)))
}
