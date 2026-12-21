// Our Workers: where each one is, what it needs, and how to see that it works. The check of a Worker runs against the live address
// after a deploy (--check: at any time) and against workerd on this computer (--local), with the same steps.
//
// A check gets `send(path, options)`, `db` ({url, token} with all rights, or null when nobody is logged in to Turso), `dns`,
// `local`, and `todo(line)` for what is not the fault of the Worker but still missing. It throws what is wrong.

import { createHash, generateKeyPairSync, randomBytes } from "node:crypto";
import { query } from "./database.mjs";
import { KEY_NAME, dnsRecords, generateKey, keyOfRecords, publicOf, verifies } from "./signer_key.mjs";

function expect(ok, what, answer) {
  if (!ok) throw new Error(answer ? `${what}: got ${answer.status} ${answer.text.slice(0, 200)}` : what);
}

const EMAIL = /^[^\s@<>"]{1,64}@[a-z0-9-]+(\.[a-z0-9-]+)+$/i;
const isEmail = (v) => (EMAIL.test(v) ? null : "that is not an e-mail address");

export const WORKERS = {
  notify: {
    title: "the news form of azul.rs",
    repo: "azul",
    dir: "doc/workers/notify",
    script: "azul-notify",
    host: "notify.azlin.io",
    health: "/health",
    bindings: ["RATE_LIMIT", "ALLOWED_ORIGINS", "PRODUCTS"],
    database: {
      name: "azul-notify",
      migrations: "migrations",
      url: "TURSO_URL",
      token: "TURSO_AUTH_TOKEN",
      // Read and add rows of the one table: the Worker cannot change or delete an address, and neither can who breaks into it.
      rights: ["-p", "subscribers:data_read,data_add"],
      probe: ["SELECT count(*) FROM subscribers", "INSERT INTO subscribers (email, product, created_at, consent_version) VALUES ('probe@example.invalid', 'blog', 'x', 'x')"],
    },
    tests: ["test/*.test.js"],
    writesAddress: { file: "doc/notify.toml", key: "worker_url" },
    check: checkNotify,
  },
  meet: {
    title: "the meetings service of AzMeet and AzChat",
    repo: "azul-apps",
    dir: "cf-workers/meet",
    script: "azmeet-meet",
    host: "meet.azlin.io",
    health: "/health",
    bindings: ["LIMITER", "SCHEMA_BY_DEPLOY"],
    settings: [{ name: "REPORT_ADDRESS", label: "E-mail address that reports of abuse go to (the meeting pages show it)", check: isEmail, example: "abuse@example.org" }],
    database: {
      name: "azmeet",
      migrations: "migrations",
      url: "LIBSQL_URL",
      token: "LIBSQL_AUTH_TOKEN",
      // Rows only, in every table: the tables themselves are changed by migrations, never by the Worker.
      rights: ["-p", "all:data_read,data_add,data_update,data_delete"],
      probe: [
        "INSERT INTO rate (bucket, window_start, hits, expires_at) VALUES ('probe', 0, 1, 0) ON CONFLICT (bucket, window_start) DO UPDATE SET hits = hits + 1",
        "INSERT INTO message (room_id, id, sender, key_id, body, sig, created_at) VALUES ('probe', 'x', 'x', 'x', 'x', 'x', 0)",
        "DELETE FROM rate WHERE bucket = 'probe'",
      ],
    },
    tests: ["test/*.test.mjs"],
    check: checkMeet,
  },
  signer: {
    title: "the Domain Connect signer of AzWorkspace",
    repo: "azul",
    dir: "apps/workspace-signer/worker",
    also: ["apps/workspace-signer/site", "libs/workspace-core/templates"],
    script: "azlin-workspace-signer",
    host: "workspace.azlin.io",
    health: "/healthz",
    bindings: ["LIMITER", "SITE"],
    secrets: [{ name: "SIGNER_KEY_V1", from: "signer-key" }],
    localSecrets: () => ({ SIGNER_KEY_V1: generateKey(2048) }),
    tests: ["test/*.test.js"],
    check: checkSigner,
  },
  downloads: {
    title: "the downloads under azlin.io/dl",
    repo: "azul",
    dir: "doc/workers/downloads",
    script: "azlin-downloads",
    host: "azlin.io",
    health: "/health",
    bindings: ["FILES", "LIMITER", "RELEASE_REPOS"],
    bucket: "azlin-downloads",
    tests: ["test/*.test.js"],
    check: checkDownloads,
  },
  token: {
    title: "the token server, as a trial without a payment provider",
    repo: "azul-apps",
    dir: "iso/azworker/token",
    also: ["iso/crates", "iso/schema"],
    env: "trial",
    script: "azlin-token-trial",
    host: "token-trial.azlin.io",
    health: "/health",
    // Its health answer is the word "ok": it does not say which deploy answers.
    noRelease: true,
    bindings: ["RATE_STRICT", "RATE_GRANT", "DRIVE_MAC_REQUIRED", "PROVIDERS"],
    // What makes it a trial. Another value in wrangler.toml stops the deploy.
    must: { PROVIDERS: "", DEV: "0", DRIVE_MAC_REQUIRED: "1", MAP_KEYS: "", BASE_URL: "https://token-trial.azlin.io" },
    secrets: [{ name: "TOKEN_MASTER", from: "random", make: () => randomBytes(32).toString("base64") }],
    database: {
      name: "azlin-trial",
      schema: ["common", "control", "ops", "accounts", "biz"].map((f) => `iso/schema/${f}.sql`),
      version: "iso/crates/azlin-proto/src/hrana.rs",
      url: "CONTROL_URL",
      token: "CONTROL_TOKEN",
      rights: ["-p", "all:data_read,data_add,data_update,data_delete", "-e", "90d"],
      probe: ["SELECT count(*) FROM checkouts", "INSERT INTO leases (name, holder, until, taken_at) VALUES ('probe', 'x', 0, 0)", "DELETE FROM leases WHERE name = 'probe'"],
    },
    builds: "Rust: it needs cargo with the target wasm32-unknown-unknown, and a few minutes",
    check: checkToken,
  },
};

// ---- the checks --------------------------------------------------------------------------------

const CHECK_ADDRESS = "setup-check@example.invalid";

async function checkNotify({ send, db, say, local }) {
  const Origin = "https://azul.rs";
  const preflight = await send("/subscribe", { method: "OPTIONS", headers: { Origin, "Access-Control-Request-Method": "POST" } });
  expect(preflight.status === 204 && preflight.headers["access-control-allow-origin"] === Origin, "azul.rs may call the Worker", preflight);
  const stranger = await send("/subscribe", { method: "OPTIONS", headers: { Origin: "https://example.org" } });
  expect(stranger.status === 403, "another site may not", stranger);
  if (!db) return say("  not checked: a signup reaches the database (that needs: turso auth login)");
  const remove = () => query(db, "DELETE FROM subscribers WHERE email = ?", [CHECK_ADDRESS]);
  await remove();
  try {
    const signup = await send("/subscribe", { method: "POST", headers: { Origin }, body: { email: CHECK_ADDRESS, product: "blog", consent: "setup", fill_ms: 5000 } });
    expect(signup.status === 200, "a signup is taken", signup);
    const { rows } = await query(db, "SELECT product, consent_version FROM subscribers WHERE email = ?", [CHECK_ADDRESS]);
    expect(rows.length === 1 && rows[0].join() === "blog,setup", `the signup is in the database (${rows.length} rows)`);
  } finally {
    await remove();
  }
  say(`  a signup was stored${local ? "" : " by the live Worker"} and is deleted again`);
}

async function checkMeet({ send, say }) {
  const start = Date.now();
  const time = (ms) => new Date(start + ms).toISOString();
  // A meeting of a minute: its room is gone two hours later, not after a day.
  const made = await send("/rooms", { method: "POST", body: { starts_at: time(0), ends_at: time(60_000) } });
  expect(made.status === 201 && /^[a-z0-9]{26}$/.test(made.json?.room ?? ""), "a room is made", made);
  const { room } = made.json;
  const [ada, ben] = ["a", "b"].map((c) => c.repeat(64));
  // The one request of the apps: it is held, and somebody who comes in ends it. Nothing on the way may keep the answer back.
  const ask = (wait) => send("/sync", { method: "POST", body: { wait, front: true, rooms: [{ room }] }, timeout: 60_000 });
  const now = await ask(0);
  expect(now.status === 200 && now.json?.rooms?.length === 0, "an empty room is no news", now);
  const asked = Date.now();
  const waiting = ask(30).then((answer) => ({ answer, after: Date.now() - asked }));
  await new Promise((done) => setTimeout(done, 1500));
  for (const [node_id, name] of [[ada, "Check A"], [ben, "Check B"]]) {
    const joined = await send(`/rooms/${room}/peers`, { method: "POST", body: { node_id, ticket: "endpointcheck", name } });
    expect(joined.status === 200, `${name} joins`, joined);
  }
  const { answer: heard, after } = await waiting;
  expect(heard.status === 200 && heard.json?.rooms?.[0]?.peers?.length > 0 && after < 10_000, `a held request is answered when somebody comes (after ${after} ms)`, heard);
  const listed = await send(`/rooms/${room}/peers?except=${ada}`);
  expect(listed.status === 200 && listed.json?.peers?.map((p) => p.name).join() === "Check B", "the one sees the other", listed);
  for (const node_id of [ada, ben]) {
    const left = await send(`/rooms/${room}/peers/${node_id}`, { method: "DELETE" });
    expect(left.status === 200 && left.json?.removed === true, "a participant leaves", left);
  }
  const empty = await send(`/rooms/${room}/peers`);
  expect(empty.status === 200 && empty.json?.peers?.length === 0, "the room is empty", empty);
  const page = await send(`/rooms/${room}`);
  expect(page.status === 200 && page.text.includes(`azlin://meet/${room}`), "the page of the room opens the app", page);
  expect(page.text.includes("mailto:"), "the page names the address for reports");
  say(`  a room was made, joined by two, read and left. A held request heard of it after ${((after - 1500) / 1000).toFixed(1)} s`);
}

const SIGN_REDIRECT = "redirect_uri=https%3A%2F%2Fworkspace.azlin.io%2Fdomainconnect%2Fdone";
const SIGN_QUERY = `domain=example.org&ip=203.0.113.7&${SIGN_REDIRECT}`;

async function checkSigner({ send, dns, say, todo, secrets, local }) {
  const sign = (query) => send("/domainconnect/sign", { method: "POST", body: { format: 1, query } });
  const signed = await sign(SIGN_QUERY);
  const first = signed.json?.signatures?.[0];
  expect(signed.status === 200 && first?.key === KEY_NAME && first?.algorithm === "rsa-sha256", "a link of ours is signed", signed);
  const stranger = await sign(SIGN_QUERY.replace("workspace.azlin.io", "example.org"));
  expect(stranger.status === 400 && stranger.json?.reason === "redirect-uri", "a link to a strange address is refused", stranger);
  const done = await send("/domainconnect/done");
  expect(done.status === 200 && /default-src 'none'/.test(done.headers["content-security-policy"] ?? ""), "the return page is there with its headers", done);
  const logo = await send("/logo.svg");
  expect(logo.status === 200 && /svg/.test(logo.headers["content-type"] ?? ""), "the logo is there", logo);

  const own = secrets.SIGNER_KEY_V1 ?? null;
  if (own) {
    expect(verifies(publicOf(own), SIGN_QUERY, first.sig), "the signature fits the key that was sent to the Worker");
    say("  the signature fits the key");
  }
  if (local) return;
  // What a provider does: it reads the records and checks the signature with them.
  const records = (await dns.txt(`${KEY_NAME}.azlin.io`)) ?? [];
  let why = records.length === 0 ? "are not there yet" : null;
  try {
    if (!why && !verifies(keyOfRecords(records), SIGN_QUERY, first.sig)) why = "hold another key";
  } catch (error) {
    why = `cannot be read: ${error.message}`;
  }
  if (!why) return say(`  the signature fits the records of ${KEY_NAME}.azlin.io, as a DNS provider checks it`);
  todo(`The TXT records of ${KEY_NAME}.azlin.io ${why}.`);
  if (!own) return todo("Run the deploy again to see the lines to enter: scripts/workers/deploy.sh signer");
  const lines = dnsRecords(own);
  todo(`In the Cloudflare dashboard, zone azlin.io, DNS, add these ${lines.length} records (type TXT, name ${KEY_NAME}, one record for each line):`);
  for (const line of lines) todo(`  ${line}`);
  todo("Then run: scripts/workers/deploy.sh signer --check");
}

const sha256 = (bytes) => createHash("sha256").update(bytes).digest("hex");

async function checkDownloads({ send, say, todo, local }) {
  const none = await send("/dl/writer/there-is-no-such-file.zip");
  expect(none.status === 404, "a file that is not in the list is a 404", none);
  const listed = await send("/dl/list.json");
  if (listed.status === 404) {
    expect(!local, "the list of the local run is there", listed);
    todo("There is no list of files yet, so there is nothing to download. scripts/workers/downloads.sh --help shows the steps");
    return;
  }
  const files = Object.entries(listed.json?.files ?? {}).sort((a, b) => a[1].size - b[1].size);
  expect(listed.status === 200 && files.length > 0, "the list names files", listed);
  expect(!/github/i.test(listed.text), "the list names no other host");
  // The two smallest. `downloads.sh check` compares all of them.
  for (const [path, file] of files.slice(0, 2)) {
    const whole = await send(`/dl/${path}`, { timeout: 300_000 });
    expect(whole.status === 200, `${path} is served`, { status: whole.status, text: "" });
    expect(whole.bytes.length === file.size && sha256(whole.bytes) === file.sha256, `${path} has the bytes of the list`);
    const names = JSON.stringify(whole.headers).toLowerCase();
    expect(!names.includes("github") && whole.headers.location === undefined, `no header of ${path} names another host`);
    const part = await send(`/dl/${path}`, { headers: { Range: "bytes=1-3" } });
    expect(part.status === 206 && part.bytes.equals(whole.bytes.subarray(1, 4)), `a part of ${path} is served`, { status: part.status, text: "" });
    const head = await send(`/dl/${path}`, { method: "HEAD" });
    expect(head.status === 200 && head.headers["content-length"] === String(file.size), `HEAD of ${path} has the size`, head);
    const again = await send(`/dl/${path}`, { headers: { "If-None-Match": whole.headers.etag } });
    expect(again.status === 304, `${path} is not sent twice`, { status: again.status, text: "" });
    say(`  ${path}: ${file.size} bytes, the SHA-256 is right`);
  }
}

async function checkToken({ send, say }) {
  const tiers = await send("/v1/tiers");
  expect(tiers.status === 200 && tiers.json?.tiers?.length === 0 && tiers.json?.unavailable_reason === "no_price_ladder", "nothing is for sale", tiers);
  const claim_key = generateKeyPairSync("x25519").publicKey.export({ format: "der", type: "spki" }).subarray(-32).toString("base64");
  const bought = await send("/v1/checkout", { method: "POST", body: { claim_key, tier: "1TB", method: "sepa", months: 1 } });
  expect(bought.status >= 400 && bought.json?.error === "no_price_ladder" && Boolean(bought.json?.message), "a purchase is refused with a reason", bought);
  say(`  a purchase is refused: "${bought.json.message}"`);
}
