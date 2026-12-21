// The downloads of our releases, all under one address of ours.
//
//   GET, HEAD /dl/<app>/<file>   a file of the signed list: Range, ETag (its SHA-256), Repr-Digest
//   GET, HEAD /dl/list.json      the signed list itself
//   GET, HEAD /dl/list.json.sig  its signature (the release key)
//   GET, HEAD /health            {ok, service, release, list}: `list` is the serial number of the list
//
// The bytes come from the bucket. When the bucket has no copy, or one of the wrong size, they come from the GitHub
// release the list names. The Worker streams them itself: no answer redirects, and none names the other host.
// Whoever downloads checks the SHA-256 of the signed list. The Worker only checks the sizes, because it cannot take back
// bytes that it has sent.

import { LIST_KEY, MAX_LIST_BYTES, isPath, names, objectKey, parseRange, parseRepos, readBundle } from "./list.js";

const LIST_SECONDS = 60;
const ORIGIN_TIMEOUT_MS = 20_000;

/** The list as this isolate last read it, with the time. One entry for each bucket binding. */
const lists = new WeakMap();

export default {
  async fetch(request, env, ctx) {
    try {
      return await handle(request, env, ctx);
    } catch (error) {
      console.error(`downloads: ${error?.name ?? "error"}: ${String(error?.message).slice(0, 200)}`);
      return refuse(503, "The file is not available right now. Try again in a minute.", { "Retry-After": "60" });
    }
  },
};

async function handle(request, env, ctx) {
  const { pathname } = new URL(request.url);
  if (request.method !== "GET" && request.method !== "HEAD") return refuse(405, "Use GET.", { Allow: "GET, HEAD" });
  if (pathname === "/health") {
    const list = await currentList(env).catch(() => null);
    return bytes(request, JSON.stringify({ ok: true, service: "downloads", release: env.RELEASE ?? "", list: list?.serial ?? null }), "application/json");
  }
  if (!pathname.startsWith("/dl/")) return refuse(404, "There is nothing here.");
  if (!(await withinRate(request, env))) return refuse(429, "Too many requests. Try again in a minute.", { "Retry-After": "60" });

  const path = pathname.slice("/dl/".length);
  if (path === "list.json" || path === "list.json.sig") {
    const list = await currentList(env);
    if (list === null) return refuse(404, "There is no list yet.");
    return path === "list.json" ? bytes(request, list.text, "application/json") : bytes(request, list.sig, "application/octet-stream");
  }
  // A path of another form never reaches the bucket.
  if (!isPath(path)) return refuse(404, "There is no such file.");
  const list = await currentList(env);
  const file = list?.files.get(path);
  if (!file) return refuse(404, "There is no such file.");
  return serve(request, env, ctx, path, file);
}

async function serve(request, env, ctx, path, file) {
  const etag = `"${file.sha256}"`;
  const headers = {
    ETag: etag,
    // The name can get new bytes with the next release: a cache asks again, and mostly hears 304.
    "Cache-Control": "public, max-age=300",
    "Accept-Ranges": "bytes",
    "X-Content-Type-Options": "nosniff",
  };
  if (names(request.headers.get("If-None-Match"), etag)) return new Response(null, { status: 304, headers });

  const range = request.method === "GET" && rangeCounts(request, etag) ? parseRange(request.headers.get("Range"), file.size) : null;
  if (range === "unsatisfiable") {
    return refuse(416, "The file is shorter than that.", { "Content-Range": `bytes */${file.size}` });
  }
  const length = range ? range.end - range.start + 1 : file.size;
  Object.assign(headers, {
    "Content-Type": "application/octet-stream",
    "Content-Length": String(length),
    "Content-Disposition": `attachment; filename="${path.slice(path.indexOf("/") + 1)}"`,
    "Repr-Digest": `sha-256=:${base64OfHex(file.sha256)}:`,
  });
  if (range) headers["Content-Range"] = `bytes ${range.start}-${range.end}/${file.size}`;
  // The headers of a HEAD come from the list. It asks no origin.
  if (request.method === "HEAD") return new Response(null, { status: 200, headers });

  const body = (await fromBucket(env, file, range, length)) ?? (await fromRelease(env, file, range, length));
  if (body === null) {
    return refuse(503, "The file is not available right now. Try again in a minute.", { "Retry-After": "60" });
  }
  // A stream of fixed length: an origin that sends less breaks the download instead of ending it early.
  const { readable, writable } = new FixedLengthStream(length);
  ctx.waitUntil(body.pipeTo(writable).catch(() => {}));
  return new Response(readable, { status: range ? 206 : 200, headers });
}

/** With If-Range, a Range counts only while the client's copy is still the file. */
function rangeCounts(request, etag) {
  const condition = request.headers.get("If-Range");
  return condition === null || condition.trim() === etag;
}

async function fromBucket(env, file, range, length) {
  if (file.r2 !== true) return null;
  try {
    const object = await env.FILES.get(objectKey(file.sha256), range ? { range: { offset: range.start, length } } : undefined);
    if (object === null) return miss("the bucket has no copy");
    if (object.size !== file.size) {
      await object.body?.cancel();
      return miss("the copy in the bucket has another size");
    }
    return object.body;
  } catch (error) {
    return miss(`the bucket failed: ${error?.name}`);
  }
}

async function fromRelease(env, file, range, length) {
  const g = file.github;
  if (!g || !parseRepos(env.RELEASE_REPOS).has(g.repo)) return null;
  const base = env.RELEASE_ORIGIN || "https://github.com";
  // The limit is for the answer to begin. The download itself may take as long as it takes.
  const limit = new AbortController();
  const timer = setTimeout(() => limit.abort(), ORIGIN_TIMEOUT_MS);
  try {
    const answer = await fetch(`${base}/${g.repo}/releases/download/${encodeURIComponent(g.tag)}/${encodeURIComponent(g.name)}`, {
      headers: { "Accept-Encoding": "identity", "User-Agent": "azlin-downloads", ...(range ? { Range: `bytes=${range.start}-${range.end}` } : {}) },
      redirect: "follow",
      signal: limit.signal,
    });
    const right = range
      ? answer.status === 206 && answer.headers.get("Content-Range") === `bytes ${range.start}-${range.end}/${file.size}`
      : answer.status === 200;
    if (!right || Number(answer.headers.get("Content-Length")) !== length || answer.body === null) {
      await answer.body?.cancel();
      return miss(`the release answered ${answer.status}`);
    }
    return answer.body;
  } catch (error) {
    return miss(`the release failed: ${error?.name}`);
  } finally {
    clearTimeout(timer);
  }
}

function miss(why) {
  console.warn(`downloads: ${why}`);
  return null;
}

/** The list, read again after a minute. When the bucket fails or the new object is broken, the one before stays. */
async function currentList(env) {
  const known = lists.get(env.FILES);
  if (known && Date.now() - known.at < LIST_SECONDS * 1000) return known.list;
  let list = null;
  try {
    const object = await env.FILES.get(LIST_KEY);
    if (object !== null) {
      if (object.size > MAX_LIST_BYTES * 2) throw new Error("the list is too large");
      list = readBundle(await object.text(), parseRepos(env.RELEASE_REPOS));
    }
  } catch (error) {
    if (!known?.list) throw error;
    console.error(`downloads: the new list is not used: ${String(error?.message).slice(0, 200)}`);
    list = known.list;
  }
  lists.set(env.FILES, { at: Date.now(), list });
  return list;
}

/** False when the client is over the limit. A broken limiter lets the request pass. */
async function withinRate(request, env) {
  if (!env.LIMITER) return true;
  try {
    return (await env.LIMITER.limit({ key: clientKey(request.headers.get("CF-Connecting-IP")) })).success;
  } catch {
    return true;
  }
}

/** An IPv4 address as it is, an IPv6 address by its /64. The key lives in the limiter only. */
export function clientKey(ip) {
  if (!ip) return "unknown";
  const address = ip.toLowerCase();
  if (!address.includes(":") || address.includes(".")) return address;
  const [head, tail] = address.split("::");
  const front = head === "" ? [] : head.split(":");
  const back = tail ? tail.split(":") : [];
  const groups = tail === undefined ? front : [...front, ...Array(Math.max(0, 8 - front.length - back.length)).fill("0"), ...back];
  return `${groups.slice(0, 4).join(":")}::/64`;
}

function base64OfHex(hex) {
  return btoa(hex.replace(/../g, (pair) => String.fromCharCode(Number.parseInt(pair, 16))));
}

/** A small answer from memory. */
function bytes(request, body, type) {
  const data = typeof body === "string" ? new TextEncoder().encode(body) : body;
  return new Response(request.method === "HEAD" ? null : data, {
    headers: { "Content-Type": type, "Content-Length": String(data.byteLength), "Cache-Control": "no-cache", "X-Content-Type-Options": "nosniff" },
  });
}

function refuse(status, text, extra = {}) {
  return new Response(`${text}\n`, {
    status,
    headers: { "Content-Type": "text/plain; charset=utf-8", "Cache-Control": "no-store", "X-Content-Type-Options": "nosniff", ...extra },
  });
}
