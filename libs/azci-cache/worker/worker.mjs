// https://cache.azlin.io, the compile cache of AzCI. The Worker only reads.
//
//   GET /v2/entries/<ecosystem>/<key>  the signed entries kept for one key of one ecosystem (`rust`, `go`, and so on), a JSON array (one
//                                   for each signer); /v2/entries/pool/<key> is the old name of the path of `rust`
//   GET /v2/entries/<ecosystem>/<key>?pull=1  the same answer for a cache that copies the entries of this host: the count of the entry stays as it is
//   GET /v2/index?after=<cursor>  the entries of the pool, one row for each key and signer, in pages (see `entryIndex`)
//   GET /v2/blobs/<id>/<seq>        one part of a file, at most 1 MiB of plain bytes; the answer says how many parts the file has
//                                   (x-azci-parts, kept in each part row, so a part is one row read). The body is the part as it is
//                                   stored: x-azci-encoding is `zstd` (one frame) or `identity`, x-azci-plain-size the bytes it holds
//                                   decoded. A part is named by the digest of its file, so it
//                                   keeps its bytes and is cached for good.
//   GET /v2/pool-list               the pool list in force: the text the release key signed
//   GET /v2/pool-list.sig           its signature (the binary signature set)
//                                   both carry an `etag` (the SHA-256 of the bytes) and answer 304 to a matching `if-none-match`
//   GET /v2/status.json             the fill, the quorum and the counts, as JSON
//   GET /                           the front page: what this host is, how full it is, what it holds for each crate
//
// The routes of a build: a reader that compiles with the cache asks for /v2/pool-list and /v2/pool-list.sig (once an hour, when it has no
// list or an old one: `ensure_pool_list` in libs/azci/src/cache_http.rs), for /v2/entries/pool/<key> (one request for each crate and key:
// `entries_of` there) and for /v2/blobs/<id>/<seq> (`blob_of`). /v2/status.json and the front page are for people and for
// `commands.sh`; no function of AzCI asks for them while it compiles.
//
// Every answer carries x-azci-cache-fill when the percent of the database that is used is known (read from its size, looked up at most
// once a minute; the answer goes out first and the fill is read after it, so an answer from the cache stays away from the database). A reader
// that sees it over 80 prints one line.
// Every answer carries `server-timing: db;dur=N` (the milliseconds the Worker waited for the database) and `x-azci-queries: N` (the
// statements it sent), 0 and 0 for an answer from memory, so a reader can tell the time of the database from the time of the Worker.
// The status and the front page ask the database once: their statements go out as ONE pipeline request, and the answer is kept in the cache
// of the Worker for a minute, so a view of the page or `azci cache stats` pays for a cold database once a minute.
// The pool list and its signature are ONE entry of that cache for a minute (POOL_LIST_SECONDS): the row of the highest serial holds both, it is
// read together with the fill in one request, and the two routes answer from the same entry, so the list and the signature a reader
// receives within that minute are of one serial. A new serial reaches readers within a minute.
// The entries of a key are kept in the cache of the Worker for a minute as well (ENTRY_SECONDS), and so is the answer that a key has none:
// a signer that adds an entry, or the owner who removes one (`azci cache remove-entries`), reaches readers within that minute, the time the
// answer already tells a visitor to keep it (`max-age=60`). A part of a file is kept for good: its id is the digest of the file.
// Every answer that comes from that cache says `x-azci-edge: hit` (and `x-azci-queries: 0`); an answer that was read from the database says
// `x-azci-edge: miss`. The pool list, the entries and the parts carry an `etag` (the SHA-256 of the bytes) and answer 304 to a matching
// `if-none-match`. The count of a found entry goes up on EVERY answer that has the entry, also one from the cache: the count is made when
// the answer is given, whatever the answer was read from. The count needs the Worker secret HIT_MARK_KEY (the key of the keyed hash of
// countOnce); a Worker without it, or without the two counter secrets, counts no hit.
//
// The Worker reads the database with its read-only token (TURSO_READ_URL, TURSO_READ_TOKEN); the commands of `azci cache` on the
// machine of the owner hold the read-write token. The reader checks every signature with the release key it holds, and a database or
// a Worker that lies is refused there.

import { Buffer } from "node:buffer";
import { timingSafeEqual } from "node:crypto";
import { overHttp, unknownQuery } from "../../azci-site/door.mjs";
import { shell } from "../../azci-site/site.mjs";

const KEY = "[0-9]{1,5}-[0-9a-f]{8,128}";
const ENTRY = new RegExp(`^/v2/entries/([a-z][a-z0-9]{0,15})/(${KEY})$`);
const PART = new RegExp(`^/v2/blobs/(${KEY})/([0-9]{1,5})$`);
const FILL_SECONDS = 60;
const FRONT_SECONDS = 300;
// How long the Worker keeps the answer of the status and of the front page (a visitor keeps it for FRONT_SECONDS).
const STATUS_CACHE_SECONDS = 60;
// How long the Worker keeps the pool list and its signature (the readers keep them for as long, `max-age=60`).
const POOL_LIST_SECONDS = 60;
// The list of the entries (`/v2/index`): the rows of a page, and how long the Worker keeps one. AzCI asks for the list once in 300 seconds too.
const INDEX_ROWS = 1000;
const INDEX_SECONDS = 300;
// The cursor of a page is the last row of the page before it and our seal on it: `<key>:<signer>:<seal>`.
const CURSOR = new RegExp(`^(${KEY}):([0-9a-f]{1,64}):([0-9a-f]{32})$`);
// The trigger of the keep-warm read (the same text is in wrangler.toml).
const WARM_CRON = "*/5 * * * *";
const MOST_CRATES_SHOWN = 20;
const MISSING = "There is no such entry.";
// The privacy sentence of the footer of the page (the shared page shell).
const PRIVACY = "this host answers read requests, and for each entry that is asked for it adds one to a count that is kept for the key of the entry and the day, once for each visitor and day (a keyed hash of the address, made with a key that only the Worker holds, stays for one day in the cache of the edge, and the databases hold the count only).";

export default {
  async fetch(request, env, ctx) {
    // what this request spent on the database; the handlers add to it through `env.seen`
    const seen = { ms: 0, statements: 0 };
    const scoped = Object.create(env);
    scoped.seen = seen;
    return counted(await handle(request, scoped, ctx), seen);
  },

  async scheduled(event, env, ctx) {
    // every five minutes: one small read keeps the database awake, so that a build after a quiet hour finds it answering at once
    if (event.cron === WARM_CRON) {
      ctx.waitUntil(query(env, "SELECT value FROM settings WHERE name = 'format'").catch((error) => console.log(`warm: ${error.message}`)));
      return;
    }
    ctx.waitUntil(pruneHits(env).catch((error) => console.log(`hits: ${error.message}`)));
  },
};

// The headers of every answer: the time and the statements of the database, and where the answer came from (the cache of the Worker, or the
// database).
function counted(answer, seen) {
  const headers = new Headers(answer.headers);
  headers.set("server-timing", `db;dur=${seen.ms}`);
  headers.set("x-azci-queries", String(seen.statements));
  if (seen.statements > 0) headers.set("x-azci-edge", "miss");
  else if (seen.edge) headers.set("x-azci-edge", "hit");
  return new Response(answer.body, { status: answer.status, headers });
}

// This answer comes from the cache of the Worker.
function fromEdge(env) {
  if (env.seen) env.seen.edge = true;
}

async function handle(request, env, ctx) {
  const toHttps = overHttp(request.url);
  if (toHttps) return toHttps;
  const { pathname } = new URL(request.url);
  const head = request.method === "HEAD" && pathname === "/";
  if (request.method !== "GET" && !head) return plain(405, "Only GET is served here.", { allow: "GET" });
  const caller = request.headers.get("cf-connecting-ip") ?? "unknown";
  if (!(await env.LIMITER.limit({ key: caller })).success) {
    return tooMany();
  }
  const strange = unknownQuery(request.url, pathname === "/v2/index" ? ["after"] : ENTRY.test(pathname) ? ["pull"] : []);
  if (strange) return strange;
  let answer;
  try {
    answer = await route(request, env, ctx, pathname);
  } catch (error) {
    // the database is the one thing that can fail: a reader goes on with its own compile
    answer = plain(502, "The database is not answering.");
    console.log(`database: ${error.message}`);
  }
  return withFill(answer, env, ctx);
}

const tooMany = () => plain(429, "Too many requests. Try again in a minute.", { "retry-after": "60" });

async function route(request, env, ctx, pathname) {
  if (pathname === "/") return front(request, env, ctx);
  if (pathname === "/v2/status.json") return status(env, ctx);
  if (pathname === "/v2/pool-list" || pathname === "/v2/pool-list.sig") return poolList(request, env, ctx, pathname.endsWith(".sig"));
  if (pathname === "/v2/index") return entryIndex(request, env, ctx);
  const entry = ENTRY.exec(pathname);
  if (entry) return entries(request, env, ctx, entry[1] === "pool" ? "rust" : entry[1], entry[2]);
  const part = PART.exec(pathname);
  if (part) return blobPart(request, env, ctx, part[1], Number(part[2]));
  return plain(404, "There is no such path.");
}

// The signed documents of one key. Entries can be replaced and evicted, so the Worker keeps them for a minute only (ENTRY_SECONDS), and the
// answer that there is none too (a reader then compiles; a signer that adds the entry is seen within the minute). A reader checks the
// signature of every document and the digest of every file, so a document that is a minute old is at most a minute late.
// A key is the digest of a text that names the ecosystem, so the key of one ecosystem is no key of another; each ecosystem reads the rows of its
// own, and the copy of the edge cache is kept under the ecosystem as well. A database of before the column holds rust entries only, and the Worker
// reads it as it did (the rust query runs without the column when the column is absent).
const ENTRY_SECONDS = 60;

// `?pull=1` comes from a cache that copies the entries of this host: the answer is the same, from the same copy, and the count of the entry stays as
// it is.
async function entries(request, env, ctx, ecosystem, key) {
  const pull = new URL(request.url).searchParams.get("pull") === "1";
  const copy = new Request(`https://cache.azlin.io/v2/entries/${ecosystem}/${key}`);
  const cached = await caches.default.match(copy);
  if (cached) {
    fromEdge(env);
    if (cached.status !== 200) return plain(404, MISSING);
    if (!pull) countHit(request, env, ctx, key);
    return conditional(request, cached);
  }
  const select = "SELECT doc, bytes FROM entries WHERE namespace = 'pool' AND key = ?1";
  let rows;
  try {
    rows = await query(env, `${select} AND ecosystem = ?2 ORDER BY signer`, [key, ecosystem]);
  } catch (error) {
    if (ecosystem !== "rust" || !/no such column/i.test(error.message)) throw error;
    rows = await query(env, `${select} ORDER BY signer`, [key]);
  }
  if (rows.length === 0) {
    ctx.waitUntil(caches.default.put(copy, new Response(`${MISSING}\n`, { status: 404, headers: { "cache-control": `public, max-age=${ENTRY_SECONDS}` } })));
    return plain(404, MISSING);
  }
  if (!pull) countHit(request, env, ctx, key);
  // x-azci-stored: the bytes the database keeps for each entry (its files as stored, and its document), in the order of the documents.
  // A reader that sees an entry that takes longer to fetch than it took to compile compiles the crate and skips the files.
  const documents = `[${rows.map((row) => row.doc).join(",")}]`;
  const response = new Response(documents, {
    headers: {
      "content-type": "application/json",
      "cache-control": `public, max-age=${ENTRY_SECONDS}`,
      "x-azci-stored": rows.map((row) => String(row.bytes)).join(","),
      etag: await tagOf(Buffer.from(documents, "utf8")),
    },
  });
  ctx.waitUntil(caches.default.put(copy, response.clone()));
  return conditional(request, response);
}

// The entries of the pool as a list, for a cache that copies them: one row for each key and signer (crate, version, bytes, compile time, the
// second the entry was added and the ecosystem the entry belongs to), in pages of INDEX_ROWS. `after` is the `next` of the page before (the first
// page when it is not given). A page is read with ONE statement that seeks on the primary key, so a page costs the same at the end of the list as
// at its start, and it asks for one row more than the page holds to see whether more follow: `next` is the cursor of the last row of the page, or
// null on the last page. The answer is kept in the cache of the Worker for INDEX_SECONDS, carries an etag and answers 304. A page leaves the
// counts of the entries as they are.
//
// The database costs money for each row that is read, and a page reads up to 1001. So the list has only the pages that we gave out: a cursor that
// somebody made up (33-00000001:00, 33-00000002:00, and so on) has no seal of ours and is a 400 before the database. Then a whole day of requests
// reads the list 288 times at most in one place of the edge, however many cursors are tried.
const INDEX_SQL = "SELECT key, signer, crate, version, bytes, compile_ms, inserted_at, ecosystem FROM entries WHERE namespace = 'pool'";
// A database of before the ecosystem column holds rust entries only: the rows are read without the column and every row says rust.
const INDEX_SQL_BEFORE_COLUMN = "SELECT key, signer, crate, version, bytes, compile_ms, inserted_at FROM entries WHERE namespace = 'pool'";

async function indexRows(env, cursor, limit) {
  const run = (select) =>
    cursor
      ? query(env, `${select} AND (key, signer) > (?1, ?2) ORDER BY key, signer LIMIT ?3`, [cursor[1], cursor[2], limit + 1])
      : query(env, `${select} ORDER BY key, signer LIMIT ?1`, [limit + 1]);
  try {
    return await run(INDEX_SQL);
  } catch (error) {
    if (!/no such column/i.test(error.message)) throw error;
    return (await run(INDEX_SQL_BEFORE_COLUMN)).map((row) => ({ ...row, ecosystem: "rust" }));
  }
}

// Our seal on a cursor, 32 hex digits: a keyed hash (HMAC-SHA-256). The key is the token of the database, which every Worker of this host has and
// nobody else. With a new token the cursors of before end, and a reader begins at the first page.
async function sealOf(env, place) {
  const secret = await crypto.subtle.importKey("raw", Buffer.from(env.TURSO_READ_TOKEN, "utf8"), { name: "HMAC", hash: "SHA-256" }, false, ["sign"]);
  return Buffer.from(await crypto.subtle.sign("HMAC", secret, Buffer.from(`azci-cache index ${place}`, "utf8"))).toString("hex").slice(0, 32);
}

async function isOurs(env, [, key, signer, seal]) {
  return timingSafeEqual(Buffer.from(seal, "utf8"), Buffer.from(await sealOf(env, `${key}:${signer}`), "utf8"));
}

async function entryIndex(request, env, ctx) {
  const params = new URL(request.url).searchParams;
  // the tests have five entries and set pages of two
  const limit = env.INDEX_ROWS ?? INDEX_ROWS;
  const cursor = params.has("after") ? CURSOR.exec(params.get("after")) : null;
  if (params.has("after") && !(cursor && (await isOurs(env, cursor)))) return plain(400, "after is the next of the page before, as this host wrote it. Begin at the first page: /v2/index");
  const copy = new Request(`https://cache.azlin.io/v2/index${cursor ? `?after=${cursor[0]}` : ""}`);
  const cached = await caches.default.match(copy);
  if (cached) {
    fromEdge(env);
    return conditional(request, cached);
  }
  // A reader of the whole list asks for a page after the other, so a small number of new pages a minute is enough for it.
  if (!(await env.INDEX_LIMITER.limit({ key: request.headers.get("cf-connecting-ip") ?? "unknown" })).success) return tooMany();
  const rows = await indexRows(env, cursor, limit);
  const page = rows.slice(0, limit);
  const last = page[page.length - 1];
  const body = JSON.stringify({
    format: 1,
    count: page.length,
    next: rows.length > limit ? `${last.key}:${last.signer}:${await sealOf(env, `${last.key}:${last.signer}`)}` : null,
    entries: page.map((row) => ({ key: row.key, signer: row.signer, crate: row.crate, version: row.version, bytes: row.bytes, compile_ms: row.compile_ms, added: row.inserted_at, ecosystem: row.ecosystem })),
  });
  const response = new Response(body, {
    headers: { "content-type": "application/json", "cache-control": `public, max-age=${INDEX_SECONDS}`, etag: await tagOf(Buffer.from(body, "utf8")) },
  });
  ctx.waitUntil(caches.default.put(copy, response.clone()));
  return conditional(request, response);
}

// The answer, or 304 when the request holds its tag.
function conditional(request, response) {
  const tag = response.headers.get("etag");
  if (!matches(request.headers.get("if-none-match"), tag)) return response;
  return new Response(null, { status: 304, headers: { etag: tag, "cache-control": response.headers.get("cache-control") } });
}

// One hit of an entry is `n + 1` in the row of (day, key) of a SECOND database that holds the counters only: the key of the
// entry and the UTC day. The Worker holds a write token of that database only (a leak of it
// can only edit counters) as TURSO_HITS_URL and TURSO_HITS_TOKEN; when they are absent it skips the count. The count runs in
// ctx.waitUntil after the answer is made and its failure is swallowed (one log line): the answer leaves first.
// `azci cache evict` reads the sums of the last 90 days, on the machine of the owner; the cron below
// takes the rows older than that out.
//
// A visitor counts once for each entry and day: its address (cf-connecting-ip, which the edge sets on every request) is hashed with the
// key and the day, and the hash is kept for a day in the cache of the edge as the mark "counted". A visitor that asks a thousand times
// raises the count by one, so the count says how many visitors used an entry, and one address raises it by one at most for a day. The
// mark is a keyed hash (HMAC-SHA-256 with the Worker secret HIT_MARK_KEY) of the day, the key and the address. The Worker alone holds
// the key, so the mark of an address is known to the Worker alone. It lives in the cache of the edge only (the hit database gets the
// count). The mark is put after the count was written: when the database fails, the visitor stays unmarked and the next request of
// the visitor counts. A request that lacks the address header (a test, a local run) is counted as it comes.
const DAY_SECONDS = 86400;

function countHit(request, env, ctx, key) {
  if (!env.TURSO_HITS_URL || !env.TURSO_HITS_TOKEN || !markKey(env)) return;
  ctx.waitUntil(countOnce(request, env, ctx, key).catch((error) => console.log(`hits: ${error.message}`)));
}

// The key of the keyed hash: the secret HIT_MARK_KEY as it is set, without the white space around it; empty where it is not set.
function markKey(env) {
  return typeof env.HIT_MARK_KEY === "string" ? env.HIT_MARK_KEY.trim() : "";
}

// The mark of a visitor for an entry and a day, in hex: HMAC-SHA-256 over `day key address`.
async function visitorMark(env, day, key, address) {
  const secret = await crypto.subtle.importKey("raw", Buffer.from(markKey(env), "utf8"), { name: "HMAC", hash: "SHA-256" }, false, ["sign"]);
  return Buffer.from(await crypto.subtle.sign("HMAC", secret, Buffer.from(`${day} ${key} ${address}`, "utf8"))).toString("hex");
}

async function countOnce(request, env, ctx, key) {
  const day = new Date().toISOString().slice(0, 10);
  const address = request.headers.get("cf-connecting-ip");
  let mark = null;
  if (address) {
    mark = new Request(`https://cache.azlin.io/v2/counted/${day}/${await visitorMark(env, day, key, address.trim())}`);
    if (await caches.default.match(mark)) return;
  }
  await hitsExecute(env, "INSERT INTO hits (day, key, n) VALUES (?1, ?2, 1) ON CONFLICT(day, key) DO UPDATE SET n = n + 1", [day, key]);
  if (mark) ctx.waitUntil(caches.default.put(mark, new Response("", { headers: { "cache-control": `public, max-age=${DAY_SECONDS}` } })));
}

async function hitsExecute(env, sql, args) {
  const server = env.TURSO_HITS_URL.trim().replace(/^libsql:/, "https:").replace(/\/+$/, "");
  const response = await fetch(`${server}/v2/pipeline`, {
    method: "POST",
    headers: { authorization: `Bearer ${env.TURSO_HITS_TOKEN.trim()}` },
    body: JSON.stringify({ requests: [{ type: "execute", stmt: { sql, args: args.map(argument) } }, { type: "close" }] }),
  });
  if (!response.ok) throw new Error(`the counter database answered ${response.status}`);
  const [answer] = (await response.json()).results;
  if (answer.type !== "ok") throw new Error(answer.error.message);
}

// Once a day: the counters of days older than the 90 that count are taken out.
async function pruneHits(env) {
  if (!env.TURSO_HITS_URL || !env.TURSO_HITS_TOKEN) return;
  const oldest = new Date(Date.now() - 90 * 86400 * 1000).toISOString().slice(0, 10);
  await hitsExecute(env, "DELETE FROM hits WHERE day < ?1", [oldest]);
}

// One part of a blob. The id is the digest of the whole file, so the part is immutable: the cache of Cloudflare keeps it and
// the database is asked once. Its etag is the SHA-256 of the stored bytes.
async function blobPart(request, env, ctx, id, seq) {
  const key = new Request(`https://cache.azlin.io/v2/blobs/${id}/${seq}`);
  const cached = await caches.default.match(key);
  if (cached) {
    fromEdge(env);
    return conditional(request, cached);
  }
  const rows = await query(env, "SELECT data, parts, encoding, plain FROM blob_chunks WHERE id = ?1 AND seq = ?2", [id, seq]);
  if (rows.length === 0) return plain(404, "There is no such file part.");
  // The stored bytes go out as they are: the part is zstd or plain bytes in the row, named in x-azci-encoding, and the reader decodes it
  // into a buffer of x-azci-plain-size bytes. The header no-transform keeps a cache or a proxy from
  // decoding or recoding it on the way.
  const found = new Response(rows[0].data, {
    headers: {
      "content-type": "application/octet-stream",
      "cache-control": "public, max-age=31536000, immutable, no-transform",
      "x-azci-parts": String(rows[0].parts),
      "x-azci-encoding": String(rows[0].encoding),
      "x-azci-plain-size": String(rows[0].plain),
      "x-content-type-options": "nosniff",
      etag: await tagOf(rows[0].data),
    },
  });
  ctx.waitUntil(caches.default.put(key, found.clone()));
  return conditional(request, found);
}

// The pool list and its signature, from ONE entry of the cache of the Worker: the row of the highest serial, with the SHA-256 tag of each file.
// When the entry is missing, the row is read in ONE request to the database (together with the fill when that is not known), and the entry
// is put in the cache in one step, so the list and the signature of an answer are always of the same serial.
const POOL_SQL = "SELECT serial, text, sig FROM pool_lists ORDER BY serial DESC LIMIT 1";

async function poolPair(env, ctx) {
  const key = new Request("https://cache.azlin.io/__pool-list");
  const cached = await caches.default.match(key);
  if (cached) {
    fromEdge(env);
    return cached.json();
  }
  const statements = [[POOL_SQL]];
  const fillKnown = (await cachedFill(env)) !== undefined;
  if (!fillKnown) statements.push([FILL_SQL]);
  const [[row], settings] = await queryAll(env, statements);
  if (!fillKnown) keepFill(env, ctx, percentOf(env, settings));
  if (!row) return null;
  const pair = {
    serial: row.serial,
    text: row.text,
    sig: row.sig,
    tag_text: await tagOf(Buffer.from(row.text, "utf8")),
    tag_sig: await tagOf(Buffer.from(row.sig, "hex")),
  };
  ctx.waitUntil(caches.default.put(key, new Response(JSON.stringify(pair), { headers: { "cache-control": `max-age=${POOL_LIST_SECONDS}` } })));
  return pair;
}

// The ETag of a file: the SHA-256 of its bytes, as a strong tag.
async function tagOf(bytes) {
  const digest = await crypto.subtle.digest("SHA-256", bytes);
  return `"${Buffer.from(digest).toString("hex")}"`;
}

// True when `if-none-match` names the tag (a weak tag counts: this is the weak comparison of RFC 9110) or is `*`.
function matches(header, tag) {
  if (!header) return false;
  if (header.trim() === "*") return true;
  return header.split(",").some((one) => one.trim().replace(/^W\//, "") === tag);
}

async function poolList(request, env, ctx, signature) {
  const pair = await poolPair(env, ctx);
  if (!pair) return plain(404, "There is no pool list yet.");
  const tag = signature ? pair.tag_sig : pair.tag_text;
  const headers = { "cache-control": `public, max-age=${POOL_LIST_SECONDS}`, "x-azci-serial": String(pair.serial), etag: tag };
  if (matches(request.headers.get("if-none-match"), tag)) return new Response(null, { status: 304, headers });
  if (signature) {
    return new Response(Buffer.from(pair.sig, "hex"), { headers: { ...headers, "content-type": "application/octet-stream" } });
  }
  return new Response(pair.text, { headers: { ...headers, "content-type": "text/plain; charset=utf-8" } });
}

// How full the database is, as a percent. `null` while no cap is set. every command of `azci cache` that writes records `used_bytes`, so
// this is a read of two rows. The number is looked up once a minute.
const FILL_SQL = "SELECT name, value FROM settings WHERE name IN ('used_bytes', 'max_bytes')";

// The percent from the two settings rows.
function percentOf(env, rows) {
  const setting = Object.fromEntries(rows.map((row) => [row.name, Number(row.value)]));
  const max = Number(env.CACHE_STORE_MAX_BYTES || setting.max_bytes || 0);
  return max > 0 ? Math.min(999, Math.round(((setting.used_bytes || 0) * 100) / max)) : null;
}

// The percent is kept for a minute, and for the rest of this request in `env.seen.fill` (the status and the page read it with their other numbers).
function keepFill(env, ctx, percent) {
  if (env.seen) env.seen.fill = percent;
  ctx.waitUntil(
    caches.default.put(new Request("https://cache.azlin.io/__fill"), new Response(percent === null ? "" : String(percent), { headers: { "cache-control": `max-age=${FILL_SECONDS}` } })),
  );
}

// The percent as this request or the cache of the Worker knows it (`null` while no cap is set), `undefined` when it has to be read.
async function cachedFill(env) {
  if (env.seen && env.seen.fill !== undefined) return env.seen.fill;
  const cached = await caches.default.match(new Request("https://cache.azlin.io/__fill"));
  if (!cached) return undefined;
  const text = await cached.text();
  const percent = text === "" ? null : Number(text);
  if (env.seen) env.seen.fill = percent;
  return percent;
}

async function fill(env, ctx) {
  const known = await cachedFill(env);
  if (known !== undefined) return known;
  const percent = percentOf(env, await query(env, FILL_SQL));
  keepFill(env, ctx, percent);
  return percent;
}

// The fill goes into the answer when it is known (from this request or from the cache of the Worker). The answer goes out first: when the fill
// is unknown it is read for the next answer, after this one went out, so a request that the cache can answer stays away from the database.
async function withFill(answer, env, ctx) {
  const percent = await cachedFill(env);
  if (percent === undefined) {
    const later = Object.create(env);
    later.seen = undefined;
    ctx.waitUntil(fill(later, ctx).catch(() => {}));
  }
  if (percent === undefined || percent === null) return answer;
  const headers = new Headers(answer.headers);
  headers.set("x-azci-cache-fill", String(percent));
  return new Response(answer.body, { status: answer.status, headers });
}

// What each ecosystem holds: its entries, the bytes of their files as stored (a file that two ecosystems name counts for both), its ceiling
// (the setting max_bytes.<ecosystem>, `null` while the capacity alone holds it). A database of before the column answers one line: all entries are rust.
const ECOSYSTEM_SQL = "SELECT ecosystem, COUNT(*) AS entries, COALESCE(SUM(bytes), 0) AS bytes FROM entries WHERE namespace = 'pool' GROUP BY ecosystem ORDER BY ecosystem";
const CEILINGS_SQL = "SELECT name, value FROM settings WHERE name LIKE 'max_bytes.%'";

// The counts, the crates, the fill, the ceilings and the ecosystems: five statements in ONE request to the database.
async function numbers(env, ctx) {
  const statements = [
    [
      `SELECT (SELECT COUNT(*) FROM entries WHERE namespace = 'pool') AS entries,
            (SELECT COUNT(*) FROM blob_files) AS blobs, (SELECT COALESCE(SUM(stored), 0) FROM blob_files) AS blob_bytes,
            (SELECT COALESCE(SUM(size), 0) FROM blob_files) AS blob_plain_bytes,
            (SELECT COUNT(*) FROM evicted) AS evictions,
            (SELECT value FROM settings WHERE name = 'cutoff') AS cutoff,
            (SELECT value FROM settings WHERE name = 'quorum') AS quorum,
            (SELECT value FROM settings WHERE name = 'capacity_epoch') AS epoch,
            (SELECT COALESCE(MAX(serial), 0) FROM pool_lists) AS pool_serial`,
    ],
    [
      `SELECT crate, COUNT(*) AS entries, MAX(compile_ms) AS slowest_ms
     FROM entries WHERE namespace = 'pool' GROUP BY crate ORDER BY entries DESC, crate LIMIT ${MOST_CRATES_SHOWN}`,
    ],
    [FILL_SQL],
    [CEILINGS_SQL],
  ];
  let answers;
  let rows;
  try {
    answers = await queryAll(env, [...statements, [ECOSYSTEM_SQL]]);
    rows = answers.pop();
  } catch (error) {
    if (!/no such column/i.test(error.message)) throw error;
    answers = await queryAll(env, statements);
    rows = [{ ecosystem: "rust", entries: answers[0][0].entries, bytes: 0 }];
  }
  const [[counts], crates, settings, ceilings] = answers;
  const limits = Object.fromEntries(ceilings.map((r) => [r.name.slice("max_bytes.".length), Number(r.value)]));
  const ecosystems = rows.map((r) => ({ ecosystem: r.ecosystem, entries: r.entries, bytes: r.bytes, ceiling_bytes: limits[r.ecosystem] ?? null }));
  const percent = percentOf(env, settings);
  keepFill(env, ctx, percent);
  return { data: { ...counts, crates, ecosystems }, percent };
}

// The copy of an answer that the Worker keeps for a minute; the visitor keeps its own copy for FRONT_SECONDS.
function keep(ctx, key, response) {
  const headers = new Headers(response.headers);
  headers.set("cache-control", `public, max-age=${STATUS_CACHE_SECONDS}`);
  ctx.waitUntil(caches.default.put(key, new Response(response.clone().body, { status: response.status, headers })));
}

function kept(cached) {
  const headers = new Headers(cached.headers);
  headers.set("cache-control", `public, max-age=${FRONT_SECONDS}`);
  return new Response(cached.body, { status: cached.status, headers });
}

async function status(env, ctx) {
  const key = new Request("https://cache.azlin.io/v2/status.json");
  const cached = await caches.default.match(key);
  if (cached) {
    fromEdge(env);
    return kept(cached);
  }
  const { data, percent } = await numbers(env, ctx);
  const response = new Response(JSON.stringify({ format: 2, fill_percent: percent, hits: "counted for each entry key and day, once for each visitor, in a second database; azci cache evict reads the sums", ...data }), {
    headers: { "content-type": "application/json", "cache-control": `public, max-age=${FRONT_SECONDS}` },
  });
  keep(ctx, key, response);
  return response;
}

async function front(request, env, ctx) {
  const key = new Request("https://cache.azlin.io/");
  const cached = await caches.default.match(key);
  if (cached) {
    fromEdge(env);
    return request.method === "HEAD" ? new Response(null, kept(cached)) : kept(cached);
  }
  const { data, percent } = await numbers(env, ctx);
  const response = new Response(page(data, percent), {
    headers: {
      "content-type": "text/html; charset=utf-8",
      "cache-control": `public, max-age=${FRONT_SECONDS}`,
      "content-security-policy": "default-src 'none'; style-src 'unsafe-inline'",
      "x-content-type-options": "nosniff",
    },
  });
  keep(ctx, key, response);
  return request.method === "HEAD" ? new Response(null, response) : response;
}

const escaped = (text) => String(text).replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]);
const megabytes = (bytes) => `${(Number(bytes) / (1024 * 1024)).toFixed(1)} MB`;

// What the host says about itself. Only the namespace pool is counted here; the page lists the namespace pool.
function page(data, percent) {
  const rows = data.crates.map((c) => `<tr><td>${escaped(c.crate)}</td><td>${c.entries}</td><td>${(c.slowest_ms / 1000).toFixed(1)} s</td></tr>`).join("\n");
  const use = percent === null ? "Database in use: the owner sets its capacity next." : `Database in use: ${percent} percent of its capacity, counted in stored bytes (the size of the files as zstd parts). Over 80 percent AzCI says so in one line.`;
  const body = `<p>The compile cache of AzCI. When a build compiles a crate of crates.io, AzCI first asks here whether the same compile was made before, with the same compiler, the same sources and the same flags. If it was, AzCI takes the files and saves the compile time.</p>
<h2>What it does for you</h2>
<p>It answers requests to read. For each entry that is asked for it adds one to a count that is kept for the key of the entry and the day, which AzCI uses to evict the entries that are asked for least. Cloudflare, which runs the Worker, may keep request logs of its own with the address and time of a request. Every entry is signed by a key that the pool list names, and the pool list is signed by the release key. AzCI checks the signatures and the digest of every file before it writes a file, so a build uses the files that were signed. If this host is slow or down, the build compiles as it always did.</p>
<h2>Now</h2>
<ul>
<li>${escaped(use)}</li>
<li>Entries: ${data.entries} (${data.ecosystems.map((e) => `${escaped(e.ecosystem)}: ${e.entries}`).join(", ")}). Files: ${data.blobs} (${megabytes(data.blob_plain_bytes)} plain, ${megabytes(data.blob_bytes)} stored bytes, zstd per part).</li>
<li>Quorum in force: ${escaped(data.quorum)} (the number of signers that must have made the same files). It is 1 while the owner is the only writer.</li>
<li>Pool list serial: ${data.pool_serial}. Capacity epoch: ${escaped(data.epoch)}.</li>
<li>Evictions: ${data.evictions}. Entries that save little time go first; the cutoff of the last pass is ${escaped(data.cutoff)}.</li>
<li>Hits: counted for each entry key and day, in a second database that holds counters only. AzCI reads the sums of the last 90 days when it evicts, so the entries that are asked for least go first.</li>
</ul>
<h2>The crates with the most entries</h2>
<table><tr><th>crate</th><th>entries</th><th>slowest compile</th></tr>
${rows}
</table>
<h2>The list of entries</h2>
<p><code>/v2/index</code> lists the entries of the pool, one row for each key and signer with the crate, the version, the bytes, the compile time, the second it was added and the ecosystem. A page holds up to 1000 rows, and its <code>next</code> is the <code>after</code> of the page that follows. A request for an entry with <code>?pull=1</code> answers like the entry route and leaves the count of the entry as it is, which is the way for a cache that copies the entries of this host.</p>
<h2>How to check it</h2>
<p><code>azci cache stats</code> prints the id of the release key of your AzCI. <code>azci cache pool-list verify FILE SIG</code> checks a pool list. The plain files are at <code>/v2/pool-list</code> and <code>/v2/pool-list.sig</code>. Both answer with an ETag, the SHA-256 of the file, and a request that sends it back in <code>If-None-Match</code> gets a short 304 answer. The host keeps the pair of one serial for a minute, so a new pool list reaches every reader within a minute.</p>`;
  return shell({ host: "cache.azlin.io", about: "the compile cache of AzCI", title: "cache.azlin.io", heading: "The compile cache of AzCI", body, privacy: PRIVACY });
}

// One read from the Turso database. This is the only code that knows what is behind the paths above.
async function query(env, sql, args = []) {
  return (await queryAll(env, [[sql, args]]))[0];
}

// Several statements in ONE pipeline request: the rows of each, in the order given. The time waited and the statements sent are added to
// what `env.seen` counts for this request.
async function queryAll(env, statements) {
  const server = env.TURSO_READ_URL.trim().replace(/^libsql:/, "https:").replace(/\/+$/, "");
  const started = Date.now();
  try {
    const response = await fetch(`${server}/v2/pipeline`, {
      method: "POST",
      headers: { authorization: `Bearer ${env.TURSO_READ_TOKEN.trim()}` },
      body: JSON.stringify({
        requests: [...statements.map(([sql, args = []]) => ({ type: "execute", stmt: { sql, args: args.map(argument) } })), { type: "close" }],
      }),
    });
    if (!response.ok) throw new Error(`the database answered ${response.status}`);
    const { results } = await response.json();
    return statements.map((_, at) => {
      const answer = results[at];
      if (answer.type !== "ok") throw new Error(answer.error.message);
      const { cols, rows } = answer.response.result;
      return rows.map((row) => Object.fromEntries(row.map((cell, i) => [cols[i].name, value(cell)])));
    });
  } finally {
    if (env.seen) {
      env.seen.ms += Date.now() - started;
      env.seen.statements += statements.length;
    }
  }
}

function argument(given) {
  return typeof given === "number" ? { type: "integer", value: String(given) } : { type: "text", value: given };
}

function value(cell) {
  if (cell.type === "null") return null;
  if (cell.type === "integer") return Number(cell.value);
  if (cell.type === "blob") return Buffer.from(cell.base64, "base64");
  return cell.value;
}

function plain(status, text, headers = {}) {
  return new Response(`${text}\n`, { status, headers: { "cache-control": "no-store", ...headers } });
}
