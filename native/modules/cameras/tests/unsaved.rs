#![allow(clippy::unwrap_used, reason = "a test panics to fail")]
//! Every route that saves the camera list says so when it could not (TEST-05), against a fake ONVIF camera.

#[allow(dead_code, reason = "shared with camera.rs, which uses the video side")]
mod fake;

use std::sync::Arc;

use relay_core::testkit::{Gate, Store};
use relay_core::{Host, Module, Shutdown};
use relay_module_cameras::Cameras;
use serde_json::json;

const A: &str = "/api/admin/cameras";

#[tokio::test]
async fn every_write_route_says_when_it_could_not_save() {
    let (device, _) = fake::onvif_camera(0, "rtsp://127.0.0.1:1/s".to_owned(), None).await.unwrap();
    let store = Arc::new(Store::default());
    store.put("cameras", json!({"cameras": [{"id": "o1", "name": "Balcony", "url": "rtsp://127.0.0.1/s", "ptz": "onvif", "ptz_address": device, "presets": [{"number": 5, "name": "Wide"}]}]}));
    let host = Host::new(Shutdown::new()).with_store(Arc::clone(&store) as _);
    host.set_authorizer(Arc::new(Gate::default()));
    let module = Cameras::new();
    module.attach(&host);

    let camera = json!({"name": "Booth", "url": "rtsp://127.0.0.1/booth"});
    let one = format!("{A}/o1");
    let share = format!("{A}/o1/share");
    let presets = format!("{A}/o1/presets");
    let import = format!("{A}/o1/presets/import");
    let preset = format!("{A}/o1/presets/5");
    let onvif = format!("{A}/onvif");
    for (method, uri, body) in [
        ("POST", A, camera.clone()),
        ("PUT", &one, camera),
        ("DELETE", &one, json!({})),
        ("PUT", &share, json!({})),
        ("DELETE", &share, json!({})),
        ("PUT", &presets, json!({"number": 2, "name": "Altar"})),
        ("POST", &import, json!({})),
        ("DELETE", &preset, json!({})),
        ("POST", &onvif, json!({"name": "Choir", "address": device})),
    ] {
        let said = store.refuses(module.routes(), method, uri, &body).await;
        assert!(said.contains("The settings could not be saved."), "{method} {uri}: {said}");
    }
}
