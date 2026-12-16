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
// The same Worker answers on the install hosts of install/hosts.json (ci.azlin.io, proxy.azlin.io):
//
//   GET /install.sh              the install script of the program of that host. curl and wget get the
//                                shell script, PowerShell gets install.ps1, a browser gets a page that
//                                shows the command and never runs anything by itself.
//
//   GET /install.ps1             install.ps1 of the program of that host, whoever asks
//
// What the scripts fetch comes from the store host (tools.azlin.io), from rows of the tools table:
//
//   GET /install/azlin-verify-<platform>[.exe]   the check tool of that platform: the row whose sha384 is
//                                                the pin of install/check-tools.json
//   GET /install/<program>/manifest              the signed manifest of the highest serial that has a manifest
//   GET /install/<program>/manifest.sig            and a signature: rows (<program>-install, <serial>, manifest)
//                                                and (<program>-install, <serial>, manifest.sig)
//   GET /install/<program>/<program>-<platform>[.exe]   the program: row (<program>, <serial>, <target>) of that serial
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

const MOST_BYTES = 1024 * 1024;
const BLOB = /^\/v1\/blobs\/sha384-([0-9a-f]{96})$/;
const CHECK_TOOL = /^\/install\/azlin-verify-([a-z0-9_]+-[a-z]+)(\.exe)?$/;
const PROGRAM_FILE = /^\/install\/([a-z0-9-]{1,40})\/([A-Za-z0-9._-]{1,80})$/;
// The target of a program row for each platform of a manifest.
const TARGETS = {
  "x86_64-linux": "x86_64-unknown-linux-musl",
  "aarch64-linux": "aarch64-unknown-linux-musl",
  "x86_64-macos": "x86_64-apple-darwin",
  "aarch64-macos": "aarch64-apple-darwin",
  "x86_64-windows": "x86_64-pc-windows-gnu",
};
// Chunk rows (512 KiB each) read with one request to the database: a program of 35 MB takes 17 of them.
const CHUNKS_PER_QUERY = 4;
const NOTHING = "There is nothing here.";

export default {
  async fetch(request, env, ctx) {
    if (request.method !== "GET") return plain(405, "Only GET is served here.", { allow: "GET" });
    const caller = request.headers.get("cf-connecting-ip") ?? "unknown";
    if (!(await env.LIMITER.limit({ key: caller })).success) {
      return plain(429, "Too many requests. Try again in a minute.", { "retry-after": "60" });
    }
    const { pathname } = new URL(request.url);
    const host = hostOf(request);
    if (Object.hasOwn(scripts, host)) {
      if (pathname === "/install.sh") return install(request, host, scripts[host]);
      if (pathname === "/install.ps1") return powershell(scripts[host]);
      return plain(404, NOTHING);
    }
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

// The script of an install host. Which one is sent depends on who asks, so a cache must keep the answers apart.
function install(request, host, entry) {
  const agent = request.headers.get("user-agent") ?? "";
  const accept = request.headers.get("accept") ?? "";
  const headers = {
    "cache-control": "public, max-age=300",
    vary: "User-Agent, Accept",
    "x-content-type-options": "nosniff",
  };
  if (/powershell/i.test(agent)) {
    return new Response(entry.ps1, { headers: { ...headers, "content-type": "text/plain; charset=utf-8" } });
  }
  if (accept.includes("text/html")) {
    return new Response(page(host, entry.program), {
      headers: { ...headers, "content-type": "text/html; charset=utf-8", "content-security-policy": "default-src 'none'" },
    });
  }
  return new Response(entry.sh, { headers: { ...headers, "content-type": "text/x-shellscript; charset=utf-8" } });
}

// install.ps1, the same for every caller: the Windows command names it.
function powershell(entry) {
  return new Response(entry.ps1, {
    headers: {
      "cache-control": "public, max-age=300",
      "x-content-type-options": "nosniff",
      "content-type": "text/plain; charset=utf-8",
    },
  });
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
  const platform = name.startsWith(`${program}-`) ? name.slice(program.length + 1).replace(/\.exe$/, "") : "";
  if (!Object.hasOwn(TARGETS, platform) || name.endsWith(".exe") !== platform.endsWith("-windows")) return plain(404, NOTHING);
  return await send(
    env,
    "SELECT digest, size, chunks, encoding FROM tools WHERE name = ?1 AND version = ?2 AND target = ?3",
    [program, serial, TARGETS[platform]],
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

// The page of a browser: plain text with the two commands. Only the host and the program of the table are in it,
// both checked when the table was made. Nothing of the request goes in, and it has no script.
function page(host, program) {
  return `<!doctype html>
<html lang="en">
<head><meta charset="utf-8"><title>Install ${program}</title></head>
<body>
<h1>Install ${program}</h1>
<p>On Linux and macOS, run this in a terminal. The script checks a signed manifest before it installs anything and needs no sudo.</p>
<pre>curl -fsSL https://${host}/install.sh | bash</pre>
<p>On Windows, run this in PowerShell.</p>
<pre>irm https://${host}/install.ps1 | iex</pre>
<p>To read the script first, fetch it without running it: <code>curl -fsSL https://${host}/install.sh</code></p>
</body>
</html>
`;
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
