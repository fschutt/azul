// node --test libs/php-client/web/test/
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { after, test } from "node:test";
import vm from "node:vm";

import { Browser, closePorts, ORIGIN, Server, sha } from "./browser.mjs";

after(closePorts);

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

test("a second visit loads no byte of the runtime", async () => {
  const server = new Server();
  server.deploy(SITE);
  const browser = new Browser(server);
  browser.close(await browser.open("/"));
  await browser.restartWorker();
  server.asked();
  const tab = await browser.open("/");
  assert.equal(tab.text, "server /", "no tab is open that could run it: the finished page");
  assert.deepEqual(server.asked().filter((path) => path !== "/" && path !== "/_azl/sw.js"), []);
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
  browser.full = true;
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
  const tab = await browser.open("/");
  // The worker answers every page with nothing, and start.js never runs again.
  browser.worker.handlers.fetch = (event) => event.respondWith(Promise.resolve(new Response("", { status: 200 })));
  assert.equal((await browser.open("/x", { scripts: false })).text, "");
  server.off = true;
  await browser.update(); // what a browser does after a navigation, past the worker
  assert.equal(browser.worker, null);
  assert.deepEqual([...browser.stores.keys()], []);
  assert.equal(tab.reloads, 1, "the open tabs load the page of the server");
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
  assert.deepEqual(await (await browser.store("azl-state").match(`/_azl/c/${slow.client.id}`)).json(), one);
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
  assert.ok(readFileSync(new URL("../sw.js", import.meta.url)).length < 17000);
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
    for (const [planted, asks] of [[new Response("evil"), [path]], [new Response(text, { status: 203, headers: { "Content-Type": "text/html", Refresh: "0;url=/evil" } }), []]]) {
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
  await browser.store("azl-state").put(`/_azl/c/${tab.client.id}`, json(own));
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
  await browser.store("azl-state").put(`/_azl/c/${slow.client.id}`, json(own));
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

test("the owner has every browser start clean", async () => {
  const server = new Server();
  server.deploy(SITE);
  const browser = new Browser(server);
  let tab = await browser.open("/");
  server.clean = 1800000000;
  await browser.stores.get("azl-state-0").delete("/_azl/asked");
  await tab.run(true);
  assert.equal(tab.reloads, 1, "a page that was open is loaded again");
  await browser.stores.get("azl-state-0").delete("/_azl/asked");
  await tab.run(true);
  assert.equal(tab.reloads, 1, "once");
  tab = await browser.open("/", { from: tab });
  assert.deepEqual([...browser.stores.keys()].sort(), ["azl-files-1800000000", "azl-state-1800000000"], "nothing of before is left");
  assert.equal((await browser.open("/b", { from: tab })).text, "browser /b");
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
