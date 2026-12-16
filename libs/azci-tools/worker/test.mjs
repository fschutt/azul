// Runs the Worker in Node against the real tool store, which it only reads.
//
//   TOOL_STORE_URL=... TOOL_STORE_TOKEN=... node test.mjs
//
// Without a real store: make a store file with upload.py (AZCI_SQLITE=<file>), start `python3 fake-turso.py <file>`
// and give its URL as TOOL_STORE_URL (any token).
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

allowed = false;
assert.equal(await status("/v1/index.json"), 429);

console.log(`ok: ${index.tools.length} tool(s), ${artifactRows.length} artifact(s); encodings ${[...pick.keys()].join(", ")}; each matches its digest`);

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
    assert.equal(lines[0], "azlin-install-manifest 1", `${program}/manifest: first line`);
    assert.ok(text.endsWith("\n") && !text.includes("\r"), `${program}/manifest: line ends`);
    assert.ok(lines.includes(`serial ${highest}`), `${program}/manifest: the serial line is not the highest serial ${highest} of the rows`);
    const signature = await get(`/install/${program}/manifest.sig`);
    assert.equal(signature.status, 200, `${program}/manifest.sig: status`);
    assert.ok((await whole(signature)).length > 0, `${program}/manifest.sig: empty`);
    for (const line of lines.filter((l) => l.startsWith("file "))) {
      const [, , name] = line.split(" ");
      const answer = await get(`/install/${program}/${name}`);
      assert.equal(answer.status, 200, `${program}/${name}: status`);
      const reader = answer.body.getReader();
      const first = await reader.read();
      assert.ok(first.value && first.value.length > 0, `${program}/${name}: no bytes`);
      await reader.cancel();
    }
    console.log(`install files: ${program}, serial ${highest}, manifest, signature and ${lines.filter((l) => l.startsWith("file ")).length} program file(s)`);
  }
  console.log(`install files: ok, ${Object.keys(pins.tools).length} check tool(s) as pinned`);
}

async function checkInstall(keyFile, testKey) {
  const { fill, hosts, pins } = await import("./make-install-scripts.mjs");
  const NOTE = "this script holds a test key only; the release key is not made yet";
  const NOTHING = "There is nothing here.\n";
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
    assert.ok(!/<script/i.test(page) && !/\son[a-z]+\s*=/i.test(page) && !/javascript:/i.test(page), `${host}: the page has a script or a handler`);
    assert.ok(!/<(link|img|iframe|object|embed|form|style)\b/i.test(page) && !/url\(/i.test(page), `${host}: the page loads something`);
    assert.ok([...page.matchAll(/\b(?:href|src)="([^"]*)"/g)].every((m) => m[1].startsWith("/")), `${host}: the page links another site`);
    assert.ok(!page.includes(key) && !page.includes("PUBLIC_KEY"), `${host}: the page holds the key or the script`);
    for (const other of Object.values(hosts.hosts).filter((name) => name !== program)) {
      assert.ok(!page.includes(other), `${host}: the page names ${other}, the program of another host`);
    }
    if (hosts.builds[program].length === 0) {
      assert.ok(page.includes(`There is no signed ${program} build yet`), `${host}: the page does not say that there is no build`);
      for (const id of ["x86_64-linux", "aarch64-linux", "x86_64-macos", "aarch64-macos", "x86_64-windows", "aarch64-windows"]) {
        assert.equal(page.split(`<code>${id}</code>`).length - 1, 1, `${host}: the page names ${id} not once`);
        const listed = page.slice(page.lastIndexOf("<p>", page.indexOf(`<code>${id}</code>`)));
        assert.ok(listed.includes(Object.hasOwn(pins.tools, id) ? "cannot download it" : "no signed install"), `${host}: ${id} is in the wrong list`);
      }
    } else {
      // Every platform is named once, in the list that says what it does today.
      for (const id of ["x86_64-linux", "aarch64-linux", "x86_64-macos", "aarch64-macos", "x86_64-windows", "aarch64-windows"]) {
        assert.equal(page.split(`<code>${id}</code>`).length - 1, 1, `${host}: the page names ${id} not once`);
        const listed = page.slice(page.lastIndexOf("<p>", page.indexOf(`<code>${id}</code>`)));
        const says = !Object.hasOwn(pins.tools, id) ? "no signed install" : hosts.builds[program].includes(id) ? "install" : "no build of";
        assert.ok(listed.startsWith(`<p>`) && listed.includes(says), `${host}: ${id} is in the wrong list`);
      }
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
  for (const path of ["/v1/index.json", "/install.sh/", "/install.ps1/", "/install/azci/manifest", "/install/azlin-verify-x86_64-linux"]) await one(await at("ci.azlin.io", path, agents.curl), 404, NOTHING, `ci.azlin.io${path}`);
  for (const host of ["tools.azlin.io", "example.org", "ci.azlin.io.example.org", "azlin.io"]) {
    await one(await at(host, "/install.sh", agents.curl), 404, NOTHING, `${host}/install.sh`);
  }
  await one(await at("tools.azlin.io", "/", agents.browser), 404, NOTHING, "tools.azlin.io/");
  await one(await at("tools.azlin.io", "/install.ps1", agents.curl), 404, NOTHING, "tools.azlin.io/install.ps1");
  await one(await at("ci.azlin.io", "/", agents.curl, { method: "POST", body: "<x>" }), 405, ONLY_GET, "POST /");
  await one(await worker.fetch(askedFor("<x>"), env, ctx), 404, NOTHING, "Host <x>");
  await one(await worker.fetch(askedFor("<script>alert(1)</script>.azlin.io"), env, ctx), 404, NOTHING, "Host with a script");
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
