// The Worker behind the "Get notified" form of azul.rs.
//
//   POST /subscribe   {"email", "product", "consent", "fill_ms", "website"} as JSON, or the same
//                     fields as a plain HTML form. Stores the address for the product.
//   OPTIONS /subscribe  the CORS preflight of the page.
//   GET /health       {ok, service, release}: which deploy answers.
//
// Only the origins in ALLOWED_ORIGINS may call it. The Worker stores the address, the product,
// the time and the version of the consent text. It stores no IP address and no user agent, and
// it never logs an address.

import {
  MAX_BODY_BYTES,
  MIN_FILL_MS,
  isConsentVersion,
  isProduct,
  normalizeEmail,
  parseOrigins,
  parseProducts,
  visitorKey,
} from "./validate.js";
import { storeSignup } from "./turso.js";

const DEFAULT_HOURLY_CAP = 600;

export default {
  async fetch(request, env) {
    try {
      return await handle(request, env);
    } catch (error) {
      // The class of the error says what broke. The message may hold an address or a host.
      console.error(`notify: ${error?.name ?? "error"}`);
      return json(503, { error: "unavailable" }, originOf(request, env));
    }
  },
};

async function handle(request, env) {
  const url = new URL(request.url);
  if (url.pathname === "/health" && (request.method === "GET" || request.method === "HEAD")) {
    return json(200, { ok: true, service: "notify", release: env.RELEASE ?? "" });
  }
  if (url.pathname !== "/subscribe") return json(404, { error: "not_found" });
  const origin = originOf(request, env);

  if (request.method === "OPTIONS") {
    if (origin === null) return json(403, { error: "forbidden" });
    return new Response(null, {
      status: 204,
      headers: {
        ...headersFor(origin),
        "Access-Control-Allow-Methods": "POST, OPTIONS",
        "Access-Control-Allow-Headers": "Content-Type",
        "Access-Control-Max-Age": "86400",
      },
    });
  }
  if (request.method !== "POST") return json(405, { error: "method_not_allowed" }, origin, { Allow: "POST, OPTIONS" });
  if (origin === null) return json(403, { error: "forbidden" });

  if (!(await withinRate(request, env))) {
    return json(429, { error: "rate_limited" }, origin, { "Retry-After": "60" });
  }

  const type = (request.headers.get("Content-Type") ?? "").split(";")[0].trim().toLowerCase();
  const isForm = type === "application/x-www-form-urlencoded";
  if (type !== "application/json" && !isForm) return json(415, { error: "unsupported_media_type" }, origin);

  const raw = await readBody(request);
  if (raw === null) return json(413, { error: "payload_too_large" }, origin);
  const fields = parseFields(raw, isForm);
  if (fields === null) return answer(isForm, origin, 400, { error: "invalid_request" });

  // A person never sees the honeypot field. A robot that fills it gets the answer of a success.
  const trap = fields.get("website");
  if (trap !== undefined && trap !== "" && trap !== null) return answer(isForm, origin, 200, { ok: true });

  const email = normalizeEmail(fields.get("email"));
  if (email === null) return answer(isForm, origin, 400, { error: "invalid_email" });
  const product = fields.get("product");
  if (!isProduct(product, parseProducts(env.PRODUCTS))) return answer(isForm, origin, 400, { error: "invalid_product" });
  const consentVersion = fields.get("consent");
  if (!isConsentVersion(consentVersion)) return answer(isForm, origin, 400, { error: "invalid_consent" });
  if (!isForm) {
    const fill = fields.get("fill_ms");
    if (typeof fill !== "number" || !Number.isFinite(fill)) return answer(isForm, origin, 400, { error: "invalid_request" });
    if (fill < MIN_FILL_MS) return answer(isForm, origin, 400, { error: "too_fast" });
  }

  const cap = Number.parseInt(env.MAX_SIGNUPS_PER_HOUR, 10) || DEFAULT_HOURLY_CAP;
  const outcome = await storeSignup(env, { email, product, consentVersion }, cap);
  if (outcome === "full") return answer(isForm, origin, 503, { error: "unavailable" }, { "Retry-After": "600" });
  // "stored" and "known" look the same: nobody learns which addresses are on the list.
  return answer(isForm, origin, 200, { ok: true });
}

/** The request's Origin when the list names it, else null. */
function originOf(request, env) {
  const origin = request.headers.get("Origin");
  return origin !== null && parseOrigins(env.ALLOWED_ORIGINS).has(origin) ? origin : null;
}

function headersFor(origin, extra = {}) {
  const headers = {
    "Cache-Control": "no-store",
    "X-Content-Type-Options": "nosniff",
    Vary: "Origin",
    ...extra,
  };
  if (origin !== null) headers["Access-Control-Allow-Origin"] = origin;
  return headers;
}

function json(status, body, origin = null, extra = {}) {
  return new Response(JSON.stringify(body), {
    status,
    headers: headersFor(origin, { "Content-Type": "application/json; charset=utf-8", ...extra }),
  });
}

/**
 * The answer to a signup. A script gets JSON. A plain form gets a redirect to the form's own
 * page, which shows the result through its fragment. The target is built from an origin the list
 * names, so the redirect cannot leave the site.
 */
function answer(isForm, origin, status, body, extra = {}) {
  if (!isForm) return json(status, body, origin, extra);
  const fragment = status === 200 ? "sent" : "failed";
  return new Response(null, {
    status: 303,
    headers: headersFor(origin, { Location: `${origin}/notify.html#${fragment}`, ...extra }),
  });
}

/** False when the visitor is over the limit. A broken limiter lets the request pass. */
async function withinRate(request, env) {
  if (!env.RATE_LIMIT) return true;
  try {
    const { success } = await env.RATE_LIMIT.limit({ key: visitorKey(request.headers.get("CF-Connecting-IP")) });
    return success;
  } catch {
    return true;
  }
}

/** The body as text, or null when it is larger than the limit. Reads no more than the limit. */
async function readBody(request) {
  const declared = request.headers.get("Content-Length");
  if (declared !== null && !(/^[0-9]+$/.test(declared) && Number(declared) <= MAX_BODY_BYTES)) return null;
  if (request.body === null) return "";
  const reader = request.body.getReader();
  const chunks = [];
  let size = 0;
  for (;;) {
    const { done, value } = await reader.read();
    if (done) break;
    size += value.byteLength;
    if (size > MAX_BODY_BYTES) {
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
  // Bytes that are not UTF-8 become U+FFFD and fail the checks of the fields.
  return new TextDecoder().decode(bytes);
}

/** The fields of the body as a Map, or null when the body is not a flat object or form. */
function parseFields(raw, isForm) {
  if (isForm) {
    const fields = new Map();
    for (const [key, value] of new URLSearchParams(raw)) if (!fields.has(key)) fields.set(key, value);
    return fields;
  }
  let data;
  try {
    data = JSON.parse(raw);
  } catch {
    return null;
  }
  if (data === null || typeof data !== "object" || Array.isArray(data)) return null;
  return new Map(Object.entries(data));
}
