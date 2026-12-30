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

-- Since version 5 (ARCH31-4P, ARCH29 9.12): this file is the `ctl` database ONLY - the 45 tables the nodes read or write plus the 15 that stay with them (9.12.1);
-- the drive side lives in accounts.sql, the payer side and the books in biz.sql, the operator's rows in ops.sql, schema_meta and leases in common.sql.
-- schema/control.sql: the admin plane (§4.6). Applied by `azctl ctl init`. Nodes only read,
-- except their own rows in node_status, node_events, disk_health and block_stats.
-- Every statement is idempotent (`if not exists`), so re-applying is safe; new columns are added
-- with `alter table` guarded by ctl (schema changes only add, §7.7 rule 1).

create table if not exists blocks (
  id integer primary key, name text unique not null,
  endpoint text not null,               -- public base URL, e.g. https://b1.s3.azlin.io (phase 0: http://127.0.0.1:9000)
  box_pubkey text not null,             -- X25519, base64; secrets are sealed to this
  k integer not null default 2, m integer not null default 1,
  backend text not null default 'local',  -- 'local' (volumes + EC) | 'remote-s3' (the overflow block's S3 bucket, §7.10)
  created_at integer not null,
  sig text);                            -- AZLINSEC17: a token-master generation's signature (rowsig.rs)
create table if not exists nodes (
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
create table if not exists block_keys (
  block_id integer not null, node_id integer not null,
  sealed_key text not null,             -- block X25519 secret, sealed to the node's box_pubkey
  primary key (block_id, node_id));
create table if not exists buckets (
  name text primary key, block_id integer not null references blocks(id),
  quota_bytes integer not null, read_only integer not null default 0,
  canary integer not null default 0,    -- test drives prefer the newest release (D53)
  retention_days integer not null default 14,   -- D48 / D58: 14 included, 60 / 90, 365+ cold
  lockdown_until integer,               -- §18.7: deletes and overwrites refused for everyone else
  ban_until integer,                    -- CONTRACT ban v1: no writes, no presigned links; nothing after it
  read_only_reason text,                -- why read_only: unpaid (also null) | lockdown_pending | operator | archived (locked: no reads either)
  read_only_holds text,                 -- K1-1: every reason holding it, comma-separated; each writer lifts only its own, read_only/read_only_reason are their sum (rowsig::Holds); writers only, no node reads it
  created_at integer not null, deleted_at integer,
  version integer not null default 0,   -- AZLINSEC17: signed; a node refuses an older one (a replay)
  sig text);                            -- a token-master generation's signature (rowsig.rs)
create table if not exists block_secrets (   -- verify 12 h temporary credentials (§4.9)
  block_id integer not null,
  epoch integer not null,               -- the epoch word: epoch | token-master generation << 20
  sealed text not null,                 -- 32-byte secret, sealed to the block's box_pubkey
  not_before integer not null, not_after integer not null,
  sig text,                             -- Ed25519 of the row by its generation's key (§4.9)
  primary key (block_id, epoch));
create table if not exists master_generations (  -- token-master generations (§4.9): one vouches for the next
  gen integer primary key,
  pubkey text not null,                 -- the generation's Ed25519 public key, derived from its master
  vouched_by integer, vouch text,       -- the previous generation's signature over this one (null: the root)
  activated_at integer not null, created_at integer not null);
create trigger if not exists master_generations_insert_only before update on master_generations begin select raise(abort, 'a token-master generation is written once: rotate to the next'); end;
create trigger if not exists master_generations_never_deleted before delete on master_generations begin select raise(abort, 'token-master generations are never deleted: nodes check the chain'); end;
create table if not exists revocations (     -- immediate cut-off of a drive or member, polled by nodes
  id integer primary key,
  drive text not null, member text, not_before integer not null, created_at integer not null,
  sig text);                            -- AZLINSEC17: honoured signed or not; signed ones outlive the row
create table if not exists access_keys (     -- optional long-lived keys for third-party tools only
  id text primary key,                  -- the S3 access key ID
  bucket text not null references buckets(name),
  secret_sealed text not null,          -- S3 secret, sealed to the block's box_pubkey
  perms text not null default 'rw',     -- creds::KeyRights: 'rw' | 'ro', or with a folder 'wo:backups/web1/' (wo: only adds)
  created_at integer not null, expires_at integer not null, revoked_at integer,
  sig text,                             -- Ed25519 of the row by a token-master generation (§4.9)
  revoked_sig text);                    -- AZLINSEC17: the signed revocation (id, revoked_at)
create table if not exists tls_certs (
  block_id integer primary key, cert_pem text not null,
  key_sealed text not null, not_after integer not null,
  version integer not null default 0,   -- RCONTROL17 RC25: signed; a node refuses an older one (a replay)
  sig text);                            -- a token-master generation's signature (rowsig::tls_cert_msg)
create table if not exists tls_domain_certs (  -- D36: a block's certificate per extra domain (the
  block_id integer not null, domain text not null,      -- failover domain's), picked by SNI on the
  cert_pem text not null, key_sealed text not null,     -- nodes; `azctl cert issue --failover`
  not_after integer not null,
  version integer not null default 0,   -- RC25: signed; a node refuses an older one (a replay)
  sig text,                             -- a token-master generation's signature (rowsig::tls_domain_cert_msg)
  primary key (block_id, domain));
-- Per-node certificates (acme::node): each node's key stays on its data disk, only its CSR and the
-- public chain pass through here. The token server's cron orders one step per tick (acme_orders).
create table if not exists tls_requests (     -- a node's CSR for its own certificate; the node writes its own row
  node_id integer primary key,
  csr_pem text not null,                -- PKCS#10 for the node's P-256 key
  key_sha256 text not null,             -- hex SHA-256 of the CSR's public key
  names text not null,                  -- comma separated: <node>.<d>, <block>.<d> for each signed tls_domains entry
  created_at integer not null,
  sig text not null);                   -- the node key's signature (acme::node::request_msg)
create table if not exists tls_node_certs (   -- the chain the CA issued for a node's request; public, the node serves it only with its own key
  node_id integer primary key,
  cert_pem text not null,               -- end entity first
  key_sha256 text not null,             -- the request's key the chain is for
  names text not null,                  -- the names it covers, as the request listed them
  not_before integer not null, not_after integer not null,
  updated_at integer not null);
create table if not exists acme_orders (      -- the token server's renewals: one order per node, one step per cron tick
  node_id integer primary key,
  key_sha256 text not null,             -- the request the order is for: a new key or new names start a new order
  names text not null,
  phase text not null,                  -- new | authorize | answer | validate | finalize | issue | done | failed
  state text not null,                  -- JSON (acme::order::OrderState): URLs, TXT record ids, polls
  attempts integer not null default 0,  -- transient failures in a row; the order fails past the limit
  next_at integer not null,             -- the next step is due then
  error text,                           -- why it failed (the CA's words), for the page and `azctl cert status`
  created_at integer not null, updated_at integer not null);
create table if not exists node_tokens (       -- §4.9: a node's next Turso token, sealed to its box key
  node_id integer not null, not_after integer not null,   -- written by the token server's upkeep and
  sealed text not null, created_at integer not null,      -- `azctl node token renew`; the node takes the
  primary key (node_id, not_after));                      -- newest that lasts longer than its own
create table if not exists export_tokens (     -- B10: the read-only token of the control database's daily export, sealed to
  node_id integer not null, not_after integer not null,   -- the box key of a node node_config's turso_export_nodes names;
  sealed text not null, created_at integer not null,      -- written and renewed by the token server's upkeep (30 days),
  primary key (node_id, not_after));                      -- the node reads its newest (M10 keeps its own token scoped)
create table if not exists releases (
  version text not null, target text not null, url text not null,
  sha256 text not null, sig text not null, created_at integer not null,
  primary key (version, target));
create table if not exists ct_certs (            -- the CT logs' unexpired certificates for our names (the watcher, daily from crt.sh); known = 0 pages cert-unknown
  serial text primary key,                      -- lower-case hex without leading zeros
  names text not null, issuer text not null,
  not_before integer not null, not_after integer not null,
  seen_at integer not null,                     -- when the watcher first or last recorded it
  known integer not null default 0);            -- 1: one of ours (tls_certs, tls_node_certs), or logged before the watcher first looked
create table if not exists ct_state (            -- the watcher's CT check: when it first looked (older certificates count as known) and last ran
  id integer primary key check (id = 1), baseline integer not null, last_run integer not null);
create table if not exists release_blobs (       -- the images' files in 1 MiB rows: target '<image_slug>/<artifact>' (kernel | iso | disk), version as in images; every chunk's SHA-256 is in the signed manifest
  version text not null, target text not null, seq integer not null, bytes blob not null,
  primary key (version, target, seq));
-- Release images (notes/plans/iso-images-in-turso.md section 3): hardware profiles, one image per arch, its chunks
-- in release_blobs, its signatures, the profiles it covers and the phone approvals that put it live. The states
-- and triggers are guard rails against operator mistakes, not a trust boundary: a node trusts only the
-- signature, the approval and its own checks (azlin_proto::image, azlin_proto::approval).
create table if not exists hw_profiles (        -- one server model as captured (iso/kernel/profiles/<slug>.toml at source_commit)
  slug text primary key check (length(slug) <= 40 and slug not glob '*[^a-z0-9-]*'),
  arch text not null check (arch in ('x86', 'arm64')),
  cpu_level text not null,              -- what the CPU supports: v1..v4, v80/v82/v90; an image may require at most this
  devices text not null,                -- canonical device lines "pci subsys class driver", sorted, newline-ended
  devices_sha256 text not null,         -- SHA-256 of `devices`; the signed manifest names it
  drivers text not null,                -- JSON array of the drivers that must be built in
  firmware text not null default '[]',  -- JSON array of firmware built in: the CPU's microcode, any driver firmware
  watchdog text,                        -- the watchdog identity init prefers
  boot_args text not null default '',   -- boot loader extras written to the server's ESP at provisioning
  file_sha256 text not null,            -- SHA-256 of the profile file at source_commit
  source_commit text not null,
  created_at integer not null,
  confirmed_at integer,                 -- a capture confirmed it; empty for a draft, which no uploaded image may cover
  retired_at integer);                  -- no server uses it; the slug stays taken
create table if not exists images (     -- one built image: one per arch for the generic line, one per profile for a per-class line
  id integer primary key,
  image_slug text not null,             -- 'generic-x86-v1' (generic line) or a profile slug (per-class line)
  version text not null,                -- an ordered release version (release::version_key), or a dev label
  arch text not null check (arch in ('x86', 'arm64')),
  cpu_baseline text not null,           -- the level the userspace was built for
  kernel_size integer not null,         -- copied from the manifest for queries and the GUI
  kernel_sha256 text not null,
  manifest text not null,               -- the canonical manifest, byte-exact as signed
  manifest_sha256 text not null,
  state text not null default 'uploaded' check (state in ('uploaded', 'verified', 'active', 'retired')),
  uploaded_at integer not null,
  uploaded_by text not null,            -- the signing key's id (no personal data)
  verified_at integer,                  -- set by `image verify` after reading every chunk back
  activated_at integer,
  retired_at integer,
  unique (image_slug, version),
  check (state <> 'active' or verified_at is not null),
  check (state <> 'retired' or retired_at is not null));
create table if not exists image_sigs (  -- one row per signing key; nodes need one valid one
  image_id integer not null references images(id),
  key_id text not null,                  -- release::key_id of the public key
  sig text not null,                     -- 'azlin-image-v1 <key id> <base64>' over the manifest
  signed_at integer not null,
  primary key (image_id, key_id));
create table if not exists image_profiles (   -- which profiles an image covers
  image_id integer not null references images(id),
  slug text not null references hw_profiles(slug),
  devices_sha256 text not null,          -- as the signed manifest names it
  primary key (image_id, slug));
create table if not exists image_approvals (  -- the phones' azlin-activate-v1 statements (KEYVAULT25 5.5), byte-exact as signed
  image_id integer not null references images(id),
  approval_text text not null,           -- the statement and its sig= line
  primary key (image_id, approval_text));
create table if not exists approver_sets (    -- the azlin-approvers-v1 lists (KEYVAULT25 5.5); a node walks them from the one it holds
  seq integer primary key,               -- 1 is the genesis list
  doc text not null,                     -- the list document (seq, prev_sha256, the approvers)
  sigs text not null);                   -- signatures of two different groups: release current, release next, an approver of list seq-1
create index if not exists images_by_state on images(state, arch);
create index if not exists image_profiles_by_slug on image_profiles(slug);
create trigger if not exists hw_profiles_never_deleted before delete on hw_profiles begin select raise(abort, 'profiles are retired, never deleted: a slug is never reused'); end;
create trigger if not exists hw_profiles_frozen before update of arch, cpu_level, devices, devices_sha256, drivers, firmware on hw_profiles when (new.arch is not old.arch or new.cpu_level is not old.cpu_level or new.devices is not old.devices or new.devices_sha256 is not old.devices_sha256 or new.drivers is not old.drivers or new.firmware is not old.firmware) and exists (select 1 from image_profiles where slug = old.slug) begin select raise(abort, 'an image covers this profile: changed hardware needs a new slug'); end;
create trigger if not exists images_forward_only before update of state on images when not ((old.state = 'uploaded' and new.state in ('verified', 'retired')) or (old.state = 'verified' and new.state in ('active', 'retired')) or (old.state = 'active' and new.state = 'retired') or old.state = new.state) begin select raise(abort, 'image states move forward only: uploaded, verified, active, retired'); end;
create trigger if not exists images_signed_before_verified before update of state on images when new.state = 'verified' and old.state <> 'verified' and not exists (select 1 from image_sigs where image_id = new.id) begin select raise(abort, 'an image is verified only with a signature'); end;
create trigger if not exists images_approved_before_active before update of state on images when new.state = 'active' and old.state <> 'active' and json_extract(new.manifest, '$.channel') = 'release' and not exists (select 1 from image_approvals where image_id = new.id) begin select raise(abort, 'a release image becomes active only with a phone approval'); end;
create trigger if not exists images_no_draft_active before update of state on images when new.state = 'active' and old.state <> 'active' and exists (select 1 from image_profiles p join hw_profiles h on h.slug = p.slug where p.image_id = new.id and h.confirmed_at is null) begin select raise(abort, 'the image covers a draft profile: capture and confirm it first'); end;
create trigger if not exists images_bytes_frozen before update of image_slug, version, arch, cpu_baseline, kernel_sha256, manifest, manifest_sha256 on images begin select raise(abort, 'an image never changes its bytes: upload a new version'); end;
create trigger if not exists images_never_deleted before delete on images begin select raise(abort, 'images are retired, never deleted'); end;
create trigger if not exists image_profiles_match before insert on image_profiles when new.devices_sha256 is not (select devices_sha256 from hw_profiles where slug = new.slug) begin select raise(abort, 'the manifest names another device set than the profile'); end;
create trigger if not exists image_profiles_confirmed before insert on image_profiles when (select confirmed_at from hw_profiles where slug = new.slug) is null begin select raise(abort, 'a draft profile: capture and confirm it before an image covering it is uploaded'); end;
create trigger if not exists release_blobs_pinned before delete on release_blobs when exists (select 1 from images i where i.version = old.version and old.target like i.image_slug || '/%' and i.state in ('verified', 'active')) begin select raise(abort, 'the chunks of a verified or active image are not deleted; retire it first'); end;
create trigger if not exists approver_sets_append_only before update on approver_sets begin select raise(abort, 'an approver list never changes: append the next one'); end;
create trigger if not exists approver_sets_never_deleted before delete on approver_sets begin select raise(abort, 'approver lists are never deleted'); end;
create trigger if not exists image_approvals_never_deleted before delete on image_approvals begin select raise(abort, 'approvals are never deleted'); end;
-- moderation (DSA Art. 16-18); nodes poll link_blocks and refuse the listed links / objects
create table if not exists link_blocks (
  id integer primary key, bucket text not null, link_id text,   -- a public link, or
  object_key text,                                             -- one object (when the link maps to it)
  reason text not null, report_id integer, created_at integer not null, lifted_at integer,
  sig text);                            -- AZLINSEC17: a block counts signed or not; only a signed lift lifts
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
  map_hash text);                       -- the hash of the map that map_epoch numbers: two signed maps can have one number (azlin_cluster_map::mark)
create table if not exists node_config (       -- changes that need no reboot (§7.7 rule 8), read on each poll
  key text primary key, value text not null,
  version integer not null default 0,   -- AZLINSEC17: signed; a node refuses an older one (a replay)
  sig text);                            -- a token-master generation's signature (rowsig.rs)
-- Prices: frozen ladders of fixed tiers, signed by the operator's map key (azlin_proto::prices).
-- The token server reads only price_ladders and price_changes and refuses any row that does not verify.
create table if not exists price_ladders (     -- one signed version per row; only key_gen and sig change, when the map key is replaced
  version integer primary key,
  body text not null,                                      -- the ladder as JSON (prices::Ladder)
  hash text not null,                                      -- hex BLAKE3 of its canonical bytes
  key_gen integer, sig text,                               -- the map key's generation, and both of its signatures (Ed25519 and ML-DSA-87)
  created_at integer not null);
create table if not exists price_changes (     -- signed: from effective_at, renewals of one version pay another's prices
  id integer primary key, body text not null, hash text not null, key_gen integer, sig text,
  created_at integer not null);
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
create table if not exists restore_requests (  -- "restore the drive as of ..." (D38); the nodes work the queue
  id text primary key, bucket text not null, prefix text not null, as_of integer not null,
  requested_at integer not null, status text not null default 'queued',   -- queued | running | done | failed | refused (a report; the leader's own replica decides what ran)
  done_at integer, objects integer, error text,
  sig text,                             -- AZLINSEC17: the leader applies only signed requests
  report_node integer, report_sig text);  -- ARCH31-4R (9.11): the leader's report is SIGNED with its node key (the four report columns above are what it covers); evidence, the token server's latch is the state
create table if not exists restore_outcomes (   -- ARCH31-4R (9.11): how a restore request ended, as the token server verified a node's signed report: the ONE table of ctl a token master signs and the nodes read (until S43's signed restore record)
  request_id text not null,
  status text not null,                          -- running | done | failed: the node's report as written
  done_at integer, objects integer, error text,  -- the report's other fields
  node_id integer not null,                      -- the node whose key signed the report
  report_sig text not null,                      -- that node's Ed25519 signature over the report: the evidence, kept
  latched_at integer not null,                   -- the token server's clock when it verified the report
  sig text,                                      -- a token master's signature over azlin_proto::restore_latch::outcome_msg (all of the above and the request's digest)
  primary key (request_id, status));
create unique index if not exists restore_outcomes_one_end on restore_outcomes(request_id) where status <> 'running';
create table if not exists share_grants (     -- S14: a prefix of an owner's bucket shared with another drive
  id text primary key, bucket text not null, prefix text not null,
  owner_drive text not null, grantee_drive text not null,
  perms text not null,                          -- ro | rw
  cap_bytes integer not null default 0,         -- what the grantee may store there; taken from its own quota
  created_at integer not null, accepted_at integer, revoked_at integer,
  version integer not null default 1, sig text);   -- signed: nodes take a share only signed (rowsig)
create table if not exists restore_announcements (  -- a restore the clients take as one, not as a rollback (V3)
  bucket text not null, epoch integer not null,       -- one above the bucket's newest
  kind text not null, as_of integer, prefix text not null default '',   -- offsite | point_in_time
  announced_at integer not null, announced_by text not null,
  sig text,                                           -- Ed25519 of a token-master generation (announce.rs)
  primary key (bucket, epoch));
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

-- The cluster map (azlin_proto::placement): which disks hold which placement groups. Append-only:
-- `azctl map apply` inserts one row per epoch and never changes one; nodes read the newest rows,
-- check both signatures of the map key and the hash chain, and keep the highest epoch they took on
-- their own disks, so an older table does not bring an older map back.
create table if not exists cluster_maps (
  cluster text not null,                -- eu1: one chain of maps per cluster
  epoch integer not null,               -- strictly increasing
  body text not null,                   -- the map as JSON with the number of its form (libs/cluster-map), the text that is signed
  hash text not null,                   -- hex SHA-384 of that text; the next epoch's prev
  key_gen integer not null,             -- the map-key generation that signed it
  sig text not null,                    -- <for the map>.<for the list of seeds made from it>, each Ed25519 and ML-DSA-87; a map that settles which of two maps with one number counts has a third part: .<the root key's word about that>
  created_at integer not null,
  primary key (cluster, epoch));
create table if not exists map_keys (   -- the operator's map keys: the cluster's root key vouches for each, over every column but created_at
  gen integer primary key,
  pubkey text not null,                 -- its open half: Ed25519 and ML-DSA-87
  vouched_by integer, vouch text,       -- always null; <the root key's open half>.<its signatures>: node.toml [map] root names that key
  activated_at integer not null, created_at integer not null,
  cluster text not null default '',     -- the one cluster that the key signs for
  uses text not null default '',        -- what it may sign: map,seeds,prices,restores,skips or a part of it
  lowest integer not null default 0);   -- the lowest generation that still signs beside this one: a stolen key ends with the word for the next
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

-- RCONTROL17 RC11: an index for every query that runs often (Turso bills the rows a query reads).
-- `schema apply` creates them after the tables and their newer columns (hrana::apply_schema).
create index if not exists buckets_block on buckets(block_id);                 -- every node's poll
create index if not exists revocations_created on revocations(created_at);     -- every node's poll
create index if not exists access_keys_bucket on access_keys(bucket);          -- every node's poll
create index if not exists link_blocks_bucket on link_blocks(bucket);          -- every node's poll
create index if not exists restore_requests_queue on restore_requests(status, requested_at);  -- leaders, every 3 s
create index if not exists restore_requests_window on restore_requests(requested_at);        -- leaders: every signed request of the window, whatever its status (REVIEW28 X-AR2-A4)
create index if not exists restore_requests_stamp_id on restore_requests(requested_at, id);      -- ARCH31-4R: the keyset of the leader's and the tick's page, a seek on both columns (9.11.5)
create index if not exists restore_requests_bucket on restore_requests(bucket, requested_at);    -- ARCH31-4R: the token server's cap reads one bucket's requests (9.11.5)
create index if not exists share_grants_bucket on share_grants(bucket);              -- every node's poll
create index if not exists share_grants_grantee on share_grants(grantee_drive);      -- a drive's shares
create index if not exists disk_health_at on disk_health(at);                  -- the watcher
create index if not exists node_events_kind_at on node_events(kind, at);       -- the watcher's alert rules
create index if not exists cluster_maps_newest on cluster_maps(cluster, epoch desc);  -- every node's poll
create index if not exists burnin_records_disk on burnin_records(node_id, disk_tag);   -- map plan's gate
create index if not exists quota_usage_at on quota_usage(at);                  -- the token server's fill trend

-- schema/ops.sql: the `ops` database (planning/architecture.md 4.1, D67): written by AzCtl alone, read by no node, no Worker and no watcher. Applied after common.sql.

create table if not exists sites (      -- §7.14: a provider's location or our own rack; placement and migration
  name text primary key,
  provider text not null default '',    -- the site's provider (its name in `azctl providers list`), own: our own rack
  location text,                        -- the provider's location code, or where the rack stands
  profile text not null default '',     -- the default hardware profile of servers at this site (empty: none, `server add` needs one)
  weight integer not null default 100,  -- placement preference for new buckets (0 = never)
  draining integer not null default 0,  -- 1: no new buckets here; `site drain --move` moves the old ones away
  notes text, created_at integer not null);
create table if not exists reports (
  id integer primary key, received_at integer not null,
  url text not null, reason text not null, category text not null,   -- e.g. 'csam', 'copyright', 'other'
  reporter_name text, reporter_email text,                           -- optional for csam reports (Art. 16)
  key_material text,                                                 -- optional: the link key, to prove content
  status text not null default 'open',                               -- open | actioned | rejected
  decided_at integer, decision text, statement_sent_at integer,      -- Art. 17 statement of reasons
  appeal_at integer, appeal_decision text);                           -- internal complaint handling
create table if not exists authority_requests (   -- law enforcement / court orders (D50)
  id integer primary key, received_at integer not null, authority text not null,
  legal_basis text not null, scope text not null,         -- what was asked for (drive / link / object ids)
  deadline integer, gag_order integer not null default 0,
  decision text, provided text,                            -- what we handed over (only what we have, §18.2)
  responded_at integer, notes text);
create table if not exists rollout_log (       -- the operator's actions (`azctl audit`); M13: append-only, hash-chained, signed
  id integer primary key, at integer not null, actor text not null, action text not null, detail text,
  key_id text,                          -- the operator's audit key that signed it (operator_keys); none: a row from before M13
  prev_hash text,                       -- the hash of the chained row before it; '' for the first
  hash text,                            -- SHA-256 over prev_hash and the row (azctl ctl/audit.rs entry_hash)
  sig text);                            -- Ed25519 of the audit key over hash, base64
create table if not exists operator_keys (     -- M13: each operator's audit key (one per machine and environment, kept in its keychain)
  key_id text primary key,              -- the first 8 bytes of SHA-256 of the public key, hex
  pubkey text not null,                 -- Ed25519, base64
  name text not null,                   -- the operator's login on that machine
  added_at integer not null);
create trigger if not exists rollout_log_no_update before update on rollout_log begin select raise(abort, 'rollout_log is append-only: the audit trail is never changed'); end;
create trigger if not exists rollout_log_no_delete before delete on rollout_log begin select raise(abort, 'rollout_log is append-only: the audit trail is never changed'); end;
create trigger if not exists operator_keys_never_deleted before delete on operator_keys begin select raise(abort, 'an operator key stays: the rows it signed are checked with it'); end;
create unique index if not exists rollout_log_prev on rollout_log(prev_hash) where prev_hash is not null;   -- one successor per row: two writers at once, one goes again
create table if not exists competitor_tables ( -- signed competitor plans the ladder function reads (azctl only)
  version integer primary key, body text not null, hash text not null, key_gen integer, sig text,
  created_at integer not null);
create table if not exists price_drafts (      -- azctl's working copies: unsigned, never sold, read by nobody else
  name text primary key,
  body text not null,                                      -- {"ladder": Ladder, "params": LadderParams or null}
  updated_at integer not null);
create table if not exists price_rates (       -- the operator's exchange rates for the next signed ladder (azctl prices rates); the token server reads the signed ladder's own
  currency text primary key,                               -- PLN
  per_eur_micro integer not null,                          -- units per euro in millionths (4.37 = 4370000)
  date text not null, source text not null,                -- the rate's day and who published it
  updated_at integer not null);
create table if not exists operator_inventory (   -- what only the operator reads: providers, IPMI addresses, serials, notes
  id text primary key,                  -- server:<node id> | disk:<tag>
  kind text not null,                   -- server | disk
  server_id integer,                    -- the node id (both kinds)
  disk_tag text,                        -- disks only
  sealed text not null,                 -- inventory::ServerInfo / DiskInfo as JSON, sealed to the inventory key
  updated_at integer not null);
create table if not exists assets (     -- the money side for the books and the write-off (FIN23 builds on it)
  id text primary key,                  -- server:<node id> | disk:<tag>
  kind text not null,                   -- server | disk
  server_id integer,
  disk_tag text,                        -- the disk's map tag; its serial is inside the sealed body
  sealed text not null,                 -- inventory::Asset as JSON (price, dates, invoice, supplier, rent, depreciation, VAT)
  updated_at integer not null);

-- schema/accounts.sql: the `accounts` database, the DRIVE side (D37): written by the token server (the payments service in the target) and by AzCtl's operator commands, never reached by a node token. Applied after common.sql.

create table if not exists public_links (
  id text primary key, bucket text not null, object_key text not null,
  expires_at integer, max_downloads integer, bandwidth_cap_bytes integer,
  downloads integer not null default 0, created_at integer not null, revoked_at integer);

-- The token server's tables (§10.1, §18.2). Drive side and payment side are never joined (D37).
create table if not exists drives (            -- drive side: no payer information, ever; times are day starts (D37)
  id text primary key, bucket text not null, block_id integer not null, tier text not null,
  quota_bytes integer not null, status text not null default 'active',   -- pool | active | read_only | archived (locked: unpaid past its read-only time) | restore_pending (proven and paid, the operator brings its files back) | closed (rows from before the archive) | cancelled | retired
  recovery_pubkey text,                                    -- Ed25519 derived from the recovery code (§18.7)
  recovery_mac text,                                       -- AZLINSEC17 F25: a token master's MAC of the key
  period_until integer,                                    -- paid until (extended by redeemed period tokens)
  lockdown_at integer, lockdown_by text, lockdown_pending_until integer,   -- §18.7
  ban_reason text, ban_until integer,                      -- CONTRACT ban v1: shown to the user; the grace's end
  ban_mac text,                                            -- a token master's MAC of (id, ban_reason, ban_until, ban_locked_at): rowsig::ban_msg (version 5: `drives.ban.v2`)
  ban_locked_at integer,                                   -- ARCH29 9.12 A2: when the ban's grace-end lock was made; a field of the ban's MAC, read by no SQL predicate
  created_at integer not null, deleted_at integer,
  version integer not null default 0,                      -- WO-1 / RC5: the row's version, one more with every change (rowsig::update_drive)
  had_recovery_key integer not null default 0,             -- 1 from its first recovery key on; the MAC covers it: a drive whose keys somebody deleted takes no new first one on a device's token
  mac text);                                               -- a token master's MAC of (id, bucket, tier, quota_bytes, status, period_until, version, had_recovery_key) (rowsig::drive_msg): what the unpaid hold, the credentials and the lockdown's end decide with; null on rows from before the re-signing run
create table if not exists drive_tokens (      -- refresh-token families (§4.9): rotated on every use
  family text primary key, drive text not null references drives(id), member text not null,
  current_hash text not null, generation integer not null default 0,
  used_hashes text not null default '',                    -- recent previous hashes, reuse means a leak
  created_at integer not null, last_used_at integer, revoked_at integer, revoked_reason text,
  mac text,                                                -- AZLINSEC17 F25: a token master's MAC of the row
  current_used integer not null default 1);                -- 0 until the current token is presented: the one before may refresh again (a lost answer)
create table if not exists recovery_nonces (   -- AZLINSEC17 F14: a recovery lockdown's nonce counts once; no time (D37)
  drive text not null, nonce_hash text not null, primary key (drive, nonce_hash));
create table if not exists recovery_keys (     -- §18.7, D51: a drive's recovery keys (the kit, a passkey, ...); any one locks it down
  id text primary key,                                     -- rk_<random>; a key from before, in drives.recovery_pubkey, is listed as rk_legacy
  drive text not null references drives(id),
  pubkey text not null,                                    -- Ed25519, standard base64 with padding (the lookup compares it so)
  label text not null default '',                          -- the owner's name for it, up to 64 characters
  created_at integer not null,                             -- a day start (D37)
  mac text);                                               -- a token master's MAC of (id, drive, pubkey, label): rowsig::recovery_key_msg
create index if not exists recovery_keys_drive on recovery_keys(drive);
create index if not exists recovery_keys_pubkey on recovery_keys(pubkey);   -- POST /v1/recovery/lookup
create unique index if not exists recovery_keys_drive_pubkey on recovery_keys(drive, pubkey);   -- a drive holds each key once (two adds at once)
create index if not exists drives_recovery_pubkey on drives(recovery_pubkey);
create table if not exists drive_claims (      -- CASHBAN17: a paid drive's pick-ups, each its own token family; day starts (D37)
  drive text primary key references drives(id),
  ticket_hash text not null,                               -- blake3 of the claim ticket the sealed signup carries
  claims integer not null default 0,                       -- at most 3 (pool::CLAIMS_MAX)
  until integer,                                           -- the first pick-up's day + 30 days
  mac text);                                               -- a token master's MAC of (drive, ticket_hash): rowsig::claim_msg
create table if not exists drive_members (
  drive text not null references drives(id), member text not null, role text not null default 'member',
  added_at integer not null, removed_at integer, primary key (drive, member));
create table if not exists idempotent_answers (  -- a grant's first answer, given again to the same request after it was lost; 30 days
  scope text not null,                                     -- the kind of request (azlin_contract::IdempotentScope)
  key_hash text not null, caller_hash text not null,       -- SHA-256 of the client's key and of what the caller proved
  answer text not null,                                    -- the answer; one with a drive token names only its family
  mac text not null,                                       -- a token master's MAC of the request and the answer
  day integer not null,                                    -- the day it was written (unix seconds / 86400)
  primary key (scope, key_hash, caller_hash));
create table if not exists drive_pool (        -- D37: drives made ahead of any purchase; a slot names its drive only sealed
  slot text primary key, tier text not null,
  gen integer not null,                                    -- the token-master generation whose pool key sealed it
  sealed text not null,                                    -- the drive id and its first token (azlin-token pool.rs)
  day integer not null);                                   -- the day it was made (unix seconds / 86400): retired after 7
create table if not exists period_tokens (     -- redeemed blind tokens (D37): the nonce hash, the tier and the drive that redeemed it (a retry gets its answer again); no time
  nonce_hash text primary key, tier text not null, drive text);
create table if not exists drive_time (        -- what of a drive's time nobody gets money for (version 9, azlin_token::ending); no payment and no order (D37); days only
  drive text primary key,
  until integer not null default 0,                        -- until then its time came from vouchers or from months of another size; 0: none did
  free_until integer,                                      -- the end of its free first month where it is not the one it was made with; 0: it ended with an order
  began integer,                                           -- its time began again on this day, on a drive that had none left: the day before was not counted
  ended integer not null default 0);                       -- 1: the order it came with was ended, so it stands for no other one
create table if not exists issuer_keys (       -- one blind-RSA issuer key per tier and year (public half here)
  tier text not null, year integer not null, pubkey_pem text not null,
  mac text,                                                -- a token master's MAC of the row (azlin_token::money_seal): a key that somebody else put here signs no month
  primary key (tier, year));
create table if not exists lockdown_log (      -- `ctl incident drive <id>` reads this (§18.7)
  id integer primary key, drive text not null, at integer not null, action text not null,
  authorized_by text not null, detail text);
create table if not exists drive_archives (    -- the cold archive's index: a drive locked unpaid past its read-only time, where its files went (one offline copy, by hand); no date is promised and nothing deletes a row or an archive on its own; times are day starts (D37)
  drive text not null references drives(id), bucket text not null,
  locked_at integer not null,                    -- when it was locked (its period end + grace + read-only time); a drive locked again later gets a row of its own
  period_until integer,                          -- its period when it was locked
  state text not null default 'locked',          -- locked | restore_pending | restored
  keep_until integer,                            -- unused (no date is promised, the owner 2026-10-29): NULL; an older token server still writes one during a rollout
  disk_label text, disk_path text,               -- the offline disk and the folder on it (azctl archive export)
  exported_at integer, exported_by text,
  objects integer, bytes integer,                -- what the archive holds
  manifest_blake3 text,                          -- BLAKE3 of the archive's manifest as written
  verified_at integer,                           -- azctl archive verify read every object back against the manifest
  released_at integer,                           -- the live copy dropped after the verified export: a move, the archive holds every object
  mac text,                                      -- a token master's MAC of the export's facts (azctl archive::export_msg): release-live trusts no other
  proof_at integer, proof_key text,              -- the owner's proof: when, and which key (recovery_key:<id> | device_key:<id>)
  restore_requested_at integer,                  -- proven and paid through the day it was locked: the operator's task
  restored_at integer, restored_by text,
  primary key (drive, locked_at));
create index if not exists drive_archives_state on drive_archives(state);
create table if not exists device_keys (       -- a device's Ed25519 key for a drive, for a restore of the locked drive ONLY: never a recovery key, never a lockdown
  id text primary key,                           -- dk_<random>
  drive text not null references drives(id),
  family text not null,                          -- the token family (device) that registered it: a revoked family's key proves nothing
  pubkey text not null,                          -- Ed25519, standard base64 with padding
  created_at integer not null,                   -- a day start (D37)
  mac text);                                     -- a token master's MAC of (id, drive, family, pubkey): azlin_token::archive::device_key_msg
create index if not exists device_keys_drive on device_keys(drive);
create unique index if not exists device_keys_drive_pubkey on device_keys(drive, pubkey);
create index if not exists drives_lockdown_due on drives(lockdown_pending_until) where lockdown_pending_until is not null;  -- the tick
create index if not exists drives_ban_due on drives(ban_until) where ban_until is not null;  -- the tick
create index if not exists drive_tokens_drive on drive_tokens(drive);          -- lockdowns, reuse, MACs
create index if not exists public_links_bucket on public_links(bucket);        -- lockdowns
create index if not exists drives_tier on drives(tier, status);                 -- the capacity gate's sold quota

-- ARCH29 9.12.2 B2.1: the approval's reservation of a pool slot: the ticket is a keyed hash of the checkout id, the checkout sealed in `detail`; blanked at done, kept 2 days.
create table if not exists claim_reservations (
  ticket text primary key,
  gen integer not null,                 -- the token-master generation whose pool key sealed `sealed`
  sealed text not null,                 -- the slot's own sealed blob (the drive and its first token); '' once done
  detail text not null,                 -- the checkout id, sealed under the token server's secret; '' once done
  day integer not null,                 -- the day it was made (unix seconds / 86400)
  done integer not null default 0);
-- ARCH29 9.12.2 B2.2-B2.4: the marks of the flows that apply an entitlement in `accounts` and book it in `biz`: a voucher (finished 0 applied, 1 spent) and a credit (the state machine: 0 open, 1 applied, 2 returned).
create table if not exists entitlement_marks (
  kind text not null,                   -- voucher | credit
  key text not null,                    -- a voucher: the code's hash; a credit: H(drive, period_until, n)
  drive text,                           -- a credit's drive, in the clear (accounts holds drives); the checkout stays sealed in `detail`
  period integer,                       -- a credit: the drive's period_until the key was derived from
  n integer,                            -- a credit: the key's n, stored (1 + max over the marks at this period)
  detail text,                          -- sealed under the token server's secret, its generation in a prefix
  at integer not null,                  -- unix seconds, this database's clock
  finished integer not null default 0,
  primary key (kind, key));
create index if not exists entitlement_marks_drive on entitlement_marks(kind, drive, finished);
create index if not exists entitlement_marks_open on entitlement_marks(kind, finished, at);
-- ARCH29 9.12.2 B1: the transactional outbox of the bucket mirror: pending steps for `ctl`, written in the same transaction as the guard that justified them; every row MAC'd.
create table if not exists mirror_outbox (
  id integer primary key autoincrement, -- autoincrement: a deleted highest id is never given again (a stale flusher would delete a newer row)
  drive text not null,
  step text not null,                   -- Hold | Lift | Unban | Delete | LockdownUntil | Revoke | Quota | LockDue
  arg integer,
  since integer not null,               -- unix seconds, this database's clock (LockDue: the ban's grace end)
  tries integer not null default 0,     -- 100: quarantined (a row whose MAC does not verify)
  nonce text not null unique,
  mac text not null);                   -- a token master's MAC of (drive, step, arg, nonce, since)
create index if not exists mirror_outbox_drive on mirror_outbox(drive, id);
create index if not exists mirror_outbox_page on mirror_outbox(tries, id);
create index if not exists mirror_outbox_step on mirror_outbox(step, since);
-- the lapse sweeps read signed columns only (ARCH29 9.12.2 A1, A4)
create index if not exists drives_lapse on drives(status, period_until);

-- A drive that its owner closes (version 7, azlin_token::close): the newest closing of each drive. It outlives the drive's own rows and holds nothing about a person.
create table if not exists drive_closings (
  drive text primary key, bucket text not null,
  receipt text not null unique,         -- random: whoever keeps it can look how far the closing is
  state text not null,                  -- cooling_off | cancelled | erasing | offline_copy_left | erased
  asked_at integer not null, erase_at integer not null, erased_at integer, changed_at integer not null,   -- day starts (D37)
  proof_key text not null,              -- the key that signed it: recovery_key:<id>
  mac text not null);                   -- a token master's MAC of the row: nobody else gets a drive erased

-- The months a paid checkout took, noted a second time beside its row in `biz` (version 7, azlin_token::money_seal): the larger number counts, so a row
-- put back to an older state gives nothing again. No drive and no time (D37).
create table if not exists issued_months (
  ticket text primary key,              -- a hash of the checkout's random id
  issued integer not null,              -- the months it took
  last_request text,                    -- the request that was counted last: asked again after a cut, it is not counted twice
  last_n integer not null default 0,    -- its months
  stopped integer not null default 0);  -- 1: the payment was taken back

-- Credits (version 6): prepaid credit of a network of machines for CI minutes and metered storage (libs/credits of azul). No payer here (D37): a deposit's source is a name only the
-- payer side can tie to a checkout, and only with the token server's secret. Amounts are millionths of the account's currency, never a fraction.
create table if not exists credit_accounts (
  account text primary key,             -- the short id of the network
  owner text not null,                  -- the whole id: a hash of its owner's keys; the account is this owner's for good
  epoch integer not null,               -- of the member list it has
  version integer not null default 0,   -- one more with every change: what a movement compares and sets
  seq integer not null default 0,       -- the last row of its journal
  head text not null,                   -- that row's hash
  state text not null,                  -- the ledger as it stands (azlin_credits::server::snapshot)
  balance_micros integer not null default 0, held_micros integer not null default 0, owed_micros integer not null default 0,
  auto_state integer not null default 0, -- the automatic top-up: 0 nothing to do, 1 due, 2 a charge is under way (the tick)
  auto_day integer not null default 0,  -- the first day it may be due: the next month's once this one's maximum is used
  unpaid integer not null default 0,    -- 1: storage without credit, whose days the tick counts
  counted_day integer,                  -- the last day it counted
  mac text not null);                   -- a token master's MAC of everything above but the columns the tick finds rows by
create index if not exists credit_accounts_auto on credit_accounts(auto_state) where auto_state > 0;       -- the tick
create index if not exists credit_accounts_unpaid on credit_accounts(counted_day) where unpaid = 1;        -- the tick
create table if not exists credit_devices (    -- the machines of an account's member list, as its owner signed it
  account text not null, device text not null,
  owner integer not null,               -- 1: the machine that holds the owner key
  suite integer not null, keys text not null, -- its public keys, hex
  epoch integer not null,               -- of the list: a row of another epoch than the account's counts for nothing
  mac text not null,                    -- a token master's MAC of the row
  primary key (account, device));
create table if not exists credit_journal (    -- the movements of an account: append-only and hash-chained; the balance is their sum
  account text not null, seq integer not null, -- 1, 2, 3 ... without gaps
  day integer not null,                 -- unix seconds / 86400 (UTC)
  source text not null,                 -- what made it: each counts once
  kind text not null,                   -- azlin_credits::RowKind::name
  subject text not null, project text not null,
  amount_micros integer not null, extra_micros integer not null,
  balance_micros integer not null, held_micros integer not null, owed_micros integer not null, -- after the row
  prev_hash text not null, hash text not null,
  primary key (account, seq));
create unique index if not exists credit_journal_source on credit_journal(account, source);  -- two requests at once never apply one source twice
create index if not exists credit_journal_runs on credit_journal(account, seq) where kind = 'settle';
create trigger if not exists credit_journal_no_update before update on credit_journal begin select raise(abort, 'credit_journal is append-only: book another row instead'); end;
create trigger if not exists credit_journal_no_delete before delete on credit_journal begin select raise(abort, 'credit_journal is append-only: book another row instead'); end;
create table if not exists credit_holds (      -- the holds by the name their ticket carries
  hold text primary key,
  account text not null, job text not null,
  n integer not null,                   -- its number in the ledger
  class text not null, cap_micros integer not null, cpu_s integer not null,
  currency text not null, cpu_nanos integer not null, egress_micros integer not null, -- the prices it was made at: the receipt is counted with them
  expires_at integer not null,          -- unix seconds: the end of the lease
  node text,                            -- the machine of Azlin that runs the job: the first that asked
  state text not null default 'open',   -- open | settled | released
  receipt text,                         -- what closed it: the same receipt again gets the same answer
  cost_micros integer, released_micros integer,
  closed_by text);                      -- the node, or 'expired'
create unique index if not exists credit_holds_job on credit_holds(account, job);   -- a job has one hold
create index if not exists credit_holds_open on credit_holds(expires_at) where state = 'open';  -- the tick
create table if not exists credit_storage (    -- the largest count of a namespace's day, by the storage service's reports
  account text not null, project text not null, namespace text not null,
  day integer not null, bytes integer not null,
  booked integer not null default 0,    -- 1: charged
  primary key (account, project, namespace, day));
create index if not exists credit_storage_due on credit_storage(day, account) where booked = 0;   -- the tick
create table if not exists credit_checks (     -- how far the nightly check added a journal up
  account text primary key, day integer not null, seq integer not null,
  balance_micros integer not null, held_micros integer not null, owed_micros integer not null,
  hash text not null,                   -- of the row it stopped at
  mac text not null);                   -- a token master's MAC of the row

-- schema/biz.sql: the `biz` database, the PAYER side and the books (D37, the five tables of the former tax.sql included): same writers as `accounts`, kept apart from it so one leak does not link payer and drive. Applied after common.sql.

create table if not exists payment_events (       -- payment side only; never joined with drives (D37)
  id integer primary key, at integer not null, checkout_id text not null,
  kind text not null,                                      -- 'paid' | 'sepa_return' | 'chargeback' | 'refund'
  amount_cents integer not null, vat_country text, provider_ref text, reason text,
  action text);                                            -- e.g. 'stop issuing tokens for this mandate'
create table if not exists payment_fx (          -- a payment event charged in another currency than the euro: what it was and the euros it became (the books); amounts only (D37)
  event_id integer primary key,                            -- payment_events.id
  currency text not null,                                  -- PLN
  charged_cents integer not null,                          -- the event's amount in that currency's minor unit
  eur_cents integer,                                       -- the euros its provider settled it for (balance transaction, payout FX); null until known
  settled_day integer);                                    -- the day the euros became known
create table if not exists vouchers (            -- D57; never the code itself, never a buyer or a time
  code_hash text primary key, tier text, months integer, value_cents integer,
  channel text not null,                                   -- 'site' | 'reseller:<name>' | 'cash'
  redeemed integer not null default 0, voided integer not null default 0,
  mac text);                                               -- a token master's MAC of the code's hash and what it is worth (azlin_token::money_seal)
create table if not exists checkouts (         -- payment side: §18.2 fields only, kept 10 years for tax
  id text primary key, tier text not null, method text not null, months integer not null,
  amount_cents integer not null, vat_country text, vat_rate_permille integer,
  status text not null default 'pending',                  -- pending | approved | declined | reversed
  created_at integer not null, approved_at integer, tokens_issued integer not null default 0,
  provider_ref text, mandate_ref text, business_vat_id text,
  claim_key text,                                          -- the public half of the app's key for this checkout, until approval: suite 3, or X25519 (azlin_token::claim_key)
  issue_key_hash text,                                     -- AZLINSEC17 F24: the period tokens' key (sealed to the app), hashed
  ladder_version integer,                                  -- the signed price ladder it bought from: renewals keep its price
  currency text,                                           -- the currency of amount_cents (EUR)
  renews text,                                             -- the earlier checkout whose price lock this renewal used
  renewed_by text,                                         -- the renewal that used this checkout's lock (one per lock)
  provider text,                                           -- the payment provider's adapter (stripe, gocardless, ...); null: the v1 checkout
  provider_method text,                                    -- the method at the provider: card | sepa_debit | paypal
  provider_session text,                                   -- the provider's session now (Stripe cs_..., GoCardless BRQ...)
  recurring integer not null default 0,                    -- 1: a monthly plan the provider charges until it is cancelled
  recurring_ended integer,                                 -- the day the plan ended (the payer's cancel, or at the provider)
  tokens_only integer not null default 0,                  -- 1: period tokens only, for a drive the app has (no pool drive)
  decline_reason text,                                     -- why the last attempt failed, in shared words (insufficient_funds, ...)
  decline_code text,                                       -- the provider's own code of it (insufficient_funds, AM04, 302)
  decline_text text,                                       -- the provider's fixed sentence about it, when it names nobody
  mac text);                                               -- a token master's MAC: of the order until it is paid, then of what it may take (azlin_token::money_seal)
create table if not exists refund_requests (   -- payment side: a refund the operator asked a provider for (`azctl payments refund`), once per payment
  checkout_id text not null, payment text not null,        -- the provider's payment it names
  cents integer not null,                                  -- in the checkout's currency
  day integer not null,                                    -- the day it was asked (unix seconds / 86400)
  primary key (checkout_id, payment));
create table if not exists ended_orders (      -- payment side: an order the operator ended for a customer who wanted his money back (azlin_token::ending); the money is in payment_events, a drive is nowhere (version 9)
  checkout_id text primary key,
  day integer not null,                                    -- unix seconds / 86400 (D37: the drive's log has the time)
  done integer not null default 0,                         -- 0: its end was begun and cut; run again it goes on
  value_cents integer not null default 0,                  -- what the used hours cost, in the checkout's currency: it stays
  agreed_cents integer not null default 0,                 -- what the operator sends back: the tick's page names the order until it is back
  used_hours integer not null default 0, paid_hours integer not null default 0,
  free_hours integer not null default 0,                   -- of the used ones: something was stored in the free first month
  back_hours integer not null default 0);                  -- paid hours that were taken off the drive
create table if not exists provider_objects (  -- payment side: the provider's objects of a checkout (sessions, payments, mandates); never a drive
  provider text not null, object_id text not null, checkout_id text not null,
  day integer not null,                                    -- the day it was linked (unix seconds / 86400)
  primary key (provider, object_id));
create table if not exists token_issues (      -- AZLINSEC17: a period-token issue asked again gets its answer again, as long as its tokens can be redeemed
  checkout_id text not null, request_hash text not null, key_id text not null,
  signatures text not null,                                -- the blind signatures (they name no token)
  day integer not null, primary key (checkout_id, request_hash));
create table if not exists spent_tokens (      -- the redeemed period tokens, noted a second time beside period_tokens in `accounts` (version 7, azlin_token::money_seal): the hash only, no drive and no time (D37)
  nonce_hash text primary key,
  finished integer not null default 0);                    -- 1: the month was given; 0: a redemption that was cut, which may be tried again
create table if not exists signup_handoff (    -- CLAIM CONTRACT v1: the signup sealed to the claim key, nothing else
  checkout_id text primary key, sealed text not null,
  day integer not null);                                   -- unix seconds / 86400 (retention only: 30 days)
create table if not exists capacity_refusals ( -- checkouts refused because a tier did not fit: demand while it is closed
  day integer not null, tier text not null, n integer not null default 0,
  primary key (day, tier));
create table if not exists webhook_events (    -- the provider's webhook event ids of the last 8 days: each counts once
  event_id text primary key, day integer not null);   -- day = unix seconds / 86400 (retention only)
create index if not exists payment_events_checkout on payment_events(checkout_id);  -- reversals
create unique index if not exists payment_events_once on payment_events(checkout_id, kind, provider_ref) where provider_ref is not null;  -- RF5: a provider's event counts once, also two deliveries at once
create index if not exists checkouts_mandate on checkouts(mandate_ref);        -- reversals, stopped mandates
create index if not exists checkouts_provider_ref on checkouts(provider_ref);  -- a provider's events name our reference
create index if not exists provider_objects_checkout on provider_objects(checkout_id);  -- a checkout's provider objects
-- schema/tax.sql: Azlin's own VAT records (iso/docs/PRICES.md §31), applied after control.sql by
-- `azctl schema apply` and the token server. Payment side only, never joined with the drive side
-- (D37): country codes, amounts, rates, days and provider references; never a name, an email, an
-- address, an IP address or a drive. Additive and idempotent, like control.sql. Days are unix
-- seconds / 86400 (UTC).

create table if not exists tax_evidence (        -- the country evidence of a checkout (§3), one row per item
  checkout_id text not null,
  item text not null,                              -- declared | ip | instrument (Art. 24f (a)/(f), (b), (c))
  country text not null,                           -- ISO 3166-1 alpha-2; the IP itself is never stored
  day integer not null,                            -- the day it was given
  primary key (checkout_id, item));
create table if not exists tax_journal (         -- the bookings: append-only and hash-chained (§11, GoBD)
  seq integer primary key,                         -- 1, 2, 3 ... without gaps
  day integer not null,                            -- the payment's (or reversal's) day
  kind text not null,                              -- sale | reversal | voucher_sale
  checkout_id text not null,
  event_id integer,                                -- the payment_events row it books (each once)
  provider text, method text, provider_ref text,
  country text not null,                           -- the buyer's (for a reverse charge the VAT ID's)
  scheme text not null,                            -- domestic | oss | non_eu | reverse_charge
  rate_permille integer not null,
  gross_cents integer not null, net_cents integer not null, vat_cents integer not null,
  month text not null, quarter text not null,      -- 2026-10, 2026-Q4
  corrects_period text,                            -- a reversal of an OSS sale of an earlier quarter
  evidence text not null,                          -- declared,ip,instrument as codes, a dash for none
  rule text not null,                              -- how the evidence resolved (azlin-tax evidence)
  conflict integer not null default 0,             -- an item named another country
  service text not null,                           -- the receipt's line (§7)
  vat_id text,                                     -- a business buyer's VAT ID, reverse charge only
  currency text,                                   -- the charged currency when not EUR (gross_cents are then the euros the provider settled)
  charged_cents integer,                           -- the charged gross in that currency's minor unit
  prev_hash text not null,
  hash text not null unique,                       -- SHA-256 over prev_hash and the entry (azlin-tax journal)
  booked_day integer not null);                    -- the day it was posted
create unique index if not exists tax_journal_event on tax_journal(event_id) where event_id is not null;
create index if not exists tax_journal_day on tax_journal(day);
create index if not exists tax_journal_checkout on tax_journal(checkout_id);
create trigger if not exists tax_journal_no_update before update on tax_journal begin select raise(abort, 'tax_journal is append-only (GoBD): book a correction instead'); end;
create trigger if not exists tax_journal_no_delete before delete on tax_journal begin select raise(abort, 'tax_journal is append-only (GoBD): book a correction instead'); end;
create table if not exists tax_filings (         -- what was filed (§9), with the figures as filed
  id integer primary key,
  return_kind text not null,                       -- ustva | oss | zm | ust_annual
  period text not null,                            -- 2026-10, 2026-Q4, 2026
  figures text not null,                           -- the JSON azctl produced and the operator filed
  journal_seq_to integer not null,                 -- the last journal entry it covers
  filed_day integer not null,
  reference text,                                  -- the BZSt's reference number, the ELSTER transfer ticket
  paid_day integer,
  note text,
  anchor text);                                    -- REVIEW28 T2-15: the operator's audit key's signature over this filing (kind, period, the figures' hash, the journal entry it covers and that entry's hash, the books' head), with the key's id: the chain alone proves nothing about a cut tail or a rewrite with recomputed hashes, the anchor does for everything up to the entry it names (azctl finance journal checks it); null on rows from before
create unique index if not exists tax_filings_once on tax_filings(return_kind, period, journal_seq_to, filed_day, coalesce(reference, ''), coalesce(note, '')) where anchor is not null;   -- the same filing is one row, also two attempts at once (record_filed's insert is idempotent by the same key); rows from before the anchor are outside it
create trigger if not exists tax_filings_no_delete before delete on tax_filings begin select raise(abort, 'tax_filings are kept for 10 years'); end;
create trigger if not exists tax_filings_fill_only before update on tax_filings
  when new.id is not old.id or new.return_kind is not old.return_kind or new.period is not old.period or new.figures is not old.figures
    or new.journal_seq_to is not old.journal_seq_to or new.filed_day is not old.filed_day or new.anchor is not old.anchor
    or (old.paid_day is not null and new.paid_day is not old.paid_day)
    or (old.reference is not null and new.reference is not old.reference)
    or (old.note is not null and new.note is not old.note)
  begin select raise(abort, 'a filing is kept as it was filed: only the payment day, the reference and the note it lacked are filled in (a correction is a new row)'); end;
create table if not exists tax_settings (        -- the operator's choices the token server reads (§13)
  key text primary key,                            -- oss_since | taxation | ustva | extension | policy:<CC> | registered:<CC>
  value text not null,
  day integer not null);                           -- when it was set
create table if not exists books_journal (       -- the books beside the sales: purchase invoices, their stornos and payments, manual bookings, closed years
  seq integer primary key,                         -- 1, 2, 3 ... without gaps
  day integer not null,                            -- the voucher's day
  kind text not null,                              -- invoice | storno | payment | manual | closing
  body text not null,                              -- the record as JSON (azlin-tax books); hashed byte for byte
  prev_hash text not null,
  hash text not null unique);                      -- SHA-256 over prev_hash and the record (azlin-tax books::Record)
create index if not exists books_journal_kind on books_journal(kind, day);
create trigger if not exists books_journal_no_update before update on books_journal begin select raise(abort, 'books_journal is append-only (GoBD): record a storno or a correction instead'); end;
create trigger if not exists books_journal_no_delete before delete on books_journal begin select raise(abort, 'books_journal is append-only (GoBD): record a storno or a correction instead'); end;

-- ARCH29 9.12.2 B2: the payer side's answers of a request asked again (the scopes Issue, Abandon, Checkout); the drive scopes' are in `accounts`.
create table if not exists payer_answers (  -- same columns as idempotent_answers
  scope text not null,
  key_hash text not null, caller_hash text not null,
  answer text not null,
  mac text not null,
  day integer not null,
  primary key (scope, key_hash, caller_hash));
-- ARCH29 9.12.2 B2.4: a credit's spend: the months a checkout gave to a locked drive, the SOURCE of the months the apply adds; deleted only by the give-back; kept 35 days.
create table if not exists credit_spends (
  key text primary key,                 -- the credit mark's key, H(drive, period_until, n)
  checkout_id text not null,
  take integer not null,
  at integer not null);                 -- unix seconds, this database's clock
create index if not exists credit_spends_at on credit_spends(at);

-- Credits (version 6): the payer side of a top-up. Its checkout is an ordinary one (tier `credits`); the account it is for stands here only sealed, under the token server's secret.
create table if not exists credit_topups (
  topup text primary key,               -- the id the app sees; never the checkout's
  checkout_id text not null unique,
  request text not null unique,         -- a keyed hash of the order's key: asked again, it is the same top-up
  said text not null,                   -- a hash of what the order said: its key names one order
  account_tag text not null,            -- a keyed hash of the account
  code_tag text not null unique,        -- a keyed hash of its redeem code
  link text not null,                   -- sealed: the account, the name of its deposits, its redeem code and the machine that is told it, and the way to pay an automatic charge was asked with
  gen integer not null,                 -- the token-master generation of the tags and the seal
  currency text not null, amount_micros integer not null,
  page text,                            -- the payer's page, while it is open
  auto integer not null default 0,      -- 1: made by the automatic top-up
  keep_method integer not null default 0, -- 1: the payer let us charge this way to pay again
  charge text,                          -- an automatic charge: tried (asked for, no answer that says) | asked (the provider took it) | refused; null before
  moves integer not null default 0,     -- the movements it made in the ledger
  credited_micros integer not null default 0, -- what they come to
  intent_micros integer,                -- the next one, written before the ledger moves: whoever finds it finishes it
  day integer not null);
create index if not exists credit_topups_tag on credit_topups(account_tag);
create index if not exists credit_topups_intent on credit_topups(topup) where intent_micros is not null;  -- the tick
create table if not exists credit_refunds (    -- the refunds an account's owner asked for: one at a time for a top-up, another only after one that came back
  topup text not null, n integer not null,
  request text not null,                -- the signed request that asked: sent again, it gets this row's answer
  amount_micros integer not null,       -- what leaves the balance
  paid_cents integer not null,          -- what goes back, in the currency's smallest unit
  payment text not null,                -- the provider's payment it goes back from, found before the credit leaves
  state text not null,                  -- asked | debited | sent | returning | returned | refused
  tried integer not null default 0,     -- 1: the provider was asked at least once, so it is looked up before it is asked again
  provider_refund text,                 -- the provider's name of the refund, once it answered
  before_event integer not null,        -- the checkout's newest payment event when it was asked
  event_id integer,                     -- the provider's event about this refund (payment_events.id): counted here and not as money taken back
  busy_until integer,                   -- one run carries it at a time (unix seconds)
  asked_day integer not null,
  checked_day integer not null,         -- the last day its rows in the ledger were compared, and the provider asked whether a sent one arrived
  primary key (topup, n));
create unique index if not exists credit_refunds_one on credit_refunds(topup) where state in ('asked', 'debited', 'sent', 'returning');
create index if not exists credit_refunds_open on credit_refunds(state) where state in ('asked', 'debited', 'returning');  -- the tick
create index if not exists credit_refunds_watch on credit_refunds(checked_day);  -- the tick
create table if not exists credit_methods (    -- the way to pay an account keeps for its automatic top-up
  account_tag text primary key,
  provider text not null, method text not null,
  kept text not null,                   -- sealed: the account and the provider's names of it
  paid_event integer not null,          -- the payment it came from (payment_events.id): a later one replaces it, an earlier one never
  gen integer not null,                 -- the token-master generation of the tag and the seal
  day integer not null);
create table if not exists credit_marks (      -- what the tick keeps between its runs: `events`, how far it read payment_events for top-ups; `day`, the last day it checked. `map_epoch:<root>:<cluster>`: the highest epoch of the cluster map that was taken; `map_key_gen:<root>`: the highest generation of the map key that was believed: a restored or changed `ctl` brings no older map and no replaced key back
  name text primary key, value integer not null);
