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
