// The other programs a deploy runs, the terminal, the keychain and the notes of earlier deploys.

import { spawnSync } from "node:child_process";
import { chmodSync, mkdirSync, readFileSync, renameSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const HERE = dirname(fileURLToPath(import.meta.url));

/**
 * The login to Cloudflare. It is taken out of the environment before anything else runs: the tests of a Worker, a build with cargo, `turso` and `gh` are
 * programs with code of many people, and none of them finds a token. Only cloudflare.py gets it, for one command at a time.
 */
const LOGIN = { token: process.env.CLOUDFLARE_API_TOKEN?.trim() ?? "", file: process.env.CF_API_TOKEN_FILE ?? "" };
// The last three are what Cloudflare's own programs read as well.
for (const name of ["CLOUDFLARE_API_TOKEN", "CF_API_TOKEN_FILE", "CF_API_TOKEN", "CLOUDFLARE_API_KEY", "CF_API_KEY"]) delete process.env[name];

/** The token, read anew each time: a file may hold a new one. */
export function login() {
  if (LOGIN.token) return LOGIN.token;
  if (!LOGIN.file) throw new Stop("there is no token for Cloudflare. Name the file that holds one: CF_API_TOKEN_FILE=FILE scripts/workers/deploy.sh ... (deploy.sh --help says what it must be allowed to do)");
  let token;
  try {
    token = readFileSync(LOGIN.file, "utf8").trim();
  } catch (error) {
    throw new Stop(`CF_API_TOKEN_FILE cannot be read: ${error.code}`);
  }
  if (!token) throw new Stop("the file of CF_API_TOKEN_FILE is empty");
  return token;
}

/** An error whose text is for the person at the terminal. */
export class Stop extends Error {}

/** Runs a program. A secret may travel in `input` or in `env`, never in `args`: the arguments of a process are visible to all. */
export function run(program, args, { input, cwd, env = {}, timeout = 15 * 60_000 } = {}) {
  const done = spawnSync(program, args, {
    input: input ?? "",
    cwd,
    env: { ...process.env, ...env },
    encoding: "utf8",
    timeout,
    maxBuffer: 64 * 1024 * 1024,
  });
  if (done.error?.code === "ENOENT") throw new Stop(`${program} is not installed`);
  if (done.error) throw new Stop(`${program} ${args[0] ?? ""}: ${done.error.code ?? done.error.message}`);
  return { ok: done.status === 0, code: done.status, out: done.stdout, err: done.stderr };
}

/** cloudflare.py, which uploads and changes Workers and buckets. It gets the token only when `cloudflare` is given: `show` needs none. */
export function uploader(args, { cloudflare, ...options } = {}) {
  const env = cloudflare ? { CLOUDFLARE_API_TOKEN: login(), CLOUDFLARE_ACCOUNT_ID: cloudflare.account } : {};
  return run("python3", ["-I", join(HERE, "cloudflare.py"), ...args], { ...options, env });
}

// ---- a stop by the person at the terminal ---------------------------------------------------------

/** From here on Ctrl-C does not end the program: the next `pause` or `goOn` throws, and the deploy goes back first. */
export function holdInterrupts() {
  const state = { asked: false };
  const note = () => {
    say(state.asked ? "  still going back: please wait" : "\n  stopping: first the version before goes live again");
    state.asked = true;
  };
  for (const signal of ["SIGINT", "SIGTERM", "SIGHUP"]) process.on(signal, note);
  // A window that was closed takes no more text. That must not end the program before it went back.
  for (const stream of [process.stdout, process.stderr]) stream.on("error", () => {});
  return {
    goOn() {
      if (state.asked) throw new Error("stopped at the terminal");
    },
    release: () => ["SIGINT", "SIGTERM", "SIGHUP"].forEach((signal) => process.off(signal, note)),
  };
}

// ---- the terminal ------------------------------------------------------------------------------

export const say = (text = "") => process.stdout.write(`${text}\n`);
export const step = (text) => say(`\n== ${text}`);

function needTerminal(what) {
  if (!process.stdin.isTTY) throw new Stop(`${what} is missing, and there is no terminal to ask at`);
}

/** Asks for one line. With `hidden` nothing that is typed or pasted is shown. */
export function ask(label, { hidden = false, check = () => null } = {}) {
  needTerminal(label);
  const input = process.stdin;
  process.stdout.write(`${label}: `);
  return new Promise((resolve, reject) => {
    let text = "";
    input.setRawMode(hidden);
    input.setEncoding("utf8");
    const end = (error) => {
      input.off("data", onData);
      input.setRawMode(false);
      input.pause();
      if (hidden) say();
      if (error) return reject(error);
      const value = text.trim();
      const wrong = value === "" ? "nothing was typed" : check(value);
      if (wrong) reject(new Stop(`${label}: ${wrong}`));
      else resolve(value);
    };
    const onData = (chunk) => {
      // A paste arrives as one chunk, and a terminal may wrap it in the marks of a bracketed paste.
      for (const c of chunk.replaceAll("\x1b[200~", "").replaceAll("\x1b[201~", "")) {
        if (c === "\r" || c === "\n") return end();
        if (c === "\x03" || c === "\x04") return end(new Stop("stopped"));
        if (c === "\x7f" || c === "\b") text = text.slice(0, -1);
        else if (c >= " ") text += c;
        if (text.length > 16_384) return end(new Stop(`${label}: too long`));
      }
    };
    input.on("data", onData);
    input.resume();
  });
}

// ---- the keychain of the Mac -------------------------------------------------------------------

const SERVICE = "io.azlin.workers";

/** The secret of this name, or null. */
export function keychainGet(name) {
  if (process.platform !== "darwin") return null;
  const found = run("security", ["find-generic-password", "-a", name, "-s", SERVICE, "-w"]);
  // 44: there is no such item. Anything else (a locked keychain, a refusal) must not look like "make a new one".
  if (!found.ok && found.code !== 44) throw new Stop(`the keychain did not answer for ${name} (security: ${found.code}). Unlock it and try again`);
  return found.ok ? found.out.trim() : null;
}

/**
 * Stores a new secret. It never replaces one. The value goes through the input of `security`, not through its arguments. `-T ""`: the item trusts no
 * program, so macOS asks for the login password each time it is read. Without that, any program of this account gets it from `security` without a question.
 */
export function keychainAdd(name, value) {
  if (process.platform !== "darwin") throw new Stop(`${name} is kept in the keychain of a Mac: run this on the Mac`);
  if (!/^[A-Za-z0-9+/=_.:-]{1,3800}$/.test(value)) throw new Stop(`${name} is not a text the keychain command takes`);
  const added = run("security", ["-i"], { input: `add-generic-password -a "${name}" -s "${SERVICE}" -T "" -w "${value}"\n` });
  if (!added.ok || keychainGet(name) !== value) throw new Stop(`the keychain did not take ${name}`);
}

// ---- the notes: which version passed, and the settings that were asked for ----------------------

const MAX_GOOD = 10;

export function openNotes(folder = process.env.AZLIN_WORKERS_NOTES || join(homedir(), ".azlin", "workers")) {
  const file = join(folder, "deploys.json");
  let all = {};
  try {
    all = JSON.parse(readFileSync(file, "utf8"));
  } catch (error) {
    if (error.code !== "ENOENT") throw new Stop(`${file} cannot be read: ${error.message}`);
  }
  const of = (name) => (all[name] ??= { good: [], settings: {} });
  const save = () => {
    mkdirSync(folder, { recursive: true, mode: 0o700 });
    writeFileSync(`${file}.new`, `${JSON.stringify(all, null, 2)}\n`, { mode: 0o600 });
    chmodSync(`${file}.new`, 0o600);
    renameSync(`${file}.new`, file);
  };
  return {
    file,
    good: (name) => of(name).good,
    /** Takes a version out of the list: somebody went back from it. */
    dropGood(name, version) {
      of(name).good = of(name).good.filter((g) => g.version !== version);
      save();
    },
    addGood(name, entry) {
      const known = of(name).good.filter((g) => g.version !== entry.version);
      of(name).good = [entry, ...known].slice(0, MAX_GOOD);
      save();
    },
    setting: (name, key) => of(name).settings[key] ?? null,
    set(name, key, value) {
      of(name).settings[key] = value;
      save();
    },
  };
}
