-- Devices running the Relay Signage app (#1143, #1144). Each shows the screen it is given here, so a TV is moved to another
-- screen from Relay.
--
-- A device makes its own secret key and Relay keeps only its SHA-256. A row exists once someone has entered the code the
-- device showed; devices still showing a code are kept in memory only.
create table signage_devices (
    id          integer primary key autoincrement,
    key_hash    text    not null unique,
    name        text    not null,
    model       text    not null default '',
    platform    text    not null default '',
    app_version text    not null default '',
    screen_id   integer references signage_screens (id) on delete set null,
    created_at  text    not null
);
create index signage_devices_screen on signage_devices (screen_id);
