//! ProPresenter's live status stream, carried to Relay one request at a time: `listen` opens it here, and each `next`
//! hands over what has arrived since the one before, waiting a few seconds when nothing has.

use std::io::Read;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use base64::Engine;
use serde_json::{json, Value};
use tokio::sync::mpsc;

/// How long a `next` waits for something to say. Well inside Relay's own limit on a call.
const WAIT: Duration = Duration::from_secs(5);
/// Nobody asking for this long means Relay has stopped listening: the stream is closed.
const ABANDONED: Duration = Duration::from_secs(30);
/// The stream is opened again after this long, so a ProPresenter gone silent cannot hold a thread for good.
const LONGEST: Duration = Duration::from_secs(3600);
const CHUNK: usize = 64 * 1024;
const QUEUE: usize = 32;
const MAX_ANSWER: usize = 1024 * 1024;

type Chunks = Arc<tokio::sync::Mutex<mpsc::Receiver<Vec<u8>>>>;

/// The one stream this computer's ProPresenter has open for Relay. Opening another closes it.
#[derive(Default)]
pub(crate) struct Listen {
    open: Mutex<Option<(String, Chunks)>>,
}

impl Listen {
    pub(crate) async fn open(&self, url: String, paths: &[String]) -> Result<Value, String> {
        let body = serde_json::to_string(paths).map_err(|e| e.to_string())?;
        let mut reply = tokio::task::spawn_blocking(move || {
            let agent: ureq::Agent = ureq::Agent::config_builder()
                .timeout_connect(Some(Duration::from_secs(3)))
                .timeout_recv_response(Some(Duration::from_secs(5)))
                .timeout_recv_body(Some(LONGEST))
                .http_status_as_error(false)
                .build()
                .into();
            agent.post(&url).header("Content-Type", "application/json").send(body)
        })
        .await
        .map_err(|e| e.to_string())?
        .map_err(|_| "ProPresenter's network API did not answer.".to_string())?;
        let status = reply.status().as_u16();
        if status != 200 {
            return Ok(json!({"status": status}));
        }
        let (tx, rx) = mpsc::channel::<Vec<u8>>(QUEUE);
        let runtime = tokio::runtime::Handle::current();
        std::thread::spawn(move || {
            let mut reader = reply.body_mut().as_reader();
            let mut buffer = vec![0; CHUNK];
            while let Ok(read @ 1..) = reader.read(&mut buffer) {
                let chunk = buffer.get(..read).unwrap_or_default().to_vec();
                if !matches!(runtime.block_on(async { tokio::time::timeout(ABANDONED, tx.send(chunk)).await }), Ok(Ok(()))) {
                    break;
                }
            }
        });
        let id = uuid::Uuid::new_v4().to_string();
        *self.open.lock().unwrap_or_else(PoisonError::into_inner) = Some((id.clone(), Arc::new(tokio::sync::Mutex::new(rx))));
        Ok(json!({"status": status, "stream": id}))
    }

    pub(crate) async fn next(&self, id: &str) -> Result<Value, String> {
        let chunks = self.open.lock().unwrap_or_else(PoisonError::into_inner).as_ref().filter(|(open, _)| open == id).map(|(_, c)| Arc::clone(c));
        let Some(chunks) = chunks else { return Ok(json!({"data_b64": "", "ended": true})) };
        let mut chunks = chunks.lock().await;
        let mut data = Vec::new();
        let mut ended = false;
        match tokio::time::timeout(WAIT, chunks.recv()).await {
            Ok(Some(first)) => {
                data = first;
                while data.len() < MAX_ANSWER {
                    let Ok(more) = chunks.try_recv() else { break };
                    data.extend_from_slice(&more);
                }
            }
            Ok(None) => ended = true,
            Err(_) => {}
        }
        Ok(json!({"data_b64": base64::engine::general_purpose::STANDARD.encode(data), "ended": ended}))
    }
}
