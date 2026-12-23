//! Each OBS computer's scenes as a page of buttons on a touch panel (`panel.pages.obs`): the program scene is lit, and a tap switches
//! to the scene. Core checks the panel's own key and how fast it presses; a panel shows a page only once an operator sets it to.

use std::sync::Arc;

use relay_core::caps::{page_ref, PanelPages};
use serde_json::{json, Value};

use crate::machine::Machine;
use crate::service::Service;
use crate::KEY;

fn find(service: &Service, page: &str) -> Option<Arc<Machine>> {
    service.machines().into_iter().find(|m| page_ref(KEY, m.id()) == page)
}

/// A computer's scenes in OBS's own order, the program scene lit.
fn buttons(machine: &Machine) -> Vec<Value> {
    let program = machine.program();
    machine.scenes().iter().map(|s| json!({"id": page_ref(KEY, s), "label": s, "colour": "red", "on": *s == program})).collect()
}

async fn press(service: &Service, page: &str, button: &str) -> Result<(), &'static str> {
    let machine = find(service, page).ok_or("unknown_button")?;
    if !machine.is_connected() {
        return Err("unreachable");
    }
    let scene = machine.scenes().into_iter().find(|s| page_ref(KEY, s) == button).ok_or("unknown_button")?;
    machine.set_scene(&scene).await.map_err(|_| "refused")
}

pub fn pages(service: &Arc<Service>) -> PanelPages {
    let (list, read, press_on) = (Arc::clone(service), Arc::clone(service), Arc::clone(service));
    PanelPages {
        list: Box::new(move || list.machines().iter().map(|m| (page_ref(KEY, m.id()), format!("OBS: {}", m.cfg().name))).collect()),
        read: Box::new(move |page| {
            let service = Arc::clone(&read);
            Box::pin(async move { find(&service, &page).map(|m| buttons(&m)) })
        }),
        press: Box::new(move |page, button, _panel| {
            let service = Arc::clone(&press_on);
            Box::pin(async move { press(&service, &page, &button).await })
        }),
    }
}
