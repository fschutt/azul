// Prints the two secrets of the Worker as the JSON that `wrangler secret bulk` reads from stdin. The values come from the
// environment of this one process; nothing is written to a file or to the terminal.
const { TURSO_READ_URL, TURSO_READ_TOKEN } = process.env;
if (!TURSO_READ_URL || !TURSO_READ_TOKEN) {
  console.error("TURSO_READ_URL and TURSO_READ_TOKEN are needed");
  process.exit(2);
}
process.stdout.write(JSON.stringify({ TURSO_READ_URL, TURSO_READ_TOKEN }));
