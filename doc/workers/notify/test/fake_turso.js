// A stand-in for the Turso HTTP pipeline API, backed by a real SQLite database (node:sqlite).
// It checks the bearer token, runs the statements with their typed arguments and answers in the
// shape of Turso. The tests run the Worker against it, so the real SQL runs on a real engine.

import { createServer } from "node:http";
import { readFileSync } from "node:fs";
import { DatabaseSync } from "node:sqlite";

export const MIGRATION = new URL("../migrations/0001_subscribers.sql", import.meta.url);

function toValue(arg) {
  switch (arg.type) {
    case "text":
      return arg.value;
    case "integer":
      return BigInt(arg.value);
    case "null":
      return null;
    default:
      throw new Error(`argument type ${arg.type}`);
  }
}

function typed(value) {
  if (value === null) return { type: "null" };
  if (typeof value === "bigint" || typeof value === "number") return { type: "integer", value: String(value) };
  return { type: "text", value: String(value) };
}

/** Starts the server. `db` is the SQLite database, `url` the base URL, `requests` the bodies it saw. */
export async function startFakeTurso({ token = "test-token" } = {}) {
  const db = new DatabaseSync(":memory:");
  db.exec(readFileSync(MIGRATION, "utf8"));
  const state = { db, requests: [], token, fail: null, delayMs: 0, redirectTo: null };

  const server = createServer(async (req, res) => {
    const chunks = [];
    for await (const chunk of req) chunks.push(chunk);
    const body = Buffer.concat(chunks).toString("utf8");
    state.requests.push({ method: req.method, url: req.url, authorization: req.headers.authorization, body });
    if (state.delayMs) await new Promise((r) => setTimeout(r, state.delayMs));
    if (state.redirectTo) {
      res.writeHead(307, { Location: state.redirectTo });
      res.end();
      return;
    }
    if (state.fail) {
      res.writeHead(state.fail, { "Content-Type": "text/plain" });
      res.end("internal detail that must not reach a visitor: /var/lib/db secret-host.internal");
      return;
    }
    if (req.method !== "POST" || req.url !== "/v2/pipeline") {
      res.writeHead(404).end();
      return;
    }
    if (req.headers.authorization !== `Bearer ${state.token}`) {
      res.writeHead(401, { "Content-Type": "application/json" });
      res.end(JSON.stringify({ error: "unauthorized" }));
      return;
    }
    const results = [];
    for (const request of JSON.parse(body).requests) {
      if (request.type === "close") {
        results.push({ type: "ok", response: { type: "close" } });
        continue;
      }
      try {
        const statement = db.prepare(request.stmt.sql);
        const args = (request.stmt.args ?? []).map(toValue);
        const columns = statement.columns().map((c) => ({ name: c.name, decltype: c.type }));
        if (columns.length > 0) {
          statement.setReturnArrays(true);
          statement.setReadBigInts(true);
          const rows = statement.all(...args);
          results.push({
            type: "ok",
            response: { type: "execute", result: { cols: columns, rows: rows.map((r) => r.map(typed)), affected_row_count: 0 } },
          });
        } else {
          const info = statement.run(...args);
          results.push({
            type: "ok",
            response: {
              type: "execute",
              result: { cols: [], rows: [], affected_row_count: Number(info.changes), last_insert_rowid: String(info.lastInsertRowid) },
            },
          });
        }
      } catch (error) {
        results.push({ type: "error", error: { message: String(error.message), code: "SQL_ERROR" } });
      }
    }
    res.writeHead(200, { "Content-Type": "application/json" });
    res.end(JSON.stringify({ baton: null, base_url: null, results }));
  });

  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  state.url = `http://127.0.0.1:${server.address().port}`;
  state.close = () => new Promise((resolve) => server.close(resolve));
  state.rows = () => db.prepare("SELECT * FROM subscribers ORDER BY id").all();
  return state;
}
