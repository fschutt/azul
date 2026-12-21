// The signing service of Azlin Workspace as a Cloudflare Worker. The routes and the answers are those of the program
// (../src/service.rs), so the app cannot tell them apart:
//
//   POST /domainconnect/sign   {"format":1,"query":"..."} -> {"format":1,"signatures":[{"algorithm","key","sig"}]}
//   GET  /healthz              {"ok":true,"keys":[...],"release"}: which keys, no counts (a Worker has no memory of its own)
//   the logo, the return page and the front page are the files of ../site, served by Cloudflare.
//
// The key is a secret of the Worker. WebCrypto holds it as a key that cannot be read back, and signs in constant time.
// Nothing of a query is kept or logged: it holds the domain and the server address of a customer.

import { Refusal, checkQuery } from "./policy.js";

const FORMAT = 1;
const MAX_REQUEST_BYTES = 8 * 1024;
const MIN_BITS = 2048;
const MAX_BITS = 4096;
/** The secrets that may hold a key, and the name of each in DNS and in the link. */
const SLOTS = [1, 2, 3, 4].map((n) => ({ secret: `SIGNER_KEY_V${n}`, name: `_dcpubkeyv${n}` }));
const RSA = { name: "RSASSA-PKCS1-v1_5", hash: "SHA-256" };

/** The imported keys of this isolate, by the environment they came from. */
const imported = new WeakMap();

export default {
  async fetch(request, env) {
    try {
      return await handle(request, env);
    } catch (error) {
      // The class says what broke. The message could hold a part of a query or of a key.
      console.error(`signer: ${error?.name ?? "error"}`);
      return json(500, { error: "internal" });
    }
  },
};

async function handle(request, env) {
  const { pathname } = new URL(request.url);
  if (pathname === "/healthz") {
    if (request.method !== "GET" && request.method !== "HEAD") return plain(405, { Allow: "GET, HEAD" });
    const keys = (await keysOf(env)).map(({ name, bits }) => ({ name, algorithm: "rsa-sha256", bits }));
    return json(200, { ok: keys.length > 0, service: "signer", release: env.RELEASE ?? "", keys });
  }
  if (pathname !== "/domainconnect/sign") return plain(404);
  if (request.method !== "POST") return plain(405, { Allow: "POST" });
  if (!(request.headers.get("Content-Type") ?? "").trim().toLowerCase().startsWith("application/json")) return json(415, { error: "content-type" });
  const body = await readBody(request);
  if (body === null) return json(413, { error: "too-large" });
  let asked;
  try {
    asked = JSON.parse(new TextDecoder("utf-8", { fatal: true }).decode(body));
  } catch {
    asked = null;
  }
  const { format, query } = asked !== null && typeof asked === "object" ? asked : {};
  if (!Number.isSafeInteger(format) || format < 0 || typeof query !== "string") return json(400, { error: "request" });
  if (format !== FORMAT) return json(400, { error: "format", supported: [FORMAT] });

  if (!(await withinRate(request, env))) return json(429, { error: "rate-limited", retry_after: 60 }, { "Retry-After": "60" });
  try {
    checkQuery(query);
  } catch (error) {
    if (!(error instanceof Refusal)) throw error;
    return json(400, { error: "refused", reason: error.reason, parameter: error.parameter });
  }
  const signatures = [];
  for (const { name, key } of await keysOf(env)) {
    const sig = await crypto.subtle.sign(RSA.name, key, new TextEncoder().encode(query));
    signatures.push({ algorithm: "rsa-sha256", key: name, sig: btoa(String.fromCharCode(...new Uint8Array(sig))) });
  }
  if (signatures.length === 0) return json(500, { error: "internal" });
  return json(200, { format: FORMAT, signatures });
}

/** The keys of the secrets, in the order of their names. */
function keysOf(env) {
  let keys = imported.get(env);
  if (!keys) {
    keys = Promise.all(
      SLOTS.filter(({ secret }) => env[secret]).map(async ({ secret, name }) => {
        const pkcs8 = Uint8Array.from(atob(env[secret].trim()), (c) => c.charCodeAt(0));
        const key = await crypto.subtle.importKey("pkcs8", pkcs8, RSA, false, ["sign"]);
        const bits = key.algorithm.modulusLength;
        if (bits < MIN_BITS || bits > MAX_BITS) throw new RangeError("the size of the key");
        return { name, key, bits };
      }),
    );
    imported.set(env, keys);
    keys.catch(() => imported.delete(env));
  }
  return keys;
}

/** False when the client is over the limit. A limiter that breaks refuses: a signature is worth more than an answer. */
async function withinRate(request, env) {
  try {
    return (await env.LIMITER.limit({ key: clientKey(request.headers.get("CF-Connecting-IP")) })).success;
  } catch {
    return false;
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

/** The body, or null when it is over the limit. Reads no more than the limit. */
async function readBody(request) {
  if (Number(request.headers.get("Content-Length") ?? 0) > MAX_REQUEST_BYTES) return null;
  if (request.body === null) return new Uint8Array(0);
  const reader = request.body.getReader();
  const chunks = [];
  let size = 0;
  for (;;) {
    const { done, value } = await reader.read();
    if (done) break;
    size += value.byteLength;
    if (size > MAX_REQUEST_BYTES) {
      await reader.cancel().catch(() => {});
      return null;
    }
    chunks.push(value);
  }
  const bytes = new Uint8Array(size);
  let at = 0;
  for (const chunk of chunks) {
    bytes.set(chunk, at);
    at += chunk.byteLength;
  }
  return bytes;
}

function json(status, body, extra = {}) {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json", "Cache-Control": "no-store", "X-Content-Type-Options": "nosniff", ...extra },
  });
}

const plain = (status, extra = {}) => new Response(null, { status, headers: { "X-Content-Type-Options": "nosniff", ...extra } });
