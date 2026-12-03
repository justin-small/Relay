//! Each screen offered to the NDI module as a page it can send (`ndi.outputs.signage`, #299; `ndi_outputs` of `routes.py`): the player on
//! this machine's signage port, so a TV fed by NDI plays the same loop as one with a browser. Signage never names NDI.

use std::sync::{Arc, RwLock};
use std::time::Duration;

use relay_core::screens::PageOutputs;
use relay_core::Host;
use serde_json::json;

use crate::store::Store;
use crate::Service;

const CHECK_EVERY: Duration = Duration::from_secs(1);
/// A screen renamed on the Screens page changes core's tables, not signage's, so the list is also read this often.
const REREAD_TICKS: u32 = 5;

/// `(name, slug)` of every screen. NDI asks without waiting, so the list is kept here.
type Screens = Arc<RwLock<Vec<(String, String)>>>;

async fn read(service: &Service, into: &Screens) {
    // A database that cannot be read keeps the last list, so an output that is sending is not stopped.
    let Ok(rows) = service.store.screens().await else { return };
    let list = rows.iter().filter_map(|s| Some((s["name"].as_str()?.to_owned(), s["slug"].as_str()?.to_owned()))).collect();
    if let Ok(mut kept) = into.write() {
        *kept = list;
    }
}

/// Offer the screens until the returned task is aborted (the module withdraws the capability when it stops).
pub(crate) async fn offer(host: &Host, service: Arc<Service>) -> tokio::task::JoinHandle<()> {
    let screens = Screens::default();
    let mut seen = service.store.live_version();
    read(&service, &screens).await;
    let (kept, h) = (Arc::clone(&screens), host.clone());
    host.provide(
        crate::MANIFEST.id,
        &format!("{}{}", relay_core::screens::NDI_OUTPUTS, crate::MANIFEST.id),
        Arc::new(PageOutputs(Box::new(move || {
            let port = crate::routes::served_port(&h);
            kept.read()
                .map(|list| {
                    list.iter()
                        .map(|(name, slug)| json!({"id": format!("signage:{slug}"), "name": format!("Signage ({name})"), "group": "Signage", "url": format!("http://127.0.0.1:{port}{}", Store::player_path(slug)), "alpha": false}))
                        .collect()
                })
                .unwrap_or_default()
        }))),
    );
    let shutdown = host.shutdown.clone();
    tokio::spawn(async move {
        let mut ticks = 0;
        loop {
            tokio::select! {
                () = shutdown.wait() => break,
                () = tokio::time::sleep(CHECK_EVERY) => {}
            }
            ticks += 1;
            let now = service.store.live_version();
            if now != seen || ticks >= REREAD_TICKS {
                (seen, ticks) = (now, 0);
                read(&service, &screens).await;
            }
        }
    })
}
