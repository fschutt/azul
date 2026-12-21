// The one command that brings a Worker online. deploy.sh explains it.

import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";

import { normalizeEmail } from "../../doc/workers/notify/validate.js";
import { ZONE, builtBindings, compareBindings, openCloudflare, testOrigin } from "./cloudflare.mjs";
import { endpoint, migrate, openTurso, probe, query, tursoToken } from "./database.mjs";
import { openClient, openDns } from "./net.mjs";
import { Stop, ask, holdInterrupts, keychainAdd, keychainGet, openNotes, run, say, step, wrangler } from "./programs.mjs";
import { applySchema } from "./schema.mjs";
import { KEY_NAME, isPublishedKey, keyOfRecords, publicOf, signerKey } from "./signer_key.mjs";
import { WORKERS } from "./workers.mjs";

const AZUL = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const sleep = (ms) => new Promise((done) => setTimeout(done, testOrigin() ? Math.min(ms, 20) : ms));
/** Tries again whatever the reason was: for the steps that decide what stays live. */
async function insist(action, tries = 6) {
  for (let n = 1; ; n += 1) {
    try {
      return await action();
    } catch (error) {
      if (n >= tries) throw error;
      say(`  again: ${error.message}`);
      await sleep(10_000);
    }
  }
}
const minutes = (n) => (testOrigin() ? 3000 : n * 60_000);

function options() {
  let parsed;
  try {
    parsed = parseArgs({
      allowPositionals: true,
      options: {
        "dry-run": { type: "boolean" }, local: { type: "boolean" }, check: { type: "boolean" }, rollback: { type: "boolean" },
        forget: { type: "boolean" }, ask: { type: "boolean" }, rotate: { type: "boolean" }, "full-access-token": { type: "boolean" },
        "allow-dirty": { type: "boolean" }, settings: { type: "boolean" }, help: { type: "boolean", short: "h" },
        to: { type: "string" }, apps: { type: "string" }, drop: { type: "string", multiple: true, default: [] },
      },
    });
  } catch (error) {
    throw new Stop(`${error.message.split(". ")[0]}. See: scripts/workers/deploy.sh --help`);
  }
  const { values: o, positionals } = parsed;
  if (o.help) {
    const text = readFileSync(join(AZUL, "scripts/workers/deploy.sh"), "utf8").split("\nset -euo")[0];
    say(text.split("\n").slice(1).map((l) => l.replace(/^# ?/, "")).join("\n"));
    process.exit(0);
  }
  const [name, ...rest] = positionals;
  const worker = Object.hasOwn(WORKERS, name ?? "") ? WORKERS[name] : null;
  if (!worker || rest.length > 0) throw new Stop(`name one Worker: ${Object.keys(WORKERS).join(", ")}`);
  const modes = ["dry-run", "local", "check", "rollback", "forget"].filter((m) => o[m]);
  if (modes.length > 1) throw new Stop(`--${modes.join(" and --")} do not go together`);
  if (o.to && !o.rollback) throw new Stop("--to goes with --rollback");
  if (o.forget && name !== "notify") throw new Stop("--forget goes with notify");
  return { ...o, mode: modes[0] ?? "deploy", name, worker };
}

/** The folder of the repository the Worker is in. */
function repoOf(worker, o) {
  if (worker.repo === "azul") return AZUL;
  const places = o.apps || process.env.AZUL_APPS ? [resolve(o.apps || process.env.AZUL_APPS)] : [resolve(AZUL, "../azul-apps"), resolve(AZUL, "../../azul-apps")];
  const found = places.find((p) => existsSync(join(p, worker.dir, "wrangler.toml")));
  if (!found) throw new Stop(`${worker.dir} is not in ${places.join(" or ")}. Name the checkout of azul-apps: --apps DIR`);
  if (!readFileSync(join(found, worker.dir, "wrangler.toml"), "utf8").includes(`"${worker.host}"`)) {
    throw new Stop(`${found} does not know the address ${worker.host} yet. The change is on the branch ci-wip/workers-live of azul-apps. Name a checkout that has it: --apps DIR`);
  }
  return found;
}

/** A Rust Worker takes crates from the azul checkout beside azul-apps. Without them cargo fails after minutes, with another message. */
function checkSiblings(repo, worker) {
  if (!worker.builds) return;
  const manifest = readFileSync(join(repo, "iso/Cargo.toml"), "utf8");
  const lost = [...manifest.matchAll(/path = "(\.\.\/\.\.\/azul\/[^"]+)"/g)].map((m) => resolve(repo, "iso", m[1])).filter((p) => !existsSync(join(p, "Cargo.toml")));
  if (lost.length > 0) throw new Stop(`the build needs ${lost.length} crates of azul that are not there, the first is ${lost[0]}.\nThis commit of azul-apps was made for another version of azul. The one for today's azul is on the branch ci-wip/azul-today, until it is on main`);
}

/** The commit the files are of. */
function commitOf(repo, worker, { allowDirty }) {
  const git = (...args) => run("git", ["-C", repo, ...args]);
  const head = git("rev-parse", "HEAD");
  if (!head.ok) throw new Stop(`${repo} is not a git checkout`);
  const changed = git("status", "--porcelain", "--", worker.dir, ...(worker.also ?? [])).out.trim();
  if (changed && !allowDirty) throw new Stop(`these files are not committed, so nobody could say later what is live:\n${changed}\nCommit them, or say --allow-dirty`);
  return head.out.trim().slice(0, 10) + (changed ? "-dirty" : "");
}

function runTests(worker, dir) {
  step("The tests of the Worker");
  if (!worker.tests) return say("  they are Rust tests of azul-apps and do not run here");
  const done = run(process.execPath, ["--disable-warning=ExperimentalWarning", "--test", ...worker.tests], { cwd: dir, env: { NODE_TEST_CONTEXT: undefined } });
  const count = (word) => Number(new RegExp(`^(?:# |ℹ )${word} (\\d+)$`, "m").exec(done.out)?.[1] ?? 0);
  if (!done.ok || count("pass") === 0) throw new Stop(`they fail:\n${done.out.split("\n").filter((l) => /^\s*(✖|not ok)/.test(l)).slice(0, 20).join("\n")}`);
  say(`  ${count("pass")} passed`);
}

// Always said, also when it is none: Wrangler would take it from CLOUDFLARE_ENV, and add it to the name of the Worker.
const envFlags = (worker) => ["--env", worker.env ?? ""];
const varFlags = (vars) => Object.entries(vars).flatMap(([k, v]) => ["--var", `${k}:${v}`]);

/** What Wrangler wrote down about its deploy: `worker_name`, `version_id`. */
function deployed(record) {
  if (!existsSync(record)) return null;
  const lines = readFileSync(record, "utf8").split("\n").filter(Boolean).map((line) => JSON.parse(line));
  return lines.find((line) => line.type === "deploy") ?? null;
}

/** Builds as a deploy would, without a login, and gives the bindings. */
function build(worker, dir, vars, temp) {
  const file = join(temp, "upload.form");
  const record = join(temp, "build.ndjson");
  const done = wrangler(["deploy", "--dry-run", "--outfile", file, ...envFlags(worker), ...varFlags(vars)], { cwd: dir, env: { WRANGLER_OUTPUT_FILE_PATH: record } });
  if (!done.ok || !existsSync(file)) throw new Stop(`the build failed:\n${(done.err || done.out).trim().slice(-1500)}`);
  // Wrangler goes on after a field it does not know, and the binding is not there.
  if (/Unexpected fields found/i.test(done.out + done.err)) throw new Stop("wrangler.toml has a field that Wrangler does not know, and a binding would be lost");
  const name = deployed(record)?.worker_name;
  if (name !== worker.script) throw new Stop(`Wrangler would deploy ${name}, not ${worker.script}`);
  const bindings = builtBindings(readFileSync(file));
  for (const [name, value] of Object.entries(worker.must ?? {})) {
    const found = bindings.find((b) => b.name === name)?.text;
    if (found !== value) throw new Stop(`${name} is ${JSON.stringify(found)} in wrangler.toml, and must be ${JSON.stringify(value)} for this deploy`);
  }
  return bindings;
}

function printPlan(worker, o) {
  step("A deploy does this");
  const db = worker.database;
  const lines = [
    `find the account that holds ${ZONE}, and check that ${worker.host} is free or belongs to ${worker.script}`,
    "compare the bindings with the live version, and stop when one would be lost",
    ...(db ? [o.ask ? `ask for ${db.url} and ${db.token}` : `make the Turso database ${db.name} if it is not there, and bring its tables up to date`, ...(o.ask ? [] : [`make a token for the Worker (${db.rights.join(" ")}), try it, and send it as ${db.token}, if the Worker has none`])] : []),
    ...(worker.bucket ? [`make the R2 bucket ${worker.bucket} if it is not there (R2 must be switched on in the dashboard)`] : []),
    ...(worker.settings ?? []).map((s) => `ask for ${s.name} the first time: ${s.label}`),
    ...(worker.secrets ?? []).map((s) => (o.ask ? `ask for ${s.name}, if the Worker has none` : `take ${s.name} from the keychain of this Mac; the first time, make it and keep it there`)),
    `deploy ${worker.script} to https://${worker.host} (Cloudflare makes the DNS record and the certificate)`,
    `wait until ${worker.health} answers, and run the check`,
    "note the version as good, or go back to the version before when the check fails",
    ...(worker.writesAddress ? [`write the address into ${worker.writesAddress.file}`] : []),
  ];
  lines.forEach((line, i) => say(`  ${i + 1}. ${line}`));
}

// ---- the steps of a deploy ---------------------------------------------------------------------

/** Stops when the address belongs to something else. Without a terminal Wrangler would replace it and not ask. */
async function checkAddress(cloudflare, dns, worker) {
  // Also proves, before anything changes, that this network lets the check ask the name servers.
  const known = await dns.exists(worker.host);
  const domains = await cloudflare.domains();
  const owner = domains.get(worker.host) ?? null;
  if (owner !== null && owner !== worker.script) throw new Stop(`${worker.host} belongs to the Worker ${owner}. Take it away there first`);
  if (owner === null && known) throw new Stop(`${worker.host} has a DNS record already, and the deploy would replace it. Look at it in the dashboard, and delete it when nothing needs it`);
  const lost = [...domains].filter(([host, script]) => script === worker.script && host !== worker.host).map(([host]) => host);
  if (lost.length > 0) throw new Stop(`${worker.script} also has the address ${lost.join(", ")}, and the deploy would take it away`);
  say(owner ? `  ${worker.host} belongs to ${worker.script}` : `  ${worker.host} is free`);
}

async function settingsOf(worker, notes, name, again) {
  const vars = {};
  for (const setting of worker.settings ?? []) {
    let value = notes.setting(name, setting.name);
    if (value === null || again) {
      value = await ask(setting.label, { check: setting.check });
      notes.set(name, setting.name, value);
    }
    vars[setting.name] = value;
  }
  return vars;
}

/** The database with its tables, and the two secrets of the Worker when it needs new ones. */
async function prepareDatabase(worker, repo, dir, have, o) {
  const d = worker.database;
  const complete = have.includes(d.url) && have.includes(d.token);
  if (o.ask) {
    if (complete && !o.rotate) return { db: null, secrets: {} };
    const url = await ask(`${d.url}, the address of the database (libsql://... or https://...)`, { check: (v) => { try { endpoint(v); return null; } catch (e) { return e.message; } } });
    const token = await ask(`${d.token}, its token`, { hidden: true });
    const refused = await probe({ url, token }, d.probe);
    if (refused) throw new Stop(`the database does not do what the Worker needs: ${refused}. Are its tables there (${d.migrations ? join(worker.dir, d.migrations) : "azctl schema apply"})?`);
    say("  the database does what the Worker needs");
    return { db: null, secrets: { [d.url]: url, [d.token]: token } };
  }
  const db = openTurso(d.name);
  if (d.migrations) await migrate(db, join(dir, d.migrations));
  else await applySchema(db, repo, d);
  if (complete && !o.rotate) {
    say(`  the Worker has its token: kept (--rotate makes a new one)`);
    return { db, secrets: {} };
  }
  const flags = o["full-access-token"] ? d.rights.filter((_, i) => d.rights[i] !== "-p" && d.rights[i - 1] !== "-p") : d.rights;
  const token = tursoToken(d.name, flags);
  const refused = await probe({ url: db.url, token }, d.probe);
  if (refused) throw new Stop(`the token with the rights ${flags.join(" ") || "all"} cannot do what the Worker does: ${refused}\nTry again with --full-access-token`);
  say("  the token for the Worker does what it must");
  if (complete) say(`  the old token stays valid. When it leaked, end all tokens, and make a new one at once:\n    turso db tokens invalidate ${d.name} && scripts/workers/deploy.sh ${o.name} --rotate`);
  return { db, secrets: { [d.url]: db.url, [d.token]: token } };
}

/** A key that DNS providers would refuse from the first minute does not go live. */
async function checkSignerKey(key, dns, replaces) {
  if (isPublishedKey(key)) throw new Stop("this is the throw-away key of the tests. It is printed in the repository, so everybody could sign with it");
  const records = replaces ? await dns.txt(`${KEY_NAME}.${ZONE}`) : null;
  if (!records) return;
  let published;
  try {
    published = keyOfRecords(records);
  } catch {
    return; // records that nobody can read protect nothing
  }
  if (!published.equals(publicOf(key))) {
    throw new Stop(`the records of ${KEY_NAME}.${ZONE} hold another key than the keychain of this Mac, and the live Worker signs already. With this key every link would be refused.\nDeploy from the Mac that has the right key. To change the key on purpose: npx wrangler@4.168.0 secret delete SIGNER_KEY_V1 --name azlin-workspace-signer, then deploy, then replace the records`);
  }
}

async function ownSecrets(worker, have, o, dns) {
  const secrets = {};
  for (const secret of worker.secrets ?? []) {
    if (o.ask) {
      if (have.includes(secret.name)) continue;
      secrets[secret.name] = await ask(secret.name, { hidden: true });
      if (secret.from === "signer-key") await checkSignerKey(secrets[secret.name], dns, false);
    } else if (secret.from === "signer-key") {
      // Sent with every deploy: the check compares the signature with it.
      secrets[secret.name] = signerKey({ create: !have.includes(secret.name) });
      if (secrets[secret.name] === null) throw new Stop("the Worker has a key, and the keychain of this Mac has none. Deploy from the Mac that made it");
      await checkSignerKey(secrets[secret.name], dns, have.includes(secret.name));
    } else if (!have.includes(secret.name)) {
      const entry = `${worker.script}/${secret.name}`;
      let value = keychainGet(entry);
      if (value === null) {
        value = secret.make();
        keychainAdd(entry, value);
        say(`  made ${secret.name}. It is in the keychain of this Mac (io.azlin.workers, ${entry})`);
      }
      secrets[secret.name] = value;
    }
  }
  return secrets;
}

function prepareBucket(worker, cloudflare) {
  step(`Bucket ${worker.bucket}`);
  if (wrangler(["r2", "bucket", "info", worker.bucket, "--json"], { cloudflare }).ok) return say("  exists");
  say(`  + wrangler r2 bucket create ${worker.bucket}`);
  const made = wrangler(["r2", "bucket", "create", worker.bucket], { cloudflare });
  if (made.ok) return;
  if (/10042|enable R2/i.test(made.out + made.err)) throw new Stop("R2 is not switched on for this account. Cloudflare dashboard: Storage & databases, R2, add the subscription (it asks for a payment method)");
  throw new Stop(`the bucket was not made:\n${(made.err || made.out).trim().slice(-600)}`);
}

/** Asks the live address until the new version answers. */
async function waitFor(send, worker, release, limit, goOn) {
  const until = Date.now() + limit;
  let last = "";
  for (let n = 0; ; n += 1) {
    goOn();
    try {
      const answer = await send(worker.health, { timeout: 10_000 });
      last = `HTTP ${answer.status}`;
      if (answer.status === 200) {
        if (worker.noRelease) {
          await sleep(20_000);
          return;
        }
        if (answer.json?.release === release) return;
        last = "the version before still answers";
      }
    } catch (error) {
      last = error.code ?? error.message;
    }
    if (Date.now() > until) throw new Error(`the new version did not answer in time (${last})`);
    if (n % 6 === 5) say(`  waiting: ${last}`);
    await sleep(5000);
  }
}

/** The check of the Worker, up to three times: for a moment some requests still reach the version before. */
async function runCheck(worker, context, tries, goOn = () => {}) {
  for (let n = 1; ; n += 1) {
    goOn();
    const todo = [];
    try {
      await worker.check({ say, ...context, todo: (line) => todo.push(line) });
      goOn();
      return todo;
    } catch (error) {
      goOn();
      if (n >= tries) throw error;
      say(`  not yet: ${error.message}`);
      await sleep(10_000);
    }
  }
}

function printTodo(todo) {
  if (todo.length === 0) return;
  step("Still to do");
  for (const line of todo) say(`  ${line}`);
}

function writeAddress(repo, { file, key }, value) {
  const path = join(repo, file);
  const before = readFileSync(path, "utf8");
  const line = new RegExp(`^${key}[ \\t]*=[ \\t]*".*"[ \\t]*$`, "gm");
  if ((before.match(line) ?? []).length !== 1) throw new Stop(`${file} has no single line ${key}`);
  const after = before.replace(line, () => `${key} = "${value}"`);
  if (after === before) return;
  writeFileSync(path, after);
  say(`  ${file}: ${key} = "${value}". Commit this file, then build the site`);
}

// ---- the commands ------------------------------------------------------------------------------

async function dryRun(o, repo, dir, temp) {
  const { worker } = o;
  const commit = commitOf(repo, worker, { allowDirty: true });
  say(`${o.name}: ${worker.title}\n  ${worker.dir} at ${commit}${commit.endsWith("-dirty") ? ". A deploy stops at files that are not committed" : ""}`);
  checkSiblings(repo, worker);
  runTests(worker, dir);
  step("The build and its bindings");
  if (worker.builds) say(`  not built in a dry run (${worker.builds})`);
  else {
    const vars = Object.fromEntries([["RELEASE", "dry-run"], ...(worker.settings ?? []).map((s) => [s.name, s.example])]);
    const bindings = build(worker, dir, vars, temp);
    const { wrong } = compareBindings(bindings, [], { needed: worker.bindings });
    if (wrong.length > 0) throw new Stop(wrong.join("\n"));
    say(`  ${bindings.map((b) => b.name).join(", ")}`);
  }
  const secrets = [...(worker.database ? [worker.database.url, worker.database.token] : []), ...(worker.secrets ?? []).map((s) => s.name)];
  say(`  secrets: ${secrets.join(", ") || "none"}`);
  printPlan(worker, o);
  say("\nNothing was changed.");
}

async function deploy(o, repo, dir, temp) {
  const { worker, name } = o;
  const notes = openNotes();
  const commit = commitOf(repo, worker, { allowDirty: o["allow-dirty"] });
  say(`${name}: ${worker.title}, commit ${commit}`);
  checkSiblings(repo, worker);
  runTests(worker, dir);

  step("The account and the address");
  const cloudflare = await openCloudflare();
  say(`  the account "${cloudflare.accountName}" holds ${ZONE}`);
  const dns = await openDns(cloudflare.nameServers);
  await checkAddress(cloudflare, dns, worker);
  const before = await cloudflare.live(worker.script);
  say(before ? `  live now: version ${before}` : `  ${worker.script} does not exist yet: this is its first deploy`);

  const release = `${commit}-${Date.now().toString(36)}`;
  const vars = { ...(await settingsOf(worker, notes, name, o.settings)), ...(worker.noRelease ? {} : { RELEASE: release }) };

  step("The build, against the live version");
  if (worker.builds) say(`  ${worker.builds}`);
  const secretNames = [...(worker.database ? [worker.database.url, worker.database.token] : []), ...(worker.secrets ?? []).map((s) => s.name)];
  const built = build(worker, dir, vars, temp);
  const live = before ? await cloudflare.bindings(worker.script, before) : [];
  const { wrong, changes } = compareBindings(built, live, { needed: worker.bindings, secrets: secretNames, drop: o.drop });
  if (wrong.length > 0) throw new Stop(`${wrong.join("\n")}\nNothing was deployed. When a binding is meant to go: --drop NAME`);
  for (const change of changes) say(`  ${change}`);
  say(`  ${built.length} bindings, none lost`);

  // What works now must work afterwards: a point that is still open is no reason to go back, a point that was closed is.
  const send = openClient(`https://${worker.host}`, { dns });
  let nothingOpen = false;
  let answered = false;
  if (before) {
    step("The live version, before");
    try {
      answered = (await send(worker.health)).status === 200;
      const open = await runCheck(worker, { send, db: null, dns, secrets: {}, local: false, say: () => {} }, 2);
      nothingOpen = open.length === 0;
      say(nothingOpen ? "  passes its check" : `  passes its check, and this is open: ${open[0]}`);
    } catch (error) {
      say(`  does not pass its check: ${error.message}`);
    }
  }

  const have = before ? await cloudflare.secrets(worker.script) : [];
  let db = null;
  let secrets = {};
  if (worker.database) {
    step(`Database ${worker.database.name}`);
    ({ db, secrets } = await prepareDatabase(worker, repo, dir, have, o));
  }
  if (worker.bucket) prepareBucket(worker, cloudflare);
  Object.assign(secrets, await ownSecrets(worker, have, o, dns));
  const missing = secretNames.filter((s) => !have.includes(s) && !secrets[s]);
  if (missing.length > 0) throw new Stop(`the Worker still misses ${missing.join(", ")}`);

  step(`Deploying to https://${worker.host}`);
  const record = join(temp, "deploy.ndjson");
  const names = Object.keys(secrets);
  if (names.length > 0) say(`  with the secrets ${names.join(", ")} (not shown)`);
  // From here every way out goes through `goBack`, or notes the version as good.
  const hold = holdInterrupts();
  let version = null;
  let todo = [];
  try {
    const done = wrangler(
      ["deploy", ...envFlags(worker), ...varFlags(vars), "--tag", commit.slice(0, 25), "--message", `deploy.sh ${name} ${release}`, ...(names.length > 0 ? ["--secrets-file", "/dev/stdin"] : [])],
      { cwd: dir, cloudflare, ...(testOrigin() ? { timeout: 4000 } : {}), input: names.length > 0 ? JSON.stringify(secrets) : "", env: { WRANGLER_OUTPUT_FILE_PATH: record } },
    );
    if (!done.ok) throw new Error(`Wrangler stopped:\n${(done.err || done.out).trim().slice(-1200)}`);
    const wrote = deployed(record);
    version = wrote?.version_id ?? null;
    if (!version) throw new Error("Wrangler did not say which version it deployed");
    if (wrote.worker_name !== worker.script) throw new Error(`Wrangler deployed ${wrote.worker_name}, not ${worker.script}. Look at ${worker.host} in the dashboard`);
    say(`  version ${version}`);

    step("The check of the live Worker");
    if (!before) say("  a new address takes a few minutes: the DNS record and the certificate are being made");
    await insist(async () => {
      const now = await cloudflare.live(worker.script);
      if (now !== version) throw new Error(`${now} is live, not the new version`);
    });
    const client = worker.noRelease ? openClient(`https://${worker.host}`, { dns, headers: { "Cloudflare-Workers-Version-Overrides": `${worker.script}="${version}"` } }) : send;
    await waitFor(client, worker, release, minutes(answered ? 4 : 15), hold.goOn);
    todo = await runCheck(worker, { send: client, db, dns, secrets, local: false }, 3, hold.goOn);
    if (nothingOpen && todo.length > 0) throw new Error(`this worked before the deploy, and does not now: ${todo[0]}`);
  } catch (error) {
    return await goBack({ cloudflare, dns, worker, name, before, version, failure: error.message, db });
  } finally {
    hold.release();
  }

  step("Done");
  const result = `https://${worker.host} runs version ${version}, and it passed the check`;
  say(`  ${result}`);
  try {
    notes.addGood(name, { version, release, at: new Date().toISOString() });
    if (worker.writesAddress) writeAddress(repo, worker.writesAddress, `https://${worker.host}`);
  } catch (error) {
    throw new Stop(`${error.message}\nThe deploy itself is fine: ${result}`);
  }
  printTodo(todo);
}

/** After a failure: the version from before gets all requests again. The last line always says what is live. */
async function goBack({ cloudflare, dns, worker, name, before, version, failure, db }) {
  say(`\nThe deploy failed: ${failure}`);
  const stuck = (error) => {
    const command = before ? `--rollback --to ${before}` : "--check";
    const state = version ? `The new version ${version} is probably LIVE, and it did NOT pass the check` : "It is NOT known which version is live";
    return new Stop(`it was not possible to go back: ${error.message}\n${state}. As soon as Cloudflare answers, run:\n  scripts/workers/deploy.sh ${name} ${command}`);
  };
  const ask = () => insist(() => cloudflare.live(worker.script)).catch((error) => Promise.reject(stuck(error)));
  let live = await ask();
  if (live === before) {
    // A request that Wrangler sent before it ended may still arrive.
    await sleep(20_000);
    live = await ask();
  }
  if (live === before) throw new Stop(before ? `the version before (${before}) is still live. Nothing changed for anybody` : "nothing is live");
  if (!before) {
    const has = await insist(() => cloudflare.domains()).then((all) => all.get(worker.host) === worker.script, () => null);
    const place = has === null ? `Version ${live} is at Cloudflare, and it is not known whether ${worker.host} leads to it` : has ? `Version ${live} stays at https://${worker.host}` : `Version ${live} is at Cloudflare, and ${worker.host} does not lead to it`;
    throw new Stop(`this was the first deploy of ${worker.script}, so there is no version to go back to. ${place}. It did NOT pass the check, and nothing uses it yet.\nRun the command again, or look at it with: scripts/workers/deploy.sh ${name} --check`);
  }
  step(`Going back to ${before}`);
  await insist(() => cloudflare.goTo(worker.script, before, "deploy.sh: the check of the new version failed")).catch((error) => Promise.reject(stuck(error)));
  await sleep(15_000);
  try {
    await runCheck(worker, { send: openClient(`https://${worker.host}`, { dns }), db, dns, secrets: {}, local: false }, 3);
  } catch (error) {
    throw new Stop(`version ${before} is live again, and it does not pass the check either: ${error.message}\nThe fault may be outside of the Worker (the database, the DNS records)`);
  }
  throw new Stop(`version ${before} is live again and passes the check. The new version is not live`);
}

async function rollback(o) {
  const { worker, name } = o;
  const cloudflare = await openCloudflare();
  const live = await cloudflare.live(worker.script);
  if (!live) throw new Stop(`${worker.script} does not exist`);
  const notes = openNotes();
  const good = notes.good(name);
  // The list has the newest first. Back is always older: a version that somebody left does not come again.
  const target = o.to ?? good[good.findIndex((g) => g.version === live) + 1]?.version;
  if (!target) throw new Stop(`no older version of ${name} passed the check on this computer. Name one: --to VERSION (npx wrangler@4.168.0 versions list --name ${worker.script})`);
  if (!/^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$/.test(target)) throw new Stop("a version looks like 01234567-89ab-cdef-0123-456789abcdef");
  if (target === live) throw new Stop(`${target} is live already`);
  say(`  live now: ${live}\n  going to: ${target}${good.some((g) => g.version === target) ? " (it passed the check)" : ""}`);
  try {
    await insist(() => cloudflare.goTo(worker.script, target, "deploy.sh --rollback"));
  } catch (error) {
    throw new Stop(`${error.message}\nIt is NOT known which version is live: ${live} was, ${target} should be. As soon as Cloudflare answers, run:\n  scripts/workers/deploy.sh ${name} --rollback --to ${target}`);
  }
  // Whatever is newer than the target was left on purpose, and no later rollback goes there.
  const at = good.findIndex((g) => g.version === target);
  // A target the notes do not know is taken for older than the version that was live.
  const left = at >= 0 ? good.slice(0, at).map((g) => g.version) : [live];
  try {
    for (const version of left) notes.dropGood(name, version);
  } catch (error) {
    throw new Stop(`${error.message}\nVersion ${target} is live now, and the notes do not know it. It was not checked: scripts/workers/deploy.sh ${name} --check`);
  }
  await sleep(15_000);
  try {
    await check(o, cloudflare);
  } catch (error) {
    throw new Stop(`${error.message}\nVersion ${target} is live now`);
  }
  if (at < 0) notes.addGood(name, { version: target, release: "", at: new Date().toISOString() });
  say(`  version ${target} is live now`);
}

/** The database for a check, when somebody is logged in to Turso. */
function databaseForCheck(worker) {
  if (!worker.database?.migrations) return null;
  try {
    return openTurso(worker.database.name, { create: false });
  } catch (error) {
    if (error instanceof Stop) return null;
    throw error;
  }
}

async function check(o, cloudflare = null) {
  const { worker } = o;
  // The check needs no login: the name servers of the zone are public.
  const dns = await openDns(cloudflare?.nameServers ?? ["aron.ns.cloudflare.com", "matteo.ns.cloudflare.com"]);
  if (!(await dns.exists(worker.host))) throw new Stop(`https://${worker.host} is not online: the name has no DNS record`);
  step(`The check of https://${worker.host}`);
  const send = openClient(`https://${worker.host}`, { dns });
  const health = await send(worker.health);
  if (health.status !== 200) throw new Stop(`${worker.health} answers ${health.status}`);
  if (health.json?.release) say(`  deploy ${health.json.release}`);
  let todo;
  try {
    todo = await runCheck(worker, { send, db: databaseForCheck(worker), dns, secrets: {}, local: false }, 2);
  } catch (error) {
    throw new Stop(`the check failed: ${error.message}`);
  }
  if (todo.length > 0) {
    printTodo(todo);
    throw new Stop("the Worker answers, and something is still missing");
  }
  say("  passed");
}

/** Deletes an address from the news list. The address is asked for, so it is in no history of a shell. */
async function forget({ worker }) {
  // In the form the Worker stores: small letters, and a domain like müller.de as xn--mller-kva.de.
  const email = normalizeEmail(await ask("E-mail address to delete from the news list"));
  if (email === null) throw new Stop("that is not an e-mail address. Nothing was deleted");
  const db = openTurso(worker.database.name, { create: false });
  const { changed } = await query(db, "DELETE FROM subscribers WHERE email = ?", [email]);
  const { rows } = await query(db, "SELECT count(*) FROM subscribers WHERE email = ?", [email]);
  if (Number(rows[0]?.[0]) !== 0) throw new Stop("the address is still in the list");
  say(changed > 0 ? `  deleted: ${changed} ${changed === 1 ? "entry" : "entries"}` : "  the address was not in the list");
}

async function main() {
  const o = options();
  const temp = mkdtempSync(join(tmpdir(), "azlin-worker-"));
  try {
    if (o.mode === "forget") return await forget(o);
    if (o.mode === "check") return await check(o);
    if (o.mode === "rollback") return await rollback(o);
    const repo = repoOf(o.worker, o);
    const dir = join(repo, o.worker.dir);
    if (o.mode === "local") return await (await import("./local.mjs")).checkLocally(o, repo, dir, temp, { runCheck });
    if (o.mode === "dry-run") return await dryRun(o, repo, dir, temp);
    await deploy(o, repo, dir, temp);
  } finally {
    if (basename(temp).startsWith("azlin-worker-")) rmSync(temp, { recursive: true, force: true });
  }
}

main().catch((error) => {
  process.stderr.write(`\nerror: ${error instanceof Stop ? error.message : error.stack}\n`);
  process.exitCode = 1;
});
