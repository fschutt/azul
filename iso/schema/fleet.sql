-- schema/fleet.sql: the `fleet` database (planning/architecture.md 4.1): what the servers say about their disks, their hardware and the space in use.
-- Applied after common.sql.
--
-- Every server has a token that writes all of it, because a provider gives a token for a database and not for a row. So a row that somebody
-- decides with carries the signature of the server it is about: a row of `disk_states` without it says no word about a disk.

-- Per-node certificates (acme::node): each node's key stays on its data disk, only its CSR and the
-- public chain pass through here. The token server's cron orders one step per tick (acme_orders).
create table if not exists tls_requests (     -- a node's CSR for its own certificate; the node writes its own row
  node_id integer primary key,
  csr_pem text not null,                -- PKCS#10 for the node's P-256 key
  key_sha256 text not null,             -- hex SHA-256 of the CSR's public key
  names text not null,                  -- comma separated: <node>.<d>, <block>.<d> for each signed tls_domains entry
  created_at integer not null,
  sig text not null);                   -- the node key's signature (acme::node::request_msg)
create table if not exists quota_usage (       -- the leader node of each block, hourly: its buckets grouped by quota
  block_id integer not null, at integer not null,          -- at: the hour's start, by the leader's clock
  quota_bytes integer not null, buckets integer not null, stored_bytes integer not null,
  received_at integer,                                     -- when this database took the row, by its own clock (REVIEW28 B2-7); null on rows from before
  primary key (block_id, at, quota_bytes));
create table if not exists bucket_fill (       -- in which hours a bucket held something (version 9, azlin_proto::fill): the leader's first look of a day names every bucket in use, a later one what changed
  block_id integer not null,
  bucket text not null,                                    -- '': this look is complete
  at integer not null,                                     -- the hour's start, by the leader's clock
  sealed text not null,                                    -- the bytes (decimal), sealed to the block's key: no bucket's size in the clear
  received_at integer,                                     -- when this database took the row, by its own clock
  primary key (bucket, block_id, at));
create table if not exists bucket_frozen (     -- CONTRACT27: a read-only bucket's stored bytes when it turned read-only, written once by its block's leader, dropped when it takes writes again
  bucket text primary key,
  sealed text not null,                                    -- the bytes (decimal), sealed to the bucket's block key: no bucket's usage in the clear
  at integer not null,                                     -- when the leader recorded it
  node_id integer,                                         -- RF19 / REVIEW28 B2-6: the node that recorded it (a node of the bucket's block or cluster, in the signed nodes rows)
  sig text);                                               -- ... and its identity key's signature over (bucket, sealed, at, node_id) (azlin_proto::nodesig); a node reads a row only when it verifies, so a token that can write the table cannot set a drive's index allowance
create table if not exists restore_requests (  -- "restore the drive as of ..." (D38); the nodes work the queue
  id text primary key, bucket text not null, prefix text not null, as_of integer not null,
  requested_at integer not null, status text not null default 'queued',   -- queued | running | done | failed | refused (a report; the leader's own replica decides what ran)
  done_at integer, objects integer, error text,
  sig text,                             -- AZLINSEC17: the leader applies only signed requests
  report_node integer, report_sig text);  -- ARCH31-4R (9.11): the leader's report is SIGNED with its node key (the four report columns above are what it covers); evidence, the token server's latch is the state
create table if not exists node_inventory (   -- a node's hardware report, newest only; the node writes its own row
  node_id integer primary key,
  reported_at integer not null,
  body text not null,                   -- JSON (azlin_proto::inventory::Inventory): disks by tag, NICs, RAM, clock
  serials_sealed text,                  -- {"<tag>": "<serial>"} sealed to the operator's inventory key
  sig text not null);                   -- the node key's signature (inventory::inventory_msg)
create table if not exists burnin_records (   -- a node's signed burn-in runs; `map plan` lets a disk In only with a passed one
  run_id text primary key,
  node_id integer not null,
  disk_tag text not null,               -- the map's tag of the disk (no serial in the clear)
  result text not null,                 -- passed | failed | aborted
  started_at integer not null, finished_at integer not null,
  body_sealed text not null,            -- the record (inventory::BurnInRecord, with its serial) sealed to the inventory key
  sig text not null);                   -- the node key's signature over BurnInRecord::msg
create table if not exists disk_states (      -- each node's view of its data disks (disklife::DiskRow), signed; the node writes its own rows
  node_id integer not null,
  disk_tag text not null,               -- the map's tag of the disk (no serial in the clear)
  lifecycle text not null,              -- untested | burn-in | burn-in-failed | ready | serving | suspect | drain-advised | draining | drained | out | safe-to-remove
  updated_at integer not null,
  body text not null,                   -- JSON: slot, map state, burn-in progress, SMART, the rules' verdict, live bytes
  sig text not null,                    -- the node key's signature (disklife::row_msg)
  primary key (node_id, disk_tag));
create index if not exists restore_requests_queue on restore_requests(status, requested_at);  -- leaders, every 3 s
create index if not exists restore_requests_window on restore_requests(requested_at);        -- leaders: every signed request of the window, whatever its status (REVIEW28 X-AR2-A4)
create index if not exists restore_requests_stamp_id on restore_requests(requested_at, id);      -- ARCH31-4R: the keyset of the leader's and the tick's page, a seek on both columns (9.11.5)
create index if not exists restore_requests_bucket on restore_requests(bucket, requested_at);    -- ARCH31-4R: the token server's cap reads one bucket's requests (9.11.5)
create index if not exists burnin_records_disk on burnin_records(node_id, disk_tag);   -- map plan's gate
create index if not exists quota_usage_at on quota_usage(at);                  -- the token server's fill trend
