//! ONVIF, only as far as finding cameras and asking each for its RTSP address (WS-Discovery, `GetProfiles`, `GetStreamUri`).

use std::collections::BTreeSet;
use std::net::{Ipv4Addr, SocketAddr};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::http::Method;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use relay_core::caps::PtzMove;
use relay_core::http::{HttpError, Request};
use relay_core::net::{Net, UdpOptions};
use sha1::{Digest, Sha1};

use crate::forward::TRAFFIC;

const GROUP: (Ipv4Addr, u16) = (Ipv4Addr::new(239, 255, 255, 250), 3702);
const LISTEN: Duration = Duration::from_secs(3);
const CALL: Duration = Duration::from_secs(5);
const REPLY_CAP: usize = 256 << 10;
const MAX_FOUND: usize = 64;

/// The text inside every `<...name>` element, whatever its namespace prefix.
pub fn elements<'a>(xml: &'a str, name: &str) -> Vec<&'a str> {
    let mut out = Vec::new();
    for part in xml.split('<').skip(1) {
        let Some((tag, rest)) = part.split_once('>') else { continue };
        let tag_name = tag.split_whitespace().next().unwrap_or("");
        let local = tag_name.rsplit(':').next().unwrap_or("");
        if local == name && !tag.starts_with('/') && !tag.ends_with('/') && !rest.trim().is_empty() {
            out.push(rest.trim());
        }
    }
    out
}

fn unescape(text: &str) -> String {
    text.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// The value of `token="..."` on each `Profiles` element.
pub fn profile_tokens(xml: &str) -> Vec<String> {
    xml.split('<')
        .filter(|p| p.split_whitespace().next().and_then(|t| t.rsplit(':').next()) == Some("Profiles"))
        .filter_map(|p| p.split_once("token=\"")?.1.split_once('"'))
        .map(|(token, _)| unescape(token))
        .collect()
}

/// The device service addresses in discovery replies. A camera's `https://` ones count only when it names no `http://` one:
/// its certificate is often one of its own, which Relay does not trust.
pub fn xaddrs(xml: &str) -> Vec<String> {
    elements(xml, "XAddrs")
        .iter()
        .flat_map(|list| {
            let plain = list.split_whitespace().any(|a| a.starts_with("http://"));
            list.split_whitespace().filter(move |a| a.len() <= 300 && if plain { a.starts_with("http://") } else { is_address(a) })
        })
        .map(unescape)
        .collect()
}

/// Whether `text` can be an ONVIF device service's address.
pub fn is_address(text: &str) -> bool {
    text.starts_with("http://") || text.starts_with("https://")
}

/// The question every ONVIF camera that hears it answers.
pub fn probe() -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><e:Envelope xmlns:e="http://www.w3.org/2003/05/soap-envelope" xmlns:w="http://schemas.xmlsoap.org/ws/2004/08/addressing" xmlns:d="http://schemas.xmlsoap.org/ws/2005/04/discovery" xmlns:dn="http://www.onvif.org/ver10/network/wsdl"><e:Header><w:MessageID>uuid:{}</w:MessageID><w:To>urn:schemas-xmlsoap-org:ws:2005:04:discovery</w:To><w:Action>http://schemas.xmlsoap.org/ws/2005/04/discovery/Probe</w:Action></e:Header><e:Body><d:Probe><d:Types>dn:NetworkVideoTransmitter</d:Types></d:Probe></e:Body></e:Envelope>"#,
        uuid::Uuid::new_v4()
    )
}

/// Ask the camera network who speaks ONVIF. The addresses found, at most [`MAX_FOUND`].
pub async fn discover(net: &Net) -> Result<Vec<String>, &'static str> {
    discover_at(net, GROUP.into()).await
}

/// [`discover`], asking `target` rather than the multicast group: a test's fake on this computer.
///
/// # Errors
/// A fixed sentence.
pub async fn discover_at(net: &Net, target: SocketAddr) -> Result<Vec<String>, &'static str> {
    const FAILED: &str = "The camera network could not be searched.";
    let socket = net.udp(TRAFFIC, &UdpOptions::default()).map_err(|_| FAILED)?;
    socket.send_to(probe().as_bytes(), target).await.map_err(|_| FAILED)?;
    let mut found = BTreeSet::new();
    let mut buffer = vec![0u8; 64 << 10];
    let deadline = tokio::time::Instant::now() + LISTEN;
    while found.len() < MAX_FOUND {
        let Ok(Ok((n, _))) = tokio::time::timeout_at(deadline, socket.recv_from(&mut buffer)).await else { break };
        found.extend(xaddrs(&String::from_utf8_lossy(buffer.get(..n).unwrap_or_default())));
    }
    Ok(found.into_iter().take(MAX_FOUND).collect())
}

/// The WS-Security header: the password goes as a digest with a nonce and the time, never as itself.
pub fn security(username: &str, password: &str, nonce: &[u8], created: &str) -> String {
    let mut hash = Sha1::new();
    hash.update(nonce);
    hash.update(created.as_bytes());
    hash.update(password.as_bytes());
    format!(
        r#"<s:Header><Security xmlns="http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-wssecurity-secext-1.0.xsd"><UsernameToken><Username>{}</Username><Password Type="http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-username-token-profile-1.0#PasswordDigest">{}</Password><Nonce EncodingType="http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-soap-message-security-1.0#Base64Binary">{}</Nonce><Created xmlns="http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-wssecurity-utility-1.0.xsd">{created}</Created></UsernameToken></Security></s:Header>"#,
        escape(username),
        STANDARD.encode(hash.finalize()),
        STANDARD.encode(nonce),
    )
}

/// `2026-01-02T03:04:05Z` for a time since 1970 (days-to-date after Howard Hinnant's `civil_from_days`).
pub fn utc(secs: u64) -> String {
    let (days, rest) = (secs / 86_400, secs % 86_400);
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + u64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z", rest / 3600, rest % 3600 / 60, rest % 60)
}

/// Seconds since 1970 of a date and time in UTC (`days_from_civil`, the other way from [`utc`]).
fn seconds([year, month, day, hour, minute, second]: [u64; 6]) -> Option<u64> {
    if !(1970..=9999).contains(&year) || !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    let y = year - u64::from(month <= 2);
    let (era, yoe) = (y / 400, y % 400);
    let doy = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
    Some(days * 86_400 + hour * 3600 + minute * 60 + second)
}

/// The `UTCDateTime` in a `GetSystemDateAndTime` reply, as seconds since 1970.
pub fn camera_time(xml: &str) -> Option<u64> {
    let (_, utc) = xml.split_once("UTCDateTime")?;
    let part = |name: &str| elements(utc, name).first()?.parse().ok();
    seconds([part("Year")?, part("Month")?, part("Day")?, part("Hour")?, part("Minute")?, part("Second")?])
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// How far the camera's clock is from this computer's, in seconds. A camera checks a sign-in's time against its own, and gives
/// it to anyone who asks. Zero when it does not.
async fn clock_skew(net: &Net, device: &str) -> i64 {
    let ask = r#"<GetSystemDateAndTime xmlns="http://www.onvif.org/ver10/device/wsdl"/>"#;
    let theirs = call(net, device, "", "", 0, ask).await.ok().and_then(|reply| camera_time(&reply));
    theirs.and_then(|t| i64::try_from(t).ok().zip(i64::try_from(now()).ok())).map_or(0, |(t, ours)| t - ours)
}

async fn call(net: &Net, address: &str, username: &str, password: &str, skew: i64, body: &str) -> Result<String, &'static str> {
    call_for(net, address, username, password, skew, body, false).await
}

/// [`call`]. With `partial`, a reply that stops early is taken as far as it goes, up to its last whole tag: only for a list, where
/// what came is still right.
async fn call_for(net: &Net, address: &str, username: &str, password: &str, skew: i64, body: &str, partial: bool) -> Result<String, &'static str> {
    const FAILED: &str = "The camera did not answer the ONVIF request.";
    let header = if username.is_empty() {
        String::new()
    } else {
        security(username, password, uuid::Uuid::new_v4().as_bytes(), &utc(now().saturating_add_signed(skew)))
    };
    let envelope = format!(r#"<?xml version="1.0" encoding="UTF-8"?><s:Envelope xmlns:s="http://www.w3.org/2003/05/soap-envelope">{header}<s:Body>{body}</s:Body></s:Envelope>"#);
    let request = Request::new(Method::POST, address, CALL, REPLY_CAP).map_err(|_| FAILED)?.header("content-type", "application/soap+xml; charset=utf-8").body(envelope);
    let request = if partial { request.truncate() } else { request };
    let reply = net.fetch(TRAFFIC, request).await.map_err(|e| match e {
        HttpError::Tls => "The camera's certificate is not trusted. Use its http:// address.",
        _ => FAILED,
    })?;
    if !(200..300).contains(&reply.status) {
        return Err("The camera refused the ONVIF request. Check the user name and password.");
    }
    let mut text = String::from_utf8_lossy(&reply.body).into_owned();
    if partial {
        // A name or token cut in half is worse than none.
        let whole = text.rfind('>').ok_or(FAILED)?;
        text.truncate(whole + 1);
    }
    Ok(text)
}

/// The address of one service in a `GetCapabilities` reply. Some devices answer with every service whatever was asked
/// for, the device's own first; one that answers only what was asked may not name it.
fn service_address(reply: &str, category: &str) -> Option<String> {
    let named = |tag: &str| tag.split(['>', ' ']).next().and_then(|t| t.rsplit(':').next()) == Some(category);
    let from = reply.match_indices('<').find(|(at, _)| reply.get(at + 1..).is_some_and(|tag| !tag.starts_with('/') && named(tag)));
    let within = from.and_then(|(at, _)| reply.get(at..)).unwrap_or(reply);
    elements(within, "XAddr").first().map(|a| unescape(a))
}

/// The service of one kind (`Media`, `PTZ`), the first media profile's token and the clock skew to sign with.
async fn service_and_profile(net: &Net, device: &str, username: &str, password: &str, category: &str) -> Result<(String, String, i64), &'static str> {
    let skew = if username.is_empty() { 0 } else { clock_skew(net, device).await };
    let ask = |category: &str| format!(r#"<GetCapabilities xmlns="http://www.onvif.org/ver10/device/wsdl"><Category>{category}</Category></GetCapabilities>"#);
    let at = |reply: &str, category: &str| service_address(reply, category).unwrap_or_else(|| device.to_owned());
    let media = at(&call(net, device, username, password, skew, &ask("Media")).await?, "Media");
    let profiles = call(net, &media, username, password, skew, r#"<GetProfiles xmlns="http://www.onvif.org/ver10/media/wsdl"/>"#).await?;
    let token = profile_tokens(&profiles).into_iter().next().ok_or("The camera offered no video stream.")?;
    let service = if category == "Media" { media } else { at(&call(net, device, username, password, skew, &ask(category)).await?, category) };
    Ok((service, token, skew))
}

/// Move an ONVIF PTZ camera. `preset` is the camera's token for the preset (empty: the number); a `Store` answers the token it was saved as.
///
/// # Errors
/// A fixed sentence.
pub async fn ptz(net: &Net, device: &str, username: &str, password: &str, command: PtzMove, preset: &str) -> Result<String, &'static str> {
    const NS: &str = r#"xmlns="http://www.onvif.org/ver20/ptz/wsdl""#;
    let (service, profile, skew) = service_and_profile(net, device, username, password, "PTZ").await?;
    let profile = format!("<ProfileToken>{}</ProfileToken>", escape(&profile));
    let token = |n: u8| if preset.is_empty() { n.to_string() } else { preset.to_owned() };
    let body = match command {
        PtzMove::Recall(n) => format!("<GotoPreset {NS}>{profile}<PresetToken>{}</PresetToken></GotoPreset>", escape(&token(n))),
        PtzMove::Store(n) => {
            let again = if preset.is_empty() { String::new() } else { format!("<PresetToken>{}</PresetToken>", escape(preset)) };
            format!("<SetPreset {NS}>{profile}<PresetName>Relay {n}</PresetName>{again}</SetPreset>")
        }
        PtzMove::Drive { pan, tilt, zoom } if pan == 0.0 && tilt == 0.0 && zoom == 0.0 => {
            format!("<Stop {NS}>{profile}<PanTilt>true</PanTilt><Zoom>true</Zoom></Stop>")
        }
        PtzMove::Drive { pan, tilt, zoom } => format!(
            r#"<ContinuousMove {NS}>{profile}<Velocity><PanTilt x="{pan}" y="{tilt}" xmlns="http://www.onvif.org/ver10/schema"/><Zoom x="{zoom}" xmlns="http://www.onvif.org/ver10/schema"/></Velocity></ContinuousMove>"#
        ),
    };
    let reply = call(net, &service, username, password, skew, &body).await?;
    Ok(if matches!(command, PtzMove::Store(n) if n > 0) { elements(&reply, "PresetToken").first().map_or_else(String::new, |t| unescape(t)) } else { String::new() })
}

/// `(token, name)` of each preset in a `GetPresets` reply.
pub fn preset_list(xml: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for part in xml.split('<') {
        let Some((tag, text)) = part.split_once('>') else { continue };
        if tag.starts_with('/') {
            continue;
        }
        let local = tag.split_whitespace().next().and_then(|t| t.rsplit(':').next()).unwrap_or("");
        match (local, tag.split_once("token=\"").and_then(|(_, t)| t.split_once('"'))) {
            ("Preset", Some((token, _))) => out.push((unescape(token), String::new())),
            ("Name", _) => {
                if let Some(last) = out.last_mut().filter(|p| p.1.is_empty()) {
                    last.1 = unescape(text.trim());
                }
            }
            _ => {}
        }
    }
    out
}

/// The presets the camera already has.
///
/// # Errors
/// A fixed sentence.
pub async fn presets(net: &Net, device: &str, username: &str, password: &str) -> Result<Vec<(String, String)>, &'static str> {
    let (service, profile, skew) = service_and_profile(net, device, username, password, "PTZ").await?;
    let body = format!(r#"<GetPresets xmlns="http://www.onvif.org/ver20/ptz/wsdl"><ProfileToken>{}</ProfileToken></GetPresets>"#, escape(&profile));
    // A real camera (gSOAP 2.8) closes the connection before the last closing tags, with every preset sent.
    Ok(preset_list(&call_for(net, &service, username, password, skew, &body, true).await?))
}

/// The RTSP address of the camera's first profile.
pub async fn stream_uri(net: &Net, device: &str, username: &str, password: &str) -> Result<String, &'static str> {
    const NONE: &str = "The camera offered no video stream.";
    let (media, token, skew) = service_and_profile(net, device, username, password, "Media").await?;
    let body = format!(
        r#"<GetStreamUri xmlns="http://www.onvif.org/ver10/media/wsdl"><StreamSetup><Stream xmlns="http://www.onvif.org/ver10/schema">RTP-Unicast</Stream><Transport xmlns="http://www.onvif.org/ver10/schema"><Protocol>RTSP</Protocol></Transport></StreamSetup><ProfileToken>{}</ProfileToken></GetStreamUri>"#,
        escape(&token)
    );
    let reply = call(net, &media, username, password, skew, &body).await?;
    elements(&reply, "Uri").first().map(|u| unescape(u)).ok_or(NONE)
}
