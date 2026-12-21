-- The church and the buildings on its campus (#1028, part of #715). One row of `organization`: the church's name and a
-- random id that never changes. `buildings` are the places it meets in (Main Sanctuary, Youth Sanctuary, Fellowship
-- Hall); a building's `uid` is random, made once, kept when the name changes and never given to another building (the
-- integer id is autoincrement, so it is not reused either). Refs are "org:relay:<uid>" and "building:relay:<uid>"; the
-- cloud, licences and the phone app use them.
--
-- A place belongs to a building, and a place's name is unique inside its building, not across the install. An upgrade
-- makes one building, "Main building" (Relay renames it after the church when the church's name is first saved), and
-- puts every place in it. Equipment that modules keep in their own settings carries the building's ref in a `building`
-- field; none means the whole church.

create table organization (
    id          integer primary key check (id = 1),
    uid         text not null,
    name        text not null default '',
    created_at  text not null
);

create table buildings (
    id          integer primary key autoincrement,
    uid         text not null unique,
    name        text not null,
    created_at  text not null
);
create unique index buildings_name on buildings (name collate nocase);

insert into organization (id, uid, name, created_at) values
    (1, lower(hex(randomblob(8))), '', strftime('%Y-%m-%dT%H:%M:%SZ', 'now'));
insert into buildings (uid, name, created_at) values
    (lower(hex(randomblob(8))), 'Main building', strftime('%Y-%m-%dT%H:%M:%SZ', 'now'));

alter table places add column building_id integer references buildings (id);
update places set building_id = (select min(id) from buildings);
drop index places_name;
create unique index places_building_name on places (building_id, name collate nocase);
create index places_building on places (building_id);
