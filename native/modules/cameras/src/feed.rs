//! One camera connection however many browsers watch it: fragments go out on a bounded channel, a slow browser misses some and picks up
//! at the next keyframe, and the connection closes when the last one leaves.

use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use futures_util::StreamExt;
use relay_core::net::Net;
use retina::client::{Credentials, PlayOptions, Session, SessionOptions, SetupOptions, Transport};
use retina::codec::{CodecItem, ParametersRef};
use tokio::sync::{broadcast, watch, Notify};

use crate::forward;
use crate::mp4;
use crate::settings::{rtsp_url, Camera};

/// Fragments a browser may fall behind by: about four seconds at 30 pictures a second.
const BACKLOG: usize = 128;
/// A picture larger than this is not sent.
const MAX_PICTURE: usize = 8 << 20;
/// A camera that sends nothing for this long is let go.
const QUIET: Duration = Duration::from_secs(10);
/// How long a camera is kept after the last browser leaves (a page reload).
const LINGER: Duration = Duration::from_secs(5);

#[derive(Clone, Debug)]
pub struct Init {
    /// `avc1.64001f`, for the browser's `addSourceBuffer`.
    pub codec: String,
    pub width: u32,
    pub height: u32,
    pub segment: Bytes,
}

#[derive(Clone, Debug, Default)]
pub enum State {
    #[default]
    Connecting,
    Playing(Init),
    /// A fixed sentence.
    Failed(&'static str),
}

pub struct Feed {
    pub state: watch::Sender<State>,
    pub pictures: broadcast::Sender<(bool, Bytes)>,
    stop: Notify,
}

impl Feed {
    /// Connects and returns at once; the outcome arrives on `state`.
    pub fn start(net: Net, camera: Camera, password: String) -> Arc<Self> {
        let feed = Arc::new(Self { state: watch::Sender::new(State::Connecting), pictures: broadcast::Sender::new(BACKLOG), stop: Notify::new() });
        let task = Arc::clone(&feed);
        tokio::spawn(async move {
            let idle = async {
                loop {
                    tokio::time::sleep(LINGER).await;
                    if task.watchers() == 0 {
                        break;
                    }
                }
            };
            let outcome = tokio::select! {
                e = play(&task, &net, &camera, password) => e.err().unwrap_or("The camera closed the stream."),
                () = idle => "No one is watching.",
                () = task.stop.notified() => "The camera was changed.",
            };
            task.state.send_replace(State::Failed(outcome));
        });
        feed
    }

    /// Browsers holding this feed.
    pub fn watchers(&self) -> usize {
        self.pictures.receiver_count()
    }

    /// Close the camera (it was changed or removed): browsers see the stream end.
    pub fn stop(&self) {
        self.stop.notify_one();
    }

    pub fn ended(&self) -> bool {
        matches!(*self.state.borrow(), State::Failed(_))
    }
}

/// Why it stopped, as a sentence that carries nothing from the camera or the library.
async fn play(feed: &Feed, net: &Net, camera: &Camera, password: String) -> Result<(), &'static str> {
    const UNREACHABLE: &str = "The camera could not be reached.";
    const REFUSED: &str = "The camera refused the connection. Check the address, user name and password.";
    let mut url = rtsp_url(&camera.url).ok_or("That camera's address is not valid.")?;
    let host = url.host_str().unwrap_or_default().trim_matches(['[', ']']).to_owned();
    let forward = forward::open(net, &host, url.port().unwrap_or(554)).await.map_err(|_| UNREACHABLE)?;
    url.set_host(Some("127.0.0.1")).map_err(|_| UNREACHABLE)?;
    url.set_port(Some(forward.port)).map_err(|()| UNREACHABLE)?;

    let creds = (!camera.username.is_empty()).then(|| Credentials { username: camera.username.clone(), password });
    let describe = Session::describe(url, SessionOptions::default().creds(creds).user_agent("Relay".to_owned()));
    let mut session = tokio::time::timeout(QUIET, describe).await.map_err(|_| UNREACHABLE)?.map_err(|_| REFUSED)?;
    let video = session
        .streams()
        .iter()
        .position(|s| s.media() == "video" && s.encoding_name() == "h264")
        .ok_or("This camera offers no H.264 video. Set its stream to H.264.")?;
    session.setup(video, SetupOptions::default().transport(Transport::Tcp(retina::client::TcpTransportOptions::default()))).await.map_err(|_| REFUSED)?;
    let mut items = session.play(PlayOptions::default()).await.map_err(|_| REFUSED)?.demuxed().map_err(|_| REFUSED)?;

    let (mut sequence, mut first, mut last, mut duration) = (0u32, None, 0i64, mp4::TIMESCALE / 30);
    loop {
        let item = tokio::time::timeout(QUIET, items.next()).await.map_err(|_| "The camera stopped sending.")?;
        let Some(item) = item else { return Ok(()) };
        let CodecItem::VideoFrame(picture) = item.map_err(|_| "The camera's stream could not be read.")? else { continue };
        let keyframe = picture.is_random_access_point();
        if picture.has_new_parameters() || !matches!(*feed.state.borrow(), State::Playing(_)) {
            let Some(ParametersRef::Video(p)) = items.streams().get(video).and_then(retina::client::Stream::parameters) else { continue };
            let (width, height) = p.pixel_dimensions();
            let segment = mp4::init_segment(u16::try_from(width).unwrap_or(0), u16::try_from(height).unwrap_or(0), p.extra_data());
            let init = Init { codec: p.rfc6381_codec().to_owned(), width, height, segment: segment.into() };
            feed.state.send_replace(State::Playing(init));
        }
        let time = picture.timestamp().elapsed();
        let start = *first.get_or_insert(time);
        if time > last && sequence > 0 {
            duration = u32::try_from(time - last).unwrap_or(duration).min(mp4::TIMESCALE);
        }
        last = time;
        if picture.data().len() > MAX_PICTURE {
            continue;
        }
        sequence = sequence.wrapping_add(1);
        let at = u64::try_from(time.saturating_sub(start)).unwrap_or(0);
        let fragment = mp4::fragment(sequence, at, duration, keyframe, picture.data());
        // No receivers only means everyone has left; `idle` closes the camera.
        let _ = feed.pictures.send((keyframe, fragment.into()));
    }
}
