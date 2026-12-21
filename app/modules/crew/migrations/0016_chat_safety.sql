-- Reporting and blocking in the crew chat. A report flags one message for the moderators and goes with the message.
-- A block is one person's own: they stop seeing what the other writes. name is the author's name when blocked.

create table crew_chat_reports (
    message_id  integer not null references crew_chat_messages (id) on delete cascade,
    user_id     integer not null references users (id) on delete cascade,
    created_at  text    not null default (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    primary key (message_id, user_id)
);

create table crew_chat_blocks (
    user_id     integer not null references users (id) on delete cascade,
    blocked_id  integer not null references users (id) on delete cascade,
    name        text    not null,
    primary key (user_id, blocked_id)
);
