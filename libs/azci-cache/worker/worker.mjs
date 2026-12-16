// https://cache.azlin.io, the compile cache of AzCI. The Worker only reads.
//
//   GET /v2/entries/pool/<key>      the signed entries kept for one key, a JSON array (one for each signer)
//   GET /v2/blobs/<id>/<seq>        one part of a file, at most 1 MiB of plain bytes; the answer says how many parts the file has
//                                   (x-azci-parts, kept in each part row, so a part is one row read). The body is the part as it is
//                                   stored: x-azci-encoding is `zstd` (one frame) or `identity`, x-azci-plain-size the bytes it holds
//                                   decoded. There is no content-encoding header. A part is named by the digest of its file, so it
//                                   never changes and is cached for good.
//   GET /v2/pool-list               the pool list in force: the text the release key signed
//   GET /v2/pool-list.sig           its signature (the binary signature set)
//   GET /v2/status.json             the fill, the quorum and the counts, as JSON
//   GET /                           the front page: what this host is, how full it is, what it holds for each crate
//
// Every answer carries x-azci-cache-fill: the percent of the database that is used (read from its size, looked up at most
// once a minute). A reader that sees it over 80 prints one line.
//
// The Worker has no write path. It holds the read-only token of the database (TURSO_READ_URL, TURSO_READ_TOKEN); the
// read-write token is used by `azci cache store` alone, from the machine of the owner. The Worker checks no signature: the
// reader does, with the release key it holds, and a database or a Worker that lies is refused there.

import { Buffer } from "node:buffer";

const KEY = "[0-9]{1,5}-[0-9a-f]{8,128}";
const ENTRY = new RegExp(`^/v2/entries/pool/(${KEY})$`);
const PART = new RegExp(`^/v2/blobs/(${KEY})/([0-9]{1,5})$`);
const FILL_SECONDS = 60;
const FRONT_SECONDS = 300;
const MOST_CRATES_SHOWN = 20;
const MISSING = "There is no such entry.";

export default {
  async fetch(request, env, ctx) {
    const { pathname } = new URL(request.url);
    const head = request.method === "HEAD" && pathname === "/";
    if (request.method !== "GET" && !head) return plain(405, "Only GET is served here.", { allow: "GET" });
    const caller = request.headers.get("cf-connecting-ip") ?? "unknown";
    if (!(await env.LIMITER.limit({ key: caller })).success) {
      return plain(429, "Too many requests. Try again in a minute.", { "retry-after": "60" });
    }
    let answer;
    try {
      answer = await route(request, env, ctx, pathname);
    } catch (error) {
      // the database is the one thing that can fail: a reader goes on without the cache
      answer = plain(502, "The database is not answering.");
      console.log(`database: ${error.message}`);
    }
    return withFill(answer, env, ctx);
  },

  async scheduled(event, env, ctx) {
    ctx.waitUntil(pruneHits(env).catch((error) => console.log(`hits: ${error.message}`)));
  },
};

async function route(request, env, ctx, pathname) {
  if (pathname === "/") return front(request, env, ctx);
  if (pathname === "/v2/status.json") return status(env, ctx);
  if (pathname === "/v2/pool-list" || pathname === "/v2/pool-list.sig") return poolList(env, pathname.endsWith(".sig"));
  const entry = ENTRY.exec(pathname);
  if (entry) return entries(env, ctx, entry[1]);
  const part = PART.exec(pathname);
  if (part) return blobPart(request, env, ctx, part[1], Number(part[2]));
  return plain(404, "There is no such path.");
}

// The signed documents of one key. Entries can be replaced and evicted, so they are cached for a minute only.
async function entries(env, ctx, key) {
  const rows = await query(env, "SELECT doc, bytes FROM entries WHERE namespace = 'pool' AND key = ?1 ORDER BY signer", [key]);
  if (rows.length === 0) return plain(404, MISSING);
  countHit(env, ctx, key);
  // x-azci-stored: the bytes the database keeps for each entry (its files as stored, and its document), in the order of the documents.
  // A reader that sees an entry that takes longer to fetch than it took to compile compiles the crate and does not ask for the files.
  return new Response(`[${rows.map((row) => row.doc).join(",")}]`, {
    headers: { "content-type": "application/json", "cache-control": "public, max-age=60", "x-azci-stored": rows.map((row) => String(row.bytes)).join(",") },
  });
}

// One hit of an entry is `n + 1` in the row of (day, key) of a SECOND database that holds the counters and no cache: the key of the
// entry and the UTC day, no address, no header, no name of a visitor. The Worker holds a write token of that database only (a leak of it
// can only edit counters) as TURSO_HITS_URL and TURSO_HITS_TOKEN; without them it does not count. The count runs in
// ctx.waitUntil after the answer is made and its failure is swallowed (one log line): a counter never delays or fails an answer.
// `azci cache evict` reads the sums of the last 90 days, on the machine of the owner; the cron below
// takes the rows older than that out.
async function countHit(env, ctx, key) {
  if (!env.TURSO_HITS_URL || !env.TURSO_HITS_TOKEN) return;
  const day = new Date().toISOString().slice(0, 10);
  ctx.waitUntil(
    hitsExecute(env, "INSERT INTO hits (day, key, n) VALUES (?1, ?2, 1) ON CONFLICT(day, key) DO UPDATE SET n = n + 1", [day, key]).catch((error) =>
      console.log(`hits: ${error.message}`),
    ),
  );
}

async function hitsExecute(env, sql, args) {
  const server = env.TURSO_HITS_URL.trim().replace(/^libsql:/, "https:").replace(/\/+$/, "");
  const response = await fetch(`${server}/v2/pipeline`, {
    method: "POST",
    headers: { authorization: `Bearer ${env.TURSO_HITS_TOKEN.trim()}` },
    body: JSON.stringify({ requests: [{ type: "execute", stmt: { sql, args: args.map(argument) } }, { type: "close" }] }),
  });
  if (!response.ok) throw new Error(`the counter database answered ${response.status}`);
  const [answer] = (await response.json()).results;
  if (answer.type !== "ok") throw new Error(answer.error.message);
}

// Once a day: the counters of days older than the 90 that count are taken out.
async function pruneHits(env) {
  if (!env.TURSO_HITS_URL || !env.TURSO_HITS_TOKEN) return;
  const oldest = new Date(Date.now() - 90 * 86400 * 1000).toISOString().slice(0, 10);
  await hitsExecute(env, "DELETE FROM hits WHERE day < ?1", [oldest]);
}

// One part of a blob. The id is the digest of the whole file, so the part is immutable: the cache of Cloudflare keeps it and
// the database is asked once.
async function blobPart(request, env, ctx, id, seq) {
  const key = new Request(new URL(request.url).toString());
  let found = await caches.default.match(key);
  if (!found) {
    const rows = await query(env, "SELECT data, parts, encoding, plain FROM blob_chunks WHERE id = ?1 AND seq = ?2", [id, seq]);
    if (rows.length === 0) return plain(404, "There is no such file part.");
    // The stored bytes go out as they are: the part is zstd or plain bytes in the row, named in x-azci-encoding, and the reader decodes it
    // into a buffer of x-azci-plain-size bytes. There is no content-encoding header, and no-transform keeps a cache or a proxy from
    // decoding or recoding it on the way.
    found = new Response(rows[0].data, {
      headers: {
        "content-type": "application/octet-stream",
        "cache-control": "public, max-age=31536000, immutable, no-transform",
        "x-azci-parts": String(rows[0].parts),
        "x-azci-encoding": String(rows[0].encoding),
        "x-azci-plain-size": String(rows[0].plain),
        "x-content-type-options": "nosniff",
      },
    });
    ctx.waitUntil(caches.default.put(key, found.clone()));
  }
  return found;
}

async function poolList(env, signature) {
  const [row] = await query(env, "SELECT serial, text, sig FROM pool_lists ORDER BY serial DESC LIMIT 1");
  if (!row) return plain(404, "There is no pool list yet.");
  const headers = { "cache-control": "public, max-age=60", "x-azci-serial": String(row.serial) };
  if (signature) {
    return new Response(Buffer.from(row.sig, "hex"), { headers: { ...headers, "content-type": "application/octet-stream" } });
  }
  return new Response(row.text, { headers: { ...headers, "content-type": "text/plain; charset=utf-8" } });
}

// How full the database is, as a percent. `null` while no cap is set. `azci cache store` writes `used_bytes` after every run, so
// this is a read of two rows and never a scan. The number is looked up once a minute.
async function fill(env, ctx) {
  const key = new Request("https://cache.azlin.io/__fill");
  const cached = await caches.default.match(key);
  if (cached) {
    const text = await cached.text();
    return text === "" ? null : Number(text);
  }
  const rows = await query(env, "SELECT name, value FROM settings WHERE name IN ('used_bytes', 'max_bytes')");
  const setting = Object.fromEntries(rows.map((row) => [row.name, Number(row.value)]));
  const max = Number(env.CACHE_STORE_MAX_BYTES || setting.max_bytes || 0);
  const percent = max > 0 ? Math.min(999, Math.round(((setting.used_bytes || 0) * 100) / max)) : null;
  ctx.waitUntil(
    caches.default.put(key, new Response(percent === null ? "" : String(percent), { headers: { "cache-control": `max-age=${FILL_SECONDS}` } })),
  );
  return percent;
}

async function withFill(answer, env, ctx) {
  let percent = null;
  try {
    percent = await fill(env, ctx);
  } catch {
    // no fill header when the database does not answer
  }
  if (percent === null) return answer;
  const headers = new Headers(answer.headers);
  headers.set("x-azci-cache-fill", String(percent));
  return new Response(answer.body, { status: answer.status, headers });
}

async function numbers(env) {
  const [counts] = await query(
    env,
    `SELECT (SELECT COUNT(*) FROM entries WHERE namespace = 'pool') AS entries,
            (SELECT COUNT(*) FROM blob_files) AS blobs, (SELECT COALESCE(SUM(stored), 0) FROM blob_files) AS blob_bytes,
            (SELECT COALESCE(SUM(size), 0) FROM blob_files) AS blob_plain_bytes,
            (SELECT COUNT(*) FROM evicted) AS evictions,
            (SELECT value FROM settings WHERE name = 'cutoff') AS cutoff,
            (SELECT value FROM settings WHERE name = 'quorum') AS quorum,
            (SELECT value FROM settings WHERE name = 'capacity_epoch') AS epoch,
            (SELECT COALESCE(MAX(serial), 0) FROM pool_lists) AS pool_serial`,
  );
  const crates = await query(
    env,
    `SELECT crate, COUNT(*) AS entries, MAX(compile_ms) AS slowest_ms
     FROM entries WHERE namespace = 'pool' GROUP BY crate ORDER BY entries DESC, crate LIMIT ${MOST_CRATES_SHOWN}`,
  );
  return { ...counts, crates };
}

async function status(env, ctx) {
  const data = await numbers(env);
  const percent = await fill(env, ctx);
  return new Response(JSON.stringify({ format: 2, fill_percent: percent, hits: "counted for each entry key and day in a second database; azci cache store reads the sums", ...data }), {
    headers: { "content-type": "application/json", "cache-control": `public, max-age=${FRONT_SECONDS}` },
  });
}

async function front(request, env, ctx) {
  const key = new Request(new URL(request.url).toString());
  const cached = await caches.default.match(key);
  if (cached) return request.method === "HEAD" ? new Response(null, cached) : cached;
  const data = await numbers(env);
  const percent = await fill(env, ctx);
  const response = new Response(page(data, percent), {
    headers: {
      "content-type": "text/html; charset=utf-8",
      "cache-control": `public, max-age=${FRONT_SECONDS}`,
      "content-security-policy": "default-src 'none'; style-src 'unsafe-inline'",
      "x-content-type-options": "nosniff",
    },
  });
  ctx.waitUntil(caches.default.put(key, response.clone()));
  return request.method === "HEAD" ? new Response(null, response) : response;
}

const escaped = (text) => String(text).replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]);
const megabytes = (bytes) => `${(Number(bytes) / (1024 * 1024)).toFixed(1)} MB`;

// What the host says about itself. Only the namespace pool is counted here; a private namespace has no page.
function page(data, percent) {
  const rows = data.crates.map((c) => `<tr><td>${escaped(c.crate)}</td><td>${c.entries}</td><td>${(c.slowest_ms / 1000).toFixed(1)} s</td></tr>`).join("\n");
  const full = percent === null ? "not set" : `${percent} percent`;
  return `<!doctype html>
<html lang="en"><head><meta charset="utf-8"><title>cache.azlin.io</title>
<meta name="viewport" content="width=device-width, initial-scale=1">
<style>body{font:16px/1.5 system-ui,sans-serif;max-width:46rem;margin:2rem auto;padding:0 1rem}table{border-collapse:collapse}td,th{padding:.2rem .8rem;text-align:left;border-bottom:1px solid #8884}code{background:#8882;padding:0 .2rem}</style></head>
<body>
<h1>cache.azlin.io</h1>
<p>The compile cache of AzCI. When a build compiles a crate of crates.io, AzCI first asks here whether the same compile was made before, with the same compiler, the same sources and the same flags. If it was, AzCI takes the files and saves the compile time.</p>
<h2>What it does for you</h2>
<p>It answers requests to read. The Worker stores no address and no name of a visitor. For each entry that is asked for it adds one to a count that is kept for the key of the entry and the day, which AzCI uses to evict the entries nobody asks for. Cloudflare, which runs the Worker, may keep request logs of its own with the address and time of a request. Every entry is signed by a key that the pool list names, and the pool list is signed by the release key. AzCI checks the signatures and the digest of every file before it writes a file, so this host cannot make a build use a wrong file. If this host is slow or down, the build compiles as it always did.</p>
<h2>Now</h2>
<ul>
<li>Database in use: ${escaped(full)} of its capacity, counted in stored bytes (the files as zstd parts, not their plain size). Over 80 percent AzCI says so in one line.</li>
<li>Entries: ${data.entries}. Files: ${data.blobs} (${megabytes(data.blob_plain_bytes)} plain, ${megabytes(data.blob_bytes)} stored bytes, zstd per part).</li>
<li>Quorum in force: ${escaped(data.quorum)} (the number of signers that must have made the same files). It is 1 while the owner is the only writer.</li>
<li>Pool list serial: ${data.pool_serial}. Capacity epoch: ${escaped(data.epoch)}.</li>
<li>Evictions: ${data.evictions}. Entries that save little time go first; the cutoff of the last pass is ${escaped(data.cutoff)}.</li>
<li>Hits: counted for each entry key and day, in a second database that holds counters only. AzCI reads the sums of the last 90 days when it evicts, so the entries that nobody asks for go first.</li>
</ul>
<h2>The crates with the most entries</h2>
<table><tr><th>crate</th><th>entries</th><th>slowest compile</th></tr>
${rows}
</table>
<h2>How to check it</h2>
<p><code>azci cache stats</code> prints the id of the release key of your AzCI. <code>azci cache pool-list verify FILE SIG</code> checks a pool list. The plain files are at <code>/v2/pool-list</code> and <code>/v2/pool-list.sig</code>.</p>
</body></html>
`;
}

// One read from the Turso database. This is the only code that knows what is behind the paths above.
async function query(env, sql, args = []) {
  const server = env.TURSO_READ_URL.trim().replace(/^libsql:/, "https:").replace(/\/+$/, "");
  const response = await fetch(`${server}/v2/pipeline`, {
    method: "POST",
    headers: { authorization: `Bearer ${env.TURSO_READ_TOKEN.trim()}` },
    body: JSON.stringify({ requests: [{ type: "execute", stmt: { sql, args: args.map(argument) } }, { type: "close" }] }),
  });
  if (!response.ok) throw new Error(`the database answered ${response.status}`);
  const [answer] = (await response.json()).results;
  if (answer.type !== "ok") throw new Error(answer.error.message);
  const { cols, rows } = answer.response.result;
  return rows.map((row) => Object.fromEntries(row.map((cell, i) => [cols[i].name, value(cell)])));
}

function argument(given) {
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
