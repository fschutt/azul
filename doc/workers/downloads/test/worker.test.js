import { after, before, beforeEach, test } from "node:test";
import assert from "node:assert/strict";

import worker, { clientKey } from "../worker.js";
import { originProblems, parseRange, problems } from "../list.js";
import { bundle, fakeBucket, fakeRelease, sha256 } from "./fakes.js";

const HOST = "https://azlin.io";
const BOTH = Buffer.from("the bytes of the writer, both copies");
const ONLY_RELEASE = Buffer.from("only the release has these bytes");
const ONLY_BUCKET = Buffer.from("only the bucket has these");
const github = (name) => ({ repo: "fschutt/azul", tag: "0.2.0", name });

const FILES = {
  "writer/AzWriter-linux-arm64.tar.gz": { size: BOTH.length, sha256: sha256(BOTH), r2: true, github: github("AzWriter-linux-arm64.tar.gz") },
  "ui/azul.lib": { size: ONLY_RELEASE.length, sha256: sha256(ONLY_RELEASE), r2: false, github: github("azul.lib") },
  "storage/StorageServer.iso": { size: ONLY_BUCKET.length, sha256: sha256(ONLY_BUCKET), r2: true },
};
const WRITER = "/dl/writer/AzWriter-linux-arm64.tar.gz";

let release;
let bucket;
let env;
const real = { warn: console.warn, error: console.error };

before(async () => {
  console.warn = console.error = () => {};
  release = await fakeRelease(new Map([["AzWriter-linux-arm64.tar.gz", BOTH], ["azul.lib", ONLY_RELEASE]]));
});
after(async () => {
  Object.assign(console, real);
  await release.close();
});
beforeEach(() => {
  release.seen.length = 0;
  Object.assign(release.state, { status: null, short: false, ignoreRange: false });
  bucket = fakeBucket();
  bucket.objects.set("list/current.json", bundle(FILES, 7));
  bucket.objects.set(`sha256/${sha256(BOTH)}`, BOTH);
  bucket.objects.set(`sha256/${sha256(ONLY_BUCKET)}`, ONLY_BUCKET);
  env = { FILES: bucket, RELEASE_REPOS: "fschutt/azul", RELEASE_ORIGIN: release.origin, RELEASE: "r1" };
});

async function call(path, { method = "GET", headers = {}, extra = {} } = {}) {
  const pending = [];
  const answer = await worker.fetch(new Request(HOST + path, { method, headers }), { ...env, ...extra }, { waitUntil: (p) => pending.push(p) });
  const body = Buffer.from(await answer.arrayBuffer());
  await Promise.all(pending);
  return { status: answer.status, headers: answer.headers, body };
}

test("a file comes from the bucket with its digest, its size and its name", async () => {
  const { status, headers, body } = await call(WRITER);
  assert.equal(status, 200);
  assert.deepEqual(body, BOTH);
  assert.equal(headers.get("ETag"), `"${sha256(BOTH)}"`);
  assert.equal(headers.get("Repr-Digest"), `sha-256=:${Buffer.from(sha256(BOTH), "hex").toString("base64")}:`);
  assert.equal(headers.get("Content-Length"), String(BOTH.length));
  assert.equal(headers.get("Content-Disposition"), 'attachment; filename="AzWriter-linux-arm64.tar.gz"');
  assert.equal(headers.get("X-Content-Type-Options"), "nosniff");
  assert.equal(release.seen.length, 0, "the release is not asked");
});

test("without a copy in the bucket the release serves the same bytes, and no answer names it", async () => {
  for (const change of [
    () => bucket.objects.delete(`sha256/${sha256(BOTH)}`),
    () => bucket.objects.set(`sha256/${sha256(BOTH)}`, Buffer.from("cut off")),
  ]) {
    release.seen.length = 0;
    change();
    const { status, headers, body } = await call(WRITER);
    assert.equal(status, 200);
    assert.deepEqual(body, BOTH);
    assert.equal(release.seen[0].url, "/fschutt/azul/releases/download/0.2.0/AzWriter-linux-arm64.tar.gz");
    const all = JSON.stringify([...headers]).toLowerCase();
    for (const word of ["github", "gh=1", "location", "set-cookie", "127.0.0.1"]) assert.ok(!all.includes(word), `${word} in ${all}`);
  }
  assert.deepEqual((await call("/dl/ui/azul.lib")).body, ONLY_RELEASE);
  assert.ok(!bucket.gets.includes(`sha256/${sha256(ONLY_RELEASE)}`), "a file the list does not put into the bucket is not looked for there");
});

test("a range is the same bytes from both places", async () => {
  for (const path of [WRITER, "/dl/ui/azul.lib"]) {
    const whole = path === WRITER ? BOTH : ONLY_RELEASE;
    for (const [header, from, to] of [["bytes=4-8", 4, 8], ["bytes=10-", 10, whole.length - 1], ["bytes=-5", whole.length - 5, whole.length - 1], ["bytes=0-99999", 0, whole.length - 1]]) {
      const { status, headers, body } = await call(path, { headers: { Range: header } });
      assert.equal(status, 206, `${path} ${header}`);
      assert.deepEqual(body, whole.subarray(from, to + 1));
      assert.equal(headers.get("Content-Range"), `bytes ${from}-${to}/${whole.length}`);
      assert.equal(headers.get("Content-Length"), String(to - from + 1));
    }
  }
});

test("a range past the end is a 416, and several ranges are the whole file", async () => {
  const past = await call(WRITER, { headers: { Range: `bytes=${BOTH.length}-` } });
  assert.equal(past.status, 416);
  assert.equal(past.headers.get("Content-Range"), `bytes */${BOTH.length}`);
  for (const Range of ["bytes=0-1,4-5", "items=0-1", "bytes=5-2", "bytes=-", "bytes=a-b"]) {
    const { status, body } = await call(WRITER, { headers: { Range } });
    assert.equal(status, 200, Range);
    assert.deepEqual(body, BOTH);
  }
  assert.equal(parseRange("bytes=-0", 10), "unsatisfiable");
});

test("a release that ignores the range or sends another size is not passed on", async () => {
  release.state.ignoreRange = true;
  const { status, headers } = await call("/dl/ui/azul.lib", { headers: { Range: "bytes=0-3" } });
  assert.equal(status, 503);
  assert.equal(headers.get("Retry-After"), "60");
  release.state.ignoreRange = false;
  bucket.objects.set("list/current.json", bundle({ "ui/azul.lib": { ...FILES["ui/azul.lib"], size: 5 } }));
  env.FILES = Object.assign(fakeBucket(), { objects: bucket.objects, get: bucket.get });
  assert.equal((await call("/dl/ui/azul.lib")).status, 503);
});

test("an origin that stops early breaks the download, it does not end it", async () => {
  release.state.short = true;
  await assert.rejects(call("/dl/ui/azul.lib"));
});

test("HEAD has the headers of GET and asks no origin", async () => {
  const get = await call(WRITER);
  bucket.gets.length = 0;
  const head = await call(WRITER, { method: "HEAD" });
  assert.equal(head.status, 200);
  assert.equal(head.body.length, 0);
  assert.deepEqual([...head.headers], [...get.headers]);
  assert.deepEqual(bucket.gets, []);
});

test("a client that has the file gets 304, and If-Range protects a download that goes on", async () => {
  const etag = `"${sha256(BOTH)}"`;
  for (const value of [etag, `W/${etag}`, `"x", ${etag}`, "*"]) {
    const { status, body } = await call(WRITER, { headers: { "If-None-Match": value } });
    assert.equal(status, 304, value);
    assert.equal(body.length, 0);
  }
  assert.equal((await call(WRITER, { headers: { "If-None-Match": '"x"' } })).status, 200);
  assert.equal((await call(WRITER, { headers: { Range: "bytes=0-1", "If-Range": etag } })).status, 206);
  assert.equal((await call(WRITER, { headers: { Range: "bytes=0-1", "If-Range": '"older"' } })).status, 200);
});

test("another path is a 404 and never a key of the bucket", async () => {
  for (const path of ["/", "/dl/", "/dl/writer", "/dl/writer/", "/dl/writer/none.zip", "/dl/writer/../list/current.json", "/dl/writer/%2e%2e", "/dl/Writer/x", "/dl/a/b/c", "/dl/list/current.json", `/dl/sha256/${sha256(BOTH)}`, "/dl/writer/.hidden", "/dl/constructor/x", "/dl/writer/a%2Fb"]) {
    assert.equal((await call(path)).status, 404, path);
  }
  assert.deepEqual([...new Set(bucket.gets)], ["list/current.json"]);
});

test("only GET and HEAD", async () => {
  for (const method of ["POST", "PUT", "DELETE", "OPTIONS"]) {
    const { status, headers } = await call(WRITER, { method });
    assert.equal(status, 405);
    assert.equal(headers.get("Allow"), "GET, HEAD");
  }
});

test("the signed list and its signature are served byte for byte", async () => {
  const signed = JSON.parse(bucket.objects.get("list/current.json").toString()).list;
  const served = await call("/dl/list.json");
  assert.equal(served.body.toString(), signed);
  assert.ok(!/github|fschutt|r2/i.test(signed + JSON.stringify([...served.headers])), "the list names no other host");
  assert.equal((await call("/dl/list.json.sig")).body.toString(), "signature");
  const health = JSON.parse((await call("/health")).body);
  assert.deepEqual(health, { ok: true, service: "downloads", release: "r1", list: 7 });
});

test("without a list there is no file, and the health answer says so", async () => {
  env.FILES = fakeBucket();
  assert.equal((await call(WRITER)).status, 404);
  assert.equal((await call("/dl/list.json")).status, 404);
  assert.equal(JSON.parse((await call("/health")).body).list, null);
});

test("a broken list or a bucket that is down keeps the list before", async (t) => {
  t.mock.timers.enable({ apis: ["Date"], now: 1_000_000 });
  assert.equal((await call(WRITER)).status, 200);
  for (const broken of ["{", bundle({ "../x": FILES["ui/azul.lib"] }), bundle({ "ui/a": { ...FILES["ui/azul.lib"], github: { repo: "evil/x", tag: "1", name: "a" } } })]) {
    bucket.objects.set("list/current.json", Buffer.from(broken));
    t.mock.timers.tick(61_000);
    assert.equal((await call(WRITER)).status, 200);
  }
  bucket.fail = true;
  t.mock.timers.tick(61_000);
  assert.equal((await call(WRITER)).status, 200, "the release has the bytes");
  assert.equal((await call("/dl/storage/StorageServer.iso")).status, 503);
  // A new isolate that has never seen a list says that it cannot serve, not that the file does not exist.
  env.FILES = Object.assign(fakeBucket(), { fail: true });
  assert.equal((await call(WRITER)).status, 503);
});

test("a new list counts after a minute", async (t) => {
  t.mock.timers.enable({ apis: ["Date"], now: 1_000_000 });
  assert.equal((await call(WRITER)).status, 200);
  bucket.objects.set("list/current.json", bundle({ "ui/azul.lib": FILES["ui/azul.lib"] }, 8));
  t.mock.timers.tick(30_000);
  assert.equal((await call(WRITER)).status, 200);
  t.mock.timers.tick(31_000);
  assert.equal((await call(WRITER)).status, 404);
});

test("a client over the limit gets 429, and a broken limiter lets it pass", async () => {
  const keys = [];
  const over = { LIMITER: { limit: async ({ key }) => (keys.push(key), { success: false }) } };
  const { status } = await call(WRITER, { headers: { "CF-Connecting-IP": "2001:db8:1:2:3::4" }, extra: over });
  assert.equal(status, 429);
  assert.deepEqual(keys, ["2001:db8:1:2::/64"]);
  assert.equal(clientKey("203.0.113.9"), "203.0.113.9");
  const broken = { LIMITER: { limit: async () => { throw new Error("down"); } } };
  assert.equal((await call(WRITER, { extra: broken })).status, 200);
});

test("the checks of a list", () => {
  const repos = new Set(["fschutt/azul"]);
  const entry = { size: 5, sha256: "ab".repeat(32) };
  const ok = { kind: "azlin-downloads", schema: 1, serial: 1, files: { "ui/azul.lib": entry } };
  assert.deepEqual(problems(ok), []);
  const with1 = (path, change) => problems({ ...ok, files: { [path]: { ...entry, ...change } } }).length;
  assert.equal(with1("ui/azul.lib", { size: 0 }), 1);
  assert.equal(with1("ui/azul.lib", { sha256: "AB" }), 1);
  assert.equal(with1("ui/a b", {}), 1);
  for (const list of [null, [], {}, { ...ok, kind: "tools" }, { ...ok, schema: 2 }, { ...ok, serial: 0 }, { ...ok, files: undefined }]) assert.ok(problems(list).length > 0);

  const origin = (from) => originProblems(ok, { "ui/azul.lib": from }, repos);
  assert.deepEqual(origin({ r2: true }), []);
  assert.deepEqual(origin({ github: github("azul.lib") }), []);
  assert.match(origin({})[0], /no copy anywhere/);
  assert.match(origin(undefined)[0], /no copy anywhere/);
  assert.match(origin({ r2: true, github: { repo: "other/repo", tag: "1", name: "x" } })[0], /not one of our repositories/);
  assert.match(origin({ github: { repo: "fschutt/azul", tag: "../x", name: "x" } })[0], /not repo, tag and name/);
  assert.match(originProblems(ok, null, repos)[0], /no origins/);
});
