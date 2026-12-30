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
-- What an account of a storage has paid for (azlin_token::paid): only the number of the account, nothing of who paid (D37).
create table if not exists paid_accounts (
  account text primary key,             -- 32 hex digits
  rev integer not null,                 -- goes up by one with each change: a change is written over the revision that was read
  tier text, period_until integer,      -- the plan, and the day (days since 1970) its period ends
  version integer not null,             -- of the newest entitlement
  last_issued integer,                  -- the day of that one
  handed_over integer not null,         -- the version the storage has: `azctl pay deliver` brings the rows where it is lower
  seen text not null, pending text not null,  -- the payments that were counted, and the refunds that came before their payment
  gifts integer not null default 0,     -- of the days that are left, so many came from a voucher: nobody gets money for them
  mac text not null);                   -- a token master's MAC of the row
create index if not exists paid_accounts_owed on paid_accounts(account) where version > handed_over;
