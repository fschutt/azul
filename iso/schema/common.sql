-- schema/common.sql: the tables EVERY database of the set has (ARCH29 9.12.1): the schema's version and the leases.
-- Applied first to ctl, ops, accounts and biz by azlin_proto::schema::sql(db); a lease lives in the database whose rows it guards.

create table if not exists schema_meta (       -- M51: the schema's version, one row (azctl ctl/schema.rs VERSION); Turso has no user_version to write
  id integer primary key check (id = 1),
  epoch integer not null default 0,     -- raised by a squash (azctl ctl/schema.rs EPOCH); a database of an earlier one is rebuilt (local) or refused
  version integer not null,             -- written by `schema apply` once control.sql applied; older: azctl migrates (schema/migrations) or rebuilds a local one
  applied_at integer not null);
create table if not exists leases (            -- RF5: one holder at a time for a long operation (a bucket move, a rotation, a rekey, a replace, the token server's tick)
  name text primary key,                -- what it guards: bucket-move:<bucket>, token-master, block-rekey:<block>, ...
  holder text not null,                 -- the run that holds it (random per run)
  until integer not null,               -- unix seconds: past it, another run may take it (a crashed run's)
  taken_at integer not null);
