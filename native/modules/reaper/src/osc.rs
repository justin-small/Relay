//! OSC 1.0 for the REAPER module (`osc.py`): encode a message and decode what REAPER sends back (messages and bundles).
//!
//! Only the argument types REAPER's stock pattern file uses are understood: int32 (`i`), float32 (`f`) and string (`s`). A packet that does not parse is
//! dropped whole; nothing here panics on bad input. Part of this module, so no other module reaches into it.

/// Bundles inside bundles; REAPER sends one level.
pub const MAX_DEPTH: usize = 4;

/// One OSC argument.
#[derive(Clone, Debug, PartialEq)]
pub enum Arg {
    Int(i32),
    Float(f32),
    Str(String),
}

impl Arg {
    /// The number an int or a float is, `None` for a string.
    pub fn num(&self) -> Option<f64> {
        match self {
            Self::Int(i) => Some(f64::from(*i)),
            Self::Float(f) => Some(f64::from(*f)),
            Self::Str(_) => None,
        }
    }

    pub fn text(&self) -> Option<&str> {
        match self {
            Self::Str(s) => Some(s),
            _ => None,
        }
    }
}

impl From<i32> for Arg {
    fn from(v: i32) -> Self {
        Self::Int(v)
    }
}

impl From<f32> for Arg {
    fn from(v: f32) -> Self {
        Self::Float(v)
    }
}

impl From<&str> for Arg {
    fn from(v: &str) -> Self {
        Self::Str(v.to_owned())
    }
}

/// A message as it was read: its address and arguments.
pub type Message = (String, Vec<Arg>);

fn pad(out: &mut Vec<u8>, b: &[u8]) {
    out.extend_from_slice(b);
    out.resize(out.len() + 4 - b.len() % 4, 0);
}

/// An OSC message: a string is an OSC string, an int an int32, a float a float32.
pub fn message(address: &str, args: &[Arg]) -> Vec<u8> {
    let mut tags = String::from(",");
    let mut body = Vec::new();
    for a in args {
        match a {
            Arg::Str(s) => {
                tags.push('s');
                pad(&mut body, s.as_bytes());
            }
            Arg::Int(i) => {
                tags.push('i');
                body.extend_from_slice(&i.to_be_bytes());
            }
            Arg::Float(f) => {
                tags.push('f');
                body.extend_from_slice(&f.to_be_bytes());
            }
        }
    }
    let mut out = Vec::new();
    pad(&mut out, address.as_bytes());
    pad(&mut out, tags.as_bytes());
    out.extend_from_slice(&body);
    out
}

/// The string at `i` and where the next field starts (strings end in a zero and fill to a multiple of four).
fn string(data: &[u8], i: usize) -> Option<(String, usize)> {
    let rest = data.get(i..)?;
    let end = i + rest.iter().position(|b| *b == 0)?;
    Some((String::from_utf8_lossy(&data[i..end]).into_owned(), (end / 4 + 1) * 4))
}

fn word(data: &[u8], i: usize) -> Option<[u8; 4]> {
    data.get(i..i + 4)?.try_into().ok()
}

fn read_message(data: &[u8]) -> Option<Message> {
    let (address, mut i) = string(data, 0)?;
    if !address.starts_with('/') {
        return None;
    }
    if i >= data.len() {
        return Some((address, Vec::new()));
    }
    let (tags, next) = string(data, i)?;
    i = next;
    let tags = tags.strip_prefix(',')?;
    let mut args = Vec::new();
    for t in tags.chars() {
        match t {
            's' => {
                let (v, next) = string(data, i)?;
                i = next;
                args.push(Arg::Str(v));
            }
            'i' => {
                args.push(Arg::Int(i32::from_be_bytes(word(data, i)?)));
                i += 4;
            }
            'f' => {
                args.push(Arg::Float(f32::from_be_bytes(word(data, i)?)));
                i += 4;
            }
            _ => return None,
        }
    }
    Some((address, args))
}

/// Every message in a packet, in order. Empty for anything malformed.
pub fn parse(data: &[u8]) -> Vec<Message> {
    parse_at(data, 0)
}

fn parse_at(data: &[u8], depth: usize) -> Vec<Message> {
    if data.starts_with(b"#bundle\0") {
        if depth >= MAX_DEPTH {
            return Vec::new();
        }
        let mut out = Vec::new();
        let mut i = 16;
        while i + 4 <= data.len() {
            let n = i32::from_be_bytes([data[i], data[i + 1], data[i + 2], data[i + 3]]);
            let Ok(n) = usize::try_from(n) else { return out };
            if n == 0 || i + 4 + n > data.len() {
                return out;
            }
            out.extend(parse_at(&data[i + 4..i + 4 + n], depth + 1));
            i += 4 + n;
        }
        return out;
    }
    read_message(data).into_iter().collect()
}
