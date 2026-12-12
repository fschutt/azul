// https://tools.azlin.io, the tool store of AzCI.
//
//   GET /v1/index.json           every tool in the store
//   GET /v1/blobs/sha384-<hex>   the bytes of one tool, up to 1 MiB for each Range request
//
// These are the paths of a tool store in a folder. The database behind them can be
// swapped for something else without a new AzCI.

import { Buffer } from "node:buffer";

const MOST_BYTES = 1024 * 1024;
const BLOB = /^\/v1\/blobs\/sha384-([0-9a-f]{96})$/;

export default {
  async fetch(request, env, ctx) {
    if (request.method !== "GET") return plain(405, "Only GET is served here.");
    const caller = request.headers.get("cf-connecting-ip") ?? "unknown";
    if (!(await env.LIMITER.limit({ key: caller })).success) {
      return plain(429, "Too many requests. Try again in a minute.", { "retry-after": "60" });
    }
    const { pathname } = new URL(request.url);
    try {
      if (pathname === "/v1/index.json") return await index(request, env, ctx);
      const blob = BLOB.exec(pathname);
      if (blob) return await part(request, env, ctx, `sha384:${blob[1]}`);
    } catch (error) {
      console.error(error.message);
      return plain(502, "The tool store cannot be reached. Try again later.");
    }
    return plain(404, "There is nothing here.");
  },
};

async function index(request, env, ctx) {
  const key = new Request(new URL("/v1/index.json", request.url));
  const cached = await caches.default.match(key);
  if (cached) return cached;
  const rows = await query(env, "SELECT * FROM tools ORDER BY name, version, target");
  const tools = rows.map(publicRow);
  const response = Response.json(
    { format: 1, tools, tables: {} },
    { headers: { "cache-control": "public, max-age=60" } },
  );
  ctx.waitUntil(caches.default.put(key, response.clone()));
  return response;
}

// What anyone may read about a tool. The reasons for a patch, the smoke test and how the
// tool was built stay in the database. The patches, their digests and the upstream
// links are all here, so a tool can be checked against its sources.
function publicRow(row) {
  const { source, smoke, ...shown } = row;
  try {
    const provenance = JSON.parse(shown.provenance);
    for (const patch of provenance.patches ?? []) delete patch.why;
    shown.provenance = JSON.stringify(provenance);
  } catch {
    shown.provenance = JSON.stringify({ base: {}, patches: [] });
  }
  return shown;
}

// Some bytes of one tool. A digest always names the same bytes, so they are cached for
// good and the database is asked once.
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
    // The rows that hold these bytes. All chunks of a file but the last one are as long
    // as the first one.
    const rows = await query(
      env,
      `SELECT t.size AS size, f.chunk AS chunk, c.seq AS seq, c.data AS data
       FROM (SELECT size FROM tools WHERE digest = ?1 LIMIT 1) AS t
       JOIN (SELECT length(data) AS chunk FROM chunks WHERE digest = ?1 AND seq = 0) AS f
       LEFT JOIN chunks AS c
         ON c.digest = ?1 AND c.seq BETWEEN ?2 / f.chunk AND ?3 / f.chunk
       ORDER BY c.seq`,
      [digest, first, last],
    );
    if (rows.length === 0) return plain(404, "There is no such tool.");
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
  return new Response(`${text}\n`, { status, headers });
}
