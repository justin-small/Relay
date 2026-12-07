//! The roster (#96): the names the operator has given speakers, kept on disk across sessions and shared by every lane, and the voice prints of the people named.
//!
//! Two files in the module's folder, each written whole to a temporary file and moved into place, readable by the server's account only:
//! - `roster.json`: the names, and for each audio input the mapping the last session ended with (speaker id to name), so it can be applied again in one click.
//! - `prints.json`: one voice print per person who has one. A print is biometric data. It is made only for a name that is in the roster (an unnamed speaker's
//!   voice is never written), is never sent out of the server by any route, and goes when the person is forgotten.
//!
//! A file that cannot be read starts an empty roster, moves the bad file aside and says so ([`Roster::problem`]); it never stops the module.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

use relay_core::text::same_name;
use serde_json::{json, Value};

use crate::speakers::clean_name;
use crate::voice::{unit, Print};

/// The most people the roster keeps.
pub const MAX_PEOPLE: usize = 200;
/// The most audio inputs whose last mapping is kept.
pub const MAX_INPUTS: usize = 64;
/// The most speakers kept in one input's last mapping.
pub const MAX_MAPPED: usize = 32;

const ROSTER: &str = "roster.json";
const PRINTS: &str = "prints.json";

#[derive(Clone, Debug, PartialEq)]
struct Person {
    name: String,
    print: Option<Print>,
}

#[derive(Debug)]
pub struct Roster {
    dir: PathBuf,
    people: Vec<Person>,
    /// Audio input (bus lane number) to `(speaker id, name)` as the last session left them.
    last: BTreeMap<String, Vec<(String, String)>>,
    problem: Option<String>,
}

/// Why the roster did not take a name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotTaken {
    /// The name is nothing once cleaned.
    Empty,
    /// The roster is full ([`MAX_PEOPLE`]) and this is a new person.
    Full,
}

impl Roster {
    /// The roster saved in `dir`. A missing file is an empty roster; a file that cannot be read is too, with a [`Roster::problem`].
    pub fn open(dir: &Path) -> Self {
        let mut me = Self { dir: dir.to_path_buf(), people: Vec::new(), last: BTreeMap::new(), problem: None };
        let mut bad = Vec::new();
        match read(&dir.join(ROSTER)) {
            Ok(Some(v)) => me.take_roster(&v),
            Ok(None) => {}
            Err(()) => bad.push(ROSTER),
        }
        match read(&dir.join(PRINTS)) {
            Ok(Some(v)) => me.take_prints(&v),
            Ok(None) => {}
            Err(()) => bad.push(PRINTS),
        }
        if !bad.is_empty() {
            for f in &bad {
                // Set aside, so the next save does not write over what an operator might still want to look at.
                let _ = std::fs::rename(dir.join(f), dir.join(format!("{f}.unreadable")));
            }
            me.problem = Some("The saved speaker names or voices could not be read, so the roster starts empty. The old files were set aside.".to_owned());
        }
        me
    }

    fn take_roster(&mut self, v: &Value) {
        for p in v["people"].as_array().into_iter().flatten().take(MAX_PEOPLE) {
            let name = clean_name(p["name"].as_str().unwrap_or(""));
            if !name.is_empty() && !self.people.iter().any(|q| same_name(&q.name, &name)) {
                self.people.push(Person { name, print: None });
            }
        }
        if let Some(o) = v["last"].as_object() {
            for (input, list) in o.iter().take(MAX_INPUTS) {
                let rows: Vec<(String, String)> = list
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|r| Some((r[0].as_str()?.to_owned(), clean_name(r[1].as_str()?))))
                    .filter(|(id, name)| !id.is_empty() && !name.is_empty())
                    .take(MAX_MAPPED)
                    .collect();
                if !rows.is_empty() {
                    self.last.insert(input.clone(), rows);
                }
            }
        }
    }

    fn take_prints(&mut self, v: &Value) {
        for p in v["prints"].as_array().into_iter().flatten() {
            let Some(person) = p["name"].as_str().and_then(|n| self.people.iter_mut().find(|q| same_name(&q.name, n))) else { continue };
            let vec: Vec<f32> = p["print"].as_array().into_iter().flatten().filter_map(|x| x.as_f64().map(|x| x as f32)).collect();
            if let Some(vec) = unit(vec) {
                person.print = Some(Print { vec, n: u32::try_from(p["n"].as_u64().unwrap_or(1)).unwrap_or(1).clamp(1, crate::voice::MAX_WEIGHT) });
            }
        }
    }

    /// What is wrong with the saved files, in a sentence, or `None`.
    pub fn problem(&self) -> Option<&str> {
        self.problem.as_deref()
    }

    /// Forget that there was a problem (the operator has seen it).
    pub fn clear_problem(&mut self) {
        self.problem = None;
    }

    pub fn folder(&self) -> &Path {
        &self.dir
    }

    /// `(name, has a print)` of everybody, in the order they were added.
    pub fn people(&self) -> Vec<(&str, bool)> {
        self.people.iter().map(|p| (p.name.as_str(), p.print.is_some())).collect()
    }

    /// How many voice prints are stored.
    pub fn prints(&self) -> usize {
        self.people.iter().filter(|p| p.print.is_some()).count()
    }

    /// `(name, print)` of everybody who has one, for matching.
    pub fn voices(&self) -> Vec<(&str, &[f32])> {
        self.people.iter().filter_map(|p| p.print.as_ref().map(|pr| (p.name.as_str(), pr.vec.as_slice()))).collect()
    }

    /// The roster's own spelling of `raw` (cleaned), when it is already there.
    pub fn known(&self, raw: &str) -> Option<&str> {
        let name = clean_name(raw);
        self.people.iter().find(|p| same_name(&p.name, &name)).map(|p| p.name.as_str())
    }

    /// Take a name in: cleaned, and the same person as one already there when they [`same_name`]. Returns the name as kept (the roster's spelling when the
    /// person was there). Saves.
    pub fn add(&mut self, raw: &str) -> Result<String, NotTaken> {
        let name = clean_name(raw);
        if name.is_empty() {
            return Err(NotTaken::Empty);
        }
        if let Some(p) = self.people.iter().find(|p| same_name(&p.name, &name)) {
            return Ok(p.name.clone());
        }
        if self.people.len() >= MAX_PEOPLE {
            return Err(NotTaken::Full);
        }
        self.people.push(Person { name: name.clone(), print: None });
        self.save();
        Ok(name)
    }

    /// Fold a voice (a unit print) into the named person's: the first sample becomes the print, later ones refine it. Only a name that is in the roster has
    /// one; for any other it does nothing. Saves. Whether it was kept.
    pub fn learn(&mut self, name: &str, voice: &[f32]) -> bool {
        let Some(person) = self.people.iter_mut().find(|p| same_name(&p.name, name)) else { return false };
        match &mut person.print {
            Some(p) => p.blend(voice),
            None => match unit(voice.to_vec()) {
                Some(v) => person.print = Some(Print::new(v)),
                None => return false,
            },
        }
        self.save();
        true
    }

    /// Remember that, on audio input `input`, speaker `id` was called `name`. Saves.
    pub fn remember(&mut self, input: i64, id: &str, name: &str) {
        let key = input.to_string();
        if input <= 0 || id.is_empty() || name.is_empty() || (!self.last.contains_key(&key) && self.last.len() >= MAX_INPUTS) {
            return;
        }
        let rows = self.last.entry(key).or_default();
        if let Some(r) = rows.iter_mut().find(|(i, _)| i == id) {
            name.clone_into(&mut r.1);
        } else if rows.len() < MAX_MAPPED {
            rows.push((id.to_owned(), name.to_owned()));
        } else {
            return;
        }
        self.save();
    }

    /// What the last session on audio input `input` called its speakers, `(speaker id, name)`.
    pub fn last(&self, input: i64) -> Vec<(String, String)> {
        self.last.get(&input.to_string()).cloned().unwrap_or_default()
    }

    /// Call a saved person something else, keeping their voice print and putting the new name in every last mapping. A `to` that is somebody else already
    /// saved makes the two one person, in that spelling, with that person's print if they have one. The name as kept, or `None` when nobody is saved as
    /// `from` or `to` is nothing once cleaned. Saves.
    pub fn rename(&mut self, from: &str, to: &str) -> Option<String> {
        let to = clean_name(to);
        let mine = self.people.iter().position(|p| same_name(&p.name, from))?;
        if to.is_empty() {
            return None;
        }
        let other = self.people.iter().position(|p| same_name(&p.name, &to)).filter(|i| *i != mine);
        let kept = if let Some(other) = other {
            let print = self.people[mine].print.take();
            let there = &mut self.people[other];
            there.print = there.print.take().or(print);
            let kept = there.name.clone();
            self.people.remove(mine);
            kept
        } else {
            self.people[mine].name.clone_from(&to);
            to
        };
        for (_, name) in self.last.values_mut().flatten() {
            if same_name(name, from) {
                name.clone_from(&kept);
            }
        }
        self.save();
        Some(kept)
    }

    /// Take a person out: the name, the print and the name in every last mapping. Whether there was such a person. Saves.
    pub fn forget(&mut self, name: &str) -> bool {
        let before = self.people.len();
        self.people.retain(|p| !same_name(&p.name, name));
        let was = self.people.len() != before;
        for rows in self.last.values_mut() {
            rows.retain(|(_, n)| !same_name(n, name));
        }
        self.last.retain(|_, rows| !rows.is_empty());
        self.save();
        was
    }

    /// Take everybody out. Saves.
    pub fn forget_all(&mut self) {
        self.people.clear();
        self.last.clear();
        self.save();
    }

    /// Write both files. `false` when that failed; the roster in memory is still right, and the panel is told.
    pub fn save(&mut self) -> bool {
        let roster = json!({
            "version": 1,
            "people": self.people.iter().map(|p| json!({"name": p.name})).collect::<Vec<_>>(),
            "last": self.last.iter().map(|(k, rows)| (k.clone(), json!(rows.iter().map(|(i, n)| json!([i, n])).collect::<Vec<_>>()))).collect::<serde_json::Map<_, _>>(),
        });
        let prints = json!({
            "version": 1,
            "prints": self.people.iter().filter_map(|p| p.print.as_ref().map(|pr| json!({"name": p.name, "n": pr.n, "print": pr.vec}))).collect::<Vec<_>>(),
        });
        let done = write(&self.dir, ROSTER, &roster) && write(&self.dir, PRINTS, &prints);
        if !done {
            self.problem = Some("The speaker names could not be saved. Check that the server can write to its data folder.".to_owned());
        }
        done
    }
}

/// `Ok(None)` for a file that is not there, `Err` for one that cannot be read as the JSON object it should be.
fn read(path: &Path) -> Result<Option<Value>, ()> {
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice::<Value>(&bytes).ok().filter(Value::is_object).map(Some).ok_or(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(()),
    }
}

/// `value` as `dir/name`, through a temporary file, with only the server's account allowed to read it.
fn write(dir: &Path, name: &str, value: &Value) -> bool {
    let attempt = || -> std::io::Result<()> {
        create_dir(dir)?;
        let tmp = dir.join(format!("{name}.tmp"));
        let mut file = open_private(&tmp)?;
        file.write_all(value.to_string().as_bytes())?;
        file.sync_all()?;
        std::fs::rename(&tmp, dir.join(name))
    };
    attempt().is_ok()
}

#[cfg(unix)]
fn create_dir(dir: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)
}

#[cfg(not(unix))]
fn create_dir(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)
}

#[cfg(unix)]
fn open_private(path: &Path) -> std::io::Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(path)
}

#[cfg(not(unix))]
fn open_private(path: &Path) -> std::io::Result<std::fs::File> {
    std::fs::OpenOptions::new().write(true).create(true).truncate(true).open(path)
}
