//! The stored gear, ports and cables as paper (#825): a cable list, a patch sheet and cable labels, as data for the page's
//! print views and as CSV for a spreadsheet or label printer.
//!
//! A cable's ID (`C-0042`) comes from its row id, which SQLite never gives out again, so a printed label stays right.

use std::collections::{BTreeMap, HashMap};

use serde_json::{json, Value};

use crate::gear::{Cable, Gear, Port};

/// The ID printed on a cable's labels and shown in the list.
pub fn cable_id(id: i64) -> String {
    format!("C-{id:04}")
}

/// Where a piece of gear is: its rack's name, its place's name and, in a rack, the unit it starts at.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Where {
    pub rack: String,
    pub place: String,
    pub unit: Option<i64>,
}

impl Where {
    fn text(&self) -> String {
        let unit = self.unit.map(|u| format!("U{u}"));
        [Some(self.place.clone()), Some(self.rack.clone()), unit].into_iter().flatten().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" / ")
    }
}

/// Everything the sheets are made from.
pub struct Sheets<'a> {
    pub gear: &'a [Gear],
    pub ports: &'a BTreeMap<i64, Vec<Port>>,
    pub cables: &'a [Cable],
    pub at: &'a HashMap<i64, Where>,
}

impl Sheets<'_> {
    fn name(&self, gear: i64) -> &str {
        self.gear.iter().find(|g| g.id == gear).map_or("", |g| &g.name)
    }

    fn whereabouts(&self, gear: i64) -> Where {
        self.at.get(&gear).cloned().unwrap_or_default()
    }

    fn end(&self, p: &Port) -> Value {
        let at = self.whereabouts(p.gear_id);
        json!({"device": self.name(p.gear_id), "port": p.shown(), "rack": at.rack, "place": at.place, "unit": at.unit, "where": at.text()})
    }

    /// Every cable with both ends, in ID order.
    pub fn cable_list(&self) -> Vec<Value> {
        let mut list: Vec<&Cable> = self.cables.iter().collect();
        list.sort_by_key(|c| c.id);
        list.iter().map(|c| json!({"id": cable_id(c.id), "a": self.end(&c.a), "b": self.end(&c.b), "note": c.note, "by": c.by, "missing": c.missing})).collect()
    }

    /// Each device that has ports, by place then rack then unit: every port, its name and what is connected to it.
    pub fn patch(&self) -> Vec<Value> {
        let mut far: HashMap<i64, Vec<(&Port, i64)>> = HashMap::new();
        for c in self.cables {
            far.entry(c.a.id).or_default().push((&c.b, c.id));
            far.entry(c.b.id).or_default().push((&c.a, c.id));
        }
        let mut gear: Vec<(Where, &Gear)> = self.gear.iter().filter(|g| self.ports.get(&g.id).is_some_and(|p| !p.is_empty())).map(|g| (self.whereabouts(g.id), g)).collect();
        gear.sort_by(|(a, g), (b, h)| (&a.place, &a.rack, std::cmp::Reverse(a.unit), &g.name).cmp(&(&b.place, &b.rack, std::cmp::Reverse(b.unit), &h.name)));
        gear.into_iter()
            .map(|(at, g)| {
                let ports: Vec<Value> = self
                    .ports
                    .get(&g.id)
                    .into_iter()
                    .flatten()
                    .map(|p| {
                        let to: Vec<Value> = far.get(&p.id).into_iter().flatten().map(|(o, id)| json!({"cable": cable_id(*id), "device": self.name(o.gear_id), "port": o.shown()})).collect();
                        json!({"port": p.shown(), "key": p.key, "kind": p.kind, "note": p.note, "to": to})
                    })
                    .collect();
                json!({"device": g.name, "rack": at.rack, "place": at.place, "where": at.text(), "ports": ports})
            })
            .collect()
    }
}

/// A value as one CSV cell. A spreadsheet runs a cell starting `=`, `+`, `-`, `@`, tab or return as a formula, so such a
/// value gets a leading apostrophe.
pub fn csv_cell(value: &str) -> String {
    let safe = if value.starts_with(['=', '+', '-', '@', '\t', '\r']) { format!("'{value}") } else { value.to_owned() };
    if safe.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", safe.replace('"', "\"\""))
    } else {
        safe
    }
}

fn csv<'a>(header: &[&str], rows: impl Iterator<Item = Vec<&'a str>>) -> String {
    let line = |cells: &[&str]| cells.iter().map(|c| csv_cell(c)).collect::<Vec<_>>().join(",");
    let mut out = line(header);
    out.push_str("\r\n");
    for row in rows {
        out.push_str(&line(&row));
        out.push_str("\r\n");
    }
    out
}

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}

/// The cable list, one row per cable.
pub fn cables_csv(list: &[Value]) -> String {
    let header = ["Cable ID", "From device", "From port", "From rack", "From place", "To device", "To port", "To rack", "To place", "Note"];
    csv(
        &header,
        list.iter().map(|c| {
            let mut row = vec![text(&c["id"])];
            for end in ["a", "b"] {
                row.extend(["device", "port", "rack", "place"].map(|k| text(&c[end][k])));
            }
            row.push(text(&c["note"]));
            row
        }),
    )
}

/// Two labels per cable, one for each end, each saying both ends: what label printer software imports.
pub fn labels_csv(list: &[Value]) -> String {
    let ends: Vec<(String, String, String)> = list
        .iter()
        .flat_map(|c| {
            let name = |e: &str| format!("{} {}", text(&c[e]["device"]), text(&c[e]["port"]));
            [("a", "b"), ("b", "a")].map(|(here, there)| (text(&c["id"]).to_owned(), name(here), name(there)))
        })
        .collect();
    csv(&["Cable ID", "This end", "Other end"], ends.iter().map(|(a, b, c)| vec![a.as_str(), b, c]))
}

/// The patch sheet, one row per port and cable.
pub fn patch_csv(patch: &[Value]) -> String {
    let mut rows: Vec<[&str; 8]> = Vec::new();
    for d in patch {
        for p in d["ports"].as_array().into_iter().flatten() {
            let start = [text(&d["device"]), text(&d["rack"]), text(&d["place"]), text(&p["port"])];
            let to = p["to"].as_array().map_or(&[][..], Vec::as_slice);
            if to.is_empty() {
                rows.push([start[0], start[1], start[2], start[3], "", "", "", text(&p["note"])]);
            }
            rows.extend(to.iter().map(|t| [start[0], start[1], start[2], start[3], text(&t["cable"]), text(&t["device"]), text(&t["port"]), text(&p["note"])]));
        }
    }
    csv(&["Device", "Rack", "Place", "Port", "Cable ID", "Connected to", "Their port", "Note"], rows.into_iter().map(|r| r.to_vec()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cell_that_could_be_a_formula_is_quoted_off() {
        for bad in ["=1+1", "+1", "-1", "@a", "\tx"] {
            assert!(csv_cell(bad).starts_with('\'') || csv_cell(bad).starts_with("\"'"), "{bad:?}");
        }
        assert_eq!(csv_cell("a,\"b\""), "\"a,\"\"b\"\"\"");
        assert_eq!(csv_cell("Switch 1"), "Switch 1");
        assert_eq!(cable_id(7), "C-0007");
    }
}
