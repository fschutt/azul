-- schema/control.sql: the `ctl` database (planning/architecture.md 4.1). AzCtl and the token server write it. A server only reads it.
--
-- Its text is one of nine: common.sql has the tables that every database has, and each of the eight databases has a file of its own.
-- Where a table lives follows from who writes it: what a server writes is in fleet.sql, tele.sql and bulk.sql, the releases are in rel.sql.
--
-- Every statement says `if not exists`, so applying the file again changes no table. A column is only ever added.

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
  sig text);                            -- counts only when signed; a signed one outlives the row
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
-- moderation (DSA Art. 16-18); nodes poll link_blocks and refuse the listed links / objects
create table if not exists link_blocks (
  id integer primary key, bucket text not null, link_id text,   -- a public link, or
  object_key text,                                             -- one object (when the link maps to it)
  reason text not null, report_id integer, created_at integer not null, lifted_at integer,
  sig text);                            -- a block counts only when signed; only a signed lift lifts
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
  uses text not null default '',        -- what it may sign: map,seeds,prices,restores,skips,endpoints,orders or a part of it
  lowest integer not null default 0);   -- the lowest generation that still signs beside this one: a stolen key ends with the word for the next
create table if not exists database_lists (  -- where a server finds the databases, and with which token (azlin_cluster_map::endpoints): `azctl db move` and `azctl db token rotate` write them, and the servers hand them on to each other
  server integer not null,              -- nodes.id
  number integer not null,              -- the highest of a server counts
  key_gen integer not null, sig text not null,  -- the map key, and its signatures over body
  body text not null,                   -- JSON; each token in it is sealed to this one server
  made_at integer not null,
  primary key (server, number));
create table if not exists key_ends (   -- the operator's word that a payments key or a key of a metadata group has ended (azlin-keycert): the leader of the group brings it to the servers that vote
  key text primary key,                 -- the name of the key, 96 hex digits
  text text not null,                   -- azlin-key-revoke-v1: whose key, since when, and the signature of a map key over both; nothing beside it counts
  made_at integer not null);
create table if not exists account_orders (  -- the operator's orders about an account (azlin-oprows): the leader of the metadata group brings them into the registry
  account text not null,                -- 32 hex digits
  number integer not null,              -- goes up by one for each order about the account; the registry carries them out in this order
  text text not null,                   -- azlin-account-order-v1 with the signature of a map key; nothing beside it counts
  made_at integer not null,
  primary key (account, number));
create table if not exists moved_databases (  -- the databases that `azctl db move` gave an address of their own: an azctl that does not know the address stops before it reads or writes a table at the old one
  db text primary key,                  -- rel
  url text not null,                    -- where it is, for a person to read: no program goes to an address because it stands here
  closed_at integer not null,           -- since then the tables at the address of ctl take no write
  copied_at integer);                   -- since then every row is at the new address; null: the copy is not complete, and the next `azctl db move` goes on with it
-- RCONTROL17 RC11: an index for every query that runs often (Turso bills the rows a query reads).
-- `schema apply` creates them after the tables and their newer columns (hrana::apply_schema).
create index if not exists buckets_block on buckets(block_id);                 -- every node's poll
create index if not exists revocations_created on revocations(created_at);     -- every node's poll
create index if not exists access_keys_bucket on access_keys(bucket);          -- every node's poll
create index if not exists link_blocks_bucket on link_blocks(bucket);          -- every node's poll
create index if not exists share_grants_bucket on share_grants(bucket);              -- every node's poll
create index if not exists share_grants_grantee on share_grants(grantee_drive);      -- a drive's shares
create index if not exists cluster_maps_newest on cluster_maps(cluster, epoch desc);  -- every node's poll
