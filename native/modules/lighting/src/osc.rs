//! A minimal OSC 1.0 message encoder for the lighting programs that speak OSC (Vista, Lightkey): string and float32 arguments, over UDP.

pub enum Arg<'a> {
    Str(&'a str),
    Float(f32),
}

/// OSC pads every string with one to four zero bytes so its length is a multiple of four.
fn pad(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend_from_slice(bytes);
    out.extend(std::iter::repeat_n(0u8, 4 - bytes.len() % 4));
}

/// An OSC message. A string argument is an OSC string (`s`), a float a 32-bit float (`f`).
pub fn message(address: &str, args: &[Arg]) -> Vec<u8> {
    let tags: String = args.iter().map(|a| if matches!(a, Arg::Str(_)) { 's' } else { 'f' }).collect();
    let mut out = Vec::new();
    pad(&mut out, address.as_bytes());
    pad(&mut out, format!(",{tags}").as_bytes());
    for a in args {
        match a {
            Arg::Str(s) => pad(&mut out, s.as_bytes()),
            Arg::Float(f) => out.extend_from_slice(&f.to_be_bytes()),
        }
    }
    out
}
