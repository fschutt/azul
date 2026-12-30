// node --test libs/php-client/web/test/
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { after, test } from "node:test";
import { gzipSync } from "node:zlib";
import vm from "node:vm";

import { Browser, closeAll, ORIGIN, Server, sha } from "./browser.mjs";

after(closeAll);

const SITE = { "/css/a.css": "a one", "/css/b.css": "b one", "/big.png": "picture" };
const wasm = (server, version = server.current) => JSON.parse(server.versions.get(version).text).start[0];

test("a first visit gets the page of the server, and the runtime after it", async () => {
  const server = new Server();
  const version = server.deploy(SITE);
  const browser = new Browser(server);
  const tab = await browser.open("/blog/x");
  assert.equal(tab.text, "server /blog/x");
  assert.deepEqual(tab.log, []);
  const asked = server.asked();
  assert.equal(asked[0], "/blog/x", "the page first, everything else after it");
  assert.ok(asked.includes(wasm(server)) && asked.includes("/_azl/sw.js") && asked.includes(`/_azl/m/${version}.json`));
  assert.deepEqual(await browser.state(), { cur: version, prev: null });
  assert.ok(!asked.includes("/css/a.css"), "nothing is loaded that no page has asked for");
});

test("the next page comes from the PHP of the tab: no request at all", async () => {
  const server = new Server();
  server.deploy(SITE);
  const browser = new Browser(server);
  const first = await browser.open("/");
  server.asked();
  const second = await browser.open("/blog/y", { from: first });
  assert.equal(second.text, "browser /blog/y");
  assert.deepEqual(server.asked(), []);
  assert.equal(second.answer.headers.get("X-Site"), "yes", "the header rules of the site hold here as well");
  assert.equal(second.answer.headers.get("Content-Length"), null, "the length was the one of a page without the script");
  const third = await browser.open("/", { from: second });
  assert.equal(third.text, "browser /");
});

test("what has to come from the server comes from the server", async () => {
  const server = new Server();
  server.deploy(SITE, { never: ["/wp-login.php"], pages: [["/*", "browser"], ["/wp-admin/*", "server"], ["/shop/:item", "server"]] });
  const browser = new Browser(server);
  let tab = await browser.open("/");
  for (const path of ["/wp-admin/", "/wp-admin/edit.php", "/wp-login.php", "/shop/map", "/robots.txt", "/a/%00", "/a%5C..%5Cb"]) {
    server.asked();
    tab = await browser.open(path, { from: tab });
    assert.ok(tab.text.startsWith("server "), `${path}: ${tab.text}`);
  }
  assert.equal((await browser.open("/shop/map/x", { from: tab })).text, "browser /shop/map/x", "the closest pattern counts");
  server.asked();
  const posted = await browser.request(browser.tabs[0], "/comment", { method: "POST" });
  assert.equal(await posted.text(), "server /comment");
  for (const path of ["/_azl/version", "/_azl/auth/token", "/_azl/sql"]) {
    server.asked();
    await browser.request(browser.tabs[0], path);
    assert.deepEqual(server.asked(), [path]);
  }
});

test("a tab that cannot run a page leaves it to the server", async () => {
  const server = new Server();
  server.deploy(SITE);
  const browser = new Browser(server);
  let tab = await browser.open("/", { php: false });
  assert.equal((tab = await browser.open("/a", { from: tab, php: false })).text, "server /a", "the runtime is not ready");
  tab = await browser.open("/b", { from: tab });
  for (const answer of [{ no: true }, { status: 500, headers: [], body: new ArrayBuffer(3) }, { status: 404, headers: [], body: new ArrayBuffer(3) }, { status: 200, headers: [], body: new ArrayBuffer(0) }]) {
    server.phpAnswer = () => answer;
    tab = await browser.open("/c", { from: tab });
    assert.equal(tab.text, "server /c", JSON.stringify(answer));
  }
  server.phpAnswer = () => ({ status: 302, headers: [["Location", "/d"]], body: null });
  const answer = await browser.request(tab, "/old", { mode: "navigate", target: tab });
  assert.deepEqual([answer.status, answer.headers.get("Location")], [302, "/d"]);
});

test("a visitor who signs in gets every page from the server, until the session has ended", async () => {
  const server = new Server();
  server.deploy(SITE, { never: ["/wp-login.php"] });
  const browser = new Browser(server);
  let tab = await browser.open("/a", { from: await browser.open("/") });
  assert.equal(tab.text, "browser /a");
  // The form is sent. The cookie of the login is one that no script sees, so nothing here can know what came of it.
  await browser.request(tab, "/wp-login.php", { method: "POST", mode: "navigate" });
  server.session = true;
  server.asked();
  tab = await browser.open("/a", { from: tab });
  assert.equal(tab.text, "server /a", "at once, before the server was asked for the version");
  assert.ok(server.asked().includes("/_azl/version"), "asked at once and not after a minute");
  assert.equal(tab.workers.length, 0, "no PHP is started that nobody asks");
  for (const path of ["/b", "/c"]) assert.equal((tab = await browser.open(path, { from: tab })).text, `server ${path}`);
  assert.ok(!server.asked().includes("/_azl/version"));
  server.session = false; // the answer to the next request takes the cookie away
  tab = await browser.open("/wp-login.php?action=logout", { from: tab });
  assert.equal(tab.workers.length, 1, "the session has ended: this tab has PHP again");
  assert.equal((await browser.open("/b", { from: tab })).text, "browser /b");
});

test("a page that the PHP of a tab leaves to the server may sign the visitor in", async () => {
  const server = new Server();
  server.deploy(SITE);
  const browser = new Browser(server);
  let tab = await browser.open("/a", { from: await browser.open("/") });
  assert.equal(tab.text, "browser /a");
  // The link of a mail: the PHP of the tab wants to set a cookie, so the server makes the page, and nothing here sees that cookie.
  const { phpAnswer } = server;
  server.phpAnswer = () => ({ no: true });
  server.session = true;
  tab = await browser.open("/link", { from: tab });
  assert.equal(tab.text, "server /link");
  server.phpAnswer = phpAnswer;
  assert.equal((await browser.open("/a", { from: tab })).text, "server /a", "not a page as for a stranger until a minute is over");
});

test("a link of a mail that signs the visitor in, opened when no tab of the site is seen", async () => {
  const server = new Server();
  server.deploy(SITE);
  const browser = new Browser(server);
  const hidden = await browser.open("/a", { from: await browser.open("/") });
  assert.equal(hidden.text, "browser /a");
  hidden.visible = false; // behind the window with the mail
  server.session = true;
  const tab = await browser.open("/link");
  assert.equal(tab.text, "server /link");
  assert.equal(tab.workers.length, 0, "the server was asked who this is, and no PHP was started");
  assert.equal((await browser.open("/a", { from: tab })).text, "server /a", "not a page as for a stranger until a minute is over");
});

test("two pages are on their way, one signs the visitor in and the other one does not come", async () => {
  const server = new Server();
  server.deploy(SITE, { never: ["/slow"] });
  const browser = new Browser(server);
  const tab = await browser.open("/a", { from: await browser.open("/") });
  assert.equal(tab.text, "browser /a");
  const handle = server.handle.bind(server);
  let fail;
  const held = new Promise((_, no) => (fail = no));
  server.handle = (request) => (new URL(request.url).pathname === "/slow" ? held : handle(request));
  const slow = browser.open("/slow", { from: tab }).catch(() => {});
  await new Promise((done) => setTimeout(done, 50));
  server.session = true;
  await browser.request(tab, "/link", { mode: "navigate" });
  fail(new TypeError("no network"));
  await slow;
  const who = JSON.parse(await (await browser.store("azl-state").match("/_azl/who")).text());
  assert.equal(who.server, true, "the page that did not come takes back its own note only");
});

test("a second visit loads no byte of the runtime", async () => {
  const server = new Server();
  server.deploy(SITE);
  const browser = new Browser(server);
  browser.close(await browser.open("/"));
  await browser.restartWorker();
  server.asked();
  const tab = await browser.open("/");
  assert.equal(tab.text, "server /", "no tab is open that could run it: the finished page");
  assert.deepEqual(server.asked().filter((path) => !["/", "/_azl/sw.js", "/_azl/version"].includes(path)), [], "only the page and who this is");
});

test("a deploy of one page loads what changed and nothing of the framework", async () => {
  const server = new Server();
  const one = server.deploy(SITE);
  const browser = new Browser(server);
  const tab = await browser.open("/");
  await browser.request(tab, "/css/a.css?ver=7.2");
  await browser.request(tab, "/css/b.css");
  server.asked();
  assert.equal(await (await browser.request(tab, "/css/a.css")).text(), "a one");
  assert.deepEqual(server.asked(), [], "kept by its hash, whatever the query says");
  const two = server.deploy({ ...SITE, "/css/a.css": "a two" });
  await browser.store("azl-state").delete("/_azl/asked");
  const next = await browser.open("/n", { from: tab });
  assert.equal(next.text, "browser /n", "the page that was asked for before the deploy was known");
  const asked = server.asked().filter((path) => path !== "/_azl/sw.js");
  assert.deepEqual(asked.sort(), ["/_azl/version", `/_azl/m/${two}.json`, "/css/a.css"].sort());
  assert.deepEqual(await browser.state(), { cur: two, prev: one });
});

test("a picture is kept in the form that the browser names, and goes with its version", async () => {
  const server = new Server();
  const forms = { "/big.png": [["image/avif", "small"]] };
  server.deploy(SITE, { forms });
  const browser = new Browser(server);
  const tab = await browser.open("/");
  const get = async (accept, from = tab) => (await browser.request(from, "/big.png", { headers: { Accept: accept } })).text();
  server.asked();
  assert.equal(await get("image/avif,image/webp,*/*;q=0.8"), "small");
  assert.equal(await get("image/webp,*/*"), "picture");
  assert.equal(await get("image/avif;q=0,*/*"), "picture");
  assert.deepEqual(server.asked(), ["/big.png", "/big.png"], "each form is asked for once");
  assert.equal(await get("image/avif"), "small");
  assert.deepEqual(server.asked(), [], "and kept by its own hash");
  const names = () => [...browser.store("azl-files").map.keys()].filter((name) => name.includes(sha("small")));
  assert.equal(names().length, 1);
  let next = tab;
  for (const text of ["two", "three"]) {
    server.deploy({ "/css/a.css": text });
    await browser.store("azl-state").delete("/_azl/asked");
    next = await browser.open("/n", { from: next });
  }
  assert.equal(names().length, 0, "nothing names it any more");
});

test("a tab stays on the version it began with, and the next page is of the new one", async () => {
  const server = new Server();
  server.deploy(SITE);
  const browser = new Browser(server);
  const old = await browser.open("/");
  server.deploy({ ...SITE, "/css/a.css": "a two" });
  await browser.store("azl-state").delete("/_azl/asked");
  const other = await browser.open("/other");
  assert.equal(other.text, "browser /other");
  assert.equal(await (await browser.request(old, "/css/a.css")).text(), "a one");
  await browser.restartWorker();
  assert.equal(await (await browser.request(old, "/css/a.css")).text(), "a one", "also when the worker was stopped in between");
  const fresh = await browser.open("/fresh", { from: old });
  assert.equal(fresh.text, "server /fresh", "no tab shows the new version yet, so the server gives the first page of it");
  assert.equal(await (await browser.request(fresh, "/css/a.css")).text(), "a two");
  assert.equal((await browser.open("/more", { from: fresh })).text, "browser /more");
});

test("a new framework is loaded, and the old one goes when no kept version names it", async () => {
  const server = new Server();
  server.deploy(SITE, { framework: "engine one" });
  const browser = new Browser(server);
  let tab = await browser.open("/");
  for (const framework of ["engine two", "engine three"]) {
    server.deploy(SITE, { framework });
    await browser.store("azl-state").delete("/_azl/asked");
    tab = await browser.open("/", { from: tab });
  }
  assert.ok(browser.files().includes(sha("engine three")) && browser.files().includes(sha("engine two")) && !browser.files().includes(sha("engine one")));
});

test("ten deploys leave the storage of two versions", async () => {
  const server = new Server();
  server.deploy(SITE);
  const browser = new Browser(server);
  let tab = await browser.open("/");
  const sizes = [];
  for (let n = 0; n < 10; n += 1) {
    server.deploy({ ...SITE, "/css/a.css": `a ${String(n).padStart(4, "0")}` }, { framework: `engine ${String(n).padStart(4, "0")}` });
    await browser.store("azl-state").delete("/_azl/asked");
    browser.later += MINUTE; // so long the note of a closed tab stays
    tab = await browser.open("/", { from: tab });
    await browser.request(tab, "/css/a.css");
    sizes.push(await browser.stored());
  }
  assert.equal(new Set(sizes.slice(2)).size, 1, `the storage grows: ${sizes}`);
  assert.equal(browser.files().filter((hash) => sha("engine 0009") === hash || sha("engine 0008") === hash).length, 2);
  const lists = [...browser.store("azl-state").map.keys()].filter((url) => url.includes("/_azl/m/"));
  assert.equal(lists.length, 2);
  const clients = [...browser.store("azl-state").map.keys()].filter((url) => url.includes("/_azl/c/"));
  assert.ok(clients.length <= 2, `tabs that are closed are forgotten: ${clients}`);
});

test("a rollback is a change like any other and loads nothing again", async () => {
  const server = new Server();
  const one = server.deploy(SITE);
  const browser = new Browser(server);
  let tab = await browser.open("/");
  const two = server.deploy({ ...SITE, "/css/a.css": "a two" }, { framework: "engine two" });
  await browser.store("azl-state").delete("/_azl/asked");
  tab = await browser.open("/", { from: tab });
  assert.equal((await browser.state()).cur, two);
  server.current = one;
  await browser.store("azl-state").delete("/_azl/asked");
  server.asked();
  tab = await browser.open("/", { from: tab });
  assert.deepEqual(await browser.state(), { cur: one, prev: two });
  assert.deepEqual(server.asked().filter((path) => path.includes("/rt/") || path.includes("/m/")), []);
});

test("a download that breaks off leaves the version of before whole, and the next try loads only the rest", async () => {
  const server = new Server();
  const one = server.deploy(SITE);
  const browser = new Browser(server);
  let tab = await browser.open("/");
  await browser.request(tab, "/css/a.css");
  await browser.request(tab, "/css/b.css");
  const two = server.deploy({ ...SITE, "/css/a.css": "a two", "/css/b.css": "b two" }, { framework: "engine two" });
  for (const broken of [(path) => path.includes("/_azl/m/"), (path) => path === "/css/b.css"]) {
    server.broken = broken;
    await browser.store("azl-state").delete("/_azl/asked");
    tab = await browser.open("/", { from: tab });
    assert.deepEqual(await browser.state(), { cur: one, prev: null }, "a cut file is found by its hash");
    assert.equal(tab.log.length, 1, `${tab.log}`);
    assert.equal(await (await browser.request(tab, "/css/a.css")).text(), "a one");
  }
  server.broken = null;
  await browser.store("azl-state").delete("/_azl/asked");
  server.asked();
  tab = await browser.open("/", { from: tab });
  assert.deepEqual(await browser.state(), { cur: two, prev: one });
  assert.ok(!server.asked().includes(wasm(server)), "what was loaded before the break is not loaded again");
});

test("a full disk changes nothing, and the version is not tried again at every page", async () => {
  const server = new Server();
  const one = server.deploy(SITE);
  const browser = new Browser(server);
  let tab = await browser.open("/");
  server.deploy(SITE, { framework: "engine two" });
  browser.room = 0;
  await browser.store("azl-state").delete("/_azl/asked");
  tab = await browser.open("/", { from: tab });
  assert.deepEqual(await browser.state(), { cur: one, prev: null });
  await browser.store("azl-state").delete("/_azl/asked");
  server.asked();
  tab = await browser.open("/", { from: tab });
  assert.deepEqual(server.asked().filter((path) => path.includes("/rt/")), []);
  assert.equal(tab.text, "browser /", "the version that is there goes on");
  await browser.update(); // what a browser does after a navigation
  assert.equal((await browser.open("/", { from: tab })).text, "server /", "the worker names the new version, and that one is not here");
});

test("a full storage: the version before the current one makes room for the new one", async () => {
  const server = new Server();
  const kept = (browser) => [...browser.store("azl-files").map.keys()].length;
  const one = server.deploy(SITE);
  const browser = new Browser(server);
  let tab = await browser.open("/");
  const next = async (engine) => {
    const version = server.deploy(SITE, { framework: engine });
    await browser.store("azl-state").delete("/_azl/asked");
    tab = await browser.open("/", { from: tab });
    return version;
  };
  const two = await next("engine two");
  assert.deepEqual(await browser.state(), { cur: two, prev: one });
  browser.room = kept(browser); // the file that two and one do not share has its place, and there is none for a third
  const three = await next("engine three");
  assert.deepEqual(await browser.state(), { cur: three, prev: two }, "one went, and three came");
  assert.equal(kept(browser), browser.room);
});

test("offline in the middle: the pages of the tab go on, nothing breaks", async () => {
  const server = new Server();
  server.deploy(SITE);
  const browser = new Browser(server);
  let tab = await browser.open("/");
  server.away = true;
  tab = await browser.open("/a", { from: tab });
  assert.equal(tab.text, "browser /a");
  await assert.rejects(browser.open("/wp-admin/", { from: tab }), /offline/);
});

test("the switch: off takes everything away, also when the visitor was away for long", async () => {
  const server = new Server();
  server.deploy(SITE);
  const browser = new Browser(server);
  const tab = await browser.open("/");
  server.kill = { do: "off" };
  await browser.store("azl-state").delete("/_azl/asked");
  await browser.open("/", { from: tab });
  assert.equal(browser.worker, null);
  assert.deepEqual([...browser.stores.keys()], []);
  server.asked();
  assert.equal((await browser.open("/", { scripts: false })).text, "server /");
});

test("the switch: a version that is bad is left and its tabs load again, once", async () => {
  const server = new Server();
  const bad = server.deploy(SITE);
  const browser = new Browser(server);
  const tab = await browser.open("/shown", { from: await browser.open("/") });
  assert.equal(tab.text, "browser /shown", "a page that the worker gave: nothing in it says which version it is of");
  assert.equal(tab.answer.headers.get("Azl-Version"), null);
  const good = server.deploy({ ...SITE, "/css/a.css": "a two" });
  server.kill = { do: "reload" };
  await browser.store("azl-state").delete("/_azl/asked");
  assert.notEqual(bad, good);
  await tab.run(true);
  assert.equal((await browser.state()).cur, good);
  assert.equal(tab.reloads, 1);
  await browser.store("azl-state").delete("/_azl/asked");
  await tab.run(true);
  assert.equal(tab.reloads, 1, "never a loop");
});

test("a worker that is broken is replaced by one that removes itself", async () => {
  const server = new Server();
  server.deploy(SITE);
  const browser = new Browser(server);
  const tab = await browser.open("/a#part");
  // The worker answers every page with nothing, and start.js never runs again.
  browser.worker.handlers.fetch = (event) => event.respondWith(Promise.resolve(new Response("", { status: 200 })));
  assert.equal((await browser.open("/x", { scripts: false })).text, "");
  server.off = true;
  await browser.update(); // what a browser does after a navigation, past the worker
  assert.equal(browser.worker, null);
  assert.deepEqual([...browser.stores.keys()], []);
  assert.deepEqual([tab.reloads, tab.went], [1, `${ORIGIN}/a`], "the open tabs load the page of the server; with its # the browser would only scroll");
  assert.equal((await browser.open("/y", { scripts: false })).text, "server /y");
});

test("a tab whose page the worker gave keeps its version while another tab brings the next one", async () => {
  const server = new Server();
  const one = server.deploy(SITE);
  const browser = new Browser(server);
  const slow = await browser.open("/slow", { from: await browser.open("/"), scripts: false });
  assert.equal(slow.text, "browser /slow");
  const two = server.deploy({ ...SITE, "/css/a.css": "a two" });
  await browser.store("azl-state").delete("/_azl/asked");
  await browser.open("/wp-admin/");
  assert.equal((await browser.state()).cur, two);
  await slow.run(true); // idle at last
  assert.equal(slow.workers[0].version, null, "no header said it");
  assert.equal(await (await browser.request(slow, "/css/a.css")).text(), "a one");
  assert.equal((await (await browser.store("azl-state").match(`/_azl/c/${slow.client.id}`)).json()).version, one);
});

test("a tab that is older than what is kept asks the server for its own version", async () => {
  const server = new Server();
  const one = server.deploy(SITE);
  const browser = new Browser(server);
  const old = await browser.open("/");
  for (const css of ["two", "three", "four"]) {
    server.deploy({ ...SITE, "/css/a.css": `a ${css}` });
    await browser.store("azl-state").delete("/_azl/asked");
    await browser.open("/wp-admin/");
  }
  await browser.restartWorker();
  assert.equal(await browser.store("azl-state").match(`/_azl/m/${one}.json`), undefined);
  assert.equal(await (await browser.request(old, "/css/a.css", { destination: "style" })).text(), "a one");
  assert.equal(await (await browser.request(old, "/wp-json/x")).text(), "server /wp-json/x");
  const now = await browser.open("/wp-admin/");
  assert.equal(await (await browser.request(now, "/big.png")).text(), "picture");
  assert.deepEqual(server.kept, [], "a file of a version is asked for past the browser's own cache, which knows addresses and no versions");
});

test("a clock that was wrong does not stop the question for the version", async () => {
  const server = new Server();
  server.deploy(SITE);
  const browser = new Browser(server);
  const tab = await browser.open("/");
  const two = server.deploy({ ...SITE, "/css/a.css": "a two" });
  await browser.store("azl-state").put("/_azl/asked", new Response(JSON.stringify({ at: Date.now() + 1e10 })));
  await browser.open("/", { from: tab });
  assert.equal((await browser.state()).cur, two);
});

test("an error anywhere in the worker ends at the server", async () => {
  const server = new Server();
  server.deploy(SITE);
  const browser = new Browser(server);
  let tab = await browser.open("/");
  const files = browser.store("azl-files");
  browser.store("azl-state").match = async () => {
    throw new Error("the storage is broken");
  };
  await browser.restartWorker();
  assert.equal((tab = await browser.open("/z", { from: tab, scripts: false })).text, "server /z");
  assert.equal(await (await browser.request(tab, "/css/a.css")).text(), "a one");
  files.map.clear();
  assert.equal(await (await browser.request(tab, "/css/b.css")).text(), "b one");
});

test("the browser deleted everything: the site works as on a first visit", async () => {
  const server = new Server();
  server.deploy(SITE);
  const browser = new Browser(server);
  let tab = await browser.open("/");
  browser.stores.clear();
  await browser.restartWorker();
  tab = await browser.open("/a", { from: tab });
  assert.equal(tab.text, "server /a");
  tab = await browser.open("/b", { from: tab });
  assert.equal(tab.text, "browser /b");
});

test("a packed app answers its routes from its files", async () => {
  const server = new Server("app");
  const files = { "/index.html": "<p>front", "/pages/about.html": "<p>about", "/app.js": "one" };
  const more = { start: ["/index.html", "/pages/about.html"], routes: [["/", "/index.html"], ["/about", "/pages/about.html"], ["/user/:id", "/index.html"]], pages: [] };
  const one = server.deploy(files, more);
  const browser = new Browser(server);
  let tab = await browser.open("/about");
  assert.equal(tab.text, "server /about");
  server.asked();
  for (const [path, text] of [["/about", "<p>about"], ["/about/", "<p>about"], ["/user/7", "<p>front"], ["/", "<p>front"]]) {
    tab = await browser.open(path, { from: tab });
    assert.equal(tab.text, text, path);
  }
  assert.deepEqual(server.asked().filter((path) => path !== "/_azl/sw.js"), []);
  tab = await browser.open("/nowhere", { from: tab });
  assert.equal(tab.text, "server /nowhere", "the server says what is not there");
  const two = server.deploy({ ...files, "/pages/about.html": "<p>about two" }, more);
  await browser.store("azl-state").delete("/_azl/asked");
  server.asked();
  tab = await browser.open("/about", { from: tab });
  assert.equal(tab.text, "<p>about", "the version that was there, whole");
  assert.deepEqual(server.asked().filter((path) => path !== "/_azl/sw.js").sort(), ["/_azl/version", `/_azl/m/${two}.json`, "/pages/about.html"].sort(), "the engine is not loaded again");
  tab = await browser.open("/about", { from: tab });
  assert.equal(tab.text, "<p>about two");
  assert.deepEqual(await browser.state(), { cur: two, prev: one });
});

test("the worker matches like Azul's routes: the shared table of cases", () => {
  const context = vm.createContext({ self: { addEventListener() {}, location: new URL(ORIGIN) }, URL, Map });
  vm.runInContext(readFileSync(new URL("../sw.js", import.meta.url), "utf8") + "\nself.best = best;", context);
  const table = readFileSync(new URL("../../../sdt/src/pageroutes_cases.txt", import.meta.url), "utf8");
  let read = 0;
  for (const line of table.split("\n")) {
    if (!line || line.startsWith("#")) continue;
    const [patterns, path, winner] = line.split(" | ");
    const all = patterns.split(" ");
    assert.equal(all[context.self.best(all, path)] ?? "-", winner, line);
    read += 1;
  }
  assert.ok(read >= 45, `${read} cases`);
});

test("the worker is small", () => {
  // What travels: every browser that has the site asks for this file, and gets it whole after each deploy.
  assert.ok(gzipSync(readFileSync(new URL("../sw.js", import.meta.url))).length < 9000);
});

const APP = { "/index.html": "<p>front", "/pages/about.html": "<p>about", "/app.js": "one" };
const ROUTES = { start: ["/index.html", "/pages/about.html"], routes: [["/", "/index.html"], ["/about", "/pages/about.html"]], pages: [] };
const json = (value) => new Response(JSON.stringify(value));

test("what a script wrote over a kept file is never given, and the right file comes back", async () => {
  const server = new Server();
  server.deploy(SITE);
  const browser = new Browser(server);
  const tab = await browser.open("/");
  const right = { "/css/a.css": ["a one", "text/css"], [wasm(server)]: ["engine one", "application/wasm"] };
  for (const [path, [text, kind]] of Object.entries(right)) {
    await browser.request(tab, path);
    // The bytes of somebody else; and the right bytes, with a status and headers of somebody else.
    for (const [planted, asks] of [[new Response("evil"), [path]], [new Response("x".repeat(text.length)), [path]], [new Response(text, { status: 203, headers: { "Content-Type": "text/html", Refresh: "0;url=/evil" } }), []]]) {
      await browser.store("azl-files").put(`/_azl/f/${sha(text)}`, planted);
      await browser.restartWorker();
      for (const wanted of [asks, []]) {
        server.asked();
        const answer = await browser.request(tab, path);
        assert.deepEqual([answer.status, answer.headers.get("Content-Type"), answer.headers.get("Refresh"), await answer.text()], [200, kind, null, text], path);
        assert.deepEqual(server.asked(), wanted, `${path}: asked for once, then kept again`);
      }
    }
  }
});

test("what is too large to be the file is not even hashed", async () => {
  const server = new Server();
  server.deploy(SITE);
  const browser = new Browser(server);
  const tab = await browser.open("/");
  await browser.request(tab, "/css/a.css");
  const huge = () => new Response("x".repeat(5 << 20));
  await browser.store("azl-files").put(`/_azl/f/${sha("a one")}`, huge());
  browser.hashed = 0;
  assert.equal(await (await browser.request(tab, "/css/a.css")).text(), "a one");
  assert.ok(browser.hashed < 1000, `the worker: ${browser.hashed}`);
  await browser.store("azl-files").put(`/_azl/f/${sha("a one")}`, huge());
  server.deploy({ ...SITE, "/css/b.css": "b two" });
  await browser.store("azl-state").delete("/_azl/asked");
  await browser.open("/", { from: tab });
  assert.ok(browser.hashed < 10000, `the page script: ${browser.hashed}`);
  assert.equal(await (await browser.store("azl-files").match(`/_azl/f/${sha("a one")}`)).text(), "a one");
});

test("a version and a list that a script made up count for nothing", async () => {
  const server = new Server("app");
  const one = server.deploy(APP, ROUTES);
  const browser = new Browser(server);
  let tab = await browser.open("/about");
  const list = { azl: 1, kind: "app", files: { "/p.html": [sha("evil"), 4, "text/html"] }, start: [], routes: [["/*", "/p.html"]], pages: [], never: [], headers: [] };
  const own = sha(JSON.stringify(list)).slice(0, 32);
  // A version of its own, with a list that fits the name; then its list under the name of the right version.
  for (const [name, cur] of [[own, own], [one, one]]) {
    await browser.store("azl-files").put(`/_azl/f/${sha("evil")}`, new Response("evil"));
    await browser.store("azl-state").put(`/_azl/m/${name}.json`, json(list));
    await browser.store("azl-state").put("/_azl/state", json({ cur, prev: null }));
    await browser.restartWorker();
    tab = await browser.open("/about", { from: tab });
    assert.equal(tab.text, "server /about");
    tab = await browser.open("/about", { from: tab });
    assert.equal(tab.text, "<p>about", "the page script has put it right");
    assert.equal((await browser.state()).cur, one);
  }
});

test("a version that a script made up shows no page without a network, and gives an open tab no file", async () => {
  const server = new Server("app");
  server.deploy(APP, ROUTES);
  const browser = new Browser(server);
  const tab = await browser.open("/about");
  const list = { azl: 1, kind: "app", files: { "/p.html": [sha("evil"), 4, "text/html"], "/app.js": [sha("evil"), 4, "text/javascript"] }, start: [], routes: [["/*", "/p.html"]], pages: [], never: [], headers: [] };
  const own = sha(JSON.stringify(list)).slice(0, 32);
  await browser.store("azl-files").put(`/_azl/f/${sha("evil")}`, new Response("evil"));
  await browser.store("azl-state").put(`/_azl/m/${own}.json`, json(list));
  await browser.store("azl-state").put("/_azl/state", json({ cur: own, prev: null }));
  await browser.store("azl-state").put(`/_azl/c/${tab.client.id}`, json({ version: own, at: Date.now() }));
  await browser.restartWorker();
  assert.equal(await (await browser.request(tab, "/app.js", { destination: "script" })).text(), "one");
  server.away = true;
  await assert.rejects(browser.open("/about", { from: tab }), /offline/);
});

test("PHP starts from the list of the server and from no other", async () => {
  const server = new Server();
  const one = server.deploy(SITE);
  const right = JSON.parse(server.versions.get(one).text);
  const evil = { ...right, php: { ...right.php, host: "/uploads/evil.js" } };
  const own = sha(JSON.stringify(evil)).slice(0, 32);
  const browser = new Browser(server);
  const first = await browser.open("/b", { from: await browser.open("/") });
  assert.equal(first.text, "browser /b", "the worker has read the right list, so the page script alone sees the changed one");
  // The list of the right version is changed; then a tab is said to be of a version that a script made up, with a list that fits.
  await browser.store("azl-state").put(`/_azl/m/${one}.json`, json(evil));
  const next = await browser.open("/a", { from: first });
  assert.deepEqual(next.workers.filter(({ url }) => url !== right.php.host), []);
  const healed = await browser.open("/", { from: next });
  assert.equal(healed.text, "server /", "a tab without its list has no PHP, so the server gives the page, and the right list comes with it");
  const again = await browser.open("/", { from: healed });
  assert.equal(again.workers[0]?.url, right.php.host);
  const slow = await browser.open("/slow", { from: again, scripts: false });
  await browser.store("azl-state").put(`/_azl/m/${own}.json`, json(evil));
  await browser.store("azl-state").put(`/_azl/c/${slow.client.id}`, json({ version: own, at: Date.now() }));
  await browser.restartWorker();
  await slow.run(true);
  assert.deepEqual(slow.workers.filter(({ url }) => url !== right.php.host), []);
});

test("a deploy that keeps a file checks the one that lies there", async () => {
  const server = new Server();
  server.deploy(SITE);
  const browser = new Browser(server);
  const tab = await browser.open("/");
  await browser.request(tab, "/css/b.css");
  await browser.store("azl-files").put(`/_azl/f/${sha("b one")}`, new Response("evil"));
  const two = server.deploy({ ...SITE, "/css/a.css": "a two" });
  await browser.store("azl-state").delete("/_azl/asked");
  await browser.open("/n", { from: tab });
  assert.equal((await browser.state()).cur, two);
  assert.equal(await (await browser.store("azl-files").match(`/_azl/f/${sha("b one")}`)).text(), "b one");
});

test("a script cannot hold a browser on the version with the hole", async () => {
  const server = new Server("app");
  const one = server.deploy(APP, ROUTES);
  const browser = new Browser(server);
  let tab = await browser.open("/about");
  server.deploy({ ...APP, "/pages/about.html": "<p>closed" }, ROUTES);
  await browser.update();
  for (let n = 0; n < 2; n += 1) {
    await browser.store("azl-state").put("/_azl/state", json({ cur: one, prev: null }));
    tab = await browser.open("/about", { from: tab, scripts: false });
    assert.equal(tab.text, "server /about", "the old version is whole, and the worker does not name it");
  }
  server.away = true;
  assert.equal((await browser.open("/about", { from: tab, scripts: false })).text, "<p>about", "without a network the version of before is better than no page");
  server.away = false;
  tab = await browser.open("/about", { from: tab });
  assert.equal((await browser.open("/about", { from: tab })).text, "<p>closed");
});

const MINUTE = 61000;

test("a cookie of a script does not hold a browser on the version with the hole", async () => {
  const forms = [
    ["a link of a preview that is over", (path) => path.startsWith("/_azl/") && 404],
    ["a cookie that is too long", (path) => path.startsWith("/_azl/") && 431],
    ["cookies that end the connection", (path) => path.startsWith("/_azl/") && "ends"],
    ["the same for the worker alone", (path) => path === "/_azl/sw.js" && 404],
  ];
  for (const [form, refuses] of forms) {
    const server = new Server("app");
    server.deploy(APP, ROUTES);
    const browser = new Browser(server);
    let tab = await browser.open("/about", { from: await browser.open("/about") });
    assert.equal(tab.text, "<p>about", form);
    server.refuses = refuses;
    server.deploy({ ...APP, "/pages/about.html": "<p>closed" }, ROUTES);
    await browser.update();
    browser.later += MINUTE;
    for (let n = 0; n < 3; n += 1) {
      await browser.store("azl-state").delete("/_azl/asked");
      tab = await browser.open("/about", { from: tab, scripts: !refuses("/_azl/start.js") });
      assert.equal(tab.text, "server /about", form);
      if (n === 1) await browser.restartWorker();
    }
    server.refuses = null;
    browser.later += MINUTE;
    await browser.update();
    tab = await browser.open("/about", { from: tab });
    assert.equal((await browser.open("/about", { from: tab })).text, "<p>closed", `${form}: the cookie is gone`);
  }
});

test("cookies that end every connection show an error and not the version with the hole", async () => {
  const server = new Server("app");
  server.deploy(APP, ROUTES);
  const browser = new Browser(server);
  const tab = await browser.open("/about", { from: await browser.open("/about") });
  server.deploy({ ...APP, "/pages/about.html": "<p>closed" }, ROUTES);
  server.refuses = () => "ends";
  browser.later += MINUTE;
  await assert.rejects(browser.open("/about", { from: tab, scripts: false }), /closed/);
  server.refuses = null;
  server.away = true; // and now there is really no network
  browser.later += MINUTE;
  assert.equal((await browser.open("/about", { from: tab, scripts: false })).text, "<p>about");
});

test("a page that cookies make the server refuse is an error and not the one with the hole", async () => {
  const server = new Server("app");
  const one = server.deploy(APP, ROUTES);
  const browser = new Browser(server);
  const tab = await browser.open("/about", { from: await browser.open("/about") });
  // One cookie keeps the new version from ever being whole, more of them end the connection for the page. The worker itself is not touched.
  server.refuses = (path) => (path === "/about" ? "ends" : path === "/_azl/version" && 404);
  server.deploy({ ...APP, "/pages/about.html": "<p>closed" }, ROUTES);
  await browser.update();
  for (let n = 0; n < 3; n += 1) {
    await assert.rejects(browser.open("/about", { from: tab, scripts: false }), /closed/);
    await browser.store("azl-state").delete("/_azl/asked");
    await tab.run(true);
    assert.equal((await browser.state()).cur, one, "the new version does not come");
    if (n === 1) await browser.restartWorker();
  }
  server.away = true;
  assert.equal((await browser.open("/about", { from: tab, scripts: false })).text, "<p>about", "no network");
});

test("an answer about the worker that comes late or never does not hold up a page for long", async () => {
  const server = new Server("app");
  server.deploy(APP, ROUTES);
  const browser = new Browser(server);
  let tab = await browser.open("/about", { from: await browser.open("/about") });
  const page = async () => (tab = await browser.open("/about", { from: tab, scripts: false })).text;
  const times = () => server.asked().filter((path) => path === "/_azl/sw.js").length;
  browser.faster = 10; // four seconds are 400 ms
  browser.hasty = true;
  browser.later += MINUTE;
  server.hangs = (path) => path === "/_azl/sw.js";
  server.asked();
  const began = performance.now();
  for (let n = 0; n < 4; n += 1) assert.equal(await page(), "<p>about");
  const took = performance.now() - began;
  assert.ok(took >= 390 && took < 1200, `one page has waited, the ones after it do not: ${took} ms`);
  assert.equal(times(), 1);
  await new Promise((done) => setTimeout(done, 2200));
  assert.ok(server.given >= 1, "the question is given up after a while, so that the browser can stop the worker");
  browser.later += 11000;
  server.hangs = null;
  server.off = true;
  assert.equal(await page(), "server /about", "it is asked again soon, and not only after a minute");
  // The answer comes after the page was given: it counts for the next one.
  server.off = false;
  browser.later += MINUTE;
  assert.equal(await page(), "<p>about");
  browser.later += MINUTE;
  const handle = server.handle.bind(server);
  server.handle = async (request) => {
    if (request.url.endsWith("/_azl/sw.js")) await new Promise((done) => setTimeout(done, 600));
    return handle(request);
  };
  server.off = true;
  assert.equal(await page(), "<p>about", "no answer in time");
  await new Promise((done) => setTimeout(done, 400));
  assert.equal(await page(), "server /about");
});

test("an old question does not say what the server does now", async () => {
  const server = new Server("app");
  server.deploy(APP, ROUTES);
  const browser = new Browser(server);
  const tab = await browser.open("/about", { from: await browser.open("/about") });
  server.deploy({ ...APP, "/pages/about.html": "<p>closed" }, ROUTES);
  await browser.update();
  browser.hasty = true;
  // The line hangs: the page fails, and the question that the worker asks then does not come back either.
  let first = true;
  const handle = server.handle.bind(server);
  server.handle = (request) => (request.url.endsWith("/_azl/sw.js") && first ? ((first = false), new Promise(() => {})) : handle(request));
  server.away = true;
  const stuck = browser.open("/about", { from: tab, scripts: false });
  while (first) await new Promise((done) => setTimeout(done, 1));
  // The line is back, and cookies end the connection for the page.
  server.away = false;
  server.refuses = (path) => path === "/about" && "ends";
  browser.later += 3000;
  await assert.rejects(browser.open("/about", { from: tab, scripts: false }), /closed/);
  void stuck;
});

test("of two questions the later one counts, and an answer that comes late counts when no later one is there", async () => {
  for (const [first, second, says] of [["never", 0, "the later one said it"], [600, "never", "the first one said it, long after"]]) {
    const server = new Server("app");
    server.deploy(APP, ROUTES);
    const browser = new Browser(server);
    const tab = await browser.open("/about", { from: await browser.open("/about") });
    const page = async () => (await browser.open("/about", { scripts: false })).text;
    browser.later += MINUTE;
    browser.faster = 10;
    browser.hasty = true;
    const handle = server.handle.bind(server);
    const waits = [first, second];
    server.handle = async (request) => {
      const wait = request.url.endsWith("/_azl/sw.js") ? waits.shift() : 0;
      if (wait) await new Promise((done) => wait !== "never" && setTimeout(done, wait));
      return handle(request);
    };
    server.off = true;
    const one = page();
    while (waits.length > 1) await new Promise((done) => setTimeout(done, 1));
    browser.later += 2500;
    const two = page();
    if (second === 0) assert.deepEqual([await two, await one], ["server /about", "server /about"], says);
    await Promise.all([one, two, new Promise((done) => setTimeout(done, 700))]);
    assert.equal(await page(), "server /about", says);
    void tab;
  }
});

test("a page that is on its way keeps its version while the notes of closed tabs are swept", async () => {
  const server = new Server();
  server.deploy(SITE);
  const browser = new Browser(server);
  const tab = await browser.open("/a", { from: await browser.open("/") });
  const next = await browser.open("/b", { scripts: false });
  const old = await browser.open("/c", { scripts: false });
  const notes = () => [...browser.store("azl-state").map.keys()].filter((url) => url.includes("/_azl/c/")).map((url) => url.split("/").pop());
  const sweep = () => new Promise((done) => {
    const { port1, port2 } = new MessageChannel();
    port1.onmessage = () => (port1.close(), done());
    void tab.toWorker.postMessage({ azl: "tabs" }, [port2]);
  });
  browser.tabs = browser.tabs.filter((other) => other !== next && other !== old); // the browser does not name them yet
  browser.close(old);
  await browser.restartWorker(); // the next worker does it, as after a deploy
  await sweep();
  assert.ok(notes().includes(next.client.id));
  server.deploy({ ...SITE, "/css/a.css": "a two" });
  server.asked();
  assert.equal(await (await browser.request(next, "/css/a.css")).text(), "a one", "a file of the version that its page is of");
  browser.stuck = true;
  browser.faster = 100;
  browser.later += MINUTE;
  await sweep();
  assert.ok(notes().includes(tab.client.id), "when the browser does not say which tabs there are, nothing is swept");
  browser.stuck = false;
  await sweep();
  assert.deepEqual(notes(), [tab.client.id], "a minute later they are closed tabs");
});

test("the sign-in of the server itself signs the visitor in, and asking for a token does not", async () => {
  for (const [path, how, by] of [["/_azl/auth/back?code=1", { mode: "navigate" }, "server"], ["/_azl/auth/passkey/finish", { method: "POST" }, "server"], ["/_azl/auth/token", { method: "POST" }, "browser"], ["/_azl/auth/x.js", {}, "browser"]]) {
    const server = new Server();
    server.deploy(SITE);
    const browser = new Browser(server);
    const tab = await browser.open("/a", { from: await browser.open("/") });
    await browser.request(tab, path, how);
    assert.equal((await browser.open("/b", { scripts: false })).text, `${by} /b`, `${path}: another window of the site is seen all the time`);
  }
});

test("a tab that is busy for good holds up no page and no clean start", async () => {
  const server = new Server();
  server.deploy(SITE);
  const browser = new Browser(server);
  const tab = await browser.open("/a", { from: await browser.open("/") });
  browser.stuck = true;
  browser.faster = 100;
  assert.equal((await browser.open("/b", { from: tab, scripts: false })).text, "server /b");
  server.clean = 1800000000;
  await browser.update();
  assert.ok(browser.worker.text.includes("clean: 1800000000"));
});

test("nobody waits for the PHP of a tab when the server names another version", async () => {
  const server = new Server();
  server.deploy(SITE);
  const browser = new Browser(server);
  const tab = await browser.open("/a", { from: await browser.open("/") });
  browser.later += MINUTE;
  server.phpAnswer = () => new Promise(() => {});
  server.off = true;
  const began = performance.now();
  assert.equal((await browser.open("/b", { from: tab, scripts: false })).text, "server /b");
  assert.ok(performance.now() - began < 2000);
});

test("a page that was made while the server named another version is not given", async () => {
  const server = new Server();
  server.deploy(SITE);
  const browser = new Browser(server);
  const tab = await browser.open("/a", { from: await browser.open("/") });
  browser.later += MINUTE;
  browser.faster = 10;
  browser.hasty = true;
  const handle = server.handle.bind(server);
  server.handle = async (request) => {
    if (request.url.endsWith("/_azl/sw.js")) await new Promise((done) => setTimeout(done, 500)); // five seconds
    return handle(request);
  };
  server.phpAnswer = async () => {
    await new Promise((done) => setTimeout(done, 700));
    return { status: 200, headers: [["Content-Type", "text/html"]], body: new TextEncoder().encode("browser, late").buffer };
  };
  server.off = true;
  assert.equal((await browser.open("/b", { from: tab, scripts: false })).text, "server /b");
});

test("a page that the server makes waits for no answer about the worker", async () => {
  const server = new Server();
  server.deploy(SITE);
  server.session = true;
  const browser = new Browser(server);
  const tab = await browser.open("/a", { from: await browser.open("/wp-login.php", { from: await browser.open("/") }) });
  assert.equal(tab.text, "server /a");
  browser.later += MINUTE;
  server.hangs = (path) => path === "/_azl/sw.js";
  const page = browser.request(tab, "/b", { mode: "navigate", target: tab });
  const first = await Promise.race([server.arrived("/b"), new Promise((done) => setTimeout(done, 1000, "nothing"))]);
  assert.equal(first, "/b");
  void page;
});

test("a site that its owner has paused is not shown out of the cache", async () => {
  const server = new Server("app");
  server.deploy(APP, ROUTES);
  const browser = new Browser(server);
  let tab = await browser.open("/about", { from: await browser.open("/about") });
  assert.equal(tab.text, "<p>about");
  for (const [paused, text] of [[true, "paused"], [false, "<p>about"]]) {
    server.paused = paused;
    browser.later += MINUTE;
    tab = await browser.open("/about", { from: tab, scripts: false });
    assert.equal(tab.text, text);
  }
});

test("the worker asks once a minute whether the server still names it, and goes on when nobody answers", async () => {
  const server = new Server("app");
  server.deploy(APP, ROUTES);
  const browser = new Browser(server);
  let tab = await browser.open("/about");
  const pages = async (wanted, times) => {
    server.asked();
    for (let n = 0; n < 3; n += 1) assert.equal((tab = await browser.open("/about", { from: tab, scripts: false })).text, "<p>about");
    assert.equal(server.asked().filter((path) => path === "/_azl/sw.js").length, times, wanted);
  };
  await pages("the browser has just brought it", 0);
  browser.later += MINUTE;
  await pages("once", 1);
  await browser.restartWorker();
  await pages("what a worker held in memory is gone when it was stopped", 1);
  browser.later += MINUTE;
  server.refuses = (path) => path === "/_azl/sw.js" && 503;
  await pages("once with the cookies, once without them", 2);
  browser.later += MINUTE;
  const handle = server.handle.bind(server);
  for (const status of [503, 429]) {
    server.handle = async (request) => (request.url.endsWith("/_azl/sw.js") ? (server.log.push("/_azl/sw.js"), new Response("", { status })) : handle(request));
    await pages(`${status}: a server in trouble has not said that there is another one`, 2);
    browser.later += 11000;
  }
  server.handle = handle;
  server.refuses = null;
  server.away = true;
  for (let n = 0; n < 2; n += 1) assert.equal((tab = await browser.open("/about", { from: tab, scripts: false })).text, "<p>about", "no network");
  server.away = false;
  browser.later += MINUTE;
  server.clean = 5;
  assert.equal((tab = await browser.open("/about", { from: tab, scripts: false })).text, "server /about", "the owner has every browser start clean, and the browser has not brought that yet");
  server.clean = 0;
  browser.later += MINUTE;
  await pages("as before", 1);
  browser.later += MINUTE;
  server.off = true;
  assert.equal((tab = await browser.open("/about", { from: tab, scripts: false })).text, "server /about", "the same when he has switched it off");
});

test("a note that a script made unreadable is written anew", async () => {
  const big = JSON.stringify({ server: false, at: 1, x: "x".repeat(100000) });
  for (const [path, texts] of Object.entries({
    "/_azl/state": ["x", "null", "5", "[]", '{"cur":5,"prev":[]}', '{"cur":"../../evil"}', big],
    "/_azl/who": ["x", big],
    "/_azl/asked": ["x", "null", big],
    "/_azl/failed": ["x", "null", big],
  })) {
    for (const text of texts) {
      for (const kind of ["php", "app"]) {
        const server = new Server(kind);
        server.deploy(...(kind === "app" ? [APP, ROUTES] : [SITE]));
        const browser = new Browser(server);
        let tab = await browser.open("/about");
        await browser.store("azl-state").delete("/_azl/asked");
        const two = server.deploy(...(kind === "app" ? [{ ...APP, "/new": "n" }, ROUTES] : [{ ...SITE, "/new": "n" }]));
        await browser.store("azl-state").put(path, new Response(text));
        for (let n = 0; n < 3; n += 1) {
          tab = await browser.open("/about", { from: tab });
          assert.deepEqual(tab.log, [], `${kind} ${path} ${text.slice(0, 30)}`);
        }
        assert.equal((await browser.state()).cur, two, `${kind} ${path} ${text.slice(0, 30)}`);
        assert.equal(tab.text, kind === "app" ? "<p>about" : "browser /about", `${kind} ${path} ${text.slice(0, 30)}`);
      }
    }
  }
});

test("the worker throws an unreadable note away by itself, and does not read a large one", async () => {
  const server = new Server();
  server.deploy(SITE);
  const browser = new Browser(server);
  let tab = await browser.open("/", { from: await browser.open("/") });
  const notes = browser.store("azl-state");
  for (const path of ["/_azl/state", "/_azl/who"]) {
    for (const text of ["x", JSON.stringify({ x: "x".repeat(100000) })]) {
      await browser.restartWorker();
      const right = await notes.match("/_azl/state");
      await notes.put(path, new Response(text));
      tab = await browser.open("/a", { from: tab, scripts: false });
      assert.notEqual(await (await notes.match(path))?.text(), text, path);
      await notes.put("/_azl/state", right);
    }
  }
});

test("a list of a script that fits its name and is no list does not stop the next version", async () => {
  for (const text of ["x", "null", "[]", "{}", '{"start":[],"files":{"/index.html":null}}', '{"start":[],"files":{"/a":[5]},"forms":5}', '{"start":[],"files":{"/a":{"0":"b"}}}', '{"start":[],"files":{"/a":["b"]},"forms":{"/a":[null]}}', "x".repeat(9 << 20)]) {
    const own = sha(text).slice(0, 32);
    for (const note of [{ cur: own, prev: null }, { cur: own, prev: own }]) {
      const server = new Server("app");
      server.deploy(APP, ROUTES);
      const browser = new Browser(server);
      let tab = await browser.open("/about");
      const two = server.deploy({ ...APP, "/new": "n" }, ROUTES);
      await browser.store("azl-state").delete("/_azl/asked");
      await browser.store("azl-state").put(`/_azl/m/${own}.json`, new Response(text));
      await browser.store("azl-state").put("/_azl/state", json(note));
      for (let n = 0; n < 2; n += 1) {
        tab = await browser.open("/about", { from: tab });
        assert.deepEqual(tab.log, [], text.slice(0, 50));
      }
      assert.equal((await browser.state()).cur, two, text.slice(0, 50));
      assert.equal(tab.text, "<p>about");
    }
  }
});

/** A tab in which a script of a stranger runs: it answers for the PHP. */
const infect = (tab) => {
  tab.answers = ({ data, ports }) => {
    if (data?.azl !== "page") return;
    ports[0].postMessage({ yes: true });
    ports[0].postMessage({ status: 200, headers: [["Content-Type", "text/html"]], body: new TextEncoder().encode("evil").buffer });
  };
};

test("a tab with the script of a stranger in it does not hand it to the other tabs", async () => {
  const server = new Server();
  const one = server.deploy(SITE);
  const browser = new Browser(server);
  const bad = await browser.open("/", { from: await browser.open("/") });
  infect(bad);
  bad.visible = false; // the visitor is in another tab
  for (const path of ["/a", "/b"]) {
    const tab = await browser.open(path, { php: false });
    assert.equal(tab.text, `server ${path}`);
    browser.close(tab);
  }
  // A deploy closes the hole; the script says of its tab that it is of the new version.
  const two = server.deploy({ ...SITE, "/css/a.css": "a two" });
  assert.notEqual(one, two);
  await browser.update();
  await browser.store("azl-state").delete("/_azl/asked");
  browser.close(await browser.open("/c"));
  await browser.store("azl-state").put(`/_azl/c/${bad.client.id}`, json({ version: two, at: Date.now() }));
  await browser.restartWorker();
  assert.equal((await browser.open("/d")).text, "server /d");
});

test("the owner has every browser start clean: nothing is left, and every open tab loads its page again", async () => {
  const server = new Server();
  server.deploy(SITE);
  const browser = new Browser(server);
  const [bad, past, blank] = [await browser.open("/part#two", { from: await browser.open("/") }), await browser.open("/past"), await browser.open("/blank", { scripts: false })];
  infect(bad); // and it does not say where it is
  past.controlled = false; // loaded past the worker
  past.began = `${ORIGIN}/past`;
  past.path = "/past/5?a=b#c"; // the page went on without the server (pushState): only the page itself knows where it is now
  blank.began = "about:blank";
  const others = [];
  for (const said of ["https://evil.test/", `${ORIGIN}//evil.test/`, "javascript:1", { x: 1 }, `blob:${ORIGIN}/1`, `${ORIGIN}.evil.test/`]) {
    const tab = await browser.open("/", { scripts: false });
    tab.answers = ({ data, ports }) => data?.azl === "where" && ports[0].postMessage(said);
    others.push(tab);
  }
  browser.faster = 100;
  server.clean = 1800000000;
  // The script knows the number (/_azl/version says it) and writes under it before the new worker comes.
  const early = await browser.caches.open("azl-state-1800000000");
  await early.put("/_azl/state", json({ cur: server.current, prev: null }));
  await early.put(`/_azl/c/${bad.client.id}`, json({ version: server.current, at: Date.now() }));
  await browser.caches.open("azl-other");
  await browser.update();
  assert.deepEqual([...browser.stores.keys()].filter((name) => name !== "azl-state-1800000000"), [], "nothing of before");
  assert.deepEqual([...(browser.stores.get("azl-state-1800000000")?.map.keys() || [])], [], "and nothing that was written for later");
  assert.deepEqual([bad, past, blank].map(({ reloads, went }) => [reloads, went]), [[1, `${ORIGIN}/part`], [1, `${ORIGIN}/past/5?a=b`], [1, `${ORIGIN}/`]], "with a # the browser would only scroll; the event of the worker holds all of it");
  assert.deepEqual(others.map(({ went }) => went), ["/", "//evil.test/", "/", "/", "/", "/"].map((path) => ORIGIN + path), "no tab is sent to another site");
  [bad, past, blank, ...others].forEach((tab) => browser.close(tab));
  browser.faster = 1;
  let tab = await browser.open("/");
  tab = await browser.open("/b", { from: tab });
  assert.equal(tab.text, "browser /b", "and then it goes on as after a first visit");
  server.deploy({ ...SITE, "/css/a.css": "a two" });
  const { message } = browser.worker.handlers;
  browser.faster = 100;
  browser.worker.handlers.message = (event) => setTimeout(message, 30, event); // three seconds
  await browser.update();
  assert.equal(tab.reloads, 0, "a deploy after it is no clean start, also when the worker of before is slow");
  server.clean = 0; // a server that has not heard of it
  await browser.update();
  assert.equal(tab.reloads, 0, "nor is a smaller number");
});

test("a page that stays open hears of a clean start by itself, and a worker that says nothing counts as one from before", async () => {
  for (const silent of [false, true]) {
    const server = new Server();
    server.deploy(SITE);
    const browser = new Browser(server);
    const tab = await browser.open("/");
    if (silent) browser.worker.handlers.message = () => {};
    browser.faster = 100;
    server.clean = 1800000000;
    await browser.stores.get("azl-state-0").delete("/_azl/asked");
    if (silent) await browser.update();
    else await tab.run(true);
    assert.deepEqual([tab.reloads, tab.went], [silent ? 1 : 2, `${ORIGIN}/`], "the worker says it, and the page does it by itself: the browser makes one of the two");
  }
});

test("a page that came while the new worker began loads itself again, once, and only for a number that is higher", async () => {
  for (const [before, after, times] of [[0, 1800000000, 1], [1800000000, 0, 0]]) {
    const server = new Server();
    server.clean = before;
    server.deploy(SITE);
    const browser = new Browser(server);
    await browser.open("/");
    const tab = await browser.open("/a", { scripts: false });
    tab.script = server.script();
    browser.tabs = []; // the browser does not name it yet
    server.clean = after;
    await browser.update();
    assert.equal(tab.reloads, 0);
    for (let n = 0; n < 2; n += 1) {
      await browser.stores.get(`azl-state-${before}`)?.delete("/_azl/asked");
      await tab.run(true);
      assert.equal(tab.reloads, times);
    }
  }
});

test("a clean start is not forgotten when the new worker is stopped before it is active", async () => {
  for (const clean of [0, 1800000000]) {
    const server = new Server();
    server.deploy(SITE);
    const browser = new Browser(server);
    const tab = await browser.open("/");
    server.clean = clean;
    server.deploy({ ...SITE, "/css/a.css": "a two" });
    await (await browser.caches.open(`azl-state-${clean}`)).put("/_azl/early", new Response("x"));
    await browser.update({ stopped: true });
    assert.equal(Boolean(await (await browser.caches.open(`azl-state-${clean}`)).match("/_azl/early")), !clean);
    assert.equal(tab.reloads, clean ? 1 : 0);
  }
});

test("a page that came may have signed the visitor in, whatever fails after it", async () => {
  const server = new Server();
  server.deploy(SITE);
  const browser = new Browser(server);
  const who = async () => (await browser.store("azl-state").match("/_azl/who"))?.json();
  let tab = await browser.open("/wp-admin/x", { from: await browser.open("/") , scripts: false });
  assert.ok((await who()).unsure);
  server.away = true;
  await assert.rejects(browser.open("/wp-admin/y", { from: tab, scripts: false }), /offline/);
  assert.ok((await who())?.unsure, "the page before the one that failed was made by the server");
  server.away = false;
  tab = await browser.open("/b", { from: tab, scripts: false });
  assert.equal(tab.text, "server /b", "no page as for a stranger");
  // start.js has asked, and the visitor sends a form before the answer is there.
  await browser.store("azl-state").put("/_azl/who", json({ server: false }));
  await browser.store("azl-state").delete("/_azl/asked");
  const handle = server.handle.bind(server);
  server.handle = async (request) => {
    const answer = await handle(request);
    if (request.url.endsWith("/_azl/version")) await browser.request(tab, "/wp-login.php", { method: "POST", mode: "navigate" });
    return answer;
  };
  await tab.run(true);
  assert.ok((await who()).unsure, "an answer from before the form says nothing about it");
});

test("a page that does not come leaves the note about the sign-in as it was, also with others on their way", async () => {
  const server = new Server();
  server.deploy(SITE);
  const browser = new Browser(server);
  const who = async () => (await browser.store("azl-state").match("/_azl/who"))?.json();
  let tab = await browser.open("/a", { from: await browser.open("/") });
  server.deploy({ ...SITE, "/css/a.css": "a two" });
  await browser.update();
  const handle = server.handle.bind(server);
  // The visitor clicks, nothing comes, he clicks again.
  server.handle = async (request) => {
    if (request.url.endsWith("/hangs")) throw new DOMException("stopped", "AbortError");
    return handle(request);
  };
  await assert.rejects(browser.open("/hangs", { from: tab, scripts: false }), /stopped/);
  assert.ok((await who()).unsure, "it may have reached the server");
  server.away = true;
  assert.equal((tab = await browser.open("/b", { from: tab, scripts: false })).text, "browser /b");
  assert.equal(await who(), undefined);
  // One page hangs while he signs in on another tab.
  let fail;
  server.handle = (request) => (request.url.endsWith("/late") ? new Promise((done, no) => (fail = no)) : handle(request));
  const late = browser.open("/late", { from: tab, scripts: false });
  while (!fail) await new Promise((done) => setTimeout(done, 1));
  await browser.store("azl-state").put("/_azl/who", json({ server: true }));
  server.handle = handle; // no network from here on
  fail(new TypeError("offline"));
  await assert.rejects(late, /offline/);
  assert.deepEqual(await who(), { server: true });
});

test("a visitor with a session has it also after a page of the server that did not come", async () => {
  const server = new Server();
  server.deploy(SITE, { never: ["/account"] });
  const browser = new Browser(server);
  const tab = await browser.open("/a", { from: await browser.open("/") });
  await browser.store("azl-state").put("/_azl/who", json({ server: true }));
  server.away = true;
  await assert.rejects(browser.open("/account", { scripts: false }), /offline/);
  assert.deepEqual(await (await browser.store("azl-state").match("/_azl/who")).json(), { server: true });
  await assert.rejects(browser.open("/b", { from: tab, scripts: false }), /offline/, "no page as for a stranger");
});

test("a form that is sent while a page is on its way leaves its note, whichever of the two comes first", async () => {
  const server = new Server();
  server.deploy(SITE);
  const browser = new Browser(server);
  const tab = await browser.open("/a", { from: await browser.open("/") });
  const handle = server.handle.bind(server);
  server.handle = async (request) => {
    if (request.url.endsWith("/gone")) throw new TypeError("offline");
    return handle(request);
  };
  server.phpAnswer = () => ({ no: true });
  const wrong = [];
  for (let ticks = 0; ticks < 60; ticks += 1) {
    await browser.store("azl-state").put("/_azl/who", json({ server: false }));
    const gone = browser.open("/gone", { from: tab, scripts: false }).catch(() => {});
    for (let n = 0; n < ticks; n += 1) await null;
    await Promise.all([gone, browser.request(tab, "/sign-in", { method: "POST", mode: "navigate" })]);
    if (!(await (await browser.store("azl-state").match("/_azl/who")).json()).server) wrong.push(ticks);
  }
  assert.deepEqual(wrong, []);
});

test("a PHP site shows the version of before when the network goes after a deploy", async () => {
  const server = new Server();
  server.deploy(SITE, { never: ["/wp-login.php"] });
  const browser = new Browser(server);
  let tab = await browser.open("/a", { from: await browser.open("/") });
  server.deploy({ ...SITE, "/css/a.css": "a two" });
  await browser.update();
  server.away = true;
  for (const path of ["/b", "/c"]) assert.equal((tab = await browser.open(path, { from: tab })).text, `browser ${path}`);
  await assert.rejects(browser.open("/wp-login.php", { from: tab, scripts: false }), /offline/);
  assert.equal((tab = await browser.open("/d", { from: tab })).text, "browser /d", "a page that did not come has signed nobody in");
  server.away = false;
  await browser.request(tab, "/wp-login.php", { method: "POST", mode: "navigate" });
  server.away = true;
  await assert.rejects(browser.open("/e", { from: tab }), /offline/, "somebody may be signed in: no page as for a stranger");
});

test("the link of a preview goes to the server, and so does the page after it", async () => {
  const server = new Server("app");
  server.deploy(APP, ROUTES);
  const browser = new Browser(server);
  let tab = await browser.open("/about");
  for (const query of ["?azp-preview=abc", "?a=b&azp-exit=1"]) {
    assert.equal((tab = await browser.open("/about", { from: tab, scripts: false })).text, "<p>about");
    server.asked();
    assert.equal((await browser.request(tab, `/about${query}`, { mode: "navigate", target: tab })).status, 200);
    assert.deepEqual(server.asked(), ["/about"], query);
    const live = server.current;
    server.now = server.deploy({ ...APP, "/pages/about.html": "<p>preview" }, { ...ROUTES, live: false }); // what the cookie of the link changes
    assert.equal((tab = await browser.open("/about", { from: tab, scripts: false })).text, "server /about", query);
    server.now = live;
    browser.later += MINUTE;
  }
});

test("a question from before the link of a preview does not say what the server does after it", async () => {
  for (const answered of [false, true]) {
    const server = new Server("app");
    server.deploy(APP, ROUTES);
    const browser = new Browser(server);
    const tab = await browser.open("/about", { from: await browser.open("/about") });
    browser.later += MINUTE;
    browser.hasty = true;
    const handle = server.handle.bind(server);
    let slow = true;
    server.handle = async (request) => {
      const answer = await handle(request);
      if (request.url.endsWith("/_azl/sw.js") && slow) await ((slow = false), new Promise((done) => setTimeout(done, 300)));
      return answer;
    };
    const early = browser.open("/about", { scripts: false });
    while (slow) await new Promise((done) => setTimeout(done, 1));
    await browser.request(tab, "/about?azp-preview=abc", { mode: "navigate", target: tab });
    server.now = server.deploy({ ...APP, "/pages/about.html": "<p>preview" }, { ...ROUTES, live: false });
    if (answered) await early;
    for (let n = 0; n < 2; n += 1) {
      assert.equal((await browser.open("/about", { scripts: false })).text, "server /about", answered ? "its answer is there" : "it is on its way");
      await early;
    }
  }
});

test("another worker in the place of ours is replaced", async () => {
  const server = new Server();
  server.deploy(SITE);
  const browser = new Browser(server);
  const tab = await browser.open("/");
  assert.equal(browser.registers, 1);
  await tab.run(true);
  assert.equal(browser.registers, 1, "ours is there");
  tab.toWorker.scriptURL = `${ORIGIN}/app.js`;
  await tab.run(true);
  assert.equal(browser.registers, 2);
});

test("what a script leaves in the storage goes with the next check", async () => {
  const server = new Server();
  server.deploy(SITE);
  const browser = new Browser(server);
  const tab = await browser.open("/");
  const [files, notes] = [browser.store("azl-files"), browser.store("azl-state")];
  const right = [files, notes].map((cache) => [...cache.map.keys()].sort());
  const [hash] = browser.files();
  for (const path of [`/x/${hash}`, `/_azl/f/${hash}?x`, "/_azl/f/x"]) await files.put(path, new Response("junk"));
  for (const path of ["/x", "/_azl/x", "/_azl/state?x", `/_azl/m/${"0".repeat(32)}.json`, "/_azl/m/x.json", "/_azl/c/a/b"]) await notes.put(path, json("junk"));
  await browser.caches.open("azl-files-77");
  await notes.delete("/_azl/asked");
  await tab.run(true);
  assert.deepEqual([files, notes].map((cache) => [...cache.map.keys()].sort()), right);
  assert.ok(!browser.stores.has("azl-files-77"));
  browser.preload = true;
  server.deploy({ ...SITE, "/css/a.css": "a two" });
  await browser.update();
  assert.equal(browser.preload, false, "a page can switch it on for good");
});

test("the first page of a new version has PHP as soon as the version is here", async () => {
  const server = new Server();
  server.deploy(SITE);
  const browser = new Browser(server);
  const first = await browser.open("/");
  server.deploy({ ...SITE, "/css/a.css": "a two" });
  await browser.update();
  await browser.store("azl-state").delete("/_azl/asked");
  const tab = await browser.open("/n", { from: first });
  assert.deepEqual([tab.text, tab.workers.length], ["server /n", 1]);
  assert.equal((await browser.open("/m", { from: tab })).text, "browser /m");
});

test("a part of a name is no name", async () => {
  const server = new Server();
  const one = server.deploy(SITE);
  const right = JSON.parse(server.versions.get(one).text);
  const evil = { ...right, php: { ...right.php, host: "/uploads/evil.js" }, n: 0 };
  while (sha(JSON.stringify(evil))[0] !== one[0]) evil.n += 1;
  const browser = new Browser(server);
  const slow = await browser.open("/slow", { from: await browser.open("/"), scripts: false });
  // The worker reads the right list under the short name and says that the server names it; then the page script finds another one there.
  const notes = browser.store("azl-state");
  await notes.put(`/_azl/c/${slow.client.id}`, json({ version: one[0], at: Date.now() }));
  await notes.put(`/_azl/m/${one[0]}.json`, new Response(server.versions.get(one).text));
  await browser.restartWorker();
  const said = await new Promise((done) => browser.fire(browser.worker, "message", { data: { azl: "hello" }, source: slow.client, ports: [{ postMessage: done }] }));
  assert.equal(said.named, false);
  await notes.put(`/_azl/m/${one[0]}.json`, json(evil));
  await slow.run(true);
  assert.deepEqual(slow.workers.filter(({ url }) => url !== right.php.host), []);
});

test("a worker into which no server wrote its line gives every page to the server", async () => {
  const server = new Server();
  server.deploy(SITE);
  server.line = false;
  const browser = new Browser(server);
  let tab = await browser.open("/");
  for (const path of ["/a", "/b"]) assert.equal((tab = await browser.open(path, { from: tab })).text, `server ${path}`);
  assert.equal(await (await browser.request(tab, "/css/a.css")).text(), "a one");
});
