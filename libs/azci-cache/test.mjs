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

async function sql(token, statements) {
  const requests = statements.map(([text, ...args]) => ({
    type: "execute",
    stmt: { sql: text, args: args.map((a) => (typeof a === "number" ? { type: "integer", value: String(a) } : Buffer.isBuffer(a) ? { type: "blob", base64: a.toString("base64") } : { type: "text", value: a })) },
  }));
  const response = await fetch(`${url}/v2/pipeline`, { method: "POST", headers: { authorization: `Bearer ${token}` }, body: JSON.stringify({ requests }) });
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

const key = "33-" + "ab".repeat(24);
const blob = "33-" + "cd".repeat(24);
const big = Buffer.alloc(2 * 1024 * 1024 + 5, 7);
big[0] = 1;
big[big.length - 1] = 2;
const doc = JSON.stringify({ format: 2, key, crate: "serde", version: "1.0.200" });
const list = "azci-cache-pool-list 1 suite 3\nnamespace pool\nserial 4\nissued 1\nsigner 00 3 00\n";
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
  ["INSERT OR REPLACE INTO settings (name, value) VALUES ('max_bytes', '1000')"],
  ["INSERT OR REPLACE INTO settings (name, value) VALUES ('used_bytes', '600')"],
  ["INSERT OR REPLACE INTO evicted (namespace, key, signer, crate, version, bytes, hits, saved_ms, evicted_at, reason, capacity_epoch) VALUES ('pool', 'k', 's', 'old', '1', 1, 0, 0, 1, 'value', 1)"],
];
for (const result of await sql("write-token", writes)) assert.equal(result.type, "ok", JSON.stringify(result));

const store = new Map();
globalThis.caches = {
  default: {
    match: async (request) => store.get(request.url)?.clone(),
    put: async (request, response) => void store.set(request.url, response),
  },
};
let allowed = true;
const env = { TURSO_READ_URL: url, TURSO_READ_TOKEN: "read-token", CACHE_STORE_MAX_BYTES: "", LIMITER: { limit: async () => ({ success: allowed }) } };
const ctx = { waitUntil: () => {} };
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
assert.equal((await get(`/v2/entries/pool/..%2f..%2fetc`)).status, 404);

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
assert.equal(status.entries, 2, "only the pool is counted");
assert.equal(status.quorum, "1");
assert.equal(status.fill_percent, 91);
assert.equal(status.hits, "not counted");
assert.ok(status.blob_bytes <= status.blob_plain_bytes && status.blob_bytes > 0, "stored bytes are counted next to the plain size");
assert.deepEqual(status.crates.map((c) => c.crate), ["serde"]);
response = await get("/");
assert.equal(response.status, 200);
const page = await response.text();
assert.ok(page.includes("Quorum in force: 1") && page.includes("Database in use: 91 percent") && page.includes("stored bytes") && page.includes("serde"));
assert.ok(!page.includes("private_crate"), "no private namespace on the page");
assert.match(response.headers.get("content-security-policy"), /default-src 'none'/);

// no write path: any method but GET is refused, and the token the Worker holds cannot write
for (const method of ["POST", "PUT", "DELETE", "PATCH"]) assert.equal((await get(`/v2/entries/pool/${key}`, { method, body: "{}" })).status, 405, method);
const attempt = await sql("read-token", [["INSERT INTO settings (name, value) VALUES ('x', 'y')"]]);
assert.equal(attempt[0].type, "error", "the read token wrote");
assert.match(attempt[0].error.message, /readonly/i);
assert.equal((await get("/v2/anything")).status, 404);

// the limiter, and a database that does not answer
allowed = false;
assert.equal((await get("/")).status, 429);
allowed = true;
env.TURSO_READ_URL = "http://127.0.0.1:1";
store.clear();
response = await get(`/v2/entries/pool/${key}`);
assert.equal(response.status, 502);
assert.equal(response.headers.get("x-azci-cache-fill"), null, "no fill when the database is down");

fake.kill();
rmSync(folder, { recursive: true, force: true });
console.log("cache worker: all checks passed");
