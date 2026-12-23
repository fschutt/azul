-- Version 3 (ROUND 30, the one schema batch of B30-T-SCHEMA, ARCH28 Q35): the tables control.sql
-- gained columns on (received_at on node_events, node_boot, node_logs, disk_health, canary_runs and
-- quota_usage; node_id and sig on bucket_frozen; version and mac on drives) are altered by
-- `alter table add column` before this step runs (azctl schema::migrate), and the two tables whose
-- key changed are made again here, because SQLite adds no AUTOINCREMENT and changes no primary key to
-- a table that exists:
--
-- nodes: `id integer primary key autoincrement` (REVIEW28 C1-17). An id is never reused, so a node
-- that replaces a deleted one does not inherit its status, events, inventory and map seat. The ids
-- that exist keep their numbers; the sequence starts at the highest.
--
-- canary_runs: `primary key (bucket, at)` (REVIEW28 B1-3). A round per bucket and second; the key was
-- `at` alone, and the second round of a second, whoever wrote it, replaced the first and its evidence.
--
-- Each table is renamed, made as control.sql makes it (the same text, so a database migrated here and
-- one made from control.sql have the same schema: schema_tests t2_12), filled from the old one and the
-- old one dropped, in this step's one transaction. Run a second time over its own result it comes to
-- the same database.
alter table nodes rename to nodes_v2;
create table nodes (
  id integer primary key autoincrement,  -- never reused (REVIEW28 C1-17): after `node replace` deleted the newest node its replacement took the same id and inherited its status, events, inventory and map seat
  block_id integer not null references blocks(id),
  slot integer not null,                -- 0..k+m-1
  name text not null,
  sign_pubkey text not null,            -- Ed25519 (its identity: the admin port, what it signs)
  mesh_id text not null default '',     -- the digest of its signing keys on the links to the other servers (libs/mesh); '': it gets no link
  box_pubkey text not null,             -- X25519 (receives the sealed block key)
  cluster_addr text not null,           -- host:port for internal RPC
  public_url text not null,             -- direct URL for client-side failover
  ipv4 text, ipv6 text,                 -- for the node list of §7.11 (layer 4)
  desired_release text,                 -- M7
  site text,                            -- §7.14: where the server is (a sites row); null = unknown
  profile text,                         -- the hardware profile of this server (a hw_profiles slug): which image it runs; signed with the row
  datacenter text,                      -- the building, as the provider names it: the failure domain
  created_at integer not null,
  version integer not null default 0,   -- AZLINSEC17: signed; a node refuses an older one (a replay)
  sig text,                             -- a token-master generation's signature (rowsig.rs)
  unique(block_id, slot));
insert into nodes(id, block_id, slot, name, sign_pubkey, mesh_id, box_pubkey, cluster_addr, public_url, ipv4, ipv6, desired_release, site, profile, datacenter, created_at, version, sig) select id, block_id, slot, name, sign_pubkey, mesh_id, box_pubkey, cluster_addr, public_url, ipv4, ipv6, desired_release, site, profile, datacenter, created_at, version, sig from nodes_v2;
drop table nodes_v2;
alter table canary_runs rename to canary_runs_v2;
create table canary_runs (         -- azctl canary: one row per round and bucket; kept 30 days
  at integer not null,                           -- when this database took the round (unix seconds, its own clock, REVIEW28 B1-3); rows from before: when the round finished, by the writer's clock
  bucket text not null,                          -- the canary's bucket
  ok integer not null,                           -- 1: everything read back as written
  written integer not null, verified integer not null,
  lost integer not null, wrong integer not null, unreadable integer not null,
  detail text,                                   -- the first problems, for whoever reads the page
  received_at integer,                           -- the same moment (null on rows from before)
  primary key (bucket, at));                     -- two canary buckets of a block, or two blocks' leaders, finishing in one second keep both rounds (the key was `at` alone and the second `insert or replace` took the first's evidence, damage included)
insert or ignore into canary_runs(at, bucket, ok, written, verified, lost, wrong, unreadable, detail, received_at) select at, bucket, ok, written, verified, lost, wrong, unreadable, detail, received_at from canary_runs_v2;
drop table canary_runs_v2;
