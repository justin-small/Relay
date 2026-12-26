-- Signal map (#1227): where the list came from when it was filled from a desk's show file, as JSON
-- ({"desk", "name", "file", "read_at"}); empty for one that was typed, pasted or changed by hand since.
alter table signalmap_patch add column origin text not null default '';
