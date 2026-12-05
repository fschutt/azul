-- The one table of the notify worker. The setup script applies this file; every statement can run again.
-- `confirmed_at` stays empty until a double opt-in exists. The worker never sets it.
CREATE TABLE IF NOT EXISTS subscribers (
  id integer PRIMARY KEY,
  email text NOT NULL,
  product text NOT NULL,
  created_at text NOT NULL,
  consent_version text NOT NULL,
  confirmed_at text,
  UNIQUE (email, product)
);

-- The worker counts the signups of the last hour on every request.
CREATE INDEX IF NOT EXISTS subscribers_created_at ON subscribers (created_at);
