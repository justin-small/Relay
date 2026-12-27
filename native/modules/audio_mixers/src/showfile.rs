//! Allen & Heath I/O patch from an exported show file (`showfile.py`): Avantis and dLive. The desks' network protocols do not expose patching, so the
//! operator exports a show (USB, or Director) and Relay reads which socket feeds each input channel, and what each patched output carries.
//!
//! A show is a `.tar.gz` with a `Show/` tree. `Show/Version.dat` names the format (Avantis `Bridge-N`, dLive `13` or `14`) and
//! `Show/Scenes/StageBoxScene65535.tar.gz` holds the live console state: one `.dat` made of labelled sections, each `u16be length` (label + NUL + payload),
//! the label, a NUL, the payload. Two sections matter here:
//!
//! * `<Group> Name Colour Manager`: `[version][k x 9-byte name][k colour bytes]`, names Latin-1, NUL terminated (bytes after the NUL are leftovers,
//!   ignored). An unnamed strip holds its own number as text.
//! * `Channel Mapper`: records `[type][u16be index]` after a version byte. Avantis: 0-95 the input sources, then outputs at fixed record
//!   numbers (below). Bridge-2 to Bridge-4 have 1830 records. Bridge-5 (firmware 2.x) has 1590: 16 new records sit just before I/O Port 1, so the I/O Port
//!   and ME outputs start 16 later, and the unused tail is shorter. dLive: 128 inputs of `[active][A][B][C][D]`.
//!
//! Layouts come from the published reverse-engineering notes (github.com/michaelkeithlewis/show-file-skills) and were checked against five real Avantis
//! exports (Bridge-2, Bridge-3 and Bridge-4): the input patch matches the one the desk shows. Bridge-5 was worked out from the factory shows that come with
//! Director V2.03, then checked by saving a Bridge-4 show again from that Director: every input and output, I/O Port 1's included, read the same. The dLive layout has not been checked against a real export
//! here, so its rows say `verified: false`. A file this module does not know (another version, another record count, another desk) is refused with a
//! sentence, never guessed at, and reading never writes anything. Nothing is ever extracted to disk, so a hostile path in the archive goes nowhere.

use std::cell::Cell;
use std::io::{self, Read};
use std::rc::Rc;

use flate2::read::GzDecoder;
use serde_json::{json, Value};

pub const MAX_UPLOAD: usize = 64 * 1024 * 1024;
/// What a gzip stream may expand to before we stop reading it.
pub const MAX_UNPACKED: usize = 192 * 1024 * 1024;
pub const MAX_SCENE: usize = 4 * 1024 * 1024;
pub const MAX_DAT: usize = 8 * 1024 * 1024;
/// The desks whose shows are read.
pub const MODELS: [&str; 2] = ["avantis", "dlive"];
pub const SCENE_NAME: &str = "StageBoxScene65535";
pub const AVANTIS_RECORDS: usize = 1830;
pub const AVANTIS_RECORDS_BRIDGE_5: usize = 1590;
pub const AVANTIS_VERSIONS: [&str; 4] = ["Bridge-2", "Bridge-3", "Bridge-4", "Bridge-5"];
pub const DLIVE_VERSIONS: [&str; 2] = ["13", "14"];
pub const DLIVE_INPUTS: usize = 128;
pub const DLIVE_MAPPER_LEN: usize = 0x288C;
pub const NONE_AVANTIS: u8 = 0x11;
pub const NONE_DLIVE: u8 = 0x14;

const NAME_LABELS: [(&str, &str); 8] = [
    ("in", "Input Channel"),
    ("group", "Mono Group Channel"),
    ("sgroup", "Stereo Group Channel"),
    ("aux", "Mono Aux Channel"),
    ("saux", "Stereo Aux Channel"),
    ("main", "Main Channel"),
    ("matrix", "Mono Matrix Channel"),
    ("smatrix", "Stereo Matrix Channel"),
];

/// A sentence for the operator: why this file cannot be read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShowFileError(pub String);

impl std::fmt::Display for ShowFileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

type Res<T> = Result<T, ShowFileError>;

fn err<T>(text: impl Into<String>) -> Res<T> {
    Err(ShowFileError(text.into()))
}

const NOT_A_SHOW: &str = "That is not a show file: it is not a .tar.gz archive Relay can read.";

/// A gzip stream that stops once it has produced more than `limit` bytes: a decompression bomb.
struct Capped<R: Read> {
    gz: GzDecoder<R>,
    left: i64,
    blown: Rc<Cell<bool>>,
}

impl<R: Read> Read for Capped<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.gz.read(buf)?;
        self.left -= n as i64;
        if self.left < 0 {
            self.blown.set(true);
            return Err(io::Error::other("too large"));
        }
        Ok(n)
    }
}

fn octal(field: &[u8]) -> Option<u64> {
    if field.first().is_some_and(|b| b & 0x80 != 0) {
        // Base-256, as GNU tar writes a size too large for octal.
        let mut v = u64::from(field[0] & 0x7F);
        for b in &field[1..] {
            v = v.checked_mul(256)?.checked_add(u64::from(*b))?;
        }
        return Some(v);
    }
    let text: String = field.iter().take_while(|b| **b != 0).map(|b| *b as char).collect();
    let text = text.trim();
    if text.is_empty() { Some(0) } else { u64::from_str_radix(text, 8).ok() }
}

fn cstr(field: &[u8]) -> String {
    String::from_utf8_lossy(&field[..field.iter().position(|b| *b == 0).unwrap_or(field.len())]).into_owned()
}

fn read_full<R: Read>(r: &mut R, buf: &mut [u8]) -> io::Result<usize> {
    let mut got = 0;
    while got < buf.len() {
        let n = r.read(&mut buf[got..])?;
        if n == 0 {
            break;
        }
        got += n;
    }
    Ok(got)
}

fn skip<R: Read>(r: &mut R, n: u64) -> io::Result<()> {
    let copied = io::copy(&mut r.take(n), &mut io::sink())?;
    if copied < n { Err(io::ErrorKind::UnexpectedEof.into()) } else { Ok(()) }
}

fn pax(data: &[u8]) -> (Option<String>, Option<u64>) {
    let (mut path, mut size) = (None, None);
    let mut rest = data;
    while !rest.is_empty() {
        let Some(sp) = rest.iter().position(|b| *b == b' ') else { break };
        let Some(len) = std::str::from_utf8(&rest[..sp]).ok().and_then(|s| s.parse::<usize>().ok()) else { break };
        if len <= sp + 1 || len > rest.len() {
            break;
        }
        let record = &rest[sp + 1..len];
        let record = record.strip_suffix(b"\n").unwrap_or(record);
        if let Some(eq) = record.iter().position(|b| *b == b'=') {
            let (k, v) = (&record[..eq], String::from_utf8_lossy(&record[eq + 1..]).into_owned());
            match k {
                b"path" => path = Some(v),
                b"size" => size = v.parse().ok(),
                _ => {}
            }
        }
        rest = &rest[len..];
    }
    (path, size)
}

fn header_ok(h: &[u8]) -> bool {
    let Some(stored) = octal(&h[148..156]) else { return false };
    let unsigned: u64 = h.iter().enumerate().map(|(i, b)| if (148..156).contains(&i) { 32 } else { u64::from(*b) }).sum();
    let signed: i64 = h.iter().enumerate().map(|(i, b)| if (148..156).contains(&i) { 32 } else { i64::from(*b as i8) }).sum();
    stored == unsigned || i64::try_from(stored).ok() == Some(signed)
}

/// The files of a `.tar.gz` that `wanted(name, size)` returns a size cap for (or 0 to skip), in memory only, in the order they come.
fn walk(data: &[u8], wanted: &dyn Fn(&str, u64) -> usize, limit: usize) -> Res<Vec<(String, Vec<u8>)>> {
    let blown = Rc::new(Cell::new(false));
    let mut r = Capped { gz: GzDecoder::new(data), left: limit as i64, blown: Rc::clone(&blown) };
    let result = walk_tar(&mut r, wanted);
    if blown.get() {
        return err("That archive expands to far more than a show file does.");
    }
    result
}

fn walk_tar<R: Read>(r: &mut R, wanted: &dyn Fn(&str, u64) -> usize) -> Res<Vec<(String, Vec<u8>)>> {
    let mut found: Vec<(String, Vec<u8>)> = Vec::new();
    let mut first = true;
    let (mut long_name, mut pax_path, mut pax_size): (Option<String>, Option<String>, Option<u64>) = (None, None, None);
    loop {
        let mut h = [0u8; 512];
        let got = read_full(r, &mut h).map_err(|_| ShowFileError(NOT_A_SHOW.to_owned()))?;
        let end = |first: bool| if first { err(NOT_A_SHOW) } else { Ok(()) };
        if got < 512 {
            // An archive of nothing, or one cut in the middle of a header: refused at the start, the end of the files after it.
            end(first)?;
            break;
        }
        if h.iter().all(|b| *b == 0) {
            break; // the end of the archive (an archive of nothing but this has no files)
        }
        if !header_ok(&h) {
            end(first)?;
            break;
        }
        first = false;
        let flag = h[156];
        let size = pax_size.take().or_else(|| octal(&h[124..136])).ok_or_else(|| ShowFileError(NOT_A_SHOW.to_owned()))?;
        let padded = size.div_ceil(512) * 512;
        let bad = |_| ShowFileError(NOT_A_SHOW.to_owned());
        match flag {
            b'L' | b'x' => {
                // A long name, or extended attributes, for the next file.
                if size > 1 << 20 {
                    return err(NOT_A_SHOW);
                }
                let mut body = vec![0u8; usize::try_from(padded).unwrap_or(0)];
                r.read_exact(&mut body).map_err(bad)?;
                body.truncate(usize::try_from(size).unwrap_or(0));
                if flag == b'L' {
                    long_name = Some(cstr(&body));
                } else {
                    let (p, s) = pax(&body);
                    pax_path = p.or(pax_path.take());
                    pax_size = s;
                }
                continue;
            }
            b'g' | b'K' => {
                skip(r, padded).map_err(bad)?;
                continue;
            }
            _ => {}
        }
        let mut name = cstr(&h[0..100]);
        if &h[257..262] == b"ustar" {
            let prefix = cstr(&h[345..500]);
            if !prefix.is_empty() {
                name = format!("{prefix}/{name}");
            }
        }
        if let Some(n) = pax_path.take().or_else(|| long_name.take()) {
            name = n;
        }
        long_name = None;
        let regular = matches!(flag, b'0' | 0 | b'7');
        let name = name.trim_start_matches(['.', '/']).to_owned();
        let cap = if regular { wanted(&name, size) } else { 0 };
        if cap > 0 && size <= cap as u64 {
            let mut body = vec![0u8; usize::try_from(size).unwrap_or(0)];
            r.read_exact(&mut body).map_err(bad)?;
            skip(r, padded - size).map_err(bad)?;
            match found.iter_mut().find(|(n, _)| *n == name) {
                Some(slot) => slot.1 = body,
                None => found.push((name, body)),
            }
        } else {
            skip(r, padded).map_err(bad)?;
        }
    }
    Ok(found)
}

// -- sections -------------------------------------------------------------------------------------------------------------------
fn find(hay: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    hay.get(from..)?.windows(needle.len()).position(|w| w == needle).map(|p| p + from)
}

/// The payload of the section called `label`. The u16be before the label counts label + NUL + payload.
pub fn section<'a>(dat: &'a [u8], label: &str) -> Option<&'a [u8]> {
    let mut key = label.as_bytes().to_vec();
    key.push(0);
    let mut from = 0;
    while let Some(a) = find(dat, &key, from) {
        if a < 2 {
            break;
        }
        let n = usize::from(u16::from_be_bytes([dat[a - 2], dat[a - 1]]));
        if key.len() <= n && a - 2 + 2 + n <= dat.len() {
            return Some(&dat[a + key.len()..a + n]);
        }
        from = a + 1;
    }
    None
}

fn label_of(group: &str) -> &'static str {
    NAME_LABELS.iter().find(|(g, _)| *g == group).map_or("", |(_, l)| l)
}

/// The strip names of a group: 9-byte Latin-1 slots. Empty when the group is not in the file.
fn names(dat: &[u8], group: &str) -> Vec<String> {
    let Some(p) = section(dat, &format!("{} Name Colour Manager", label_of(group))) else { return Vec::new() };
    if p.len() < 11 || (p.len() - 1) % 10 != 0 {
        return Vec::new();
    }
    (0..(p.len() - 1) / 10)
        .map(|k| {
            let raw = &p[1 + 9 * k..10 + 9 * k];
            let end = raw.iter().position(|b| *b == 0).unwrap_or(raw.len());
            raw[..end].iter().map(|b| *b as char).collect::<String>().trim().to_owned()
        })
        .collect()
}

/// Strip `n` (1-based) named, or `""` when it holds only its own number (what an unnamed strip stores).
fn name_of(table: &[String], n: usize) -> String {
    let got = if n > 0 { table.get(n - 1).cloned().unwrap_or_default() } else { String::new() };
    if got == n.to_string() { String::new() } else { got }
}

fn src(kind: &str, port: Option<i64>, socket: i64, label: &str) -> Value {
    json!({"kind": kind, "port": port, "socket": socket, "label": label})
}

// -- Avantis --------------------------------------------------------------------------------------------------------------------
fn avantis_source(t: u8, i: i64) -> Value {
    match t {
        0x00 if i < 12 => src("local", None, i + 1, &format!("Local XLR {}", i + 1)),
        0x00 => src("local", None, i + 1, &if i < 14 { format!("Local AES {}", if i == 12 { 'L' } else { 'R' }) } else { format!("Local {}", i + 1) }),
        0x01 | 0x02 => src("io_port", Some(i64::from(t)), i + 1, &format!("I/O Port {t} socket {}", i + 1)),
        0x03 => src("slink", None, i + 1, &format!("SLink socket {}", i + 1)),
        0x25 => src("usb", None, i, &format!("USB {i}")),
        0x26 => src("generator", None, i, "Signal generator"),
        _ => src("other", None, i, &format!("Source type 0x{t:02X} index {i}")),
    }
}

/// What a source is called, for a patch read from the desk itself.
pub(crate) fn avantis_source_label(kind: u8, index: u16) -> String {
    avantis_source(kind, i64::from(index))["label"].as_str().unwrap_or_default().to_owned()
}

fn stereo(i: i64) -> (i64, char) {
    (i / 2 + 1, if i % 2 == 0 { 'L' } else { 'R' })
}

/// What an Avantis output record plays: a bus (with its name), an input's direct out, PAFL, and so on.
fn bus_label(t: u8, i: i64, tables: &[(&str, Vec<String>)]) -> String {
    let named = |base: &str, n: i64, table: &str, leg: Option<char>| {
        let nm = tables.iter().find(|(g, _)| *g == table).map_or_default(|(_, t)| name_of(t, usize::try_from(n).unwrap_or(0)));
        let leg = leg.map_or(String::new(), |l| format!(" {l}"));
        format!("{base} {n}{leg}{}", if nm.is_empty() { String::new() } else { format!(" ({nm})") })
    };
    match t {
        0x09 => named("Mono Group", i + 1, "group", None),
        0x0A => {
            let (n, leg) = stereo(i);
            named("Stereo Group", n, "sgroup", Some(leg))
        }
        0x0B => named("Mono Aux", i + 1, "aux", None),
        0x0C => {
            let (n, leg) = stereo(i);
            named("Stereo Aux", n, "saux", Some(leg))
        }
        0x0D => match i {
            0 => "Main L".to_owned(),
            1 => "Main R".to_owned(),
            2 => "Main M".to_owned(),
            _ => format!("Main {i}"),
        },
        0x0E => named("Mono Matrix", i + 1, "matrix", None),
        0x0F => {
            let (n, leg) = stereo(i);
            named("Stereo Matrix", n, "smatrix", Some(leg))
        }
        0x04 => named("Direct out of input", i + 1, "in", None),
        0x05 | 0x06 => named(&format!("Insert {} send of input", t - 4), i + 1, "in", None),
        0x10 => format!("PAFL {}{}", if i >= 2 { "2 " } else { "" }, if i % 2 == 0 { 'L' } else { 'R' }),
        0x1B => format!("Monitor bus {}", i + 1),
        0x19 => format!("FX rack output {}", i + 1),
        _ => format!("type 0x{t:02X} index {i}"),
    }
}

/// The record of I/O Port 1's first socket before Bridge-5; it and every output after it move together.
const AVANTIS_PORT_1: usize = 1242;

/// Output destinations: (kind, record of socket 1, sockets, name). Record N of the first = base + N, so Local out 1 is 1061.
const AVANTIS_OUTPUTS: [(&str, usize, usize, &str); 5] = [("local", 1061, 16, "Local out"), ("slink", 1077, 128, "SLink out"), ("io_port", AVANTIS_PORT_1, 128, "I/O Port 1 out"), ("io_port", 1370, 128, "I/O Port 2 out"), ("me", 1498, 40, "ME out")];

fn avantis(dat: &[u8], version: &str) -> Res<Value> {
    let Some(p) = section(dat, "Channel Mapper") else { return err("This scene has no Channel Mapper section, so there is no patch to read.") };
    // How many records this format has, and how much later than before its I/O Port and ME outputs start.
    let (records, moved) = if version == "Bridge-5" { (AVANTIS_RECORDS_BRIDGE_5, 16) } else { (AVANTIS_RECORDS, 0) };
    if p.len() != 1 + 3 * records {
        return err(format!("This Avantis show ({version}) stores {} patch records, not the {records} Relay knows. It is probably from newer firmware: nothing was read.", (p.len().max(1) - 1) / 3));
    }
    let rec: Vec<(u8, i64)> = (0..records).map(|k| (p[1 + 3 * k], (i64::from(p[2 + 3 * k]) << 8) | i64::from(p[3 + 3 * k]))).collect();
    let tables: Vec<(&str, Vec<String>)> = NAME_LABELS.iter().map(|(g, _)| (*g, names(dat, g))).collect();
    let in_names = &tables[0].1;
    let mut inputs = Vec::new();
    for n in 1..=96usize {
        let (t, i) = rec[n - 1];
        if t == NONE_AVANTIS {
            continue;
        }
        let nm = name_of(in_names, n);
        #[allow(clippy::redundant_clone, reason = "`nm` is read again by `named` in the same macro call")]
        inputs.push(json!({"channel": n, "name": if nm.is_empty() { n.to_string() } else { nm.clone() }, "named": !nm.is_empty(), "source": avantis_source(t, i)}));
    }
    let mut outputs = Vec::new();
    for (kind, first, count, label) in AVANTIS_OUTPUTS {
        let port = if label.contains("Port 1") { Some(1) } else if label.contains("Port 2") { Some(2) } else { None };
        let first = if first >= AVANTIS_PORT_1 { first + moved } else { first };
        for s in 1..=count {
            let (t, i) = rec[first + s - 1];
            if t == NONE_AVANTIS {
                continue;
            }
            outputs.push(json!({"destination": format!("{label} {s}"), "kind": kind, "port": port, "socket": s, "carries": bus_label(t, i, &tables)}));
        }
    }
    Ok(json!({"family": "avantis", "firmware": version, "verified": true, "inputs": inputs, "outputs": outputs}))
}

// -- dLive ----------------------------------------------------------------------------------------------------------------------
fn dlive_source(t: u8, i: i64) -> Value {
    match t {
        0x00 => src("stagebox", None, i + 1, &format!("MixRack socket {}", i + 1)),
        0x01 if i < 12 => src("local", None, i + 1, &format!("Surface local {}", i + 1)),
        0x01 if i < 44 => src("stagebox", None, i - 11, &format!("Surface DX 5/6 socket {}", i - 11)),
        0x01 if i < 172 => src("io_port", Some(4), i - 43, &format!("Surface I/O Port 4 socket {}", i - 43)),
        0x01 if i < 300 => src("io_port", Some(5), i - 171, &format!("Surface I/O Port 5 socket {}", i - 171)),
        0x01 => src("usb", None, i - 299, &format!("USB {}", i - 299)),
        0x02..=0x04 => src("io_port", Some(i64::from(t) - 1), i + 1, &format!("MixRack I/O Port {} socket {}", t - 1, i + 1)),
        0x05 | 0x06 => src("stagebox", None, i + 1, &format!("DX {}/{} socket {}", if t == 5 { 1 } else { 3 }, if t == 5 { 2 } else { 4 }, i + 1)),
        0x2A => src("generator", None, i, "Signal generator"),
        _ => src("other", None, i, &format!("Source type 0x{t:02X} index {i}")),
    }
}

fn dlive(dat: &[u8], version: &str) -> Res<Value> {
    let Some(p) = section(dat, "Channel Mapper") else { return err("This scene has no Channel Mapper section, so there is no patch to read.") };
    if p.len() != DLIVE_MAPPER_LEN || p[0] != 6 {
        return err(format!("This dLive show ({version}) has a patch section Relay does not know (version {}, {} bytes): nothing was read.", p.first().map_or("?".to_owned(), ToString::to_string), p.len()));
    }
    let table = names(dat, "in");
    let mut inputs = Vec::new();
    for n in 1..=DLIVE_INPUTS {
        let at = 1 + 13 * (n - 1);
        let active = usize::from(p[at]);
        let refs: Vec<(u8, i64)> = (0..4).map(|k| (p[at + 1 + 3 * k], (i64::from(p[at + 2 + 3 * k]) << 8) | i64::from(p[at + 3 + 3 * k]))).collect();
        let (t, i) = refs[if (1..=4).contains(&active) { active - 1 } else { 0 }];
        if t == NONE_DLIVE {
            continue;
        }
        let nm = name_of(&table, n);
        #[allow(clippy::redundant_clone, reason = "`nm` is read again by `named` in the same macro call")]
        inputs.push(json!({"channel": n, "name": if nm.is_empty() { n.to_string() } else { nm.clone() }, "named": !nm.is_empty(), "source": dlive_source(t, i)}));
    }
    Ok(json!({"family": "dlive", "firmware": version, "verified": false, "inputs": inputs, "outputs": []}))
}

// -- entry ----------------------------------------------------------------------------------------------------------------------
fn scene(data: &[u8]) -> Res<Vec<u8>> {
    let got = walk(data, &|n, _| if n.ends_with(".dat") { MAX_DAT } else { 0 }, MAX_DAT * 2)?;
    match got.into_iter().next() {
        Some((_, dat)) => Ok(dat),
        None => err("That scene archive holds no scene data."),
    }
}

/// The patch of an uploaded show, as `{family, firmware, verified, inputs, outputs}`; a [`ShowFileError`] if it is not one Relay can read. Takes the whole
/// show, a `.tar.gz` with `Show/Version.dat` in it.
pub fn read(data: &[u8]) -> Res<Value> {
    if data.is_empty() {
        return err("Nothing was sent.");
    }
    if data.len() > MAX_UPLOAD {
        return err("That file is too large to be a show.");
    }
    if data[..2.min(data.len())] != [0x1f, 0x8b] {
        return err("That is not a show file: Allen & Heath shows are .tar.gz archives. Zip files and Qu shows are not supported yet.");
    }
    let scene_archive = format!("Show/Scenes/{SCENE_NAME}.tar.gz");
    let wanted = |name: &str, _size: u64| {
        if name == "Show/Version.dat" {
            64
        } else if name == scene_archive {
            MAX_SCENE
        } else if name.ends_with(&format!("{SCENE_NAME}.dat")) {
            MAX_DAT
        } else {
            0
        }
    };
    let files = walk(data, &wanted, MAX_UNPACKED)?;
    let get = |n: &str| files.iter().find(|(k, _)| k == n).map(|(_, v)| v);
    let version = get("Show/Version.dat").map_or(String::new(), |v| String::from_utf8_lossy(&v.iter().filter(|b| b.is_ascii()).copied().collect::<Vec<u8>>()).trim().to_owned());
    let dat = if let Some(archive) = get(&scene_archive) {
        scene(archive)?
    } else {
        match files.iter().find(|(k, _)| k.ends_with(".dat") && k.contains(SCENE_NAME)) {
            Some((_, v)) => v.clone(),
            None if get("Show/Version.dat").is_some() => return err("This show has no live scene (StageBoxScene65535), so there is no patch to read. Save the show again on the desk and export it."),
            None => return err("That archive is not an Avantis or dLive show: it has no Show/Version.dat. Qu shows are not supported yet."),
        }
    };
    if dat.len() > MAX_DAT {
        return err("That scene is too large to be a show's.");
    }
    if AVANTIS_VERSIONS.contains(&version.as_str()) {
        return avantis(&dat, &version);
    }
    if DLIVE_VERSIONS.contains(&version.as_str()) {
        return dlive(&dat, &version);
    }
    if version.starts_with("Bridge-") {
        return err(format!("This Avantis show is format {version}, which Relay has not been checked against (it reads {}). Nothing was read.", AVANTIS_VERSIONS.join(", ")));
    }
    if version.is_empty() {
        return err("A scene file alone does not say which desk it is from. Upload the whole show (the .tar.gz with Show/Version.dat in it).");
    }
    err(format!("Show format '{}' is not one Relay reads (Avantis Bridge-2 to Bridge-5, dLive 13 and 14). Nothing was read.", version.chars().take(20).collect::<String>()))
}

/// Read an archive's wanted files with another cap (the test of the decompression limit).
pub fn walk_limited(data: &[u8], limit: usize) -> Result<usize, ShowFileError> {
    walk(data, &|_, _| 0, limit).map(|f| f.len())
}

// -- what is kept ---------------------------------------------------------------------------------------------------------------
fn s(v: &Value, n: usize) -> String {
    v.as_str().map_or_default(|t| t.chars().take(n).collect())
}

fn n(v: &Value, hi: i64) -> i64 {
    match v {
        Value::Number(x) if x.is_i64() || x.is_u64() => x.as_i64().filter(|i| (0..=hi).contains(i)).unwrap_or(0),
        _ => 0,
    }
}

fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(x) => x.as_f64() != Some(0.0),
        Value::String(t) => !t.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// A stored patch read back from the config file: the same shape [`read`] makes, bounded, or `None`.
pub fn clean_patch(raw: &Value) -> Option<Value> {
    let family = raw.get("family")?.as_str().filter(|f| MODELS.contains(f))?;
    let mut ins = Vec::new();
    let mut outs = Vec::new();
    for r in raw["inputs"].as_array().into_iter().flatten().take(DLIVE_INPUTS) {
        let Some(src) = r.get("source").filter(|x| x.is_object()) else { continue };
        let port = n(&src["port"], 9);
        ins.push(json!({"channel": n(&r["channel"], 512), "name": s(&r["name"], 16), "named": truthy(&r["named"]),
            "source": {"kind": s(&src["kind"], 16), "port": if port != 0 { json!(port) } else { Value::Null }, "socket": n(&src["socket"], 4096), "label": s(&src["label"], 80)}}));
    }
    for r in raw["outputs"].as_array().into_iter().flatten().take(512) {
        if r.is_object() {
            let port = n(&r["port"], 9);
            outs.push(json!({"destination": s(&r["destination"], 80), "kind": s(&r["kind"], 16), "port": if port != 0 { json!(port) } else { Value::Null }, "socket": n(&r["socket"], 4096), "carries": s(&r["carries"], 80)}));
        }
    }
    let read_at = match &raw["read_at"] {
        v @ Value::Number(_) => v.clone(),
        _ => json!(0),
    };
    Some(json!({"family": family, "firmware": s(&raw["firmware"], 20), "verified": truthy(&raw["verified"]), "file": s(&raw["file"], 120), "read_at": read_at, "inputs": ins, "outputs": outs}))
}
