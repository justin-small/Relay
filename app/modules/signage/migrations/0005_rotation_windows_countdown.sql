-- Screen rotation (#817), items shown on a named schedule (#818) and countdown items (#820).
alter table signage_screens add column rotation integer not null default 0;
alter table signage_items add column schedule_ref text not null default '';
alter table signage_items add column heading text not null default '';
alter table signage_items add column zero_text text not null default '';
alter table signage_items add column window_min integer not null default 60;
