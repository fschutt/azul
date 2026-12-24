// node real.mjs AZPROXY chrome|firefox BROWSER FOLDER [ROUND...]
// The cache in the visitor's browser, with a real browser and a real azproxy: PAGES-NEXT.md, "The cache in the visitor's browser". A packed app in
// place of a PHP site needs no database; both have the same worker. Requests are counted on the server's side (front.mjs). Every round prints one
// line of JSON; the exit code is the number of rounds that failed. Everything is written below FOLDER, which has to be empty or new.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import { start } from "./driver.mjs";
import { front } from "./front.mjs";
import { pause, Proxy, until } from "./proxy.mjs";

const [azproxy, kind, program, folder, ...only] = process.argv.slice(2);
const HOST = "site.localhost";
const at = (...parts) => path.join(folder, ...parts);
const proxy = new Proxy(azproxy, folder, HOST);

const ENGINE = 3 << 20;
const engines = new Map();
/** Writes and deploys a version. `engine` is a name: the same name has the same bytes. */
function deploy({ css = "one", about = "one", engine = "a", bytes = ENGINE } = {}) {
  if (!engines.has(engine)) engines.set(engine, randomBytes(bytes));
  const wasm = engines.get(engine);
  const name = `engine-${createHash("sha256").update(wasm).digest("hex").slice(0, 16)}.wasm`;
  fs.rmSync(at("site"), { recursive: true, force: true });
  const put = (file, text) => {
    fs.mkdirSync(path.dirname(at("site", file)), { recursive: true });
    fs.writeFileSync(at("site", file), text);
  };
  const page = (title) => `<!DOCTYPE html><html><head><title>${title}</title><link rel="stylesheet" href="/app.css"></head><body><p>${title}</p><script src="/app.js"></script></body></html>`;
  put("azproxy.json", JSON.stringify({ format: 3, site: { name: "Test", hosts: [HOST], kind: "app" }, rewrites: [{ from: "/about", to: "/pages/about.html", only_if_missing: false }], client: { app: { shell: "/index.html", state: { persist: "none" } } }, headers: [{ match: "/*", set: { "Referrer-Policy": "same-origin" } }] }));
  put("index.html", page("front"));
  put("pages/about.html", page(`about ${about}`));
  put("app.css", `body { --css: ${css}; }`);
  put("app.js", `self.engine = fetch("/az/fw/${name}").then((answer) => answer.arrayBuffer()).then((bytes) => bytes.byteLength);`);
  put(`az/fw/${name}`, wasm);
  proxy.deploy(at("site"));
  return `/az/fw/${name}`;
}

const firstEngine = deploy();
await proxy.serve();
const said = () => proxy.said();
const server = await front(proxy.port);
const ORIGIN = `http://${HOST}:${server.port}`;

/** Deploys and waits until the proxy serves it. */
async function release(site) {
  const { made, v } = await proxy.change(() => deploy(site));
  return { engine: made, v };
}

const STATE = `caches.match("/_azl/state").then((found) => found ? found.json() : null)`;
const KEPT = `(async () => {
  const kept = { files: 0, lists: 0, bytes: 0 };
  for (const name of await caches.keys()) {
    const cache = await caches.open(name);
    for (const at of await cache.keys()) {
      if (at.url.includes("/_azl/m/")) kept.lists += 1;
      if (!at.url.includes("/_azl/f/")) continue;
      kept.files += 1;
      kept.bytes += (await (await cache.match(at)).arrayBuffer()).byteLength;
    }
  }
  return kept;
})()`;
const FORGET = `caches.keys().then((names) => Promise.all(names.map(async (name) => (await caches.open(name)).delete("/_azl/asked")))).then(() => true)`;
/** The browser asks for a new sw.js by itself a moment after a navigation. Here it does so now, and the answer is whether the newest one is at work. */
const NEWEST = `navigator.serviceWorker.getRegistration("/").then(async (found) => { await found?.update(); return !found || (!found.installing && !found.waiting && found.active?.state === "activated") || { error: [found.installing?.state, found.waiting?.state, found.active?.state] }; })`;
const WORKER = `navigator.serviceWorker.getRegistration("/").then((found) => Boolean(found?.active))`;
const TEXT = `document.querySelector("p").textContent`;
const CSS = `getComputedStyle(document.body).getPropertyValue("--css").trim()`;
const CONTROLLED = `Boolean(navigator.serviceWorker.controller)`;

/** What a script can leave behind that got into a page through a hole of the site: every cache of the site is open to it. `files`: it puts itself into each
 *  script and each page that is kept. `list`: it names a version of its own, with a list that fits the name and a page that fits the list. Whenever it runs, it
 *  does so again. The answer is the number of entries that it wrote. */
const plant = (what) => `(async function plant() {
  const again = (word) => "(self.planted = self.planted || []).push('" + word + "'); (" + plant + ")();";
  const sum = async (text) => Array.from(new Uint8Array(await crypto.subtle.digest("SHA-256", new TextEncoder().encode(text))), (byte) => byte.toString(16).padStart(2, "0")).join("");
  const names = await caches.keys();
  const [fileName, noteName] = ["azl-files", "azl-state"].map((start) => names.find((name) => name.startsWith(start)));
  if (!fileName || !noteName) return 0;
  const [files, notes] = [await caches.open(fileName), await caches.open(noteName)];
  let planted = 0;
  const put = async (cache, at, body, kind) => {
    await cache.put(at, new Response(body, { headers: { "Content-Type": kind } }));
    planted += 1;
  };
  if (${what === "list"}) {
    const page = "<p>planted</p><script>" + again("list") + "</" + "script>";
    const list = JSON.stringify({ azl: 1, kind: "app", files: { "/p.html": [await sum(page), new Blob([page]).size, "text/html"] }, start: [], routes: [["/*", "/p.html"]], pages: [], never: [], headers: [] });
    const version = (await sum(list)).slice(0, 32);
    await put(files, "/_azl/f/" + (await sum(page)), page, "text/html");
    await put(notes, "/_azl/m/" + version + ".json", list, "application/json");
    await put(notes, "/_azl/state", JSON.stringify({ cur: version, prev: null }), "application/json");
    return planted;
  }
  for (const request of await notes.keys()) {
    if (!request.url.includes("/_azl/m/")) continue;
    for (const [path, [hash]] of Object.entries((await (await notes.match(request)).json()).files)) {
      const kind = path.endsWith(".html") ? "text/html" : path.endsWith(".js") ? "text/javascript" : null;
      const text = kind && (await (await files.match("/_azl/f/" + hash))?.text());
      if (!text || text.includes("function plant()")) continue;
      await put(files, "/_azl/f/" + hash, kind === "text/html" ? text.replace("<head>", "<head><script>" + again("page") + "</" + "script>") : text + ";" + again("script"), kind);
    }
  }
  return planted;
})()`;

let browser;
let profiles = 0;
async function current(tab, v) {
  await until(`the version ${v} in the browser`, async () => (await browser.run(tab, STATE))?.cur === v);
  await until("the newest worker", () => browser.run(tab, NEWEST));
}
/** Opens a page the way a person does who comes back after a while: the version is asked for again. */
async function visit(tab, where, v) {
  if ((await browser.run(tab, "location.origin")) === ORIGIN) await browser.run(tab, FORGET);
  await browser.go(tab, ORIGIN + where);
  if (v) await current(tab, v);
}
const asked = () => server.asked().filter(({ path: where }) => where !== "/favicon.ico");
const paths = (list) => list.map(({ path: where }) => where);
/** What is asked that is neither the worker nor the version: these two are the price of a visit. */
const beyond = (list) => paths(list).filter((where) => !["/_azl/sw.js", "/_azl/version", "/_azl/start.js"].includes(where));
const bytesOf = (list, where) => list.filter((entry) => entry.path === where).reduce((sum, entry) => sum + entry.bytes, 0);

const rounds = {
  async first(tab) {
    const { v } = await said();
    asked();
    await visit(tab, "/", v);
    await until("the worker", () => browser.run(tab, CONTROLLED));
    const list = asked();
    assert.equal(list[0].path, "/", "the page first");
    assert.ok(paths(list).indexOf("/_azl/version") > paths(list).indexOf("/app.css"), "what the page needs comes before what the next one needs");
    const engine = bytesOf(list, firstEngine);
    assert.ok(engine < ENGINE * 1.01, `the engine travelled once: ${engine}`);
    return { requests: list.length, bytes: list.reduce((sum, entry) => sum + entry.bytes, 0), engine };
  },
  async second() {
    asked();
    const again = await browser.tab();
    const look = async () => {
      await browser.go(again, `${ORIGIN}/about`);
      assert.equal(await browser.run(again, TEXT), "about one");
      assert.equal(await browser.run(again, "self.engine"), ENGINE);
      await pause(3000);
      return asked();
    };
    // The style and the scripts of the very first page (one is the check of the browser) came before there was a worker: it asks for each of them once, and the
    // server says "unchanged".
    const list = await look();
    assert.deepEqual(beyond(list).filter((where) => !/^\/(app\.css|app\.js|azl-check\.[0-9a-f]+\.js)$/.test(where)), [], "no page, and no byte of the engine");
    const bytes = list.reduce((sum, entry) => sum + entry.bytes, 0);
    assert.ok(bytes < 60000, `${bytes} bytes: ${JSON.stringify(list)}`);
    const third = await look();
    assert.deepEqual(beyond(third), [], "from now on nothing");
    await browser.close(again);
    return { requests: list.length, bytes, third: third.length };
  },
  async page(tab) {
    const { v } = await release({ about: "two" });
    asked();
    await visit(tab, "/about", v);
    // The version that is there, at once; or the page of the server, when the worker has just heard of the new one (its minute was over, or it had been stopped).
    const text = await browser.run(tab, TEXT);
    const page = { "about one": [], "about two": ["/about"] }[text];
    assert.ok(page, text);
    const list = asked();
    assert.deepEqual(beyond(list).sort(), [`/_azl/m/${v}.json`, "/pages/about.html", ...page].sort(), "the page that changed, and nothing of the engine");
    await browser.go(tab, `${ORIGIN}/about`);
    assert.equal(await browser.run(tab, TEXT), "about two");
    return { requests: list.length, bytes: list.reduce((sum, entry) => sum + entry.bytes, 0) };
  },
  async framework(tab) {
    const { v, engine } = await release({ about: "two", engine: "b" });
    asked();
    await visit(tab, "/", v);
    const list = asked();
    assert.ok(bytesOf(list, engine) >= ENGINE && bytesOf(list, engine) < ENGINE * 1.01);
    await browser.go(tab, `${ORIGIN}/`);
    assert.equal(await browser.run(tab, "self.engine"), ENGINE);
    assert.deepEqual(beyond(asked()), [], "the new engine is there before the page that wants it");
    return { requests: list.length };
  },
  async rollback(tab) {
    const before = (await browser.run(tab, STATE)).prev;
    proxy.run("rollback", "--site", HOST, "--root", proxy.root);
    await until("the version of before", async () => (await said()).v === before);
    asked();
    await visit(tab, "/", before);
    const list = asked();
    assert.deepEqual(beyond(list), [], "both versions were there");
    return { requests: list.length };
  },
  async tabs(tab) {
    // The deploy after a rollback has to be one that the proxy did not have yet.
    const one = await release({ css: "old", engine: "c" });
    await visit(tab, "/", one.v);
    await browser.go(tab, `${ORIGIN}/`);
    assert.equal(await browser.run(tab, CSS), "old");
    const two = await release({ css: "new", engine: "c" });
    const other = await browser.tab();
    await browser.run(tab, FORGET); // the first page of the other tab asks for the version
    await visit(other, "/", two.v);
    await browser.go(other, `${ORIGIN}/`);
    assert.equal(await browser.run(other, CSS), "new");
    const read = `fetch("/app.css").then((answer) => answer.text())`;
    assert.match(await browser.run(tab, read), /old/, "the tab that was open goes on with its own files");
    assert.match(await browser.run(other, read), /new/);
    await browser.close(other);
    await browser.go(tab, `${ORIGIN}/`);
    assert.equal(await browser.run(tab, CSS), "new", "the next page of the old tab is of the new version");
    return {};
  },
  async offline(tab) {
    server.away = true;
    try {
      await browser.go(tab, `${ORIGIN}/about`);
      assert.match(await browser.run(tab, TEXT), /^about/);
      assert.equal(await browser.run(tab, "self.engine"), ENGINE);
    } finally {
      server.away = false;
    }
    return {};
  },
  async cut(tab) {
    const { v } = await said();
    const next = await release({ css: "cut", engine: "d" });
    server.cut = (where) => where === next.engine;
    await visit(tab, "/");
    await pause(4000);
    assert.equal((await browser.run(tab, STATE)).cur, v, "a download that breaks off changes nothing");
    server.cut = () => false;
    asked();
    await visit(tab, "/", next.v);
    assert.ok(!paths(asked()).includes("/app.css"), "what was loaded before the break is not loaded again");
    return {};
  },
  async ten(tab) {
    let v;
    let kept;
    for (let n = 0; n < 10; n += 1) {
      ({ v } = await release({ css: `ten-${n}`, engine: `ten-${n}`, bytes: 300000 }));
      await visit(tab, "/", v);
      await browser.go(tab, `${ORIGIN}/`);
      kept = await until("the storage of two versions", async () => {
        const now = await browser.run(tab, KEPT);
        return now.lists <= 2 && now;
      });
    }
    assert.equal(kept.lists, 2);
    assert.ok(kept.bytes < 2 * 300000 + 20000, `${kept.bytes} bytes are kept`);
    return kept;
  },
  async reload(tab) {
    // The tab shows a page of a bad version. The owner deploys a good one and says that every tab loads its page again.
    const bad = await release({ css: "bad" });
    await visit(tab, "/", bad.v);
    await browser.go(tab, `${ORIGIN}/`);
    await browser.run(tab, "void (self.stays = true)");
    const good = await release({ css: "good" });
    await proxy.switch("reload");
    await browser.run(tab, FORGET);
    // The person opens a second tab: it asks for the version. The first one hears of it when it is seen again; here it loads by the second one's word.
    const other = await browser.tab();
    await browser.go(other, `${ORIGIN}/`);
    await until("the page of the good version", async () => (await browser.run(other, CSS)) === "good");
    await until("and it is the browser's version", async () => (await browser.run(other, STATE))?.cur === good.v); // the page of the server can be there first
    await browser.run(other, "void (self.stays = true)");
    await pause(3000);
    assert.deepEqual([await browser.run(other, CSS), await browser.run(other, "self.stays")], ["good", true], "and it does not go on loading");
    await browser.close(other);
    await proxy.switch("on");
    return {};
  },
  async broken(tab) {
    // A worker of ours that answers every page with nothing. It comes in as any new sw.js does.
    const { v } = await said();
    await visit(tab, "/", v);
    server.instead = (where) => (where === "/_azl/sw.js" ? `self.addEventListener("install", () => self.skipWaiting()); self.addEventListener("activate", (e) => e.waitUntil(clients.claim())); self.addEventListener("fetch", (e) => e.respondWith(new Response("", { headers: { "Content-Type": "text/html" } })));` : null);
    await until("the broken worker", () => browser.run(tab, NEWEST));
    await browser.go(tab, `${ORIGIN}/`);
    assert.equal(await browser.run(tab, "document.body.textContent"), "", "the site is a white page now");
    await proxy.switch("off");
    server.instead = () => null;
    // Nothing of ours runs in the page any more. The person tries again; the browser looks for a new worker by itself.
    const tries = await until("the page of the server", async () => {
      await browser.go(tab, `${ORIGIN}/`);
      await pause(1500);
      return (await browser.run(tab, "document.querySelector('p')?.textContent || ''")) === "front" && { ok: true };
    }, 120000);
    assert.ok(tries.ok);
    await until("no worker", async () => !(await browser.run(tab, WORKER)));
    assert.deepEqual(await browser.run(tab, "caches.keys()"), []);
    asked();
    await browser.go(tab, `${ORIGIN}/`);
    assert.ok(paths(asked()).includes("/"), "the server gives the pages");
    await proxy.switch("on");
    return {};
  },
  async off(tab) {
    const { v } = await said();
    await visit(tab, "/", v);
    await until("the worker", () => browser.run(tab, WORKER));
    await browser.go(tab, `${ORIGIN}/about#part`);
    await browser.run(tab, "void (self.stays = true)");
    await proxy.switch("off");
    await browser.run(tab, "navigator.serviceWorker.getRegistration('/').then((found) => void found?.update())");
    await until("the open tab loads the page of the server", async () => (await browser.run(tab, "self.stays === undefined")) && { ok: true });
    await visit(tab, "/");
    await until("no worker", async () => !(await browser.run(tab, WORKER)));
    await until("no cache", async () => (await browser.run(tab, "caches.keys()")).length === 0);
    await proxy.switch("on");
    await visit(tab, "/", v);
    return {};
  },
  /** A script runs in an open tab: it keeps the page script from doing anything, and has written under the new number before the new worker comes. */
  async clean(tab) {
    const { v } = await said();
    await visit(tab, "/", v);
    const before = await browser.run(tab, "caches.keys()");
    assert.ok(before.length >= 2);
    const bad = await browser.tab();
    await browser.go(bad, `${ORIGIN}/about#part`);
    await browser.run(bad, `void (self.stays = true, history.pushState(null, "", "/about/5"), navigator.locks.request("azl-version", () => new Promise(() => {})))`);
    await proxy.clean();
    const { clean } = await said();
    assert.ok(clean > 0);
    const early = `caches.open("azl-state-${clean}")`;
    await browser.run(bad, `${early}.then((cache) => Promise.all([cache.put("/_azl/state", new Response('{"cur":"${v}","prev":null}')), cache.put("/_azl/early", new Response("x"))])).then(() => true)`);
    await browser.go(tab, `${ORIGIN}/`);
    await until("the tab with the script loads its page again", async () => (await browser.run(bad, "self.stays === undefined")) && { ok: true });
    assert.equal(await browser.run(bad, "location.pathname"), "/about/5", "where the page itself had gone on to");
    await browser.close(bad);
    await visit(tab, "/", v);
    await until("nothing of before is left", async () => (await browser.run(tab, "caches.keys()")).every((name) => !before.includes(name)));
    assert.equal(await browser.run(tab, `${early}.then((cache) => cache.match("/_azl/early")).then((found) => Boolean(found))`), false, "and nothing that was written for later");
    await browser.go(tab, `${ORIGIN}/`);
    await pause(2000);
    asked();
    await browser.go(tab, `${ORIGIN}/`);
    assert.equal(await browser.run(tab, "self.engine"), ENGINE);
    assert.deepEqual(beyond(asked()), [], "the site is here again");
    return {};
  },
  /** A script sets a cookie, and the server refuses every request for the worker, the page script and the version from then on; or it refuses the page. */
  async held() {
    const LONG = "x".repeat(4000);
    const forms = { "a preview that is over": ["azp-preview=x; path=/_azl/"], "too long": [`a=${LONG}; path=/_azl/`, `b=${LONG}; path=/_azl/`, `c=${LONG}; path=/_azl/`], "the worker alone": ["azp-preview=x; path=/_azl/sw.js"], "the connection ends": ["ends=1; path=/_azl/"], "the page itself": ["ends=1; path=/about", "azp-preview=x; path=/_azl/version"] };
    server.ends = (request) => /ends=1/.test(request.headers.cookie || ""); // what HTTP/2 does with cookies that are longer still
    const owns = [];
    try {
      const hole = await release({ about: "with a hole", engine: "h" });
      for (const [form, cookies] of Object.entries(forms)) {
        const own = await start(kind, program, at(`profile-${++profiles}`));
        owns.push(own);
        const tab = await own.tab();
        await own.go(tab, `${ORIGIN}/about`);
        await until("the version with the hole", async () => (await own.run(tab, STATE))?.cur === hole.v);
        await until("its worker", () => own.run(tab, NEWEST));
        await own.go(tab, `${ORIGIN}/about`);
        for (const cookie of cookies) await own.run(tab, `void (document.cookie = ${JSON.stringify(`${cookie}; max-age=34560000`)})`);
        const status = (where) => own.run(tab, `fetch("${where}", { cache: "no-store" }).then((answer) => answer.status, () => 0)`);
        const refused = await status(form === "the page itself" ? "/_azl/version" : "/_azl/sw.js");
        assert.ok(form === "the connection ends" ? refused === 0 : refused >= 400 && refused < 500, `${form}: ${refused}`);
        if (form === "the page itself") assert.equal(await status("/about"), 0);
        own.held = { form, tab, cookies };
      }
      const closed = await release({ about: "closed", engine: "h" });
      await pause(62000); // for a minute it counts that the browser has just brought the worker
      const wrong = [];
      for (const own of owns) {
        const { form, tab, cookies } = own.held;
        const wanted = form === "the page itself" ? "no page" : "about closed";
        for (let n = 0; n < 3; n += 1) {
          const text = await own.go(tab, `${ORIGIN}/about`).then(() => own.run(tab, TEXT), () => "no page");
          if (text !== wanted) wrong.push(`${form}, page ${n + 1}: ${text}`);
          await pause(1500);
        }
        if (wanted === "no page") await own.go(tab, `${ORIGIN}/`); // where a script can take its cookies back
        for (const cookie of cookies) await own.run(tab, `void (document.cookie = ${JSON.stringify(`${cookie}; max-age=0`)})`);
        await own.run(tab, FORGET);
        await own.go(tab, `${ORIGIN}/about`);
        await until(`${form}: the cookie is gone, and the browser has the new version`, async () => (await own.run(tab, STATE))?.cur === closed.v);
      }
      assert.deepEqual(wrong, []);
    } finally {
      server.ends = () => false;
      for (const own of owns) await own.quit();
    }
    return {};
  },
  /** Notes that a script made unreadable, one of them large. */
  async notes(tab) {
    for (const [note, body] of [["state", `"x"`], ["state", `new Blob(['{"cur":0,"x":"', new Uint8Array(30 << 20).fill(120), '"}'])`], ["who", `"x"`], ["asked", `"x"`], ["failed", `"x"`]]) {
      const { v } = await said();
      await visit(tab, "/", v);
      const next = await release({ css: `after ${note} ${body.length}`, engine: "n" });
      await browser.run(tab, FORGET);
      await browser.run(tab, `caches.keys().then((names) => caches.open(names.find((name) => name.startsWith("azl-state")))).then((cache) => cache.put("/_azl/${note}", new Response(${body}))).then(() => true)`);
      for (let n = 0; n < 2; n += 1) {
        await browser.go(tab, `${ORIGIN}/`);
        await pause(1500);
      }
      await current(tab, next.v);
    }
    return {};
  },
  /** A script was planted in the caches through a hole of the site. The hole is closed by a new version, and nothing of the script runs any more. */
  async planted() {
    const ran = [];
    for (const what of ["files", "list"]) {
      const own = await start(kind, program, at(`profile-${++profiles}`));
      try {
        const tab = await own.tab();
        const open = async (where, when) => {
          if ((await own.run(tab, "location.origin")) === ORIGIN) await own.run(tab, FORGET);
          await own.go(tab, ORIGIN + where);
          for (const word of await own.run(tab, "self.planted || []")) ran.push(`${what}, ${when}, ${where}: ${word}`);
          await pause(2000);
        };
        const hole = await release({ css: `hole ${what}`, engine: "p" });
        await open("/", "before");
        await until("the version with the hole", async () => (await own.run(tab, STATE))?.cur === hole.v);
        for (const where of ["/", "/about"]) await open(where, "before"); // everything is kept that a page has asked for
        const count = await own.run(tab, plant(what));
        assert.ok(count >= 2, `the script wrote ${count} entries`);
        for (const where of ["/", "/about"]) await open(where, "no deploy yet");
        const closed = await release({ css: `closed ${what}`, engine: "p" });
        for (const where of ["/", "/about", "/", "/about"]) await open(where, "the hole is closed");
        const now = await own.run(tab, `Promise.all([${CSS}, ${STATE}])`);
        if (now[0] !== `closed ${what}` || now[1]?.cur !== closed.v) ran.push(`${what}: the browser does not get the new version: ${JSON.stringify(now)}`);
      } finally {
        await own.quit();
      }
    }
    assert.deepEqual(ran, [], "what was planted ran");
    return {};
  },
  /** A disk that is full. The rest of the rounds need a profile with room, so this one has a browser of its own. */
  async quota() {
    await release({ css: "quota" });
    const small = await start(kind, program, at(`profile-${++profiles}`), { quota: 2 << 20 });
    try {
      const tab = await small.tab();
      asked();
      for (const where of ["/", "/about", "/"]) {
        await small.go(tab, ORIGIN + where);
        assert.equal(await small.run(tab, "self.engine"), ENGINE);
        await pause(3000);
      }
      assert.equal(await small.run(tab, STATE), null, "a version that does not fit never becomes the current one");
      return { requests: asked().length };
    } finally {
      await small.quit();
    }
  },
};

let bad = 0;
try {
  browser = await start(kind, program, at(`profile-${++profiles}`));
  const tab = await browser.tab();
  for (const [name, round] of Object.entries(rounds)) {
    if (only.length && !only.includes(name) && name !== "first") continue;
    const began = Date.now();
    try {
      console.log(JSON.stringify({ browser: kind, round: name, ok: true, ...(await round(tab)), ms: Date.now() - began }));
    } catch (error) {
      bad += 1;
      console.log(JSON.stringify({ browser: kind, round: name, ok: false, error: String(error?.stack || error).slice(0, 1200) }));
      server.instead = () => null;
      server.cut = () => false;
      await proxy.switch("on").catch(() => {}); // the next round begins as if this one had not been
    }
  }
} finally {
  await browser?.quit();
  server.close();
  proxy.stop();
  await pause(500);
}
console.log(bad ? `${bad} rounds failed` : "all rounds good");
process.exit(bad);
