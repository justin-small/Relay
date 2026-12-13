-- Command Center's conversations (#494), one row each. `body` is JSON: what the model was told, what the page shows and what waits
-- for a yes. Each person keeps a bounded number (see native/modules/mcp/src/history.rs).
create table mcp_conversations (
    id integer primary key autoincrement,
    user_id integer not null,
    title text not null,
    body text not null,
    updated_at text not null default (strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
);
create index mcp_conversations_user on mcp_conversations (user_id, id);
