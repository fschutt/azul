// Checks on the fields of a signup. Pure functions: no network, no environment.

export const MAX_BODY_BYTES = 2048;
export const MAX_EMAIL_LENGTH = 254;
// A person needs more than this to open the form and type an address.
export const MIN_FILL_MS = 800;

const SLUG = /^[a-z0-9][a-z0-9-]{0,39}$/;
const CONSENT_VERSION = /^[A-Za-z0-9._-]{1,32}$/;
// The characters RFC 5322 allows in an unquoted local part. No quotes, comments, spaces or
// line breaks, so an address can never carry a second header line.
const LOCAL_PART = /^[a-z0-9!#$%&'*+/=?^_`{|}~-]+(?:\.[a-z0-9!#$%&'*+/=?^_`{|}~-]+)*$/;
const DOMAIN_LABEL = /^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$/;
const UNICODE_HOST = /^[\p{L}\p{N}.-]+$/u;

/** The address in lower case without surrounding space, or null when it is not an address. */
export function normalizeEmail(raw) {
  if (typeof raw !== "string") return null;
  const email = raw.trim().toLowerCase();
  if (email.length < 3 || email.length > MAX_EMAIL_LENGTH) return null;
  const at = email.indexOf("@");
  if (at < 1 || at !== email.lastIndexOf("@")) return null;
  const local = email.slice(0, at);
  if (local.length > 64 || !LOCAL_PART.test(local)) return null;
  const domain = asciiDomain(email.slice(at + 1));
  if (domain === null || domain.length > 253) return null;
  const labels = domain.split(".");
  if (labels.length < 2 || !labels.every((label) => DOMAIN_LABEL.test(label))) return null;
  if (/^[0-9]+$/.test(labels[labels.length - 1])) return null;
  const normalized = `${local}@${domain}`;
  return normalized.length <= MAX_EMAIL_LENGTH ? normalized : null;
}

/** The domain with every non-ASCII label converted to punycode, or null. */
function asciiDomain(domain) {
  if (/^[\x00-\x7f]*$/.test(domain)) return domain;
  if (!UNICODE_HOST.test(domain)) return null;
  try {
    return new URL(`http://${domain}`).hostname;
  } catch {
    return null;
  }
}

/** True when `slug` is a product slug the list names, or "blog". */
export function isProduct(slug, products) {
  return typeof slug === "string" && SLUG.test(slug) && (slug === "blog" || products.has(slug));
}

/** The slugs of a comma separated list. Entries that are not slugs are dropped. */
export function parseProducts(list) {
  return new Set(
    String(list ?? "")
      .split(",")
      .map((s) => s.trim())
      .filter((s) => SLUG.test(s)),
  );
}

/** The origins of a comma separated list, as the exact strings a browser sends. */
export function parseOrigins(list) {
  return new Set(
    String(list ?? "")
      .split(",")
      .map((s) => s.trim())
      .filter(Boolean),
  );
}

export function isConsentVersion(value) {
  return typeof value === "string" && CONSENT_VERSION.test(value);
}

/**
 * The key a visitor is counted under. An IPv4 address stands for itself. An IPv6 address stands
 * for its /64 network, because one person owns a whole /64 and can change the rest at will. The
 * key lives only in the rate limiter. It is never stored or logged.
 */
export function visitorKey(ip) {
  if (!ip) return "unknown";
  ip = ip.toLowerCase();
  if (!ip.includes(":") || ip.includes(".")) return ip;
  const [head, tail, extra] = ip.split("::");
  if (extra !== undefined) return ip;
  const front = head === "" ? [] : head.split(":");
  const back = tail === undefined || tail === "" ? [] : tail.split(":");
  const missing = 8 - front.length - back.length;
  if (tail === undefined ? front.length !== 8 : missing < 1) return ip;
  const groups = tail === undefined ? front : [...front, ...Array(missing).fill("0"), ...back];
  return `${groups.slice(0, 4).join(":")}::/64`;
}
