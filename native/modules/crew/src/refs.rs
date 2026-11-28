//! Saved teams and positions are a directory ref plus a name (`refs.py`, #525): an admin pick is checked against the directory, and a typed name is matched
//! to a ref by `text::same_name` and kept as a name only when nothing matches.

use relay_core::caps::{parse_item, Described, Directory};
use relay_core::text::{same_name, squeeze};
use serde_json::Value;

use crate::store::Invalid;

/// What the admin page needs to show for one saved team or position: its current name, whether Planning Center no longer lists it, and whether it
/// was never matched to one.
pub fn flags(dir: Option<&dyn Directory>, reference: &str, name: &str) -> Described {
    match dir {
        Some(d) => d.describe(reference, name),
        None => Described { name: name.to_owned(), missing: false, unmatched: reference.is_empty() && !name.is_empty() },
    }
}

fn item_name(dir: Option<&dyn Directory>, reference: &str) -> Option<String> {
    dir?.item(reference).map(|i| i.name)
}

/// A team or position chosen on an admin page, checked: `(ref, name)`. A ref must be one the directory lists (a made-up one is refused) and the name
/// becomes the directory's own. With no ref, a typed name is matched to one and kept as a name only when nothing matches. `("", "")` is "everyone" unless
/// `required`.
pub fn clean_pick(dir: Option<&dyn Directory>, raw_ref: &Value, raw_name: &Value, kinds: &[&str], limit: usize, what: &str, required: bool) -> Result<(String, String), Invalid> {
    let low = what.to_lowercase();
    if !matches!(raw_ref, Value::Null) && raw_ref.as_str() != Some("") && !raw_ref.is_string() {
        return Err(Invalid::new(&format!("The {low} is chosen from the list.")));
    }
    if !matches!(raw_name, Value::Null | Value::String(_)) {
        return Err(Invalid::new(&format!("The {low} is text.")));
    }
    if let Some(r) = raw_ref.as_str().filter(|r| !r.is_empty()) {
        let listed = parse_item(r).filter(|(kind, _, _)| kinds.contains(kind)).and_then(|_| item_name(dir, r));
        return match listed {
            Some(name) => Ok((r.to_owned(), name)),
            None => Err(Invalid::new(&format!("Choose the {low} from the list."))),
        };
    }
    let name = squeeze(raw_name.as_str().unwrap_or(""));
    if name.chars().count() > limit {
        return Err(Invalid::new(&format!("The {low} is at most {limit} characters.")));
    }
    if name.is_empty() {
        return if required { Err(Invalid::new(&format!("Choose the {low}."))) } else { Ok((String::new(), String::new())) };
    }
    let found = dir.and_then(|d| kinds.iter().find_map(|k| d.match_name(k, &name)));
    Ok(match found.and_then(|r| item_name(dir, &r).map(|n| (r, n))) {
        Some(pair) => pair,
        None => (String::new(), name),
    })
}

/// Whether two stored teams or positions are the same one: by ref when both have one, else by name.
pub fn same_item(ref_a: &str, name_a: &str, ref_b: &str, name_b: &str) -> bool {
    if !ref_a.is_empty() && !ref_b.is_empty() {
        return ref_a == ref_b;
    }
    same_name(name_a, name_b)
}
