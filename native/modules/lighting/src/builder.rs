//! The show builder: scenes, chasers and a timed show added to a copy of a QLC+ show file (`.qxw`). The web API cannot create functions, so Relay writes
//! them into the file and the operator opens it in QLC+. Nothing already in the file is changed: the new functions go in before `</Engine>`.
//!
//! A colour becomes channel values by what the running QLC+ says each patched channel is (`Backend::channel_types`), so no fixture definitions are read.
//! Only brightness and colour channels are set: pan, tilt, shutter and colour wheels stay as they are.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;

use roxmltree::{Document, Node};
use serde_json::Value;

const MAX_FIXTURES: usize = 256;
const MAX_SCENES: usize = 100;
const MAX_CHASERS: usize = 50;
const MAX_STEPS: usize = 200;
const MAX_NAME: usize = 60;
/// Ten hours, in seconds.
const MAX_SECONDS: f64 = 36_000.0;
const DOCTYPE: &str = "<!DOCTYPE Workspace>";
/// QLC+'s description of an intensity channel with no colour.
const DIMMER: &str = "0.#000000";

/// A patched fixture of the show file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fixture {
    pub id: u32,
    pub name: String,
    /// Both from 0, as the file has them.
    pub universe: u32,
    pub address: u32,
    pub channels: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Function {
    pub id: u32,
    pub name: String,
    pub kind: String,
}

/// A show step: start and length in milliseconds, and the chaser it plays.
type Item = (u64, u64, u32);

#[derive(Debug)]
pub struct Show<'a> {
    text: &'a str,
    /// Where `</Engine>` starts.
    end: usize,
    pub fixtures: Vec<Fixture>,
    pub functions: Vec<Function>,
}

const NOT_A_SHOW: &str = "That is not a QLC+ show file (.qxw).";

fn child<'a>(n: Node<'a, 'a>, name: &str) -> Option<Node<'a, 'a>> {
    n.children().find(|c| c.tag_name().name() == name)
}

fn number(n: Node<'_, '_>, name: &str) -> Option<u32> {
    child(n, name)?.text()?.trim().parse().ok()
}

/// Read a show file's fixtures and functions.
pub fn read(text: &str) -> Result<Show<'_>, String> {
    // The one DTD line QLC+ writes is blanked, not removed, so positions still match; any other DTD is refused by the reader.
    let plain = text.replacen(DOCTYPE, &" ".repeat(DOCTYPE.len()), 1);
    let doc = Document::parse(&plain).map_err(|_| NOT_A_SHOW.to_owned())?;
    let root = doc.root_element();
    if root.tag_name().name() != "Workspace" {
        return Err(NOT_A_SHOW.to_owned());
    }
    let engine = child(root, "Engine").ok_or_else(|| NOT_A_SHOW.to_owned())?;
    let range = engine.range();
    let end = plain.get(range.clone()).and_then(|s| s.rfind("</")).map(|at| range.start + at).ok_or_else(|| NOT_A_SHOW.to_owned())?;
    let fixtures: Vec<Fixture> = engine
        .children()
        .filter(|n| n.tag_name().name() == "Fixture")
        .take(MAX_FIXTURES)
        .filter_map(|n| {
            Some(Fixture {
                id: number(n, "ID")?,
                name: child(n, "Name").and_then(|c| c.text()).unwrap_or("Fixture").trim().to_owned(),
                universe: number(n, "Universe")?,
                address: number(n, "Address").filter(|a| *a < 512)?,
                channels: number(n, "Channels").filter(|c| (1..=512).contains(c))?,
            })
        })
        .collect();
    let functions = engine
        .children()
        .filter(|n| n.tag_name().name() == "Function")
        .filter_map(|n| Some(Function { id: n.attribute("ID")?.parse().ok()?, name: n.attribute("Name").unwrap_or("").to_owned(), kind: n.attribute("Type").unwrap_or("").to_owned() }))
        .collect();
    Ok(Show { text, end, fixtures, functions })
}

/// What a channel does, as QLC+ describes it: `0.#RRGGBB` is an intensity channel of that colour, black being a plain dimmer. Anything else is left alone.
pub fn channel_value(kind: &str, rgb: (u8, u8, u8), level: u8, dimmed: bool) -> Option<u8> {
    let colour = kind.strip_prefix("0.#")?;
    if colour == "000000" {
        return Some(level);
    }
    let (r, g, b) = rgb;
    let full = match colour {
        "FF0000" => r,
        "00FF00" => g,
        "0000FF" => b,
        "FFFFFF" => r.min(g).min(b),
        "00FFFF" => 255 - r,
        "FF00FF" => 255 - g,
        "FFFF00" => 255 - b,
        // Amber: what is orange or yellow in the colour, so white and red leave it off.
        "FF7E00" => r.min(g.saturating_mul(2)).saturating_sub(b),
        _ => 0,
    };
    // With a dimmer the colour stays full and the dimmer sets the brightness; without one the colour is scaled.
    Some(if dimmed { full } else { u8::try_from(u16::from(full) * u16::from(level) / 255).unwrap_or(u8::MAX) })
}

fn name(v: &Value, what: &str) -> Result<String, String> {
    let n = v.as_str().unwrap_or("").trim();
    if n.is_empty() || n.chars().count() > MAX_NAME || n.chars().any(|c| c.is_control() || matches!(c, '\u{fffe}' | '\u{ffff}')) {
        return Err(format!("Give each {what} a name of up to {MAX_NAME} characters."));
    }
    Ok(n.to_owned())
}

/// Seconds as milliseconds on QLC+'s 20 ms tick.
fn millis(v: &Value, default: f64) -> Result<u64, String> {
    let s = if v.is_null() { default } else { v.as_f64().ok_or("Times are numbers of seconds.")? };
    if !(0.0..=MAX_SECONDS).contains(&s) {
        return Err("Times are from 0 seconds to 10 hours.".to_owned());
    }
    Ok((s * 50.0).round() as u64 * 20)
}

fn rgb(v: &Value) -> Result<(u8, u8, u8), String> {
    let bad = || "Choose a colour for each scene.".to_owned();
    let hex = v.as_str().and_then(|s| s.strip_prefix('#')).filter(|h| h.len() == 6 && h.bytes().all(|b| b.is_ascii_hexdigit())).ok_or_else(bad)?;
    let n = u32::from_str_radix(hex, 16).map_err(|_| bad())?;
    let [_, r, g, b] = n.to_be_bytes();
    Ok((r, g, b))
}

fn list<'a>(v: &'a Value, max: usize, what: &str) -> Result<&'a [Value], String> {
    let l = v.as_array().map_or(&[][..], Vec::as_slice);
    if l.len() > max {
        return Err(format!("No more than {max} {what} at once."));
    }
    Ok(l)
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

struct Out {
    xml: String,
    next: u32,
    /// Name to (id, is a chaser).
    known: HashMap<String, (u32, bool)>,
    taken: HashSet<String>,
}

impl Out {
    fn open(&mut self, kind: &str, name: &str) -> Result<u32, String> {
        let id = self.next;
        self.next = id.checked_add(1).ok_or(NOT_A_SHOW)?;
        let _ = writeln!(self.xml, "  <Function ID=\"{id}\" Type=\"{kind}\" Name=\"{}\" Path=\"Relay\">", escape(name));
        Ok(id)
    }

    fn close(&mut self) {
        self.xml.push_str("  </Function>\n");
    }

    fn claim(&mut self, name: &str) -> Result<(), String> {
        if !self.taken.insert(name.to_owned()) {
            return Err(format!("The show already has something called \"{name}\": use another name."));
        }
        Ok(())
    }

    fn find(&self, name: &str) -> Result<(u32, bool), String> {
        self.known.get(name).copied().ok_or_else(|| "A step names a scene or chaser that is not there.".to_owned())
    }

    fn speed(&mut self, fade_in: u64) {
        let _ = writeln!(self.xml, "   <Speed FadeIn=\"{fade_in}\" FadeOut=\"0\" Duration=\"0\"/>");
    }

    /// A chaser of `(scene id, fade in, hold)` steps.
    fn chaser(&mut self, name: &str, run: &str, steps: &[(u32, u64, u64)]) -> Result<u32, String> {
        let id = self.open("Chaser", name)?;
        self.speed(0);
        let _ = writeln!(self.xml, "   <Direction>Forward</Direction>\n   <RunOrder>{run}</RunOrder>\n   <SpeedModes FadeIn=\"PerStep\" FadeOut=\"PerStep\" Duration=\"PerStep\"/>");
        for (i, (scene, fade, hold)) in steps.iter().enumerate() {
            let _ = writeln!(self.xml, "   <Step Number=\"{i}\" FadeIn=\"{fade}\" Hold=\"{hold}\" FadeOut=\"0\">{scene}</Step>");
        }
        self.close();
        Ok(id)
    }
}

/// The show file with `spec`'s scenes, chasers and timed show added. `types` holds, for each fixture id, what QLC+ says each of its channels is.
///
/// `spec`: `{"scenes": [{name, color, level, fade, fixtures}], "chasers": [{name, steps: [scene name], hold, fade, loop}],
/// "show": {name, steps: [{use, start, seconds}]}}`. No `fixtures` means every fixture.
pub fn build(show: &Show<'_>, spec: &Value, types: &HashMap<u32, Vec<String>>) -> Result<String, String> {
    let scenes = list(&spec["scenes"], MAX_SCENES, "scenes")?;
    let chasers = list(&spec["chasers"], MAX_CHASERS, "chasers")?;
    let timeline = list(&spec["show"]["steps"], MAX_STEPS, "show steps")?;
    if scenes.is_empty() && chasers.is_empty() && timeline.is_empty() {
        return Err("Add a scene, a chaser or a show first.".to_owned());
    }
    let mut known = HashMap::new();
    for f in &show.functions {
        if f.kind == "Scene" || f.kind == "Chaser" {
            known.entry(f.name.clone()).or_insert((f.id, f.kind == "Chaser"));
        }
    }
    let next = show.functions.iter().map(|f| f.id).max().map_or(Some(0), |m| m.checked_add(1)).ok_or(NOT_A_SHOW)?;
    let mut out = Out { xml: String::new(), next, known, taken: show.functions.iter().map(|f| f.name.clone()).collect() };

    for s in scenes {
        let n = name(&s["name"], "scene")?;
        out.claim(&n)?;
        let colour = rgb(&s["color"])?;
        let percent = s["level"].as_f64().unwrap_or(100.0);
        if !(0.0..=100.0).contains(&percent) {
            return Err("Brightness is from 0 to 100.".to_owned());
        }
        let level = (percent * 255.0 / 100.0).round() as u8;
        let chosen: HashSet<u64> = s["fixtures"].as_array().into_iter().flatten().filter_map(Value::as_u64).collect();
        let id = out.open("Scene", &n)?;
        out.speed(millis(&s["fade"], 0.0)?);
        let mut lit = false;
        for f in show.fixtures.iter().filter(|f| chosen.is_empty() || chosen.contains(&u64::from(f.id))) {
            let kinds = types.get(&f.id).map_or(&[][..], Vec::as_slice);
            // Only the first channel without a colour is the dimmer: fixtures mark their reset, lamp and effect speed channels the same way.
            // A fixture of nothing but dimmers is a dimmer pack, so each of them is an output.
            let dimmer = kinds.iter().position(|k| k == DIMMER);
            let pack = kinds.iter().all(|k| k == DIMMER);
            let values: Vec<String> = kinds
                .iter()
                .enumerate()
                .filter(|(i, k)| pack || *k != DIMMER || Some(*i) == dimmer)
                .filter_map(|(i, k)| channel_value(k, colour, level, dimmer.is_some()).map(|v| format!("{i},{v}")))
                .collect();
            if !values.is_empty() {
                lit = true;
                let _ = writeln!(out.xml, "   <FixtureVal ID=\"{}\">{}</FixtureVal>", f.id, values.join(","));
            }
        }
        if !lit {
            return Err(format!("\"{n}\" has no fixture with a brightness or colour channel."));
        }
        out.close();
        out.known.insert(n, (id, false));
    }

    for c in chasers {
        let n = name(&c["name"], "chaser")?;
        out.claim(&n)?;
        let (hold, fade) = (millis(&c["hold"], 2.0)?, millis(&c["fade"], 0.0)?);
        let mut steps = Vec::new();
        for step in list(&c["steps"], MAX_STEPS, "chaser steps")? {
            match out.find(step.as_str().unwrap_or(""))? {
                (scene, false) => steps.push((scene, fade, hold)),
                _ => return Err("A chaser's steps are scenes.".to_owned()),
            }
        }
        if steps.is_empty() {
            return Err(format!("\"{n}\" needs at least one step."));
        }
        let run = if c["loop"] == Value::Bool(false) { "SingleShot" } else { "Loop" };
        let id = out.chaser(&n, run, &steps)?;
        out.known.insert(n, (id, true));
    }

    if !timeline.is_empty() {
        let title = name(&spec["show"]["name"], "show")?;
        out.claim(&title)?;
        let mut items = Vec::new();
        for (i, step) in timeline.iter().enumerate() {
            let used = step["use"].as_str().unwrap_or("");
            let (id, is_chaser) = out.find(used)?;
            let (start, length) = (millis(&step["start"], 0.0)?, millis(&step["seconds"], 10.0)?);
            if length == 0 {
                return Err("Each show step needs a length.".to_owned());
            }
            // A timeline holds chasers, so a scene is wrapped in a chaser that holds it for the step.
            let id = if is_chaser { id } else { out.chaser(&format!("{title}: {used} {}", i + 1), "SingleShot", &[(id, 0, length)])? };
            items.push((start, length, id));
        }
        items.sort_by_key(|i| i.0);
        // Steps that overlap go on separate tracks: each to the first track free at its start.
        let mut tracks: Vec<(u64, Vec<Item>)> = Vec::new();
        for item in items {
            let (start, end) = (item.0, item.0 + item.1);
            match tracks.iter_mut().find(|t| t.0 <= start) {
                Some(t) => {
                    t.0 = end;
                    t.1.push(item);
                }
                None => tracks.push((end, vec![item])),
            }
        }
        out.open("Show", &title)?;
        out.xml.push_str("   <TimeDivision Type=\"Time\" BPM=\"120\"/>\n");
        for (i, (_, steps)) in tracks.iter().enumerate() {
            let _ = writeln!(out.xml, "   <Track ID=\"{i}\" Name=\"Track {}\" isMute=\"0\">", i + 1);
            for (start, length, id) in steps {
                let _ = writeln!(out.xml, "    <ShowFunction ID=\"{id}\" StartTime=\"{start}\" Duration=\"{length}\" Color=\"#556b80\"/>");
            }
            out.xml.push_str("   </Track>\n");
        }
        out.close();
    }

    let (before, after) = show.text.split_at_checked(show.end).ok_or(NOT_A_SHOW)?;
    Ok(format!("{before}{}{after}", out.xml))
}
