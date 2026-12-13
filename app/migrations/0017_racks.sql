-- Racks drawn to scale (#706): a rack's height in units, and where each piece of gear sits in it. `unit` is the lowest
-- unit it fills, counted from 1 at the bottom (null: not placed); `units` is its size.
alter table racks add column height integer not null default 42;
alter table gear add column unit integer;
alter table gear add column units integer not null default 1;
