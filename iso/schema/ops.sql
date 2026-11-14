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
