// The check of a Worker on this computer: `wrangler dev` runs it in workerd, the program Cloudflare runs Workers with, and a small
// server with SQLite stands in for Turso. Nothing leaves the computer, and every key is made for the run.
//
// This is the only place that takes Wrangler, because it brings the stand-ins for buckets, sites and rate limits. It is code of many people, so it comes
// by the lock file of local/ (each package with its hash), no package runs a script when it is installed, and it gets an environment without any token and
// a home folder of its own.

import { spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import http from "node:http";
import { homedir } from "node:os";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";

import { KIND, LIST_KEY, SCHEMA, makeBundle, objectKey } from "../../doc/workers/downloads/list.js";
import { migrate } from "./database.mjs";
import { openClient } from "./net.mjs";
import { Stop, run, say, step } from "./programs.mjs";
import { applySchema } from "./schema.mjs";

/** Turso's HTTP interface over a SQLite database in memory: `execute`, `sequence`, `close`, and one stream at a time by its baton. */
export async function startTurso({ token = "local-token" } = {}) {
  const db = new DatabaseSync(":memory:");
  const state = { db, token, refuse: null, seen: [] };
  let open = null;
  let batons = 0;
  const typed = (v) => (v === null ? { type: "null" } : typeof v === "bigint" || typeof v === "number" ? { type: "integer", value: String(v) } : { type: "text", value: String(v) });
  const plain = (v) => (v.type === "null" ? null : v.type === "integer" ? BigInt(v.value) : v.value);

  function one(request, who) {
    if (request.type === "close") return { type: "close" };
    const sql = request.type === "sequence" ? request.sql : request.stmt.sql;
    const no = state.refuse?.(sql, who);
    if (no) throw new Error(no);
    if (request.type === "sequence") {
      db.exec(sql);
      return { type: "sequence" };
    }
    const statement = db.prepare(sql);
    const args = (request.stmt.args ?? []).map(plain);
    const cols = statement.columns().map((c) => ({ name: c.name, decltype: c.type }));
    if (cols.length === 0) return { type: "execute", result: { cols, rows: [], affected_row_count: Number(statement.run(...args).changes) } };
    statement.setReturnArrays(true);
    statement.setReadBigInts(true);
    const rows = statement.all(...args).map((r) => r.map(typed));
    const changed = /^\s*(insert|update|delete)/i.test(sql) ? Number(db.prepare("SELECT changes() AS n").get().n) : 0;
    return { type: "execute", result: { cols, rows, affected_row_count: changed } };
  }

  const server = http.createServer(async (req, res) => {
    let body = "";
    for await (const chunk of req) body += chunk;
    const answer = (status, data) => res.writeHead(status, { "Content-Type": "application/json" }).end(JSON.stringify(data));
    if (req.url !== "/v2/pipeline") return answer(404, {});
    const who = (req.headers.authorization ?? "").replace(/^Bearer /, "");
    state.seen.push({ who, body });
    if (![].concat(state.token).includes(who)) return answer(401, { error: "unauthorized" });
    const { baton, requests } = JSON.parse(body);
    if (baton && baton !== open) return answer(400, { error: "the stream is closed" });
    const results = requests.map((r) => {
      try {
        return { type: "ok", response: one(r, who) };
      } catch (error) {
        return { type: "error", error: { message: error.message, code: "SQLITE_ERROR" } };
      }
    });
    const closed = requests.some((r) => r.type === "close");
    // The end of a stream ends its transaction, as at Turso.
    if (closed && db.isTransaction) db.exec("ROLLBACK");
    open = closed ? null : `baton-${(batons += 1)}`;
    return answer(200, { baton: open, base_url: null, results });
  });
  await new Promise((done) => server.listen(0, "127.0.0.1", done));
  state.url = `http://127.0.0.1:${server.address().port}`;
  state.close = () => {
    server.closeAllConnections();
    return new Promise((done) => server.close(done));
  };
  return state;
}

const freePort = () =>
  new Promise((done) => {
    const probe = http.createServer().listen(0, "127.0.0.1", () => {
      const { port } = probe.address();
      probe.close(() => done(port));
    });
  });

/** Two files for the downloads, one in the bucket and one only at the (local) release, and the list of them. */
export function localFiles() {
  const inBucket = Buffer.from("the file of the bucket ".repeat(40_000));
  const atRelease = Buffer.from("the file of the release ".repeat(30_000));
  const entry = (bytes) => ({ size: bytes.length, sha256: createHash("sha256").update(bytes).digest("hex") });
  const files = { "check/bucket.bin": entry(inBucket), "check/release.bin": entry(atRelease) };
  const origins = { "check/bucket.bin": { r2: true }, "check/release.bin": { github: { repo: "fschutt/azul", tag: "check", name: "release.bin" } } };
  const bundle = makeBundle(JSON.stringify({ kind: KIND, schema: SCHEMA, serial: 1, files }), Buffer.from("local"), origins);
  return { inBucket, atRelease, bundle, key: objectKey(files["check/bucket.bin"].sha256) };
}

const LOCAL = join(import.meta.dirname, "local");

/** What the packages of npm may see: where the programs are, and a home folder of this run. Cargo and rustup keep theirs, for a Worker in Rust. */
export function bareEnv(temp, env = process.env) {
  const home = join(temp, "home");
  mkdirSync(home, { recursive: true });
  const kept = Object.fromEntries(["PATH", "TMPDIR", "LANG", "LC_ALL"].filter((name) => env[name] !== undefined).map((name) => [name, env[name]]));
  return {
    ...kept, HOME: home, CARGO_HOME: env.CARGO_HOME ?? join(homedir(), ".cargo"), RUSTUP_HOME: env.RUSTUP_HOME ?? join(homedir(), ".rustup"),
    WRANGLER_SEND_METRICS: "false", NO_COLOR: "1", CI: "1", CLOUDFLARE_INCLUDE_PROCESS_ENV: "false",
  };
}

/** Installs what the lock file in `folder` says. No script of a package runs, and npm itself sees no token. */
export function npmCi(folder, temp) {
  return run("env", ["-i", ...Object.entries(bareEnv(temp)).map(([k, v]) => `${k}=${v}`), "npm", "ci", "--ignore-scripts", "--no-audit", "--no-fund"], { cwd: folder });
}

/** Installs Wrangler as the lock file says, once, and gives its path. */
function wranglerOf(temp) {
  const program = join(LOCAL, "node_modules/wrangler/bin/wrangler.js");
  const wanted = JSON.parse(readFileSync(join(LOCAL, "package.json"), "utf8")).devDependencies.wrangler;
  const there = join(LOCAL, "node_modules/wrangler/package.json");
  if (!existsSync(there) || JSON.parse(readFileSync(there, "utf8")).version !== wanted) {
    say(`  Wrangler ${wanted} is installed into scripts/workers/local (about 200 MB)`);
    const done = npmCi(LOCAL, temp);
    if (!done.ok) throw new Stop(`npm did not install it:\n${(done.err || done.out).trim().slice(-600)}`);
  }
  return program;
}

async function fillBucket(worker, dir, temp) {
  const { inBucket, atRelease, bundle, key: object } = localFiles();
  const put = (key, bytes) => {
    const file = join(temp, "object");
    writeFileSync(file, bytes);
    const words = Object.entries(bareEnv(temp)).map(([k, v]) => `${k}=${v}`);
    const done = run("env", ["-i", ...words, process.execPath, wranglerOf(temp), "r2", "object", "put", `${worker.bucket}/${key}`, "--file", file, "--local", "--persist-to", join(temp, "state")], { cwd: dir });
    if (!done.ok) throw new Stop(`the local bucket did not take ${key}: ${(done.err || done.out).slice(-400)}`);
  };
  put(object, inBucket);
  put(LIST_KEY, bundle);
  // The release: it redirects to another path, like GitHub does, and says who it is in its headers.
  const release = http.createServer((req, res) => {
    if (req.url === "/fschutt/azul/releases/download/check/release.bin") return res.writeHead(302, { Location: "/asset" }).end();
    if (req.url !== "/asset") return res.writeHead(404).end();
    const m = /^bytes=(\d+)-(\d+)$/.exec(req.headers.range ?? "");
    const part = m ? atRelease.subarray(Number(m[1]), Number(m[2]) + 1) : atRelease;
    res.writeHead(m ? 206 : 200, { Server: "github.com", "Content-Length": part.length, ...(m ? { "Content-Range": `bytes ${m[1]}-${m[2]}/${atRelease.length}` } : {}) }).end(part);
  });
  await new Promise((done) => release.listen(0, "127.0.0.1", done));
  return { origin: `http://127.0.0.1:${release.address().port}`, close: () => new Promise((done) => release.close(done)) };
}

/** Starts the Worker in workerd and runs `use(address)`. */
async function inWorkerd(worker, dir, temp, vars, use) {
  const port = await freePort();
  const args = [wranglerOf(temp), "dev", "--port", String(port), "--ip", "127.0.0.1", "--inspector-port", "0", "--persist-to", join(temp, "state"), "--show-interactive-dev-session=false", "--env", worker.env ?? ""];
  for (const [k, v] of Object.entries(vars)) args.push("--var", `${k}:${v}`);
  // A group of its own, so that Wrangler and workerd both end with it.
  const child = spawn(process.execPath, args, { cwd: dir, detached: true, stdio: ["ignore", "pipe", "pipe"], env: bareEnv(temp) });
  let log = "";
  for (const stream of [child.stdout, child.stderr]) stream.setEncoding("utf8").on("data", (d) => (log = (log + d).slice(-20_000)));
  const ended = new Promise((done) => child.on("exit", done));
  try {
    const address = `http://127.0.0.1:${port}`;
    const until = Date.now() + (worker.builds ? 20 * 60_000 : 60_000);
    for (;;) {
      if (child.exitCode !== null) throw new Stop(`the Worker did not start:\n${log.slice(-1500)}`);
      const up = await fetch(address + worker.health, { signal: AbortSignal.timeout(3000) }).then((r) => r.status === 200, () => false);
      if (up) break;
      if (Date.now() > until) throw new Stop(`the Worker did not start in time:\n${log.slice(-1500)}`);
      await new Promise((done) => setTimeout(done, 300));
    }
    return await use(address);
  } finally {
    if (child.exitCode === null) process.kill(-child.pid, "SIGTERM");
    await Promise.race([ended, new Promise((done) => setTimeout(done, 5000).unref())]);
  }
}

export async function checkLocally(o, repo, dir, temp, { runCheck }) {
  const { worker, name } = o;
  step(`${name} in workerd on this computer`);
  if (readdirSync(dir).includes(".dev.vars")) throw new Stop(`${join(worker.dir, ".dev.vars")} would change what is tested. Move it away for the run`);
  if (worker.builds) say(`  ${worker.builds}`);
  const secrets = worker.localSecrets?.() ?? Object.fromEntries((worker.secrets ?? []).map((s) => [s.name, s.make()]));
  const vars = { RELEASE: "local", ...secrets, ...Object.fromEntries((worker.settings ?? []).map((s) => [s.name, s.example])) };
  let turso = null;
  let release = null;
  try {
    if (worker.database) {
      turso = await startTurso();
      if (worker.database.migrations) await migrate(turso, join(dir, worker.database.migrations));
      else await applySchema(turso, repo, worker.database);
      Object.assign(vars, { [worker.database.url]: turso.url, [worker.database.token]: turso.token });
    }
    if (worker.bucket) {
      release = await fillBucket(worker, dir, temp);
      vars.RELEASE_ORIGIN = release.origin;
    }
    await inWorkerd(worker, dir, temp, vars, async (address) => {
      const db = turso && { url: turso.url, token: turso.token };
      await runCheck(worker, { send: openClient(address), db, dns: null, secrets, local: true }, 1);
    });
  } finally {
    await turso?.close();
    await release?.close();
  }
  say("  passed");
}

/** Reads the name and the address of a wrangler.toml, for the test that compares them with workers.mjs. */
export function namesOf(file, env) {
  const text = readFileSync(file, "utf8");
  const part = env ? text.slice(text.indexOf(`[env.${env}]`)) : text;
  return { script: /^name = "([^"]+)"/m.exec(part)?.[1], host: /pattern = "([^"]+)", custom_domain = true/.exec(part)?.[1] };
}
