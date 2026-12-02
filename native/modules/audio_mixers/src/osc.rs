//! OSC 1.0 for the Behringer X32 / Midas M32 and WING drivers (`osc.py`).
//!
//! Arguments: int32 (`i`), float32 (`f`), string (`s`) and blob (`b`, the X32's meter frames), plus the no-data tags `T`, `F`, `N` and `I` and the array
//! brackets `[` `]` a WING may answer with (an array's items are flattened into the argument list). A packet that does not parse is dropped whole; nothing
//! here fails on bad input. Part of this module (modules do not import each other; REAPER and lighting keep their own).

pub const MAX_DEPTH: usize = 4;

#[derive(Clone, Debug, PartialEq)]
pub enum Arg {
    Int(i32),
    Float(f32),
    Str(String),
    Blob(Vec<u8>),
    Bool(bool),
}

impl From<&str> for Arg {
    fn from(s: &str) -> Self {
        Arg::Str(s.to_owned())
    }
}

impl Arg {
    pub fn text(&self) -> Option<&str> {
        if let Arg::Str(s) = self { Some(s) } else { None }
    }

    pub fn int(&self) -> Option<i64> {
        if let Arg::Int(i) = self { Some(i64::from(*i)) } else { None }
    }

    pub fn float(&self) -> Option<f64> {
        if let Arg::Float(f) = self { Some(f64::from(*f)) } else { None }
    }

    pub fn blob(&self) -> Option<&[u8]> {
        if let Arg::Blob(b) = self { Some(b) } else { None }
    }
}

pub type Message = (String, Vec<Arg>);

fn pad(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend_from_slice(bytes);
    out.resize(out.len() + 4 - bytes.len() % 4, 0);
}

/// An OSC message: `Str` is a string, `Int` an int32, `Float` a float32, `Blob` a blob. A bool is sent as its tag with no data.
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
            Arg::Blob(b) => {
                tags.push('b');
                body.extend_from_slice(&i32::try_from(b.len()).unwrap_or(i32::MAX).to_be_bytes());
                pad_blob(&mut body, b);
            }
            Arg::Bool(v) => tags.push(if *v { 'T' } else { 'F' }),
        }
    }
    let mut out = Vec::new();
    pad(&mut out, address.as_bytes());
    pad(&mut out, tags.as_bytes());
    out.extend_from_slice(&body);
    out
}

fn pad_blob(out: &mut Vec<u8>, b: &[u8]) {
    out.extend_from_slice(b);
    let total = 4 + b.len();
    out.resize(out.len() + (4 - total % 4) % 4, 0);
}

fn string(data: &[u8], i: usize) -> Option<(String, usize)> {
    let end = i + data.get(i..)?.iter().position(|b| *b == 0)?;
    Some((String::from_utf8_lossy(&data[i..end]).into_owned(), (end / 4 + 1) * 4))
}

fn word(data: &[u8], i: usize) -> Option<[u8; 4]> {
    data.get(i..i + 4)?.try_into().ok()
}

fn one(data: &[u8]) -> Option<Message> {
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
                let (s, next) = string(data, i)?;
                args.push(Arg::Str(s));
                i = next;
            }
            'i' => {
                args.push(Arg::Int(i32::from_be_bytes(word(data, i)?)));
                i += 4;
            }
            'f' => {
                args.push(Arg::Float(f32::from_be_bytes(word(data, i)?)));
                i += 4;
            }
            'b' => {
                let n = i32::from_be_bytes(word(data, i)?);
                let n = usize::try_from(n).ok()?;
                let blob = data.get(i + 4..i + 4 + n)?;
                args.push(Arg::Blob(blob.to_vec()));
                i += 4 + n + (4 - (4 + n) % 4) % 4;
            }
            'T' | 'F' => args.push(Arg::Bool(t == 'T')),
            'N' | 'I' | '[' | ']' => {}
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
    one(data).into_iter().collect()
}
