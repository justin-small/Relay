//! NDI Bridge help (`bridge.py`, #303): Relay does not run or replace NDI Bridge. It keeps the booth's Bridge machines, checks that a Host
//! answers on its port, marks sources that arrive from a Bridge machine, and writes the start-up text for a machine with the encryption key
//! left for the operator to type: Relay never stores it. The machines themselves are cleaned in `settings::clean_machines`.

use std::time::Duration;

use futures_util::future::join_all;
use relay_core::Net;
use serde_json::{json, Map, Value};

use crate::discovery::TRAFFIC;
use crate::settings::same_name;

/// The sentence for a Host that did not answer: the network's own words when they are short and say something, else the usual advice.
pub fn why_not(error: &str) -> String {
    if error.len() < 120 && error != "timed out" {
        error.to_owned()
    } else {
        "Nothing answered on that address and port. Check the port forward.".to_owned()
    }
}

/// Does each Host answer on its port? `{machine id: {"reachable", "error"}}`. A Join machine has nothing to connect to from here, so it is not
/// checked.
pub async fn check(net: &Net, machines: &[Value]) -> Value {
    // At once: each Host that does not answer costs the whole timeout.
    let checks = machines.iter().filter(|m| m["role"] == "host").map(|m| async move {
        let (addr, port) = (m["address"].as_str().unwrap_or(""), m["port"].as_u64().unwrap_or(0) as u16);
        let (ok, err) = match net.connect_tcp(TRAFFIC, addr, port, Duration::from_millis(1500)).await {
            Ok(_) => (true, String::new()),
            Err(e) => (false, why_not(&e.to_string())),
        };
        (m["id"].as_str().unwrap_or("").to_owned(), json!({"reachable": ok, "error": err}))
    });
    Value::Object(join_all(checks).await.into_iter().collect::<Map<_, _>>())
}

/// The name of the Bridge machine a source's address belongs to, or "".
pub fn via(source_address: &str, machines: &[Value]) -> String {
    let host = if source_address.matches(':').count() == 1 { source_address.rsplit_once(':').map_or(source_address, |(h, _)| h) } else { source_address };
    if host.is_empty() {
        return String::new();
    }
    machines.iter().find(|m| same_name(m["address"].as_str().unwrap_or(""), host)).and_then(|m| m["name"].as_str()).unwrap_or("").to_owned()
}

/// What to run on a Bridge machine: `windows`, `linux` and `notes`, with the key as a placeholder.
pub fn start_text(m: &Value) -> Value {
    let port = m["port"].as_i64().unwrap_or(crate::settings::BRIDGE_PORT);
    if m["role"] == "host" {
        return json!({"windows": "NDI Bridge.exe /host /autorun",
                      "linux": format!("Run the NDI Bridge Service in host mode, listening on TCP {port}."),
                      "notes": [format!("Forward TCP {port} from the router to this machine."), "Set the same encryption key on every Join."]});
    }
    let cfg = json!({"ndi": {"machinename": m["name"], "vendor": {"name": "Your church", "id": "YOUR-VENDOR-ID"}},
                     "bridge": {"address": format!("{}:{port}", m["address"].as_str().unwrap_or("")), "port": port, "secure": "YOUR-ENCRYPTION-KEY"}});
    json!({"windows": "NDI Bridge.exe /join /autorun",
           "linux": format!("./ndi-embedded-bridge /etc/ndi/bridge.json\n\n{}", serde_json::to_string_pretty(&cfg).unwrap_or_default()),
           "notes": ["On Windows, set the Host's address, port and key in the Join tab of the Bridge window once; /autorun then reuses them.",
                     "The Linux Embedded Bridge needs a vendor ID from NDI, and only joins: the Host runs elsewhere."]})
}

/// The machines as the page shows them: each with its last check and its start text.
pub fn view(machines: &[Value], status: &Value) -> Value {
    Value::Array(
        machines
            .iter()
            .map(|m| {
                let mut o = m.as_object().cloned().unwrap_or_default();
                if let Some(s) = status[m["id"].as_str().unwrap_or("")].as_object() {
                    o.extend(s.clone());
                }
                o.insert("start".into(), start_text(m));
                Value::Object(o)
            })
            .collect(),
    )
}
