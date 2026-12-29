import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFileSync, writeFileSync, mkdtempSync, copyFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { pathToFileURL } from "node:url";

const LIST = { runs: "browser", host: "/_azl/rt/1/host.js", wasm: "/_azl/rt/1/php.wasm", pak: "/_azl/app/77.pak" };
const SITE = { root: "/app", docroot: "/app", router: null, env: { WP_HOME: "https://${HOST}", TZ: "UTC" }, secrets: ["WP_SECRET"], ini: { memory_limit: "192M" }, writable: ["/data/uploads"], compile: ["/app/index.php", "/app/gone.php"] };
const sha = (text) => createHash("sha256").update(text).digest("hex");
const FILES = { "/style.css": [sha("a style"), 7, "text/css"], "/other.css": [sha("another"), 7, "text/css"] };

/** Loads host.js as a worker of its own, beside the runtime of the tests. */
async function worker(site = SITE, files = ["index.php", "wp-login.php", "blog/index.php", "wp-includes/a b.php", "style.css"]) {
  const dir = mkdtempSync(join(tmpdir(), "azl-host-"));
  writeFileSync(join(dir, "package.json"), '{"type":"module"}');
  copyFileSync(new URL("php.js", import.meta.url), join(dir, "php.js"));
  writeFileSync(join(dir, "line.js"), "globalThis.azl = { line: { php: (...words) => globalThis.stream?.(...words) ?? { opened: words } } };");
  const code = readFileSync(new URL("../host.js", import.meta.url), "utf8");
  writeFileSync(join(dir, "host.js"), code.replace('import("/_azl/line.js")', 'import("./line.js")'));
  const said = [];
  const asked = [];
  let wake = () => {};
  globalThis.self = globalThis;
  globalThis.postMessage = (data) => {
    said.push(data);
    wake();
  };
  const text = JSON.stringify(site);
  const lines = `0\n${text.length} 1 .azl/site.json\n${files.map((name) => `1 0 ${name}`).join("\n")}\n`;
  const store = new Map();
  globalThis.caches = { open: async () => ({ match: async (name) => store.get(name)?.clone(), put: async (name, answer) => void store.set(name, answer) }) };
  globalThis.fetch = async (path, { headers } = {}) => {
    asked.push(headers?.["Azl-Version"] ? `${path} of ${headers["Azl-Version"]}` : path);
    if (path === LIST.pak) return new Response(`AZLPAK1 ${lines.length}\n${lines}x${text}`);
    if (path === "/_azl/app/77/gone.txt") return new Response("", { status: 404 });
    return new Response(path === "/style.css" ? "a style" : `bytes of ${path}`);
  };
  await import(pathToFileURL(join(dir, "host.js")).href);
  const { calls, next } = await import(pathToFileURL(join(dir, "php.js")).href);
  const send = globalThis.onmessage;
  const answer = async (data) => {
    const before = said.length;
    const done = new Promise((resolve) => (wake = resolve));
    send({ data });
    if (said.length === before) await done;
    return said.at(-1);
  };
  assert.deepEqual(await answer({ start: LIST, files: FILES, version: "v1", cache: "azl-files-0", origin: "https://site.test" }), { ready: true });
  const page = (path, more = {}) => answer({ id: 1, url: `https://site.test${path}`, referrer: "", cookies: "", agent: "A", languages: ["de", "en"], ...more });
  return { page, calls, next, asked, store };
}

test("the site is started with its archive, its settings and strangers for its secrets", async () => {
  const { calls, page, asked } = await worker();
  assert.equal(calls.started.mounts[0].at, "/app");
  assert.deepEqual(calls.started.compile, ["/app/index.php"], "a file that is not there is not compiled");
  assert.deepEqual((await calls.started.open("mysql", "db", 3306)).opened, ["mysql", "db", 3306]);
  assert.deepEqual(await calls.started.open("tcp", "db", 1), { opened: ["tcp", "db", 1] });
  assert.deepEqual([calls.started.ini, calls.started.writable], [{ memory_limit: "192M", auto_prepend_file: "/app/.azl/prelude.php" }, ["/tmp", "/data/uploads"]]);
  await page("/");
  const { env } = calls.runs.at(-1);
  assert.deepEqual([env.WP_HOME, env.TZ, env.WP_SECRET.length], ["https://site.test", "UTC", 64]);
});

test("a style that a script changed in the cache is asked for from the server", async () => {
  const { calls, asked, store } = await worker();
  const name = `/_azl/f/${sha("a style")}`;
  store.set(name, new Response("a stile")); // as long as the right one
  asked.length = 0;
  for (let n = 0; n < 2; n += 1) assert.equal(new TextDecoder().decode(await calls.started.file("/app/style.css")), "a style");
  assert.deepEqual(asked, ["/style.css of v1"]);
  assert.equal(await store.get(name).clone().text(), "a style");
});

test("a file that the archive only names comes when a page asks for it, a style by its hash and once", async () => {
  const { calls, asked } = await worker();
  const text = async (path) => new TextDecoder().decode(await calls.started.file(path));
  asked.length = 0;
  assert.equal(await text("/app/wp-includes/a b.php"), "bytes of /_azl/app/77/wp-includes/a%20b.php");
  assert.equal(await text("/app/style.css"), "a style");
  assert.equal(await text("/app/style.css"), "a style");
  assert.deepEqual(asked, ["/_azl/app/77/wp-includes/a%20b.php", "/style.css of v1"]);
  await assert.rejects(text("/app/other.css"), /not the file of this version/);
  assert.equal(await text("/app/gone.txt"), "bytes of /gone.txt", "a file that the list does not name");
});

test("a path finds its script as on the server", async () => {
  const { page, calls } = await worker();
  for (const [path, script] of [["/", "/app/index.php"], ["/2026/hello/", "/app/index.php"], ["/blog/", "/app/blog/index.php"], ["/wp-login.php?a=1", "/app/wp-login.php"], ["//blog//", "/app/blog/index.php"]]) {
    const answer = await page(path);
    assert.equal(answer.status, 200, path);
    assert.equal(calls.runs.at(-1).script, script, path);
    assert.equal(calls.runs.at(-1).url, `https://site.test${path}`, "the address stays as it was asked for");
  }
  const count = calls.runs.length;
  for (const path of ["/blog", "/gone.php", "/a/..%2f..%2fetc", "/%E0%A4%A"]) assert.deepEqual(await page(path), { id: 1, no: true }, path);
  assert.equal(calls.runs.length, count);
});

test("a router of the site is asked for what is no file", async () => {
  const { page, calls, next } = await worker({ ...SITE, router: "/app/azrun-router.php" }, ["index.php", "azrun-router.php"]);
  await page("/x");
  assert.equal(calls.runs.at(-1).script, "/app/azrun-router.php");
  assert.equal(calls.runs.at(-1).server.SCRIPT_NAME, "/index.php");
  next.answer = { body: new Uint8Array(0) };
  assert.deepEqual(await page("/style.css"), { id: 1, no: true }, "it says that this is a file");
});

test("what the visitor sends reaches PHP; a page that begins a session or asks for the server is the server's", async () => {
  const { page, calls, next } = await worker();
  await page("/", { cookies: "k=v", referrer: "https://site.test/from" });
  const headers = Object.fromEntries(calls.runs.at(-1).headers);
  assert.deepEqual([headers.Cookie, headers.Referer, headers["User-Agent"], headers["Accept-Language"]], ["k=v", "https://site.test/from", "A", "de,en"]);
  for (const header of [["Set-Cookie", "a=1; path=/"], ["azl-server", "a form needs a token"]]) {
    next.answer = { headers: [["Content-Type", "text/html; charset=UTF-8"], header] };
    assert.deepEqual(await page("/"), { id: 1, no: true }, header[0]);
  }
});

test("the page script is in every page once", async () => {
  const { page, next } = await worker();
  const text = async (body, type = "text/html") => {
    next.answer = { headers: [["Content-Type", type]], body: new TextEncoder().encode(body) };
    return new TextDecoder().decode((await page("/")).body);
  };
  const tag = '<script src="/_azl/start.js" defer></script>';
  assert.equal(await text("<head>\u00e4</HEAD ><p>"), `<head>\u00e4${tag}</HEAD ><p>`);
  assert.equal(await text(`<head>${tag}</head>`), `<head>${tag}</head>`);
  assert.equal(await text("no head"), "no head");
  assert.equal(await text("{}</head>", "application/json"), "{}</head>");
});

test("a run that broke is the server's page, and the next one works", async () => {
  const { page, next } = await worker();
  for (const answer of [{ exit: 255 }, { stopped: { code: "crash", message: "x" }, status: 500 }, () => { throw new Error("x"); }]) {
    next.answer = answer;
    assert.deepEqual(await page("/"), { id: 1, no: true });
  }
  next.answer = null;
  assert.equal((await page("/")).status, 200);
});

test("a page that shows what stands for a held value is the server's", async () => {
  const { page, next } = await worker();
  const body = (text) => new TextEncoder().encode(text);
  for (const held of ["azlheld0", "https://secure.gravatar.com/avatar/6ae0bfe677974317953c308aea81c60fe852143cbca9855a4829e0c774ff5ec3?s=64", "8ec46e97d3ee25443211fa611e56b248"]) {
    next.answer = { body: body(`<html><head></head><body>${held}`) };
    assert.deepEqual(await page("/"), { id: 1, no: true }, held);
  }
  next.answer = null;
  assert.equal((await page("/")).status, 200);
});

test("a page whose database refused something is the server's, however the app took it", async () => {
  const { page, calls, next } = await worker();
  const packet = (body, number = 1) => [body.length & 255, body.length >> 8, 0, number, ...body];
  const row = packet([3, 0xff, 0xff, 0xff]); // three bytes of a picture are no error
  const no = packet([0xff, 0x76, 0x04, ...new TextEncoder().encode("#42000AZ_ON_SERVER: the server makes this page")]);
  const run = async (pieces) => {
    let at = 0;
    globalThis.stream = () => ({
      read: async () => {
        if (pieces[at] instanceof Error) throw pieces[at];
        return pieces[at] ? new Uint8Array(pieces[at++]) : null;
      },
      write() {},
      close() {},
    });
    next.answer = async () => {
      const line = await calls.started.open("mysql", "db", 3306).catch(() => null);
      while (await line?.read().catch(() => null));
      return {};
    };
    const answer = await page("/");
    await new Promise((done) => setTimeout(done)); // the run ends after the answer
    delete globalThis.stream;
    return answer.no ? "server" : answer.status;
  };
  assert.equal(await run([row, [...row, ...packet([0], 2), ...packet([], 3), ...row]]), 200);
  assert.equal(await run([row]), 200);
  assert.equal(await run([[...row, ...no]]), "server");
  assert.equal(await run([...[...row, ...no].map((byte) => [byte])]), "server", "one byte at a time");
  assert.equal(await run([row, new Error("away")]), "server");
  next.answer = async () => {
    globalThis.stream = () => { throw new Error("off"); };
    await calls.started.open("mysql", "db", 3306).catch(() => null);
    delete globalThis.stream;
    return {};
  };
  assert.deepEqual(await page("/"), { id: 1, no: true }, "a site without a line");
  await new Promise((done) => setTimeout(done));
  next.answer = null;
  assert.equal((await page("/")).status, 200, "the next page counts for itself");
  // The visitor does not wait for a run whose page nobody sees, and no other page begins beside it.
  let end;
  next.answer = async () => {
    await calls.started.open("mysql", "db", 3306).catch(() => null);
    return new Promise((done) => (end = () => done({})));
  };
  globalThis.stream = () => { throw new Error("off"); };
  assert.deepEqual(await page("/"), { id: 1, no: true });
  delete globalThis.stream;
  const runs = calls.runs.length;
  assert.deepEqual(await page("/", { id: 2 }), { id: 2, no: true });
  assert.equal(calls.runs.length, runs);
  end();
  await new Promise((done) => setTimeout(done));
  next.answer = null;
  assert.deepEqual([(await page("/", { id: 3 })).status, calls.runs.length], [200, runs + 1]);
});
