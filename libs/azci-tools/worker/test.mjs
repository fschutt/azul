// Runs the Worker in Node against the real tool store, which it only reads.
//
//   TOOL_STORE_URL=... TOOL_STORE_TOKEN=... node test.mjs
//
// Without a real store: make a store file with upload.py (AZCI_SQLITE=<file>), start `python3 fake-turso.py <file>`
// and give its URL as TOOL_STORE_URL (any token).

import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { spawnSync } from "node:child_process";
import zlib from "node:zlib";
import worker from "./worker.mjs";

// Node 22.15 and later decode zstd themselves; an older Node asks the program zstd.
const unzstd = (bytes) =>
  zlib.zstdDecompressSync
    ? zlib.zstdDecompressSync(bytes)
    : spawnSync("zstd", ["-d", "-c"], { input: bytes, maxBuffer: 2 ** 31 - 1 }).stdout;

const cache = new Map();
globalThis.caches = {
  default: {
    match: async (key) => cache.get(key.url)?.clone(),
    put: async (key, response) => void cache.set(key.url, response),
  },
};
let allowed = true;
const env = {
  TOOL_STORE_URL: process.env.TOOL_STORE_URL,
  TOOL_STORE_TOKEN: process.env.TOOL_STORE_TOKEN,
  LIMITER: { limit: async () => ({ success: allowed }) },
};
const ctx = { waitUntil: () => {} };
const get = (path, headers) =>
  worker.fetch(new Request(`https://tools.azlin.io${path}`, { headers }), env, ctx);

const response = await get("/v1/index.json");
assert.equal(response.status, 200);
const index = await response.json();
assert.equal(index.format, 1);
assert.ok(index.tools.length > 0, "the store lists no tool");
for (const row of index.tools) {
  assert.ok(row.source === "" && row.smoke === "", `${row.name}: private columns are listed (they are sent empty, the cache of the client needs the columns)`);
  for (const patch of JSON.parse(row.provenance).patches ?? []) {
    assert.ok(!("why" in patch), `${row.name}: the reason of a patch is listed`);
    // upload.py keeps every patch as { file, sha384, upstream, why }. The link is null when the fix did not go upstream (a patch of ours alone).
    assert.match(patch.sha384, /^[0-9a-f]{96}$/, `${row.name}: a patch lost its digest`);
    assert.ok("upstream" in patch && (patch.upstream === null || (typeof patch.upstream === "string" && patch.upstream !== "")), `${row.name}: a patch lost its link field (a link or null)`);
  }
}

// The smallest object of each encoding (tools and artifacts), in parts that do not line up with the
// chunks of the database. The Worker sends the stored bytes: they must be as many as the row says,
// and decoded they must have the plain digest.
const PART = 700_000;
// the shape of a folder store: a table is { schema, rows } (the client reads index.tables.artifacts.rows)
assert.ok(Array.isArray(index.tables.artifacts?.rows), "tables.artifacts is not { schema, rows }");
const artifactRows = index.tables.artifacts.rows;
const objects = [...index.tools, ...artifactRows];
for (const row of objects) {
  assert.ok(["identity", "zstd", "azc1"].includes(row.encoding), `${row.digest}: encoding ${row.encoding}`);
  assert.ok(row.stored_size > 0 && row.stored_size <= row.size, `${row.digest}: stored_size ${row.stored_size}`);
}
const pick = new Map();
for (const row of objects) {
  const best = pick.get(row.encoding);
  if (!best || row.stored_size < best.stored_size) pick.set(row.encoding, row);
}
const pathOf = (row) => `/v1/blobs/${row.digest.replace(":", "-")}`;
async function download(row) {
  const parts = [];
  for (let first = 0; first < row.stored_size; first += PART) {
    const part = await get(pathOf(row), { range: `bytes=${first}-${first + PART - 1}` });
    assert.equal(part.status, 206);
    parts.push(Buffer.from(await part.arrayBuffer()));
  }
  const stored = Buffer.concat(parts);
  assert.equal(stored.length, row.stored_size, `${row.digest}: stored size`);
  if (row.encoding === "azc1") return null; // the decoder is the client's (libs/compress)
  const plain = row.encoding === "zstd" ? unzstd(stored) : stored;
  return `sha384:${createHash("sha384").update(plain).digest("hex")}`;
}
for (const row of pick.values()) {
  const what = `${row.encoding} ${row.digest.slice(0, 19)} (${row.stored_size} of ${row.size} bytes)`;
  const first = await download(row);
  if (first !== null) assert.equal(first, row.digest, `${what}: from the database`);
  assert.equal(await download(row), first, `${what}: from the cache`);
}
const tool = [...objects].sort((a, b) => a.stored_size - b.stored_size)[0];
const path = pathOf(tool);

const status = async (...args) => (await get(...args)).status;
assert.equal(await status(path), 400);
assert.equal(await status(path, { range: `bytes=0-${2 ** 21}` }), 416);
assert.equal(await status(path, { range: `bytes=${tool.stored_size}-${tool.stored_size}` }), 416);
assert.equal(await status(`/v1/blobs/sha384-${"0".repeat(96)}`, { range: "bytes=0-9" }), 404);
assert.equal(await status("/v1/blobs/../index"), 404);

// The same index answers 304 to its own ETag, the index of a later request is the cached one.
const etag = response.headers.get("etag");
assert.ok(etag, "the index has no ETag");
assert.equal(await status("/v1/index.json", { "if-none-match": etag }), 304);
assert.equal(await status("/v1/index.json", { "if-none-match": '"other"' }), 200);
allowed = false;
assert.equal(await status("/v1/index.json"), 429);

console.log(`ok: ${index.tools.length} tool(s), ${artifactRows.length} artifact(s); encodings ${[...pick.keys()].join(", ")}; each matches its digest`);
