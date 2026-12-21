-- Service timing (#816): one row per service time that was run in LIVE, and one per item of it. No people are stored.
create table if not exists pc_services (
    id integer primary key,
    service_type text not null,
    service_name text not null,
    plan_id text not null,
    plan_time text not null,
    plan_title text not null,
    starts_at text not null,
    updated_at text not null default (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    unique (plan_id, plan_time)
);
create index if not exists pc_services_starts on pc_services (starts_at);

create table if not exists pc_service_items (
    service_id integer not null,
    seq integer not null,
    title text not null,
    title_key text not null,
    kind text not null,
    planned_s integer not null,
    actual_start_at text,
    actual_s integer,
    status text not null,
    primary key (service_id, seq)
);
create index if not exists pc_service_items_title on pc_service_items (title_key);
