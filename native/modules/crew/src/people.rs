//! Crew roles and names matched to Planning Center (`people.py`, #227): the name matching, which is pure.
//!
//! A match is only made when it is confident: one person is clearly the closest, and no other account already holds that person.

use std::collections::{BTreeMap, BTreeSet};

use relay_core::text::plain;

use crate::similar::ratio;

pub const ROLE_MAX: usize = 40;
/// A first and last name must each be at least this close.
pub const CONFIDENT: f64 = 0.85;
/// And the best person must beat the runner-up by this much.
pub const MARGIN: f64 = 0.05;

/// Common short forms, so "Mike" finds "Michael". Both directions are looked up through one group.
const GROUPS: [&str; 35] = [
    "michael mike mick mickey", "william will bill billy", "robert rob bob bobby", "richard rick dick rich", "james jim jimmy", "john jon johnny",
    "joseph joe joey", "thomas tom tommy", "daniel dan danny", "matthew matt", "christopher chris", "nicholas nick", "anthony tony", "andrew andy drew",
    "elizabeth liz beth betty lizzie", "katherine catherine kate katie kathy cathy", "jennifer jen jenny", "jessica jess jessie", "samuel sam",
    "benjamin ben benny", "alexander alex", "stephen steven steve", "patricia pat patty trish", "margaret maggie meg peggy", "susan sue suzy",
    "deborah debbie deb", "rebecca becky becca", "abigail abby", "edward ed eddie ted", "charles charlie chuck", "david dave davey", "timothy tim timmy",
    "jonathan jon", "joshua josh", "zachary zach zack",
];

/// The group a short form belongs to; the first group wins for a name in two (`jon`), as `setdefault` does.
fn group(name: &str) -> Option<usize> {
    GROUPS.iter().position(|g| g.split(' ').any(|n| n == name))
}

/// One line of text, at most [`ROLE_MAX`] characters; empty clears it. The sentence is the page's.
pub fn clean_role(raw: Option<&str>) -> Result<String, String> {
    let Some(raw) = raw else { return Ok(String::new()) };
    if raw.chars().any(|c| (c as u32) < 32 || c as u32 == 127) {
        return Err("A role is one line of text.".into());
    }
    let role = relay_core::text::squeeze(raw);
    if role.chars().count() > ROLE_MAX {
        return Err(format!("A role is at most {ROLE_MAX} characters."));
    }
    Ok(role)
}

fn first_score(a: &str, b: &str) -> f64 {
    if a == b {
        return 1.0;
    }
    if let Some(g) = group(a) {
        if group(b) == Some(g) {
            return 0.95;
        }
    }
    ratio(a, b)
}

/// 0..1. Exact once normalised is 1. Otherwise both names need a first and last name, and the lower of the two parts' closeness counts, so a close
/// first name never rescues a different surname.
pub fn similarity(mine: &str, theirs: &str) -> f64 {
    let (a, b) = (plain(mine), plain(theirs));
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    if a == b {
        return 1.0;
    }
    let (ta, tb): (Vec<&str>, Vec<&str>) = (a.split(' ').collect(), b.split(' ').collect());
    if ta.len() < 2 || tb.len() < 2 {
        return 0.0;
    }
    first_score(ta[0], tb[0]).min(ratio(ta[ta.len() - 1], tb[tb.len() - 1]))
}

/// A person on a plan: the provider's id and name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Person {
    pub id: String,
    pub name: String,
}

/// The one person this name is confidently, and only, a match for; `None` otherwise (`best_match`). `taken` holds the ids already linked.
pub fn best_match<'a>(name: &str, people: &'a [Person], taken: &BTreeSet<String>) -> Option<&'a Person> {
    let mut order: Vec<&str> = Vec::new();
    let mut scored: BTreeMap<&str, (f64, &Person)> = BTreeMap::new();
    for p in people {
        let s = similarity(name, &p.name);
        match scored.get(p.id.as_str()) {
            None => {
                order.push(&p.id);
                scored.insert(&p.id, (s, p));
            }
            Some((old, _)) if s > *old => {
                scored.insert(&p.id, (s, p));
            }
            Some(_) => {}
        }
    }
    let mut ranked: Vec<(f64, &Person)> = order.iter().map(|id| scored[id]).collect();
    ranked.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal)); // stable, like Python's sorted
    let (top, person) = *ranked.first()?;
    if top < CONFIDENT {
        return None;
    }
    if ranked.get(1).is_some_and(|(second, _)| top - second < MARGIN) {
        return None;
    }
    (!taken.contains(&person.id)).then_some(person)
}
