-- schema/bulk.sql: the `bulk` database (planning/architecture.md 4.1): the logs of the servers, how far each start got, and the lists of what went to the
-- archive. Applied after common.sql.
--
-- Every server writes it. It can be thrown away: a server keeps its last lines itself.

create table if not exists event_archives (     -- the brotli NDJSON archives of a day's raw events (§7.8)
  block_id integer not null, day text not null, object_key text primary key, bytes integer not null,
  events integer not null);
create index if not exists event_archives_day on event_archives(block_id, day);
create table if not exists cold_bundles (        -- D58: daily bundles of cold pieces sent to the archive
  block_id integer not null, day text not null, object_key text primary key, target text not null,
  bytes integer not null, pieces integer not null, exported_until integer not null,
  created_at integer not null, uploaded_at integer);
create table if not exists cold_bundle_bodies ( -- staging until the upload is confirmed (then deleted)
  object_key text primary key, body blob not null, index_json blob not null);
-- REVIEW-INIT-2026-10.md I6: what init and `azinit logship` report before and besides s3d. Each node
-- writes only its own rows and deletes them after their retention (`node_logs` 7 days, `node_boot`
-- 90 days); `azctl node logs` reads them.
create table if not exists node_boot (         -- one row per node and boot: how far it got
  node_id integer not null, boot_id text not null,  -- the kernel's boot id; ".<n>" after init re-executed
  started_at integer not null, updated_at integer not null,
  phase text not null,                         -- kernel | net | time | disks | s3d-started | serving | stopping
  release text not null, slot text,            -- slot a / b; null on a direct kernel boot
  upgrade text,                                -- null | pending:<v> | handover:<v> | rollback:<v> | promoted:<v>
  last_error text,                             -- init's newest warning (scrubbed)
  clock_ok integer not null default 0,         -- 1 once the clock was set (earlier times are the RTC's)
  lines integer not null default 0, dropped integer not null default 0,
  received_at integer,                         -- when this database took the row's last write, by its own clock (REVIEW28 B2-7): started_at and updated_at are the node's clock, their difference is the boot's span
  primary key (node_id, boot_id));
create index if not exists node_boot_updated on node_boot(node_id, updated_at);
create table if not exists node_logs (         -- the node's log ring (kernel, init, s3d, logship) in chunks
  node_id integer not null, boot_id text not null,
  seq integer not null, last_seq integer not null,  -- the chunk's first and last line number in the boot
  at integer not null, last_at integer not null,    -- unix seconds of its first and last line
  level text not null,                         -- the worst line in it: error | warn | info | debug
  lines text not null,                         -- NDJSON {"s","t","k","src","l","m"}, scrubbed (init/scrub.rs)
  received_at integer,                         -- when this database took the chunk, by its own clock (REVIEW28 B2-7): `azctl node logs --since` counts from it; null on chunks from before
  primary key (node_id, boot_id, seq));
create index if not exists node_logs_at on node_logs(at);
