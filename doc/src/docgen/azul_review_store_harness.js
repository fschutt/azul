'use strict';
/* The harness of azul_review_test.rs: the store of the review tool (`azul-review.js`) against a
   small fake IndexedDB.

   The file loads as a module (the page has no `module`) and gives back its six calls. Every call is
   made from the place where the tool makes it, and the fake database keeps what a browser keeps: a
   write in a read-only transaction is an error, a transaction completes after its requests, and an
   upgrade creates the two stores once.

   The file comes in the environment: AZ_REVIEW_JS. A failed check ends the process with a message;
   a run that passes prints `ok <number of checks>`. */
const assert = require('assert');

let checks = 0;
function check(name, fn) {
  return Promise.resolve().then(fn).then(
    () => { checks += 1; },
    (e) => { console.error('FAILED: ' + name + '\n' + (e && e.stack || e)); process.exit(1); }
  );
}

/* ---- the fake database ---- */
function fakeIndexedDB() {
  const dbs = {};
  const log = { opens: [], transactions: [] };
  const api = {
    log,
    /* the next request of this kind fails with `error` */
    failNext: null,
    open(name, version) {
      log.opens.push([name, version]);
      const req = { result: null, error: null };
      setImmediate(() => {
        let d = dbs[name];
        if (!d) d = dbs[name] = { version: 0, stores: {} };
        const db = {
          objectStoreNames: { contains: (n) => n in d.stores },
          createObjectStore(n, options) {
            d.stores[n] = { keyPath: options.keyPath, auto: !!options.autoIncrement, rows: new Map(), next: 1, indexes: [] };
            return { createIndex(i) { d.stores[n].indexes.push(i); } };
          },
          transaction(storeName, mode) {
            assert(storeName in d.stores, 'no store ' + storeName);
            log.transactions.push([storeName, mode]);
            const store = d.stores[storeName];
            const t = { error: null, oncomplete: null, onerror: null, pending: 0 };
            const request = (kind, work) => {
              if (kind !== 'getAll' && mode === 'readonly') throw new Error('ReadOnlyError: ' + kind + ' in a read-only transaction');
              const r = { result: undefined, error: null };
              t.pending += 1;
              setImmediate(() => {
                if (api.failNext === kind) {
                  api.failNext = null;
                  r.error = new Error('failed ' + kind);
                  /* the error event goes to the request first and then up to the transaction */
                  r.onerror && r.onerror({ target: r });
                  t.onerror && t.onerror({ target: r });
                  return;
                }
                r.result = work();
                r.onsuccess && r.onsuccess({ target: r });
                t.pending -= 1;
                if (t.pending === 0) setImmediate(() => t.oncomplete && t.oncomplete());
              });
              return r;
            };
            t.objectStore = (n) => {
              assert.strictEqual(n, storeName, 'the transaction is on another store');
              const keyOf = (rec) => (store.auto && rec[store.keyPath] === undefined ? store.next++ : rec[store.keyPath]);
              return {
                add: (rec) => request('add', () => {
                  const key = keyOf(rec);
                  if (store.rows.has(key)) throw new Error('ConstraintError');
                  store.rows.set(key, Object.assign({}, rec, { [store.keyPath]: key }));
                  return key;
                }),
                put: (rec) => request('put', () => {
                  const key = keyOf(rec);
                  store.rows.set(key, Object.assign({}, rec, { [store.keyPath]: key }));
                  return key;
                }),
                delete: (key) => request('delete', () => { store.rows.delete(key); }),
                getAll: () => request('getAll', () => Array.from(store.rows.values()))
              };
            };
            return t;
          }
        };
        req.result = db;
        if (d.version < version) {
          d.version = version;
          req.onupgradeneeded && req.onupgradeneeded({});
        }
        req.onsuccess && req.onsuccess();
      });
      return req;
    },
    dump(storeName) { return Array.from(dbs['azul-review'].stores[storeName].rows.values()); }
  };
  return api;
}

(async () => {
  global.indexedDB = fakeIndexedDB();
  const idb = global.indexedDB;
  const Db = require(process.env.AZ_REVIEW_JS);
  assert.deepStrictEqual(Object.keys(Db).sort(), ['addComment', 'deleteComment', 'deleteEdit', 'getAll', 'getAllEdits', 'putEdit']);

  await check('an empty database gives empty lists, and the first call creates both stores', async () => {
    assert.deepStrictEqual(await Db.getAll(), []);
    assert.deepStrictEqual(await Db.getAllEdits(), []);
    assert.deepStrictEqual(idb.log.opens[0], ['azul-review', 2]);
    assert(idb.log.opens.every((o) => o[0] === 'azul-review' && o[1] === 2), 'every call opens version 2 of azul-review');
  });

  await check('a comment is added with a new id, listed and deleted', async () => {
    const first = await Db.addComment({ page: '/a', quote: 'q1', comment: 'c1', ts: 1 });
    const second = await Db.addComment({ page: '/a', quote: 'q2', comment: 'c2', ts: 2 });
    assert.strictEqual(first, 1);
    assert.strictEqual(second, 2);
    assert.deepStrictEqual((await Db.getAll()).map((r) => [r.id, r.quote]), [[1, 'q1'], [2, 'q2']]);
    await Db.deleteComment(first);
    assert.deepStrictEqual((await Db.getAll()).map((r) => r.id), [2]);
    assert.deepStrictEqual(await Db.getAllEdits(), [], 'the edits are another store');
  });

  await check('an edit is put by its key: the same key is one row, another key is another row', async () => {
    assert.strictEqual(await Db.putEdit({ key: '/a#0', page: '/a', orig: 'x', edited: 'y', ts: 1 }), undefined);
    await Db.putEdit({ key: '/a#0', page: '/a', orig: 'x', edited: 'z', ts: 2 });
    await Db.putEdit({ key: '/a#1', page: '/a', orig: 'u', edited: 'v', ts: 3 });
    const edits = await Db.getAllEdits();
    assert.deepStrictEqual(edits.map((r) => [r.key, r.edited]), [['/a#0', 'z'], ['/a#1', 'v']]);
    assert.strictEqual(await Db.deleteEdit('/a#0'), undefined);
    assert.deepStrictEqual((await Db.getAllEdits()).map((r) => r.key), ['/a#1']);
    assert.deepStrictEqual((await Db.getAll()).map((r) => r.id), [2], 'the comments are untouched');
  });

  await check('a read is a read-only transaction and a write is a read-write one, on the store it names', async () => {
    idb.log.transactions.length = 0;
    await Db.getAll();
    await Db.getAllEdits();
    const id = await Db.addComment({ page: '/b', ts: 4 });
    await Db.deleteComment(id);
    await Db.putEdit({ key: '/b#0', page: '/b', ts: 5 });
    await Db.deleteEdit('/b#0');
    assert.deepStrictEqual(idb.log.transactions, [
      ['comments', 'readonly'],
      ['edits', 'readonly'],
      ['comments', 'readwrite'],
      ['comments', 'readwrite'],
      ['edits', 'readwrite'],
      ['edits', 'readwrite']
    ]);
  });

  await check('the calls of the tool in a row: list both stores together, then discard everything of the page', async () => {
    await Db.addComment({ page: '/b', quote: 'q', comment: 'c', ts: 6 });
    await Db.putEdit({ key: '/b#0', page: '/b', orig: 'x', edited: 'y', ts: 7 });
    const [all, edits] = await Promise.all([Db.getAll(), Db.getAllEdits()]);
    const mine = all.filter((r) => r.page === '/b');
    const myEdits = edits.filter((r) => r.page === '/b');
    assert.strictEqual(mine.length, 1);
    assert.strictEqual(myEdits.length, 1);
    await Promise.all(mine.map((r) => Db.deleteComment(r.id)).concat(myEdits.map((r) => Db.deleteEdit(r.key))));
    const [rest, restEdits] = await Promise.all([Db.getAll(), Db.getAllEdits()]);
    assert.deepStrictEqual(rest.map((r) => r.page), ['/a']);
    assert.deepStrictEqual(restEdits.map((r) => r.key), ['/a#1']);
  });

  await check('a failed request rejects the call with the error of the request', async () => {
    for (const [kind, call] of [
      ['add', () => Db.addComment({ page: '/c' })],
      ['delete', () => Db.deleteComment(99)],
      ['put', () => Db.putEdit({ key: '/c#0' })],
      ['delete', () => Db.deleteEdit('/c#0')],
      ['getAll', () => Db.getAll()],
      ['getAll', () => Db.getAllEdits()]
    ]) {
      idb.failNext = kind;
      await assert.rejects(call(), (e) => e instanceof Error && e.message === 'failed ' + kind, kind);
    }
  });

  console.log('ok ' + checks);
})();
