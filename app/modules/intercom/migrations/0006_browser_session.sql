-- Which browser session a phone credential was last used from, so signing out of Relay there ends it (#863).
alter table intercom_devices add column session_key text;
-- Set when Relay signed the phone out because that browser did, or another person signed in there. The phone may then sign itself in again;
-- a phone somebody chose to sign out stays out until its user asks.
alter table intercom_devices add column revoked_by_browser integer not null default 0;
