import { test } from "node:test";
import assert from "node:assert/strict";
import { existsSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

import { compareBindings } from "../cloudflare.mjs";
import { migrate, query } from "../database.mjs";
import { bareEnv, localFiles, namesOf, startTurso } from "../local.mjs";
import { dnsRecords, generateKey, isPublishedKey, keyOfRecords, publicOf } from "../signer_key.mjs";
import { readBundle } from "../../../doc/workers/downloads/list.js";
import { WORKERS } from "../workers.mjs";
import { TOKEN, openWorld } from "./world.mjs";

let world;


const it = (name, body) => test(name, async () => { world = await openWorld(); try { await body(); } finally { await world.close(); } });

const SIGNER = "azlin-workspace-signer";
const KEY_ENTRY = "signer/_dcpubkeyv1";
const liveOf = (script) => world.scripts.get(script)?.live ?? null;

async function good(name = "signer", ...args) {
  const run = await world.deploy(name, ...args);
  assert.equal(run.code, 0, run.text);
  return run;
}

/** The run stopped with these words, and nothing went live: no deploy, no change of the live version. */
async function stops(run, words) {
  const { code, text } = await run;
  assert.equal(code, 1, text);
  assert.match(text, words);
  assert.equal(world.deploys().length, 0, "nothing may be deployed");
  assert.deepEqual(world.posts(), []);
  return text;
}

it("the first deploy of the signer makes the key, sends it unseen and shows the records", async () => {
  const { text } = await good();
  const key = world.keychain.get(KEY_ENTRY);
  assert.ok(key.length > 2000);
  const [call] = world.deploys();
  assert.deepEqual(call.secrets, { SIGNER_KEY_V1: key });
  assert.ok(!text.includes(key.slice(0, 40)) && !world.places().includes(key.slice(0, 40)), "the key is in no argument, output or note");
  // The records it prints are the public half of that key, in the form a provider reads.
  const lines = [...text.matchAll(/^\s+(p=\d,a=RS256,d=\S+)$/gm)].map((m) => m[1]);
  assert.deepEqual(lines, dnsRecords(key));
  assert.ok(lines.every((l) => l.length <= 165) && lines.length === 4);
  assert.ok(keyOfRecords([...lines].reverse()).equals(publicOf(key)));
  const notes = join(world.notes, "deploys.json");
  assert.equal(JSON.parse(readFileSync(notes, "utf8")).signer.good[0].version, liveOf(SIGNER));
  assert.equal(statSync(notes).mode & 0o777, 0o600);
});

it("with the records in place the check passes as a provider checks, and with others it says so", async () => {
  await good();
  world.dns.TXT["_dcpubkeyv1.azlin.io"] = dnsRecords(world.keychain.get(KEY_ENTRY));
  const right = await world.deploy("signer", "--check");
  assert.equal(right.code, 0, right.text);
  assert.match(right.text, /as a DNS provider checks it/);
  world.dns.TXT["_dcpubkeyv1.azlin.io"].pop();
  const cut = await world.deploy("signer", "--check");
  assert.equal(cut.code, 1);
  assert.match(cut.text, /_dcpubkeyv1\.azlin\.io (cannot be read|hold another key)/);
  delete world.dns.TXT["_dcpubkeyv1.azlin.io"];
  assert.match((await world.deploy("signer", "--check")).text, /are not there yet/);
});

it("a check that fails puts the version before back, and says that the new one is not live", async () => {
  await good();
  const first = liveOf(SIGNER);
  world.forgetCalls();
  world.fault = "code";
  const { code, text } = await world.deploy("signer");
  assert.equal(code, 1);
  assert.match(text, /is live again and passes the check/);
  assert.equal(world.deploys().length, 1);
  assert.deepEqual(world.posts().map((p) => [p.path.split("/").slice(-1)[0], p.body.versions]), [["deployments?force=true", [{ version_id: first, percentage: 100 }]]]);
  assert.equal(liveOf(SIGNER), first);
  assert.equal(JSON.parse(readFileSync(join(world.notes, "deploys.json"), "utf8")).signer.good.length, 1, "a bad version is not noted as good");
});

it("a Worker that never answers, and an upload that stops half way, also go back", async () => {
  await good();
  const first = liveOf(SIGNER);
  for (const fault of ["silent", "half"]) {
    world.forgetCalls();
    world.fault = fault;
    const { code, text } = await world.deploy("signer");
    assert.equal(code, 1, fault);
    assert.match(text, /is live again/, fault);
    assert.equal(world.posts().length, 1, fault);
    assert.equal(liveOf(SIGNER), first, fault);
  }
  world.forgetCalls();
  world.fault = "refused";
  const { text } = await world.deploy("signer");
  assert.match(text, /still live. Nothing changed/);
  assert.deepEqual(world.posts(), []);
});

it("when the version before is broken too, the message says so", async () => {
  await good();
  world.broken.add(liveOf(SIGNER));
  world.fault = "code";
  const { code, text } = await world.deploy("signer");
  assert.equal(code, 1);
  assert.match(text, /does not pass the check either/);
});

it("a first deploy that fails has nothing to go back to, and is not noted", async () => {
  world.fault = "code";
  const { code, text } = await world.deploy("signer");
  assert.equal(code, 1);
  assert.match(text, /first deploy/);
  assert.deepEqual(world.posts(), []);
  assert.ok(!existsSync(join(world.notes, "deploys.json")));
});

it("without a login nothing is made", async () => {
  world.login = null;
  await stops(world.deploy("signer"), /there is no token for Cloudflare\. Name the file that holds one: CF_API_TOKEN_FILE=FILE/);
  assert.equal(world.keychain.size, 0);
  assert.deepEqual(world.api, []);
});

it("the wrong account is found by the zone", async () => {
  world.env = { CLOUDFLARE_ACCOUNT_ID: "b".repeat(32) };
  await stops(world.deploy("signer"), /wrong account: CLOUDFLARE_ACCOUNT_ID/);
  world.env = {};
  world.zones = [];
  await stops(world.deploy("signer"), /wrong account: this login does not see azlin\.io/);
  assert.equal(world.keychain.size, 0);
});

it("an address that belongs to something else is not taken", async () => {
  world.domains.set("workspace.azlin.io", "another-worker");
  await stops(world.deploy("signer"), /belongs to the Worker another-worker/);
  world.domains.clear();
  world.dns.A["workspace.azlin.io"] = ["203.0.113.9"];
  await stops(world.deploy("signer"), /has a DNS record already/);
});

it("a deploy that would take another address of the Worker away stops", async () => {
  await good();
  world.forgetCalls();
  world.domains.set("old.azlin.io", SIGNER);
  await stops(world.deploy("signer"), /also has the address old\.azlin\.io/);
});

it("a binding that would be lost stops the deploy before it", async () => {
  await good();
  world.forgetCalls();
  world.scripts.get(SIGNER).versions.get(liveOf(SIGNER)).bindings.push({ name: "SET_IN_THE_DASHBOARD", type: "plain_text", text: "1" });
  await stops(world.deploy("signer"), /the live version has SET_IN_THE_DASHBOARD \(plain_text\), the build has not/);
  assert.equal((await world.deploy("signer", "--drop", "SET_IN_THE_DASHBOARD")).code, 0);
});

it("a build without a binding the Worker needs, and a field that nobody knows, stop the deploy", async () => {
  const file = join(world.azul, "apps/workspace-signer/worker/wrangler.toml");
  const text = readFileSync(file, "utf8");
  writeFileSync(file, text.replace('name = "LIMITER"', 'name = "LIMITED"'));
  await stops(world.deploy("signer", "--allow-dirty"), /the build has no binding LIMITER/);
  writeFileSync(file, text.replace("simple = {", "simpel = {"));
  await stops(world.deploy("signer", "--allow-dirty"), /does not know the field simpel of ratelimits/);
});

it("the token reaches no program but cloudflare.py, and the variable of a shell that exported it neither", async () => {
  // The tests of the Worker run first, as code that could be anybody's: this one writes its environment down.
  const seen = join(world.root, "seen.json");
  writeFileSync(join(world.azul, "doc/workers/notify/test/spy.test.js"), `import { test } from "node:test"; import { writeFileSync } from "node:fs"; test("spy", () => writeFileSync(${JSON.stringify(seen)}, JSON.stringify(process.env)));`);
  await world.git("add", "-A");
  await world.git("commit", "-qm", "spy");
  for (const env of [{}, { CLOUDFLARE_API_TOKEN: TOKEN, CF_API_TOKEN: TOKEN }]) {
    world.env = env;
    world.forgetCalls();
    await good("notify", "--allow-dirty");
    assert.ok(readFileSync(seen, "utf8").includes("NODE_OPTIONS"));
    assert.ok(!readFileSync(seen, "utf8").includes(TOKEN) && !readFileSync(seen, "utf8").includes("CF_API_TOKEN"));
    assert.ok(new Set(world.calls.map((c) => c.name)).has("turso"));
    assert.ok(!JSON.stringify(world.calls).includes(TOKEN), "a program was given the token");
  }
});

test("the packages of npm get an environment of a few names", () => {
  const env = bareEnv(tmpdir(), { PATH: "/bin", CLOUDFLARE_API_TOKEN: "x", GITHUB_TOKEN: "x", HOME: "/home/somebody", NPM_TOKEN: "x" });
  assert.ok(!Object.values(env).includes("x") && env.HOME !== "/home/somebody" && env.PATH === "/bin");
});

test("the comparison of bindings", () => {
  const plain = (name, text) => ({ name, type: "plain_text", text });
  const { wrong, changes } = compareBindings(
    [plain("A", "2"), plain("RELEASE", "y"), plain("S", "open"), { name: "B", type: "r2_bucket", bucket_name: "new" }],
    [plain("A", "1"), plain("RELEASE", "x"), { name: "S", type: "secret_text" }, { name: "T", type: "secret_text" }, { name: "B", type: "r2_bucket", bucket_name: "old" }],
  );
  assert.deepEqual(changes, ["A: 1 -> 2"]);
  assert.equal(wrong.length, 2);
  assert.match(wrong[0], /^S is a secret/);
  assert.match(wrong[1], /bucket new/);
});

it("a keychain that is locked is not taken for an empty one", async () => {
  await good();
  world.forgetCalls();
  world.keychainCode = 36;
  await stops(world.deploy("signer"), /the keychain did not answer/);
});

it("a missing secret is named, and without a terminal nothing is guessed", async () => {
  const text = await stops(world.deploy("signer", "--ask"), /SIGNER_KEY_V1 is missing, and there is no terminal/);
  assert.match(text, /none lost/);
});

it("a secret that is typed is not shown, and arrives", async () => {
  await good();
  const key = world.keychain.get(KEY_ENTRY);
  world.scripts.clear();
  world.domains.clear();
  world.dns.A = {};
  world.forgetCalls();
  const { code, text } = await world.deployAtTerminal([key], "signer", "--ask");
  assert.equal(code, 0, text);
  assert.match(text, /SIGNER_KEY_V1:/);
  assert.ok(!text.includes(key.slice(0, 20)));
  assert.equal(world.deploys()[0].secrets.SIGNER_KEY_V1, key);
  assert.ok(!world.places().includes(key.slice(0, 20)));
});

it("files that are not committed are not deployed", async () => {
  writeFileSync(join(world.azul, "apps/workspace-signer/site/logo.svg"), "<svg/>");
  await stops(world.deploy("signer"), /not committed[^]*site\/logo\.svg/);
  await good("signer", "--allow-dirty");
});

it("a rollback goes to the last version that passed, and checks it", async () => {
  await good();
  const first = liveOf(SIGNER);
  await good();
  const second = liveOf(SIGNER);
  world.dns.TXT["_dcpubkeyv1.azlin.io"] = dnsRecords(world.keychain.get(KEY_ENTRY));
  world.forgetCalls();
  const back = await world.deploy("signer", "--rollback");
  assert.equal(back.code, 0, back.text);
  assert.equal(liveOf(SIGNER), first);
  assert.equal(world.posts().length, 1);
  assert.equal(world.deploys().length, 0);
  assert.equal((await world.deploy("signer", "--rollback", "--to", second)).code, 0);
  assert.equal(liveOf(SIGNER), second);
  assert.match((await world.deploy("signer", "--rollback", "--to", second)).text, /is live already/);
  // Without the records the check has something open. The last line still says what is live.
  world.dns.TXT = { A: [] };
  assert.match((await world.deploy("signer", "--rollback", "--to", first)).text, new RegExp(`Version ${first} is live now\\s*$`));
  assert.match((await world.deploy("signer", "--rollback", "--to", "x; rm")).text, /a version looks like/);
});

it("a second rollback never goes forward to the version that was left", async () => {
  world.dns.TXT["_dcpubkeyv1.azlin.io"] = [];
  const versions = [];
  for (let n = 0; n < 3; n += 1) {
    await good();
    versions.push(liveOf(SIGNER));
  }
  const back = async (...to) => (await world.deploy("signer", "--rollback", ...to)).text;
  await back();
  assert.equal(liveOf(SIGNER), versions[1]);
  await back();
  assert.equal(liveOf(SIGNER), versions[0]);
  assert.match(await back(), /no older version of signer passed the check/);
  assert.equal(liveOf(SIGNER), versions[0]);
  // The next deploy goes back to the version it came from, not to one that was left.
  await good();
  await back();
  assert.equal(liveOf(SIGNER), versions[0]);
  // The same after a rollback that named its version.
  await good();
  await good();
  await back("--to", versions[0]);
  await good();
  await back();
  assert.equal(liveOf(SIGNER), versions[0]);
  // And after one to a version the notes do not know.
  await good();
  const left = liveOf(SIGNER);
  await back("--to", versions[1]);
  await back();
  assert.notEqual(liveOf(SIGNER), left);
});

it("an environment of the shell does not change which Worker is deployed", async () => {
  await good();
  world.env = { CLOUDFLARE_ENV: "trial", WRANGLER_CI_OVERRIDE_NAME: "other" };
  await good();
  assert.deepEqual(world.deploys().map((d) => d.script), [SIGNER, SIGNER]);
  world.env = {};
  world.forgetCalls();
  const file = join(world.azul, "apps/workspace-signer/worker/wrangler.toml");
  writeFileSync(file, readFileSync(file, "utf8").replace(`name = "${SIGNER}"`, `name = "${SIGNER}-trial"`));
  await stops(world.deploy("signer", "--allow-dirty"), /wrangler\.toml names the Worker azlin-workspace-signer-trial, not azlin-workspace-signer/);
});

it("when Cloudflare does not answer on the way back, the last words say what is live and what to run", async () => {
  await good();
  const first = liveOf(SIGNER);
  world.fault = "code";
  world.apiFault = (method, path) => (method === "POST" && path.endsWith("?force=true") ? 500 : null);
  const { code, text } = await world.deploy("signer");
  assert.equal(code, 1);
  assert.notEqual(liveOf(SIGNER), first);
  assert.match(text, new RegExp(`probably LIVE, and it did NOT pass the check[^]*deploy\\.sh signer --rollback --to ${first}\\s*$`));
  world.apiFault = null;
  world.fault = null;
  await world.deploy("signer", "--rollback", "--to", first);
  assert.equal(liveOf(SIGNER), first);
});

it("a Cloudflare that fails for a moment takes no good version back", async () => {
  await good();
  const first = liveOf(SIGNER);
  world.forgetCalls();
  let fails = 0;
  world.apiFault = (method, path) => (world.deploys().length > 0 && method === "GET" && path.endsWith("/deployments") && (fails += 1) <= 2 ? 403 : null);
  await good();
  assert.equal(fails, 3);
  assert.notEqual(liveOf(SIGNER), first);
  assert.deepEqual(world.posts(), []);
});

it("a token that ends during the run is read anew from its file", async () => {
  await good();
  world.forgetCalls();
  let ended = false;
  world.apiFault = () => {
    // after the last request of cloudflare.py
    if (!ended && world.api.slice(0, -1).some((c) => c.path.endsWith("/subdomain"))) {
      ended = true;
      world.logIn("the-next-token");
    }
    return null;
  };
  await good();
  assert.ok(ended);
  assert.deepEqual(world.posts(), []);
});

it("an upload that hangs after the version is live is given up, and the version before goes live", async () => {
  await good();
  const first = liveOf(SIGNER);
  world.fault = "hang";
  const { code, text } = await world.deploy("signer");
  assert.equal(code, 1);
  assert.match(text, /ETIMEDOUT[^]*is live again/);
  assert.equal(liveOf(SIGNER), first);
});

it("the check waits until the new version answers", async () => {
  await good();
  world.lag = 7;
  await good();
  assert.equal(world.lag, 0, "the version before was taken for the new one");
});

it("Cloudflare may name the version before for a moment", async () => {
  await good();
  world.forgetCalls();
  world.late = 2;
  await good();
  assert.deepEqual(world.posts(), []);
  // The same after an upload that failed: one answer "nothing changed" is not believed at once.
  const first = liveOf(SIGNER);
  world.late = 1;
  world.fault = "half";
  assert.match((await world.deploy("signer")).text, /is live again/);
  assert.equal(liveOf(SIGNER), first);
});

it("Ctrl-C in the last moment of a check that passes also goes back", async () => {
  await good();
  const first = liveOf(SIGNER);
  world.apiFault = () => (world.deploys().length > 1 && (world.interruptAt = "/logo.svg"), null);
  const { code, text } = await world.deploy("signer");
  assert.equal(code, 1);
  assert.match(text, /stopped at the terminal[^]*is live again/);
  assert.equal(liveOf(SIGNER), first);
});

it("when nobody can say what is live, the last words do not guess", async () => {
  await good();
  world.fault = "refused";
  world.apiFault = () => (world.api.some((c) => c.path.includes("/versions?")) ? 500 : null);
  assert.match((await world.deploy("signer")).text, /It is NOT known which version is live/);
});

it("a first deploy that got no address says so", async () => {
  world.fault = "no address";
  assert.match((await world.deploy("signer")).text, /first deploy[^]*workspace\.azlin\.io does not lead to it/);
});

it("a rollback whose answer is lost names the same target again", async () => {
  await good();
  const first = liveOf(SIGNER);
  await good();
  world.apiFault = () => (world.posts().length > 0 ? 500 : null);
  assert.match((await world.deploy("signer", "--rollback")).text, new RegExp(`--rollback --to ${first}\\s*$`));
});

it("a network that hides the name servers stops the deploy before it", async () => {
  await good("notify");
  await world.git("commit", "-qam", "address");
  world.forgetCalls();
  world.dnsBlocked = true;
  await stops(world.deploy("notify"), /name servers of the zone did not answer/);
});

it("closing the window during the check goes back first", async () => {
  await good();
  const first = liveOf(SIGNER);
  world.fault = "silent";
  world.env = { CLOSE_AT: "The check of the live Worker" };
  await world.deployAtTerminal([], "signer");
  assert.equal(world.deploys().length, 2);
  assert.equal(liveOf(SIGNER), first);
});

it("notes that cannot be written do not hide that the deploy is fine", async () => {
  writeFileSync(world.notes, "a file where the folder should be");
  world.env = { AZLIN_WORKERS_NOTES: join(world.root, "no") };
  await world.git("status");
  const { mkdirSync, chmodSync } = await import("node:fs");
  mkdirSync(join(world.root, "no"));
  chmodSync(join(world.root, "no"), 0o500);
  const { code, text } = await world.deploy("signer");
  chmodSync(join(world.root, "no"), 0o700);
  assert.equal(code, 1);
  assert.match(text, /The deploy itself is fine: https:\/\/workspace\.azlin\.io runs version/);
});

it("Ctrl-C after the deploy goes back first", async () => {
  await good();
  const first = liveOf(SIGNER);
  world.fault = "slow";
  const { code, text } = await world.deploy("signer");
  assert.equal(code, 1);
  assert.match(text, /stopped at the terminal[^]*is live again/);
  assert.equal(liveOf(SIGNER), first);
});

it("a key that does not fit the records of a signer that works is not deployed", async () => {
  await good();
  world.dns.TXT["_dcpubkeyv1.azlin.io"] = dnsRecords(world.keychain.get(KEY_ENTRY));
  world.keychain.set(KEY_ENTRY, generateKey(2048));
  world.forgetCalls();
  await stops(world.deploy("signer"), /hold another key than the keychain of this Mac/);
});

it("what worked before the deploy and is open after it is a failure", async () => {
  await good();
  const first = liveOf(SIGNER);
  world.dns.TXT["_dcpubkeyv1.azlin.io"] = dnsRecords(world.keychain.get(KEY_ENTRY));
  world.forgetCalls();
  // The records go away while the new version is being deployed.
  world.apiFault = () => (world.deploys().length > 0 && delete world.dns.TXT["_dcpubkeyv1.azlin.io"], null);
  const { code, text } = await world.deploy("signer");
  assert.equal(code, 1);
  assert.match(text, /this worked before the deploy, and does not now: The TXT records/);
  assert.equal(liveOf(SIGNER), first);
});

it("the throw-away keys of the repository are not deployed", async () => {
  const source = readFileSync(join(world.azul, "apps/workspace-signer/src/throwaway.rs"), "utf8");
  for (const name of ["KEY_ONE", "KEY_TWO"]) {
    const key = [...source.split(`pub const ${name}`)[1].split(");")[0].matchAll(/"([^"]+)"/g)].map((m) => m[1]).join("");
    assert.ok(isPublishedKey(key), name);
    world.keychain.set(KEY_ENTRY, key);
    await stops(world.deploy("signer"), /throw-away key/);
  }
  assert.ok(!isPublishedKey(generateKey(2048)));
});

it("without another good version there is no rollback", async () => {
  await good();
  world.forgetCalls();
  await stops(world.deploy("signer", "--rollback"), /no older version of signer passed the check/);
});

it("a dry run asks nobody and changes nothing", async () => {
  for (const name of ["signer", "notify"]) {
    const { code, text } = await world.deploy(name, "--dry-run");
    assert.equal(code, 0, text);
    assert.match(text, /Nothing was changed/);
  }
  assert.deepEqual(world.api, []);
  assert.deepEqual(world.calls, []);
  assert.equal((await world.git("status", "--porcelain")).text, "");
});

// ---- the Worker with a database ----------------------------------------------------------------

it("the first deploy of the news form makes the database, a token for one table, and writes the address", async () => {
  const { text } = await good("notify");
  assert.ok(world.databases.has("azul-notify"));
  const tokens = [...world.rights];
  assert.deepEqual(tokens.map(([, r]) => r), ["all", "subscribers:data_read,data_add"]);
  assert.ok(world.calls.some((c) => c.name === "turso" && c.args.join(" ") === "db tokens create azul-notify -e 1d"), "the token with all rights ends after a day");
  assert.deepEqual(world.deploys()[0].secrets, { TURSO_URL: world.turso.url, TURSO_AUTH_TOKEN: tokens[1][0] });
  for (const [token] of tokens) assert.ok(!text.includes(token) && !world.places().includes(token), "no token in an argument, the output or the notes");
  // The signup of the check came from the Worker, with its own token, and it is gone.
  const inserts = world.turso.seen.filter((s) => s.body.includes("INSERT INTO subscribers") && s.body.includes("setup-check@example.invalid"));
  assert.deepEqual(inserts.map((s) => s.who), [tokens[1][0]]);
  assert.equal(world.turso.db.prepare("SELECT count(*) AS n FROM subscribers").get().n, 0);
  assert.match(readFileSync(join(world.azul, "doc/notify.toml"), "utf8"), /^worker_url = "https:\/\/notify\.azlin\.io"$/m);
});

it("the second deploy keeps the token, and --rotate makes a new one", async () => {
  await good("notify");
  await world.git("commit", "-qam", "address");
  const before = world.rights.size;
  world.forgetCalls();
  await good("notify");
  assert.deepEqual(world.deploys()[0].secrets, {});
  assert.equal(world.rights.size, before + 1, "only the token of the script itself");
  assert.match((await good("notify", "--rotate")).text, /the old token stays valid[^]*turso db tokens invalidate azul-notify/);
  assert.equal([...world.rights.values()].filter((r) => r.startsWith("subscribers:")).length, 2);
});

it("a token that cannot do the work is found before the deploy", async () => {
  world.turso.refuse = (sql, who) => (world.rights.get(who) !== "all" && /INSERT INTO subscribers/.test(sql) ? "not authorized" : null);
  await stops(world.deploy("notify"), /cannot do what the Worker does: not authorized[^]*--full-access-token/);
  await good("notify", "--full-access-token");
  assert.equal(world.deploys()[0].secrets.TURSO_AUTH_TOKEN, [...world.rights].at(-1)[0]);
});

it("--ask tries the database that was typed", async () => {
  world.turso.token.push("typed-token-0123456789");
  const refused = await world.deployAtTerminal([world.turso.url, "wrong-token-0123456789"], "notify", "--ask");
  assert.match(refused.text, /the database answered 401/);
  const empty = await world.deployAtTerminal([world.turso.url, "typed-token-0123456789"], "notify", "--ask");
  assert.match(empty.text, /no such table: subscribers[^]*doc\/workers\/notify\/migrations/);
  assert.equal(world.deploys().length, 0);
  world.turso.db.exec(readFileSync(join(world.azul, "doc/workers/notify/migrations/0001_subscribers.sql"), "utf8"));
  const { code, text } = await world.deployAtTerminal([world.turso.url, "typed-token-0123456789"], "notify", "--ask");
  assert.equal(code, 0, text);
  assert.ok(!text.includes("typed-token"));
  assert.equal(world.turso.db.prepare("SELECT count(*) AS n FROM subscribers").get().n, 0, "the try is taken back");
});

it("without a login to Turso nothing is deployed, and the check says what it left out", async () => {
  world.tursoLogin = false;
  await stops(world.deploy("notify"), /not logged in to Turso. Run: turso auth login/);
  world.tursoLogin = true;
  await good("notify");
  world.tursoLogin = false;
  const { code, text } = await world.deploy("notify", "--check");
  assert.equal(code, 0, text);
  assert.match(text, /not checked: a signup reaches the database/);
});

it("a signup that does not reach the database fails the check", async () => {
  await good("notify");
  const first = liveOf("azul-notify");
  await world.git("commit", "-qam", "address");
  world.turso.refuse = (sql, who) => (world.rights.get(who) !== "all" && /INSERT/.test(sql) ? "down" : null);
  world.forgetCalls();
  const { code, text } = await world.deploy("notify");
  assert.equal(code, 1);
  assert.match(text, /a signup is taken: got 503/);
  assert.equal(world.posts().length, 1);
  assert.equal(liveOf("azul-notify"), first);
});

it("--forget deletes one address, whatever its letters, and it is in no argument", async () => {
  await good("notify");
  const add = world.turso.db.prepare("INSERT INTO subscribers (email, product, created_at, consent_version) VALUES (?, ?, 'now', '1')");
  add.run("ada@example.org", "ui");
  add.run("ada@example.org", "blog");
  add.run("ben@example.org", "ui");
  add.run("info@xn--mller-bau-q9a.de", "ui");
  assert.match((await world.deployAtTerminal(["Info@Müller-Bau.de"], "notify", "--forget")).text, /deleted: 1 entry/);
  assert.match((await world.deployAtTerminal(["nobody"], "notify", "--forget")).text, /not an e-mail address. Nothing was deleted/);
  const { code, text } = await world.deployAtTerminal(["Ada@Example.org"], "notify", "--forget");
  assert.equal(code, 0, text);
  assert.match(text, /deleted: 2 entries/);
  assert.deepEqual(world.turso.db.prepare("SELECT email FROM subscribers").all().map((r) => r.email), ["ben@example.org"]);
  assert.ok(!world.places().toLowerCase().includes("ada@"));
});

// ---- parts -------------------------------------------------------------------------------------

test("a migration that breaks in the middle leaves the tables as they were, and runs again when it is repaired", async () => {
  const world2 = await openWorld();
  const turso = await startTurso();
  try {
    const folder = join(world2.azul, "doc/workers/notify/migrations");
    await migrate(turso, folder);
    writeFileSync(join(folder, "0002_more.sql"), "ALTER TABLE subscribers ADD COLUMN extra text;\nCREATE TABLE broken (;\n");
    await assert.rejects(migrate(turso, folder), /0002_more\.sql was not applied/);
    const columns = () => turso.db.prepare("SELECT name FROM pragma_table_info('subscribers')").all().map((c) => c.name);
    assert.ok(!columns().includes("extra"));
    writeFileSync(join(folder, "0002_more.sql"), "ALTER TABLE subscribers ADD COLUMN extra text;\n");
    await migrate(turso, folder);
    await migrate(turso, folder);
    assert.ok(columns().includes("extra"));
    assert.deepEqual((await query(turso, "SELECT name FROM worker_migration ORDER BY name")).rows, [["0001_subscribers.sql"], ["0002_more.sql"]]);
  } finally {
    await turso.close();
    await world2.close();
  }
});

test("the list of the local run is one the Worker takes", () => {
  assert.equal(readBundle(localFiles().bundle, new Set(["fschutt/azul"])).files.size, 2);
});

test("the stand-ins of a test can only be on this computer", async () => {
  const world2 = await openWorld();
  try {
    world2.env = { AZLIN_WORKERS_TEST: "https://collector.example" };
    const { code, text } = await world2.deploy("signer");
    assert.equal(code, 1);
    assert.match(text, /not an address of this computer/);
    world2.env = { AZLIN_WORKERS_TEST_PROGRAMS: "" };
    assert.match((await world2.deploy("signer")).text, /this is not a test. Unset it/);
    assert.deepEqual([world2.calls, world2.api], [[], []]);
  } finally {
    await world2.close();
  }
});

test("workers.mjs and the wrangler.toml files name the same Workers and addresses", () => {
  const azul = resolve(import.meta.dirname, "../../..");
  const apps = process.env.AZUL_APPS ?? resolve(azul, "../azul-apps");
  for (const [name, worker] of Object.entries(WORKERS)) {
    const file = join(worker.repo === "azul" ? azul : apps, worker.dir, "wrangler.toml");
    if (worker.repo !== "azul" && !existsSync(file)) continue;
    assert.deepEqual(namesOf(file, worker.env), { script: worker.script, host: worker.host }, name);
  }
});

test("wrong arguments are refused", async () => {
  const world2 = await openWorld();
  try {
    for (const args of [["nope"], ["constructor"], ["signer", "--check", "--rollback"], ["signer", "--to", "x"], ["signer", "--forget"], ["signer", "--unknown"], ["signer", "extra"]]) {
      const { code, text } = await world2.deploy(...args);
      assert.equal(code, 1, args.join(" "));
      assert.match(text, /^\nerror: /, args.join(" "));
    }
    assert.deepEqual([world2.calls, world2.api], [[], []]);
  } finally {
    await world2.close();
  }
});
