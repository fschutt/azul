// Runs the Worker in Node. First the edge cache against a fake store that edge-test.mjs makes itself (no network, no secret); then, when
// TOOL_STORE_URL is set, the Worker against the real tool store, which it only reads.
//
//   node test.mjs                                                    the edge cache only
//   TOOL_STORE_URL=... TOOL_STORE_TOKEN=... node test.mjs            and the real store
//
// Without a real store but with the rows of upload.py: make a store file with upload.py (AZCI_SQLITE=<file>), start
// `python3 fake-turso.py <file>` and give its URL as TOOL_STORE_URL (any token).
//
// The install scripts (GET /install.sh on ci.azlin.io and proxy.azlin.io) are tested when INSTALL_KEY_FILE names the public
// key file that prepare-install.sh wrote (it also makes install-scripts.json); INSTALL_PUBLIC_KEY is set in a deploy
// with the release key and unset with a test key.

import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import zlib from "node:zlib";
import worker from "./worker.mjs";
import { checkEdge } from "./edge-test.mjs";
import { rowTarget } from "./install-names.mjs";

// Every platform word of a manifest has a row: a name without one is answered with 404, and the program it stands for cannot be fetched.
for (const arch of ["x86_64", "aarch64"]) {
  assert.equal(rowTarget("azci", `azci-${arch}-linux`), `${arch}-unknown-linux-musl`);
  for (const part of ["server", "runner"]) assert.equal(rowTarget("azproxy", `azproxy-${part}-${arch}-linux`), `${part}-${arch}-unknown-linux-musl`);
  assert.equal(rowTarget("azproxy", `azproxy-engine-${arch}-linux`), `engine-${arch}-unknown-linux-gnu`);
}
assert.equal(rowTarget("azproxy", "azproxy-package-php"), "package-php");
assert.equal(rowTarget("azproxy", "azproxy-package-php-browser"), "package-php-browser");
assert.equal(rowTarget("azproxy", "azproxy-licences"), "licences");
for (const none of ["azproxy-server-x86_64-macos", "azproxy-server-x86_64-linux.exe", "azproxy-server", "azproxy-server-x86_64-linux-x86-64-v3", "azproxy-engine-x86_64-linux-x86-64-v3", "azproxy-package-php.exe", "azproxy-package", "server-x86_64-linux", "azproxy-constructor"]) assert.equal(rowTarget("azproxy", none), null, none);

await checkEdge(worker);
if (!process.env.TOOL_STORE_URL) {
  console.log("real store: skipped (TOOL_STORE_URL is not set)");
  process.exit(0);
}

// Node 22.15 and later decode zstd themselves; an older Node asks the program zstd.
const unzstd = (bytes) =>
  zlib.zstdDecompressSync
    ? zlib.zstdDecompressSync(bytes)
    : spawnSync("zstd", ["-d", "-c"], { input: bytes, maxBuffer: 2 ** 31 - 1 }).stdout;

// A page of the shared shell has one inline style block and loads no other file: no file, no frame, no form, no import, no url().
const loadsNoFile = (html) => (html.match(/<style\b/gi) ?? []).length === 1 && !/<(link|img|iframe|object|embed|form)\b/i.test(html) && !/url\(|@import/i.test(html);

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
const get = (path, headers, init = {}) =>
  worker.fetch(new Request(`https://tools.azlin.io${path}`, { headers, ...init }), env, ctx);

const response = await get("/v1/index.json");
assert.equal(response.status, 200);
const index = await response.json();
assert.equal(index.format, 1);
assert.ok(index.tools.length > 0, "the store lists no tool");
for (const row of index.tools) {
  assert.ok(row.source === "" && row.smoke === "", `${row.name}: private columns are listed (they are sent empty, the cache of the client needs the columns)`);
  const { patches = [], crate_patches = [], added = [] } = JSON.parse(row.provenance);
  for (const entry of added) assert.ok(!("why" in entry), `${row.name}: the reason of an added file is listed`);
  for (const patch of [...patches, ...crate_patches]) {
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

// GET /install.sh on the install hosts of install/hosts.json (ci.azlin.io, proxy.azlin.io). The Worker has the scripts from
// install-scripts.json, which prepare-install.sh makes with fill.sh. Here fill.sh makes the same texts again and every answer
// is compared with them byte for byte. INSTALL_KEY_FILE is the public key file that prepare-install.sh wrote. INSTALL_PUBLIC_KEY
// is the release key of the deploy: when it is not set the scripts hold a test key and say so, when it is set none may say so.
if (process.env.INSTALL_KEY_FILE) {
  await checkInstall(process.env.INSTALL_KEY_FILE, !process.env.INSTALL_PUBLIC_KEY);
} else {
  console.log("install.sh: skipped (INSTALL_KEY_FILE is not set, there are no filled scripts here)");
}

await checkInstallFiles();
await checkStore();

allowed = false;
assert.equal(await status("/v1/index.json"), 429);

console.log(`ok: ${index.tools.length} tool(s), ${artifactRows.length} artifact(s); encodings ${[...pick.keys()].join(", ")}; each matches its digest`);

// The front page and the list of the store host (tools.azlin.io): what the page says, that its list is the list of /v1/index.json, that
// /tools.txt is the same list, that HEAD works, and that the page still shows its text when the store cannot be read.
async function checkStore() {
  const keyIds = Object.values((await import("./install-scripts.json", { with: { type: "json" } })).default).map((entry) => entry.keyId);
  const toml = readFileSync(new URL("./wrangler.toml", import.meta.url), "utf8");
  const limit = /limit\s*=\s*(\d+)/.exec(toml)[1];
  const period = /period\s*=\s*(\d+)/.exec(toml)[1];

  const front = await get("/", { "user-agent": "Mozilla/5.0", accept: "text/html" });
  assert.equal(front.status, 200, "tools.azlin.io /: status");
  assert.equal(front.headers.get("content-type"), "text/html; charset=utf-8", "tools.azlin.io /: content type");
  assert.equal(front.headers.get("x-content-type-options"), "nosniff", "tools.azlin.io /: nosniff");
  assert.match(front.headers.get("content-security-policy"), /^default-src 'none'/, "tools.azlin.io /: content security policy");
  assert.equal(front.headers.get("cache-control"), "public, max-age=300", "tools.azlin.io /: cache-control");
  assert.ok(front.headers.get("etag"), "tools.azlin.io /: etag");
  assert.equal(front.headers.get("set-cookie"), null, "tools.azlin.io /: a cookie");
  const page = await front.text();
  // The commands of the page are the ones that were run against the store: they must stand on the page word for word.
  const commands = [
    "azci tool replicate --to ./my-tools",
    "azci tool replicate --to ./my-tools azlin-verify",
    "AZCI_TOOLS=./my-tools azci tool ls",
    "AZCI_TOOLS=https://tools.example.org/v1 azci tool ls",
    "curl -fsS https://tools.azlin.io/v1/index.json",
  ];
  for (const command of commands) assert.ok(page.includes(`<pre>${command}</pre>`), `tools.azlin.io /: the command "${command}" is missing`);
  for (const text of [
    "GET /v1/index.json", "GET /v1/tools-list", "GET /v1/blobs/sha384-&lt;hex&gt;", "1 MiB", "read-only", "AZCI_TOOLS", "AZCI_MASTER_URL", "AZLIN_INSTALL_SOURCE", "SHA-384",
    "downloads a tool the first time a job or a command needs it", "waits as long as the host says",
    "Use your own tool store like this:", "takes every tool from that store",
  ]) {
    assert.ok(page.includes(text), `tools.azlin.io /: the page does not say "${text}"`);
  }
  assert.equal(period, "60", "wrangler.toml: the page says a minute");
  assert.ok(page.includes(`at most ${limit} requests a minute for each address`), "tools.azlin.io /: the rate limit of the page is not the one of wrangler.toml");
  assert.ok(!/cf-connecting-ip|request logs|observability|nothing (is|was) installed/i.test(page), "tools.azlin.io /: a sentence that must not be on the page");
  // The size of the whole store: every digest once, the bytes as the store keeps them (stored_size, else size), tools and artifacts together.
  const kept = new Map();
  for (const row of [...index.tools, ...index.tables.artifacts.rows]) kept.set(row.digest, Number(row.stored_size ?? row.size));
  const megabytes = Math.round([...kept.values()].reduce((a, b) => a + b, 0) / 1e6);
  assert.ok(page.includes(`The whole store is about ${megabytes} MB as the store keeps it.`), `tools.azlin.io /: the size of the whole store is not ${megabytes} MB`);
  for (const id of keyIds) assert.ok(page.includes(`<code>${id}</code>`), "tools.azlin.io /: the key id of the release is missing");
  assert.ok(!/<script/i.test(page) && !/\son[a-z]+\s*=/i.test(page) && !/javascript:/i.test(page), "tools.azlin.io /: a script or a handler");
  assert.ok(loadsNoFile(page), "tools.azlin.io /: the page loads something");
  assert.ok([...page.matchAll(/\b(?:href|src)="([^"]*)"/g)].every((m) => m[1].startsWith("/")), "tools.azlin.io /: a link to another site");

  // The list is the list of the index, row by row, sorted by name, version and platform.
  // A withdrawn tool keeps its row in the index and is not in the list; the page names it with the reason.
  const withdrawn = new Map(JSON.parse(readFileSync(new URL("../tools-withdrawn.json", import.meta.url), "utf8")).withdrawn.map((entry) => [entry.digest, entry.reason]));
  const gone = index.tools.filter((row) => withdrawn.has(row.digest));
  for (const row of gone) assert.ok(page.includes(`<li>${row.name} ${row.version}: `), `tools.azlin.io /: the page does not say that ${row.name} ${row.version} is withdrawn`);
  const replaced = new Set(JSON.parse(readFileSync(new URL("../tools-gone.json", import.meta.url), "utf8")).gone.map((entry) => entry.digest));
  const rows = index.tools.filter((row) => !withdrawn.has(row.digest) && !replaced.has(row.digest)).sort((a, b) => (a.name + "\0" + a.version + "\0" + (a.target || "-") < b.name + "\0" + b.version + "\0" + (b.target || "-") ? -1 : 1));
  const listed = page.slice(page.indexOf("<pre>\n", page.indexOf("<h2>The tools in the store</h2>")) + 6, page.lastIndexOf("</pre>")).trimEnd().split("\n");
  assert.equal(listed.length, rows.length, "tools.azlin.io /: the number of rows of the list");
  rows.forEach((row, i) => {
    const fields = listed[i].trim().split(/\s+/);
    assert.deepEqual(fields, [row.name, row.version, row.target || "-", String(row.size), row.digest], `tools.azlin.io /: row ${i}`);
  });
  assert.ok(page.includes(`${rows.length} tools.`), "tools.azlin.io /: the count of tools");
  assert.ok(page.includes(`holds ${index.tables.artifacts.rows.length} compiled artifacts`), "tools.azlin.io /: the count of artifacts");
  assert.ok(page.includes('<a href="/tools.txt">'), "tools.azlin.io /: no link to tools.txt");
  assert.ok(page.includes('<a href="/check">'), "tools.azlin.io /: no link to the CI file checker");

  // tools.txt: the same rows as text, one line each, after the comment lines.
  const text = await get("/tools.txt", { "user-agent": "curl/8.5.0" });
  assert.equal(text.status, 200, "tools.txt: status");
  assert.equal(text.headers.get("content-type"), "text/plain; charset=utf-8", "tools.txt: content type");
  assert.equal(text.headers.get("x-content-type-options"), "nosniff", "tools.txt: nosniff");
  const lines = (await text.text()).split("\n");
  assert.equal(lines.pop(), "", "tools.txt: the last line ends with a newline");
  const comments = lines.filter((line) => line.startsWith("#"));
  assert.ok(comments.length >= 3 && lines.slice(0, comments.length).every((line) => line.startsWith("#")), "tools.txt: comment lines come first");
  assert.ok(comments[0].includes(`${rows.length} tools`) && comments[0].includes(`${index.tables.artifacts.rows.length} compiled artifacts`), "tools.txt: the counts");
  assert.ok(comments.some((line) => line.includes(`(ETag ${etag})`)), "tools.txt: the tag of the list it was made from");
  const body = lines.slice(comments.length);
  assert.equal(body.length, rows.length, "tools.txt: one line per tool");
  body.forEach((line, i) => {
    const row = rows[i];
    assert.equal(line, [row.name, row.version, row.target || "-", row.size, row.digest].join(" "), `tools.txt: line ${i}`);
    assert.match(line.split(" ")[4], /^sha384:[0-9a-f]{96}$/, `tools.txt: the digest of line ${i}`);
  });

  // HEAD of the pages and read-only list endpoints: the headers and no body. Write methods answer 405.
  for (const path of ["/", "/tools.txt", "/v1/index.json", "/v1/tools-list", "/v1/tools-list.sig"]) {
    const answer = await get(path, {}, { method: "HEAD" });
    assert.ok(answer.status === 200 || (path.startsWith("/v1/tools-list") && answer.status === 404), `HEAD ${path}: status ${answer.status}`);
    assert.equal((await answer.arrayBuffer()).byteLength, 0, `HEAD ${path}: a body`);
  }
  assert.equal((await get("/v1/index.json", {}, { method: "POST", body: "<x>" })).status, 405, "POST /v1/index.json");
  assert.equal((await get("/", {}, { method: "POST", body: "<x>" })).status, 405, "POST /");

  // The store cannot be read: the page still has its text and says where the list would be; tools.txt says that it cannot be loaded.
  const saved = [...cache];
  cache.clear();
  const broken = { ...env, TOOL_STORE_URL: "http://127.0.0.1:1" };
  const failing = await worker.fetch(new Request("https://tools.azlin.io/"), broken, ctx);
  assert.equal(failing.status, 200, "unreadable store: the page status");
  assert.equal(failing.headers.get("cache-control"), "no-store", "unreadable store: the page is not cached");
  const soft = await failing.text();
  assert.ok(soft.includes("The list cannot be loaded right now") && soft.includes("GET /v1/index.json") && soft.includes("azci tool replicate --to ./my-tools") && !soft.includes("<pre>\n"), "unreadable store: the page");
  const noList = await worker.fetch(new Request("https://tools.azlin.io/tools.txt"), broken, ctx);
  assert.equal(noList.status, 503, "unreadable store: tools.txt status");
  assert.match(await noList.text(), /cannot be loaded right now/, "unreadable store: tools.txt text");
  cache.clear();
  for (const [key, value] of saved) cache.set(key, value);
  console.log(`store page: ok, ${rows.length} tools listed on / and in /tools.txt, HEAD, unreadable store`);
}

// The install source on the store host (GET /install/...): every check tool of install/check-tools.json comes back as the pin says,
// and for every program that has rows (<program>-install) the manifest of the highest serial, its signature, and the first bytes
// of each program file it names. Only the check tools are read whole: a program is up to 35 MB.
async function checkInstallFiles() {
  const { pins } = await import("./make-install-scripts.mjs");
  const digest = (data, algorithm) => createHash(algorithm).update(data).digest("hex");
  const whole = async (answer) => Buffer.from(await answer.arrayBuffer());
  for (const [platform, pin] of Object.entries(pins.tools)) {
    const answer = await get(`/install/azlin-verify-${platform}${platform.endsWith("-windows") ? ".exe" : ""}`);
    assert.equal(answer.status, 200, `azlin-verify-${platform}: status ${answer.status} (the store has no row of the pin?)`);
    const body = await whole(answer);
    assert.equal(body.length, pin.size, `azlin-verify-${platform}: size`);
    assert.equal(digest(body, "sha256"), pin.sha256, `azlin-verify-${platform}: sha256`);
    assert.equal(digest(body, "sha384"), pin.sha384, `azlin-verify-${platform}: sha384`);
  }
  // Names that are no file of the source.
  for (const path of ["/install/azlin-verify-x86_64-linux.exe", "/install/azlin-verify-nothing-linux", "/install/a/b/c", "/install/", "/install/AZCI/manifest"]) {
    assert.equal(await status(path), 404, `${path}: status`);
  }
  // The row of a file name: a processor level goes after the target, for an x86_64 platform only.
  const { rowTarget } = await import("./install-names.mjs");
  const names = [
    ["azci-x86_64-linux", "x86_64-unknown-linux-musl"],
    ["azci-x86_64-linux-x86-64-v2", "x86_64-unknown-linux-musl-x86-64-v2"],
    ["azci-x86_64-linux-x86-64-v4", "x86_64-unknown-linux-musl-x86-64-v4"],
    ["azci-x86_64-macos-x86-64-v3", "x86_64-apple-darwin-x86-64-v3"],
    ["azci-x86_64-windows-x86-64-v3.exe", "x86_64-pc-windows-gnu-x86-64-v3"],
    ["azci-aarch64-linux", "aarch64-unknown-linux-musl"],
    ["azci-aarch64-linux-x86-64-v2", null],
    ["azci-x86_64-linux-x86-64-v1", null],
    ["azci-x86_64-windows", null],
    ["azci-x86_64-linux.exe", null],
    ["other-x86_64-linux", null],
  ];
  for (const [name, want] of names) assert.equal(rowTarget("azci", name), want, `the row of ${name}`);
  for (const [name, want] of [
    ["stalwart-server-x86_64-linux", "server-x86_64-unknown-linux-musl"],
    ["stalwart-tool-aarch64-linux", "tool-aarch64-unknown-linux-musl"],
    ["stalwart-source", "source"],
    ["stalwart-source-x86-64-v2", null],
  ]) assert.equal(rowTarget("stalwart", name), want, `the row of ${name}`);
  assert.equal(rowTarget("azproxy", "azproxy-root-aarch64-linux"), "root-aarch64-unknown-linux-musl", "the row of the program for the orders of an owner");
  assert.equal(await status("/install/azci/azci-aarch64-linux-x86-64-v2"), 404, "a level on an arm64 name: status");
  const programs = new Set(index.tools.filter((row) => row.name.endsWith("-install")).map((row) => row.name.slice(0, -"-install".length)));
  for (const program of programs) {
    const serials = new Map();
    for (const row of index.tools.filter((r) => r.name === `${program}-install`)) {
      serials.set(row.version, (serials.get(row.version) ?? new Set()).add(row.target));
    }
    const whole2 = [...serials].filter(([, targets]) => targets.has("manifest") && targets.has("manifest.sig")).map(([serial]) => BigInt(serial));
    if (whole2.length === 0) continue;
    const highest = whole2.reduce((a, b) => (a > b ? a : b)).toString();
    const manifest = await get(`/install/${program}/manifest`);
    assert.equal(manifest.status, 200, `${program}/manifest: status`);
    const text = (await whole(manifest)).toString("utf8");
    const lines = text.split("\n");
    if (program === "stalwart") {
      // the list of the mail server has a form of its own (libs/workspace-core/src/stalwart_approved.rs): every file of it that is
      // in our store is the one the list names, and the source of our build is beside it
      assert.equal(lines[0], "azlin-mail-server 1", "stalwart/manifest: first line");
      const ours = lines.filter((l) => l.startsWith("file ")).flatMap((l) => l.split(" ").slice(5).filter((a) => a.startsWith("https://tools.azlin.io/")).map((address) => [new URL(address).pathname, l.split(" ")[3]]));
      for (const [path, sha256] of ours) assert.equal(digest(await whole(await get(path)), "sha256"), sha256, `${path}: sha256`);
      // the list can point to the downloads of the Stalwart project, to our own build, or to both; the licence (AGPL) asks for the source beside our own build
      if (ours.length > 0) assert.equal(await status("/install/stalwart/stalwart-source"), 200, "the source of our build is not there");
      assert.ok(lines.includes(`serial ${highest}`), `stalwart/manifest: the serial line is not the highest serial ${highest} of the rows`);
      const itsSignature = await get("/install/stalwart/manifest.sig");
      assert.equal(itsSignature.status, 200, "stalwart/manifest.sig: status");
      assert.ok((await whole(itsSignature)).length > 0, "stalwart/manifest.sig: empty");
      continue;
    }
    assert.ok(["azlin-install-manifest 1", "azlin-install-manifest 2"].includes(lines[0]), `${program}/manifest: first line`);
    // Format 2 has a processor level as the last word of each x86_64 file line and of no other; format 1 has none.
    const fileLines = lines.filter((l) => l.startsWith("file ")).map((l) => l.split(" "));
    assert.ok(fileLines.every((words) => (lines[0].endsWith(" 2") && words[1].startsWith("x86_64-") ? words.length === 6 && /^x86-64-v[2-9]$/.test(words[5]) : words.length === 5)), `${program}/manifest: the level words of the file lines`);
    assert.ok(text.endsWith("\n") && !text.includes("\r"), `${program}/manifest: line ends`);
    assert.ok(lines.includes(`serial ${highest}`), `${program}/manifest: the serial line is not the highest serial ${highest} of the rows`);
    const signature = await get(`/install/${program}/manifest.sig`);
    assert.equal(signature.status, 200, `${program}/manifest.sig: status`);
    assert.ok((await whole(signature)).length > 0, `${program}/manifest.sig: empty`);
    for (const line of lines.filter((l) => l.startsWith("file "))) {
      const [, , name] = line.split(" ");
      const before = new Set(cache.keys());
      const answer = await get(`/install/${program}/${name}`);
      assert.equal(answer.status, 200, `${program}/${name}: status`);
      const reader = answer.body.getReader();
      const first = await reader.read();
      assert.ok(first.value && first.value.length > 0, `${program}/${name}: no bytes`);
      // Cancel any newly cached tee branch too so Node 26 does not wait forever on reader.cancel().
      const cancels = [];
      for (const [k, v] of [...cache.entries()]) {
        if (!before.has(k) && k.startsWith("https://tools.azlin.io/__file/")) {
          cache.delete(k);
          cancels.push(v?.body?.cancel());
        }
      }
      await Promise.all([reader.cancel(), ...cancels]);
    }
    console.log(`install files: ${program}, serial ${highest}, manifest, signature and ${lines.filter((l) => l.startsWith("file ")).length} program file(s)`);
  }
  console.log(`install files: ok, ${Object.keys(pins.tools).length} check tool(s) as pinned`);
}

async function checkInstall(keyFile, testKey) {
  const { fill, hosts, pins, levels } = await import("./make-install-scripts.mjs");
  const NOTE = "this script holds a test key only; the release key is not made yet";
  const NOT_FOUND = "No page of this name.\n";
  const ONLY_GET = "Only GET is served here.\n";
  const agents = {
    curl: { "user-agent": "curl/8.5.0", accept: "*/*" },
    wget: { "user-agent": "Wget/1.21.4" },
    powershell: { "user-agent": "Mozilla/5.0 (Windows NT 10.0; Microsoft Windows 10.0.22631; en-US) WindowsPowerShell/5.1.22621.4391", accept: "*/*" },
    browser: {
      "user-agent": "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Safari/537.36",
      accept: "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
    },
  };
  const at = (host, path, headers = {}, init = {}) => worker.fetch(new Request(`https://${host}${path}`, { headers, ...init }), env, ctx);
  const bytes = async (answer) => Buffer.from(await answer.arrayBuffer());
  // A request whose Host header is not in the table. Not a Request: that class may drop the Host header.
  const askedFor = (host) => ({
    method: "GET",
    url: "https://ci.azlin.io/install.sh",
    headers: { get: (name) => ({ host, "user-agent": "curl/8.5.0" })[name.toLowerCase()] ?? null },
  });
  const key = readFileSync(keyFile, "utf8").trim();
  // The key id of azlin-crypto: SHA-384 of the suite number 0x0003 and the key bytes, the first 16 bytes. azlin_sign keygen prints it.
  const keyId = createHash("sha384").update(Buffer.from(`0003${key}`, "hex")).digest("hex").slice(0, 32);
  console.log(`install.sh: ${testKey ? "TEST key" : "release key"}, key id ${keyId}`);

  const texts = {};
  for (const [host, program] of Object.entries(hosts.hosts)) {
    const sh = fill("install.sh", program, keyFile, testKey);
    const ps1 = fill("install.ps1", program, keyFile, testKey);
    texts[host] = sh;
    for (const [what, text] of [["install.sh", sh], ["install.ps1", ps1]]) {
      // The line about the key is in the script once when the key is a test key, never when it is the release key.
      assert.equal(text.split(NOTE).length - 1, testKey ? 1 : 0, `${host} ${what}: the line "test key only" is ${testKey ? "missing" : "there"}`);
      assert.ok(text.includes(keyId), `${host} ${what}: the key id is not in the script`);
    }
    // Both scripts are plain text and the same bytes for every caller: no content negotiation, no Vary.
    for (const [what, path, text] of [["install.sh", "/install.sh", sh], ["install.ps1", "/install.ps1", ps1]]) {
      for (const agent of ["curl", "wget", "powershell", "browser"]) {
        const answer = await at(host, path, agents[agent]);
        assert.equal(answer.status, 200, `${host} ${what} ${agent}: status`);
        assert.equal(answer.headers.get("content-type"), "text/plain; charset=utf-8", `${host} ${what} ${agent}: content type`);
        assert.equal(answer.headers.get("cache-control"), "public, max-age=300", `${host} ${what} ${agent}: cache-control`);
        assert.equal(answer.headers.get("vary"), null, `${host} ${what} ${agent}: vary`);
        assert.equal(answer.headers.get("set-cookie"), null, `${host} ${what} ${agent}: a cookie`);
        assert.equal(answer.headers.get("x-content-type-options"), "nosniff", `${host} ${what} ${agent}: nosniff`);
        assert.ok((await bytes(answer)).equals(Buffer.from(text)), `${host} ${what} ${agent}: not what fill.sh makes`);
      }
    }

    // The front page: what the script does, the commands, the links to the scripts, what works today. Nothing of the request is in it,
    // it has no script, no handler and nothing from another site.
    const shown = await at(host, "/", agents.browser);
    assert.equal(shown.status, 200, `${host} /: status`);
    assert.equal(shown.headers.get("content-type"), "text/html; charset=utf-8", `${host} /: content type`);
    assert.equal(shown.headers.get("x-content-type-options"), "nosniff", `${host} /: nosniff`);
    assert.match(shown.headers.get("content-security-policy"), /^default-src 'none'/, `${host} /: content security policy`);
    assert.equal(shown.headers.get("vary"), null, `${host} /: vary`);
    const page = (await bytes(shown)).toString();
    assert.ok(page.includes(`<pre>curl -fsSL https://${host}/install.sh | bash</pre>`), `${host}: the page shows no curl command`);
    assert.ok(page.includes(`<pre>irm https://${host}/install.ps1 | iex</pre>`), `${host}: the page shows no PowerShell command`);
    assert.ok(page.includes('href="/install.sh"') && page.includes('href="/install.ps1"'), `${host}: the page does not link the scripts`);
    assert.ok(page.includes(`<code>${keyId}</code>`) && page.includes(`Install ${program}`), `${host}: the page has no key id or program`);
    // The processor levels come from BASELINES of libs/azci/src/artifact.rs (make-baselines.mjs), the lowest first.
    const named = levels().map((level) => `<code>${level}</code>`).join(", ");
    assert.ok(page.includes(`<h2>Processor levels</h2>`) && page.includes(`one file for each processor level: ${named}.`), `${host}: the page does not name the processor levels`);
    assert.ok(!/<script/i.test(page) && !/\son[a-z]+\s*=/i.test(page) && !/javascript:/i.test(page), `${host}: the page has a script or a handler`);
    assert.ok(loadsNoFile(page), `${host}: the page loads something`);
    // The one link to another site is the CI file checker on the tools host, on the page of azci (it answers on the tools host only).
    const checker = new URL("/check", hosts.tools_source).href;
    const links = [...page.matchAll(/\b(?:href|src)="([^"]*)"/g)].map((m) => m[1]);
    assert.ok(links.every((link) => link.startsWith("/") || link === checker), `${host}: the page links another site`);
    assert.equal(links.includes(checker), program === "azci", `${host}: the link to the CI file checker is ${program === "azci" ? "missing" : "there"}`);
    if (program === "azci") assert.ok(page.includes(`<a href="${checker}">Check a CI file: paste a workflow file and see which jobs azci can run.</a>`), `${host}: the sentence of the checker link`);
    assert.equal((await at(host, "/check", agents.browser)).status, 404, `${host} /check: the checker answers on the tools host only`);
    assert.ok(!page.includes(key) && !page.includes("PUBLIC_KEY"), `${host}: the page holds the key or the script`);
    // the footer of the shared page shell lists the hosts of AzCI with what each installs, so it is left out here
    const withoutFooter = page.replace(/<footer>[\s\S]*<\/footer>/, "");
    for (const other of Object.values(hosts.hosts).filter((name) => name !== program)) {
      assert.ok(!withoutFooter.includes(other), `${host}: the page names ${other}, the program of another host`);
    }
    // The page lists the platforms that work: those with a build, or, while there is none, those with a check tool.
    const listedIds = hosts.builds[program].length === 0 ? Object.keys(pins.tools) : hosts.builds[program].filter((id) => Object.hasOwn(pins.tools, id));
    if (hosts.builds[program].length === 0) assert.ok(page.includes("The check tool of the script runs on these platforms:"), `${host}: the sentence of the check tool list`);
    for (const id of ["x86_64-linux", "aarch64-linux", "x86_64-macos", "aarch64-macos", "x86_64-windows", "aarch64-windows"]) {
      assert.equal(page.split(`<code>${id}</code>`).length - 1, listedIds.includes(id) ? 1 : 0, `${host}: the page names ${id} in the wrong number`);
    }
    const other = await at(host, "/?q=%3Cx%3E", { ...agents.curl, "user-agent": "<x>" });
    assert.ok((await bytes(other)).equals(Buffer.from(page)), `${host}: the page changes with the request`);
    const header = await at(host, "/", agents.browser, { method: "HEAD" });
    assert.equal(header.status, 200, `${host} HEAD /: status`);
    assert.equal(header.headers.get("content-type"), "text/html; charset=utf-8", `${host} HEAD /: content type`);
    assert.equal((await bytes(header)).length, 0, `${host} HEAD /: a body`);
  }
  assert.notEqual(texts["ci.azlin.io"], texts["proxy.azlin.io"], "the two hosts have the same script");

  // The served script, run: it says which key it holds in its first line, and stops at a platform without a check tool, before any network.
  // A platform with a check tool would go to the network: that one is checked with the files of the store below.
  const unpinned = ["x86_64-linux", "aarch64-linux", "x86_64-macos", "aarch64-macos"].find((platform) => !Object.hasOwn(pins.tools, platform));
  const folder = mkdtempSync(join(tmpdir(), "install-run-"));
  try {
    const file = join(folder, "install.sh");
    writeFileSync(file, Buffer.from(await bytes(await at("ci.azlin.io", "/install.sh", agents.curl))));
    if (unpinned) {
      const run = spawnSync("bash", [file], { cwd: folder, env: { PATH: process.env.PATH, AZLIN_INSTALL_PLATFORM: unpinned }, encoding: "utf8" });
      assert.equal(run.status, 2, `the served script: exit ${run.status}: ${run.stdout} ${run.stderr}`);
      assert.equal(
        run.stdout.split("\n")[0],
        testKey ? `azlin install: ${NOTE} (key id ${keyId})` : `azlin install: release key id ${keyId}`,
        "the first line of the served script",
      );
      assert.ok(run.stderr.includes(`there is no signed install for ${unpinned}`), `the served script stopped for another reason: ${run.stderr}`);
    }
  } finally {
    rmSync(folder, { recursive: true, force: true });
  }

  // Only /install.sh on an install host; only GET; only a host of the table. Every one-line answer is not cached and echoes nothing.
  const one = async (answer, status, text, what) => {
    assert.equal(answer.status, status, `${what}: status`);
    assert.equal(await answer.text(), text, `${what}: body`);
    assert.equal(answer.headers.get("cache-control"), "no-store", `${what}: cache-control`);
  };
  for (const path of ["/v1/index.json", "/install.sh/", "/install.ps1/", "/install/azci/manifest", "/install/azlin-verify-x86_64-linux"]) await one(await at("ci.azlin.io", path, agents.curl), 404, NOT_FOUND, `ci.azlin.io${path}`);
  for (const host of ["tools.azlin.io", "example.org", "ci.azlin.io.example.org", "azlin.io"]) {
    await one(await at(host, "/install.sh", agents.curl), 404, NOT_FOUND, `${host}/install.sh`);
  }
  await one(await at("tools.azlin.io", "/install.ps1", agents.curl), 404, NOT_FOUND, "tools.azlin.io/install.ps1");
  await one(await at("ci.azlin.io", "/", agents.curl, { method: "POST", body: "<x>" }), 405, ONLY_GET, "POST /");
  await one(await worker.fetch(askedFor("<x>"), env, ctx), 404, NOT_FOUND, "Host <x>");
  await one(await worker.fetch(askedFor("<script>alert(1)</script>.azlin.io"), env, ctx), 404, NOT_FOUND, "Host with a script");
  const loud = await worker.fetch(askedFor("CI.AZLIN.IO:443"), env, ctx);
  assert.equal(loud.status, 200, "the host in capitals with the port of https");
  assert.ok((await bytes(loud)).equals(Buffer.from(texts["ci.azlin.io"])), "the host in capitals gets the script of its host");
  for (const method of ["POST", "PUT", "DELETE", "HEAD"]) {
    const body = method === "POST" || method === "PUT" ? "<x>" : undefined;
    const answer = await at("ci.azlin.io", "/install.sh", agents.curl, { method, body });
    await one(answer, 405, ONLY_GET, `${method} /install.sh`);
    assert.equal(answer.headers.get("allow"), "GET", `${method}: allow`);
  }
  console.log(`install.sh: ok, ${Object.keys(hosts.hosts).join(", ")}; each answer is what fill.sh makes`);
}
