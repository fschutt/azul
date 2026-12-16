// https://tools.azlin.io, the tool store of AzCI.
//
//   GET /v1/index.json           every tool and every artifact in the store (ETag)
//   GET /v1/blobs/sha384-<hex>   the stored bytes of one object, up to 1 MiB for each Range request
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

import { Buffer } from "node:buffer";
import scripts from "./install-scripts.json" with { type: "json" };
import pins from "../install/check-tools.json" with { type: "json" };
import hosts from "../install/hosts.json" with { type: "json" };
import checkScript from "./check-script.json" with { type: "json" };
import { checkPage } from "./check-page.mjs";
import { rowTarget } from "./install-names.mjs";
import { PAGE_CSP, shell } from "../../azci-site/site.mjs";

const MOST_BYTES = 1024 * 1024;
const BLOB = /^\/v1\/blobs\/sha384-([0-9a-f]{96})$/;
const CHECK_TOOL = /^\/install\/azlin-verify-([a-z0-9_]+-[a-z]+)(\.exe)?$/;
const PROGRAM_FILE = /^\/install\/([a-z0-9-]{1,40})\/([A-Za-z0-9._-]{1,80})$/;
// Chunk rows (512 KiB each) read with one request to the database: a program of 35 MB takes 17 of them.
const CHUNKS_PER_QUERY = 4;
const NOTHING = "There is nothing here.";
// The one privacy sentence of the pages of this Worker (the footer of the shared page shell). Only what the Worker does.
const PRIVACY = "this Worker keeps no data that a visitor sends and sets no cookie. It uses the address of a caller only to count the requests of one minute for the rate limit.";
// The CI file checker is a page of the tools host (hosts.json, tools_source): the front page of the azci host links it.
const CHECKER_URL = new URL("/check", hosts.tools_source).href;

export default {
  async fetch(request, env, ctx) {
    const { pathname } = new URL(request.url);
    const host = hostOf(request);
    const onInstallHost = Object.hasOwn(scripts, host);
    // The front page of an install host is the one answer that HEAD may ask for.
    const head = request.method === "HEAD" && (onInstallHost ? pathname === "/" : pathname === "/" || pathname === "/tools.txt");
    if (request.method !== "GET" && !head) return plain(405, "Only GET is served here.", { allow: "GET" });
    const caller = request.headers.get("cf-connecting-ip") ?? "unknown";
    if (!(await env.LIMITER.limit({ key: caller })).success) {
      return plain(429, "Too many requests. Try again in a minute.", { "retry-after": "60" });
    }
    if (onInstallHost) {
      if (pathname === "/") return front(request, host, scripts[host]);
      if (pathname === "/install.sh") return script(scripts[host].sh);
      if (pathname === "/install.ps1") return script(scripts[host].ps1);
      return plain(404, NOTHING);
    }
    if (pathname === "/") return await storeFront(request, env, ctx);
    if (pathname === "/tools.txt") return await storeList(request, env, ctx);
    if (pathname === "/check") return checkFront();
    if (pathname === "/check.js") return checkSource();
    try {
      if (pathname === "/v1/index.json") return await index(request, env, ctx);
      const blob = BLOB.exec(pathname);
      if (blob) return await part(request, env, ctx, `sha384:${blob[1]}`);
      if (pathname.startsWith("/install/")) return await installFile(env, pathname);
    } catch (error) {
      console.error(error.message);
      return plain(502, "The tool store cannot be reached. Try again later.");
    }
    return plain(404, NOTHING);
  },
};

// The host the request is for, as a key of the table: lower case, without the port of https.
function hostOf(request) {
  const host = request.headers.get("host") ?? new URL(request.url).hostname;
  return host.toLowerCase().replace(/:443$/, "");
}

// A script of an install host, as it is: the same bytes for every caller, as plain text so that a browser shows it.
function script(text) {
  return new Response(text, {
    headers: {
      "cache-control": "public, max-age=300",
      "x-content-type-options": "nosniff",
      "content-type": "text/plain; charset=utf-8",
    },
  });
}

// The front page of an install host. It is made from the table of the host and the pins, never from the request.
function front(request, host, entry) {
  return new Response(request.method === "HEAD" ? null : page(host, entry), {
    headers: {
      "cache-control": "public, max-age=300",
      "x-content-type-options": "nosniff",
      "content-type": "text/html; charset=utf-8",
      "content-security-policy": PAGE_CSP,
      "referrer-policy": "no-referrer",
    },
  });
}

// The tools of the store as the page and tools.txt show them: the rows of /v1/index.json, from the same cache, sorted. Null when the
// store cannot be read: the page still shows its text, and says so where the list would be.
async function listing(request, env, ctx) {
  try {
    const answer = await index(new Request(new URL("/v1/index.json", request.url)), env, ctx);
    if (!answer.ok) return null;
    const { tools, tables } = await answer.json();
    const order = (a, b) => (a < b ? -1 : a > b ? 1 : 0);
    const rows = tools
      .map((row) => ({ name: row.name, version: row.version, target: row.target || "-", size: row.size, digest: row.digest }))
      .sort((a, b) => order(a.name, b.name) || order(a.version, b.version) || order(a.target, b.target));
    // The bytes of the whole store as it keeps them: every digest once, rows of tools and of artifacts.
    const kept = new Map();
    for (const row of [...tools, ...tables.artifacts.rows]) kept.set(row.digest, row.stored_size ?? row.size);
    return { rows, artifacts: tables.artifacts.rows.length, bytes: [...kept.values()].reduce((sum, size) => sum + size, 0) };
  } catch (error) {
    console.error(error.message);
    return null;
  }
}

// The text of a field of the list on one line: a name from the database never breaks a line or a page.
const oneLine = (value) => String(value).replace(/[\u0000-\u001f\u007f]+/g, " ");
const escape = (value) => oneLine(value).replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");

const STORE_HEADERS = {
  "x-content-type-options": "nosniff",
  "referrer-policy": "no-referrer",
};

// GET / on the store host.
async function storeFront(request, env, ctx) {
  const found = await listing(request, env, ctx);
  const keyId = Object.values(scripts)[0]?.keyId;
  return new Response(request.method === "HEAD" ? null : storePage(found, keyId), {
    headers: {
      ...STORE_HEADERS,
      "cache-control": found ? "public, max-age=60" : "no-store",
      "content-type": "text/html; charset=utf-8",
      "content-security-policy": PAGE_CSP,
    },
  });
}

// GET /check on the store host: the same bytes for every caller. The page runs one script of this host, and its one request is
// /v1/index.json.
function checkFront() {
  const host = Object.entries(hosts.hosts).find(([, program]) => program === "azci")?.[0] ?? "ci.azlin.io";
  return new Response(checkPage(host), {
    headers: {
      ...STORE_HEADERS,
      "cache-control": "public, max-age=300",
      "content-type": "text/html; charset=utf-8",
      "content-security-policy":
        "default-src 'none'; script-src 'self'; connect-src 'self'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'",
    },
  });
}

// GET /check.js on the store host: check.mjs as it is.
function checkSource() {
  return new Response(checkScript.text, {
    headers: { ...STORE_HEADERS, "cache-control": "public, max-age=300", "content-type": "text/javascript; charset=utf-8" },
  });
}

// GET /tools.txt on the store host.
async function storeList(request, env, ctx) {
  const found = await listing(request, env, ctx);
  if (!found) return plain(503, "The list cannot be loaded right now. Try again in a minute.");
  const lines = [
    `# tools.azlin.io: the tool store of AzCI. ${found.rows.length} tools and ${found.artifacts} compiled artifacts.`,
    `# Listed ${new Date().toISOString().slice(0, 19)}Z from the same data as /v1/index.json (it may be a minute old).`,
    "# One line per tool: name version platform size-in-bytes sha384-of-the-plain-bytes",
    "# A file: /v1/blobs/sha384-<hex of the last column>, in parts of 1 MiB at most (Range: bytes=<first>-<last>), as the store keeps it.",
    ...found.rows.map((row) => [row.name, row.version, row.target, row.size, row.digest].map(oneLine).join(" ")),
  ];
  return new Response(request.method === "HEAD" ? null : `${lines.join("\n")}\n`, {
    headers: { ...STORE_HEADERS, "cache-control": "public, max-age=60", "content-type": "text/plain; charset=utf-8" },
  });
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
<p>The store also holds ${found.artifacts} compiled artifacts. An artifact is the machine code that the Wasmer engine made from a WebAssembly module, for one engine, one compiler and one kind of CPU. A program takes it to skip that compile step. The artifacts are not listed here. They are in <code>/v1/index.json</code>, under <code>tables</code>.</p>`;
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
<p>azci downloads a tool when a job or a command needs it and the tool is not in its local cache yet. It keeps the file in the cache and does not download it again. It does not download in the background. A program that fetches tools asks for the list first: <code>GET /v1/index.json</code>. Then it asks for each file it needs: <code>GET /v1/blobs/sha384-&lt;hex&gt;</code>, in parts of 1 MiB at most. When this host answers that a caller asks too often (HTTP 429), azci waits as long as the host says and asks again. This host answers at most 1200 requests a minute for each address.</p>
<p>The install scripts of azci and azproxy (ci.azlin.io/install.sh and proxy.azlin.io/install.sh) ask this host for a check tool, a signed manifest and the program: <code>GET /install/...</code>. They do that only when you run them.</p>
<h2>What this host does</h2>
<ul>
<li>It is read-only. It answers GET requests (and HEAD for the two pages). A visitor cannot upload anything, there are no accounts, and the Worker sets no cookie.</li>
<li>The files are in a libsql (Turso) database that this Worker reads. A visitor never talks to the database.</li>
</ul>
<h2>How to check it yourself</h2>
<p>Every file is named by the SHA-384 of its plain bytes. azci checks that digest after it has downloaded and unpacked a file, and it refuses a file that does not match. ${signed}</p>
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
<p>With <code>AZCI_TOOLS</code> set, azci uses that store and no other. It does not ask this host. The setting can also be the address of a host that serves the folder. The host answers <code>/index.json</code> and <code>/blobs/sha384-&lt;hex&gt;</code> under that address, and answers a Range request with the part of the file, 1 MiB at most:</p>
<pre>AZCI_TOOLS=https://tools.example.org/v1 azci tool ls</pre>
<p><code>AZCI_MASTER_URL</code> names another master in place of this host. The install scripts read <code>AZLIN_INSTALL_SOURCE</code> as another place for their files.</p>
<h2>The tools in the store</h2>
${list}`;
  return shell({ host: "tools.azlin.io", about: "the tool store of AzCI", title: "tools.azlin.io: the tool store of AzCI", heading: "The tool store of AzCI", body, privacy: PRIVACY });
}

// A file of the install source (see the header). The row decides what is sent; a name that no row has is 404.
async function installFile(env, pathname) {
  const tool = CHECK_TOOL.exec(pathname);
  if (tool) {
    const pin = Object.hasOwn(pins.tools, tool[1]) ? pins.tools[tool[1]] : null;
    if (!pin || Boolean(tool[2]) !== tool[1].endsWith("-windows")) return plain(404, NOTHING);
    return await send(
      env,
      "SELECT digest, size, chunks, encoding FROM tools WHERE name = 'azlin-verify' AND digest = ?1 LIMIT 1",
      [`sha384:${pin.sha384}`],
      "public, max-age=3600",
    );
  }
  const file = PROGRAM_FILE.exec(pathname);
  if (!file) return plain(404, NOTHING);
  const [, program, name] = file;
  const serial = await latestSerial(env, `${program}-install`);
  if (serial === null) return plain(404, NOTHING);
  if (name === "manifest" || name === "manifest.sig") {
    return await send(
      env,
      "SELECT digest, size, chunks, encoding FROM tools WHERE name = ?1 AND version = ?2 AND target = ?3",
      [`${program}-install`, serial, name],
      "public, max-age=60",
    );
  }
  // <program>-<platform>[-<level>][.exe]: the row of a file with a processor level has the level after its target.
  const target = rowTarget(program, name);
  if (target === null) return plain(404, NOTHING);
  return await send(
    env,
    "SELECT digest, size, chunks, encoding FROM tools WHERE name = ?1 AND version = ?2 AND target = ?3",
    [program, serial, target],
    "public, max-age=60",
  );
}

// The highest serial (digits, compared as numbers) that has both a manifest and a signature, or null.
async function latestSerial(env, name) {
  const rows = await query(env, "SELECT version, target FROM tools WHERE name = ?1 AND target IN ('manifest', 'manifest.sig')", [name]);
  const seen = new Map();
  for (const row of rows) {
    if (!/^[0-9]{1,20}$/.test(row.version)) continue;
    seen.set(row.version, (seen.get(row.version) ?? new Set()).add(row.target));
  }
  let best = null;
  for (const [serial, targets] of seen) {
    if (targets.size === 2 && (best === null || BigInt(serial) > BigInt(best))) best = serial;
  }
  return best;
}

// One whole object as it is stored (identity only), read from the chunk rows as the answer is sent.
async function send(env, sql, args, cache) {
  const [row] = await query(env, sql, args);
  if (!row || row.encoding !== "identity") return plain(404, NOTHING);
  const { digest, chunks } = row;
  let next = 0;
  const body = new ReadableStream({
    async pull(controller) {
      if (next >= chunks) return controller.close();
      const want = Math.min(CHUNKS_PER_QUERY, chunks - next);
      const rows = await query(
        env,
        "SELECT data FROM chunks WHERE digest = ?1 AND seq >= ?2 AND seq < ?3 ORDER BY seq",
        [digest, next, next + want],
      );
      if (rows.length !== want) throw new Error(`chunks are missing for ${digest}`);
      for (const chunk of rows) controller.enqueue(chunk.data);
      next += want;
    },
  });
  return new Response(body, {
    headers: {
      "content-type": "application/octet-stream",
      "cache-control": cache,
      "x-content-type-options": "nosniff",
    },
  });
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
  const noBuild = checked.filter(([id]) => !builds.includes(id));
  const noCheck = PLATFORMS.filter(([id]) => !Object.hasOwn(pins.tools, id));
  const today = [];
  if (builds.length === 0) {
    today.push(
      `<p>There is no signed ${program} build yet. The manifest is not in the store. These platforms stop when the script cannot download it (download failed, exit 3):</p>`,
      items(checked),
    );
  } else {
    today.push(`<p>These platforms install ${program}:</p>`, items(works));
    if (noBuild.length > 0) {
      today.push(`<p>These platforms get as far as the check tool. Then the script says that there is no build of ${program} for them yet:</p>`, items(noBuild));
    }
  }
  if (noCheck.length > 0) {
    today.push(`<p>On these platforms the script stops at the start and says that there is no signed install for the platform yet:</p>`, items(noCheck));
  }
  const body = `<p>The script install.sh installs ${program} from a signed manifest. It checks the signature before it installs anything. It needs no sudo and does not change your shell profile.</p>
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
<p>The script downloads a manifest and its signature. The manifest lists the program file of each platform with its SHA-256 and its size. The script checks the signature with a public key that is written in the script itself. The release key id is <code>${keyId}</code>. A small check tool does the check, and the SHA-256 of that tool is written in the script too. The script reads the manifest only after the signature is good. Then it downloads the program for your platform and compares its SHA-256 and size with the manifest. If a check fails, the script installs no file. A manifest with a lower serial than the installed one is refused.</p>
<h2>Processor levels</h2>
<p>For x86_64 the manifest lists one file for each processor level: ${levels.map((level) => `<code>${level}</code>`).join(", ")}. The script reads the features of your processor and takes the best level that it runs. It runs the downloaded file once with <code>--version</code>. If that file stops on an illegal instruction, the script says so in one line and takes the next lower level.</p>`;
  return shell({ host, about: `install ${program} with one command`, title: `Install ${program}`, heading: `Install ${program}`, body, privacy: PRIVACY });
}

async function index(request, env, ctx) {
  const key = new Request(new URL("/v1/index.json", request.url));
  let response = await caches.default.match(key);
  if (!response) {
    const rows = await query(env, "SELECT * FROM tools ORDER BY name, version, target");
    const artifacts = await query(
      env,
      "SELECT * FROM artifacts ORDER BY module, engine, patch_set, compiler, settings, target, cpu",
    );
    // The shape of a folder store, as `azci tool replicate` writes it and the client reads it: a table is { schema, rows }.
    const body = JSON.stringify({ format: 1, tools: rows.map(publicRow), tables: { artifacts: { schema: null, rows: artifacts } } });
    response = new Response(body, {
      headers: {
        "content-type": "application/json",
        etag: `"${await sha256(body)}"`,
        "cache-control": "public, max-age=60",
      },
    });
    ctx.waitUntil(caches.default.put(key, response.clone()));
  }
  const etag = response.headers.get("etag");
  if (etag && request.headers.get("if-none-match")?.split(",").some((t) => t.trim() === etag)) {
    return new Response(null, { status: 304, headers: { etag, "cache-control": "public, max-age=60" } });
  }
  return response;
}

async function sha256(text) {
  const digest = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(text));
  return Buffer.from(digest).toString("hex");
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
    for (const patch of provenance.patches ?? []) delete patch.why;
    shown.provenance = JSON.stringify(provenance);
  } catch {
    shown.provenance = JSON.stringify({ base: {}, patches: [] });
  }
  return shown;
}

// Some stored bytes of one object. A digest always names the same bytes, so they are cached
// for good and the database is asked once.
async function part(request, env, ctx, digest) {
  const range = /^bytes=(\d{1,15})-(\d{1,15})$/.exec(request.headers.get("range") ?? "");
  if (!range) return plain(400, "Ask for a part of the file with Range: bytes=<first>-<last>");
  const [first, last] = [Number(range[1]), Number(range[2])];
  if (last < first || last - first >= MOST_BYTES) return plain(416, "Ask for 1 MiB at most.");

  const url = new URL(request.url);
  url.search = `?bytes=${first}-${last}`;
  const key = new Request(url);
  let found = await caches.default.match(key);
  if (!found) {
    // The rows that hold these bytes: the row of the tool or artifact says how they are stored
    // (size is the stored size) and so under which key the chunks are. All chunks of a blob but
    // the last one are as long as the first one.
    const rows = await query(
      env,
      `WITH r AS (
         SELECT encoding, COALESCE(stored_size, size) AS size FROM tools WHERE digest = ?1
         UNION ALL SELECT encoding, stored_size FROM artifacts WHERE digest = ?1
         LIMIT 1),
       k AS (SELECT size, CASE encoding WHEN 'identity' THEN ?1 ELSE encoding || ':' || ?1 END AS key FROM r)
       SELECT k.size AS size, length(f.data) AS chunk, c.seq AS seq, c.data AS data
       FROM k JOIN chunks AS f ON f.digest = k.key AND f.seq = 0
       LEFT JOIN chunks AS c
         ON c.digest = k.key AND c.seq BETWEEN ?2 / length(f.data) AND ?3 / length(f.data)
       ORDER BY c.seq`,
      [digest, first, last],
    );
    if (rows.length === 0) return plain(404, "There is no such object.");
    const { size, chunk, seq } = rows[0];
    if (first >= size) return plain(416, "The file ends before that.");
    const end = Math.min(last, size - 1);
    const start = first - seq * chunk;
    const bytes = Buffer.concat(rows.map((row) => row.data)).subarray(start, start + end - first + 1);
    if (bytes.length !== end - first + 1) throw new Error(`chunks are missing for ${digest}`);
    found = new Response(bytes, {
      headers: {
        "content-type": "application/octet-stream",
        "content-range": `bytes ${first}-${end}/${size}`,
        "cache-control": "public, max-age=31536000, immutable",
      },
    });
    ctx.waitUntil(caches.default.put(key, found.clone()));
  }
  return new Response(found.body, { status: 206, headers: found.headers });
}

// One read from the Turso database. This is the only code that knows what is behind
// the paths above.
async function query(env, sql, args = []) {
  const server = env.TOOL_STORE_URL.trim().replace(/^libsql:/, "https:").replace(/\/+$/, "");
  const response = await fetch(`${server}/v2/pipeline`, {
    method: "POST",
    headers: { authorization: `Bearer ${env.TOOL_STORE_TOKEN.trim()}` },
    body: JSON.stringify({
      requests: [{ type: "execute", stmt: { sql, args: args.map(argument) } }, { type: "close" }],
    }),
  });
  if (!response.ok) throw new Error(`the database answered ${response.status}`);
  const [answer] = (await response.json()).results;
  if (answer.type !== "ok") throw new Error(answer.error.message);
  const { cols, rows } = answer.response.result;
  return rows.map((row) => Object.fromEntries(row.map((cell, i) => [cols[i].name, value(cell)])));
}

function argument(given) {
  return typeof given === "number"
    ? { type: "integer", value: String(given) }
    : { type: "text", value: given };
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
