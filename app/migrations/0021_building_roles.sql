-- A higher role in one building (#1024, part of #715). The role in `users` stays the church-wide one; a row here only adds
-- what that role allows in one building. It never takes anything away.

create table building_roles (
    user_id      integer not null references users (id) on delete cascade,
    building_id  integer not null references buildings (id) on delete cascade,
    role         text not null check (role in ('viewer', 'operator', 'admin')),
    primary key (user_id, building_id)
);
create index building_roles_building on building_roles (building_id);
