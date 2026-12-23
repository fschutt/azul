// The service worker of a site (served as /_azl/sw.js, scope /). One file for PHP sites and for packed Azul apps.
//
// It is the only part that stays in a browser by itself, so it does little: it answers from what the page script (start.js) has put into the
// cache, asks a tab to run the PHP of a page, and hands everything else to the server. It downloads no version and deletes no version.
// Whatever goes wrong ends in fetch(event.request): the server has the finished page.
//
// Every script of the site can write into the caches, also one that got in through a hole. This file is the only thing here that the server alone
// writes. So SITE says which version counts, and what comes from a cache counts only when its hash leads back to SITE: the list of the version, then
// each file. What does not is deleted and asked for from the server. An answer is made of the checked bytes and of the kind that the list names,
// never of the entry: its status, its headers and its address are as open as its bytes.
//
// What is kept (two caches, N is SITE.clean, written by start.js):
//   azl-files-N  /_azl/f/HASH          a file by the SHA-256 of its bytes
//   azl-state-N  /_azl/state           {"cur": VERSION, "prev": VERSION or null}: the versions that are here whole
//                /_azl/m/VERSION.json  the list of a version (its name is the hash of its bytes)
//                /_azl/c/CLIENT        the version a tab began with
//                /_azl/who             {"server": true}: this visitor has a session at the server (or may have one), so the server gives every page
"use strict";

// The server writes this line (libs/azproxy/src/webclient/mod.rs); as it stands here, every page comes from the server.
//   now     the SHA-256 of the list of the version that this visitor gets; its first 32 digits are the name of the version
//   before  the last 32 digits of the same for the versions that a tab may still show: whoever has the list can check it, nobody learns the name here
//   clean   rises when the owner has every browser start clean: the caches of another number are deleted
const SITE = { now: "", before: [], clean: 0 };

const NOW = SITE.now.slice(0, 32);
const FILES = `azl-files-${SITE.clean}`;
const STATE = `azl-state-${SITE.clean}`;
const HOST_WAIT = 150; //     a tab says within this time whether it can run a page
const PAGE_WAIT = 10000; //   a page that takes longer comes from the server
const FILE_MAX = 2 << 20; //  a larger file is not kept, except what a version starts with
const LARGE = 256 << 10; //   a larger file is checked once while the worker runs
let room = 32 << 20; //       for the checked bytes of these

const key = (path) => new URL(path, self.location.origin).href;
const lists = new Map(); // VERSION -> list, checked
const large = new Map(); // HASH -> Blob, checked
const tabs = new Map(); //  client id -> VERSION
let state; //               undefined: not read yet

async function readJson(path) {
  const found = await (await caches.open(STATE)).match(key(path));
  return found ? found.json() : null;
}

async function stateNow(again) {
  if (again || state === undefined) state = await readJson("/_azl/state");
  return state;
}

const hex = (bytes) => Array.from(new Uint8Array(bytes), (byte) => byte.toString(16).padStart(2, "0")).join("");
const digest = async (bytes) => hex(await crypto.subtle.digest("SHA-256", bytes));

/** The list of a version, when the server named the version above. */
async function listOf(version) {
  if (!version) return null;
  if (!lists.has(version)) {
    const cache = await caches.open(STATE);
    const at = key(`/_azl/m/${version}.json`);
    const bytes = await (await cache.match(at))?.arrayBuffer();
    if (!bytes) return null;
    const sum = await digest(bytes);
    if (!sum.startsWith(version)) await cache.delete(at);
    // One that fits its name and is not above may be the next version, loaded before the browser had this file anew.
    if (!sum.startsWith(version) || (sum !== SITE.now && !SITE.before.includes(sum.slice(32)))) return null;
    lists.set(version, JSON.parse(new TextDecoder().decode(bytes)));
  }
  return lists.get(version);
}

/** Something may have signed this visitor in or out: a form was sent, or a page of the server's own was opened. The cookie that says so is one that
 *  no script can read, so the server gives the pages until start.js has asked it (/_azl/version). */
async function unsure() {
  await (await caches.open(STATE)).put(key("/_azl/who"), new Response('{"server":true,"unsure":true}'));
}

/** Remembers which version a tab shows. The worker may be stopped at any time, so it is written down as well. */
async function note(client, version) {
  if (!client || !version || tabs.get(client) === version) return;
  tabs.set(client, version);
  await (await caches.open(STATE)).put(key(`/_azl/c/${client}`), new Response(JSON.stringify(version)));
}

async function versionOf(client) {
  if (!client) return null;
  if (!tabs.has(client)) tabs.set(client, await readJson(`/_azl/c/${client}`));
  return tabs.get(client);
}

/** The place of the pattern that shows a path: the rule of Azul's routes (libs/sdt/src/pageroutes.rs, the same table of cases). */
function best(patterns, path) {
  const parts = path.split("/").filter(Boolean);
  let found = -1;
  let rank = [-1, 0];
  patterns.forEach((pattern, at) => {
    const wanted = pattern.split("/").filter(Boolean);
    const rest = wanted.at(-1) === "*";
    if (rest) wanted.pop();
    if (parts.length < wanted.length || (!rest && parts.length > wanted.length)) return;
    if (!wanted.every((part, n) => part.startsWith(":") || part === parts[n])) return;
    const own = [wanted.filter((part) => !part.startsWith(":")).length, rest ? 0 : 1];
    if (own[0] > rank[0] || (own[0] === rank[0] && own[1] > rank[1])) [found, rank] = [at, own];
  });
  return found;
}

/** Whether a header rule takes a path: the older patterns (`/a/*`, `*.html`, `/a`). */
const covers = (pattern, path) =>
  pattern.startsWith("*") ? path.endsWith(pattern.slice(1))
  : pattern.endsWith("*") ? path.startsWith(pattern.slice(0, -1))
  : pattern === path;

/** A path as the server reads it, or null for one that it should judge itself. */
function pathOf(url) {
  try {
    const path = decodeURIComponent(url.pathname);
    return /[\0\\]|(^|\/)\.\.?(\/|$)/.test(path) ? null : path;
  } catch {
    return null;
  }
}

/** The file at a path, [hash, size, kind]; of a picture the first form that `accept` names. */
function fileOf({ files, forms = {} }, path, accept) {
  const named = (accept || "").split(/\s*,\s*/).filter((kind) => !/;\s*q=0(\.0*)?$/.test(kind)).map((kind) => kind.split(";")[0]);
  return (!named.includes("text/html") && forms[path]?.find((form) => named.includes(form[2]))) || files[path];
}

/** A file from the cache, by its hash. */
async function kept(file) {
  if (!file) return null;
  const [hash, , kind] = file;
  let body = large.get(hash);
  if (!body) {
    const cache = await caches.open(FILES);
    const at = key(`/_azl/f/${hash}`);
    const found = await cache.match(at);
    if (!found) return null;
    body = await found.arrayBuffer();
    if ((await digest(body)) !== hash) {
      await cache.delete(at);
      return null;
    }
    const size = body.byteLength;
    if (size > LARGE && size <= room) {
      room -= size;
      large.set(hash, (body = new Blob([body])));
    }
  }
  return new Response(body, { headers: { "Content-Type": kind } });
}

/** A file of a version from the server, and into the cache on its way when its bytes are the ones that the list names. */
async function fromServer(event, version, list, path, file) {
  const answer = await fetch(key(event.request.url), { headers: { "Azl-Version": version, Accept: file === list.files[path] ? "*/*" : file[2] }, credentials: "same-origin" });
  if (answer.status !== 200 || answer.redirected || (file[1] > FILE_MAX && !list.start.includes(path))) return answer;
  const keep = async (copy) => {
    const bytes = await copy.arrayBuffer();
    if ((await digest(bytes)) === file[0]) await (await caches.open(FILES)).put(key(`/_azl/f/${file[0]}`), new Response(bytes));
  };
  event.waitUntil(keep(answer.clone()).catch(() => {}));
  return answer;
}

/** A style, a script, a picture for a tab: of the version that the tab began with, also after a deploy. */
async function forTab(event, path) {
  const version = await versionOf(event.clientId);
  const list = await listOf(version);
  if (!list && version && /^(style|script|font|image)$/.test(event.request.destination)) {
    // The tab is older than what is kept. The server perhaps has its version, and is asked for that one and not for the current one.
    return fetch(key(event.request.url), { headers: { "Azl-Version": version }, credentials: "same-origin" });
  }
  // A site may write style.css?ver=7.2: the query is no part of a file.
  const file = list && fileOf(list, path, event.request.headers.get("Accept"));
  return file ? (await kept(file)) || fromServer(event, version, list, path, file) : null;
}

/** Asks one tab to run the PHP of a page. null: it cannot, or it took too long. */
function ask(client, request) {
  return new Promise((done) => {
    const { port1, port2 } = new MessageChannel();
    let timer = setTimeout(done, HOST_WAIT, null);
    port1.onmessage = ({ data }) => {
      clearTimeout(timer);
      if (data.yes) timer = setTimeout(done, PAGE_WAIT, null);
      else done(data.status ? data : null);
    };
    client.postMessage({ azl: "page", ...request }, [port2]);
  });
}

/** Whether the PHP of the browser makes the page at a path. */
function inBrowser(list, path) {
  const rule = list.pages[best(list.pages.map(([pattern]) => pattern), path)];
  return (rule ? rule[1] : list.php.runs) === "browser" && !list.never.some((pattern) => covers(pattern, path));
}

/** The page of a PHP site from the PHP of a tab that shows the same version. */
async function fromPhp(event, version, list, url, path) {
  if (!inBrowser(list, path) || (await readJson("/_azl/who"))?.server) return null;
  if (/\.[a-z0-9]{1,8}$/i.test(path) && !path.endsWith(".php")) return null; // a file: the server knows whether it is there
  const all = await self.clients.matchAll({ type: "window" });
  all.sort((a, b) => Number(b.focused) - Number(a.focused) || Number(b.visibilityState === "visible") - Number(a.visibilityState === "visible"));
  let asked = false;
  for (const client of all.slice(0, 4)) {
    if ((await versionOf(client.id)) !== version) continue;
    asked = true;
    const page = await ask(client, { url: url.href, referrer: event.request.referrer });
    if (!page) continue;
    if (page.status >= 400 || !(page.body?.byteLength || page.status >= 300)) break; // the server has a good copy, or its own error page
    const headers = new Headers(page.headers.filter(([name]) => !/^(set-cookie|content-length|content-encoding|transfer-encoding|connection)$/i.test(name)));
    for (const [pattern, set] of list.headers) if (covers(pattern, path)) for (const name of Object.keys(set)) headers.set(name, set[name]);
    headers.set("Azl-From", "browser");
    return new Response(page.body, { status: page.status, headers });
  }
  // A page that the PHP of the browser left to the server is often the one that signs somebody in (a link of a mail, the way back from a provider).
  if (asked) await unsure();
  return null;
}

/** The page of a packed app: a file of the version, by its routes. */
async function fromApp(list, path) {
  const route = list.routes[best(list.routes.map(([pattern]) => pattern), path)];
  const file = Object.hasOwn(list.files, path) ? path : route?.[1];
  const page = file && (await kept(fileOf(list, file)));
  if (!page) return null;
  const headers = new Headers(page.headers);
  for (const [pattern, set] of list.headers) if (covers(pattern, path)) for (const name of Object.keys(set)) headers.set(name, set[name]);
  return new Response(page.body, { headers });
}

/** The page at a path as this browser makes it from a version. null: the server does. */
async function fromHere(event, version, url, path) {
  const list = await listOf(version);
  if (!list || (list.php && (path === null || !inBrowser(list, path)))) await unsure();
  if (!list || path === null || list.never.some((pattern) => covers(pattern, path))) return null;
  const page = list.kind === "app" ? await fromApp(list, path) : list.php ? await fromPhp(event, version, list, url, path) : null;
  if (page) await note(event.resultingClientId, version);
  return page;
}

/** A page for the address bar: of the version that the server names, once all of it is here, and of no older one, which may be the one with the hole. */
async function navigate(event, url, path) {
  const have = (await stateNow(true)) || {}; // another tab may have changed it
  const page = await fromHere(event, [have.cur, have.prev].includes(NOW) ? NOW : null, url, path);
  if (page) return page;
  try {
    const answer = await fetch(event.request);
    await note(event.resultingClientId, answer.headers.get("Azl-Version")).catch(() => {});
    return answer;
  } catch (error) {
    // No network, and the new version is not here yet: the whole one of before is better than no page.
    const old = have.cur !== NOW && (await fromHere(event, have.cur, url, path));
    if (old) return old;
    throw error;
  }
}

/** The runtime and the archive of the site: their names hold their hash, so they are the same for every version. */
async function byName(event, path) {
  const now = await stateNow();
  for (const version of new Set([NOW, now?.cur, now?.prev])) {
    const list = await listOf(version);
    const file = list && fileOf(list, path);
    if (file) return (await kept(file)) || fromServer(event, version, list, path, file);
  }
  return null;
}

self.addEventListener("install", () => self.skipWaiting());
self.addEventListener("activate", (event) => {
  const clean = async () => {
    for (const name of await caches.keys()) if (name.startsWith("azl-") && ![FILES, STATE].includes(name)) await caches.delete(name);
  };
  event.waitUntil(clean().catch(() => {}).then(() => self.clients.claim()));
});

self.addEventListener("fetch", (event) => {
  const { request } = event;
  if (!["GET", "HEAD", "OPTIONS"].includes(request.method) && new URL(request.url).origin === self.location.origin && !new URL(request.url).pathname.startsWith("/_azl/")) {
    return event.waitUntil(unsure().catch(() => {})); // the request itself goes to the server as it is
  }
  // A request that names its version is start.js loading a new one: this worker has nothing to say about it.
  if (request.method !== "GET" || request.headers.has("range") || request.headers.has("azl-version")) return;
  const url = new URL(request.url);
  if (url.origin !== self.location.origin) return;
  const path = pathOf(url);
  const own = url.pathname.startsWith("/_azl/");
  if (own && !/^\/_azl\/(rt|app)\//.test(url.pathname)) return;
  if (!own && request.mode !== "navigate" && path === null) return;
  const work = own ? byName(event, path) : request.mode === "navigate" ? navigate(event, url, path) : forTab(event, path);
  event.respondWith(work.then((answer) => answer || fetch(request), () => fetch(request)));
});

self.addEventListener("message", (event) => {
  const { data, source } = event;
  // A tab asks which version its page is of. What the worker noted when it gave the page counts; a tab that was open before the worker says it.
  if (data?.azl === "hello") {
    event.waitUntil(
      (async () => {
        const known = (await versionOf(source?.id)) || data.version;
        await note(source?.id, known);
        event.ports[0]?.postMessage({ version: known, named: Boolean(await listOf(known)) });
      })(),
    );
  }
  if (data?.azl === "tabs") {
    event.waitUntil(
      (async () => {
        const open = new Set((await self.clients.matchAll({ type: "all", includeUncontrolled: true })).map((client) => client.id));
        const cache = await caches.open(STATE);
        for (const request of await cache.keys()) {
          const [, client] = /\/_azl\/c\/(.+)$/.exec(request.url) || [];
          if (client && !open.has(client)) {
            tabs.delete(client);
            await cache.delete(request);
          }
        }
        event.ports[0]?.postMessage({ done: true });
      })(),
    );
  }
});
