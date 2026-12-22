import assert from "node:assert/strict";
import { readFileSync, writeFileSync, mkdtempSync, copyFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { pathToFileURL } from "node:url";

const LIST = { runs: "browser", host: "/_azl/rt/1/host.js", wasm: "/_azl/rt/1/php.wasm", pak: "/_azl/app/77.pak", root: "/app", docroot: "/app", env: { WP_HOME: "https://${HOST}", TZ: "UTC" }, secrets: ["WP_SECRET"], compile: ["/app/index.php", "/app/gone.php"] };

/** Loads host.js as a worker of its own, beside the runtime of the tests. */
async function worker(list = LIST, files = ["index.php", "wp-login.php", "blog/index.php", "wp-includes/a b.php", "style.css"]) {
  const dir = mkdtempSync(join(tmpdir(), "azl-host-"));
  writeFileSync(join(dir, "package.json"), '{"type":"module"}');
  copyFileSync(new URL("php.js", import.meta.url), join(dir, "php.js"));
  writeFileSync(join(dir, "line.js"), "globalThis.azl = { line: { php: (...words) => ({ opened: words }) } };");
  const text = readFileSync(new URL("../host.js", import.meta.url), "utf8");
  writeFileSync(join(dir, "host.js"), text.replace('import("/_azl/line.js")', 'import("./line.js")'));
  const said = [];
  const asked = [];
  let wake = () => {};
  globalThis.self = globalThis;
  globalThis.postMessage = (data) => {
    said.push(data);
    wake();
  };
  const lines = `0\n${files.map((name) => `1 0 ${name}`).join("\n")}\n`;
  globalThis.fetch = async (path) => {
    asked.push(path);
    if (path === list.pak) return new Response(`AZLPAK1 ${lines.length}\n${lines}`);
    return new Response(`bytes of ${path}`);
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
  assert.deepEqual(await answer({ start: list, origin: "https://site.test" }), { ready: true });
  const page = (path, more = {}) => answer({ id: 1, url: `https://site.test${path}`, referrer: "", cookies: "", agent: "A", languages: ["de", "en"], ...more });
  return { page, calls, next, asked };
}

test("the site is started with its archive, its settings and strangers for its secrets", async () => {
  const { calls, page, asked } = await worker();
  assert.equal(calls.started.mounts[0].at, "/app");
  assert.deepEqual(calls.started.compile, ["/app/index.php"], "a file that is not there is not compiled");
  assert.deepEqual(calls.started.open("mysql", "db", 3306), { opened: ["mysql", "db", 3306] });
  await calls.started.file("/app/wp-includes/a b.php");
  assert.equal(asked.at(-1), "/_azl/app/77/wp-includes/a%20b.php");
  await page("/");
  const { env } = calls.runs.at(-1);
  assert.deepEqual([env.WP_HOME, env.TZ, env.WP_SECRET.length], ["https://site.test", "UTC", 64]);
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
  const { page, calls, next } = await worker({ ...LIST, router: "/app/azrun-router.php" }, ["index.php", "azrun-router.php"]);
  await page("/x");
  assert.equal(calls.runs.at(-1).script, "/app/azrun-router.php");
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
