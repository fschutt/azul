-- Version 2 (CHAOSBLOCK28 release-rollback, 133eaacc): hw_profiles_frozen fires only when a frozen
-- column's value changes. control.sql creates its triggers "if not exists", so a database of version 1
-- keeps the old one, which refused a covered profile registered again unchanged: drop it, and
-- control.sql's additive apply after this step creates the new one.
drop trigger if exists hw_profiles_frozen;
