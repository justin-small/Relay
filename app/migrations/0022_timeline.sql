-- The incident timeline (#1147): what just changed. Kept short: rows past the server's age and row limits are deleted.
-- Summaries are scrubbed of anything secret before they are written.

create table timeline_events (
    id          integer primary key autoincrement,
    happened_at text    not null,
    kind        text    not null,
    level       text    not null,
    source      text    not null default '',
    actor       text    not null default '',
    summary     text    not null
);
create index timeline_events_at on timeline_events (happened_at);
