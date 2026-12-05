// The one statement pair the Worker sends to Turso, over the libsql HTTP pipeline API.
// No client library: a typed JSON body and a bearer token. Every value travels as an argument.

const DEFAULT_TIMEOUT_MS = 5000;

const COUNT_SQL = "SELECT count(*) FROM subscribers WHERE created_at >= ?";

// The condition holds the table at the hourly cap. A repeated pair changes no row.
const INSERT_SQL =
  "INSERT INTO subscribers (email, product, created_at, consent_version) " +
  "SELECT ?, ?, ?, ? " +
  "WHERE (SELECT count(*) FROM subscribers WHERE created_at >= ?) < ? " +
  "ON CONFLICT (email, product) DO NOTHING";

const text = (value) => ({ type: "text", value });
const integer = (value) => ({ type: "integer", value: String(value) });

/** The pipeline URL for a database URL (`libsql://...` or `https://...`), or null. */
export function pipelineUrl(raw) {
  let url;
  try {
    url = new URL(String(raw).replace(/^libsql:/, "https:"));
  } catch {
    return null;
  }
  const loopback = url.hostname === "127.0.0.1" || url.hostname === "localhost";
  if (url.protocol !== "https:" && !(loopback && url.protocol === "http:")) return null;
  return new URL("/v2/pipeline", url.origin).toString();
}

/**
 * Stores one signup. Resolves to "stored", "known" (the pair exists) or "full" (the hourly cap
 * is reached). Rejects when the database cannot be reached or answers with anything else.
 */
export async function storeSignup(env, signup, cap, now = new Date()) {
  const endpoint = pipelineUrl(env.TURSO_URL);
  if (endpoint === null || !env.TURSO_AUTH_TOKEN) throw new Error("database not configured");
  const hourAgo = new Date(now.getTime() - 3600 * 1000).toISOString();
  const body = {
    requests: [
      { type: "execute", stmt: { sql: COUNT_SQL, args: [text(hourAgo)] } },
      {
        type: "execute",
        stmt: {
          sql: INSERT_SQL,
          args: [
            text(signup.email),
            text(signup.product),
            text(now.toISOString()),
            text(signup.consentVersion),
            text(hourAgo),
            integer(cap),
          ],
        },
      },
      { type: "close" },
    ],
  };
  const response = await fetch(endpoint, {
    method: "POST",
    headers: {
      Authorization: `Bearer ${env.TURSO_AUTH_TOKEN}`,
      "Content-Type": "application/json",
    },
    body: JSON.stringify(body),
    // Workers do not know the redirect mode "error". "manual" returns a redirect as a 3xx answer.
    // That answer fails the check below, so the token never reaches another address.
    redirect: "manual",
    signal: AbortSignal.timeout(Number.parseInt(env.DB_TIMEOUT_MS, 10) || DEFAULT_TIMEOUT_MS),
  });
  if (!response.ok) throw new Error(`database answered ${response.status}`);
  const { results } = await response.json();
  if (!Array.isArray(results) || results.length < 2 || results.some((r) => r?.type !== "ok")) {
    throw new Error("database refused the statements");
  }
  const recent = Number(results[0].response?.result?.rows?.[0]?.[0]?.value);
  const changed = Number(results[1].response?.result?.affected_row_count);
  if (!Number.isFinite(recent) || !Number.isFinite(changed)) throw new Error("unexpected answer");
  if (recent >= cap) return "full";
  return changed > 0 ? "stored" : "known";
}
