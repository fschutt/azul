import { test, before, after, beforeEach } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

import worker from "../worker.js";
import { pipelineUrl } from "../turso.js";
import { startFakeTurso, MIGRATION } from "./fake_turso.js";

const ORIGIN = "https://azul.rs";
const ENDPOINT = "https://notify.example.workers.dev/subscribe";

let fake;
let logged;
const realConsole = { log: console.log, info: console.info, warn: console.warn, error: console.error };

before(async () => {
  fake = await startFakeTurso();
  // Everything the Worker prints goes here, so a test can look for an address in the logs.
  logged = [];
  for (const name of Object.keys(realConsole)) console[name] = (...args) => logged.push(args.join(" "));
});

after(async () => {
  Object.assign(console, realConsole);
  await fake.close();
});

beforeEach(() => {
  fake.db.exec("DELETE FROM subscribers");
  fake.requests.length = 0;
  fake.fail = null;
  fake.redirectTo = null;
  fake.delayMs = 0;
  fake.token = "test-token";
  logged.length = 0;
});

function env(extra = {}) {
  return {
    ALLOWED_ORIGINS: ORIGIN,
    PRODUCTS: "ui,workspace,storage",
    MAX_SIGNUPS_PER_HOUR: "600",
    TURSO_URL: fake.url,
    TURSO_AUTH_TOKEN: "test-token",
    ...extra,
  };
}

const valid = (extra = {}) => ({
  email: "ada@example.com",
  product: "ui",
  consent: "1",
  fill_ms: 4000,
  website: "",
  ...extra,
});

function post(body, { origin = ORIGIN, type = "application/json", headers = {} } = {}) {
  const all = { "Content-Type": type, ...headers };
  if (origin !== null) all.Origin = origin;
  const text = typeof body === "string" ? body : JSON.stringify(body);
  return new Request(ENDPOINT, { method: "POST", headers: all, body: text });
}

const form = (fields) => new URLSearchParams(fields).toString();

async function call(request, environment = env()) {
  const response = await worker.fetch(request, environment);
  const text = await response.text();
  let json = null;
  try {
    json = JSON.parse(text);
  } catch {}
  return { response, status: response.status, text, json };
}

// ---- a valid signup -------------------------------------------------------------------------

test("a valid signup is stored with its product, time and consent version", async () => {
  const before = Date.now();
  const { status, json, response } = await call(post(valid()));
  assert.equal(status, 200);
  assert.deepEqual(json, { ok: true });
  const rows = fake.rows();
  assert.equal(rows.length, 1);
  assert.equal(rows[0].email, "ada@example.com");
  assert.equal(rows[0].product, "ui");
  assert.equal(rows[0].consent_version, "1");
  assert.equal(rows[0].confirmed_at, null);
  const stored = Date.parse(rows[0].created_at);
  assert.ok(stored >= before - 1000 && stored <= Date.now() + 1000);
  assert.equal(response.headers.get("Access-Control-Allow-Origin"), ORIGIN);
  assert.equal(response.headers.get("Cache-Control"), "no-store");
  assert.equal(response.headers.get("X-Content-Type-Options"), "nosniff");
  assert.match(response.headers.get("Vary"), /Origin/);
});

test("the address is trimmed and lower-cased", async () => {
  await call(post(valid({ email: "  Ada.Lovelace+News@Example.COM \n" })));
  assert.equal(fake.rows()[0].email, "ada.lovelace+news@example.com");
});

test("the product blog is accepted without being in the list", async () => {
  const { status } = await call(post(valid({ product: "blog" })), env({ PRODUCTS: "" }));
  assert.equal(status, 200);
  assert.equal(fake.rows()[0].product, "blog");
});

test("an address with an international domain is stored in punycode", async () => {
  await call(post(valid({ email: "ada@bücher.example" })));
  assert.equal(fake.rows()[0].email, "ada@xn--bcher-kva.example");
});

test("the statements use typed arguments and the address is not part of the SQL", async () => {
  await call(post(valid({ email: "o'brien@example.com" })));
  assert.equal(fake.rows()[0].email, "o'brien@example.com");
  const [request] = fake.requests;
  assert.equal(request.authorization, "Bearer test-token");
  const body = JSON.parse(request.body);
  for (const r of body.requests.filter((r) => r.type === "execute")) {
    assert.ok(!r.stmt.sql.includes("brien"), "the address must travel as an argument");
    assert.ok(r.stmt.args.every((a) => ["text", "integer"].includes(a.type)));
  }
  assert.equal(fake.db.prepare("SELECT count(*) AS n FROM subscribers").get().n, 1);
});

// ---- a repeated signup ----------------------------------------------------------------------

test("a repeated pair is not an error and the answer does not change", async () => {
  const first = await call(post(valid()));
  const second = await call(post(valid({ email: "ADA@example.com" })));
  assert.equal(second.status, first.status);
  assert.equal(second.text, first.text);
  assert.equal(fake.rows().length, 1);
});

test("the same address may sign up for a second product", async () => {
  await call(post(valid()));
  await call(post(valid({ product: "workspace" })));
  assert.deepEqual(
    fake.rows().map((r) => r.product),
    ["ui", "workspace"],
  );
});

// ---- fields that are wrong ------------------------------------------------------------------

const BAD_ADDRESSES = [
  "",
  "ada",
  "ada@",
  "@example.com",
  "ada@example",
  "ada@@example.com",
  "ada@exa mple.com",
  "ada lovelace@example.com",
  "ada@example..com",
  "ada@-example.com",
  "ada@example-.com",
  "ada@example.123",
  ".ada@example.com",
  "ada.@example.com",
  "a..da@example.com",
  '"ada"@example.com',
  "<ada@example.com>",
  "ada@example.com,eve@example.com",
  "ada@example.com;eve@example.com",
  "ada@example.com\r\nBcc: eve@example.com",
  "ada@example.com\nBcc: eve@example.com",
  "ada\u0000@example.com",
  "ada@example.com/evil",
  "ada@exaämple.com/evil",
  "'; DROP TABLE subscribers; --@example.com",
  `${"a".repeat(65)}@example.com`,
  `ada@${"a".repeat(64)}.com`,
  `${"a".repeat(64)}@${"b".repeat(63)}.${"c".repeat(63)}.${"d".repeat(63)}.${"e".repeat(60)}.com`,
  42,
  null,
  ["ada@example.com"],
  { email: "ada@example.com" },
];

test("a bad address is a 400 and nothing is stored", async () => {
  for (const email of BAD_ADDRESSES) {
    const { status, json } = await call(post(valid({ email })));
    assert.equal(status, 400, JSON.stringify(email));
    assert.deepEqual(json, { error: "invalid_email" }, JSON.stringify(email));
  }
  assert.equal(fake.rows().length, 0);
  assert.equal(fake.requests.length, 0, "the database must not be asked");
});

test("an address missing from the body is a 400", async () => {
  const { email, ...rest } = valid();
  const { status, json } = await call(post(rest));
  assert.equal(status, 400);
  assert.deepEqual(json, { error: "invalid_email" });
});

test("an unknown product is a 400", async () => {
  for (const product of ["", "nope", "UI", "ui ", "ui,workspace", "ui'; DROP TABLE subscribers; --", "__proto__", 7, null, ["ui"]]) {
    const { status, json } = await call(post(valid({ product })));
    assert.equal(status, 400, JSON.stringify(product));
    assert.deepEqual(json, { error: "invalid_product" });
  }
  assert.equal(fake.rows().length, 0);
});

test("a consent version that is missing or not a version is a 400", async () => {
  for (const consent of [undefined, "", "a b", "x".repeat(33), "1;2", 1, null]) {
    const { status, json } = await call(post(valid({ consent })));
    assert.equal(status, 400, JSON.stringify(consent));
    assert.deepEqual(json, { error: "invalid_consent" });
  }
});

test("a signup sent in under a second is refused, and one without a time is a 400", async () => {
  const fast = await call(post(valid({ fill_ms: 120 })));
  assert.equal(fast.status, 400);
  assert.deepEqual(fast.json, { error: "too_fast" });
  for (const fill_ms of [undefined, "4000", null, NaN]) {
    const { status, json } = await call(post(valid({ fill_ms })));
    assert.equal(status, 400);
    assert.deepEqual(json, { error: "invalid_request" });
  }
  assert.equal(fake.rows().length, 0);
});

test("a body that is not a JSON object is a 400", async () => {
  for (const body of ["", "{", "[]", "null", '"text"', "42", "ÿþ"]) {
    const { status, json } = await call(post(body));
    assert.equal(status, 400, JSON.stringify(body));
    assert.deepEqual(json, { error: "invalid_request" });
  }
});

// ---- the honeypot ---------------------------------------------------------------------------

test("a filled honeypot looks like a success and stores nothing", async () => {
  for (const website of ["https://spam.example", "x", 1, true, ["a"]]) {
    const { status, json } = await call(post(valid({ website })));
    assert.equal(status, 200);
    assert.deepEqual(json, { ok: true });
  }
  assert.equal(fake.rows().length, 0);
  assert.equal(fake.requests.length, 0, "the database must not be asked");
});

test("an empty or missing honeypot is fine", async () => {
  const { website, ...without } = valid();
  assert.equal((await call(post(without))).status, 200);
  assert.equal((await call(post(valid({ email: "b@example.com", website: null })))).status, 200);
});

// ---- the origin -----------------------------------------------------------------------------

test("a wrong or missing origin is a 403 without CORS headers", async () => {
  const origins = [
    "https://evil.example",
    "https://azul.rs.evil.example",
    "https://evilazul.rs",
    "http://azul.rs",
    "https://www.azul.rs",
    "https://azul.rs:8443",
    "https://azul.rs/",
    "https://AZUL.RS",
    "null",
    "",
    null,
  ];
  for (const origin of origins) {
    const { status, response, json } = await call(post(valid(), { origin }));
    assert.equal(status, 403, String(origin));
    assert.deepEqual(json, { error: "forbidden" });
    assert.equal(response.headers.get("Access-Control-Allow-Origin"), null);
  }
  assert.equal(fake.rows().length, 0);
  assert.equal(fake.requests.length, 0);
});

test("the origins of the list are the only ones that pass", async () => {
  const environment = env({ ALLOWED_ORIGINS: "https://azul.rs, http://127.0.0.1:8792" });
  const local = await call(post(valid(), { origin: "http://127.0.0.1:8792" }), environment);
  assert.equal(local.status, 200);
  assert.equal(local.response.headers.get("Access-Control-Allow-Origin"), "http://127.0.0.1:8792");
  assert.equal((await call(post(valid(), { origin: "http://127.0.0.1:9999" }), environment)).status, 403);
  assert.equal((await call(post(valid()), env({ ALLOWED_ORIGINS: "" }))).status, 403);
});

test("the preflight answers an allowed origin and refuses another", async () => {
  const ask = (origin) =>
    call(
      new Request(ENDPOINT, {
        method: "OPTIONS",
        headers: { Origin: origin, "Access-Control-Request-Method": "POST", "Access-Control-Request-Headers": "content-type" },
      }),
    );
  const ok = await ask(ORIGIN);
  assert.equal(ok.status, 204);
  assert.equal(ok.response.headers.get("Access-Control-Allow-Origin"), ORIGIN);
  assert.equal(ok.response.headers.get("Access-Control-Allow-Methods"), "POST, OPTIONS");
  assert.equal(ok.response.headers.get("Access-Control-Allow-Headers"), "Content-Type");
  assert.equal(ok.response.headers.get("Cache-Control"), "no-store");
  const bad = await ask("https://evil.example");
  assert.equal(bad.status, 403);
  assert.equal(bad.response.headers.get("Access-Control-Allow-Origin"), null);
  assert.equal(fake.requests.length, 0);
});

// ---- size, type, method, path ---------------------------------------------------------------

test("a body over 2 KB is a 413, declared or not", async () => {
  const big = JSON.stringify(valid({ email: `${"a".repeat(64)}@example.com`, pad: "x".repeat(2100) }));
  const declared = await call(post(big, { headers: { "Content-Length": String(big.length) } }));
  assert.equal(declared.status, 413);
  assert.deepEqual(declared.json, { error: "payload_too_large" });

  const stream = new ReadableStream({
    start(controller) {
      for (let i = 0; i < 40; i++) controller.enqueue(new TextEncoder().encode("x".repeat(100)));
      controller.close();
    },
  });
  const chunked = await call(
    new Request(ENDPOINT, { method: "POST", headers: { Origin: ORIGIN, "Content-Type": "application/json" }, body: stream, duplex: "half" }),
  );
  assert.equal(chunked.status, 413);

  const lying = await call(post("{}", { headers: { "Content-Length": "abc" } }));
  assert.equal(lying.status, 413);
  assert.equal(fake.rows().length, 0);
});

test("a body of exactly 2 KB passes the size check", async () => {
  const base = JSON.stringify(valid());
  const padded = JSON.stringify(valid({ pad: "x".repeat(2048 - base.length - ',"pad":""'.length) }));
  assert.equal(new TextEncoder().encode(padded).length, 2048);
  assert.equal((await call(post(padded))).status, 200);
});

test("another content type is a 415", async () => {
  for (const type of ["text/plain", "multipart/form-data; boundary=x", "application/xml", ""]) {
    const { status, json } = await call(post(JSON.stringify(valid()), { type }));
    assert.equal(status, 415, type);
    assert.deepEqual(json, { error: "unsupported_media_type" });
  }
  assert.equal((await call(post(JSON.stringify(valid()), { type: "Application/JSON; charset=UTF-8" }))).status, 200);
});

test("only POST and OPTIONS on /subscribe are served", async () => {
  const get = await call(new Request(ENDPOINT, { method: "GET", headers: { Origin: ORIGIN } }));
  assert.equal(get.status, 405);
  assert.equal(get.response.headers.get("Allow"), "POST, OPTIONS");
  const put = await call(new Request(ENDPOINT, { method: "PUT", headers: { Origin: ORIGIN }, body: "{}" }));
  assert.equal(put.status, 405);
  for (const path of ["/", "/subscribers", "/subscribe/", "/admin", "/subscribe/../x"]) {
    const other = await call(new Request(`https://notify.example.workers.dev${path}`, { method: "POST", headers: { Origin: ORIGIN } }));
    assert.equal(other.status, 404, path);
  }
});

test("the health answer names the deploy and asks no database", async () => {
  const { status, json, response } = await call(new Request("https://notify.example.workers.dev/health"), env({ RELEASE: "abc-1" }));
  assert.equal(status, 200);
  assert.deepEqual(json, { ok: true, service: "notify", release: "abc-1" });
  assert.equal(response.headers.get("Access-Control-Allow-Origin"), null);
  assert.equal(fake.requests.length, 0);
  assert.equal((await call(new Request("https://notify.example.workers.dev/health", { method: "POST" }))).status, 404);
});

// ---- a plain HTML form ----------------------------------------------------------------------

test("a plain form signup is stored and redirected to the form page", async () => {
  const body = form({ email: "ada@example.com", product: "ui", consent: "1", website: "" });
  const { response, status } = await call(post(body, { type: "application/x-www-form-urlencoded" }));
  assert.equal(status, 303);
  assert.equal(response.headers.get("Location"), `${ORIGIN}/notify.html#sent`);
  assert.equal(fake.rows().length, 1);
});

test("a plain form that fails is redirected with the failed fragment", async () => {
  const body = form({ email: "nope", product: "ui", consent: "1" });
  const { response, status } = await call(post(body, { type: "application/x-www-form-urlencoded" }));
  assert.equal(status, 303);
  assert.equal(response.headers.get("Location"), `${ORIGIN}/notify.html#failed`);
  assert.equal(fake.rows().length, 0);
});

test("a plain form cannot choose where it is sent", async () => {
  const body = form({ email: "ada@example.com", product: "ui", consent: "1", next: "https://evil.example", redirect: "https://evil.example", Location: "https://evil.example" });
  const { response } = await call(post(body, { type: "application/x-www-form-urlencoded" }));
  assert.equal(response.headers.get("Location"), `${ORIGIN}/notify.html#sent`);
});

test("a plain form from another origin is refused", async () => {
  const body = form({ email: "ada@example.com", product: "ui", consent: "1" });
  const { status, response } = await call(post(body, { type: "application/x-www-form-urlencoded", origin: "https://evil.example" }));
  assert.equal(status, 403);
  assert.equal(response.headers.get("Location"), null);
  assert.equal(fake.rows().length, 0);
});

test("a plain form with the honeypot filled is redirected as a success and stores nothing", async () => {
  const body = form({ email: "ada@example.com", product: "ui", consent: "1", website: "x" });
  const { response } = await call(post(body, { type: "application/x-www-form-urlencoded" }));
  assert.equal(response.headers.get("Location"), `${ORIGIN}/notify.html#sent`);
  assert.equal(fake.rows().length, 0);
});

// ---- the rate limit and the hourly cap ------------------------------------------------------

test("a visitor over the rate limit gets a 429 and the database is not asked", async () => {
  const keys = [];
  const RATE_LIMIT = {
    limit: async ({ key }) => {
      keys.push(key);
      return { success: false };
    },
  };
  const { status, json, response } = await call(post(valid(), { headers: { "CF-Connecting-IP": "203.0.113.9" } }), env({ RATE_LIMIT }));
  assert.equal(status, 429);
  assert.deepEqual(json, { error: "rate_limited" });
  assert.equal(response.headers.get("Retry-After"), "60");
  assert.deepEqual(keys, ["203.0.113.9"]);
  assert.equal(fake.requests.length, 0);
});

test("an IPv6 visitor is counted by its /64 network", async () => {
  const keys = [];
  const RATE_LIMIT = { limit: async ({ key }) => (keys.push(key), { success: true }) };
  await call(post(valid(), { headers: { "CF-Connecting-IP": "2001:db8:aa:bb:1:2:3:4" } }), env({ RATE_LIMIT }));
  await call(post(valid({ email: "b@example.com" }), { headers: { "CF-Connecting-IP": "2001:db8:aa:bb::9" } }), env({ RATE_LIMIT }));
  assert.deepEqual(keys, ["2001:db8:aa:bb::/64", "2001:db8:aa:bb::/64"]);
});

test("a rate limiter that breaks lets the signup through", async () => {
  const RATE_LIMIT = {
    limit: async () => {
      throw new Error("limiter down");
    },
  };
  assert.equal((await call(post(valid()), env({ RATE_LIMIT }))).status, 200);
});

test("above the hourly cap the Worker answers 503 and stores nothing more", async () => {
  const environment = env({ MAX_SIGNUPS_PER_HOUR: "2" });
  assert.equal((await call(post(valid({ email: "a@example.com" })), environment)).status, 200);
  assert.equal((await call(post(valid({ email: "b@example.com" })), environment)).status, 200);
  const third = await call(post(valid({ email: "c@example.com" })), environment);
  assert.equal(third.status, 503);
  assert.deepEqual(third.json, { error: "unavailable" });
  assert.equal(third.response.headers.get("Retry-After"), "600");
  assert.equal(fake.rows().length, 2);
});

test("signups older than an hour do not count against the cap", async () => {
  const old = new Date(Date.now() - 2 * 3600 * 1000).toISOString();
  for (const email of ["x@example.com", "y@example.com"]) {
    fake.db.prepare("INSERT INTO subscribers (email, product, created_at, consent_version) VALUES (?, 'ui', ?, '1')").run(email, old);
  }
  const { status } = await call(post(valid()), env({ MAX_SIGNUPS_PER_HOUR: "2" }));
  assert.equal(status, 200);
  assert.equal(fake.rows().length, 3);
});

// ---- the database is down -------------------------------------------------------------------

function assertNoLeak(result) {
  assert.equal(result.status, 503);
  assert.deepEqual(result.json, { error: "unavailable" });
  assert.equal(result.response.headers.get("Access-Control-Allow-Origin"), ORIGIN);
  for (const secret of ["secret-host", "/var/lib", "test-token", fake.url, "127.0.0.1", "ada@example.com", "SQL", "subscribers"]) {
    assert.ok(!result.text.includes(secret), `the answer leaks ${secret}`);
  }
}

test("a database that answers 500 gives a plain 503", async () => {
  fake.fail = 500;
  assertNoLeak(await call(post(valid())));
});

test("a database that cannot be reached gives a plain 503", async () => {
  const dead = await startFakeTurso();
  const url = dead.url;
  await dead.close();
  assertNoLeak(await call(post(valid()), env({ TURSO_URL: url })));
});

test("a database that is too slow gives a plain 503", async () => {
  fake.delayMs = 400;
  assertNoLeak(await call(post(valid()), env({ DB_TIMEOUT_MS: "50" })));
});

test("a database that redirects is not followed and the token goes nowhere else", async () => {
  const elsewhere = await startFakeTurso();
  fake.redirectTo = `${elsewhere.url}/v2/pipeline`;
  try {
    assertNoLeak(await call(post(valid())));
    assert.equal(elsewhere.requests.length, 0, "the other address was asked");
  } finally {
    await elsewhere.close();
  }
});

test("the fetch of the Worker uses only what Cloudflare Workers support", () => {
  // Workers know the redirect modes "follow" and "manual". "error" is a TypeError there.
  const source = readFileSync(new URL("../turso.js", import.meta.url), "utf8");
  const modes = [...source.matchAll(/redirect:\s*"([a-z]+)"/g)].map((m) => m[1]);
  assert.deepEqual(modes, ["manual"]);
});

test("a wrong token gives a plain 503", async () => {
  assertNoLeak(await call(post(valid()), env({ TURSO_AUTH_TOKEN: "wrong" })));
});

test("a missing or unsafe database setting gives a plain 503", async () => {
  assertNoLeak(await call(post(valid()), env({ TURSO_URL: undefined })));
  assertNoLeak(await call(post(valid()), env({ TURSO_AUTH_TOKEN: undefined })));
  assertNoLeak(await call(post(valid()), env({ TURSO_URL: "http://db.example.com" })));
  assertNoLeak(await call(post(valid()), env({ TURSO_URL: "not a url" })));
});

test("a failing statement gives a plain 503", async () => {
  fake.db.exec("DROP TABLE subscribers");
  try {
    assertNoLeak(await call(post(valid())));
  } finally {
    fake.db.exec(readFileSync(MIGRATION, "utf8"));
  }
});

// ---- logs and addresses ---------------------------------------------------------------------

test("nothing the Worker prints holds an address, a token or an IP", async () => {
  await call(post(valid({ email: "logged@example.com" }), { headers: { "CF-Connecting-IP": "198.51.100.77" } }));
  fake.fail = 500;
  await call(post(valid({ email: "logged2@example.com" }), { headers: { "CF-Connecting-IP": "198.51.100.78" } }));
  const everything = logged.join("\n");
  assert.ok(logged.length > 0, "the failure is logged by class");
  for (const secret of ["logged", "example.com", "test-token", "198.51.100", "127.0.0.1"]) {
    assert.ok(!everything.includes(secret), `the log holds ${secret}`);
  }
});

test("the table holds no IP address and no user agent", async () => {
  await call(post(valid(), { headers: { "CF-Connecting-IP": "198.51.100.77", "User-Agent": "UnitTest/1.0" } }));
  const dump = JSON.stringify(fake.rows()) + JSON.stringify(fake.db.prepare("SELECT name FROM pragma_table_info('subscribers')").all());
  assert.ok(!dump.includes("198.51.100") && !dump.includes("UnitTest"));
  assert.deepEqual(
    fake.db.prepare("SELECT name FROM pragma_table_info('subscribers') ORDER BY cid").all().map((c) => c.name),
    ["id", "email", "product", "created_at", "consent_version", "confirmed_at"],
  );
});

// ---- the database settings and the migration ------------------------------------------------

test("a libsql address becomes the https pipeline address", () => {
  assert.equal(pipelineUrl("libsql://azul-notify-fschutt.turso.io"), "https://azul-notify-fschutt.turso.io/v2/pipeline");
  assert.equal(pipelineUrl("https://db.example.com/some/path?x=1"), "https://db.example.com/v2/pipeline");
  assert.equal(pipelineUrl("http://127.0.0.1:8080"), "http://127.0.0.1:8080/v2/pipeline");
  assert.equal(pipelineUrl("http://db.example.com"), null);
  assert.equal(pipelineUrl("ftp://db.example.com"), null);
  assert.equal(pipelineUrl(undefined), null);
});

test("the migration can run twice and the pair is unique", () => {
  fake.db.exec(readFileSync(MIGRATION, "utf8"));
  fake.db.exec(readFileSync(MIGRATION, "utf8"));
  const insert = fake.db.prepare("INSERT INTO subscribers (email, product, created_at, consent_version) VALUES (?, ?, 'now', '1')");
  insert.run("a@example.com", "ui");
  assert.throws(() => insert.run("a@example.com", "ui"), /UNIQUE/);
});
