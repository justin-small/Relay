//! A key as people type it in Planning Center, turned into a pitch class. Anything this does not know sends nothing:
//! a wrong key is heard.

/// The longest key text read.
pub const MAX_KEY: usize = 24;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Key {
    /// The note as sent on `/key`, `Bb` or `F#m`.
    pub name: String,
    /// C = 0 up to B = 11.
    pub pc: u8,
}

/// "G", "C#", "Db", "Bbm", "F# major" and the like. A slash chord, two keys or blank is `None`.
pub fn parse(text: &str) -> Option<Key> {
    let text = text.trim();
    if text.len() > MAX_KEY {
        return None;
    }
    let mut chars = text.chars();
    let (letter, mut pc) = match chars.next()?.to_ascii_uppercase() {
        'C' => ('C', 0),
        'D' => ('D', 2),
        'E' => ('E', 4),
        'F' => ('F', 5),
        'G' => ('G', 7),
        'A' => ('A', 9),
        'B' => ('B', 11),
        _ => return None,
    };
    let mut rest = chars.as_str();
    let mut name = String::from(letter);
    for (mark, step, shown) in [('#', 1, '#'), ('♯', 1, '#'), ('b', 11, 'b'), ('♭', 11, 'b')] {
        if let Some(after) = rest.strip_prefix(mark) {
            rest = after;
            pc = (pc + step) % 12;
            name.push(shown);
            break;
        }
    }
    match rest.trim() {
        "" | "M" => {}
        "m" => name.push('m'),
        word => match word.to_ascii_lowercase().as_str() {
            "maj" | "major" => {}
            "min" | "minor" => name.push('m'),
            _ => return None,
        },
    }
    Some(Key { name, pc })
}
