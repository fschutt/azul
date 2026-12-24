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
// The browser asks for this file by itself after each navigation. When that fails the old worker stays, and a cookie that a script sets is enough to make
// it fail. So the worker asks too, before it gives a page: what the server does not name any more is not given (standing).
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
const TAB_WAIT = 1000; //     and where it is; the browser says within it which tabs there are
const PAGE_WAIT = 10000; //   a page that takes longer comes from the server
const EVERY = 60000; //       for this long it counts what the server said about this file
const AGAIN = 10000; //       and when it was not reached, it is asked anew after this time
const PATIENCE = 4000; //     an answer about this file that takes longer counts for the next page
const GIVE_UP = 20000; //     and one that takes this long does not come any more
const FRESH = 2000; //        a question that is older says nothing about this moment
const SMALL = 4 << 10; //     a larger note is none of ours
const LIST_MAX = 8 << 20; //  and a larger list
const FILE_MAX = 2 << 20; //  a larger file is not kept, except what a version starts with
const LARGE = 256 << 10; //   a larger file is checked once while the worker runs
let room = 32 << 20; //       for the checked bytes of these

const key = (path) => new URL(path, self.location.origin).href;
const lists = new Map(); // VERSION -> list, checked
const large = new Map(); // HASH -> Blob, checked
const tabs = new Map(); //  client id -> VERSION
const given = new Map(); // client id -> when it got its page
let state; //               undefined: not read yet

const isName = (version) => typeof version === "string" && /^[0-9a-f]{32}$/.test(version);

/** A note of ours. One that a script made unreadable is deleted, so that it is written anew. */
async function readJson(path) {
  const cache = await caches.open(STATE);
  const found = await cache.match(key(path));
  if (!found) return null;
  try {
    const text = await found.blob();
    if (text.size <= SMALL) return JSON.parse(await text.text());
  } catch {} // no JSON
  await cache.delete(key(path));
  return null;
}

async function stateNow(again) {
  if (again || state === undefined) state = (await readJson("/_azl/state")) || {};
  return state;
}

const hex = (bytes) => Array.from(new Uint8Array(bytes), (byte) => byte.toString(16).padStart(2, "0")).join("");
const digest = async (bytes) => hex(await crypto.subtle.digest("SHA-256", bytes));

// What the server says about this file.
const CURRENT = "current"; //   it would give the same one again
const REPLACED = "replaced"; // it gives another one to this visitor, or refuses
const UNKNOWN = "unknown"; //   it was not reached, or is in trouble
let told = { at: 0, number: 0, word: UNKNOWN }; // `number`: of the question that it answers
let question = null; // { at, answer }: the last one, while it is on its way
let questions = 0;

/** What `work` gives, or `none` when it takes longer. */
const within = (work, wait, none) => Promise.race([work, new Promise((done) => setTimeout(done, wait, none))]);

async function askServer() {
  let word = UNKNOWN;
  const end = new AbortController();
  const timer = setTimeout(() => end.abort(), GIVE_UP);
  // The cookies choose the side of a share and a preview, so they go along. But enough of them end the connection, which looks like no network: then the same without them.
  for (const credentials of ["same-origin", "omit"]) {
    try {
      const answer = await fetch(key("/_azl/sw.js"), { cache: "no-cache", credentials, signal: end.signal });
      // A site that its owner has paused shows nothing but the page that says so.
      if ((answer.status >= 500 && !answer.headers.has("Azl-Paused")) || answer.status === 429) continue;
      const text = answer.ok ? await answer.text() : "";
      word = text.includes(`{ now: "${SITE.now}", `) && text.includes(`, clean: ${SITE.clean} };`) ? CURRENT : REPLACED;
      break;
    } catch {} // no network, or the cookies
  }
  clearTimeout(timer);
  return word;
}

/** What the server says at this moment. */
function saysNow(event) {
  if (!question || Date.now() - question.at > FRESH) {
    const mine = (question = { at: Date.now() });
    const number = ++questions;
    mine.answer = askServer().then((word) => {
      if (question === mine) question = null;
      if (number >= told.number) told = { at: Date.now(), number, word }; // else a later question has its answer already
      return word;
    });
  }
  event.waitUntil(question.answer);
  return question.answer;
}

/** Whether the server still names what this file names, as it said it lately, or as it says it now. */
async function standing(event) {
  if (Math.abs(Date.now() - told.at) < (told.word === UNKNOWN ? AGAIN : EVERY)) return told.word;
  const before = told;
  const word = await within(saysNow(event), PATIENCE);
  if (word) return word;
  if (told === before) told = { ...before, at: Date.now(), word: UNKNOWN }; // until the answer comes
  return told.word;
}

/** The list of a version, when the server named the version above. */
async function listOf(version) {
  if (!isName(version)) return null;
  if (!lists.has(version)) {
    const cache = await caches.open(STATE);
    const at = key(`/_azl/m/${version}.json`);
    const body = await (await cache.match(at))?.blob();
    if (!body) return null;
    const bytes = body.size <= LIST_MAX ? await body.arrayBuffer() : new ArrayBuffer(0);
    const sum = await digest(bytes);
    if (!sum.startsWith(version)) await cache.delete(at);
    // One that fits its name and is not above may be the next version, loaded before the browser had this file anew.
    if (!sum.startsWith(version) || (sum !== SITE.now && !SITE.before.includes(sum.slice(32)))) return null;
    lists.set(version, JSON.parse(new TextDecoder().decode(bytes)));
  }
  return lists.get(version);
}

const write = async (path, value) => (await caches.open(STATE)).put(key(path), new Response(JSON.stringify(value)));

const WHO = "/_azl/who";

let turn = Promise.resolve();
const inTurn = (work) => (turn = turn.then(work, work)); // the note is read and written by one at a time

/** Something may have signed this visitor in or out: a form was sent, or a page of the server's own was opened. The cookie that says so is one that
 *  no script can read, so the server gives the pages until start.js has asked it (/_azl/version). `mayFail`: a page is on its way, and when it does not come
 *  nothing has happened, so the note keeps the last one that is certain (`before`). Gives the note. */
const unsure = (mayFail) =>
  inTurn(async () => {
    const who = mayFail ? await readJson(WHO) : undefined;
    const note = { server: true, unsure: 1 + Math.random(), before: who?.unsure ? who.before : who };
    await write(WHO, note);
    return note;
  });

/** The page of this note did not come. */
const takeBack = ({ unsure, before }) =>
  inTurn(async () => {
    if (before === undefined || (await readJson(WHO))?.unsure !== unsure) return;
    await (before ? write(WHO, before) : (await caches.open(STATE)).delete(key(WHO)));
  });

/** Remembers which version a tab shows. The worker may be stopped at any time, so it is written down as well. */
async function noteTab(client, version) {
  if (!client || !version || tabs.get(client) === version) return;
  tabs.set(client, version);
  given.set(client, Date.now());
  await write(`/_azl/c/${client}`, version);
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
  const [hash, size, kind] = file;
  let body = large.get(hash);
  if (!body) {
    const cache = await caches.open(FILES);
    const at = key(`/_azl/f/${hash}`);
    const found = await (await cache.match(at))?.blob();
    if (!found) return null;
    // The size first: nobody has to read what cannot be the file.
    if (found.size === size) body = await found.arrayBuffer();
    if (!body || (await digest(body)) !== hash) {
      await cache.delete(at);
      return null;
    }
    if (size > LARGE && size <= room && !large.has(hash)) {
      room -= size;
      large.set(hash, (body = new Blob([body])));
    }
  }
  return new Response(body, { headers: { "Content-Type": kind } });
}

/** A file of a version from the server, and into the cache on its way when its bytes are the ones that the list names. */
async function fromServer(event, version, list, path, file) {
  const answer = await fetch(key(event.request.url), { headers: { "Azl-Version": version, Accept: file === list.files[path] ? "*/*" : file[2] }, cache: "no-cache", credentials: "same-origin" });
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
    return fetch(key(event.request.url), { headers: { "Azl-Version": version }, cache: "no-cache", credentials: "same-origin" });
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

// What fromHere says when it has no page.
const SERVER = "server"; // the server makes it
const SIGNS = "signs"; //   the server makes it, and it is one that may sign the visitor in or out

/** The page of a PHP site from the PHP of a tab that shows the same version. Nothing can check such a page, so only a tab that the visitor sees is asked:
 *  one that lies somewhere with the script of a stranger in it does not hand it to the others. */
async function fromPhp(event, version, list, url, path) {
  const who = await readJson(WHO);
  if (who?.server && !who.unsure) return SERVER;
  // A page that the server makes for a visitor without a session is often the one that signs him in: a link of a mail, the way back from a provider.
  if (who?.server) return SIGNS;
  if (/\.[a-z0-9]{1,8}$/i.test(path) && !path.endsWith(".php")) return SIGNS; // a file: the server knows whether it is there
  const open = await within(self.clients.matchAll({ type: "window" }), TAB_WAIT, []); // a tab that is busy for good may hold this up
  const all = open.filter((client) => client.visibilityState === "visible");
  all.sort((a, b) => Number(b.focused) - Number(a.focused));
  for (const client of all.slice(0, 4)) {
    if ((await versionOf(client.id)) !== version) continue;
    const page = await ask(client, { url: url.href, referrer: event.request.referrer });
    if (!page) continue;
    if (page.status >= 400 || !(page.body?.byteLength || page.status >= 300)) break; // the server has a good copy, or its own error page
    const headers = new Headers(page.headers.filter(([name]) => !/^(set-cookie|content-length|content-encoding|transfer-encoding|connection)$/i.test(name)));
    for (const [pattern, set] of list.headers) if (covers(pattern, path)) for (const name of Object.keys(set)) headers.set(name, set[name]);
    headers.set("Azl-From", "browser");
    return new Response(page.body, { status: page.status, headers });
  }
  return SIGNS;
}

/** The page of a packed app: a file of the version, by its routes. */
async function fromApp(list, path) {
  const route = list.routes[best(list.routes.map(([pattern]) => pattern), path)];
  const file = Object.hasOwn(list.files, path) ? path : route?.[1];
  const page = file && (await kept(fileOf(list, file)));
  if (!page) return SERVER;
  const headers = new Headers(page.headers);
  for (const [pattern, set] of list.headers) if (covers(pattern, path)) for (const name of Object.keys(set)) headers.set(name, set[name]);
  return new Response(page.body, { headers });
}

/** The page at a path as this browser makes it from a version, or who makes it. */
async function fromHere(event, version, url, path) {
  const list = await listOf(version);
  if (!list || (list.php && (path === null || !inBrowser(list, path)))) return SIGNS;
  if (path === null || list.never.some((pattern) => covers(pattern, path))) return SERVER;
  return list.kind === "app" ? fromApp(list, path) : list.php ? fromPhp(event, version, list, url, path) : SERVER;
}

/** A page for the address bar: of the version that the server names, once all of it is here, and of no older one, which may be the one with the hole. */
async function navigate(event, url, path) {
  const { cur, prev } = await stateNow(true); // another tab may have changed it
  const give = async (page, version) => (await noteTab(event.resultingClientId, version), page);
  const version = NOW && [cur, prev].includes(NOW) ? NOW : null;
  const word = version && standing(event); // meanwhile: a page that the server makes waits for no answer
  const replaced = new Promise((done) => word?.then((said) => said === REPLACED && done(SIGNS))); // then nobody waits for the PHP of a tab
  let page = await Promise.race([fromHere(event, version, url, path), replaced]);
  if (page instanceof Response) {
    if ((await word) !== REPLACED && told.word !== REPLACED) return give(page, version);
    page = SIGNS;
  }
  const note = page === SIGNS && (await unsure(true));
  try {
    const answer = await fetch(event.request);
    if (note) await unsure().catch(() => {}); // it came, so nothing takes this back
    await noteTab(event.resultingClientId, answer.headers.get("Azl-Version")).catch(() => {});
    return answer;
  } catch (error) {
    // The server was not reached, so nobody was signed in or out. (A visitor who stopped it may have reached it.)
    if (note && error?.name !== "AbortError") await takeBack(note);
    // No network, and the new version is not here yet: the whole one of before is better than no page. Not so when the server answers at this moment:
    // then it is this page that it refuses, and cookies of a script are enough for that.
    const old = cur && cur !== version && (await saysNow(event)) === UNKNOWN && (await fromHere(event, cur, url, path));
    if (old instanceof Response) return give(old, cur);
    throw error;
  }
}

/** The runtime and the archive of the site: their names hold their hash, so they are the same for every version. */
async function byName(event, path) {
  const now = await stateNow();
  for (const version of new Set([NOW, now.cur, now.prev])) {
    const list = await listOf(version);
    const file = list && fileOf(list, path);
    if (file) return (await kept(file)) || fromServer(event, version, list, path, file);
  }
  return null;
}

/** What a tab or a worker answers to a word of ours; `none` when it says nothing. */
const answerOf = (other, word, wait, none) =>
  new Promise((done) => {
    const { port1, port2 } = new MessageChannel();
    port1.onmessage = ({ data }) => done(data);
    setTimeout(done, wait, none);
    other.postMessage({ azl: word }, [port2]);
  });

/** Whether the caches of this number go on, or the owner has every browser start clean. The number is no secret, so a script can have written under it
 *  before: nothing in the caches says it. The worker that is active until now does; one that says nothing counts as older. */
async function goesOn() {
  const { active } = self.registration;
  if (!SITE.clean || !active) return true;
  return (await answerOf(active, "number", 10000, -1)) >= SITE.clean;
}

let goes = !SITE.clean; // a worker that was stopped after `install` does not know it any more, and starts clean
self.addEventListener("install", (event) => {
  told = { ...told, at: Date.now(), word: CURRENT }; // the server has just given it
  self.skipWaiting();
  event.waitUntil(goesOn().then((yes) => (goes = yes)));
});
self.addEventListener("activate", (event) => {
  const tidy = async () => {
    for (const name of await caches.keys()) if (name.startsWith("azl-") && (!goes || ![FILES, STATE].includes(name))) await caches.delete(name);
    await self.registration.navigationPreload?.disable(); // any page can switch it on, and nothing here uses it
  };
  // A clean start ends the scripts that still run in open tabs: each tab loads the page again that it shows now, as start.js says, or the one that it began
  // with. The event waits for what start.js says and not for the pages, for these wait for the event.
  const again = async (tab) => {
    const site = `${self.location.origin}/`;
    const at = String(await answerOf(tab, "where", TAB_WAIT, tab.url));
    tab.navigate?.(at.startsWith(site) ? at.split("#")[0] : site).catch(() => {}); // with its # the browser would only scroll
  };
  const open = async () => {
    if (!goes) await Promise.all((await self.clients.matchAll({ type: "window" })).map(again));
  };
  event.waitUntil(tidy().catch(() => {}).then(() => self.clients.claim()).then(() => within(open(), 3 * TAB_WAIT)));
});

self.addEventListener("fetch", (event) => {
  const { request } = event;
  const url = new URL(request.url);
  const own = url.pathname.startsWith("/_azl/");
  const sent = !["GET", "HEAD", "OPTIONS"].includes(request.method);
  // The server's own sign-in; a token is asked for again and again and signs nobody in.
  const auth = url.pathname.startsWith("/_azl/auth/") && url.pathname !== "/_azl/auth/token" && (sent || request.mode === "navigate");
  if (url.origin === self.location.origin && (auth || (sent && !own))) return event.waitUntil(unsure().catch(() => {})); // the request itself goes to the server as it is
  // A request that names its version is start.js loading a new one: this worker has nothing to say about it.
  if (request.method !== "GET" || request.headers.has("range") || request.headers.has("azl-version")) return;
  if (url.origin !== self.location.origin) return;
  const path = pathOf(url);
  if (own && !/^\/_azl\/(rt|app)\//.test(url.pathname)) return;
  if (request.mode === "navigate" && /[?&]azp-(preview|exit)=/.test(url.search)) {
    [told, question] = [{ at: 0, number: ++questions, word: UNKNOWN }, null]; // the owner changes the version that this browser gets
    return;
  }
  if (!own && request.mode !== "navigate" && path === null) return;
  const work = own ? byName(event, path) : request.mode === "navigate" ? navigate(event, url, path) : forTab(event, path);
  event.respondWith(work.then((answer) => answer || fetch(request), () => fetch(request)));
});

self.addEventListener("message", (event) => {
  const { data, source } = event;
  if (data?.azl === "number") event.ports[0]?.postMessage(SITE.clean); // the next worker asks (goesOn)
  // A tab asks which version its page is of. What the worker noted when it gave the page counts; a tab that was open before the worker says it.
  if (data?.azl === "hello") {
    event.waitUntil(
      (async () => {
        const known = (await versionOf(source?.id)) || data.version;
        await noteTab(source?.id, known);
        event.ports[0]?.postMessage({ version: known, named: Boolean(await listOf(known)) });
      })(),
    );
  }
  if (data?.azl === "tabs") {
    event.waitUntil(
      (async () => {
        const all = await within(self.clients.matchAll({ type: "all", includeUncontrolled: true }), TAB_WAIT, null);
        const open = new Set(all?.map((client) => client.id));
        const cache = await caches.open(STATE);
        for (const request of all ? await cache.keys() : []) {
          const [, client] = /\/_azl\/c\/(.+)$/.exec(request.url) || [];
          // The browser does not name a tab whose page is still on its way.
          if (client && !open.has(client) && !(Math.abs(Date.now() - given.get(client)) < EVERY)) {
            tabs.delete(client);
            given.delete(client);
            await cache.delete(request);
          }
        }
        event.ports[0]?.postMessage({ done: true });
      })(),
    );
  }
});
