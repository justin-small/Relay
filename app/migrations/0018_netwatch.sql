-- Network alerts and known-good snapshots (#822, #823).
--
-- `network_problems` holds what is wrong now, so one problem alerts once, across restarts. `alerted` is 1 once the
-- alert was raised. `network_snapshots.body` is JSON (relay_show::netsnap); the oldest go past the cap.
create table network_problems (
    key      text primary key, -- noqa: RF04
    title    text not null,
    detail   text not null default '',
    since    integer not null,
    alerted  integer not null default 0
);

create table network_snapshots (
    id          integer primary key autoincrement,
    name        text not null,
    body        text not null,
    created_at  text not null
);
