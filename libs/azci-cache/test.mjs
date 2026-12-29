// Runs the Worker in Node against the fake database (fake-cache.py), with the rows `azci cache store` writes.
//
//   node libs/azci-cache/test.mjs
//
// The fake keeps the database in a folder below target/. No network and no token of the owner is used: the tokens are made up
// here, and the Worker is given the read token only.

import assert from "node:assert/strict";
import { createHash, createHmac, webcrypto } from "node:crypto";
import zlib from "node:zlib";
import { spawn, spawnSync } from "node:child_process";
import { mkdirSync, readFileSync, rmSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import worker from "./worker/worker.mjs";

// The Workers runtime has the global `crypto` that the Worker reads; Node 18 has it only behind a flag.
globalThis.crypto ??= webcrypto;

const here = dirname(fileURLToPath(import.meta.url));
const folder = join(here, "..", "..", "target", `azci-cache-test-${process.pid}`);
rmSync(folder, { recursive: true, force: true });
mkdirSync(folder, { recursive: true });

const fake = spawn("python3", ["-B", "-I", join(here, "fake-cache.py"), join(folder, "cache.sqlite")], { stdio: ["ignore", "pipe", "inherit"] });
const url = await new Promise((resolve) => fake.stdout.once("data", (chunk) => resolve(String(chunk).trim())));
// the counter database is a second one (the same fake, another file)
const counters = spawn("python3", ["-B", "-I", join(here, "fake-cache.py"), join(folder, "hits.sqlite")], { stdio: ["ignore", "pipe", "inherit"] });
const hitsUrl = await new Promise((resolve) => counters.stdout.once("data", (chunk) => resolve(String(chunk).trim())));

// a database of before the ecosystem column (the third fake): the Worker reads it as it did, and its status names one ecosystem
const older = spawn("python3", ["-B", "-I", join(here, "fake-cache.py"), join(folder, "older.sqlite")], { stdio: ["ignore", "pipe", "inherit"] });
const olderUrl = await new Promise((resolve) => older.stdout.once("data", (chunk) => resolve(String(chunk).trim())));

async function sql(token, statements, base = url) {
  const requests = statements.map(([text, ...args]) => ({
    type: "execute",
    stmt: { sql: text, args: args.map((a) => (typeof a === "number" ? { type: "integer", value: String(a) } : Buffer.isBuffer(a) ? { type: "blob", base64: a.toString("base64") } : { type: "text", value: a })) },
  }));
  const response = await fetch(`${base}/v2/pipeline`, { method: "POST", headers: { authorization: `Bearer ${token}` }, body: JSON.stringify({ requests }) });
  const { results } = await response.json();
  return results;
}

const schema = readFileSync(join(here, "schema.sql"), "utf8")
  .split("\n")
  .filter((line) => !line.trimStart().startsWith("--"))
  .join("\n")
  .split(";")
  .map((s) => s.trim())
  .filter(Boolean);
for (const result of await sql("write-token", schema.map((s) => [s]))) assert.equal(result.type, "ok", JSON.stringify(result));

const hitsSchema = readFileSync(join(here, "hits-schema.sql"), "utf8")
  .split("\n")
  .filter((line) => !line.trimStart().startsWith("--"))
  .join("\n")
  .split(";")
  .map((s) => s.trim())
  .filter(Boolean);
for (const result of await sql("write-token", hitsSchema.map((s) => [s]), hitsUrl)) assert.equal(result.type, "ok", JSON.stringify(result));

const key = "33-" + "ab".repeat(24);
const goKey = "33-" + "ef".repeat(24);
const blob = "33-" + "cd".repeat(24);
const big = Buffer.alloc(2 * 1024 * 1024 + 5, 7);
big[0] = 1;
big[big.length - 1] = 2;
const doc = JSON.stringify({ format: 2, key, crate: "serde", version: "1.0.200" });
const list = "azci-cache-pool-list 1 suite 3\nnamespace pool\nserial 4\nissued 1\nsigner 00 3 00\n";
const goDoc = JSON.stringify({ format: 2, key: goKey, crate: "github.com/google/uuid", version: "v1.6.0", ecosystem: "go", action: "compile" });
const sig = Buffer.from([1, 2, 3, 250, 251]);
const parts = Math.ceil(big.length / 1048576);
// the parts as the database stores them: the first one zstd (when this Node has it), the others as they are
const plainParts = Array.from({ length: parts }, (_, seq) => big.subarray(seq * 1048576, (seq + 1) * 1048576));
const storedParts = plainParts.map((plain, seq) =>
  seq === 0 && typeof zlib.zstdCompressSync === "function"
    ? { encoding: "zstd", plain: plain.length, data: zlib.zstdCompressSync(plain) }
    : { encoding: "identity", plain: plain.length, data: plain },
);
const writes = [
  ["INSERT INTO entries (namespace, key, signer, doc, crate, version, compile_ms, hit_ms, bytes, refs, inserted_at) VALUES ('pool', ?1, 'signer-a', ?2, 'serde', '1.0.200', 9000, 10, 100, 2, 1)", key, doc],
  ["INSERT INTO entries (namespace, key, signer, doc, crate, version, compile_ms, hit_ms, bytes, refs, inserted_at) VALUES ('pool', ?1, 'signer-b', ?2, 'serde', '1.0.200', 9000, 10, 100, 2, 1)", key, doc],
  ["INSERT INTO entries (namespace, key, signer, doc, crate, version, compile_ms, hit_ms, bytes, refs, inserted_at) VALUES ('team', ?1, 'signer-a', ?2, 'private_crate', '0.1.0', 9000, 10, 100, 2, 1)", key, doc],
  ["INSERT INTO blob_files (id, size, stored, parts) VALUES (?1, ?2, ?3, ?4)", blob, big.length, storedParts.reduce((sum, p) => sum + p.data.length, 0), parts],
  ...storedParts.map((p, seq) => ["INSERT INTO blob_chunks (id, seq, parts, encoding, plain, data) VALUES (?1, ?2, ?3, ?4, ?5, ?6)", blob, seq, parts, p.encoding, p.plain, p.data]),
  ["INSERT INTO pool_lists (serial, text, sig, stored_at) VALUES (3, 'old list', '00', 1)"],
  ["INSERT INTO pool_lists (serial, text, sig, stored_at) VALUES (4, ?1, ?2, 2)", list, sig.toString("hex")],
  // the entries of the second ecosystem: one under a key of its own, one under the key of the rust entries (a key of one ecosystem is no key of another)
  ["INSERT INTO entries (namespace, key, signer, doc, crate, version, compile_ms, hit_ms, bytes, refs, inserted_at, ecosystem) VALUES ('pool', ?1, 'signer-a', ?2, 'github.com/google/uuid', 'v1.6.0', 400, 10, 50, 1, 1, 'go')", goKey, goDoc],
  ["INSERT INTO entries (namespace, key, signer, doc, crate, version, compile_ms, hit_ms, bytes, refs, inserted_at, ecosystem) VALUES ('pool', ?1, 'signer-c', ?2, 'github.com/google/uuid', 'v1.6.0', 400, 10, 70, 1, 1, 'go')", key, goDoc],
  ["INSERT OR REPLACE INTO settings (name, value) VALUES ('max_bytes.go', '500')"],
  ["INSERT OR REPLACE INTO settings (name, value) VALUES ('max_bytes', '1000')"],
  ["INSERT OR REPLACE INTO settings (name, value) VALUES ('used_bytes', '600')"],
  ["INSERT OR REPLACE INTO evicted (namespace, key, signer, crate, version, bytes, hits, saved_ms, evicted_at, reason, capacity_epoch) VALUES ('pool', 'k', 's', 'old', '1', 1, 0, 0, 1, 'value', 1)"],
];
for (const result of await sql("write-token", writes)) assert.equal(result.type, "ok", JSON.stringify(result));

// The cache of the Worker with a clock: an entry lives for its max-age, and a test moves the clock to let a minute pass.
const store = new Map();
let clock = 0;
globalThis.caches = {
  default: {
    match: async (request) => {
      const kept = store.get(request.url);
      return kept && kept.until > clock ? kept.response.clone() : undefined;
    },
    put: async (request, response) => {
      const age = /max-age=(\d+)/.exec(response.headers.get("cache-control") ?? "");
      store.set(request.url, { response, until: clock + (age ? Number(age[1]) * 1000 : 0) });
    },
  },
};
let allowed = true;
let pagesAllowed = true;
const env = { TURSO_HITS_URL: hitsUrl, TURSO_HITS_TOKEN: "write-token", HIT_MARK_KEY: "test-mark-key-one", TURSO_READ_URL: url, TURSO_READ_TOKEN: "read-token", CACHE_STORE_MAX_BYTES: "", LIMITER: { limit: async () => ({ success: allowed }) }, INDEX_LIMITER: { limit: async () => ({ success: pagesAllowed }) } };
const pending = [];
const ctx = { waitUntil: (promise) => pending.push(promise) };
const settle = async () => {
  await Promise.all(pending.splice(0));
};
const hitRows = async () => (await sql("write-token", [["SELECT day, key, n FROM hits ORDER BY day, key"]], hitsUrl))[0].response.result.rows.map((r) => r.map((c) => c.value));
const today = new Date().toISOString().slice(0, 10);
const get = (path, init = {}) => worker.fetch(new Request(`https://cache.azlin.io${path}`, init), env, ctx);

// the entries of a key: the documents of every signer of the pool, never of another namespace
let response = await get(`/v2/entries/pool/${key}`);
assert.equal(response.status, 200);
assert.equal(response.headers.get("content-type"), "application/json");
assert.deepEqual(await response.json(), [JSON.parse(doc), JSON.parse(doc)]);
assert.equal(response.headers.get("x-azci-stored"), "100,100", "the bytes stored for each entry, in the order of the documents");
assert.equal((await get(`/v2/entries/pool/33-${"00".repeat(24)}`)).status, 404);
assert.equal((await get(`/v2/entries/team/${key}`)).status, 404, "a namespace other than the pool has no route");
assert.equal((await get(`/v2/entries/pool/${key}%27%20OR%201=1`)).status, 404, "a key with a quote is no key");
await settle();

// the hits: one row for (day, key) that is counted up, for the one entry that was found; a miss or a part of a file adds none; the
// row holds the key, the day and a number (a request here lacks the address header, and each one is counted as it comes)
assert.deepEqual(await hitRows(), [[today, key, "1"]]);
await get(`/v2/entries/pool/${key}`);
await settle();
assert.deepEqual(await hitRows(), [[today, key, "2"]], "the second hit of the day is the same row counted up");
await get(`/v2/blobs/${blob}/0`);
await settle();
assert.deepEqual(await hitRows(), [[today, key, "2"]], "a part of a file is no hit");
// a counter that is gone or refuses does not touch the answer, and a Worker without counter secrets answers as before
const goodUrl = env.TURSO_HITS_URL;
env.TURSO_HITS_URL = "http://127.0.0.1:1";
response = await get(`/v2/entries/pool/${key}`);
assert.equal(response.status, 200, "a counter that is down is no failed answer");
await settle();
env.TURSO_HITS_URL = goodUrl;
env.TURSO_HITS_TOKEN = "wrong-token";
assert.equal((await get(`/v2/entries/pool/${key}`)).status, 200);
await settle();
delete env.TURSO_HITS_URL;
assert.equal((await get(`/v2/entries/pool/${key}`)).status, 200);
await settle();
env.TURSO_HITS_URL = goodUrl;
env.TURSO_HITS_TOKEN = "write-token";
// the count needs the key of the visitor marks: a Worker without HIT_MARK_KEY answers as before and counts no hit
const markKey = env.HIT_MARK_KEY;
delete env.HIT_MARK_KEY;
assert.equal((await get(`/v2/entries/pool/${key}`)).status, 200);
await settle();
env.HIT_MARK_KEY = markKey;
env.HIT_MARK_KEY = "   ";
assert.equal((await get(`/v2/entries/pool/${key}`)).status, 200, "a key of white space is no key");
await settle();
env.HIT_MARK_KEY = markKey;
assert.deepEqual(await hitRows(), [[today, key, "2"]], "no hit was counted while the counter failed or the key of the marks was missing");
// rows written for the 226 crates of one build of the azul lock, each found once (a hit that the reader keeps is not asked for again)
const stats = async () => (await (await fetch(`${hitsUrl}/__stats`)).json());
await fetch(`${hitsUrl}/__reset`, { method: "POST", body: "{}" });
for (let n = 0; n < 226; n++) {
  const crate = "33-" + n.toString(16).padStart(4, "0").repeat(24);
  await sql("write-token", [["INSERT INTO entries (namespace, key, signer, doc, crate, version, compile_ms, hit_ms, bytes, refs, inserted_at) VALUES ('pool', ?1, 's', '{}', 'c', '1', 1, 1, 1, 0, 1)", crate]]);
  await get(`/v2/entries/pool/${crate}`);
}
await settle();
const build = await stats();
console.log(`counters: one build of 226 entries found: ${build.requests} requests, ${build.statements} statements, ${build.rows_written} rows written in the counter database`);
assert.equal(build.rows_written, 226, "one row written for each entry found");
// the entries of the measurement go again, with their counts
await sql("write-token", [["DELETE FROM entries WHERE signer = 's'"]]);
await sql("write-token", [["DELETE FROM hits WHERE key <> ?1", key]], hitsUrl);
// the cron takes the rows older than 90 days out and leaves the others
await sql("write-token", [["INSERT INTO hits (day, key, n) VALUES ('2020-01-01', ?1, 5)", key], ["INSERT INTO hits (day, key, n) VALUES (?1, ?2, 5)", new Date(Date.now() - 89 * 86400 * 1000).toISOString().slice(0, 10), key]], hitsUrl);
await worker.scheduled({}, env, ctx);
await settle();
const left = await hitRows();
assert.ok(!left.some((r) => r[0] === "2020-01-01") && left.some((r) => r[2] === "5"), JSON.stringify(left.slice(0, 3)));
assert.equal((await get(`/v2/entries/pool/..%2f..%2fetc`)).status, 404);

// the route names the ecosystem: `pool` is the old name of the path of rust, each ecosystem reads its own entries, and a key of one
// ecosystem is found under that ecosystem only
response = await get(`/v2/entries/rust/${key}`);
assert.deepEqual(await response.json(), [JSON.parse(doc), JSON.parse(doc)], "rust and pool answer the same entries");
response = await get(`/v2/entries/go/${key}`);
assert.deepEqual(await response.json(), [JSON.parse(goDoc)], "the go entry under the same key is a row of its own");
assert.equal(response.headers.get("x-azci-stored"), "70");
response = await get(`/v2/entries/go/${goKey}`);
assert.deepEqual(await response.json(), [JSON.parse(goDoc)]);
assert.equal((await get(`/v2/entries/pool/${goKey}`)).status, 404, "the old path reads rust only");
assert.equal((await get(`/v2/entries/rust/${goKey}`)).status, 404);
assert.equal((await get(`/v2/entries/maven/${key}`)).status, 404, "an ecosystem without entries answers an empty key");
assert.equal((await get(`/v2/entries/Go/${key}`)).status, 404, "an ecosystem is written in lowercase");
assert.equal((await get(`/v2/entries/${"x".repeat(17)}/${key}`)).status, 404);
await settle();

// the parts of a file: the stored bytes as they are (zstd or plain, named in a header, never decoded on the way), the number of parts
// in a header, kept for good
for (let seq = 0; seq < parts; seq++) {
  response = await get(`/v2/blobs/${blob}/${seq}`);
  assert.equal(response.status, 200);
  assert.equal(response.headers.get("x-azci-parts"), String(parts));
  assert.equal(response.headers.get("cache-control"), "public, max-age=31536000, immutable, no-transform");
  assert.equal(response.headers.get("x-azci-encoding"), storedParts[seq].encoding);
  assert.equal(response.headers.get("x-azci-plain-size"), String(plainParts[seq].length));
  assert.equal(response.headers.get("content-encoding"), null, "no content-encoding: no hop decodes the part on the way");
  assert.ok(Buffer.from(await response.arrayBuffer()).equals(storedParts[seq].data), `part ${seq}`);
}
if (typeof zlib.zstdDecompressSync === "function") {
  response = await get(`/v2/blobs/${blob}/0`);
  assert.ok(zlib.zstdDecompressSync(Buffer.from(await response.arrayBuffer())).equals(plainParts[0]), "the stored zstd part decodes to the plain part");
}
assert.equal((await get(`/v2/blobs/${blob}/${parts}`)).status, 404);
assert.equal((await get(`/v2/blobs/${blob}/x`)).status, 404);

// the pool list in force is the one of the highest serial
response = await get("/v2/pool-list");
assert.equal(await response.text(), list);
assert.equal(response.headers.get("x-azci-serial"), "4");
response = await get("/v2/pool-list.sig");
assert.ok(Buffer.from(await response.arrayBuffer()).equals(sig));

// the fill: used against the cap, in every answer
assert.equal(response.headers.get("x-azci-cache-fill"), "60");
store.clear();
await sql("write-token", [["INSERT OR REPLACE INTO settings (name, value) VALUES ('used_bytes', '910')"]]);
response = await get("/v2/pool-list");
assert.equal(response.headers.get("x-azci-cache-fill"), "91");
store.clear();
env.CACHE_STORE_MAX_BYTES = "2000";
response = await get("/v2/pool-list");
assert.equal(response.headers.get("x-azci-cache-fill"), "46", "the cap of the deploy wins over the setting");
env.CACHE_STORE_MAX_BYTES = "";
store.clear();

// the status and the front page say what the host holds, and keep private names out
response = await get("/v2/status.json");
const status = await response.json();
assert.equal(status.entries, 4, "only the pool is counted");
assert.deepEqual(status.ecosystems, [
  { ecosystem: "go", entries: 2, bytes: 120, ceiling_bytes: 500 },
  { ecosystem: "rust", entries: 2, bytes: 200, ceiling_bytes: null },
]);
assert.equal(status.quorum, "1");
assert.equal(status.fill_percent, 91);
assert.match(status.hits, /counted for each entry key and day/);
assert.ok(status.blob_bytes <= status.blob_plain_bytes && status.blob_bytes > 0, "stored bytes are counted next to the plain size");
assert.deepEqual(status.crates.map((c) => c.crate), ["github.com/google/uuid", "serde"]);
response = await get("/");
assert.equal(response.status, 200);
const page = await response.text();
assert.ok(page.includes("Quorum in force: 1") && page.includes("Database in use: 91 percent") && page.includes("stored bytes") && page.includes("serde") && page.includes("go: 2, rust: 2"));
assert.ok(!page.includes("private_crate"), "no private namespace on the page");
assert.match(response.headers.get("content-security-policy"), /default-src 'none'/);

// the status and the front page ask the database ONCE, in one request, and the Worker keeps the answer for a minute
const dbRequests = async () => (await (await fetch(`${url}/__stats`)).json()).requests;
const timed = (answer, what) => {
  assert.match(answer.headers.get("server-timing") ?? "", /^db;dur=\d+$/, `server-timing of ${what}`);
  assert.match(answer.headers.get("x-azci-queries") ?? "", /^\d+$/, `x-azci-queries of ${what}`);
};
store.clear();
await fetch(`${url}/__reset`, { method: "POST", body: "{}" });
response = await get("/v2/status.json");
await settle();
assert.equal(await dbRequests(), 1, "the status reads the counts, the crates and the fill in one request to the database");
assert.equal(response.headers.get("x-azci-queries"), "5", "counts, crates, fill, ceilings and ecosystems");
timed(response, "status");
const statusText = await response.text();
response = await get("/v2/status.json");
await settle();
assert.equal(await dbRequests(), 1, "a second status within a minute is answered from memory");
// the keep-warm cron reads one row of the cache database; the daily cron makes no request to it (it works on the counter database)
await worker.scheduled({ cron: "*/5 * * * *" }, env, ctx);
await settle();
assert.equal(await dbRequests(), 2, "the keep-warm cron is one request to the cache database");
await worker.scheduled({ cron: "23 3 * * *" }, env, ctx);
await settle();
assert.equal(await dbRequests(), 2, "the daily cron makes no request to the cache database");
assert.equal(response.headers.get("x-azci-queries"), "0");
assert.equal(response.headers.get("server-timing"), "db;dur=0");
assert.equal(await response.text(), statusText, "the same JSON");
assert.equal(response.headers.get("cache-control"), "public, max-age=300", "a visitor keeps the status for five minutes");
store.clear();
await fetch(`${url}/__reset`, { method: "POST", body: "{}" });
response = await get("/");
await settle();
assert.equal(await dbRequests(), 1, "the page is one request to the database as well");
const pageText = await response.text();
response = await get("/");
await settle();
assert.equal(await dbRequests(), 1, "a second view within a minute is answered from memory");
assert.equal(await response.text(), pageText);
// every route says what the database cost it
store.clear();
for (const path of [`/v2/entries/pool/${key}`, `/v2/entries/pool/33-${"00".repeat(24)}`, `/v2/blobs/${blob}/0`, `/v2/blobs/${blob}/9`, "/v2/pool-list", "/v2/pool-list.sig", "/v2/status.json", "/", "/v2/nothing"]) {
  timed(await get(path), path);
}
response = await get(`/v2/entries/pool/${key}`);
assert.equal(response.headers.get("x-azci-queries"), "0", "the second request for an entry is answered from the cache of the Worker");
assert.equal(response.headers.get("x-azci-edge"), "hit");

// the pool list and its signature: one entry of the cache of the Worker, read from the database in ONE request, kept for a minute
const newer = "azci-cache-pool-list 1 suite 3\nnamespace pool\nserial 5\nissued 2\nsigner 00 3 00\n";
const newerSig = Buffer.from([9, 8, 7, 6, 5, 4]);
const bytesOf = async (answer) => Buffer.from(await answer.arrayBuffer());
store.clear();
clock = 0;
await fetch(`${url}/__reset`, { method: "POST", body: "{}" });
response = await get("/v2/pool-list.sig");
await settle();
assert.equal(await dbRequests(), 1, "a cold cache reads the pair and the fill in one request to the database, for the signature as well");
assert.equal(response.headers.get("x-azci-queries"), "2", "the row of the highest serial and the fill");
assert.equal(response.headers.get("x-azci-serial"), "4");
assert.ok((await bytesOf(response)).equals(sig));
const sigTag = response.headers.get("etag");
assert.match(sigTag, /^"[0-9a-f]{64}"$/);
response = await get("/v2/pool-list");
await settle();
assert.equal(await dbRequests(), 1, "the list comes from the entry that the signature filled");
assert.equal(response.headers.get("x-azci-queries"), "0");
assert.equal(await response.text(), list);
const listTag = response.headers.get("etag");
assert.match(listTag, /^"[0-9a-f]{64}"$/);
assert.notEqual(listTag, sigTag);
assert.equal(response.headers.get("cache-control"), "public, max-age=60");
// a new serial is published: for a minute both routes still answer the serial they had
await sql("write-token", [["INSERT INTO pool_lists (serial, text, sig, stored_at) VALUES (5, ?1, ?2, 3)", newer, newerSig.toString("hex")]]);
const written = await dbRequests();
clock += 59_000;
response = await get("/v2/pool-list");
assert.equal(await response.text(), list);
assert.equal(response.headers.get("x-azci-serial"), "4");
response = await get("/v2/pool-list.sig");
assert.ok((await bytesOf(response)).equals(sig));
assert.equal(response.headers.get("x-azci-serial"), "4");
assert.equal(await dbRequests(), written, "no request to the database within the minute");
// after the minute both answer the new serial, never one of each
clock += 2_000;
response = await get("/v2/pool-list.sig");
await settle();
assert.equal(response.headers.get("x-azci-serial"), "5");
assert.ok((await bytesOf(response)).equals(newerSig));
assert.equal(await dbRequests(), written + 1, "the next minute is one request");
response = await get("/v2/pool-list");
assert.equal(response.headers.get("x-azci-serial"), "5");
assert.equal(await response.text(), newer);
assert.equal(await dbRequests(), written + 1);
// the tags: a request that sends the tag of the file it holds gets 304 and no body; a tag of another file gets the file
const newerTag = response.headers.get("etag");
assert.notEqual(newerTag, listTag, "a new list has a new tag");
response = await get("/v2/pool-list", { headers: { "if-none-match": newerTag } });
assert.equal(response.status, 304);
assert.equal((await response.text()), "");
assert.equal(response.headers.get("etag"), newerTag);
assert.equal(response.headers.get("x-azci-serial"), "5");
assert.equal(response.headers.get("cache-control"), "public, max-age=60");
assert.equal(response.headers.get("x-azci-queries"), "0");
for (const header of [`W/${newerTag}`, `"other", ${newerTag}`, "*"]) {
  assert.equal((await get("/v2/pool-list", { headers: { "if-none-match": header } })).status, 304, header);
}
response = await get("/v2/pool-list", { headers: { "if-none-match": listTag } });
assert.equal(response.status, 200, "the tag of the old list matches no more");
assert.equal(await response.text(), newer);
response = await get("/v2/pool-list.sig", { headers: { "if-none-match": listTag } });
assert.equal(response.status, 200, "the tag of the list is no tag of the signature");
const newerSigTag = (await get("/v2/pool-list.sig")).headers.get("etag");
assert.equal((await get("/v2/pool-list.sig", { headers: { "if-none-match": newerSigTag } })).status, 304);
// a 304 on a cold cache fills the pair as well
store.clear();
await fetch(`${url}/__reset`, { method: "POST", body: "{}" });
response = await get("/v2/pool-list.sig", { headers: { "if-none-match": newerSigTag } });
await settle();
assert.equal(response.status, 304);
assert.equal(await dbRequests(), 1);
assert.equal((await get("/v2/pool-list")).headers.get("x-azci-queries"), "0", "the 304 filled the pair");
await sql("write-token", [["DELETE FROM pool_lists WHERE serial = 5"]]);
store.clear();

// the cache of the Worker in front of the database: ten requests for each route, counted at the database. The first answer says `miss`
// and what it cost; the other nine say `hit` and cost nothing. The count of a found entry goes up on every answer, also on a hit.
const statementsAsked = async () => (await (await fetch(`${url}/__stats`)).json()).statements;
const hitsOf = async (k) => Number((await sql("write-token", [["SELECT COALESCE(SUM(n), 0) FROM hits WHERE key = ?1", k]], hitsUrl))[0].response.result.rows[0][0].value);
const ten = async (path, init = {}) => {
  await settle();
  store.clear();
  clock = 0;
  await fetch(`${url}/__reset`, { method: "POST", body: "{}" });
  const answers = [];
  for (let i = 0; i < 10; i++) {
    const answer = await get(path, init);
    await answer.arrayBuffer();
    await settle();
    answers.push(answer);
  }
  return { answers, statements: await statementsAsked() };
};
const edgeKey = "33-" + "ee".repeat(24);
const edgeDoc = JSON.stringify({ format: 2, key: edgeKey, crate: "tokio", version: "1.0.0" });
const addEntry = (signer) =>
  sql("write-token", [["INSERT INTO entries (namespace, key, signer, doc, crate, version, compile_ms, hit_ms, bytes, refs, inserted_at) VALUES ('pool', ?1, ?2, ?3, 'tokio', '1.0.0', 5000, 10, 100, 1, 1)", edgeKey, signer, edgeDoc]]);
await addEntry("signer-a");
{
  const { answers, statements } = await ten(`/v2/entries/pool/${edgeKey}`);
  assert.deepEqual(answers.map((a) => a.headers.get("x-azci-edge")), ["miss", ...Array(9).fill("hit")]);
  assert.deepEqual(answers.map((a) => a.headers.get("x-azci-queries")), ["1", ...Array(9).fill("0")]);
  assert.ok(answers.every((a) => a.status === 200 && /^db;dur=\d+$/.test(a.headers.get("server-timing"))));
  assert.equal(statements, 2, "ten requests for an entry: one statement for the entry and one for the fill (read once, after the first answer)");
  assert.equal(answers[0].headers.get("x-azci-cache-fill"), null, "the first answer does not wait for the fill");
  assert.equal(answers[1].headers.get("x-azci-cache-fill"), "91", "the fill is in the answers that follow");
  assert.equal(await hitsOf(edgeKey), 10, "the entry is counted on every answer, also the nine from the cache");
  console.log(`edge: entries, ten requests: ${statements} statements at the database (before the cache: 11, ten for the entry and one for the fill)`);
  // a request that holds the tag gets 304 from the cache, and is a use of the entry as well
  const tag = answers[0].headers.get("etag");
  assert.match(tag, /^"[0-9a-f]{64}"$/);
  const same = await get(`/v2/entries/pool/${edgeKey}`, { headers: { "if-none-match": tag } });
  assert.equal(same.status, 304);
  assert.equal(same.headers.get("x-azci-edge"), "hit");
  assert.equal(same.headers.get("x-azci-queries"), "0");
  assert.equal(await same.text(), "");
  await settle();
  assert.equal(await hitsOf(edgeKey), 11, "a 304 is a use of the entry");
  // a second signer adds its entry: readers see it after the minute, not before
  await addEntry("signer-b");
  clock += 59_000;
  assert.equal((await (await get(`/v2/entries/pool/${edgeKey}`)).json()).length, 1, "within the minute the list is the one that was kept");
  clock += 2_000;
  response = await get(`/v2/entries/pool/${edgeKey}`);
  assert.equal(response.headers.get("x-azci-edge"), "miss");
  assert.equal((await response.json()).length, 2, "after the minute the new entry is there");
  assert.notEqual(response.headers.get("etag"), tag);
  await sql("write-token", [["DELETE FROM entries WHERE key = ?1", edgeKey]]);
  // removed by the owner: gone for readers after the minute (a reader checks every signature, so a minute is the most it believes the old list)
  clock += 59_000;
  assert.equal((await get(`/v2/entries/pool/${edgeKey}`)).status, 200);
  clock += 2_000;
  assert.equal((await get(`/v2/entries/pool/${edgeKey}`)).status, 404);
}
{
  // a key that has no entry: the answer is kept as well
  const absent = `/v2/entries/pool/33-${"dd".repeat(24)}`;
  const { answers, statements } = await ten(absent);
  assert.ok(answers.every((a) => a.status === 404 && a.headers.get("cache-control") === "no-store"));
  assert.deepEqual(answers.map((a) => a.headers.get("x-azci-edge")), ["miss", ...Array(9).fill("hit")]);
  assert.equal(statements, 2, "ten requests for a key that is absent: one statement and the fill");
  console.log(`edge: an absent key, ten requests: ${statements} statements at the database (before: 11)`);
}
{
  const { answers, statements } = await ten(`/v2/blobs/${blob}/1`);
  assert.deepEqual(answers.map((a) => a.headers.get("x-azci-edge")), ["miss", ...Array(9).fill("hit")]);
  assert.ok(answers.every((a) => a.status === 200 && a.headers.get("cache-control") === "public, max-age=31536000, immutable, no-transform"));
  assert.equal(statements, 2, "ten requests for a part: one statement and the fill");
  const tag = answers[0].headers.get("etag");
  assert.equal(tag, `"${createHash("sha256").update(storedParts[1].data).digest("hex")}"`, "the tag of a part is the SHA-256 of its stored bytes");
  assert.equal(answers[9].headers.get("etag"), tag);
  const held = await get(`/v2/blobs/${blob}/1`, { headers: { "if-none-match": tag } });
  assert.equal(held.status, 304);
  assert.equal(held.headers.get("x-azci-edge"), "hit");
  console.log(`edge: a part of a file, ten requests: ${statements} statements at the database (before: 2)`);
}
for (const path of ["/v2/pool-list", "/v2/pool-list.sig"]) {
  const { answers, statements } = await ten(path);
  assert.deepEqual(answers.map((a) => a.headers.get("x-azci-edge")), ["miss", ...Array(9).fill("hit")], path);
  assert.deepEqual(answers.map((a) => a.headers.get("x-azci-queries")), ["2", ...Array(9).fill("0")], path);
  assert.equal(statements, 2, `${path}: the pair and the fill in one request`);
  assert.ok(answers.every((a) => a.headers.get("x-azci-cache-fill") === "91"), `${path}: the fill is in every answer`);
}
{
  // a hundred addresses of one page: the database hears of the first, the one without a query, and of no other
  await ten("/");
  await fetch(`${url}/__reset`, { method: "POST", body: "{}" });
  clock += 61_000;
  assert.equal((await get("/")).status, 200);
  await settle();
  const once = await statementsAsked();
  assert.ok(once > 0);
  const strange = Array.from({ length: 100 }, (_, n) => `/?${n}`);
  strange.push("/?utm_source=x", "/v2/status.json?1", "/v2/pool-list?x=1", "/v2/pool-list.sig?x", `/v2/blobs/${blob}/0?x=1`, `/v2/entries/pool/${key}?pull=1&x=1`, `/v2/entries/pool/${key}?pull=1&pull=2`,
    "/v2/index?limit=500&unknown=1", "/v2/index?unknown=1&limit=500", "/v2/index?limit=5&limit=6");
  for (const path of strange) {
    const answer = await get(path);
    assert.equal(answer.status, 404, path);
    assert.match(await answer.text(), /^This path takes (no|these) parameters/, path);
    assert.equal(answer.headers.get("cache-control"), "no-store");
  }
  await settle();
  assert.equal(await statementsAsked(), once, "no address with a strange parameter asks the database");
  assert.equal((await get("/?")).headers.get("x-azci-edge"), "hit", "an empty query is none");

  // over http there is no entry and no list, only the way to https
  for (const path of ["/v2/pool-list", `/v2/entries/pool/${key}`, "/v2/index?limit=5"]) {
    const refused = await worker.fetch(new Request(`http://cache.azlin.io${path}`), env, ctx);
    assert.equal(refused.status, 403, path);
    assert.equal(await refused.text(), `# This address answers over https only: https://cache.azlin.io${path}\n`);
  }
  const page = await worker.fetch(new Request("http://cache.azlin.io/"), env, ctx);
  assert.deepEqual([page.status, page.headers.get("location")], [301, "https://cache.azlin.io/"]);
  await settle();
  assert.equal(await statementsAsked(), once);
}
for (const path of ["/v2/status.json", "/"]) {
  const { answers, statements } = await ten(path);
  assert.deepEqual(answers.map((a) => a.headers.get("x-azci-edge")), ["miss", ...Array(9).fill("hit")], path);
  assert.equal(statements, 5, `${path}: the counts, the crates, the fill, the ceilings and the ecosystems in one request`);
}
{
  // an answer from the cache never waits for the fill: when the fill is not known the answer leaves without it and the fill is read after
  await get(`/v2/entries/pool/${key}`);
  await settle();
  store.delete("https://cache.azlin.io/__fill");
  await fetch(`${url}/__reset`, { method: "POST", body: "{}" });
  response = await get(`/v2/entries/pool/${key}`);
  assert.equal(response.headers.get("x-azci-edge"), "hit");
  assert.equal(response.headers.get("x-azci-queries"), "0");
  assert.equal(response.headers.get("x-azci-cache-fill"), null);
  await settle();
  assert.equal(await statementsAsked(), 1, "the fill is read after it");
  assert.equal((await get(`/v2/entries/pool/${key}`)).headers.get("x-azci-cache-fill"), "91");
}
store.clear();

// the list of the entries (/v2/index) and the pull of an entry (?pull=1). The pool holds exactly five rows for these tests: the rows of the
// tests before are put aside and come back at the end.
{
  await settle();
  await sql("write-token", [["DELETE FROM entries WHERE namespace = 'pool'"]]);
  const rowsOf = [
    ["10-" + "a1".repeat(8), "5e01", "serde", "1.0.1", 11, 100, 1000, "rust"],
    ["10-" + "a1".repeat(8), "5e02", "serde", "1.0.1", 12, 110, 1001, "rust"],
    ["10-" + "b2".repeat(8), "5e01", "tokio", "1.2.3", 22, 200, 1002, "rust"],
    ["11-" + "c3".repeat(8), "5e01", "github.com/google/uuid", "v1.6.0", 33, 300, 1003, "go"],
    ["33-" + "d4".repeat(8), "5e02", "libc", "0.2.1", 44, 400, 1004, "rust"],
  ];
  const found = ([k, signer, crate, version, bytes, compile, added, ecosystem]) => ({ key: k, signer, crate, version, bytes, compile_ms: compile, added, ecosystem });
  await sql(
    "write-token",
    rowsOf.map(([k, signer, crate, version, bytes, compile, added, ecosystem]) => [
      "INSERT INTO entries (namespace, key, signer, doc, crate, version, compile_ms, hit_ms, bytes, refs, inserted_at, ecosystem) VALUES ('pool', ?1, ?2, ?3, ?4, ?5, ?6, 10, ?7, 1, ?8, ?9)",
      k,
      signer,
      JSON.stringify({ format: 2, key: k, crate, version }),
      crate,
      version,
      compile,
      bytes,
      added,
      ecosystem,
    ]),
  );
  const fresh = async () => {
    await settle();
    store.clear();
    clock = 0;
    await fetch(`${url}/__reset`, { method: "POST", body: "{}" });
  };
  const totalHits = async () => Number((await sql("write-token", [["SELECT COALESCE(SUM(n), 0) FROM hits"]], hitsUrl))[0].response.result.rows[0][0].value);
  const hitsBefore = await totalHits();

  // three pages of two rows over five entries, each page one statement, the cursor of a page the `next` of the page before
  await fresh();
  let page = await get("/v2/index?limit=2");
  assert.equal(page.status, 200);
  assert.equal(page.headers.get("content-type"), "application/json");
  assert.equal(page.headers.get("cache-control"), "public, max-age=60");
  assert.equal(page.headers.get("x-azci-queries"), "1");
  assert.equal(page.headers.get("x-azci-edge"), "miss");
  assert.match(page.headers.get("server-timing"), /^db;dur=\d+$/);
  const firstText = await page.text();
  assert.equal(page.headers.get("etag"), `"${createHash("sha256").update(firstText).digest("hex")}"`, "the etag is the SHA-256 of the body");
  const first = JSON.parse(firstText);
  assert.deepEqual(first, { format: 1, count: 2, next: `${rowsOf[1][0]}:5e02`, entries: [found(rowsOf[0]), found(rowsOf[1])] });
  const seen = [...first.entries];
  let next = first.next;
  let pages = 1;
  while (next !== null) {
    page = await get(`/v2/index?limit=2&after=${encodeURIComponent(next)}`);
    assert.equal(page.status, 200);
    assert.equal(page.headers.get("x-azci-queries"), "1", "each page is one statement");
    const body = await page.json();
    assert.equal(body.count, body.entries.length);
    seen.push(...body.entries);
    next = body.next;
    pages += 1;
  }
  assert.equal(pages, 3, "five entries in pages of two are three pages");
  assert.deepEqual(seen, rowsOf.map(found), "the pages together are every row once, in the order of the key and the signer");
  assert.ok(!seen.some((entry) => entry.crate === "private_crate"), "another namespace is not in the list");
  const last = await (await get(`/v2/index?limit=2&after=${rowsOf[3][0]}:5e01`)).json();
  assert.deepEqual(last, { format: 1, count: 1, next: null, entries: [found(rowsOf[4])] }, "the last page has next null");
  // a cursor that is no row (an entry that was removed) still gives the rows that come after it
  assert.deepEqual((await (await get(`/v2/index?limit=2&after=${rowsOf[0][0]}:5e99`)).json()).entries.map((e) => e.crate), ["tokio", "github.com/google/uuid"]);
  assert.equal((await (await get(`/v2/index?limit=2&after=${rowsOf[4][0]}:5e02`)).json()).count, 0, "after the last row there are none");

  // the size of a page: 500 when it is not given, the number set into 1 to 1000, and one normalized page for all the ways to ask for it
  await fresh();
  let all = await get("/v2/index");
  assert.deepEqual((await all.json()).count, 5);
  assert.equal(all.headers.get("x-azci-edge"), "miss");
  await settle();
  all = await get("/v2/index?limit=500");
  assert.equal(all.headers.get("x-azci-edge"), "hit", "the default size is the page that was kept");
  // new pages of the list are counted for each address, and a page that is kept is not
  pagesAllowed = false;
  assert.equal((await get("/v2/index")).status, 200);
  const more = await get("/v2/index?limit=499");
  assert.deepEqual([more.status, more.headers.get("retry-after"), more.headers.get("x-azci-queries")], [429, "60", "0"]);
  pagesAllowed = true;
  assert.equal((await get("/v2/index?limit=1000")).headers.get("x-azci-edge"), "miss", "another size is another page");
  await settle();
  assert.equal((await (await get("/v2/index?limit=0")).json()).count, 1, "a limit under 1 is 1");
  assert.equal((await (await get("/v2/index?limit=-7")).json()).count, 1);
  assert.equal((await (await get("/v2/index?limit=5000")).json()).count, 5, "a limit over 1000 is 1000");
  const counted = await get("/v2/index?limit=1000");
  assert.equal(counted.headers.get("x-azci-edge"), "hit", "limit=5000 and limit=1000 are one page");
  assert.equal(counted.headers.get("x-azci-queries"), "0");

  // a cursor or a limit that is none: 400, no statement
  await fresh();
  await (await get("/v2/index?limit=1")).arrayBuffer();
  await settle();
  await fetch(`${url}/__reset`, { method: "POST", body: "{}" });
  const bad = [
    "after=",
    "after=zzz",
    `after=${rowsOf[0][0]}`,
    `after=${rowsOf[0][0]}:`,
    `after=${rowsOf[0][0]}:5E01`,
    `after=${rowsOf[0][0]}:${"a".repeat(65)}`,
    `after=${rowsOf[0][0]}:5e01:5e02`,
    "after=33-abab:5e01",
    "after=x3-aaaaaaaa:5e01",
    `after=${rowsOf[0][0]}%27%20OR%201=1:5e01`,
    "after=..%2f..%2fetc:00",
    "limit=",
    "limit=abc",
    "limit=2.5",
    "limit=1e3",
    "limit=12345678901",
  ];
  for (const query of bad) {
    const refused = await get(`/v2/index?${query}`);
    assert.equal(refused.status, 400, query);
    assert.equal(refused.headers.get("cache-control"), "no-store", query);
    assert.equal(refused.headers.get("x-azci-queries"), "0", `${query}: no statement`);
    timed(refused, query);
  }
  assert.equal(await statementsAsked(), 0, "a bad cursor or limit is answered before the database is asked");

  // a second call within the minute costs nothing and says hit; 304 on the same etag; the minute ends and the page is read again
  await fresh();
  const one = await get("/v2/index?limit=2");
  const tag = one.headers.get("etag");
  assert.equal(one.headers.get("x-azci-queries"), "1");
  await one.arrayBuffer();
  await settle();
  const two = await get("/v2/index?limit=2");
  assert.equal(two.headers.get("x-azci-edge"), "hit");
  assert.equal(two.headers.get("x-azci-queries"), "0");
  assert.equal(two.headers.get("etag"), tag);
  assert.equal(two.headers.get("x-azci-cache-fill"), "91");
  assert.equal(two.headers.get("cache-control"), "public, max-age=60");
  assert.equal(two.status, 200);
  await two.arrayBuffer();
  const held = await get("/v2/index?limit=2", { headers: { "if-none-match": tag } });
  assert.equal(held.status, 304);
  assert.equal(held.headers.get("x-azci-edge"), "hit");
  assert.equal(held.headers.get("x-azci-queries"), "0");
  assert.equal(await held.text(), "");
  const weak = await get("/v2/index?limit=2", { headers: { "if-none-match": `W/${tag}` } });
  assert.equal(weak.status, 304, "a weak tag matches as well");
  const other = await get("/v2/index?limit=2", { headers: { "if-none-match": '"0000"' } });
  assert.equal(other.status, 200);
  await other.arrayBuffer();
  await settle();
  assert.equal(await statementsAsked(), 2, "the page and the fill, once, for all these requests");
  // a row that is added is in the list after the minute, not before
  await sql("write-token", [["INSERT INTO entries (namespace, key, signer, doc, crate, version, compile_ms, hit_ms, bytes, refs, inserted_at) VALUES ('pool', ?1, '5e01', '{}', 'aaa', '1', 1, 1, 1, 0, 999)", "10-" + "00".repeat(8)]]);
  clock += 59_000;
  assert.equal((await (await get("/v2/index?limit=2")).json()).entries[0].crate, "serde", "within the minute the page is the one that was kept");
  clock += 2_000;
  const later = await get("/v2/index?limit=2");
  assert.equal(later.headers.get("x-azci-edge"), "miss");
  assert.equal((await later.json()).entries[0].crate, "aaa", "after the minute the new row is the first");
  assert.notEqual(later.headers.get("etag"), tag);
  await sql("write-token", [["DELETE FROM entries WHERE crate = 'aaa'"]]);
  await settle();
  assert.equal(await totalHits(), hitsBefore, "the pages of the list left the counts as they were");
  console.log("index: five entries in three pages of two, each page one statement; a repeated page costs 0 statements and says hit");

  // a pull of an entry leaves the count as it is, on a miss, on a hit and on a 304; a request without pull counts
  await fresh();
  const pulled = rowsOf[2][0];
  const before = await hitsOf(pulled);
  const miss = await get(`/v2/entries/pool/${pulled}?pull=1`);
  assert.equal(miss.status, 200);
  assert.equal(miss.headers.get("x-azci-edge"), "miss");
  const missText = await miss.text();
  assert.deepEqual(JSON.parse(missText).map((d) => d.crate), ["tokio"]);
  await settle();
  assert.equal(await hitsOf(pulled), before, "a pull on a miss is no hit");
  const pullHit = await get(`/v2/entries/pool/${pulled}?pull=1`);
  assert.equal(pullHit.headers.get("x-azci-edge"), "hit");
  assert.equal(pullHit.headers.get("x-azci-queries"), "0");
  assert.equal(await pullHit.text(), missText, "a pull is answered like the entry route");
  const pullTag = pullHit.headers.get("etag");
  assert.equal((await get(`/v2/entries/pool/${pulled}?pull=1`, { headers: { "if-none-match": pullTag } })).status, 304);
  await settle();
  assert.equal(await hitsOf(pulled), before, "a pull on a hit and on a 304 is no hit");
  assert.equal((await get(`/v2/entries/pool/${pulled}?pull=1`)).headers.get("etag"), pullTag);
  const normal = await get(`/v2/entries/pool/${pulled}`);
  assert.equal(normal.headers.get("x-azci-edge"), "hit", "the pull and the entry route share one copy");
  assert.equal(await normal.text(), missText);
  await settle();
  assert.equal(await hitsOf(pulled), before + 1, "a request without pull counts");
  for (const other of ["pull=0", "pull=2", "pull=", "pull=true"]) {
    await get(`/v2/entries/pool/${pulled}?${other}`);
  }
  await settle();
  assert.equal(await hitsOf(pulled), before + 5, "only pull=1 is a pull");
  assert.equal((await get(`/v2/entries/pool/33-${"dd".repeat(24)}?pull=1`)).status, 404, "a pull of an absent key is a 404 as well");

  // the rows of the tests before come back
  await sql("write-token", [["DELETE FROM entries WHERE namespace = 'pool'"], writes[0], writes[1]]);
  await sql("write-token", [["DELETE FROM hits WHERE key = ?1", pulled]], hitsUrl);
}
store.clear();

// no write path: any method but GET is refused, and the token the Worker holds cannot write
for (const method of ["POST", "PUT", "DELETE", "PATCH"]) {
  const refused = await get(`/v2/entries/pool/${key}`, { method, body: "{}" });
  assert.equal(refused.status, 405, method);
  timed(refused, method);
}
const attempt = await sql("read-token", [["INSERT INTO settings (name, value) VALUES ('x', 'y')"]]);
assert.equal(attempt[0].type, "error", "the read token wrote");
assert.match(attempt[0].error.message, /readonly/i);
assert.equal((await get("/v2/anything")).status, 404);

// one visitor, one entry, one day: the count goes up once. The edge sets the address of the visitor in cf-connecting-ip.
{
  const visitedKey = "33-" + "dd".repeat(24);
  await sql("write-token", [["INSERT INTO entries (namespace, key, signer, doc, crate, version, compile_ms, hit_ms, bytes, refs, inserted_at) VALUES ('pool', ?1, 'signer-v', ?2, 'serde', '1.0.0', 5000, 10, 100, 1, 1)", visitedKey, JSON.stringify({ format: 2, key: visitedKey, crate: "serde", version: "1.0.0" })]]);
  const countOf = async (k) => Number((await sql("write-token", [["SELECT COALESCE(SUM(n), 0) FROM hits WHERE key = ?1", k]], hitsUrl))[0].response.result.rows[0][0].value);
  const visit = async (address) => {
    const answer = await get(`/v2/entries/pool/${visitedKey}`, { headers: { "cf-connecting-ip": address } });
    assert.equal(answer.status, 200);
    await answer.arrayBuffer();
    await settle();
  };
  store.clear();
  clock = 0;
  for (let i = 0; i < 1000; i++) await visit("203.0.113.7");
  assert.equal(await countOf(visitedKey), 1, "1,000 requests of one address add one");
  await visit("203.0.113.8");
  assert.equal(await countOf(visitedKey), 2, "another address is another visitor");
  await visit("2001:db8::1");
  assert.equal(await countOf(visitedKey), 3, "an address of the other family is another visitor");
  await visit("203.0.113.7");
  assert.equal(await countOf(visitedKey), 3, "the first visitor is counted already");
  // the mark holds a hash: every key of the cache is free of the address
  assert.ok([...store.keys()].every((url) => !url.includes("203.0.113") && !url.includes("2001:db8")), "the cache of the edge holds hashes only");
  // a day later the mark has run out and the same visitor counts again
  clock += (86400 + 1) * 1000;
  await visit("203.0.113.7");
  assert.equal(await countOf(visitedKey), 4, "the same visitor counts again on the next day");
  // the entry that another key names is counted for its own visitors
  await visit("203.0.113.9");
  assert.equal(await countOf(visitedKey), 5);
  // a pull leaves the count as it is
  const before = await countOf(visitedKey);
  const pulled = await get(`/v2/entries/pool/${visitedKey}?pull=1`, { headers: { "cf-connecting-ip": "203.0.113.200" } });
  await pulled.arrayBuffer();
  await settle();
  assert.equal(await countOf(visitedKey), before, "a pull leaves the count");
  await sql("write-token", [["DELETE FROM hits WHERE key = ?1", visitedKey]], hitsUrl);
  console.log("hits: one visitor counts once for each entry and day");
}

// the mark of a visitor is a keyed hash (HMAC-SHA-256 over `day key address` with HIT_MARK_KEY), and it is put after the count was written
{
  const markedKey = "33-" + "9a".repeat(24);
  await sql("write-token", [["INSERT INTO entries (namespace, key, signer, doc, crate, version, compile_ms, hit_ms, bytes, refs, inserted_at) VALUES ('pool', ?1, 'signer-m', ?2, 'serde', '1.0.0', 5000, 10, 100, 1, 1)", markedKey, JSON.stringify({ format: 2, key: markedKey, crate: "serde", version: "1.0.0" })]]);
  const countOf = async () => Number((await sql("write-token", [["SELECT COALESCE(SUM(n), 0) FROM hits WHERE key = ?1", markedKey]], hitsUrl))[0].response.result.rows[0][0].value);
  const visit = async (address, as = env) => {
    const answer = await worker.fetch(new Request(`https://cache.azlin.io/v2/entries/pool/${markedKey}`, { headers: { "cf-connecting-ip": address } }), as, ctx);
    assert.equal(answer.status, 200);
    await answer.arrayBuffer();
    await settle();
  };
  const marks = () => [...store.keys()].filter((url) => url.includes("/v2/counted/")).sort();
  const markOf = (secret, address) => `https://cache.azlin.io/v2/counted/${today}/${createHmac("sha256", secret).update(`${today} ${markedKey} ${address}`).digest("hex")}`;
  store.clear();
  clock = 0;
  await visit("203.0.113.21");
  assert.deepEqual(marks(), [markOf("test-mark-key-one", "203.0.113.21")], "the mark is the HMAC-SHA-256 of the day, the key and the address");
  await visit("203.0.113.22");
  assert.deepEqual(marks(), [markOf("test-mark-key-one", "203.0.113.21"), markOf("test-mark-key-one", "203.0.113.22")].sort(), "two addresses give two marks");
  await visit("203.0.113.21");
  assert.equal(marks().length, 2, "the same address gives the same mark");
  assert.equal(await countOf(), 2, "two visitors are counted, the repeat is not");
  await visit("203.0.113.21", { ...env, HIT_MARK_KEY: "test-mark-key-two" });
  assert.equal(marks().length, 3, "a different key gives a different mark for the same address");
  assert.ok(marks().includes(markOf("test-mark-key-two", "203.0.113.21")));
  const plain = createHash("sha256").update(`${today} ${markedKey} 203.0.113.21`).digest("hex");
  assert.ok(!marks().some((url) => url.endsWith(plain)), "the mark is no plain SHA-256 of the address");
  assert.ok(marks().every((url) => !url.includes("203.0.113")), "the marks hold no address");
  // a Worker without the key counts no hit and puts no mark
  const unkeyed = { ...env };
  delete unkeyed.HIT_MARK_KEY;
  const countedBefore = await countOf();
  const marksBefore = marks().length;
  await visit("203.0.113.23", unkeyed);
  assert.equal(await countOf(), countedBefore, "no key, no count");
  assert.equal(marks().length, marksBefore, "no key, no mark");

  // the database answers 500 once: the visitor stays unmarked, the next request of the same visitor counts, and the one after it does not
  store.clear();
  const before = await countOf();
  const realFetch = globalThis.fetch;
  const lines = [];
  const realLog = console.log;
  let failures = 1;
  globalThis.fetch = async (input, init) => {
    if (failures > 0 && String(input.url ?? input).startsWith(hitsUrl)) {
      failures -= 1;
      return new Response("{}", { status: 500 });
    }
    return realFetch(input, init);
  };
  console.log = (...parts) => lines.push(parts.join(" "));
  try {
    await visit("203.0.113.31");
  } finally {
    globalThis.fetch = realFetch;
    console.log = realLog;
  }
  assert.ok(lines.includes("hits: the counter database answered 500"), `the failed count is logged: ${lines.join("|")}`);
  assert.equal(await countOf(), before, "the count failed");
  assert.equal(marks().length, 0, "the visitor of a failed count has no mark");
  await visit("203.0.113.31");
  assert.equal(await countOf(), before + 1, "the same visitor counts when it asks again");
  assert.equal(marks().length, 1);
  await visit("203.0.113.31");
  assert.equal(await countOf(), before + 1, "and counts once for the day");
  await sql("write-token", [["DELETE FROM hits WHERE key = ?1", markedKey]], hitsUrl);
  console.log("hits: the mark of a visitor is a keyed hash, put after the count");
}

// the secrets of the Worker: the key of the marks goes to the bulk JSON together with the two counter values only
{
  const run = (extra) => spawnSync(process.execPath, [join(here, "worker", "secrets.mjs")], { env: { PATH: process.env.PATH, TURSO_READ_URL: "libsql://read.invalid", TURSO_READ_TOKEN: "read-fake", ...extra }, encoding: "utf8" });
  const hits = { TURSO_HITS_URL: "libsql://hits.invalid", TURSO_HITS_TOKEN: "hits-fake" };
  let result = run({ ...hits, HIT_MARK_KEY: "mark-fake" });
  assert.equal(result.status, 0);
  assert.deepEqual(Object.keys(JSON.parse(result.stdout)).sort(), ["HIT_MARK_KEY", "TURSO_HITS_TOKEN", "TURSO_HITS_URL", "TURSO_READ_TOKEN", "TURSO_READ_URL"]);
  assert.equal(result.stderr, "");
  result = run(hits);
  assert.deepEqual(Object.keys(JSON.parse(result.stdout)).sort(), ["TURSO_HITS_TOKEN", "TURSO_HITS_URL", "TURSO_READ_TOKEN", "TURSO_READ_URL"]);
  assert.match(result.stderr, /HIT_MARK_KEY is missing/);
  result = run({ HIT_MARK_KEY: "mark-fake" });
  assert.deepEqual(Object.keys(JSON.parse(result.stdout)).sort(), ["TURSO_READ_TOKEN", "TURSO_READ_URL"], "the key goes with the two counter values only");
  assert.ok(!result.stdout.includes("mark-fake"));
}

// the limiter, and a database that does not answer
allowed = false;
const limited = await get("/");
assert.equal(limited.status, 429);
timed(limited, "the limit");
allowed = true;
env.TURSO_READ_URL = "http://127.0.0.1:1";
store.clear();
response = await get(`/v2/entries/pool/${key}`);
assert.equal(response.status, 502);
assert.equal(response.headers.get("x-azci-cache-fill"), null, "no fill when the database is down");
timed(response, "a database that is down");

// the product text states what the host does: no sentence says what it does not do. The text is read from the source of the Worker: the
// body of the front page, the footer sentence, the text field of status.json and the lines of the page about the database in use.
// The answers that report a request that failed stay (a fact of that request), each with its reason.
{
  const source = readFileSync(join(here, "worker", "worker.mjs"), "utf8");
  const expression = (text) => text.replace(/\$\{[^}]*\}/g, "X");
  const strings = [];
  const body = source.match(/const body = `([\s\S]*?)`;/);
  assert.ok(body, "the body of the page is in the source");
  strings.push(...expression(body[1]).replace(/<[^>]+>/g, "\n").split("\n"));
  for (const pattern of [/const PRIVACY = "([^"]*)"/, /hits: "([^"]*)"/]) strings.push(source.match(pattern)[1]);
  const use = source.match(/const use = ([^\n]*)\n/)[1];
  strings.push(...[...use.matchAll(/["`]([^"`]*)["`]/g)].map((m) => expression(m[1])));
  const diagnostics = new Map([
    ["There is no such entry.", "the answer to a request for a key that is absent: a fact of that request"],
    ["There is no such path.", "the answer to a request for a path of no route: a fact of that request"],
    ["There is no such file part.", "the answer to a request for a part that is absent: a fact of that request"],
    ["There is no pool list yet.", "the answer while the database holds no pool list: a fact of that request"],
    ["The database is not answering.", "the answer when the database failed: a fact of that request"],
  ]);
  for (const [text] of diagnostics) assert.ok(source.includes(text), `the allow list names a text that is in the source: ${text}`);
  strings.push(...diagnostics.keys());
  const words = new Set(["not", "no", "never", "cannot", "can't", "don't", "doesn't", "without", "nothing", "neither", "nor"]);
  const negations = (text) => (text.toLowerCase().match(/[a-z']+/g) ?? []).filter((w) => words.has(w));
  assert.deepEqual(negations("It does not run, and nobody never asks."), ["not", "never"], "the scan finds a negation");
  let checked = 0;
  for (const text of strings) {
    const found = negations(text);
    if (found.length > 0 && !diagnostics.has(text)) assert.fail(`a sentence of the product text says what the host does not do (${found.join(", ")}): ${text.trim()}`);
    if (text.trim() !== "") checked += 1;
  }
  assert.ok(checked > 20, `the scan read the text of the page (${checked} lines)`);
}

// the database of before the column
const olderWrites = [
  ["CREATE TABLE settings (name TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID"],
  ["CREATE TABLE entries (namespace TEXT NOT NULL, key TEXT NOT NULL, signer TEXT NOT NULL, doc TEXT NOT NULL, crate TEXT NOT NULL, version TEXT NOT NULL, compile_ms INTEGER NOT NULL, hit_ms INTEGER NOT NULL DEFAULT 0, bytes INTEGER NOT NULL, refs INTEGER NOT NULL DEFAULT 0, inserted_at INTEGER NOT NULL, PRIMARY KEY (namespace, key, signer)) WITHOUT ROWID"],
  ["CREATE TABLE blob_files (id TEXT PRIMARY KEY, size INTEGER NOT NULL, stored INTEGER NOT NULL, parts INTEGER NOT NULL) WITHOUT ROWID"],
  ["CREATE TABLE evicted (namespace TEXT NOT NULL, key TEXT NOT NULL, signer TEXT NOT NULL, crate TEXT NOT NULL, version TEXT NOT NULL, bytes INTEGER NOT NULL, hits INTEGER NOT NULL, saved_ms INTEGER NOT NULL, evicted_at INTEGER NOT NULL, reason TEXT NOT NULL, capacity_epoch INTEGER NOT NULL, PRIMARY KEY (namespace, key, signer, capacity_epoch)) WITHOUT ROWID"],
  ["CREATE TABLE pool_lists (serial INTEGER PRIMARY KEY, text TEXT NOT NULL, sig TEXT NOT NULL, stored_at INTEGER NOT NULL)"],
  ["INSERT INTO settings (name, value) VALUES ('cutoff', '0'), ('quorum', '1'), ('capacity_epoch', '1')"],
  ["INSERT INTO entries (namespace, key, signer, doc, crate, version, compile_ms, bytes, inserted_at) VALUES ('pool', ?1, 'signer-a', ?2, 'serde', '1.0.200', 9000, 100, 1)", key, doc],
];
for (const result of await sql("write-token", olderWrites, olderUrl)) assert.equal(result.type, "ok", JSON.stringify(result));
store.clear();
const olderEnv = { ...env, TURSO_READ_URL: olderUrl };
response = await worker.fetch(new Request(`https://cache.azlin.io/v2/entries/pool/${key}`), olderEnv, ctx);
assert.deepEqual(await response.json(), [JSON.parse(doc)], "the rust entries of a database without the column are read as before");
response = await worker.fetch(new Request("https://cache.azlin.io/v2/status.json"), olderEnv, ctx);
const olderStatus = await response.json();
assert.equal(olderStatus.entries, 1);
assert.deepEqual(olderStatus.ecosystems, [{ ecosystem: "rust", entries: 1, bytes: 0, ceiling_bytes: null }]);
response = await worker.fetch(new Request("https://cache.azlin.io/v2/index"), olderEnv, ctx);
const olderIndex = await response.json();
assert.deepEqual(olderIndex.entries.map((e) => [e.crate, e.ecosystem]), [["serde", "rust"]], "the list of a database without the column says rust for every row");
await settle();

fake.kill();
older.kill();
counters.kill();
rmSync(folder, { recursive: true, force: true });
console.log("cache worker: all checks passed");
