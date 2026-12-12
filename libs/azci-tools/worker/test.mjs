// Runs the Worker in Node against the real tool store, which it only reads.
//
//   TOOL_STORE_URL=... TOOL_STORE_TOKEN=... node test.mjs

import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import worker from "./worker.mjs";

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
  assert.ok(!("source" in row) && !("smoke" in row), `${row.name}: private columns are listed`);
  for (const patch of JSON.parse(row.provenance).patches ?? []) {
    assert.ok(!("why" in patch), `${row.name}: the reason of a patch is listed`);
    assert.ok(patch.upstream && patch.sha384, `${row.name}: a patch lost its link or digest`);
  }
}

// The smallest tool, in parts that do not line up with the chunks of the database.
const tool = [...index.tools].sort((a, b) => a.size - b.size)[0];
const path = `/v1/blobs/${tool.digest.replace(":", "-")}`;
const PART = 700_000;
async function download() {
  const hash = createHash("sha384");
  for (let first = 0; first < tool.size; first += PART) {
    const part = await get(path, { range: `bytes=${first}-${first + PART - 1}` });
    assert.equal(part.status, 206);
    hash.update(Buffer.from(await part.arrayBuffer()));
  }
  return `sha384:${hash.digest("hex")}`;
}
assert.equal(await download(), tool.digest, "from the database");
assert.equal(await download(), tool.digest, "from the cache");

const status = async (...args) => (await get(...args)).status;
assert.equal(await status(path), 400);
assert.equal(await status(path, { range: `bytes=0-${2 ** 21}` }), 416);
assert.equal(await status(path, { range: `bytes=${tool.size}-${tool.size}` }), 416);
assert.equal(await status(`/v1/blobs/sha384-${"0".repeat(96)}`, { range: "bytes=0-9" }), 404);
assert.equal(await status("/v1/blobs/../index"), 404);
allowed = false;
assert.equal(await status("/v1/index.json"), 429);

console.log(`ok: ${index.tools.length} tool(s); ${tool.name}, ${tool.size} bytes, matches its digest`);
