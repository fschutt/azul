-- The database of cache.azlin.io, format 2. The folder form of the same data is in libs/azci/CACHE_SCHEMA.md.
-- Every statement is safe to run again: this file is the create and the migration. `azci cache init-schema` runs it.

CREATE TABLE IF NOT EXISTS settings (
  name  TEXT PRIMARY KEY,
  value TEXT NOT NULL
) WITHOUT ROWID;

INSERT OR IGNORE INTO settings (name, value) VALUES ('format', '2');
INSERT OR IGNORE INTO settings (name, value) VALUES ('capacity_epoch', '1');
INSERT OR IGNORE INTO settings (name, value) VALUES ('quorum', '1');
INSERT OR IGNORE INTO settings (name, value) VALUES ('cutoff', '0');
INSERT OR IGNORE INTO settings (name, value) VALUES ('max_bytes', '0');
INSERT OR IGNORE INTO settings (name, value) VALUES ('used_bytes', '0');
-- a ceiling for one ecosystem is the setting max_bytes.<ecosystem> (azci cache set-capacity BYTES --ecosystem NAME); an ecosystem without one
-- is held by max_bytes alone

-- entries/<namespace>/<key>.json: the signed documents of one key, one row for each signer. `ecosystem` names the tool that made the files
-- (`rust` for every entry of before the word, `go`, and so on); `crate` holds the name of the unit. A database of before the column gets it
-- from `azci cache init-schema` (ALTER TABLE entries ADD COLUMN ecosystem ..., run once), and every row reads `rust` without a copy.
CREATE TABLE IF NOT EXISTS entries (
  namespace   TEXT    NOT NULL,
  key         TEXT    NOT NULL,
  signer      TEXT    NOT NULL,
  doc         TEXT    NOT NULL,
  crate       TEXT    NOT NULL,
  version     TEXT    NOT NULL,
  compile_ms  INTEGER NOT NULL,
  hit_ms      INTEGER NOT NULL DEFAULT 0,
  bytes       INTEGER NOT NULL,
  refs        INTEGER NOT NULL DEFAULT 0,
  inserted_at INTEGER NOT NULL,
  ecosystem   TEXT    NOT NULL DEFAULT 'rust',
  PRIMARY KEY (namespace, key, signer)
) WITHOUT ROWID;

DROP INDEX IF EXISTS entries_crate;
CREATE INDEX IF NOT EXISTS entries_unit ON entries (ecosystem, crate, version);

-- which blobs an entry names, to count the references of a blob
CREATE TABLE IF NOT EXISTS entry_blobs (
  namespace TEXT NOT NULL,
  key       TEXT NOT NULL,
  signer    TEXT NOT NULL,
  blob      TEXT NOT NULL,
  PRIMARY KEY (namespace, key, signer, blob)
) WITHOUT ROWID;

CREATE INDEX IF NOT EXISTS entry_blobs_blob ON entry_blobs (blob);

-- blobs/<id>: a file by the id of the digest of its PLAIN bytes, in parts of at most 1 MiB of plain bytes. `size` is the plain size of the
-- file, `stored` the bytes its parts take in the database (the capacity counts these).
CREATE TABLE IF NOT EXISTS blob_files (
  id     TEXT PRIMARY KEY,
  size   INTEGER NOT NULL,
  stored INTEGER NOT NULL,
  parts  INTEGER NOT NULL
) WITHOUT ROWID;

-- one part of a file, a row that decodes on its own: `encoding` is `zstd` (one frame) or `identity` (the plain bytes), `plain` the bytes
-- the part holds once decoded (a reader decodes into a buffer of that size and refuses a part that holds more or less)
CREATE TABLE IF NOT EXISTS blob_chunks (
  id       TEXT    NOT NULL,
  seq      INTEGER NOT NULL,
  parts    INTEGER NOT NULL,
  encoding TEXT    NOT NULL,
  plain    INTEGER NOT NULL,
  data     BLOB    NOT NULL,
  PRIMARY KEY (id, seq)
) WITHOUT ROWID;

-- the tables of the files before the encoding (blobs, blob_parts) were empty; the encoded files live in blob_files and blob_chunks
DROP TABLE IF EXISTS blob_parts;
DROP TABLE IF EXISTS blobs;

-- meta/<namespace>/<day>.jsonl: the rows of the writers, one line each (a row holds the crate, the target, the times and the sizes)
CREATE TABLE IF NOT EXISTS meta_rows (
  namespace TEXT NOT NULL,
  day       TEXT NOT NULL,
  id        TEXT NOT NULL,
  line      TEXT NOT NULL,
  PRIMARY KEY (namespace, day, id)
) WITHOUT ROWID;

-- evicted/<namespace>/<day>.jsonl: what was taken out, and why
CREATE TABLE IF NOT EXISTS evicted (
  namespace      TEXT    NOT NULL,
  key            TEXT    NOT NULL,
  signer         TEXT    NOT NULL,
  crate          TEXT    NOT NULL,
  version        TEXT    NOT NULL,
  bytes          INTEGER NOT NULL,
  hits           INTEGER NOT NULL,
  saved_ms       INTEGER NOT NULL,
  evicted_at     INTEGER NOT NULL,
  reason         TEXT    NOT NULL,
  capacity_epoch INTEGER NOT NULL,
  ecosystem      TEXT    NOT NULL DEFAULT 'rust',
  PRIMARY KEY (namespace, key, signer, capacity_epoch)
) WITHOUT ROWID;

-- the pool lists the release key signed: text and signature (hex), the highest serial is the one in force
CREATE TABLE IF NOT EXISTS pool_lists (
  serial    INTEGER PRIMARY KEY,
  text      TEXT    NOT NULL,
  sig       TEXT    NOT NULL,
  stored_at INTEGER NOT NULL
);
