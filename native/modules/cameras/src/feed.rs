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
use crate::ingest;
use crate::mp4;
use crate::settings::{camera_url, Camera};

/// Fragments a browser may fall behind by: about four seconds at 30 pictures a second.
const BACKLOG: usize = 128;
/// A picture larger than this is not sent.
pub const MAX_PICTURE: usize = 8 << 20;
/// A camera that sends nothing for this long is let go.
pub const QUIET: Duration = Duration::from_secs(10);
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

/// Turns a camera's pictures into fragments and hands them to whoever is watching.
pub struct Sink<'a> {
    feed: &'a Feed,
    sequence: u32,
    first: Option<i64>,
    last: i64,
    duration: u32,
}

impl<'a> Sink<'a> {
    pub fn new(feed: &'a Feed) -> Self {
        Self { feed, sequence: 0, first: None, last: 0, duration: mp4::TIMESCALE / 30 }
    }

    pub fn init(&mut self, init: Init) {
        self.feed.state.send_replace(State::Playing(init));
    }

    /// `time` is in [`mp4::TIMESCALE`] ticks and `data` is AVCC. Nothing goes out before the init segment.
    pub fn picture(&mut self, time: i64, keyframe: bool, data: &[u8]) {
        if data.is_empty() || data.len() > MAX_PICTURE || !matches!(*self.feed.state.borrow(), State::Playing(_)) {
            return;
        }
        let start = *self.first.get_or_insert(time);
        if time > self.last && self.sequence > 0 {
            self.duration = u32::try_from(time.saturating_sub(self.last)).unwrap_or(self.duration).min(mp4::TIMESCALE);
        }
        self.last = time;
        self.sequence = self.sequence.wrapping_add(1);
        let at = u64::try_from(time.saturating_sub(start)).unwrap_or(0);
        let fragment = mp4::fragment(self.sequence, at, self.duration, keyframe, data);
        // No receivers only means everyone has left; `idle` closes the camera.
        let _ = self.feed.pictures.send((keyframe, fragment.into()));
    }
}

/// Why it stopped, as a sentence that carries nothing from the camera or the library.
async fn play(feed: &Feed, net: &Net, camera: &Camera, password: String) -> Result<(), &'static str> {
    let url = camera_url(&camera.url).ok_or("That camera's address is not valid.")?;
    match url.scheme() {
        "rtsp" => rtsp(feed, net, url, camera, password).await,
        "rtmp" => ingest::rtmp(feed, net, &url).await,
        "srt" => ingest::srt(feed, net, &url, &camera.username, &password).await,
        "rtp" | "udp" => ingest::listen(feed, net, &url).await,
        _ => ingest::whep(feed, net, &url, &password).await,
    }
}

async fn rtsp(feed: &Feed, net: &Net, mut url: url::Url, camera: &Camera, password: String) -> Result<(), &'static str> {
    const UNREACHABLE: &str = "The camera could not be reached.";
    const REFUSED: &str = "The camera refused the connection. Check the address, user name and password.";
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
        .position(|s| s.media() == "video" && matches!(s.encoding_name(), "h264" | "h265"))
        .ok_or("This camera offers no H.264 or H.265 video. Set its stream to H.264.")?;
    session.setup(video, SetupOptions::default().transport(Transport::Tcp(retina::client::TcpTransportOptions::default()))).await.map_err(|_| REFUSED)?;
    let mut items = session.play(PlayOptions::default()).await.map_err(|_| REFUSED)?.demuxed().map_err(|_| REFUSED)?;

    let mut sink = Sink::new(feed);
    loop {
        let item = tokio::time::timeout(QUIET, items.next()).await.map_err(|_| "The camera stopped sending.")?;
        let Some(item) = item else { return Ok(()) };
        let CodecItem::VideoFrame(picture) = item.map_err(|_| "The camera's stream could not be read.")? else { continue };
        let keyframe = picture.is_random_access_point();
        if picture.has_new_parameters() || !matches!(*feed.state.borrow(), State::Playing(_)) {
            let Some(ParametersRef::Video(p)) = items.streams().get(video).and_then(retina::client::Stream::parameters) else { continue };
            let (width, height) = p.pixel_dimensions();
            let codec = p.rfc6381_codec().to_owned();
            let (width16, height16) = (u16::try_from(width).unwrap_or(0), u16::try_from(height).unwrap_or(0));
            let segment = if codec.starts_with("hvc1") || codec.starts_with("hev1") {
                mp4::init_segment_hevc(width16, height16, p.extra_data())
            } else {
                mp4::init_segment(width16, height16, p.extra_data())
            };
            sink.init(Init { codec, width, height, segment: segment.into() });
        }
        sink.picture(picture.timestamp().elapsed(), keyframe, picture.data());
    }
}
