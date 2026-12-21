// The Turso database of a Worker: made once, its tables from the numbered files of the Worker, and a token that can do no more
// than the Worker needs. The statements go over the HTTP interface (Hrana 2), so a file is applied whole or not at all.

import { readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { Stop, run, say } from "./programs.mjs";

const text = (value) => ({ type: "text", value: String(value) });

/** `libsql://...` or `https://...` as the address of the HTTP interface. Plain http only for this computer (the tests). */
export function endpoint(raw) {
  let url;
  try {
    url = new URL(String(raw).trim().replace(/^libsql:/, "https:"));
  } catch {
    throw new Stop("the address of the database is not an address");
  }
  if (url.protocol !== "https:" && !(url.protocol === "http:" && url.hostname === "127.0.0.1")) throw new Stop("the address of the database is not libsql:// or https://");
  return new URL("/v2/pipeline", url.origin).toString();
}

/** One stream of statements. `close` ends it; an open transaction ends with it. */
function openStream(url, token) {
  let baton = null;
  return async function send(requests, { close = false } = {}) {
    let answer;
    try {
      answer = await fetch(endpoint(url), {
        method: "POST",
        headers: { Authorization: `Bearer ${token}`, "Content-Type": "application/json" },
        body: JSON.stringify({ baton, requests: close ? [...requests, { type: "close" }] : requests }),
        redirect: "error",
        signal: AbortSignal.timeout(30_000),
      });
    } catch (error) {
      throw new Stop(`the database did not answer (${error.cause?.code ?? error.name})`);
    }
    if (!answer.ok) throw new Stop(`the database answered ${answer.status}`);
    const body = await answer.json();
    baton = body.baton ?? null;
    return requests.map((_, i) => {
      const r = body.results?.[i];
      if (r?.type === "ok") return { rows: (r.response?.result?.rows ?? []).map((row) => row.map((v) => v?.value ?? null)), changed: Number(r.response?.result?.affected_row_count ?? 0) };
      return { error: String(r?.error?.message ?? "no answer").slice(0, 300) };
    });
  };
}

const execute = (sql, args = []) => ({ type: "execute", stmt: { sql, args: args.map(text) } });

/** Runs one statement and gives its rows and the number of changed rows. */
export async function query(db, sql, args = []) {
  const [result] = await openStream(db.url, db.token)([execute(sql, args)], { close: true });
  if (result.error) throw new Stop(`the database refused a statement: ${result.error}`);
  return result;
}

/** Runs scripts and statements in one transaction: all of them, or none. */
export async function transaction(db, requests, { commit }) {
  const send = openStream(db.url, db.token);
  const [begin, ...results] = await send([execute("BEGIN IMMEDIATE"), ...requests]);
  const error = begin.error ?? results.find((r) => r.error)?.error ?? null;
  const [end] = await send([execute(error || !commit ? "ROLLBACK" : "COMMIT")], { close: true });
  return error ?? (commit ? (end.error ?? null) : null);
}

/** Applies the files that are not noted in `worker_migration` yet, in the order of their names, each in its own transaction. */
export async function migrate(db, folder) {
  const files = readdirSync(folder).filter((f) => /^\d{4}_[a-z0-9_]+\.sql$/.test(f)).sort();
  if (files.length === 0) throw new Stop(`${folder} has no migration`);
  await query(db, "CREATE TABLE IF NOT EXISTS worker_migration (name TEXT PRIMARY KEY, applied_at TEXT NOT NULL)");
  const done = new Set((await query(db, "SELECT name FROM worker_migration")).rows.map(([name]) => name));
  let applied = 0;
  for (const file of files) {
    if (done.has(file)) continue;
    const error = await transaction(
      db,
      [{ type: "sequence", sql: readFileSync(join(folder, file), "utf8") }, execute("INSERT INTO worker_migration (name, applied_at) VALUES (?, ?)", [file, new Date().toISOString()])],
      { commit: true },
    );
    if (error) throw new Stop(`${file} was not applied, the tables are as before: ${error}`);
    say(`  applied ${file}`);
    applied += 1;
  }
  if (applied === 0) say("  the tables are up to date");
}

/** Whether `token` may do what the Worker does: the statements run, and are taken back. Null, or what was refused. */
export const probe = (db, statements) => transaction(db, statements.map((sql) => execute(sql)), { commit: false });

// ---- the Turso command -------------------------------------------------------------------------

/** The database of this name at Turso, made when it is not there. `token` may do everything and ends after a day. */
export function openTurso(name, { create = true } = {}) {
  const who = run("turso", ["auth", "whoami"]);
  if (!who.ok || /not logged in/i.test(who.out + who.err)) throw new Stop("not logged in to Turso. Run: turso auth login");
  if (!run("turso", ["db", "show", name]).ok) {
    if (!create) throw new Stop(`there is no database ${name} at Turso`);
    say(`  + turso db create ${name}`);
    const made = run("turso", ["db", "create", name]);
    if (!made.ok) throw new Stop(`turso db create ${name}: ${(made.err || made.out).trim().slice(0, 300)}`);
  }
  const url = run("turso", ["db", "show", "--url", name]).out.trim();
  endpoint(url);
  return { name, url, token: tursoToken(name, ["-e", "1d"]) };
}

export function tursoToken(name, flags) {
  const made = run("turso", ["db", "tokens", "create", name, ...flags]);
  const token = made.out.trim();
  if (!made.ok || !/^[A-Za-z0-9_.-]{16,4096}$/.test(token)) throw new Stop(`Turso made no token for ${name}. ${made.err.trim().slice(0, 200)}`);
  return token;
}
