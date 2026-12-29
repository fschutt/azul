// Tests the shared page shell (site.mjs) as the four hosts use it: the pages that the Workers really send, and how a browser lays
// them out.
//
//   node libs/azci-site/test.mjs
//
// The Workers are copied into a folder below target/ with a made-up key for the install scripts (the file of the repository stays
// empty) and run in Node against a made-up database that this script answers itself: no network, no token, no store. Then each
// page is opened in headless Chrome at 360 px and at 1200 px: the page must not scroll sideways, and a screenshot of each goes to
// target/azci-site-shots. Chrome is found by CHROME, then by its usual places; AZCI_SITE_LAYOUT=skip leaves the browser part out.

import assert from "node:assert/strict";
import { checkAllowed, negations } from "./negation.mjs";
import { execFile, spawnSync } from "node:child_process";
import { cpSync, existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const libs = join(here, "..");
const root = join(libs, "..");
const folder = join(root, "target", `azci-site-test-${process.pid}`);
const shots = join(root, "target", "azci-site-shots");
rmSync(folder, { recursive: true, force: true });
mkdirSync(shots, { recursive: true });

// The Workers, with what they import, in a copy of their own tree.
for (const [from, to] of [
  ["azci-tools/worker", "azci-tools/worker"],
  ["azci-tools/install", "azci-tools/install"],
  ["azci-tools/tools-withdrawn.json", "azci-tools/tools-withdrawn.json"],
  ["azci-tools/tools-gone.json", "azci-tools/tools-gone.json"],
  ["azci-cache/worker", "azci-cache/worker"],
  ["azci-site", "azci-site"],
  ["azci/src/artifact.rs", "azci/src/artifact.rs"],
]) {
  mkdirSync(dirname(join(folder, "libs", to)), { recursive: true });
  cpSync(join(libs, from), join(folder, "libs", to), { recursive: true });
}
const tools = join(folder, "libs", "azci-tools", "worker");
const keyFile = join(folder, "test-key.hex");
writeFileSync(keyFile, `${"0123456789abcdef".repeat(328)}\n`);
const made = spawnSync("node", ["make-install-scripts.mjs", keyFile, "--test-key"], { cwd: tools, encoding: "utf8" });
assert.equal(made.status, 0, `make-install-scripts.mjs: ${made.stderr}`);

// The database: a Turso pipeline that answers the few queries the pages make.
const hex = (n, c) => c.repeat(96).slice(0, 96).replace(/^./, String(n % 10));
const toolRows = Array.from({ length: 40 }, (_, i) => ({
  name: i % 5 === 0 ? "a-tool-with-a-long-name-for-the-narrow-screens" : `tool-${i}`,
  version: `1.${i}.0-patched.${i}`,
  target: i % 2 ? "x86_64-linux" : "aarch64-macos",
  size: 1000 + i * 1234567,
  stored_size: 900 + i * 1000000,
  digest: `sha384:${hex(i, "ab")}`,
  encoding: "zstd",
  chunks: 3,
}));
const crateRows = Array.from({ length: 20 }, (_, i) => ({ crate: i === 3 ? "a-crate-with-a-rather-long-name-for-a-narrow-screen-to-hold" : `crate-${i}`, entries: 100 - i, slowest_ms: 1000 * i + 500 }));
const cell = (v) => (v === null ? { type: "null" } : typeof v === "number" ? { type: "integer", value: String(v) } : { type: "text", value: String(v) });
const answer = (rows) => {
  const cols = rows.length ? Object.keys(rows[0]).map((name) => ({ name })) : [];
  return { cols, rows: rows.map((row) => cols.map((c) => cell(row[c.name]))) };
};
const rowsFor = (sql) => {
  if (/FROM tools ORDER BY/.test(sql)) return toolRows;
  if (/FROM artifacts ORDER BY/.test(sql)) return Array.from({ length: 7 }, (_, i) => ({ module: `m${i}`, digest: `sha384:${hex(i, "cd")}`, size: 10, stored_size: 9 }));
  if (/COUNT\(\*\) FROM entries/.test(sql)) return [{ entries: 1234, blobs: 5678, blob_bytes: 123456789, blob_plain_bytes: 456789012, evictions: 3, cutoff: "12", quorum: "1", epoch: "4", pool_serial: 9 }];
  if (/GROUP BY crate/.test(sql)) return crateRows;
  if (/FROM settings/.test(sql)) return [{ name: "used_bytes", value: "910" }, { name: "max_bytes", value: "1000" }];
  return [];
};
// A pipeline request holds several statements (the Workers send the statements of one page in one request): each gets its own answer.
globalThis.fetch = async (url, init) => {
  const { requests } = JSON.parse(init.body);
  const results = requests.map((one) => ({ type: "ok", response: one.type === "execute" ? { type: "execute", result: answer(rowsFor(one.stmt.sql)) } : { type: one.type } }));
  return new Response(JSON.stringify({ results }), { headers: { "content-type": "application/json" } });
};
const store = new Map();
globalThis.caches = { default: { match: async (key) => store.get(key.url)?.clone(), put: async (key, response) => void store.set(key.url, response) } };
const ctx = { waitUntil: () => {} };
const limiter = { limit: async () => ({ success: true }) };
const toolsWorker = (await import(pathToFileURL(join(tools, "worker.mjs")))).default;
const cacheWorker = (await import(pathToFileURL(join(folder, "libs", "azci-cache", "worker", "worker.mjs")))).default;
const toolsEnv = { TOOL_STORE_URL: "https://store.invalid", TOOL_STORE_TOKEN: "x", LIMITER: limiter };
const cacheEnv = { TURSO_READ_URL: "https://cache-db.invalid", TURSO_READ_TOKEN: "x", CACHE_STORE_MAX_BYTES: "", LIMITER: limiter, INDEX_LIMITER: limiter };

// The sentences of the pages that report a state of the request or of the data, with the reason each is allowed.
const ALLOWED = {
  "needs a tool the store does not have": "the name of a verdict, which azci check prints for a job in the same words",
  "cannot be told from the file alone": "the name of a verdict, which azci check prints for a job in the same words",
};

// The pages of the four hosts, and the page of the CI file checker.
const pages = [
  { name: "tools", host: "tools.azlin.io", path: "/", worker: toolsWorker, env: toolsEnv },
  { name: "ci", host: "ci.azlin.io", path: "/", worker: toolsWorker, env: toolsEnv },
  { name: "proxy", host: "proxy.azlin.io", path: "/", worker: toolsWorker, env: toolsEnv },
  { name: "cache", host: "cache.azlin.io", path: "/", worker: cacheWorker, env: cacheEnv },
  { name: "check", host: "tools.azlin.io", path: "/check", worker: toolsWorker, env: toolsEnv },
];
for (const page of pages) {
  const response = await page.worker.fetch(new Request(`https://${page.host}${page.path}`), page.env, ctx);
  assert.equal(response.status, 200, `${page.name}: status`);
  assert.equal(response.headers.get("content-type"), "text/html; charset=utf-8", `${page.name}: content type`);
  assert.match(response.headers.get("content-security-policy") ?? "", /style-src 'unsafe-inline'/, `${page.name}: the policy lets the one style block work`);
  page.csp = response.headers.get("content-security-policy");
  page.html = await response.text();
}

// What the pages have in common, and what each one keeps of its own.
const styleOf = (html) => /<style>([\s\S]*?)<\/style>/.exec(html)?.[1];
const shared = styleOf(pages[0].html);
for (const page of pages) {
  const { html, name, host } = page;
  assert.equal((html.match(/<style\b/g) ?? []).length, 1, `${name}: one style block`);
  assert.ok(styleOf(html).startsWith(shared.slice(0, shared.length)), `${name}: the shared rules come first and are the same`);
  if (name !== "check") assert.equal(styleOf(html), shared, `${name}: the same style as the other pages`);
  assert.ok(!/<(link|img|iframe|object|embed|form)\b/i.test(html) && !/url\(|@import/i.test(html), `${name}: loads no other file`);
  const scripts = [...html.matchAll(/<script\b[^>]*>/g)].map((m) => m[0]);
  assert.deepEqual(scripts, name === "check" ? ['<script type="module" src="/check.js">'] : [], `${name}: scripts`);
  assert.ok(new RegExp(`<header>\\s*<a class="host" href="/">${host}</a>`).test(html), `${name}: the header names the host`);
  assert.equal((html.match(/<h1>/g) ?? []).length, 1, `${name}: one h1`);
  assert.ok(/<footer>\s*<p>Privacy: [^<]+<\/p>\s*<p>The hosts of AzCI: /.test(html), `${name}: the footer has the privacy sentence and the hosts`);
  assert.ok(html.includes("<strong>" + host + "</strong>"), `${name}: the footer marks its own host`);
  assert.ok(/<meta name="viewport" content="width=device-width, initial-scale=1">/.test(html), `${name}: viewport`);
  assert.ok(html.isWellFormed(), `${name}: text`);
  assert.ok(![...html.matchAll(/\b(?:href|src)="([^"]*)"/g)].some((m) => /^https?:/.test(m[1]) && !m[1].startsWith("https://tools.azlin.io/check")), `${name}: no link to another site`);
}
assert.ok(pages[0].html.includes("<pre>\n") && pages[0].html.includes("<h2>The tools in the store</h2>"), "tools: the list is there");
assert.ok(pages[1].html.includes("Install azci") && pages[2].html.includes("Install azproxy"), "the install pages name their programs");
assert.ok(pages[3].html.includes("Database in use: 91 percent"), "cache: its own content");
console.log(`ok: ${pages.length} pages have one style, the same header and footer, no script but the checker's own`);

// The text says what the hosts do. A sentence with a negation is allowed only by name, with the reason.
const plainList = await toolsWorker.fetch(new Request("https://tools.azlin.io/tools.txt"), toolsEnv, ctx);
const texts = Object.fromEntries(pages.filter((page) => page.name !== "cache").map((page) => [page.name, page.html]));
texts["tools.txt"] = (await plainList.text()).split("\n").filter((line) => line.startsWith("#")).map((line) => line.replace(/^#\s*/, "")).join("\n");
checkAllowed(texts, ALLOWED);
const said = negations(texts, ALLOWED);
assert.deepEqual(said, [], `sentences that say what a host does not do:\n${said.join("\n")}`);
console.log(`ok: no page of tools, ci, proxy or the checker says what a host does not do (${Object.keys(ALLOWED).length} allowed sentences)`);

// The layout, in a browser.
if (process.env.AZCI_SITE_LAYOUT === "skip") {
  console.log("layout: skipped (AZCI_SITE_LAYOUT=skip)");
  rmSync(folder, { recursive: true, force: true });
  process.exit(0);
}
const chrome = [process.env.CHROME, "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome", "/usr/bin/google-chrome", "/usr/bin/chromium", "/usr/bin/chromium-browser"].find((p) => p && existsSync(p));
assert.ok(chrome, "no Chrome found: set CHROME to its program, or AZCI_SITE_LAYOUT=skip to leave the layout out");

const widths = [360, 1200];
const server = createServer((request, response) => {
  const url = new URL(request.url, "http://127.0.0.1");
  const [, kind, name] = url.pathname.split("/");
  const page = pages.find((p) => p.name === name);
  if (kind === "page" && page) {
    // with its own policy, for the screenshot; the frame of the measure needs none
    const headers = { "content-type": "text/html; charset=utf-8" };
    if (url.searchParams.get("policy") === "real") headers["content-security-policy"] = page.csp;
    response.writeHead(200, headers).end(page.html);
  } else if (kind === "harness" && page) {
    const w = Number(url.searchParams.get("w"));
    response.writeHead(200, { "content-type": "text/html; charset=utf-8" }).end(
      `<!doctype html><body style="margin:0"><iframe id="f" src="/page/${name}" style="width:${w}px;height:900px;border:0;display:block"></iframe>` +
        `<script>f.addEventListener("load",()=>{const d=f.contentDocument;document.title=JSON.stringify({cw:d.documentElement.clientWidth,sw:d.documentElement.scrollWidth,bw:d.body.scrollWidth,h:d.documentElement.scrollHeight})})</script>`,
    );
  } else {
    response.writeHead(404).end("no");
  }
});
await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
const base = `http://127.0.0.1:${server.address().port}`;
const profile = join(folder, "chrome-profile");
// The server is in this process, so the browser runs beside it and not under spawnSync, which would stop the server.
const run = (args) =>
  new Promise((resolve) =>
    execFile(chrome, ["--headless=new", "--disable-gpu", "--no-first-run", `--user-data-dir=${profile}`, ...args], { encoding: "utf8", timeout: 60000, maxBuffer: 1 << 26 }, (error, stdout, stderr) => resolve({ stdout, stderr })),
  );

for (const page of pages) {
  for (const w of widths) {
    const dom = await run(["--virtual-time-budget=3000", "--dump-dom", `${base}/harness/${page.name}?w=${w}`]);
    const title = /<title>([\s\S]*?)<\/title>/.exec(dom.stdout)?.[1]?.replace(/&quot;/g, '"').replace(/&amp;/g, "&");
    assert.ok(title, `${page.name} at ${w}: the browser gave no measure: ${dom.stderr.slice(0, 300)}`);
    const m = JSON.parse(title);
    assert.ok(m.sw <= m.cw && m.bw <= m.cw, `${page.name} at ${w} px scrolls sideways: client ${m.cw}, scroll ${m.sw}, body ${m.bw}`);
    const file = join(shots, `${page.name}-${w}.png`);
    rmSync(file, { force: true });
    await run([`--screenshot=${file}`, `--window-size=${w},${Math.min(m.h + 20, 3000)}`, `${base}/page/${page.name}?policy=real`]);
    assert.ok(existsSync(file), `${page.name} at ${w}: no screenshot`);
    console.log(`layout ${page.name} at ${w} px: width ${m.cw}, no sideways scroll, ${m.h} px high; ${file}`);
  }
}
server.close();
rmSync(folder, { recursive: true, force: true });
console.log("ok: every page fits 360 px and 1200 px");
