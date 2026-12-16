// Runs the Worker in Node against the fake database (fake-cache.py), with the rows `azci cache store` writes.
//
//   node libs/azci-cache/test.mjs
//
// The fake keeps the database in a folder below target/. No network and no token of the owner is used: the tokens are made up
// here, and the Worker is given the read token only.

import assert from "node:assert/strict";
import zlib from "node:zlib";
import { spawn } from "node:child_process";
import { mkdirSync, readFileSync, rmSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import worker from "./worker/worker.mjs";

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
const env = { TURSO_HITS_URL: hitsUrl, TURSO_HITS_TOKEN: "write-token", TURSO_READ_URL: url, TURSO_READ_TOKEN: "read-token", CACHE_STORE_MAX_BYTES: "", LIMITER: { limit: async () => ({ success: allowed }) } };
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

// the hits: one row for (day, key) that is counted up, for the one entry that was found; none for a miss or a part of a file; the
// row holds the key, the day and a number, and no trace of the visitor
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
assert.deepEqual(await hitRows(), [[today, key, "2"]], "no hit was counted while the counter failed");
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
assert.equal((await get(`/v2/entries/pool/${key}`)).headers.get("x-azci-queries"), "1", "an entry is one statement (the fill is kept in memory)");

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
await settle();

fake.kill();
older.kill();
counters.kill();
rmSync(folder, { recursive: true, force: true });
console.log("cache worker: all checks passed");
