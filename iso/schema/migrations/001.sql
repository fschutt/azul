-- Schema version 1 (M51), from a database made before versions (version 0). Run by azctl when it
-- connects to a trial or live database whose schema_meta says less (ctl/schema.rs), in one
-- transaction, before control.sql is applied again; a step runs again when a later one failed, so
-- a second run changes nothing.
--
-- recovery_keys(drive, pubkey) gets a unique index in control.sql; a database from before it may
-- hold a key twice for a drive (two adds at once). The oldest row of each stays.
delete from recovery_keys where rowid not in (select min(rowid) from recovery_keys group by drive, pubkey);
