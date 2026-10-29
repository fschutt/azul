-- Schema version 4: the cold archive promises no date (the owner, 2026-10-29: one offline copy,
-- made by hand; nothing deletes an archive on its own). The token server writes an index row
-- without drive_archives.keep_until, so the column takes NULL now. SQLite cannot drop a column's
-- NOT NULL, so the table is made again with control.sql's columns and its rows copied, keep_until
-- set to NULL, in this step's transaction. A second run copies the same rows again.
drop table if exists drive_archives_v4;
create table drive_archives_v4 (
  drive text not null references drives(id), bucket text not null,
  locked_at integer not null,
  period_until integer,
  state text not null default 'locked',
  keep_until integer,
  disk_label text, disk_path text,
  exported_at integer, exported_by text,
  objects integer, bytes integer,
  manifest_blake3 text,
  verified_at integer,
  released_at integer,
  mac text,
  proof_at integer, proof_key text,
  restore_requested_at integer,
  restored_at integer, restored_by text,
  primary key (drive, locked_at));
insert into drive_archives_v4(drive, bucket, locked_at, period_until, state, keep_until, disk_label, disk_path, exported_at, exported_by, objects, bytes, manifest_blake3, verified_at, released_at, mac, proof_at, proof_key, restore_requested_at, restored_at, restored_by)
  select drive, bucket, locked_at, period_until, state, null, disk_label, disk_path, exported_at, exported_by, objects, bytes, manifest_blake3, verified_at, released_at, mac, proof_at, proof_key, restore_requested_at, restored_at, restored_by from drive_archives;
drop table drive_archives;
alter table drive_archives_v4 rename to drive_archives;
create index if not exists drive_archives_state on drive_archives(state);
