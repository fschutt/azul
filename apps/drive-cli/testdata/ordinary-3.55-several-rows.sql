PRAGMA foreign_keys=OFF;
BEGIN TRANSACTION;
CREATE TABLE letters(id INTEGER PRIMARY KEY, body TEXT NOT NULL);
INSERT INTO letters VALUES(1,'Greetings from Vienna; select one'),
  (2,'SELECT * FROM letters; -- all of them'),
  (3,unistr('it''s "quoted"; from\u000aselect\u000d\u000a;end;')),
  (4,'/* from */ '' ; '' select'),
  (5,'INSERT INTO letters VALUES(9,''x'');');
CREATE TABLE IF NOT EXISTS "from"("select" TEXT, "from" INT, [where;] TEXT, "a""b" TEXT);
INSERT INTO "from" VALUES('select',1,'from','x'),
  ('from',2,';select','y');
CREATE TABLE IF NOT EXISTS "select"(id INTEGER PRIMARY KEY, "from" TEXT REFERENCES "from"("select"));
INSERT INTO "select" VALUES(1,'from'),
  (2,'select');
CREATE TABLE items(id INTEGER PRIMARY KEY, name TEXT CHECK(length(name) BETWEEN 1 AND 20), price INT CHECK(price >= 0 AND name <> 'from'), open INT DEFAULT (abs(-1)), total INT GENERATED ALWAYS AS (price * 2) STORED, shout TEXT AS (upper(name)) VIRTUAL, CHECK(open IN (0,1)));
INSERT INTO items VALUES(1,'apple',3,1),
  (2,'Pear',5,0),
  (3,'fig',7,1);
CREATE TABLE log(what TEXT);
CREATE VIEW open_items AS SELECT i.id, i.name, (SELECT count(*) FROM letters) AS n FROM items i WHERE i.open = 1;
CREATE VIEW counted AS WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 5) SELECT i FROM n;
CREATE TRIGGER item_added AFTER INSERT ON items WHEN (SELECT count(*) FROM log) < 100 BEGIN INSERT INTO log SELECT 'added ' || name FROM items WHERE id = new.id; SELECT CASE WHEN new.price > 1000 THEN raise(ABORT, 'too much; select less') END; END;
CREATE TRIGGER through_the_view INSTEAD OF INSERT ON open_items BEGIN INSERT INTO items(name, price, open) SELECT new.name, 1, 1; END;
CREATE INDEX items_open ON items(name) WHERE open = 1;
CREATE UNIQUE INDEX items_lower ON items(lower(name), price + 1);
CREATE INDEX items_total ON items(total) WHERE shout IS NOT NULL;
COMMIT;
