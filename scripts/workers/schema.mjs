// The control database of the token server. azctl owns its schema: this makes the tables of a new database, as `azctl schema apply`
// does, and never changes those of an older one.

import { readFileSync } from "node:fs";
import { join } from "node:path";
import { query, transaction } from "./database.mjs";
import { Stop, say } from "./programs.mjs";

/** The epoch and the version the token server of this checkout expects. */
export function wantedVersion(repo, file) {
  const source = readFileSync(join(repo, file), "utf8");
  const number = (name) => Number(new RegExp(`pub const ${name}: i64 = (\\d+);`).exec(source)?.[1] ?? NaN);
  const wanted = [number("SCHEMA_EPOCH"), number("SCHEMA_VERSION")];
  if (wanted.some(Number.isNaN)) throw new Stop(`${file} does not name the version of the schema`);
  return wanted;
}

export async function applySchema(db, repo, { schema, version }) {
  const [epoch, number] = wantedVersion(repo, version);
  const tables = (await query(db, "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'")).rows.map(([name]) => name);
  if (tables.includes("schema_meta")) {
    const [row] = (await query(db, "SELECT epoch, version FROM schema_meta WHERE id = 1")).rows;
    if (row && Number(row[0]) === epoch && Number(row[1]) === number) return say(`  the tables are of version ${epoch}.${number}, as the server expects`);
    throw new Stop(`the database is of version ${row?.join(".") ?? "unknown"}, the server expects ${epoch}.${number}. Run: azctl --env trial schema apply`);
  }
  if (tables.length > 0) throw new Stop(`the database has tables that are not of the token server (${tables.slice(0, 5).join(", ")})`);
  const error = await transaction(
    db,
    [
      ...schema.map((file) => ({ type: "sequence", sql: readFileSync(join(repo, file), "utf8") })),
      { type: "sequence", sql: `INSERT INTO schema_meta (id, epoch, version, applied_at) VALUES (1, ${epoch}, ${number}, unixepoch())` },
    ],
    { commit: true },
  );
  if (error) throw new Stop(`the tables were not made, the database is still empty: ${error}`);
  say(`  made the tables, version ${epoch}.${number}`);
}
