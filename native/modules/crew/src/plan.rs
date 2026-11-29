//! Today's followed plans as crew reads them (`notifications.active_members`, `holds`, `checklists.held`): who is scheduled, and whether a saved team or
//! position is one of theirs. Pure over what Planning Center's link hands over.

use relay_core::caps::{parse_item, team_ref, LinkTrack};
use relay_core::text::same_name;
use serde_json::Value;

fn text<'a>(m: &'a Value, key: &str) -> &'a str {
    m[key].as_str().unwrap_or("")
}

/// The people on today's plan with a Planning Center id, declined answers left out. With a plan time, only the people who serve that time (a person
/// with no times listed serves them all).
pub fn active_members<'a>(tracks: &'a [LinkTrack], time_id: Option<&'a str>) -> impl Iterator<Item = &'a Value> {
    tracks.iter().flat_map(|t| t.team.iter()).filter(move |m| {
        !text(m, "team").is_empty()
            && !text(m, "person").is_empty()
            && text(m, "status") != "declined"
            && time_id.is_none_or(|id| m["times"].as_array().is_none_or(|ts| ts.iter().any(|t| t.as_str() == Some(id))))
    })
}

/// Whether this plan member is on the saved team or position. By ref when there is one (a team ref is the whole team, a position ref one position of
/// it), else by name against the team's and the position's name.
pub fn holds(member: &Value, reference: &str, name: &str) -> bool {
    if reference.is_empty() {
        return !name.is_empty() && (same_name(text(member, "team"), name) || same_name(text(member, "position"), name));
    }
    let Some((kind, provider, ident)) = parse_item(reference) else { return false };
    if kind == "team" {
        let id = text(member, "team_id");
        return !id.is_empty() && provider == relay_core::caps::PCO && team_ref(id) == reference;
    }
    let (team_id, pos_id) = ident.split_once('/').unwrap_or((ident, ""));
    text(member, "team_id") == team_id && text(member, "position_id") == pos_id
}

/// The plan rows this person (by Planning Center id) is scheduled in today.
pub fn held<'a>(person: Option<&str>, tracks: &'a [LinkTrack]) -> Vec<&'a Value> {
    let Some(pid) = person.filter(|p| !p.is_empty()) else { return Vec::new() };
    active_members(tracks, None).filter(|m| text(m, "person") == pid).collect()
}

/// The Planning Center teams this person serves on today, by name, sorted (`teams_of`).
pub fn teams_of(person: Option<&str>, tracks: &[LinkTrack]) -> Vec<String> {
    let mut teams: Vec<String> = held(person, tracks).iter().map(|m| text(m, "team").to_owned()).collect();
    teams.sort();
    teams.dedup();
    teams
}

/// A template (or resource) is for everyone, or for a team or position this person holds today.
pub fn applies(position: &str, position_ref: &str, mine_today: &[&Value]) -> bool {
    if position.is_empty() && position_ref.is_empty() {
        return true;
    }
    mine_today.iter().any(|m| holds(m, position_ref, position))
}
