// Prints the secrets of the Worker (the read-only token of the cache database and, when given, the write token of the counter database with the key of the visitor marks) as the JSON that `cloudflare.py deploy --secrets` reads from stdin. The values come from the
// environment of this one process; nothing is written to a file or to the terminal.
const { TURSO_READ_URL, TURSO_READ_TOKEN } = process.env;
if (!TURSO_READ_URL || !TURSO_READ_TOKEN) {
  console.error("TURSO_READ_URL and TURSO_READ_TOKEN are needed");
  process.exit(2);
}
const { TURSO_HITS_URL, TURSO_HITS_TOKEN, HIT_MARK_KEY } = process.env;
const secrets = { TURSO_READ_URL, TURSO_READ_TOKEN };
if (TURSO_HITS_URL && TURSO_HITS_TOKEN) {
  Object.assign(secrets, { TURSO_HITS_URL, TURSO_HITS_TOKEN });
  // the Worker counts a hit with the three values together: the key makes the mark of a visitor (a keyed hash of the address)
  if (HIT_MARK_KEY) Object.assign(secrets, { HIT_MARK_KEY });
  else console.error("HIT_MARK_KEY is missing: the Worker holds the counter database and counts no hit until the key is set");
}
process.stdout.write(JSON.stringify(secrets));
