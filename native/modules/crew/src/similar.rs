//! Python's `difflib.SequenceMatcher(None, a, b).ratio()` (Ratcliff/Obershelp), so a name match scores what it always scored.
//!
//! Like difflib with no junk and no autojunk below 200 characters: the longest matching block is found, the earliest in `a` then in `b` on a tie, and
//! the two sides on either of it are matched the same way.

fn longest(a: &[char], b: &[char], alo: usize, ahi: usize, blo: usize, bhi: usize) -> (usize, usize, usize) {
    let (mut best_i, mut best_j, mut best_k) = (alo, blo, 0);
    let mut prev = vec![0usize; b.len() + 1];
    for (i, ca) in a.iter().enumerate().take(ahi).skip(alo) {
        let mut cur = vec![0usize; b.len() + 1];
        for j in blo..bhi {
            if *ca == b[j] {
                let k = prev[j] + 1;
                cur[j + 1] = k;
                if k > best_k {
                    best_i = i + 1 - k;
                    best_j = j + 1 - k;
                    best_k = k;
                }
            }
        }
        prev = cur;
    }
    (best_i, best_j, best_k)
}

fn matches(a: &[char], b: &[char], alo: usize, ahi: usize, blo: usize, bhi: usize) -> usize {
    let (i, j, k) = longest(a, b, alo, ahi, blo, bhi);
    if k == 0 {
        return 0;
    }
    k + if alo < i && blo < j { matches(a, b, alo, i, blo, j) } else { 0 } + if i + k < ahi && j + k < bhi { matches(a, b, i + k, ahi, j + k, bhi) } else { 0 }
}

/// `2 * matches / (len a + len b)`, 1.0 for two empty strings.
pub fn ratio(a: &str, b: &str) -> f64 {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let total = a.len() + b.len();
    if total == 0 {
        return 1.0;
    }
    2.0 * matches(&a, &b, 0, a.len(), 0, b.len()) as f64 / total as f64
}
