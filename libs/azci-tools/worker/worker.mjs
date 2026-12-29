// https://tools.azlin.io, the tool store of AzCI.
//
//   GET /v1/index.json           every tool and every artifact in the store (ETag)
//   GET /v1/blobs/sha384-<hex>   the stored bytes of one object, up to 1 MiB for each Range request
//   GET /v1/tools-list           the signed list of the tools and compiled modules of the store (text), of the highest serial that has a text
//   GET /v1/tools-list.sig         and a signature: rows (azlin-tools-list, <serial>, list) and (azlin-tools-list, <serial>, list.sig)
//
// These are the paths of a tool store in a folder. The database behind them can be
// swapped for something else without a new AzCI.
//
// A blob is named by the sha384 of its PLAIN bytes (a tool or an artifact). What the
// Worker sends is the stored form: the row says "identity" (the bytes as they are), "zstd"
// (one zstd frame) or "azc1" (the AZC1 container of libs/compress), and Content-Range counts
// the stored bytes. The client decodes and checks the plain digest. The chunk rows of an
// identity blob are keyed by the digest, the chunk rows of a packed blob by "<encoding>:<digest>",
// so that repacking a row is one UPDATE of the row after the new chunks are in.
// Run `upload.py --migrate` on the store before this Worker reads it: it needs the columns
// encoding and stored_size and the table artifacts.
//
//   GET /                        the front page of the store: why a computer connects here, what this host does, how to
//                                check it, and the list of the tools
//   GET /tools.txt               the same list as plain text, one line per tool
//   GET /check                   a page that tells which jobs of a CI file azci can run: the file is read in the page, never sent
//   GET /check.js                the one script of that page (check.mjs, made from the Rust side of `azci check`)
//
// The same Worker answers on the install hosts of install/hosts.json (ci.azlin.io, proxy.azlin.io):
//
//   GET /                        the front page of the host: what the script does, the commands, what works today
//   GET /install.sh              the install script of the program of that host, as plain text, whoever asks
//   GET /install.ps1             install.ps1 of the program of that host, as plain text, whoever asks
//
// What the scripts fetch comes from the store host (tools.azlin.io), from rows of the tools table:
//
//   GET /install/azlin-verify-<platform>[.exe]   the check tool of that platform: the row whose sha384 is
//                                                the pin of install/check-tools.json
//   GET /install/<program>/manifest              the signed manifest of the highest serial that has a manifest
//   GET /install/<program>/manifest.sig            and a signature: rows (<program>-install, <serial>, manifest)
//                                                and (<program>-install, <serial>, manifest.sig)
//   GET /install/<program>/<program>-<platform>[-<level>][.exe]   the program: row (<program>, <serial>, <target>) of that serial;
//                                                the target of a file with a processor level (x86-64-v2, ...) ends with -<level>
//
// Only rows that are stored as they are (identity) are sent, whole: a customer has curl and a hash tool,
// nothing that unpacks. The Worker checks no signature; the script does, with the key it holds.
//
// The scripts are code of this Worker: make-install-scripts.mjs fills them with fill.sh before the
// deploy (hosts.json, the release key) and writes install-scripts.json. The store is not read for them.
// The program comes from that table by the host, never from what the request says. Everything else on
// an install host is 404.
//
// What each route keeps, so that the browser, the edge of Cloudflare and azci do not ask the store for a thing they hold:
//
//   Pages and scripts (/, /check, /check.js, /install.sh, /install.ps1): the same bytes for every caller. Each answer carries an
//     etag (the SHA-256 of its bytes), and a request that sends it back gets 304. public, max-age=300 (tools.txt: 60).
//   /v1/index.json: ONE copy of the list, read in one request to the store, kept in the cache of the Worker for a minute (LIST_SECONDS),
//     etag, 304. The page, tools.txt and the encoding of each digest are made from that copy and kept under its tag, so they are
//     always of the list that /v1/index.json answers in that minute.
//   /v1/blobs/sha384-<hex>: a part of a stored object. The copy is kept by URL, range and ENCODING (the encoding of a digest comes
//     from the list of the minute, so a row that was repacked is never answered from the copy of its old form), for a year.
//     etag = the key of the chunks, 304 also for a Range request, accept-ranges: bytes.
//   /v1/tools-list and /v1/tools-list.sig: ONE pair entry for a minute (INSTALL_SECONDS), read in 2 statements (the rows, then the chunks of both),
//     etag = the digest, 304 from the pair that is kept, x-azci-serial = the serial of the pair.
//   /install/<program>/manifest, manifest.sig and the program files: ONE pair entry for each program for a minute (INSTALL_SECONDS): the
//     row of the highest serial that has a manifest and a signature, both in bytes, and the rows of the files of that serial. The three
//     routes answer from that entry, so a reader gets a manifest, a signature and a program of one serial within a minute. The bytes of a
//     program file and of a check tool are kept by digest for a year when they are at most MOST_KEPT_BYTES (a larger file streams every
//     time). etag = the digest, 304 without a read of the store.
//
// Every answer carries `server-timing: db;dur=N` (the milliseconds the Worker waited for the store) and `x-azci-queries: N` (the statements
// it sent; a streamed file counts the chunk statements the stream will send), 0 and 0 for an answer from the edge.
// A 404, 405, 429, 502 or 503 and the page of an unreadable store are not kept (cache-control: no-store).

import { Buffer } from "node:buffer";
import scripts from "./install-scripts.json" with { type: "json" };
import pins from "../install/check-tools.json" with { type: "json" };
import hosts from "../install/hosts.json" with { type: "json" };
import record from "../tools-withdrawn.json" with { type: "json" };
import leftOff from "../tools-gone.json" with { type: "json" };
import checkScript from "./check-script.json" with { type: "json" };
import { checkPage } from "./check-page.mjs";
import { rowTarget } from "./install-names.mjs";
import { PAGE_CSP, shell } from "../../azci-site/site.mjs";

const MOST_BYTES = 1024 * 1024;
const BLOB = /^\/v1\/blobs\/sha384-([0-9a-f]{96})$/;
const CHECK_TOOL = /^\/install\/azlin-verify-([a-z0-9_]+-[a-z]+)(\.exe)?$/;
const PROGRAM_FILE = /^\/install\/([a-z0-9-]{1,40})\/([A-Za-z0-9._-]{1,80})$/;
// Chunk rows (512 KiB each) read with one request to the database. Cloudflare ends a Worker's answer after 50 requests, and the file is cut
// there without an error: with 8 rows a file may have 190 MB (the engine of the app runner has 135 MB, azci 113 MB).
const CHUNKS_PER_QUERY = 8;
// How long the Worker keeps the list of the store, and what is made from it (the page, tools.txt, the encoding of each digest).
const LIST_SECONDS = 60;
// How long the Worker keeps the pair of a program (manifest, signature, the rows of its files). A visitor keeps each file for as long.
const INSTALL_SECONDS = 60;
// How long a visitor keeps a page, a script and the check tool.
const PAGE_SECONDS = 300;
const TOOLS_TXT_SECONDS = 60;
const CHECK_TOOL_SECONDS = 3600;
const YEAR_SECONDS = 31536000;
// The most bytes of one file that the Worker puts in the cache of the edge by digest. A larger file streams from the store every time.
const MOST_KEPT_BYTES = 64 * 1024 * 1024;
const FOR_A_YEAR = `public, max-age=${YEAR_SECONDS}, immutable`;
// The rows of the signed list of tools and modules: name, and the targets of the text and of its signature.
const TOOLS_LIST = "azlin-tools-list";
// The programs that have a signed install (install/hosts.json). The path of a request names one of them or is 404 with no read of the store.
// The mail server that AzWorkspace installs has a signed list and files here, and no install script (libs/azci-tools/stalwart/README.md).
const PROGRAMS = new Set([...Object.values(hosts.hosts), "stalwart"]);
const NOT_FOUND = "No page of this name.";
// The one privacy sentence of the pages of this Worker (the footer of the shared page shell). Only what the Worker does.
const PRIVACY = "this Worker answers read requests. It uses the address of a caller to count the requests of one minute for the rate limit.";
// The CI file checker is a page of the tools host (hosts.json, tools_source): the front page of the azci host links it.
const CHECKER_URL = new URL("/check", hosts.tools_source).href;

export default {
  async fetch(request, env, ctx) {
    // what this request spent on the store; the handlers add to it through `env.seen`
    const seen = { ms: 0, statements: 0 };
    const scoped = Object.create(env);
    scoped.seen = seen;
    return counted(await handle(request, scoped, ctx), seen);
  },
};

// The two headers of every answer: the time and the statements of the store.
function counted(answer, seen) {
  const headers = new Headers(answer.headers);
  headers.set("server-timing", `db;dur=${seen.ms}`);
  headers.set("x-azci-queries", String(seen.statements));
  return new Response(answer.body, { status: answer.status, headers });
}

async function handle(request, env, ctx) {
  const { pathname, protocol } = new URL(request.url);
  if (protocol === "http:") return overHttp(request.url);
  const host = hostOf(request);
  const onInstallHost = Object.hasOwn(scripts, host);
  // Read-only routes that also answer HEAD (headers only, no body).
  const head =
    request.method === "HEAD" &&
    (onInstallHost ? pathname === "/" : pathname === "/" || pathname === "/tools.txt" || pathname === "/v1/index.json" || pathname === "/v1/tools-list" || pathname === "/v1/tools-list.sig");
  if (request.method !== "GET" && !head) return plain(405, "Only GET is served here.", { allow: "GET" });
  const caller = request.headers.get("cf-connecting-ip") ?? "unknown";
  if (!(await env.LIMITER.limit({ key: caller })).success) {
    return plain(429, "Too many requests. Try again in a minute.", { "retry-after": "60" });
  }
  if (onInstallHost) {
    if (pathname === "/") return await front(request, host, scripts[host]);
    if (pathname === "/install.sh") return await script(request, scripts[host].sh);
    if (pathname === "/install.ps1") return await script(request, scripts[host].ps1);
    return plain(404, NOT_FOUND);
  }
  if (pathname === "/") return await storeFront(request, env, ctx);
  if (pathname === "/tools.txt") return await storeList(request, env, ctx);
  if (pathname === "/check") return await checkFront(request);
  if (pathname === "/check.js") return await checkSource(request);
  try {
    if (pathname === "/v1/index.json") return await index(request, env, ctx);
    if (pathname === "/v1/tools-list" || pathname === "/v1/tools-list.sig") return await toolsList(request, env, ctx, pathname.endsWith(".sig"));
    const blob = BLOB.exec(pathname);
    if (blob) return await part(request, env, ctx, `sha384:${blob[1]}`);
    if (pathname.startsWith("/install/")) return await installFile(request, env, ctx, pathname);
  } catch (error) {
    console.error(error.message);
    return plain(502, "The tool store cannot be reached. Try again later.");
  }
  return plain(404, NOT_FOUND);
}

// Over http, whoever is on the way can answer in our place, for example the owner of a Wi-Fi: a line that pipes our install script into bash then runs what
// they send. This Worker cannot stop them. But an install line without https:// ends with an error here, so nobody writes one down, sees it work and passes
// it on. A page goes to https by itself. The text begins with `#`: bash and PowerShell read it as a comment.
function overHttp(url) {
  const safe = new URL(url);
  safe.protocol = "https:";
  if (safe.pathname === "/") return new Response(null, { status: 301, headers: { location: safe.href } });
  return plain(403, `# This address answers over https only: ${safe.href}`);
}

// The host the request is for, as a key of the table: lower case, without the port of https.
function hostOf(request) {
  const host = request.headers.get("host") ?? new URL(request.url).hostname;
  return host.toLowerCase().replace(/:443$/, "");
}

// The ETag of some bytes: their SHA-256, as a strong tag.
async function tagOf(data) {
  const digest = await crypto.subtle.digest("SHA-256", typeof data === "string" ? new TextEncoder().encode(data) : data);
  return `"${Buffer.from(digest).toString("hex")}"`;
}

// True when `if-none-match` names the tag (a weak tag counts, the weak comparison of RFC 9110: Cloudflare turns a strong tag weak when it
// compresses the answer) or is `*`.
function matches(header, tag) {
  if (!header) return false;
  if (header.trim() === "*") return true;
  return header.split(",").some((one) => one.trim().replace(/^W\//, "") === tag);
}

// The answer to a request whose tag the visitor holds.
function notModified(tag, cacheControl, more = {}) {
  return new Response(null, { status: 304, headers: { ...more, etag: tag, "cache-control": cacheControl } });
}

// A body that is the same for every caller: it carries its tag, and a request that sends the tag back gets 304. HEAD gets the headers.
async function served(request, text, headers, seconds, tag) {
  tag ??= await tagOf(text);
  const cacheControl = `public, max-age=${seconds}`;
  if (matches(request.headers.get("if-none-match"), tag)) return notModified(tag, cacheControl);
  return new Response(request.method === "HEAD" ? null : text, { headers: { ...headers, etag: tag, "cache-control": cacheControl } });
}

// A script of an install host, as it is: the same bytes for every caller, as plain text so that a browser shows it.
function script(request, text) {
  return served(request, text, { "x-content-type-options": "nosniff", "content-type": "text/plain; charset=utf-8" }, PAGE_SECONDS);
}

// The front page of an install host. It is made from the table of the host and the pins, never from the request.
function front(request, host, entry) {
  return served(
    request,
    page(host, entry),
    {
      "x-content-type-options": "nosniff",
      "content-type": "text/html; charset=utf-8",
      "content-security-policy": PAGE_CSP,
      "referrer-policy": "no-referrer",
    },
    PAGE_SECONDS,
  );
}

// The list of the store as the page and tools.txt show it: the rows of /v1/index.json, sorted.
// The tools that are withdrawn (tools-withdrawn.json): the index keeps their rows, the page and tools.txt do not offer them.
const withdrawn = new Map(record.withdrawn.map((entry) => [entry.digest, entry.reason]));
// The tools that a newer build has replaced (tools-gone.json): the signed list does not name them, so the page and tools.txt do not offer them either.
const replaced = new Set(leftOff.gone.map((entry) => entry.digest));

function summary({ tools, tables }) {
  const order = (a, b) => (a < b ? -1 : a > b ? 1 : 0);
  const gone = tools.filter((row) => withdrawn.has(row.digest)).map((row) => ({ name: row.name, version: row.version, reason: withdrawn.get(row.digest) }));
  const rows = tools
    .filter((row) => !withdrawn.has(row.digest) && !replaced.has(row.digest))
    .map((row) => ({ name: row.name, version: row.version, target: row.target || "-", size: row.size, digest: row.digest }))
    .sort((a, b) => order(a.name, b.name) || order(a.version, b.version) || order(a.target, b.target));
  // The bytes of the whole store as it keeps them: every digest once, rows of tools and of artifacts.
  const kept = new Map();
  for (const row of [...tools, ...tables.artifacts.rows]) kept.set(row.digest, row.stored_size ?? row.size);
  return { rows, gone, artifacts: tables.artifacts.rows.length, bytes: [...kept.values()].reduce((sum, size) => sum + size, 0) };
}

// The text of a field of the list on one line: a name from the database never breaks a line or a page.
const oneLine = (value) => String(value).replace(/[\u0000-\u001f\u007f]+/g, " ");
const escape = (value) => oneLine(value).replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");

const STORE_HEADERS = {
  "x-content-type-options": "nosniff",
  "referrer-policy": "no-referrer",
};

// GET / on the store host: made from the list once for each list of a minute. Null list (the store cannot be read): the page still shows
// its text, and says so where the list would be, and is not kept.
async function storeFront(request, env, ctx) {
  const keyId = Object.values(scripts)[0]?.keyId;
  const made = await madeFrom(env, ctx, "front", (data) => storePage(summary(data), keyId));
  const headers = { ...STORE_HEADERS, "content-type": "text/html; charset=utf-8", "content-security-policy": PAGE_CSP };
  if (!made) {
    return new Response(request.method === "HEAD" ? null : storePage(null, keyId), { headers: { ...headers, "cache-control": "no-store" } });
  }
  return served(request, made.text, headers, PAGE_SECONDS, made.tag);
}

// GET /check on the store host: the same bytes for every caller. The page runs one script of this host, and its one request is
// /v1/index.json.
function checkFront(request) {
  const host = Object.entries(hosts.hosts).find(([, program]) => program === "azci")?.[0] ?? "ci.azlin.io";
  return served(
    request,
    checkPage(host),
    {
      ...STORE_HEADERS,
      "content-type": "text/html; charset=utf-8",
      "content-security-policy":
        "default-src 'none'; script-src 'self'; connect-src 'self'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'",
    },
    PAGE_SECONDS,
  );
}

// GET /check.js on the store host: check.mjs as it is.
function checkSource(request) {
  return served(request, checkScript.text, { ...STORE_HEADERS, "content-type": "text/javascript; charset=utf-8" }, PAGE_SECONDS);
}

// GET /tools.txt on the store host: made from the list once for each list of a minute, like the page.
async function storeList(request, env, ctx) {
  const made = await madeFrom(env, ctx, "tools.txt", (data, listTag) => {
    const found = summary(data);
    const lines = [
      `# tools.azlin.io: the tool store of AzCI. ${found.rows.length} tools and ${found.artifacts} compiled artifacts.`,
      `# Made from /v1/index.json (ETag ${listTag}); the host keeps that list for a minute.`,
      "# One line per tool: name version platform size-in-bytes sha384-of-the-plain-bytes",
      "# A file: /v1/blobs/sha384-<hex of the last column>, in parts of 1 MiB at most (Range: bytes=<first>-<last>), as the store keeps it.",
      ...found.rows.map((row) => [row.name, row.version, row.target, row.size, row.digest].map(oneLine).join(" ")),
    ];
    return `${lines.join("\n")}\n`;
  });
  if (!made) return plain(503, "The list cannot be loaded right now. Try again in a minute.");
  return served(request, made.text, { ...STORE_HEADERS, "content-type": "text/plain; charset=utf-8" }, TOOLS_TXT_SECONDS, made.tag);
}

// The page. All of its text is fixed here, except the list and the key id of the release (the table of the deploy).
function storePage(found, keyId) {
  let list;
  if (found) {
    const width = (field) => Math.max(...found.rows.map((row) => oneLine(row[field]).length));
    const [wName, wVersion, wTarget, wSize] = ["name", "version", "target", "size"].map(width);
    const rows = found.rows.map(
      (row) =>
        `${escape(row.name.padEnd(wName))}  ${escape(row.version.padEnd(wVersion))}  ${escape(row.target.padEnd(wTarget))}  ${String(row.size).padStart(wSize)}  ${escape(row.digest)}`,
    );
    list = `<p>${found.rows.length} tools. Each row is one tool for one platform: name, version, platform, size in bytes, and the SHA-384 of the plain bytes.</p>
<pre>
${rows.join("\n")}
</pre>
<p>The same list as plain text: <a href="/tools.txt">/tools.txt</a>.</p>
${found.gone.length ? `<p>Withdrawn:</p>\n<ul>\n${found.gone.map((row) => `<li>${escape(row.name)} ${escape(row.version)}: ${escape(row.reason)}</li>`).join("\n")}\n</ul>\n` : ""}<p>The store also holds ${found.artifacts} compiled artifacts. An artifact is the machine code that the Wasmer engine made from a WebAssembly module, for one engine, one compiler and one kind of CPU. A program takes it to skip that compile step. The list of the artifacts is in <code>/v1/index.json</code>, under <code>tables</code>.</p>`;
  } else {
    list = `<p>The list cannot be loaded right now. Try again in a minute. The text above is still right.</p>`;
  }
  const size = found
    ? `The whole store is about ${Math.round(found.bytes / 1e6)} MB as the store keeps it.`
    : "The list below says how large the whole store is when it can be loaded.";
  const signed = keyId
    ? `The install files are signed. The install script checks the signature with the release key before it trusts the manifest. The key id of the release key is <code>${escape(keyId)}</code>.`
    : "The install files are signed. The install script checks the signature with the release key before it trusts the manifest.";
  const body = `<p>This is the tool store of AzCI. It holds the files that our programs download: compilers, the WebAssembly engine, checkers, the small tools that a build job needs, and the signed files of the install scripts.</p>
<p>To see which jobs of a CI file azci can run, open <a href="/check">the CI file checker</a>.</p>
<h2>Why your computer connects here</h2>
<p>azci downloads a tool the first time a job or a command needs it, and keeps the file in its local cache for every later job. A program that fetches tools asks for the list first: <code>GET /v1/index.json</code>. Then it asks for each file it needs: <code>GET /v1/blobs/sha384-&lt;hex&gt;</code>, in parts of 1 MiB at most. When this host answers that a caller asks too often (HTTP 429), azci waits as long as the host says and asks again. This host answers at most 1200 requests a minute for each address.</p>
<p>Each answer carries an <code>ETag</code>, and a request that sends it back in <code>If-None-Match</code> gets a short 304 answer. A file that is named by its digest is kept for a year. The headers <code>x-azci-queries</code> and <code>server-timing</code> tell how many statements an answer cost the database and how long they took, 0 for an answer from the edge cache.</p>
<p>The install scripts of azci and azproxy (ci.azlin.io/install.sh and proxy.azlin.io/install.sh) ask this host for a check tool, a signed manifest and the program: <code>GET /install/...</code>. They do that only when you run them.</p>
<p>The signed list of the store is <code>GET /v1/tools-list</code> with its signature <code>GET /v1/tools-list.sig</code>. It names every tool and every compiled module by digest. azci checks the signature with the release key and takes a tool or a module that a line of the list names.</p>
<h2>What this host does</h2>
<ul>
<li>It is read-only: it answers GET requests (and HEAD for the two pages).</li>
<li>The files are in a libsql (Turso) database. The Worker reads the database and answers the visitor.</li>
</ul>
<h2>How to check it yourself</h2>
<p>Every file is named by the SHA-384 of its plain bytes. azci checks that digest after it has downloaded and unpacked a file, and it keeps only a file that matches. ${signed}</p>
<p>Fetch the list:</p>
<pre>curl -fsS https://tools.azlin.io/v1/index.json</pre>
<p>Fetch a check tool and compare its SHA-384 with the list below:</p>
<pre>curl -fsS https://tools.azlin.io/install/azlin-verify-x86_64-linux -o azlin-verify
shasum -a 384 azlin-verify</pre>
<h2>Replicate the tool store</h2>
<p>This command copies the whole store into a folder. ${size} Only what is missing is copied, and each file is checked against its SHA-384.</p>
<pre>azci tool replicate --to ./my-tools</pre>
<p>This copies only the tools you name:</p>
<pre>azci tool replicate --to ./my-tools azlin-verify</pre>
<p>The folder has an <code>index.json</code> and one file <code>blobs/sha384-&lt;hex&gt;</code> for each tool, in the form the store keeps it: as it is, or packed. azci checks the digest after it unpacks a file.</p>
<h2>Use your own tool store</h2>
<p>Use your own tool store like this:</p>
<pre>AZCI_TOOLS=./my-tools azci tool ls</pre>
<p>With <code>AZCI_TOOLS</code> set, azci takes every tool from that store. The setting can also be the address of a host that serves the folder. The host answers <code>/index.json</code> and <code>/blobs/sha384-&lt;hex&gt;</code> under that address, and answers a Range request with the part of the file, 1 MiB at most:</p>
<pre>AZCI_TOOLS=https://tools.example.org/v1 azci tool ls</pre>
<p><code>AZCI_MASTER_URL</code> names another master in place of this host. The install scripts read <code>AZLIN_INSTALL_SOURCE</code> as another place for their files.</p>
<h2>The tools in the store</h2>
${list}`;
  return shell({ host: "tools.azlin.io", about: "the tool store of AzCI", title: "tools.azlin.io: the tool store of AzCI", heading: "The tool store of AzCI", body, privacy: PRIVACY });
}

// A file of the install source (see the header). A name that no row has is 404.
async function installFile(request, env, ctx, pathname) {
  const tool = CHECK_TOOL.exec(pathname);
  if (tool) {
    const pin = Object.hasOwn(pins.tools, tool[1]) ? pins.tools[tool[1]] : null;
    if (!pin || Boolean(tool[2]) !== tool[1].endsWith("-windows")) return plain(404, NOT_FOUND);
    // The pin names the digest, so the bytes are asked for by digest; the row is read only when they are not in the cache of the edge.
    const digest = `sha384:${pin.sha384}`;
    const row = async () => (await query(env, "SELECT digest, size, chunks, encoding FROM tools WHERE name = 'azlin-verify' AND digest = ?1 LIMIT 1", [digest]))[0];
    return await sendFile(request, env, ctx, { digest, row, seconds: CHECK_TOOL_SECONDS });
  }
  const file = PROGRAM_FILE.exec(pathname);
  if (!file) return plain(404, NOT_FOUND);
  const [, program, name] = file;
  if (!PROGRAMS.has(program)) return plain(404, NOT_FOUND);
  // <program>-<platform>[-<level>][.exe]: the row of a file with a processor level has the level after its target.
  const listed = name === "manifest" || name === "manifest.sig";
  const target = listed ? null : rowTarget(program, name);
  if (!listed && target === null) return plain(404, NOT_FOUND);
  const pair = await installPair(env, ctx, program);
  if (!pair) return plain(404, NOT_FOUND);
  const more = { "x-azci-serial": pair.serial };
  if (listed) return pairAnswer(request, name === "manifest" ? pair.manifest : pair.sig, more);
  const row = Object.hasOwn(pair.files, target) ? pair.files[target] : undefined;
  return await sendFile(request, env, ctx, { digest: row?.digest, row: async () => row, seconds: INSTALL_SECONDS, more });
}

const FILE_HEADERS = { "content-type": "application/octet-stream", "x-content-type-options": "nosniff" };

// The pair of a program: the row of the highest serial (digits, compared as numbers) that has both a manifest and a signature, the bytes of both,
// and the rows of the program files of that serial. It is ONE entry of the cache of the Worker for INSTALL_SECONDS, so the manifest, the
// signature and the files that an install reads in that time are of one serial. When it is missing it is read in two requests (the
// manifest rows; then the file rows and the chunks of both) and put in the cache in one step. Null when the program has no such serial
// (that is kept too, and answers 404).
async function installPair(env, ctx, program) {
  return await keptPair(env, ctx, `__install/${program}`, () => readPair(env, `${program}-install`, ["manifest", "manifest.sig"], program));
}

// The pair of the signed list of tools and modules, kept like the pair of a program. It holds the two files only.
async function listPair(env, ctx) {
  return await keptPair(env, ctx, "__tools-list", () => readPair(env, TOOLS_LIST, ["list", "list.sig"], null));
}

async function keptPair(env, ctx, name, read) {
  const key = new Request(`https://tools.azlin.io/${name}`);
  const kept = await caches.default.match(key);
  if (kept) return await kept.json();
  const pair = await read();
  ctx.waitUntil(caches.default.put(key, new Response(JSON.stringify(pair), { headers: { "cache-control": `max-age=${INSTALL_SECONDS}` } })));
  return pair;
}

// The text and the signature of the highest serial that has both, from the rows (name, serial, target). The text goes by the name `manifest`
// in the entry. `program` is the program whose files of that serial go along, or null.
async function readPair(env, name, [textTarget, sigTarget], program) {
  const rows = await query(env, "SELECT version, target, digest, size, chunks, encoding FROM tools WHERE name = ?1 AND target IN (?2, ?3)", [
    name,
    textTarget,
    sigTarget,
  ]);
  const serials = new Map();
  for (const row of rows) {
    if (/^[0-9]{1,20}$/.test(row.version)) serials.set(row.version, { ...serials.get(row.version), [row.target]: row });
  }
  let best = null;
  for (const [serial, has] of serials) {
    if (has[textTarget] && has[sigTarget] && (best === null || BigInt(serial) > BigInt(best))) best = serial;
  }
  if (best === null) return null;
  const { [textTarget]: manifest, [sigTarget]: sig } = serials.get(best);
  // Only rows that are stored as they are are sent, and a manifest and a signature are small.
  if ([manifest, sig].some((row) => row.encoding !== "identity" || row.size > MOST_BYTES)) return null;
  const statements = [["SELECT digest, seq, data FROM chunks WHERE digest IN (?1, ?2) ORDER BY digest, seq", [manifest.digest, sig.digest]]];
  if (program !== null) statements.unshift(["SELECT target, digest, size, chunks, encoding FROM tools WHERE name = ?1 AND version = ?2", [program, best]]);
  const answers = await queryAll(env, statements);
  const chunks = answers[answers.length - 1];
  const files = program !== null ? answers[0] : [];
  const bytesOf = (row) => {
    const mine = chunks.filter((chunk) => chunk.digest === row.digest);
    const bytes = Buffer.concat(mine.map((chunk) => chunk.data));
    if (mine.length !== row.chunks || bytes.length !== row.size) throw new Error(`chunks are missing for ${row.digest}`);
    return { digest: row.digest, base64: bytes.toString("base64") };
  };
  return {
    serial: best,
    manifest: bytesOf(manifest),
    sig: bytesOf(sig),
    files: Object.fromEntries(files.map((row) => [row.target, { digest: row.digest, size: row.size, chunks: row.chunks, encoding: row.encoding }])),
  };
}

// One of the two answers of a pair (the text or its signature): the etag is its digest, and a request that holds it gets 304.
function pairAnswer(request, one, more) {
  const tag = `"${one.digest}"`;
  const cacheControl = `public, max-age=${INSTALL_SECONDS}`;
  if (matches(request.headers.get("if-none-match"), tag)) return notModified(tag, cacheControl, more);
  return new Response(request.method === "HEAD" ? null : Buffer.from(one.base64, "base64"), { headers: { ...more, ...FILE_HEADERS, etag: tag, "cache-control": cacheControl } });
}

// GET /v1/tools-list and /v1/tools-list.sig. A store that holds a text with a signature answers with them, else 404.
async function toolsList(request, env, ctx, signature) {
  const pair = await listPair(env, ctx);
  if (!pair) return plain(404, NOT_FOUND);
  return pairAnswer(request, signature ? pair.sig : pair.manifest, { "x-azci-serial": pair.serial });
}

// One whole object as it is stored (identity only), from the cache of the edge by digest (the digest names the bytes, so they are kept for a
// year), else read from the chunk rows as the answer is sent and put in the cache on its way when it is at most MOST_KEPT_BYTES. `row()`
// gives the row (digest, size, chunks, encoding), or nothing for a name that has no row. The tag is the digest, and a request that holds it
// gets 304 before anything is read. The statements of the stream are counted when it starts: its chunks are read after the headers went.
async function sendFile(request, env, ctx, { digest, row, seconds, more = {} }) {
  if (!digest) return plain(404, NOT_FOUND);
  const tag = `"${digest}"`;
  const cacheControl = `public, max-age=${seconds}`;
  if (matches(request.headers.get("if-none-match"), tag)) return notModified(tag, cacheControl, more);
  const headers = { ...more, ...FILE_HEADERS, etag: tag, "cache-control": cacheControl };
  const key = new Request(`https://tools.azlin.io/__file/${digest}`);
  const kept = await caches.default.match(key);
  if (kept) {
    const length = kept.headers.get("content-length");
    return new Response(kept.body, { headers: length ? { ...headers, "content-length": length } : headers });
  }
  const found = await row();
  if (!found || found.encoding !== "identity") return plain(404, NOT_FOUND);
  const { chunks } = found;
  if (env.seen) env.seen.statements += Math.ceil(chunks / CHUNKS_PER_QUERY);
  const later = Object.create(env);
  later.seen = undefined;
  let next = 0;
  const body = new ReadableStream({
    async pull(controller) {
      if (next >= chunks) return controller.close();
      const want = Math.min(CHUNKS_PER_QUERY, chunks - next);
      const rows = await query(later, "SELECT data FROM chunks WHERE digest = ?1 AND seq >= ?2 AND seq < ?3 ORDER BY seq", [digest, next, next + want]);
      if (rows.length !== want) throw new Error(`chunks are missing for ${digest}`);
      for (const chunk of rows) controller.enqueue(chunk.data);
      next += want;
    },
  });
  const response = new Response(body, { headers });
  if (found.size <= MOST_KEPT_BYTES) {
    const copy = response.clone();
    ctx.waitUntil(caches.default.put(key, new Response(copy.body, { headers: { "content-type": FILE_HEADERS["content-type"], "cache-control": FOR_A_YEAR } })));
  }
  return response;
}

const PLATFORMS = [
  ["x86_64-linux", "Linux x86_64"],
  ["aarch64-linux", "Linux aarch64"],
  ["x86_64-macos", "macOS x86_64"],
  ["aarch64-macos", "macOS aarch64"],
  ["x86_64-windows", "Windows x86_64"],
  ["aarch64-windows", "Windows aarch64"],
];

const items = (list) => `<ul>\n${list.map(([id, label]) => `<li>${label} (<code>${id}</code>)</li>`).join("\n")}\n</ul>`;

// What the install host says about its program: what works today, from the pinned check tools (install/check-tools.json) and the
// platforms of the manifest (install/hosts.json, "builds"). The host, the program, the key id and the platform names come from
// the table made at the deploy, which checked them. Nothing of the request goes in, and the page has no script. Its one link to
// another site is the CI file checker on the tools host, on the page of azci (the checker answers on the tools host only).
function page(host, entry) {
  const { program, keyId, builds, levels } = entry;
  const checker = program === "azci" ? `\n<p><a href="${CHECKER_URL}">Check a CI file: paste a workflow file and see which jobs azci can run.</a></p>` : "";
  const checked = PLATFORMS.filter(([id]) => Object.hasOwn(pins.tools, id));
  const works = checked.filter(([id]) => builds.includes(id));
  const today = [];
  if (builds.length === 0) {
    today.push(`<p>The check tool of the script runs on these platforms:</p>`, items(checked));
  } else {
    today.push(`<p>These platforms install ${program}:</p>`, items(works));
  }
  const body = `<p>The scripts install.sh and install.ps1 install ${program} from a signed manifest. They check the signature before they install anything. They run as your user and install into <code>~/.local/bin</code> (Windows: <code>%LOCALAPPDATA%\\Programs\\azlin</code>), or into the folder that <code>AZLIN_INSTALL_DIR</code> names.</p>
<h2>Linux and macOS</h2>
<p>Run this in a terminal:</p>
<pre>curl -fsSL https://${host}/install.sh | bash</pre>
<h2>Windows</h2>
<p>Run this in PowerShell:</p>
<pre>irm https://${host}/install.ps1 | iex</pre>
<h2>Read the script first</h2>
<p>Both scripts are plain text. Read them before you run them: <a href="/install.sh">install.sh</a> and <a href="/install.ps1">install.ps1</a>.</p>${checker}
<h2>What works today</h2>
${today.join("\n")}
<h2>How the check works</h2>
<p>The script downloads a manifest and its signature. The manifest lists the program file of each platform with its SHA-256 and its size. The script checks the signature with a public key that is written in the script itself. The release key id is <code>${keyId}</code>. A small check tool does the check, and the SHA-256 of that tool is written in the script too. The script reads the manifest only after the signature is good. Then it downloads the program for your platform and compares its SHA-256 and size with the manifest. The script installs a file only after every check passed. A manifest with a lower serial than the installed one is refused.</p>
<h2>Processor levels</h2>
<p>For x86_64 the manifest lists one file for each processor level: ${levels.map((level) => `<code>${level}</code>`).join(", ")}. The script reads the features of your processor and takes the best level that it runs. It runs the downloaded file once with <code>--version</code>. If that file stops on an illegal instruction, the script says so in one line and takes the next lower level.</p>`;
  return shell({ host, about: `install ${program} with one command`, title: `Install ${program}`, heading: `Install ${program}`, body, privacy: PRIVACY });
}

// A copy of an answer that is not read to its end: its body is cancelled and not waited for.
const drop = (response) => void response.body?.cancel().catch(() => {});

// The list of the store: ONE copy, read in one request to the store (the tools and the artifacts as two statements) and kept in the cache of the Worker
// for LIST_SECONDS. The answer of /v1/index.json is that copy. Everything that is made from the list (the page, tools.txt, the encodings)
// is kept under the tag of the copy it was made from, so every answer of a minute is of one list.
const LIST_KEY = "https://tools.azlin.io/v1/index.json";

async function listCopy(env, ctx) {
  const key = new Request(LIST_KEY);
  const kept = await caches.default.match(key);
  if (kept) return kept;
  const [rows, artifacts] = await queryAll(env, [
    ["SELECT * FROM tools ORDER BY name, version, target"],
    ["SELECT * FROM artifacts ORDER BY module, engine, patch_set, compiler, settings, target, cpu"],
  ]);
  // The shape of a folder store, as `azci tool replicate` writes it and the client reads it: a table is { schema, rows }.
  const body = JSON.stringify({ format: 1, tools: rows.map(publicRow), tables: { artifacts: { schema: null, rows: artifacts } } });
  const response = new Response(body, {
    headers: { "content-type": "application/json", etag: await tagOf(body), "cache-control": `public, max-age=${LIST_SECONDS}` },
  });
  ctx.waitUntil(caches.default.put(key, response.clone()));
  return response;
}

async function index(request, env, ctx) {
  const copy = await listCopy(env, ctx);
  const tag = copy.headers.get("etag");
  if (matches(request.headers.get("if-none-match"), tag)) {
    drop(copy);
    return notModified(tag, `public, max-age=${LIST_SECONDS}`);
  }
  if (request.method === "HEAD") {
    const headers = copy.headers;
    drop(copy);
    return new Response(null, { status: 200, headers });
  }
  return copy;
}

// A text made from the list by `make(list, tag)`, kept for LIST_SECONDS under the tag of the list it was made from: { text, tag } with its own
// tag. Null when the list cannot be read.
async function madeFrom(env, ctx, name, make) {
  try {
    const copy = await listCopy(env, ctx);
    const listTag = copy.headers.get("etag");
    const key = new Request(`https://tools.azlin.io/__made/${name}/${listTag.slice(1, -1)}`);
    const kept = await caches.default.match(key);
    if (kept) {
      drop(copy);
      return { text: await kept.text(), tag: kept.headers.get("etag") };
    }
    const text = make(await copy.json(), listTag);
    const tag = await tagOf(text);
    ctx.waitUntil(caches.default.put(key, new Response(text, { headers: { etag: tag, "cache-control": `max-age=${LIST_SECONDS}` } })));
    return { text, tag };
  } catch (error) {
    console.error(error.message);
    return null;
  }
}

// The encoding of every digest of the list (a tool or an artifact), or null when the list cannot be read. One file can be there
// twice, plain as a file of a release and packed as a tool: whoever reads parts of it goes by the row of the tool, so the packed form is the answer.
async function encodings(env, ctx) {
  const made = await madeFrom(env, ctx, "encodings", (list) => {
    const table = {};
    for (const row of [...list.tools, ...list.tables.artifacts.rows]) if (!(row.digest in table) || table[row.digest] === "identity") table[row.digest] = row.encoding;
    return JSON.stringify(table);
  });
  return made ? JSON.parse(made.text) : null;
}

// What anyone may read about a tool. The reasons for a patch, the smoke test and how the
// tool was built stay in the database. The patches, their digests and the upstream
// links are all here, so a tool can be checked against its sources.
// The columns source and smoke are there and empty: the cache of the client has them as NOT NULL, and a row
// without them could not be copied into it.
function publicRow(row) {
  const shown = { ...row, source: "", smoke: "" };
  shown.stored_size ??= shown.size;
  try {
    const provenance = JSON.parse(shown.provenance);
    for (const list of [provenance.patches, provenance.crate_patches, provenance.added]) for (const entry of list ?? []) {
      delete entry.why;
      if (entry.upstream === "") entry.upstream = null; // three rows of 21 December say "no link" with an empty text
    }
    shown.provenance = JSON.stringify(provenance);
  } catch {
    shown.provenance = JSON.stringify({ base: {}, patches: [] });
  }
  return shown;
}

// The tag of a stored object: the key of its chunks (the digest of an identity row, <encoding>:<digest> of a packed one). It names the stored
// bytes exactly.
const blobTag = (encoding, digest) => `"${encoding === "identity" ? digest : `${encoding}:${digest}`}"`;

const partial = (found) => new Response(found.body, { status: 206, headers: found.headers });

// Some stored bytes of one object. The digest names the PLAIN bytes, and the stored form of a row can change (upload.py --recompress), so
// the copy of a part is kept by URL, range and encoding, for a year. The encoding is the one the list of the minute gives for the digest; a digest
// that the list does not hold goes to the store. A request that holds the tag gets 304, with or without Range.
async function part(request, env, ctx, digest) {
  const range = /^bytes=(\d{1,15})-(\d{1,15})$/.exec(request.headers.get("range") ?? "");
  if (!range) return plain(400, "Ask for a part of the file with Range: bytes=<first>-<last>");
  const [first, last] = [Number(range[1]), Number(range[2])];
  if (last < first || last - first >= MOST_BYTES) return plain(416, "Ask for 1 MiB at most.");

  const table = await encodings(env, ctx);
  const known = table && Object.hasOwn(table, digest) ? table[digest] : null;
  const keyOf = (encoding) => {
    const url = new URL(request.url);
    url.search = `?bytes=${first}-${last}&encoding=${encoding}`;
    return new Request(url);
  };
  const held = request.headers.get("if-none-match");
  if (known) {
    if (matches(held, blobTag(known, digest))) return notModified(blobTag(known, digest), FOR_A_YEAR);
    const kept = await caches.default.match(keyOf(known));
    if (kept) return partial(kept);
  }
  // The rows that hold these bytes: the row of the tool or artifact says how they are stored
  // (size is the stored size) and so under which key the chunks are. All chunks of a blob but
  // the last one are as long as the first one.
  const rows = await query(
    env,
    `WITH r AS (
       SELECT encoding, size FROM (
         SELECT encoding, COALESCE(stored_size, size) AS size FROM tools WHERE digest = ?1 AND (?4 IS NULL OR encoding = ?4)
         UNION ALL SELECT encoding, stored_size FROM artifacts WHERE digest = ?1 AND (?4 IS NULL OR encoding = ?4))
       ORDER BY encoding = 'identity' LIMIT 1),
     k AS (SELECT size, encoding, CASE encoding WHEN 'identity' THEN ?1 ELSE encoding || ':' || ?1 END AS key FROM r)
     SELECT k.size AS size, k.encoding AS encoding, length(f.data) AS chunk, c.seq AS seq, c.data AS data
     FROM k JOIN chunks AS f ON f.digest = k.key AND f.seq = 0
     LEFT JOIN chunks AS c
       ON c.digest = k.key AND c.seq BETWEEN ?2 / length(f.data) AND ?3 / length(f.data)
     ORDER BY c.seq`,
    [digest, first, last, known],
  );
  if (rows.length === 0) return plain(404, "There is no such object.");
  const { size, chunk, seq, encoding } = rows[0];
  if (first >= size) return plain(416, "The file ends before that.");
  const tag = blobTag(encoding, digest);
  if (matches(held, tag)) return notModified(tag, FOR_A_YEAR);
  const end = Math.min(last, size - 1);
  const start = first - seq * chunk;
  const bytes = Buffer.concat(rows.map((row) => row.data)).subarray(start, start + end - first + 1);
  if (bytes.length !== end - first + 1) throw new Error(`chunks are missing for ${digest}`);
  const found = new Response(bytes, {
    headers: {
      "content-type": "application/octet-stream",
      "content-range": `bytes ${first}-${end}/${size}`,
      "cache-control": FOR_A_YEAR,
      "accept-ranges": "bytes",
      etag: tag,
    },
  });
  ctx.waitUntil(caches.default.put(keyOf(encoding), found.clone()));
  return partial(found);
}

// Statements to the Turso database, in ONE pipeline request: the rows of each, in the order given. This is the only code that knows what is
// behind the paths above. The time waited and the statements sent are added to what `env.seen` counts for the request.
async function query(env, sql, args = []) {
  return (await queryAll(env, [[sql, args]]))[0];
}

async function queryAll(env, statements) {
  const server = env.TOOL_STORE_URL.trim().replace(/^libsql:/, "https:").replace(/\/+$/, "");
  const started = Date.now();
  try {
    const response = await fetch(`${server}/v2/pipeline`, {
      method: "POST",
      headers: { authorization: `Bearer ${env.TOOL_STORE_TOKEN.trim()}` },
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
  if (given === null) return { type: "null" };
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
