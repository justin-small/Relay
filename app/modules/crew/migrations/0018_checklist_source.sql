-- A checklist another module keeps (the RF monitor's pre-service check): '' is one a person wrote.
alter table crew_checklists add column source text not null default '';
