//! A request body that is cut off when it is too big or goes quiet (#691). The size is counted on the stream as it arrives, so a
//! chunked body (which carries no `Content-Length`) is held to the same cap as one that does, and a client that sends a byte a
//! minute is dropped after `stall` of silence.

use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use axum::body::{Body, Bytes, HttpBody};
use hyper::body::{Frame, SizeHint};
use tokio::time::{Instant, Sleep};

use super::reject::{Rejections, Why};

#[derive(Debug)]
pub enum Cut {
    TooLarge,
    Stalled,
    /// The client's connection failed mid-body.
    Broken,
}

impl std::fmt::Display for Cut {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Cut::TooLarge => "request body too large",
            Cut::Stalled => "request body stalled",
            Cut::Broken => "request body ended early",
        })
    }
}

impl std::error::Error for Cut {}

/// What cut a body, set when it happens so the layer can answer for it whatever the route made of the broken body.
pub const NOT_CUT: u8 = 0;
pub const CUT_LARGE: u8 = 1;
pub const CUT_STALLED: u8 = 2;

/// Where to record a cut.
pub struct Mark {
    pub log: Arc<Rejections>,
    pub peer: String,
    pub path: String,
    pub cut: Arc<AtomicU8>,
}

pub struct Guarded {
    inner: Body,
    left: u64,
    stall: Duration,
    sleep: Pin<Box<Sleep>>,
    mark: Option<Mark>,
    failed: bool,
}

impl Guarded {
    pub fn new(inner: Body, cap: u64, stall: Duration, mark: Mark) -> Self {
        Self { inner, left: cap, stall, sleep: Box::pin(tokio::time::sleep(stall)), mark: Some(mark), failed: false }
    }

    fn cut(&mut self, why: Why, err: Cut) -> Poll<Option<Result<Frame<Bytes>, Cut>>> {
        self.failed = true;
        if let Some(m) = self.mark.take() {
            m.cut.store(if matches!(why, Why::TooLarge) { CUT_LARGE } else { CUT_STALLED }, Ordering::Relaxed);
            m.log.record(why, &m.peer, &m.path);
        }
        Poll::Ready(Some(Err(err)))
    }
}

impl HttpBody for Guarded {
    type Data = Bytes;
    type Error = Cut;

    fn poll_frame(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Result<Frame<Bytes>, Cut>>> {
        let this = &mut *self;
        if this.failed {
            return Poll::Ready(None);
        }
        match Pin::new(&mut this.inner).poll_frame(cx) {
            Poll::Ready(Some(Ok(frame))) => {
                if let Some(data) = frame.data_ref() {
                    let n = data.len() as u64;
                    if n > this.left {
                        return this.cut(Why::TooLarge, Cut::TooLarge);
                    }
                    this.left -= n;
                }
                let deadline = Instant::now() + this.stall;
                this.sleep.as_mut().reset(deadline);
                Poll::Ready(Some(Ok(frame)))
            }
            // The client went away or sent junk: the handler must not mistake the half it got for the whole. Not a refusal of ours.
            Poll::Ready(Some(Err(_))) => {
                this.failed = true;
                Poll::Ready(Some(Err(Cut::Broken)))
            }
            Poll::Ready(None) => Poll::Ready(None),
            Poll::Pending => match this.sleep.as_mut().poll(cx) {
                Poll::Ready(()) => this.cut(Why::SlowBody, Cut::Stalled),
                Poll::Pending => Poll::Pending,
            },
        }
    }

    fn is_end_stream(&self) -> bool {
        self.inner.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.inner.size_hint()
    }
}
