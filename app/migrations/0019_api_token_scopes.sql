-- A token made with its own list of permissions (#494), space separated. Null is everything its user's role holds.
alter table api_tokens add column permissions text;
