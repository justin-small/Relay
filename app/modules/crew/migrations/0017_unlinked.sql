-- Planning Center people an admin said are not this account ("Wrong person"), so a scan never links the two again.
create table crew_unlinked (
    user_id integer not null references users (id) on delete cascade,
    external_id text not null,
    primary key (user_id, external_id)
);
