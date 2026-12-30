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
