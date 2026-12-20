-- Caption panels on channels. A panel is not a person: it has no account, and proves itself with the key it showed
-- the operator a code for. Only the key's digest is kept.

create table intercom_panels (
    n        integer primary key autoincrement,
    panel    text not null unique,
    name     text not null default '',
    key_sha  text not null default ''
);

create table intercom_panel_members (
    channel_id  integer not null references intercom_channels (id) on delete cascade,
    n           integer not null references intercom_panels (n) on delete cascade,
    can_talk    integer not null default 1 check (can_talk in (0, 1)),
    can_listen  integer not null default 1 check (can_listen in (0, 1)),
    priority    integer not null default 5 check (priority between 1 and 9),
    primary key (channel_id, n)
);
