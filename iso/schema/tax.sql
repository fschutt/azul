-- schema/tax.sql: Azlin's own VAT records (iso/docs/TAX-PLAN.md §13), applied after control.sql by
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
  note text);
create trigger if not exists tax_filings_no_delete before delete on tax_filings begin select raise(abort, 'tax_filings are kept for 10 years'); end;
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
