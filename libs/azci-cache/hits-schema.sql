-- The counter database of cache.azlin.io: a SECOND database that holds the hit counters only. The Worker has its write token
-- (a leak of it can only edit counters); `azci cache evict` reads it. One row for each entry key
-- and UTC day (the day is the only time kept). Run with `azci cache init-hits-db`; safe to run again.
-- day is YYYY-MM-DD in UTC, key the key of the entry that was asked for and found, n how many times that day.
CREATE TABLE IF NOT EXISTS hits (
  day TEXT NOT NULL,
  key TEXT NOT NULL,
  n INTEGER NOT NULL,
  PRIMARY KEY (day, key)
) WITHOUT ROWID;
