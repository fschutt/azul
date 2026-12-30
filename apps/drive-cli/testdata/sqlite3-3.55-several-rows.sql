/* WARNING: Script requires that SQLITE_DBCONFIG_DEFENSIVE be disabled */
PRAGMA foreign_keys=OFF;
BEGIN TRANSACTION;
CREATE TABLE plain(id INTEGER PRIMARY KEY AUTOINCREMENT, note TEXT, v REAL);
INSERT INTO plain VALUES(1,'one',0.1),
  (2,unistr('two\u000alines'),9.0e+999),
  (3,NULL,-1.5),
  (4,'it''s; so',1.0e+300),
  (5,unistr('tab\u0009\u001b[1m'),3.0);
CREATE TABLE IF NOT EXISTS "odd name"("a b" TEXT PRIMARY KEY, x BLOB) WITHOUT ROWID;
INSERT INTO "odd name" VALUES('k',x'00ff'),
  ('l',x'000000');
CREATE TABLE gen(a INT, b AS (a*2) STORED);
INSERT INTO gen VALUES(1),
  (2),
  (3);
PRAGMA writable_schema=ON;
INSERT INTO sqlite_schema(type,name,tbl_name,rootpage,sql)VALUES('table','words','words',0,'CREATE VIRTUAL TABLE words USING fts5(t)');
CREATE TABLE IF NOT EXISTS 'words_data'(id INTEGER PRIMARY KEY, block BLOB);
INSERT INTO words_data VALUES(1,x'0204'),
  (10,x'000000000101010001010101'),
  (137438953473,x'0000001d02306101020201020201036361740202030103646f67010203040908');
CREATE TABLE IF NOT EXISTS 'words_idx'(segid, term, pgno, PRIMARY KEY(segid, term)) WITHOUT ROWID;
INSERT INTO words_idx VALUES(1,x'',2);
CREATE TABLE IF NOT EXISTS 'words_content'(id INTEGER PRIMARY KEY, c0);
INSERT INTO words_content VALUES(1,'a dog'),
  (2,'a cat');
CREATE TABLE IF NOT EXISTS 'words_docsize'(id INTEGER PRIMARY KEY, sz BLOB);
INSERT INTO words_docsize VALUES(1,x'02'),
  (2,x'02');
CREATE TABLE IF NOT EXISTS 'words_config'(k PRIMARY KEY, v) WITHOUT ROWID;
INSERT INTO words_config VALUES('version',4);
ANALYZE sqlite_schema;
INSERT INTO sqlite_stat1 VALUES('words_content',NULL,'2'),
  ('words_idx','words_idx','1 1 1'),
  ('words_config','words_config','1 1'),
  ('words_data',NULL,'3'),
  ('words_docsize',NULL,'2'),
  ('gen',NULL,'3');
INSERT INTO sqlite_stat1 VALUES('plain','plain_note','5 1'),
  ('odd name','odd name','2 1');
ANALYZE sqlite_schema;
INSERT INTO sqlite_stat4 VALUES('words_idx','words_idx','1 1','0 0','0 0',x'03090c'),
  ('words_config','words_config','1','0','0',x'021b76657273696f6e'),
  ('plain','plain_note','1 1','0 0','0 0',x'03000103');
INSERT INTO sqlite_stat4 VALUES('plain','plain_note','1 1','1 1','1 1',x'031d01697427733b20736f04'),
  ('plain','plain_note','1 1','2 2','2 2',x'0313096f6e65'),
  ('plain','plain_note','1 1','3 3','3 3',x'031d01746162091b5b316d05');
INSERT INTO sqlite_stat4 VALUES('plain','plain_note','1 1','4 4','4 4',x'031f0174776f0a6c696e657302'),
  ('odd name','odd name','1','0','0',x'020f6b'),
  ('odd name','odd name','1','1','1',x'020f6c');
CREATE TABLE IF NOT EXISTS sqlite_sequence(name,seq);
DELETE FROM sqlite_sequence;
INSERT INTO sqlite_sequence VALUES('plain',5);
CREATE VIEW few AS SELECT * FROM plain WHERE id<3;
CREATE TRIGGER tr AFTER INSERT ON gen BEGIN INSERT INTO plain(note) SELECT 'x' WHERE new.a>5; END;
CREATE INDEX plain_note ON plain(note);
PRAGMA writable_schema=OFF;
COMMIT;
