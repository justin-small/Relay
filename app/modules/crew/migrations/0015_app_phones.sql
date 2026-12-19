-- A phone running the Relay Crew app (#502), as a part of a core device, so it is on the person's phones list and
-- forgetting it there signs the app out. It holds no secret: the app's session is what signs it in.
create table crew_app_phones (
    id integer primary key,
    user_id integer not null references users (id) on delete cascade,
    device_id integer not null unique references devices (id) on delete cascade
);
create index crew_app_phones_user on crew_app_phones (user_id);
