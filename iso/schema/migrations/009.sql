-- 009: the end of an order by hand, schema version 9. The three new tables (ended_orders in biz.sql, drive_time in accounts.sql, bucket_fill in control.sql) come with the
-- schema files' additive apply. The table of version 8 goes: no order was ever withdrawn from, and no database of a customer was at version 8.
drop table if exists withdrawals;
