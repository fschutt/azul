// Prints the secrets of the Worker (the read-only token of the cache database and, when given, the write token of the counter database) as the JSON that `wrangler secret bulk` reads from stdin. The values come from the
// environment of this one process; nothing is written to a file or to the terminal.
const { TURSO_READ_URL, TURSO_READ_TOKEN } = process.env;
if (!TURSO_READ_URL || !TURSO_READ_TOKEN) {
  console.error("TURSO_READ_URL and TURSO_READ_TOKEN are needed");
  process.exit(2);
}
const { TURSO_HITS_URL, TURSO_HITS_TOKEN } = process.env;
const secrets = { TURSO_READ_URL, TURSO_READ_TOKEN };
if (TURSO_HITS_URL && TURSO_HITS_TOKEN) Object.assign(secrets, { TURSO_HITS_URL, TURSO_HITS_TOKEN });
process.stdout.write(JSON.stringify(secrets));
