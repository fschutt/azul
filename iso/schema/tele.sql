-- schema/tele.sql: the `tele` database (planning/architecture.md 4.1): how the servers are, what the watcher found and whom it told. Applied after common.sql.
--
-- Every server and the watcher write it. It can be thrown away: the servers fill it again, and the watcher raises an alarm for a server
-- that is not in it. What a server says in `node_status` counts for a decision only with its signature.

create table if not exists ct_certs (            -- the CT logs' unexpired certificates for our names (the watcher, daily from crt.sh); known = 0 pages cert-unknown
  serial text primary key,                      -- lower-case hex without leading zeros
  names text not null, issuer text not null,
  not_before integer not null, not_after integer not null,
  seen_at integer not null,                     -- when the watcher first or last recorded it
  known integer not null default 0);            -- 1: one of ours (tls_certs, tls_node_certs), or logged before the watcher first looked
create table if not exists ct_state (            -- the watcher's CT check: when it first looked (older certificates count as known) and last ran
  id integer primary key check (id = 1), baseline integer not null, last_run integer not null);
create table if not exists node_events (       -- warnings, errors, notable info (§7.8); raw for 3 days
  id integer primary key, node_id integer not null, at integer not null,   -- at: the node's clock
  level text not null, kind text not null, message text not null, count integer not null default 1,
  received_at integer);                 -- when this database took the row, by its own clock (REVIEW28 B2-7): readers age an event by coalesce(received_at, at), never by a node's clock; null on rows from before
create index if not exists node_events_at on node_events(at);
create table if not exists disk_health (       -- hourly SMART snapshot per disk
  node_id integer not null, disk text not null, at integer not null, healthy integer not null,   -- at: the node's clock
  reallocated integer, pending integer, temp_c integer, power_on_hours integer, io_errors integer,
  received_at integer,                  -- when this database took the row, by its own clock (REVIEW28 B2-7); null on rows from before
  primary key (node_id, disk, at));
create table if not exists event_rollups (     -- one row per day, node, level and kind; kept 1 year
  day text not null, node_id integer not null, level text not null, kind text not null,
  count integer not null, first_at integer, last_at integer, sample text,
  primary key (day, node_id, level, kind));
create table if not exists stats_rollups (     -- hourly (90 days) and daily (forever) block stats
  block_id integer not null, period text not null, at integer not null,  -- period: 'hour' | 'day'
  stored_bytes integer, objects integer, garbage_bytes integer, requests integer, errors integer,
  p99_ms_max integer, primary key (block_id, period, at));
create table if not exists block_stats (       -- every 5 min; raw for 3 days
  block_id integer not null, at integer not null, stored_bytes integer, objects integer,
  garbage_bytes integer, requests integer, errors integer, p50_ms integer, p99_ms integer,
  primary key (block_id, at));
create table if not exists disk_health_daily (  -- one row per disk per day, forever (SMART trends)
  day text not null, node_id integer not null, disk text not null, healthy integer not null,
  reallocated integer, pending integer, temp_c_max integer, power_on_hours integer, io_errors integer,
  primary key (day, node_id, disk));
create table if not exists pages (               -- the watcher's pages (§7.8): one open page per alert key
  id integer primary key, block_id integer not null, kind text not null, message text not null,
  sent_at integer not null, resolved_at integer, delivered integer not null default 0,
  class text,                                    -- the alert class (azlin_proto::alerts); null on pages from before
  node_id integer,                               -- the node it is about; null for a block's or the control plane's
  severity text,                                 -- critical | warning | notice
  delivered_at integer,                          -- when a channel took its notice; null while it waits
  resolved_sent_at integer,                      -- when its all-clear went out
  clear_since integer);                          -- since when its condition is gone (it resolves after the class's clear time)
create table if not exists alert_mutes (         -- `azctl alerts mute`: the class's pages open but notify nobody until `until`
  id integer primary key, class text not null,
  node_id integer, block_id integer,             -- one node's or block's pages only; null: every one
  until integer not null, created_at integer not null);
create table if not exists alert_silences (      -- `azctl alert silence`: pages whose labels match open and show as silenced, nobody is told until ends_at
  id integer primary key,
  matchers text not null,                        -- JSON list of label=value (alert, node, block, site, severity); every one must hold
  starts_at integer not null, ends_at integer not null,  -- at most 90 days apart; `silence expire` moves ends_at to now
  reason text not null, author text not null, created_at integer not null);
create table if not exists alert_marks (         -- the watcher's memory between runs: counters it compares
  key text primary key,                          -- dropped:n<node> | repair:n<node> | more
  tag text not null default '',                  -- the boot a dropped-lines count belongs to
  value integer not null, at integer not null);  -- the count, and when it last moved as the rule cares
create table if not exists service_status (      -- the control plane's own heartbeat: the token server's upkeep, the watcher's run
  service text primary key,                      -- token-server | watcher
  reported_at integer not null,
  token_until integer,                           -- when its Turso token ends
  value integer,                                 -- ARCH29 9.12: a counter the token tick writes (payments-reversals, payments-late), the census audit's repairs (mirror-audit)
  detail text);                                  -- ARCH29 9.12: a cursor (mirror-audit) or a note; the freshness row of a private export (`export-<db>`) has reported_at only
create table if not exists canary_runs (         -- azctl canary: one row per round and bucket; kept 30 days
  at integer not null,                           -- when this database took the round (unix seconds, its own clock, REVIEW28 B1-3); rows from before: when the round finished, by the writer's clock
  bucket text not null,                          -- the canary's bucket
  ok integer not null,                           -- 1: everything read back as written
  written integer not null, verified integer not null,
  lost integer not null, wrong integer not null, unreadable integer not null,
  detail text,                                   -- the first problems, for whoever reads the page
  received_at integer,                           -- the same moment (null on rows from before)
  primary key (bucket, at));                     -- two canary buckets of a block, or two blocks' leaders, finishing in one second keep both rounds (the key was `at` alone and the second `insert or replace` took the first's evidence, damage included)
create table if not exists node_status (       -- the heartbeat, every 30 s
  node_id integer primary key, release text, role text, term integer,
  applied_index integer, missing_pieces integer, repair_bytes_left integer, repair_rate integer,
  repair_eta integer, last_scrub_at integer, disk_used integer, disk_total integer,
  started_at integer, ready integer, reported_at integer, failed_disks text,
  token_until integer,                  -- when the node's Turso token in use ends
  conditions text,                      -- JSON (azlin_proto::alerts::NodeConditions): since when its DNS, firewall, clock and control copy are off
  map_epoch integer,                    -- the cluster-map epoch the node holds (`azctl map progress`)
  pg_health text,                       -- JSON (azlin_proto::pghealth::PgHealth): its placement groups, backlog, scrubs, compaction
  raft_protocol integer,                -- the Raft protocol the node speaks (azlin_proto::raft::PROTOCOL): a bucket move waits for every node to read its entries
  received_at integer,                  -- when this database took the heartbeat, by its own clock (azlin_proto::control::Heard): a heartbeat's age is read on one clock
  map_hash text,                        -- the hash of the map that map_epoch numbers: two signed maps can have one number (azlin_cluster_map::mark)
  facts text,                           -- what the server says as one text (JSON, azlin_proto::server_word): whoever decides with this row reads this column and no other
  sig text);                            -- the server's signature over its number and facts, in which the time stands too
create table if not exists capacity_status (   -- the token server's latest capacity gate and alerts (AzCtl, the watcher)
  id integer primary key check (id = 1),
  at integer not null,
  body text not null,                                      -- JSON: map epoch, usable, limit, sold, the tiers, the fills
  growth integer not null default 0,                       -- the sold quota passed the growth alert
  fill integer not null default 0,                         -- a watched tier's fill passed its alert
  closed integer not null default 0);                      -- tiers of the active ladder that are not sold now
create table if not exists client_error_rollups (  -- opt-in diagnostics (§13.9): per day, code and version
  day text not null, code text not null, app_version text not null, os text not null, block text,
  count integer not null default 0, primary key (day, code, app_version, os, block));
create index if not exists disk_health_at on disk_health(at);                  -- the watcher
create index if not exists node_events_kind_at on node_events(kind, at);       -- the watcher's alert rules
