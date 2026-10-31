-- Schema version 7 (TURSO27, ARCH27 RF5): Turso write discipline. control.sql's apply makes all of
-- it; the two statements below make room for its unique index.
-- - buckets.read_only_holds: who holds a bucket read-only (K1-1); a row without it reads as its
--   signed read_only_reason alone, so no row needs filling.
-- - leases: one holder at a time for a long operation (K2-8, K2-9).
-- - master_generations: written once, never deleted (triggers; K2-9).
-- - payment_events_once: a provider's event counts once (K2-17). A database from before it may
--   hold the same event twice (two deliveries at once), and the index could not be made over it:
--   `schema apply` failed. As migration 001 did for recovery keys, the earliest row of each event
--   (the lowest id) stays, and the later copies go, each with its payment_fx row. A copy the tax
--   journal booked already keeps its booking (the journal is append-only); those bookings name an
--   event that is gone: `select seq, event_id from tax_journal where event_id is not null and
--   event_id not in (select id from payment_events)`, and each needs its correction booked.
--   A second run finds nothing to delete.
delete from payment_fx where event_id in (select id from payment_events where provider_ref is not null and id not in (select min(id) from payment_events where provider_ref is not null group by checkout_id, kind, provider_ref));
delete from payment_events where provider_ref is not null and id not in (select min(id) from payment_events where provider_ref is not null group by checkout_id, kind, provider_ref);
