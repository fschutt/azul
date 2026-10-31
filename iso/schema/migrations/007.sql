-- Schema version 7 (TURSO27, ARCH27 RF5): Turso write discipline. control.sql's apply makes all of
-- it; the two statements below make room for its unique index.
-- - buckets.read_only_holds: who holds a bucket read-only (K1-1); a row without it reads as its
--   signed read_only_reason alone, so no row needs filling.
-- - leases: one holder at a time for a long operation (K2-8, K2-9).
-- - master_generations: written once, never deleted (triggers; K2-9).
-- - payment_events_once: a provider's event counts once (K2-17). A database from before it may
--   hold the same event twice (two deliveries at once), and the index could not be made over it:
--   `schema apply` failed. One row of each event stays, the others go, each with its payment_fx
--   row. As migration 001 did for recovery keys, the earliest (lowest id) stays - unless the tax
--   journal booked a copy: then the earliest booked one stays, because the journal books every
--   event it has not booked, and a deleted booked copy beside a kept unbooked one would be the
--   same sale booked twice. The journal is append-only: when it booked two copies, both bookings
--   stay, and the dropped copy's names an event that is gone; find those with
--   `select seq, event_id from tax_journal where event_id is not null and event_id not in
--   (select id from payment_events)` and book each one's correction. A second run deletes nothing.
-- (migrate() makes tax.sql's tables before the steps, so tax_journal is there to read.)
delete from payment_fx where event_id in (select p.id from payment_events p where p.provider_ref is not null and p.id != coalesce((select min(b.id) from payment_events b where b.checkout_id = p.checkout_id and b.kind = p.kind and b.provider_ref = p.provider_ref and exists (select 1 from tax_journal tj where tj.event_id = b.id)), (select min(e.id) from payment_events e where e.checkout_id = p.checkout_id and e.kind = p.kind and e.provider_ref = p.provider_ref)));
delete from payment_events where id in (select p.id from payment_events p where p.provider_ref is not null and p.id != coalesce((select min(b.id) from payment_events b where b.checkout_id = p.checkout_id and b.kind = p.kind and b.provider_ref = p.provider_ref and exists (select 1 from tax_journal tj where tj.event_id = b.id)), (select min(e.id) from payment_events e where e.checkout_id = p.checkout_id and e.kind = p.kind and e.provider_ref = p.provider_ref)));
