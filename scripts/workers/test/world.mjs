// Everything outside of deploy.sh, on the loopback: Cloudflare's API, the live addresses, the name servers, and the programs npx
// (Wrangler), turso and security. Every call is written down, so a test asserts what was asked for, not that the stand-in said yes.
// The live addresses run the real code of the Workers, with the settings and secrets of the version that was deployed.

import { spawn } from "node:child_process";
import { chmodSync, cpSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import http from "node:http";
import { tmpdir } from "node:os";
import { basename, dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { startTurso } from "../local.mjs";
import notify from "../../../doc/workers/notify/worker.js";
import signer from "../../../apps/workspace-signer/worker/worker.js";
import downloads from "../../../doc/workers/downloads/worker.js";
import { fakeBucket } from "../../../doc/workers/downloads/test/fakes.js";

const AZUL = resolve(dirname(fileURLToPath(import.meta.url)), "../../..");
const CODE = { "azul-notify": notify, "azlin-workspace-signer": signer, "azlin-downloads": downloads };
const FOLDERS = { "azul-notify": "doc/workers/notify", "azlin-workspace-signer": "apps/workspace-signer/worker", "azlin-downloads": "doc/workers/downloads" };
const SCRIPTS = { notify: "azul-notify", signer: "azlin-workspace-signer", downloads: "azlin-downloads" };
export const HOSTS = { "azul-notify": "notify.azlin.io", "azlin-workspace-signer": "workspace.azlin.io", "azlin-downloads": "azlin.io" };
export const ACCOUNT = "a".repeat(32);

/** Stands in for npx, turso, security, gh and azlin_verify: hands its arguments and its input to the test and does what the answer says. */
const RELAY = `#!${process.execPath}
const { readFileSync, writeFileSync } = require("node:fs");
const input = process.stdin.isTTY ? "" : readFileSync(0, "utf8");
const env = Object.fromEntries(["CLOUDFLARE_ACCOUNT_ID", "CLOUDFLARE_API_TOKEN", "CLOUDFLARE_ENV", "WRANGLER_CI_OVERRIDE_NAME", "WRANGLER_OUTPUT_FILE_PATH"].map((k) => [k, process.env[k]]));
// node:http and not fetch: fetch gives up after ten seconds without a connection, which a busy machine takes
new Promise((done, failed) => {
  const call = require("node:http").request(process.env.AZLIN_WORKERS_TEST + "/program", { method: "POST" }, (answer) => {
    let text = "";
    answer.setEncoding("utf8").on("data", (part) => (text += part)).on("end", () => done(JSON.parse(text))).on("error", failed);
  });
  call.on("error", failed).end(JSON.stringify({ program: require("node:path").basename(process.argv[1]), args: process.argv.slice(2), input, env }));
})
  .then(({ code = 0, out = "", err = "", files = {}, hang = false }) => {
    if (hang) return setTimeout(() => {}, 60_000);
    for (const [path, text] of Object.entries(files)) writeFileSync(path, text);
    process.stdout.write(out);
    process.stderr.write(err);
    process.exitCode = code;
  }, (error) => {
    process.stderr.write("the stand-in did not reach the test: " + error + "\\n");
    process.exitCode = 1;
  });
`;

export async function openWorld() {
  const root = mkdtempSync(join(tmpdir(), "azlin-deploy-test-"));
  const azul = join(root, "azul");
  for (const path of ["scripts/workers", "doc/workers/notify", "doc/workers/downloads", "doc/notify.toml", "apps/workspace-signer", "libs/workspace-core/templates"]) {
    cpSync(join(AZUL, path), join(azul, path), { recursive: true, filter: (from) => !/node_modules|\.wrangler/.test(from) });
  }
  const bin = join(root, "bin");
  mkdirSync(bin);
  for (const name of ["npx", "turso", "security", "gh", "azlin_verify"]) {
    writeFileSync(join(bin, name), RELAY);
    chmodSync(join(bin, name), 0o755);
  }

  const turso = await startTurso({ token: [] });
  const world = {
    root, azul, turso,
    notes: join(root, "notes"),
    calls: [], api: [],
    login: { type: "oauth", token: "cf-login-token" },
    zones: [{ name: "azlin.io", status: "active", account: { id: ACCOUNT, name: "Azlin" }, name_servers: [] }],
    domains: new Map(), dns: { A: {}, TXT: {} },
    scripts: new Map(), keychain: new Map(), keychainCode: null,
    tursoLogin: true, databases: new Set(), rights: new Map(),
    // What the next deploy does wrong: "code" (the Worker answers nonsense), "wrangler" (stops, the version is live), "refused" (stops
    // before anything is live), "silent" (never answers).
    fault: null, broken: new Set(), warning: "",
    // The downloads: whether R2 is switched on, the buckets, the one bucket's objects, the files of the release and what `gh` lists.
    r2: true, buckets: new Set(), bucket: fakeBucket(), release: new Map(), assets: [],
  };

  const versionOf = (script) => world.scripts.get(script)?.versions.get(world.scripts.get(script).live);
  let made = 0;

  function wrangler(args, input, env) {
    const has = (flag) => args.includes(flag);
    const after = (flag) => args[args.indexOf(flag) + 1];
    if (args[0] === "auth") return world.login ? { out: JSON.stringify(world.login) } : { code: 1, err: "Not logged in." };
    if (args[0] === "r2" && args[1] === "bucket") {
      if (!world.r2) return { code: 1, err: "Please enable R2 through the Cloudflare Dashboard. [code: 10042]" };
      if (args[2] === "create") world.buckets.add(args[3]);
      return { code: world.buckets.has(args[3]) ? 0 : 1 };
    }
    if (args[0] === "r2") {
      const [bucket, ...key] = args[3].split("/");
      if (!world.buckets.has(bucket) || !has("--remote") || world.putFails?.(key.join("/"))) return { code: 1, err: "the bucket failed" };
      if (args[2] === "get") {
        const found = world.bucket.objects.get(key.join("/"));
        return found ? { files: { [after("--file")]: found.toString("utf8") } } : { code: 1, err: "The specified key does not exist." };
      }
      world.bucket.objects.set(key.join("/"), readFileSync(after("--file")));
      return {};
    }
    if (args[0] !== "deploy") return { code: 1, err: `the stand-in does not know ${args.join(" ")}` };
    const vars = Object.fromEntries(args.flatMap((a, i) => (args[i - 1] === "--var" ? [[a.slice(0, a.indexOf(":")), a.slice(a.indexOf(":") + 1)]] : [])));
    // As Wrangler names it: the environment is a part of the name, and `--env ""` says that there is none.
    const chosen = has("--env") ? after("--env") : env.CLOUDFLARE_ENV;
    const script = world.building;
    const worker_name = env.WRANGLER_CI_OVERRIDE_NAME ?? `${script}${chosen ? `-${chosen}` : ""}`;
    const toml = readFileSync(join(azul, FOLDERS[script], "wrangler.toml"), "utf8");
    const plain = Object.fromEntries([...toml.split("[vars]")[1].matchAll(/^([A-Z_]+) = "([^"]*)"/gm)].map((m) => [m[1], m[2]]));
    const bindings = [
      ...Object.entries({ ...plain, ...vars }).map(([name, text]) => ({ name, type: "plain_text", text })),
      ...[...toml.matchAll(/^\[\[ratelimits\]\]\nname = "(\w+)"/gm)].map((m) => ({ name: m[1], type: "ratelimit" })),
      ...[...toml.matchAll(/^\[\[r2_buckets\]\]\nbinding = "(\w+)"\nbucket_name = "([\w-]+)"/gm)].map((m) => ({ name: m[1], type: "r2_bucket", bucket_name: m[2] })),
      ...(toml.includes("[assets]") ? [{ name: "SITE", type: "assets" }] : []),
    ].filter((b) => !world.unbuilt?.includes(b.name));
    if (has("--dry-run")) return { out: world.warning, files: { [env.WRANGLER_OUTPUT_FILE_PATH]: `${JSON.stringify({ type: "deploy", worker_name: world.otherName ?? worker_name, version_id: null })}\n`, [after("--outfile")]: `--x\r\nContent-Disposition: form-data; name="metadata"\r\n\r\n${JSON.stringify({ bindings })}\r\n--x--` } };
    if (world.fault === "refused") return { code: 1, err: "A request to the Cloudflare API failed." };
    const known = world.scripts.get(script) ?? { versions: new Map(), live: null };
    const before = known.versions.get(known.live);
    const id = `00000000-0000-4000-8000-${String((made += 1)).padStart(12, "0")}`;
    const secrets = { ...before?.secrets, ...(has("--secrets-file") ? JSON.parse(input) : {}) };
    known.versions.set(id, { id, bindings, secrets, fault: world.fault });
    known.before = known.live;
    known.live = id;
    world.scripts.set(script, known);
    if (world.fault === "no address") return { code: 1, err: "Publishing to Custom Domain was skipped" };
    world.domains.set(HOSTS[script], script);
    world.dns.A[HOSTS[script]] = ["192.0.2.1"];
    if (world.fault === "hang") return { hang: true };
    // The next answers about what is live still name the version before.
    known.late = world.late ?? 0;
    if (world.fault === "wrangler") return { code: 1, err: "Publishing to Custom Domain was skipped" };
    return { out: `Deployed ${script}`, files: { [env.WRANGLER_OUTPUT_FILE_PATH]: `${JSON.stringify({ type: "wrangler-session" })}\n${JSON.stringify({ type: "deploy", worker_name, version_id: id })}\n` } };
  }

  function program({ program: name, args, input, env }) {
    world.calls.push({ name, args, input, env });
    if (name === "npx") return wrangler(args.slice(2), input, env);
    if (name === "azlin_verify") {
      const [key, file, sig] = args;
      const good = key === "public" && readFileSync(sig, "utf8") === `signed ${readFileSync(file, "utf8").length}`;
      return good ? { out: "verified" } : { code: 1, err: "not signed by this key" };
    }
    if (name === "gh") {
      if (args[0] === "release") {
        const file = args[args.indexOf("--pattern") + 1];
        writeFileSync(join(args[args.indexOf("--dir") + 1], file), world.release.get(file));
        return {};
      }
      if (/\/releases\/tags\//.test(args[1])) return args[1].endsWith("/0.2.0") ? { out: "7\n" } : { code: 1, err: "gh: Not Found (HTTP 404)" };
      return { out: world.assets.map((a) => `${JSON.stringify(a)}\n`).join("") };
    }
    if (name === "security") {
      if (world.keychainCode) return { code: world.keychainCode };
      if (args[0] === "find-generic-password") {
        const value = world.keychain.get(args[args.indexOf("-a") + 1]);
        return value === undefined ? { code: 44 } : { out: `${value}\n` };
      }
      const [, account, value] = /^add-generic-password -a "([^"]+)" -s "io\.azlin\.workers" -w "([^"]+)"\n$/.exec(input);
      if (world.keychain.has(account)) return { code: 45 };
      world.keychain.set(account, value);
      return {};
    }
    const [group, verb] = args;
    if (group === "auth") return world.tursoLogin ? { out: "test\n" } : { out: "You are not logged in, please login with turso auth login\n" };
    if (verb === "show" && args[2] === "--url") return { out: `${turso.url}\n` };
    if (verb === "show") return { code: world.databases.has(args[2]) ? 0 : 1 };
    if (verb === "create") return world.databases.add(args[2]) && {};
    const token = `turso-token-${turso.token.length}-0123456789`;
    turso.token.push(token);
    world.rights.set(token, args.includes("-p") ? args[args.indexOf("-p") + 1] : "all");
    return { out: `${token}\n` };
  }

  async function live(req, res, body) {
    const [, , host, ...rest] = req.url.split("/");
    const script = world.domains.get(host);
    let version = versionOf(script);
    if (world.lag > 0 && world.scripts.get(script)?.before) {
      // For a while the version before still answers.
      version = world.scripts.get(script).versions.get(world.scripts.get(script).before);
      if (req.url.includes("/health")) world.lag -= 1;
    }
    if (!version) return res.writeHead(530).end();
    const fault = version.fault ?? (world.broken.has(world.scripts.get(script).live) ? "code" : null);
    if (fault === "slow") world.child.kill("SIGINT");
    if (fault === "silent" || fault === "slow") return res.writeHead(502).end();
    const path = `/${rest.join("/")}`;
    if (fault === "code" && !path.startsWith("/health")) return res.writeHead(200, { "Content-Type": "application/json" }).end("{}");
    if (path === world.interruptAt) world.child.kill("SIGINT");
    const site = { "/logo.svg": ["image/svg+xml", "logo.svg"], "/domainconnect/done": ["text/html", "domainconnect/done.html"] }[path];
    if (script === "azlin-workspace-signer" && site) {
      return res.writeHead(200, { "Content-Type": site[0], "Content-Security-Policy": "default-src 'none'" }).end(readFileSync(join(azul, "apps/workspace-signer/site", site[1])));
    }
    const env = { ...Object.fromEntries(version.bindings.filter((b) => b.type === "plain_text").map((b) => [b.name, b.text])), ...version.secrets };
    for (const b of version.bindings) if (b.type === "ratelimit") env[b.name] = { limit: async () => ({ success: true }) };
    if (script === "azlin-downloads") env.FILES = world.fresh ?? world.bucket;
    const answer = await CODE[script].fetch(new Request(`https://${host}${path}`, { method: req.method, headers: req.headers, body: body.length > 0 ? body : undefined }), env, { waitUntil: () => {} });
    res.writeHead(answer.status, Object.fromEntries(answer.headers)).end(Buffer.from(await answer.arrayBuffer()));
  }

  function cloudflare(req, body) {
    const path = req.url.slice("/client/v4".length);
    world.api.push({ method: req.method, path, body: body.length > 0 ? JSON.parse(body) : null });
    const fault = world.apiFault?.(req.method, path, world.api);
    if (fault) return [fault, null];
    if (req.headers.authorization !== `Bearer ${world.login?.token}`) return [403, null];
    if (path === "/zones?name=azlin.io") return [200, world.zones];
    if (path.startsWith(`/accounts/${ACCOUNT}/workers/domains/records`)) {
      // One address on a page, whatever was asked for: the pages are counted by `total_pages`.
      const page = Number(/page=(\d+)/.exec(path)[1]);
      return [200, [...world.domains].slice(page - 1, page).map(([hostname, service]) => ({ hostname, service })), { page, total_pages: Math.max(1, world.domains.size) }];
    }
    const m = new RegExp(`^/accounts/${ACCOUNT}/workers/scripts/([a-z-]+)/(deployments|secrets|versions)(?:/([0-9a-f-]+))?(\\?force=true)?$`).exec(path);
    const script = m && world.scripts.get(m[1]);
    if (!script) return [404, null];
    if (m[2] === "versions") {
      const version = script.versions.get(m[3]);
      return [200, { resources: { bindings: [...version.bindings, ...Object.keys(version.secrets).map((name) => ({ name, type: "secret_text" }))] } }];
    }
    if (m[2] === "secrets") return [200, Object.keys(versionOf(m[1]).secrets).map((name) => ({ name, type: "secret_text" }))];
    if (req.method === "POST") {
      const [{ version_id, percentage }] = JSON.parse(body).versions;
      if (!script.versions.has(version_id) || percentage !== 100 || !m[4]) return [400, null];
      script.live = version_id;
    }
    const late = req.method === "GET" && script.late > 0 && (script.late -= 1, true);
    return [200, { deployments: [{ versions: [{ version_id: late ? script.before : script.live, percentage: 100 }] }] }];
  }

  const server = http.createServer(async (req, res) => {
    const chunks = [];
    for await (const chunk of req) chunks.push(chunk);
    const body = Buffer.concat(chunks);
    const json = (status, data) => res.writeHead(status, { "Content-Type": "application/json" }).end(JSON.stringify(data));
    try {
      if (req.url === "/program") return json(200, program(JSON.parse(body)));
      if (req.url.startsWith("/dns/") && world.dnsBlocked) return json(500, null);
      if (req.url.startsWith("/dns/")) return json(200, world.dns[req.url.split("/")[2]][req.url.split("/")[3]] ?? null);
      if (req.url.startsWith("/host/")) return await live(req, res, body);
      const [status, result, result_info] = cloudflare(req, body);
      return json(status, { success: status === 200, result, result_info, errors: status === 200 ? [] : [{ code: status, message: "refused" }] });
    } catch (error) {
      world.crash = error;
      json(500, { success: false, errors: [{ code: 1, message: String(error.stack) }] });
    }
  });
  await new Promise((done) => server.listen(0, "127.0.0.1", done));
  world.url = `http://127.0.0.1:${server.address().port}`;

  // The key of the signer is kept in the keychain of a Mac, and the tests have a stand-in for it: the scripts see a Mac on every computer.
  const mac = encodeURIComponent("Object.defineProperty(process, 'platform', { value: 'darwin' })");
  const env = () => ({
    PATH: `${bin}:${process.env.PATH}`, HOME: root, TMPDIR: root,
    NODE_OPTIONS: `--import=data:text/javascript,${mac}`,
    AZLIN_WORKERS_TEST: world.url, AZLIN_WORKERS_TEST_PROGRAMS: bin, AZLIN_WORKERS_NOTES: world.notes,
    ...world.env,
  });
  const collect = (child) =>
    new Promise((done) => {
      let text = "";
      for (const stream of [child.stdout, child.stderr]) stream.setEncoding("utf8").on("data", (d) => (text += d));
      child.on("close", (code) => done({ code, text }));
    });

  world.git = (...args) => collect(spawn("git", ["-C", azul, "-c", "user.name=t", "-c", "user.email=t@example.org", ...args]));
  /** Runs deploy.sh without a terminal. */
  world.deploy = async (name, ...args) => {
    world.building = SCRIPTS[name];
    const child = spawn(join(azul, "scripts/workers/deploy.sh"), [name, ...args], { env: env(), stdio: ["ignore", "pipe", "pipe"] });
    world.child = child;
    const done = await collect(child);
    if (world.crash) throw world.crash;
    return done;
  };
  /** Runs downloads.sh. The Worker keeps a list for a minute: here every run finds one that has just started. */
  world.downloads = async (...args) => {
    world.fresh = Object.assign(Object.create(null), { get: (key, options) => world.bucket.get(key, options) });
    const done = await collect(spawn(join(azul, "scripts/workers/downloads.sh"), args, { env: env(), stdio: ["ignore", "pipe", "pipe"] }));
    if (world.crash) throw world.crash;
    return done;
  };
  world.bin = bin;
  /** Runs it at a terminal: after each question the next answer is typed. The text is what the person sees. */
  world.deployAtTerminal = async (answers, name, ...args) => {
    world.building = SCRIPTS[name];
    const script = `
import os, pty, select, signal, sys, time
answers = sys.argv[1].split("\\x1f")
close_at = os.environ.get("CLOSE_AT", "").encode()
pid, fd = pty.fork()
if pid == 0:
    os.execv(sys.argv[2], sys.argv[2:])
seen, shown, end = b"", b"", time.time() + 30
while time.time() < end:
    if not select.select([fd], [], [], 1)[0]: continue
    try: data = os.read(fd, 4096)
    except OSError: break
    if not data: break
    seen += data; shown += data
    if close_at and close_at in shown:
        os.close(fd)
        break
    if answers and seen.rstrip(b" ").endswith(b":"):
        time.sleep(0.2)
        os.write(fd, answers.pop(0).encode() + b"\\r"); seen = b""
else:
    if not close_at: os.kill(pid, signal.SIGKILL)
sys.stdout.buffer.write(shown)
sys.exit(os.waitstatus_to_exitcode(os.waitpid(pid, 0)[1]) & 255)
`;
    const done = await collect(spawn("python3", ["-c", script, answers.join("\x1f"), join(azul, "scripts/workers/deploy.sh"), name, ...args], { env: env(), stdio: ["ignore", "pipe", "pipe"] }));
    if (world.crash) throw world.crash;
    return done;
  };
  world.deploys = () => world.calls.filter((c) => c.name === "npx" && c.args[2] === "deploy" && !c.args.includes("--dry-run"));
  world.posts = () => world.api.filter((c) => c.method === "POST");
  world.forgetCalls = () => (world.calls.length = world.api.length = 0);
  /** Every place a secret must not be: arguments, the notes. */
  world.places = () => {
    let notes = "";
    try {
      notes = readFileSync(join(world.notes, "deploys.json"), "utf8");
    } catch {}
    return JSON.stringify(world.calls.map((c) => c.args)) + notes;
  };
  world.close = async () => {
    server.closeAllConnections();
    await new Promise((done) => server.close(done));
    await turso.close();
    if (basename(root).startsWith("azlin-deploy-test-")) rmSync(root, { recursive: true, force: true });
  };

  await world.git("init", "-q");
  await world.git("add", "-A");
  const committed = await world.git("commit", "-q", "-m", "test");
  if (committed.code !== 0) throw new Error(committed.text);
  return world;
}
