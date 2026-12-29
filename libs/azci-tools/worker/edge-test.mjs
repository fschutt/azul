// The edge cache of the Worker, tested in Node against a fake Turso (fake-turso.py, a database in memory, rows made here) and a fake `caches`
// object with a clock. No network, no token, no store of the owner.
//
//   node edge-test.mjs            (test.mjs runs the same checks first)
//
// For every route it sends 10 identical requests and counts what the Worker asked the fake database (the fake counts the requests and the
// statements itself), then checks the headers: etag and 304, immutable on a file that is named by its digest, 206 for a Range request, the
// pair of a program (manifest, signature, file of one serial), the encoding of a part after a repack, the size cap of a kept file, and
// that x-azci-queries says what the fake counted. The install hosts (ci.azlin.io, proxy.azlin.io) are checked when install-scripts.json
// is filled (prepare-install.sh does that; INSTALL_KEY_FILE names the key file it wrote).

import assert from "node:assert/strict";
import { createHash, webcrypto } from "node:crypto";
import { spawn, spawnSync } from "node:child_process";
import { readFileSync } from "node:fs";
import zlib from "node:zlib";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
// Workers and Node 19 or later have the global crypto; Node 18 lacks it, so the Worker gets the one of node:crypto there.
globalThis.crypto ??= webcrypto;
const CHUNK = 512 * 1024;
const MIB = 1024 * 1024;
const YEAR = "public, max-age=31536000, immutable";

// The cache of the edge with a clock: an entry lives for its max-age, and a test moves the clock to let a minute pass. Like the real one it
// reads the whole body when it takes an entry, keeps no partial answer (put refuses status 206) and gives every reader its own copy.
export function makeCaches() {
  const store = new Map();
  const clock = { now: 0 };
  const caches = {
    default: {
      match: async (request) => {
        const kept = store.get(request.url);
        return kept && kept.until > clock.now ? new Response(kept.bytes, { status: kept.status, headers: kept.headers }) : undefined;
      },
      put: async (request, response) => {
        if (response.status === 206) throw new TypeError("Cannot cache response to a range request (206 Partial Content)");
        const age = /max-age=(\d+)/.exec(response.headers.get("cache-control") ?? "");
        const bytes = Buffer.from(await response.arrayBuffer());
        store.set(request.url, { bytes, status: response.status, headers: [...response.headers], until: clock.now + (age ? Number(age[1]) * 1000 : 0) });
      },
    },
  };
  return { caches, store, clock };
}

const pattern = (size, seed) => Buffer.from(Array.from({ length: size }, (_, i) => (i * 31 + seed * 17 + (i >> 8)) & 255));
const digestOf = (bytes) => `sha384:${createHash("sha384").update(bytes).digest("hex")}`;

// The world of a test: the fake database, the cache with its clock, the Worker and its environment.
export async function startWorld(worker) {
  const fake = spawn("python3", ["-B", "-I", join(here, "fake-turso.py"), ":memory:"], { stdio: ["ignore", "pipe", "inherit"] });
  const url = await new Promise((resolve) => fake.stdout.once("data", (chunk) => resolve(String(chunk).trim())));
  const { caches, store, clock } = makeCaches();
  globalThis.caches = caches;
  const pending = [];
  const world = {
    worker,
    url,
    store,
    clock,
    allowed: true,
    env: { TOOL_STORE_URL: url, TOOL_STORE_TOKEN: "test-token" },
    ctx: { waitUntil: (promise) => pending.push(promise) },
    settle: async () => void (await Promise.all(pending.splice(0))),
    stats: async () => (await fetch(`${url}/__stats`)).json(),
    reset: async () => void (await fetch(`${url}/__reset`, { method: "POST", body: "{}" })),
    stop: () => fake.kill(),
    async sql(statements) {
      const requests = statements.map(([text, ...args]) => ({
        type: "execute",
        stmt: {
          sql: text,
          args: args.map((a) => (typeof a === "number" ? { type: "integer", value: String(a) } : Buffer.isBuffer(a) ? { type: "blob", base64: a.toString("base64") } : a === null ? { type: "null" } : { type: "text", value: a })),
        },
      }));
      const response = await fetch(`${url}/v2/pipeline`, { method: "POST", headers: { authorization: "Bearer test-token" }, body: JSON.stringify({ requests }) });
      const { results } = await response.json();
      for (const result of results) assert.equal(result.type, "ok", JSON.stringify(result));
      return results;
    },
    // One request to the Worker, as a visitor of `host` sends it.
    get: (host, path, headers = {}, init = {}) => {
      world.env.LIMITER = { limit: async () => ({ success: world.allowed }) };
      return worker.fetch(new Request(`https://${host}${path}`, { headers, ...init }), world.env, world.ctx);
    },
  };
  world.env.LIMITER = { limit: async () => ({ success: world.allowed }) };
  const schema = spawnSync("python3", ["-B", "-I", "-c", "import sys, json; sys.path.insert(0, sys.argv[1]); import upload; print(json.dumps(list(upload.SCHEMA)))", join(here, "..")], { encoding: "utf8" });
  assert.equal(schema.status, 0, `the schema of upload.py: ${schema.stderr}`);
  await world.sql(JSON.parse(schema.stdout).map((text) => [text]));
  return world;
}

// What the fake store holds: tools, an artifact, the pinned check tools, two releases of azci (7 and 9, 8 has a manifest and no signature).
async function putObject(world, bytes, { encoding = "identity", key, stored = bytes }) {
  const digest = key ?? digestOf(bytes);
  const chunkKey = encoding === "identity" ? digest : `${encoding}:${digest}`;
  const chunks = Math.max(1, Math.ceil(stored.length / CHUNK));
  const writes = [];
  for (let seq = 0; seq < chunks; seq++) writes.push(["INSERT INTO chunks (digest, seq, data) VALUES (?1, ?2, ?3)", chunkKey, seq, stored.subarray(seq * CHUNK, (seq + 1) * CHUNK)]);
  await world.sql(writes);
  return { digest, chunks, size: bytes.length, stored_size: stored.length, encoding };
}

async function putTool(world, name, version, target, object, size = object.size) {
  const provenance = JSON.stringify({ base: {}, patches: [{ file: "a.patch", sha384: "ab".repeat(48), upstream: null, why: "private reason" }], crate_patches: [{ crate: "c", version: "1", file: "c.patch", sha384: "ab".repeat(48), upstream: "", why: "private reason" }], added: [{ file: "f", sha384: "ab".repeat(48), to: "t", why: "private reason" }] });
  await world.sql([
    [
      "INSERT INTO tools (name, version, target, digest, size, chunks, file, source, smoke, provenance, encoding, stored_size) VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'f', 'src', 'smoke', ?7, ?8, ?9)",
      name, version, target, object.digest, size, object.chunks, provenance, object.encoding, object.stored_size,
    ],
  ]);
}

const manifestText = (serial) => `azlin-install-manifest 2\nprogram azci\nversion 0.1.${serial}\nserial ${serial}\nnext azci --help\nfile x86_64-linux azci-x86_64-linux-x86-64-v3 ${"0".repeat(64)} 100 x86-64-v3\n`;

// One release of azci: the manifest and its signature (and the program files). Serial 8 has no signature.
async function putRelease(world, serial, files = {}) {
  const manifest = Buffer.from(manifestText(serial));
  const sig = pattern(4700, serial);
  await putTool(world, "azci-install", String(serial), "manifest", await putObject(world, manifest, {}));
  if (serial !== 8) await putTool(world, "azci-install", String(serial), "manifest.sig", await putObject(world, sig, {}));
  for (const [target, object] of Object.entries(files)) await putTool(world, "azci", String(serial), target, object);
  return { manifest, sig };
}

// Puts the signed list of the mail server into the store: the text and its signature. The program files stay at the Stalwart project, where each mail
// server downloads them; so /install/stalwart/manifest answers 200 and /install/stalwart/stalwart-server-x86_64-linux answers 404.
async function putMailList(world, serial) {
  const text = Buffer.from(`azlin-mail-server 1\nprogram stalwart\nserial ${serial}\nissued 1798490362\nversion v1.4.0\ntool v2.0.1\n`);
  const sig = pattern(4765, serial % 200);
  await putTool(world, "stalwart-install", String(serial), "manifest", await putObject(world, text, {}));
  await putTool(world, "stalwart-install", String(serial), "manifest.sig", await putObject(world, sig, {}));
  return { text, sig };
}

// One tools list: the text and its signature as rows (azlin-tools-list, <serial>, list) and (.., list.sig). Serial 8 is the text only.
async function putList(world, serial) {
  const text = Buffer.from(`azlin-tools-list 1\nnamespace azlin-tools\nserial ${serial}\nissued 1781234567\ntool bash 1.2 wasm32-wasix sha384:${"ab".repeat(48)} -\n`);
  const sig = pattern(4700, serial + 40);
  await putTool(world, "azlin-tools-list", String(serial), "list", await putObject(world, text, {}));
  if (serial !== 8) await putTool(world, "azlin-tools-list", String(serial), "list.sig", await putObject(world, sig, {}));
  return { text, sig };
}

export async function seed(world) {
  const { pins } = await import("./make-install-scripts.mjs");
  const fx = { pins };
  // tools of the store: an identity object over three chunks (parts of 1 MiB do not line up with chunks of 512 KiB), a packed one, an artifact
  fx.big = pattern(2 * CHUNK + 300_000, 1);
  fx.bigObject = await putObject(world, fx.big, {});
  await putTool(world, "bigtool", "1.0", "wasm32-wasix", fx.bigObject);
  // real zstd where this Node has it, so that the same rows can be read by test.mjs against a store
  const packedPlain = pattern(30_000, 3);
  fx.packedPlain = packedPlain;
  fx.packedStored = typeof zlib.zstdCompressSync === "function" ? zlib.zstdCompressSync(packedPlain) : pattern(10_000, 2);
  fx.packedObject = await putObject(world, packedPlain, { encoding: "zstd", stored: fx.packedStored });
  await putTool(world, "packtool", "2.0", "wasm32-wasix", fx.packedObject);
  const artifact = await putObject(world, pattern(20_000, 4), { encoding: "azc1", stored: pattern(5_000, 5) });
  await world.sql([
    [
      "INSERT INTO artifacts (module, engine, patch_set, compiler, settings, target, cpu, digest, size, stored_size, encoding, chunks) VALUES ('m', 'e', 'p', 'llvm', 'o=2', 't', 'x86-64-v3', ?1, ?2, ?3, 'azc1', ?4)",
      artifact.digest, artifact.size, artifact.stored_size, artifact.chunks,
    ],
  ]);
  // the check tools of install/check-tools.json: a row for each pin, with the digest of the pin (the bytes are made up here)
  fx.checkTools = {};
  for (const [platform, pin] of Object.entries(pins.tools)) {
    const bytes = pattern(platform === "x86_64-linux" ? 4 * CHUNK + 1000 : 1000, platform.length);
    const object = await putObject(world, bytes, { key: `sha384:${pin.sha384}` });
    await putTool(world, "azlin-verify", "0.1.0", pin.target, object);
    fx.checkTools[platform] = bytes;
  }
  // azci 7: a program of three chunks, a small one with a processor level, one that is packed, one whose row claims 70 MiB
  fx.x86v7 = pattern(2 * CHUNK + 1234, 7);
  fx.x86v3 = pattern(100_000, 8);
  fx.v7 = {
    "x86_64-unknown-linux-musl": await putObject(world, fx.x86v7, {}),
    "x86_64-unknown-linux-musl-x86-64-v3": await putObject(world, fx.x86v3, {}),
    "aarch64-unknown-linux-musl": await putObject(world, pattern(9_000, 9), { encoding: "zstd", stored: pattern(3_000, 10) }),
  };
  fx.huge = await putObject(world, pattern(100, 11), {});
  fx.v7["aarch64-apple-darwin"] = { ...fx.huge, size: 70 * MIB };
  fx.release7 = await putRelease(world, 7, Object.fromEntries(Object.entries(fx.v7).map(([target, object]) => [target, object])));
  await putRelease(world, 8);
  fx.mailList = await putMailList(world, 2026122801);
  fx.list6 = await putList(world, 6);
  fx.list7 = await putList(world, 7);
  await putList(world, 8);
  return fx;
}

// A release 9 of azci: the same small file (the row only: its chunks are there), another large file.
export async function addRelease9(world, fx) {
  fx.x86v9 = pattern(2 * CHUNK + 4321, 12);
  fx.release9 = await putRelease(world, 9, {
    "x86_64-unknown-linux-musl": await putObject(world, fx.x86v9, {}),
    "x86_64-unknown-linux-musl-x86-64-v3": { ...fx.v7["x86_64-unknown-linux-musl-x86-64-v3"] },
    "aarch64-apple-darwin": { ...fx.v7["aarch64-apple-darwin"] },
  });
}

const read = async (answer) => Buffer.from(await answer.arrayBuffer());
const TOOLS = "tools.azlin.io";
const PART = (object) => `/v1/blobs/${object.digest.replace(":", "-")}`;
const FIRST_MIB = { range: `bytes=0-${MIB - 1}` };

// The routes that are counted: ten identical requests each.
export function routes(fx, withInstallHosts) {
  const list = [
    { name: "GET /v1/index.json", host: TOOLS, path: "/v1/index.json", after: 2 },
    { name: "GET / (page of the store)", host: TOOLS, path: "/", after: 2 },
    { name: "GET /tools.txt", host: TOOLS, path: "/tools.txt", after: 2 },
    { name: "GET /check", host: TOOLS, path: "/check", after: 0 },
    { name: "GET /check.js", host: TOOLS, path: "/check.js", after: 0 },
    { name: "GET /v1/blobs/<identity, 3 chunks> part 1 (Range)", host: TOOLS, path: PART(fx.bigObject), headers: FIRST_MIB, after: 3 },
    { name: "GET /v1/blobs/<zstd> whole (Range)", host: TOOLS, path: PART(fx.packedObject), headers: { range: "bytes=0-9999" }, after: 3 },
    { name: "GET /install/azlin-verify-x86_64-linux (5 chunks)", host: TOOLS, path: "/install/azlin-verify-x86_64-linux", after: 3 },
    { name: "GET /install/azci/manifest", host: TOOLS, path: "/install/azci/manifest", after: 3 },
    { name: "GET /install/azci/manifest.sig", host: TOOLS, path: "/install/azci/manifest.sig", after: 3 },
    { name: "GET /install/azci/azci-x86_64-linux (3 chunks)", host: TOOLS, path: "/install/azci/azci-x86_64-linux", after: 4 },
    { name: "GET /v1/tools-list", host: TOOLS, path: "/v1/tools-list", after: 2 },
    { name: "GET /v1/tools-list.sig", host: TOOLS, path: "/v1/tools-list.sig", after: 2 },
    { name: "GET /install/azproxy/manifest (no release yet)", host: TOOLS, path: "/install/azproxy/manifest", after: 1 },
    { name: "GET /install/invented/manifest (no such program)", host: TOOLS, path: "/install/invented/manifest", after: 0 },
  ];
  if (withInstallHosts) {
    list.push(
      { name: "GET / on ci.azlin.io", host: "ci.azlin.io", path: "/", after: 0 },
      { name: "GET /install.sh on ci.azlin.io", host: "ci.azlin.io", path: "/install.sh", after: 0 },
      { name: "GET /install.ps1 on proxy.azlin.io", host: "proxy.azlin.io", path: "/install.ps1", after: 0 },
    );
  }
  return list;
}

// Ten identical requests with an empty edge cache: what the Worker asked the database. `conditional`: the visitor sends back the etag it got.
export async function countRoute(world, spec, { conditional = false, times = 10 } = {}) {
  world.store.clear();
  await world.reset();
  const statuses = [];
  let etag = null;
  for (let i = 0; i < times; i++) {
    const headers = { ...spec.headers };
    if (conditional && etag) headers["if-none-match"] = etag;
    const answer = await world.get(spec.host, spec.path, headers);
    await answer.arrayBuffer();
    await world.settle();
    etag ??= answer.headers.get("etag");
    statuses.push(answer.status);
  }
  return { ...(await world.stats()), statuses };
}

const readJson = (file) => JSON.parse(readFileSync(join(here, file), "utf8"));

export const hasInstallHosts = async () => Object.keys(readJson("install-scripts.json")).length > 0;

// The Worker as a module that every Node loads. worker.mjs reads its four JSON files with import attributes (the bundler of the Worker
// takes them); here the same files are read with readFileSync and JSON.parse and stand in the module as constants, and the relative
// imports become absolute addresses. The module is loaded from a data: address; the folder keeps its files as they are.
async function loadWorker() {
  const json = /^import (\w+) from "(\.[^"]+\.json)" with \{ type: "json" \};$/gm;
  const relative = /^(import .* from )"(\.[^"]+)";$/gm;
  const source = readFileSync(join(here, "worker.mjs"), "utf8")
    .replace(json, (_, name, file) => `const ${name} = ${JSON.stringify(readJson(file))};`)
    .replace(relative, (_, head, file) => `${head}"${pathToFileURL(join(here, file)).href}";`);
  assert.ok(!source.includes("type: \"json\""), "every JSON import of worker.mjs is replaced");
  return (await import(`data:text/javascript;base64,${Buffer.from(source).toString("base64")}`)).default;
}

// One request with the header and the fake agreeing: x-azci-queries is what the fake counted for the request (the body read to its end).
async function counted(world, host, path, headers = {}, init = {}) {
  await world.reset();
  const answer = await world.get(host, path, headers, init);
  const body = await read(answer);
  await world.settle();
  const { statements } = await world.stats();
  assert.equal(answer.headers.get("x-azci-queries"), String(statements), `${path}: x-azci-queries says ${answer.headers.get("x-azci-queries")}, the database counted ${statements}`);
  assert.match(answer.headers.get("server-timing") ?? "", /^db;dur=\d+$/, `${path}: server-timing`);
  return { answer, body, statements };
}

const noStore = (answer, what) => assert.equal(answer.headers.get("cache-control"), "no-store", `${what}: no-store`);

export async function checkEdge(workerModule) {
  const worker = workerModule ?? (await loadWorker());
  const world = await startWorld(worker);
  try {
    await run(world);
  } finally {
    world.stop();
  }
}

async function run(world) {
  const fx = await seed(world);
  const installHosts = await hasInstallHosts();
  if (!installHosts) console.log("edge: the install hosts are skipped (install-scripts.json is empty: run prepare-install.sh first)");

  // 1. Ten identical requests for each route, counted at the database.
  for (const spec of routes(fx, installHosts)) {
    const plain = await countRoute(world, spec);
    assert.ok(plain.statements <= spec.after, `${spec.name}: ${plain.statements} statements for 10 requests, at most ${spec.after} expected`);
    assert.ok(plain.statuses.every((status) => status === (spec.path.startsWith("/v1/blobs") ? 206 : spec.name.includes("invented") || spec.name.includes("no release") ? 404 : 200)), `${spec.name}: statuses ${plain.statuses}`);
    const again = await countRoute(world, spec, { conditional: true });
    assert.ok(again.statements <= spec.after, `${spec.name}: ${again.statements} statements for 10 conditional requests`);
    const etagged = !spec.name.includes("invented") && !spec.name.includes("no release");
    if (etagged) assert.deepEqual(again.statuses.slice(1), Array(9).fill(304), `${spec.name}: the nine requests that hold the etag are not 304: ${again.statuses}`);
    console.log(`edge: ${spec.name}: 10 requests, ${plain.statements} statements in ${plain.requests} request(s) to the store; with the etag: ${again.statements} statements, ${again.statuses.filter((s) => s === 304).length} x 304`);
  }
  world.store.clear();

  // 2. The pages and the list: tags, weak tags, HEAD, and one list for a minute.
  const index = await counted(world, TOOLS, "/v1/index.json");
  assert.equal(index.statements, 2);
  assert.equal(index.answer.headers.get("cache-control"), "public, max-age=60");
  const etag = index.answer.headers.get("etag");
  assert.equal(etag, `"${createHash("sha256").update(index.body).digest("hex")}"`, "the etag of the index is the SHA-256 of its bytes");
  const listed = JSON.parse(index.body);
  const rowCount = (await world.sql([["SELECT COUNT(*) FROM tools"]]))[0].response.result.rows[0][0].value;
  assert.equal(String(listed.tools.length), rowCount, "the tools in the index are the rows of the store");
  assert.equal(listed.tables.artifacts.rows.length, 1);
  assert.ok(listed.tools.every((row) => row.source === "" && row.smoke === "" && !JSON.stringify(row.provenance).includes("private reason")), "the private columns stay private");
  assert.ok(listed.tools.every((row) => (JSON.parse(row.provenance).crate_patches ?? []).every((patch) => patch.upstream === null)), "a patch without a link says null");
  assert.equal((await counted(world, TOOLS, "/v1/index.json", { "if-none-match": `W/${etag}` })).answer.status, 304, "a weak tag (Cloudflare makes one when it compresses) gets 304");
  assert.equal((await counted(world, TOOLS, "/v1/index.json", { "if-none-match": `"other", ${etag}` })).answer.status, 304);
  assert.equal((await counted(world, TOOLS, "/v1/index.json", { "if-none-match": "*" })).answer.status, 304);
  assert.equal((await counted(world, TOOLS, "/v1/index.json", { "if-none-match": '"other"' })).answer.status, 200);
  const page = await counted(world, TOOLS, "/");
  assert.equal(page.statements, 0, "the page is made from the list that is kept");
  assert.equal(page.answer.headers.get("cache-control"), "public, max-age=300");
  const text = await counted(world, TOOLS, "/tools.txt");
  assert.equal(text.answer.headers.get("cache-control"), "public, max-age=60");
  assert.ok(text.body.toString().includes(`(ETag ${etag})`), "tools.txt names the tag of the list it was made from");
  for (const path of ["/", "/tools.txt", "/v1/index.json"]) {
    const head = await counted(world, TOOLS, path, {}, { method: "HEAD" });
    assert.equal(head.body.length, 0, `HEAD ${path}: a body`);
    assert.ok(head.answer.headers.get("etag"), `HEAD ${path}: the etag`);
  }
  // a tool uploaded now reaches the page, tools.txt and the index together, and only after the minute
  await putTool(world, "newtool", "1", "wasm32-wasix", fx.packedObject);
  assert.ok(!(await counted(world, TOOLS, "/tools.txt")).body.toString().includes("newtool"), "the list of a minute stays one list");
  world.clock.now += 61_000;
  const fresh = await counted(world, TOOLS, "/v1/index.json");
  assert.equal(fresh.statements, 2, "a new list is read once, in one request");
  assert.ok(JSON.parse(fresh.body).tools.some((row) => row.name === "newtool"));
  const freshText = await counted(world, TOOLS, "/tools.txt");
  assert.ok(freshText.body.toString().includes("newtool") && freshText.body.toString().includes(`(ETag ${fresh.answer.headers.get("etag")})`), "tools.txt of the new list");
  assert.ok((await counted(world, TOOLS, "/")).body.toString().includes("newtool"), "the page of the new list");
  // a withdrawn tool keeps its row in the index; the page and tools.txt do not offer it, and the page says why
  const [denied] = readJson("../tools-withdrawn.json").withdrawn;
  await putTool(world, "gonetool", "1", "wasm32-wasix", { ...fx.packedObject, digest: denied.digest });
  await putTool(world, "oldbuild", "1", "wasm32-wasix", { ...fx.packedObject, digest: readJson("../tools-gone.json").gone[0].digest });
  world.clock.now += 61_000;
  assert.ok((await counted(world, TOOLS, "/v1/index.json")).body.toString().includes("gonetool"), "the index keeps the row of a withdrawn tool");
  assert.ok(!(await counted(world, TOOLS, "/tools.txt")).body.toString().includes("gonetool"), "tools.txt leaves a withdrawn tool out");
  assert.ok((await counted(world, TOOLS, "/v1/index.json")).body.toString().includes("oldbuild"), "the index keeps the row of a replaced tool");
  assert.ok(!(await counted(world, TOOLS, "/tools.txt")).body.toString().includes("oldbuild"), "tools.txt leaves a replaced tool out");
  const said = (await counted(world, TOOLS, "/")).body.toString();
  assert.ok(said.includes(`gonetool 1: ${denied.reason}`) && !said.includes("gonetool  "), "the page names a withdrawn tool with the reason and not in the list");
  assert.ok(!said.includes("oldbuild"), "the page leaves a replaced tool out");
  assert.equal((await counted(world, TOOLS, "/")).statements, 0);
  await world.sql([["DELETE FROM tools WHERE name = 'newtool'"]]);
  world.clock.now += 61_000;

  // 3. Static pages: the etag is the SHA-256 of the bytes, 304, the same answer to HEAD where HEAD is served.
  for (const [path, seconds] of [["/check", 300], ["/check.js", 300]]) {
    const answer = await counted(world, TOOLS, path);
    assert.equal(answer.statements, 0);
    assert.equal(answer.answer.headers.get("cache-control"), `public, max-age=${seconds}`, path);
    assert.equal(answer.answer.headers.get("etag"), `"${createHash("sha256").update(answer.body).digest("hex")}"`, `${path}: etag`);
    assert.equal((await counted(world, TOOLS, path, { "if-none-match": answer.answer.headers.get("etag") })).answer.status, 304, `${path}: 304`);
  }
  if (installHosts) {
    for (const [host, path] of [["ci.azlin.io", "/"], ["ci.azlin.io", "/install.sh"], ["ci.azlin.io", "/install.ps1"], ["proxy.azlin.io", "/"], ["proxy.azlin.io", "/install.sh"], ["proxy.azlin.io", "/install.ps1"]]) {
      const answer = await counted(world, host, path);
      assert.equal(answer.statements, 0, `${host}${path}`);
      assert.equal(answer.answer.headers.get("cache-control"), "public, max-age=300", `${host}${path}`);
      assert.equal(answer.answer.headers.get("etag"), `"${createHash("sha256").update(answer.body).digest("hex")}"`, `${host}${path}: etag`);
      assert.equal((await counted(world, host, path, { "if-none-match": answer.answer.headers.get("etag") })).answer.status, 304, `${host}${path}: 304`);
    }
    const head = await counted(world, "ci.azlin.io", "/", {}, { method: "HEAD" });
    assert.equal(head.body.length, 0);
    assert.ok(head.answer.headers.get("etag"));
  }

  // 4. Parts of a file: Range answers 206, the bytes are right over chunk borders, immutable and the tag.
  const parts = [];
  for (let first = 0; first < fx.big.length; first += MIB) {
    const part = await counted(world, TOOLS, PART(fx.bigObject), { range: `bytes=${first}-${first + MIB - 1}` });
    assert.equal(part.answer.status, 206);
    assert.equal(part.answer.headers.get("cache-control"), YEAR, "a file named by its digest is immutable for a year");
    assert.equal(part.answer.headers.get("etag"), `"${fx.bigObject.digest}"`, "etag is the digest");
    assert.equal(part.answer.headers.get("accept-ranges"), "bytes");
    assert.equal(part.answer.headers.get("content-range"), `bytes ${first}-${Math.min(first + MIB, fx.big.length) - 1}/${fx.big.length}`);
    parts.push(part.body);
  }
  assert.ok(Buffer.concat(parts).equals(fx.big), "the parts of a file are its bytes");
  const inside = await counted(world, TOOLS, PART(fx.bigObject), { range: `bytes=${CHUNK - 5}-${CHUNK + 5}` });
  assert.ok(inside.body.equals(fx.big.subarray(CHUNK - 5, CHUNK + 6)), "a range over a chunk border");
  const held = await counted(world, TOOLS, PART(fx.bigObject), { ...FIRST_MIB, "if-none-match": `"${fx.bigObject.digest}"` });
  assert.equal(held.answer.status, 304, "a Range request that holds the tag gets 304");
  assert.equal(held.statements, 0);
  assert.equal(held.answer.headers.get("cache-control"), YEAR);
  const packed = await counted(world, TOOLS, PART(fx.packedObject), { range: "bytes=0-99999" });
  assert.equal(packed.answer.status, 206);
  assert.equal(packed.answer.headers.get("etag"), `"zstd:${fx.packedObject.digest}"`, "the tag of a packed object names its encoding");
  assert.ok(packed.body.equals(fx.packedStored), "the stored bytes of a packed object");
  assert.equal((await counted(world, TOOLS, PART(fx.packedObject), { range: "bytes=0-99999" })).statements, 0, "a part that is kept costs no statement");
  const status = async (path, headers) => (await world.get(TOOLS, path, headers)).status;
  assert.equal(await status(PART(fx.bigObject)), 400);
  assert.equal(await status(PART(fx.bigObject), { range: `bytes=0-${2 ** 21}` }), 416);
  assert.equal(await status(PART(fx.bigObject), { range: `bytes=${fx.big.length}-${fx.big.length}` }), 416);
  assert.equal(await status(`/v1/blobs/sha384-${"0".repeat(96)}`, { range: "bytes=0-9" }), 404);
  assert.equal(await status("/v1/blobs/../index"), 404);

  // 5. A row that is repacked is answered in its new form, not from the copy of the old one (the digest names the plain bytes only).
  const zstdBytes = pattern(900_000, 13);
  await putObject(world, fx.big, { encoding: "zstd", key: fx.bigObject.digest, stored: zstdBytes });
  await world.sql([["UPDATE tools SET encoding = 'zstd', stored_size = ?2 WHERE digest = ?1", fx.bigObject.digest, zstdBytes.length]]);
  world.clock.now += 61_000;
  const repacked = await counted(world, TOOLS, PART(fx.bigObject), FIRST_MIB);
  assert.equal(repacked.answer.headers.get("etag"), `"zstd:${fx.bigObject.digest}"`, "the part after a repack carries the new encoding");
  assert.equal(repacked.answer.headers.get("content-range"), `bytes 0-${zstdBytes.length - 1}/${zstdBytes.length}`);
  assert.ok(repacked.body.equals(zstdBytes), "the part after a repack is the packed bytes, not the copy of the old form");
  assert.equal((await counted(world, TOOLS, PART(fx.bigObject), { ...FIRST_MIB, "if-none-match": `"${fx.bigObject.digest}"` })).answer.status, 206, "the tag of the old form is no longer current");
  await world.sql([["UPDATE tools SET encoding = 'identity', stored_size = ?2 WHERE digest = ?1", fx.bigObject.digest, fx.big.length]]);
  world.clock.now += 61_000;

  // One file twice: plain as a file of a release, packed as a tool. The list says "zstd" at the tool, so that is what its parts are.
  await putTool(world, "arelease", "1", "package-pack", await putObject(world, fx.packedPlain, {}));
  world.clock.now += 61_000;
  const twice = await counted(world, TOOLS, PART(fx.packedObject), { range: "bytes=0-9999" });
  assert.equal(twice.answer.headers.get("etag"), `"zstd:${fx.packedObject.digest}"`, "a file that is also in a release stays packed for whoever reads the tool");
  assert.ok(twice.body.equals(fx.packedStored.subarray(0, 10_000)));

  // 6. The install source: check tools by digest, the pair of a program, the size cap.
  for (const [platform, pin] of Object.entries(fx.pins.tools)) {
    const path = `/install/azlin-verify-${platform}${platform.endsWith("-windows") ? ".exe" : ""}`;
    const first = await counted(world, TOOLS, path);
    assert.equal(first.answer.status, 200, path);
    assert.ok(first.body.equals(fx.checkTools[platform]), `${path}: the bytes`);
    assert.equal(first.answer.headers.get("etag"), `"sha384:${pin.sha384}"`, `${path}: etag is the digest`);
    assert.equal(first.answer.headers.get("cache-control"), "public, max-age=3600", path);
    const second = await counted(world, TOOLS, path);
    assert.equal(second.statements, 0, `${path}: the second request costs no statement`);
    assert.ok(second.body.equals(fx.checkTools[platform]));
    const held2 = await counted(world, TOOLS, path, { "if-none-match": `"sha384:${pin.sha384}"` });
    assert.equal(held2.answer.status, 304);
    assert.equal(held2.statements, 0);
  }
  assert.equal((await counted(world, TOOLS, "/install/azlin-verify-x86_64-linux.exe")).answer.status, 404);
  for (const path of ["/install/a/b/c", "/install/", "/install/AZCI/manifest", "/install/invented/manifest", "/install/azci/azci-aarch64-linux-x86-64-v2"]) {
    const answer = await counted(world, TOOLS, path);
    assert.equal(answer.answer.status, 404, path);
    assert.equal(answer.statements, 0, `${path}: a name that is no file of the source costs no statement`);
    noStore(answer.answer, path);
  }
  world.store.clear();

  const manifest7 = await counted(world, TOOLS, "/install/azci/manifest");
  assert.equal(manifest7.answer.status, 200);
  assert.equal(manifest7.statements, 3, "a cold pair is read in 3 statements");
  assert.ok(manifest7.body.equals(fx.release7.manifest), "the manifest of serial 7 (8 has no signature)");
  assert.equal(manifest7.answer.headers.get("x-azci-serial"), "7");
  assert.equal(manifest7.answer.headers.get("cache-control"), "public, max-age=60");
  assert.equal(manifest7.answer.headers.get("etag"), `"${digestOf(fx.release7.manifest)}"`);
  const sig7 = await counted(world, TOOLS, "/install/azci/manifest.sig");
  assert.equal(sig7.statements, 0);
  assert.ok(sig7.body.equals(fx.release7.sig));
  const file7 = await counted(world, TOOLS, "/install/azci/azci-x86_64-linux");
  assert.equal(file7.statements, 1, "the pair is kept: only the chunk statement is left");
  assert.ok(file7.body.equals(fx.x86v7));
  assert.equal(file7.answer.headers.get("x-azci-serial"), "7");
  assert.equal(file7.answer.headers.get("etag"), `"${fx.v7["x86_64-unknown-linux-musl"].digest}"`);
  assert.equal((await counted(world, TOOLS, "/install/azci/azci-x86_64-linux")).statements, 0, "the file is kept by digest");
  assert.equal((await counted(world, TOOLS, "/install/azci/azci-x86_64-linux", { "if-none-match": file7.answer.headers.get("etag") })).answer.status, 304);
  assert.ok((await counted(world, TOOLS, "/install/azci/azci-x86_64-linux-x86-64-v3")).body.equals(fx.x86v3));
  assert.equal((await counted(world, TOOLS, "/install/azci/azci-aarch64-linux")).answer.status, 404, "a packed row is not sent");
  assert.equal((await counted(world, TOOLS, "/install/azci/azci-x86_64-macos")).answer.status, 404, "a platform that has no row");

  const mailList = await counted(world, TOOLS, "/install/stalwart/manifest");
  assert.equal(mailList.answer.status, 200);
  assert.ok(mailList.body.equals(fx.mailList.text) && mailList.answer.headers.get("x-azci-serial") === "2026122801");
  assert.ok((await counted(world, TOOLS, "/install/stalwart/manifest.sig")).body.equals(fx.mailList.sig));
  assert.equal((await counted(world, TOOLS, "/install/stalwart/stalwart-server-x86_64-linux")).answer.status, 404, "the list has no file here");

  // a release lands between the manifest and the signature: the pair of the minute stays one serial
  await addRelease9(world, fx);
  const sigBetween = await counted(world, TOOLS, "/install/azci/manifest.sig");
  assert.ok(sigBetween.body.equals(fx.release7.sig), "the signature of the same serial as the manifest, although serial 9 is in the store");
  world.clock.now += 61_000;
  const manifest9 = await counted(world, TOOLS, "/install/azci/manifest");
  assert.ok(manifest9.body.equals(fx.release9.manifest) && manifest9.answer.headers.get("x-azci-serial") === "9", "a new serial reaches readers after a minute");
  assert.ok((await counted(world, TOOLS, "/install/azci/manifest.sig")).body.equals(fx.release9.sig));
  const file9 = await counted(world, TOOLS, "/install/azci/azci-x86_64-linux");
  assert.ok(file9.body.equals(fx.x86v9) && file9.answer.headers.get("x-azci-serial") === "9");
  const v3again = await counted(world, TOOLS, "/install/azci/azci-x86_64-linux-x86-64-v3");
  assert.equal(v3again.statements, 0, "a file with the same digest in the new serial is the copy that is kept");
  assert.ok(v3again.body.equals(fx.x86v3));

  // the signed list of tools and modules: the pair of the highest serial that has a text and a signature, read in 2 statements
  world.store.clear();
  const list7 = await counted(world, TOOLS, "/v1/tools-list");
  assert.equal(list7.answer.status, 200);
  assert.equal(list7.statements, 2, "a cold list is read in 2 statements: the rows, then the chunks of both");
  assert.ok(list7.body.equals(fx.list7.text), "the text of serial 7 (8 has no signature)");
  assert.equal(list7.answer.headers.get("x-azci-serial"), "7");
  assert.equal(list7.answer.headers.get("cache-control"), "public, max-age=60");
  assert.equal(list7.answer.headers.get("etag"), `"${digestOf(fx.list7.text)}"`);
  const list7sig = await counted(world, TOOLS, "/v1/tools-list.sig");
  assert.equal(list7sig.statements, 0, "the signature comes from the pair that is kept");
  assert.ok(list7sig.body.equals(fx.list7.sig));
  assert.equal(list7sig.answer.headers.get("x-azci-serial"), "7");
  for (const path of ["/v1/tools-list", "/v1/tools-list.sig"]) {
    const head = await counted(world, TOOLS, path, {}, { method: "HEAD" });
    assert.equal(head.answer.status, 200, `HEAD ${path}`);
    assert.equal(head.body.length, 0, `HEAD ${path}: a body`);
    assert.ok(head.answer.headers.get("etag"), `HEAD ${path}: the etag`);
  }
  const heldList = await counted(world, TOOLS, "/v1/tools-list", { "if-none-match": list7.answer.headers.get("etag") });
  assert.equal(heldList.answer.status, 304);
  assert.equal(heldList.statements, 0);
  assert.equal(heldList.answer.headers.get("x-azci-serial"), "7");
  await putList(world, 9);
  assert.equal((await counted(world, TOOLS, "/v1/tools-list")).answer.headers.get("x-azci-serial"), "7", "a list that lands in the minute is read after it");
  world.clock.now += 61_000;
  const list9 = await counted(world, TOOLS, "/v1/tools-list.sig");
  assert.equal(list9.answer.headers.get("x-azci-serial"), "9", "a new serial reaches readers after a minute");
  assert.equal(list9.statements, 2);
  await world.sql([["DELETE FROM tools WHERE name = 'azlin-tools-list'"]]);
  world.clock.now += 61_000;
  const absent = await counted(world, TOOLS, "/v1/tools-list");
  assert.equal(absent.answer.status, 404, "a store without a list answers 404");
  assert.equal(absent.statements, 1, "the rows of the list are asked for once");
  assert.equal((await counted(world, TOOLS, "/v1/tools-list.sig")).statements, 0, "the answer that the store has no list is kept for the minute");

  // the size cap: a row that claims more than the cap is not put in the cache of the edge
  const first = await counted(world, TOOLS, "/install/azci/azci-aarch64-macos");
  assert.equal(first.answer.status, 200);
  const second = await counted(world, TOOLS, "/install/azci/azci-aarch64-macos");
  assert.equal(second.statements, 1, "a file over the cap is read from the store again");
  assert.equal(second.answer.headers.get("etag"), `"${fx.huge.digest}"`);

  // 7. Faults are not kept and every answer carries the two headers.
  world.allowed = false;
  const limited = await counted(world, TOOLS, "/v1/index.json");
  assert.equal(limited.answer.status, 429);
  noStore(limited.answer, "429");
  world.allowed = true;
  const wrongMethod = await counted(world, TOOLS, "/v1/index.json", {}, { method: "POST", body: "x" });
  assert.equal(wrongMethod.answer.status, 405);
  noStore(wrongMethod.answer, "405");
  assert.equal((await counted(world, TOOLS, "/nowhere")).answer.status, 404);

  // over http there is no script and no file, only the way to https
  const bare = (host, path) => world.worker.fetch(new Request(`http://${host}${path}`), world.env, world.ctx);
  for (const [host, path] of [["ci.azlin.io", "/install.sh"], ["proxy.azlin.io", "/install.ps1"], [TOOLS, "/v1/tools-list"], [TOOLS, "/install/azci/manifest"]]) {
    const refused = await bare(host, path);
    assert.equal(refused.status, 403, `${host}${path}`);
    assert.equal(await refused.text(), `# This address answers over https only: https://${host}${path}\n`);
  }
  const toHttps = await bare("ci.azlin.io", "/");
  assert.deepEqual([toHttps.status, toHttps.headers.get("location")], [301, "https://ci.azlin.io/"]);

  world.store.clear();
  const logged = console.error;
  console.error = () => {};
  const broken = { ...world.env, TOOL_STORE_URL: "http://127.0.0.1:1" };
  const failing = await world.worker.fetch(new Request(`https://${TOOLS}/install/azci/manifest`), broken, world.ctx);
  assert.equal(failing.status, 502);
  noStore(failing, "502");
  assert.equal(failing.headers.get("x-azci-queries"), "1");
  const soft = await world.worker.fetch(new Request(`https://${TOOLS}/`), broken, world.ctx);
  assert.equal(soft.status, 200);
  noStore(soft, "the page of an unreadable store");
  assert.ok((await soft.text()).includes("The list cannot be loaded right now"));
  assert.equal((await world.worker.fetch(new Request(`https://${TOOLS}/tools.txt`), broken, world.ctx)).status, 503);
  assert.equal((await world.worker.fetch(new Request(`https://${TOOLS}/v1/index.json`), broken, world.ctx)).status, 502);
  console.error = logged;
  console.log("edge: ok");
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) await checkEdge();
