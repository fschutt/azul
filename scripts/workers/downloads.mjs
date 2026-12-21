// The list of the downloads: made, uploaded, checked. downloads.sh explains it.

import { createHash } from "node:crypto";
import { appendFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";

import { KIND, LIST_KEY, SCHEMA, isPath, makeBundle, objectKey, originProblems, parseRepos, problems, readBundle } from "../../doc/workers/downloads/list.js";
import { openCloudflare } from "./cloudflare.mjs";
import { openClient, openDns } from "./net.mjs";
import { Stop, run, say, step, wrangler } from "./programs.mjs";
import { WORKERS } from "./workers.mjs";

const AZUL = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const FOLDER = join(AZUL, "doc/workers/downloads");
const NAME_SERVERS = ["aron.ns.cloudflare.com", "matteo.ns.cloudflare.com"];
/** `wrangler r2 object put` takes no larger file. A larger one is served from its release. */
const MAX_OBJECT = 300 * 1024 * 1024;
/** azlin_verify reads no larger file. */
const MAX_LIST = 1024 * 1024;

const sha256 = (bytes) => createHash("sha256").update(bytes).digest("hex");
const repos = () => parseRepos(/^RELEASE_REPOS = "([^"]*)"/m.exec(readFileSync(join(FOLDER, "wrangler.toml"), "utf8"))?.[1]);

/** The files of a release: name, size and the SHA-256 GitHub computed. Null when there is no such release. */
function assetsOf({ repo, tag }) {
  const found = run("gh", ["api", `repos/${repo}/releases/tags/${tag}`, "--jq", ".id"]);
  if (!found.ok) {
    if (/HTTP 404/.test(found.err + found.out)) return null;
    throw new Stop(`gh: ${found.err.trim().slice(0, 300)}`);
  }
  const list = run("gh", ["api", "--paginate", `repos/${repo}/releases/${found.out.trim()}/assets?per_page=100`, "--jq", ".[] | [.name, .size, .digest, .state] | @json"]);
  if (!list.ok) throw new Stop(`gh: ${list.err.trim().slice(0, 300)}`);
  return list.out.split("\n").filter(Boolean).map((line) => JSON.parse(line)).map(([name, size, digest, state]) => ({ name, size, digest, state }));
}

const matcher = (pattern) => new RegExp(`^${pattern.split("*").map((p) => p.replace(/[.+?^${}()|[\]\\]/g, "\\$&")).join(".*")}$`);

function make(folder) {
  const { sources } = JSON.parse(readFileSync(join(FOLDER, "sources.json"), "utf8"));
  const files = {};
  const origins = {};
  const known = new Map();
  for (const source of sources) {
    const key = `${source.repo}@${source.tag}`;
    if (!known.has(key)) known.set(key, assetsOf(source));
    const assets = known.get(key);
    if (assets === null) {
      say(`  ${source.app}: the release ${key} does not exist yet, left out`);
      continue;
    }
    const chosen = assets.filter((a) => matcher(source.files).test(a.name));
    if (chosen.length === 0) throw new Stop(`${source.app}: ${key} has no file ${source.files}`);
    for (const { name, size, digest, state } of chosen) {
      const path = `${source.app}/${name}`;
      const hash = /^sha256:([0-9a-f]{64})$/.exec(digest ?? "")?.[1];
      if (state !== "uploaded" || !hash) throw new Stop(`${path}: the release has no finished file with a SHA-256`);
      if (!isPath(path)) throw new Stop(`${path}: the Worker does not take this name`);
      files[path] = { size, sha256: hash };
      origins[path] = { r2: size <= MAX_OBJECT, github: { repo: source.repo, tag: source.tag, name } };
    }
    say(`  ${source.app}: ${chosen.length} files of ${key}`);
  }
  // The time in seconds: a later list always has a higher number.
  const list = { kind: KIND, schema: SCHEMA, serial: Math.floor(Date.now() / 1000), files: Object.fromEntries(Object.entries(files).sort(([a], [b]) => (a < b ? -1 : 1))) };
  const wrong = [...problems(list), ...originProblems(list, origins, repos())];
  if (wrong.length > 0) throw new Stop(wrong.join("\n"));
  const file = join(folder, "list.json");
  if (existsSync(file)) throw new Stop(`${file} exists. Name a new folder`);
  const text = `${JSON.stringify(list, null, 1)}\n`;
  if (text.length > MAX_LIST) throw new Stop("the list is larger than what azlin_verify reads (1 MiB)");
  mkdirSync(folder, { recursive: true });
  writeFileSync(file, text);
  writeFileSync(join(folder, "origins.json"), `${JSON.stringify(origins, null, 1)}\n`);
  const size = Object.entries(files).filter(([path]) => origins[path].r2).reduce((n, [, f]) => n + f.size, 0);
  say(`\n${file}: ${Object.keys(files).length} files, ${(size / 1e9).toFixed(2)} GB for the bucket`);
  say(`Sign it now: the signature goes into ${file}.sig`);
}

function verifySignature(file, sig, o) {
  if (!o.verify || !o["public-key"]) throw new Stop("name the program and the key that check the signature: --verify PROGRAM --public-key FILE");
  const done = run(resolve(o.verify), [readFileSync(o["public-key"], "utf8").trim(), file, sig]);
  if (!done.ok) throw new Stop(`the signature of the list is not good: ${done.err.trim().slice(0, 300)}`);
  say(`  ${done.out.trim()}`);
}

function readList(text) {
  const list = JSON.parse(text);
  const wrong = problems(list);
  if (wrong.length > 0) throw new Stop(wrong.join("\n"));
  return list;
}

async function liveClient() {
  const dns = await openDns(NAME_SERVERS);
  const host = WORKERS.downloads.host;
  if (!(await dns.exists(host))) throw new Stop(`https://${host} is not online yet. First: scripts/workers/deploy.sh downloads`);
  return openClient(`https://${host}`, { dns });
}

/** The object the Worker reads now, or null when there is none. Any other failure stops: it must not look like an empty bucket. */
function currentBundle(cloudflare, temp) {
  const file = join(temp, "current.json");
  const got = wrangler(["r2", "object", "get", `${WORKERS.downloads.bucket}/${LIST_KEY}`, "--file", file, "--remote"], { cwd: FOLDER, cloudflare });
  if (got.ok) return readBundle(readFileSync(file, "utf8"), repos());
  if (/specified key does not exist/i.test(got.out + got.err)) return null;
  throw new Stop(`the bucket did not give the list:\n${(got.err || got.out).trim().slice(-600)}\nIs the Worker deployed? scripts/workers/deploy.sh downloads`);
}

async function upload(folder, o, temp) {
  const file = join(folder, "list.json");
  const sig = `${file}.sig`;
  if (!existsSync(sig)) throw new Stop(`${sig} is missing. Sign the list first`);
  step("The signature");
  verifySignature(file, sig, o);
  const text = readFileSync(file, "utf8");
  const list = readList(text);
  const origins = JSON.parse(readFileSync(join(folder, "origins.json"), "utf8"));
  const wrong = originProblems(list, origins, repos());
  if (wrong.length > 0) throw new Stop(wrong.join("\n"));
  const wanted = Object.entries(list.files).filter(([path]) => origins[path].r2 === true);

  if (o["dry-run"]) {
    for (const [path, f] of wanted) say(`  would put ${path} (${f.size} bytes)`);
    return say("\nNothing was changed.");
  }
  const cloudflare = await openCloudflare();
  const live = currentBundle(cloudflare, temp);
  if (live && live.serial >= list.serial) throw new Stop(`the live list has the number ${live.serial}, this one ${list.serial}: it is not newer`);
  const there = new Set(o.all || !live ? [] : [...live.files.values()].filter((f) => f.r2).map((f) => f.sha256));
  // What an upload that broke had put already, one SHA-256 on a line.
  const progress = join(folder, "uploaded.txt");
  if (!o.all && existsSync(progress)) for (const hash of readFileSync(progress, "utf8").split("\n").filter(Boolean)) there.add(hash);

  step("The files");
  const put = (key, path, type) => {
    const once = () => wrangler(["r2", "object", "put", `${WORKERS.downloads.bucket}/${key}`, "--file", path, "--content-type", type, "--remote"], { cwd: FOLDER, cloudflare });
    let done = once();
    for (let n = 0; n < 2 && !done.ok; n += 1) done = once();
    if (!done.ok) throw new Stop(`the bucket did not take ${key}:\n${(done.err || done.out).trim().slice(-600)}\nThe live list is as before. Run the command again: it goes on where it stopped`);
  };
  for (const [path, f] of wanted) {
    if (there.has(f.sha256)) {
      say(`  ${path}: there already`);
      continue;
    }
    const { repo, tag, name } = origins[path].github;
    const got = run("gh", ["release", "download", tag, "--repo", repo, "--pattern", name, "--dir", temp, "--clobber"]);
    if (!got.ok) throw new Stop(`${path}: ${got.err.trim().slice(0, 300)}`);
    const local = join(temp, name);
    if (statSync(local).size !== f.size || sha256(readFileSync(local)) !== f.sha256) throw new Stop(`${path}: the release has other bytes than the signed list. Nothing of it was put, the live list is as before`);
    put(objectKey(f.sha256), local, "application/octet-stream");
    rmSync(local);
    there.add(f.sha256);
    appendFileSync(progress, `${f.sha256}\n`);
    say(`  ${path}: put, ${f.size} bytes`);
  }

  step("The list");
  const bundle = join(temp, "bundle.json");
  writeFileSync(bundle, makeBundle(text, readFileSync(sig), origins));
  // First under its number, to have it later, then in the place the Worker reads.
  put(`list/${list.serial}.json`, bundle, "application/json");
  put(LIST_KEY, bundle, "application/json");
  say(`  number ${list.serial}. The Worker reads it within a minute.\nThen: scripts/workers/downloads.sh check ...`);
}

async function check(o, temp) {
  const send = await liveClient();
  const [list, sig] = [await send("/dl/list.json"), await send("/dl/list.json.sig")];
  if (list.status !== 200 || sig.status !== 200) throw new Stop(`there is no live list (${list.status}, ${sig.status})`);
  writeFileSync(join(temp, "list.json"), list.bytes);
  writeFileSync(join(temp, "list.sig"), sig.bytes);
  step("The live list");
  verifySignature(join(temp, "list.json"), join(temp, "list.sig"), o);
  const { files, serial } = readList(list.text);
  say(`  number ${serial}`);
  step("The files");
  const wrong = [];
  for (const [path, f] of Object.entries(files)) {
    const got = await send(`/dl/${path}`, { timeout: 600_000 });
    const right = got.status === 200 && got.bytes.length === f.size && sha256(got.bytes) === f.sha256;
    if (!right) wrong.push(`${path}: ${got.status}, ${got.bytes.length} bytes`);
    say(`  ${path}: ${right ? "right" : "WRONG"}`);
  }
  if (wrong.length > 0) throw new Stop(`${wrong.length} files are wrong:\n${wrong.join("\n")}`);
  say(`\nAll ${Object.keys(files).length} files have the bytes of the signed list.`);
}

async function main() {
  const { values: o, positionals } = parseArgs({
    allowPositionals: true,
    options: { verify: { type: "string" }, "public-key": { type: "string" }, all: { type: "boolean" }, "dry-run": { type: "boolean" }, help: { type: "boolean", short: "h" } },
  });
  const [command, folder, ...rest] = positionals;
  if (o.help || rest.length > 0 || !["make", "upload", "check"].includes(command) || (command !== "check") !== Boolean(folder)) {
    const text = readFileSync(join(AZUL, "scripts/workers/downloads.sh"), "utf8").split("\nset -euo")[0];
    say(text.split("\n").slice(1).map((l) => l.replace(/^# ?/, "")).join("\n"));
    if (!o.help) process.exitCode = 1;
    return;
  }
  const temp = mkdtempSync(join(tmpdir(), "azlin-downloads-"));
  try {
    if (command === "make") make(resolve(folder));
    else if (command === "upload") await upload(resolve(folder), o, temp);
    else await check(o, temp);
  } finally {
    if (basename(temp).startsWith("azlin-downloads-")) rmSync(temp, { recursive: true, force: true });
  }
}

main().catch((error) => {
  process.stderr.write(`\nerror: ${error instanceof Stop ? error.message : error.stack}\n`);
  process.exitCode = 1;
});
