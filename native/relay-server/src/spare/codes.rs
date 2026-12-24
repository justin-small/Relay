//! The one-use code that pairs a spare. Its first half is the secret; its second half is made from the main computer's public
//! key, so the spare knows it reached the right one before it says the secret, with nothing else to check by eye.

use std::time::{Duration, Instant};

use rand::Rng;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

use crate::helperhub::CODE_ALPHABET;

const HALF: usize = 12;
pub const TTL: Duration = Duration::from_secs(600);
/// Wrong codes in [`TTL`], then pairing waits.
pub const FAILS_MAX: usize = 10;

/// The half made from a public key's pin (64 hex digits).
fn mark(pin: &str) -> String {
    let sum = Sha256::digest(format!("relay-spare:{}", pin.to_ascii_lowercase()).as_bytes());
    let letter = |two: &[u8; 2]| CODE_ALPHABET.get(usize::from(u16::from_be_bytes(*two)) % CODE_ALPHABET.len()).map(|c| char::from(*c));
    sum.as_chunks::<2>().0.iter().take(HALF).filter_map(letter).collect()
}

/// A code as typed, in its two halves; `None` when it is not one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Code {
    pub secret: String,
    mark: String,
}

impl Code {
    pub fn read(typed: &str) -> Option<Self> {
        let plain: String = typed.chars().filter(|c| !c.is_whitespace() && *c != '-').take(2 * HALF + 1).collect::<String>().to_ascii_uppercase();
        if plain.len() != 2 * HALF || !plain.bytes().all(|b| CODE_ALPHABET.contains(&b)) {
            return None;
        }
        let (secret, mark) = plain.split_at(HALF);
        Some(Self { secret: secret.to_owned(), mark: mark.to_owned() })
    }

    /// Whether the computer whose key this is made the code.
    pub fn made_by(&self, pin: &str) -> bool {
        self.mark == mark(pin)
    }
}

#[derive(Default)]
pub struct Codes {
    waiting: Option<(String, Instant)>,
    fails: Vec<Instant>,
}

impl Codes {
    /// A new code in groups of four; the one before it stops working.
    pub fn make(&mut self, pin: &str) -> String {
        let mut rng = rand::rngs::OsRng;
        let secret: String = (0..HALF).filter_map(|_| CODE_ALPHABET.get(rng.gen_range(0..CODE_ALPHABET.len())).map(|c| char::from(*c))).collect();
        let whole: Vec<char> = secret.chars().chain(mark(pin).chars()).collect();
        self.waiting = Some((secret, Instant::now() + TTL));
        whole.chunks(4).map(|c| c.iter().collect::<String>()).collect::<Vec<_>>().join("-")
    }

    /// Spend the code. The error is the sentence for whoever typed it.
    pub fn spend(&mut self, secret: &str) -> Result<(), &'static str> {
        let at = Instant::now();
        self.fails.retain(|t| at.duration_since(*t) < TTL);
        if self.fails.len() >= FAILS_MAX {
            return Err("Too many wrong pairing codes. Wait ten minutes and make a new code.");
        }
        let right = self.waiting.as_ref().is_some_and(|(want, until)| *until > at && bool::from(want.as_bytes().ct_eq(secret.as_bytes())));
        if !right {
            self.fails.push(at);
            return Err("That pairing code is not right or has run out. Make a new one on the Spare server page.");
        }
        self.waiting = None;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_works_once_and_only_for_the_computer_that_made_it() {
        let (pin, other) = ("ab".repeat(32), "cd".repeat(32));
        let mut codes = Codes::default();
        let typed = codes.make(&pin);
        assert_eq!(typed.len(), 29, "{typed}");
        let code = Code::read(&format!(" {} ", typed.to_lowercase().replace('-', " "))).unwrap();
        assert!(code.made_by(&pin) && code.made_by(&pin.to_uppercase()) && !code.made_by(&other));
        assert!(codes.spend("WRONG").is_err());
        assert_eq!(codes.spend(&code.secret), Ok(()));
        assert!(codes.spend(&code.secret).is_err(), "spent");
        assert_eq!((Code::read(&typed[..28]), Code::read(&format!("{typed}A"))), (None, None));
        assert_eq!(Code::read(&typed.replace(&typed[..1], "0")), None, "no zero in the alphabet");
    }

    #[test]
    fn ten_wrong_codes_stop_even_the_right_one() {
        let mut codes = Codes::default();
        let right = Code::read(&codes.make(&"ab".repeat(32))).unwrap();
        for _ in 0..FAILS_MAX {
            assert!(codes.spend("WRONG").is_err());
        }
        assert!(codes.spend(&right.secret).unwrap_err().starts_with("Too many"));
    }
}
