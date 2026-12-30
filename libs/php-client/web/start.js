// The page script of a site (served as /_azl/start.js, never kept without asking). It does everything about versions that the service
// worker does not: it asks which version is current, loads a new one completely while the old one goes on, makes it current with one write,
// deletes what no kept version needs, obeys the switch of the owner, and runs the PHP of this tab.
//
// It waits until the page is painted and the browser is idle. A visitor who reads one page and leaves pays for nothing.
(() => {
  "use strict";
  const CLEAN = 0; //           the server writes this number (SITE.clean of sw.js)
  const FILES = `azl-files-${CLEAN}`;
  const STATE = `azl-state-${CLEAN}`;
  const EVERY = 60000; //        the version is asked for once in this time, by all tabs together
  const AFTER_SLEEP = 600000; // a tab that was hidden for this long asks when it is seen again
  const AT_ONCE = 4; //          downloads
  const TOO_LATE = 86400000; //  a version that did not fit into the storage is tried again after a day
  const SMALL = 4 << 10; //      a larger note is none of ours
  const LIST_MAX = 8 << 20; //   and a larger list

  const hex = (bytes) => Array.from(new Uint8Array(bytes), (byte) => byte.toString(16).padStart(2, "0")).join("");
  const digest = async (bytes) => hex(await crypto.subtle.digest("SHA-256", bytes));

  const state = async () => caches.open(STATE);
  const isName = (version) => typeof version === "string" && /^[0-9a-f]{32}$/.test(version);

  /** A note of ours. One that a script made unreadable is deleted, so that it is written anew. */
  async function read(path) {
    const cache = await state();
    const found = await cache.match(path);
    if (!found) return null;
    try {
      const text = await found.blob();
      if (text.size <= SMALL) return JSON.parse(await text.text());
    } catch {} // no JSON
    await cache.delete(path);
    return null;
  }

  /** The versions that are here whole, when the note about them is right. */
  async function versions() {
    const { cur, prev } = (await read("/_azl/state")) || {};
    return { cur: isName(cur) ? cur : null, prev: isName(prev) ? prev : null };
  }
  const write = async (path, value) => (await state()).put(path, new Response(JSON.stringify(value), { headers: { "Content-Type": "application/json" } }));

  async function get(path, version) {
    const answer = await fetch(path, { headers: version ? { "Azl-Version": version } : {}, credentials: "same-origin", cache: "no-cache" });
    if (answer.status !== 200 || answer.redirected) throw new Error(`${path}: ${answer.status}`);
    return answer;
  }

  /** Whether the parts of a list have their shape. A script can write a list that fits the name it gives, and the name may come out of the cache as well. */
  const isWhole = ({ files, forms = {}, start }) => Array.isArray(start) && [...Object.values(files), ...Object.values(forms).flat()].every((file) => Array.isArray(file) && typeof file[0] === "string");

  /** The list of a version from the cache. Every script of the site can write there: it counts when its name is the first half of the hash of its bytes. */
  async function known(version) {
    if (!version) return null;
    const path = `/_azl/m/${version}.json`;
    const cache = await state();
    const found = await cache.match(path);
    if (!found) return null;
    try {
      const body = await found.blob();
      const bytes = body.size <= LIST_MAX && (await body.arrayBuffer());
      const list = bytes && (await digest(bytes)).startsWith(version) && JSON.parse(new TextDecoder().decode(bytes));
      if (list && isWhole(list)) return list;
    } catch {} // no list
    await cache.delete(path);
    return null;
  }

  /** The list of a version that the server named, from the cache or from the server. */
  async function list(version) {
    const have = await known(version);
    if (have) return have;
    const path = `/_azl/m/${version}.json`;
    const bytes = await (await get(path)).arrayBuffer();
    if (!(await digest(bytes)).startsWith(version)) throw new Error("The list of the version is not the one that was named.");
    await (await state()).put(path, new Response(bytes, { headers: { "Content-Type": "application/json" } }));
    return JSON.parse(new TextDecoder().decode(bytes));
  }

  /** Loads one file into the cache, once, under its hash. `sure`: what lies there was checked when it came or by the worker, which deletes a wrong one. */
  async function load(files, path, [hash, size], version, sure) {
    const at = `/_azl/f/${hash}`;
    const found = await files.match(at);
    if (found && sure) return;
    const have = await found?.blob().catch(() => null);
    if (have?.size === size && (await digest(await have.arrayBuffer())) === hash) return;
    const bytes = await (await get(path, version)).arrayBuffer();
    if ((await digest(bytes)) !== hash) throw new Error(`${path} is not the file of this version.`);
    await files.put(at, new Response(bytes));
  }

  /** Has the browser ask for the text of the worker. It does so by itself after a navigation; a page that stays open does it here. */
  const newWorker = async () => (await navigator.serviceWorker.getRegistration("/"))?.update().catch(() => {});

  /** Loads a version completely, then says that it is whole. A stop anywhere before the one write leaves the version of before whole. Of a version that
   *  is whole already it loads again what was thrown away since. */
  async function prepare(version) {
    const now = await versions();
    const whole = now.cur === version;
    const next = await list(version);
    const before = whole ? null : await known(now.cur);
    const files = await caches.open(FILES);
    const wanted = new Set(next.start);
    // What this visitor has used of the version of before is wanted of the new one as well.
    for (const path of Object.keys(before?.files || {})) {
      if (Object.hasOwn(next.files, path) && !wanted.has(path) && (await files.match(`/_azl/f/${before.files[path][0]}`))) wanted.add(path);
    }
    const paths = [...wanted];
    let wrong = null;
    await Promise.all(
      Array.from({ length: AT_ONCE }, async () => {
        for (let path = paths.shift(); path && !wrong; path = paths.shift()) await load(files, path, next.files[path], version, whole).catch((error) => (wrong ??= error));
      }),
    );
    if (wrong) throw wrong; // when nothing is on its way any more
    if (whole) return now;
    const flipped = { cur: version, prev: now.cur };
    await write("/_azl/state", flipped);
    // The worker answers from the version that its own text names.
    await newWorker();
    return flipped;
  }

  /** Deletes everything that is not a note of ours, or that neither the current version nor the one before it names. */
  async function sweep({ cur, prev }) {
    for (const name of await caches.keys()) if (name.startsWith("azl-") && ![FILES, STATE].includes(name)) await caches.delete(name);
    const lists = await state();
    const named = new Set();
    const pathOf = ({ url }) => url.slice(location.origin.length);
    for (const request of await lists.keys()) {
      const version = [cur, prev].find((name) => name && pathOf(request) === `/_azl/m/${name}.json`);
      const list = version && (await known(version));
      if (list) for (const [hash] of [...Object.values(list.files), ...Object.values(list.forms || {}).flat()]) named.add(`/_azl/f/${hash}`);
      if (!list && !/^\/_azl\/(state|who|asked|failed|c\/[^/?]+)$/.test(pathOf(request))) await lists.delete(request);
    }
    const files = await caches.open(FILES);
    for (const request of await files.keys()) if (!named.has(pathOf(request))) await files.delete(request);
    (await worker())?.postMessage({ azl: "tabs" });
  }

  /** prepare(), and once more when the storage of the browser is full: then the version before the current one goes first. Without that it would keep its
   *  place for good, because it goes only after a newer version came. A tab that still shows it gets its files from the server. */
  async function fit(version) {
    try {
      return await prepare(version);
    } catch (error) {
      if (error?.name !== "QuotaExceededError") throw error;
    }
    const { cur } = await versions();
    await sweep({ cur, prev: version }); // what has come of the new one stays
    if (cur) await write("/_azl/state", { cur, prev: null });
    return prepare(version);
  }

  /** Takes everything away that a site keeps here. The next page comes from the server. */
  async function clear() {
    for (const registration of await navigator.serviceWorker.getRegistrations()) {
      if (new URL((registration.active || registration.waiting || registration.installing)?.scriptURL || location.href).pathname === "/_azl/sw.js") await registration.unregister();
    }
    for (const name of await caches.keys()) if (name.startsWith("azl-")) await caches.delete(name);
  }

  /** What the server says: `{ "v": VERSION, "clean": NUMBER, "kill": { "do": "reload" | "off" }, "server": true }`; the last one for a visitor with a
   *  session, the number when the owner ever had the browsers start clean. */
  async function ask() {
    const answer = await fetch("/_azl/version", { cache: "no-cache", credentials: "same-origin" });
    if (answer.status !== 200) throw new Error(`/_azl/version: ${answer.status}`);
    return answer.json();
  }

  /** The worker that is there, also when this page was loaded past it (a hard reload). */
  const worker = async () => navigator.serviceWorker.controller || (await navigator.serviceWorker.getRegistration("/"))?.active;

  /** The version that this page is of. The worker knows it for every page that it saw; the server writes it into the answer (Server-Timing) for
   *  the first page of a visitor. `null`: nobody knows. `sure`: the name is one that the server gave, and not one out of the cache. */
  let version = null;
  let sure = false;
  async function whichVersion() {
    const said = performance.getEntriesByType("navigation")[0]?.serverTiming?.find((entry) => entry.name === "azl")?.description || null;
    sure = Boolean(said);
    const target = navigator.serviceWorker.controller;
    if (!target) return said;
    const { port1, port2 } = new MessageChannel();
    const answer = new Promise((done) => {
      port1.onmessage = ({ data }) => {
        sure = data.named || (sure && data.version === said);
        done(data.version || said);
      };
      setTimeout(done, 1000, said);
    });
    target.postMessage({ azl: "hello", version: said }, [port2]);
    return answer.finally(() => port1.close());
  }

  let php = null; // the PHP of this tab: { version, worker, busy }

  /** Starts the PHP of this tab with the files of `version`. A visitor whose pages the server gives needs none. */
  async function startPhp(version) {
    const own = sure && !(await read("/_azl/who"))?.server && (await known(version));
    if (!own?.php || php) return;
    const engine = new Worker(own.php.host, { type: "module" });
    php = { version, worker: engine, ready: false, waiting: new Map(), next: 1 };
    engine.onmessage = ({ data }) => {
      if (data.ready) php.ready = true;
      const port = php.waiting.get(data.id);
      if (!port) return;
      php.waiting.delete(data.id);
      port.postMessage(data, data.body ? [data.body] : []);
    };
    engine.onerror = () => {
      engine.terminate();
      for (const port of php.waiting.values()) port.postMessage({ no: true });
      php = { version, worker: null, ready: false, waiting: new Map() }; // once is enough for this page: the server goes on
    };
    engine.postMessage({ start: own.php, files: own.files, version, cache: FILES, origin: location.origin });
  }

  function answerWorker({ data, ports }) {
    if (data?.azl === "where") return ports[0].postMessage(location.href); // the worker loads this page again
    if (data?.azl !== "page" || !ports[0]) return;
    if (!php?.ready || php.waiting.size) return ports[0].postMessage({ no: true });
    ports[0].postMessage({ yes: true });
    const id = php.next++;
    php.waiting.set(id, ports[0]);
    php.worker.postMessage({ id, url: data.url, referrer: data.referrer, cookies: document.cookie, agent: navigator.userAgent, languages: navigator.languages });
  }

  /** Loads this page again, once for `why`. */
  function again(why) {
    if (sessionStorage.getItem("azl-reload") === why) return;
    sessionStorage.setItem("azl-reload", why);
    location.reload();
  }

  /** `settled` is called when it is clear who gives this visitor the pages. */
  async function check(force, settled) {
    const asked = await read("/_azl/asked");
    const who = await read("/_azl/who");
    // The clock of a visitor may have been wrong when the time was written down.
    if (!force && !who?.unsure && asked && Math.abs(Date.now() - asked.at) < EVERY) return;
    await write("/_azl/asked", { at: Date.now() });
    const { v, kill, server, clean = 0 } = await ask();
    if (kill?.do === "off") {
      await clear();
      sure = false; // nothing starts any more on this page
      return;
    }
    // The owner has every browser start clean, and this page is from before. The worker of the new number loads the open pages again (sw.js), but one that came
    // while it began is not among them, and some browsers do not let it.
    if (clean !== CLEAN) {
      await newWorker();
      if (clean > CLEAN) again(`clean ${clean}`);
      return;
    }
    // Not when somebody may have signed in or out since this was asked.
    if ((who || server) && (await read("/_azl/who"))?.unsure === who?.unsure) await write("/_azl/who", { server: Boolean(server) });
    settled?.();
    const failed = await read("/_azl/failed");
    if (failed?.v === v && Math.abs(Date.now() - failed.at) < TOO_LATE) return;
    let now;
    try {
      now = await fit(v);
    } catch (error) {
      if (error?.name === "QuotaExceededError") await write("/_azl/failed", { v, at: Date.now() }).catch(() => {});
      throw error;
    }
    await sweep(now);
    // The owner took a version back that is broken: a tab that shows another version than the current one loads its page again, once.
    if (kill?.do === "reload" && version && version !== v) again(v);
  }

  async function go() {
    const { serviceWorker } = navigator;
    if (!serviceWorker || !self.caches || !navigator.locks || !self.isSecureContext) return;
    serviceWorker.addEventListener("message", answerWorker);
    serviceWorker.startMessages();
    version = await whichVersion(); // before anything changes
    const first = !(await versions()).cur;
    if (first) await newWorker(); // one of before may be there and take what is loaded now for something of before
    const once = (force, settled) => navigator.locks.request("azl-version", { ifAvailable: true }, (lock) => (lock ? check(force, settled) : undefined));
    if (first) await once(true); // the files first: a worker without a version has nothing to answer from
    if (!(await versions()).cur) return;
    // The browser itself asks for a newer sw.js after each navigation; registering again would ask a second time. Another worker in this place is none of ours.
    if (serviceWorker.controller?.scriptURL !== new URL("/_azl/sw.js", location.origin).href) {
      await serviceWorker.register("/_azl/sw.js", { scope: "/", updateViaCache: "none" });
      await serviceWorker.ready;
    }
    if (first) {
      if (!version) [version, sure] = [(await versions()).cur, true]; // a browser without Server-Timing: the page is seconds old
      (await serviceWorker.ready).active?.postMessage({ azl: "hello", version });
    }
    const start = () => startPhp(version).catch((error) => console.debug("azl:", error?.message || error));
    await start();
    if (!first) await once(false, start);
    await start(); // the list of the version of this page may have come only now
    let hidden = 0;
    document.addEventListener("visibilitychange", () => {
      if (document.visibilityState === "hidden") hidden = Date.now();
      else if (hidden && Date.now() - hidden > AFTER_SLEEP) once(true).catch(() => {});
    });
  }

  const quietly = () => go().catch((error) => console.debug("azl:", error?.message || error));
  const idle = () => (self.requestIdleCallback ? requestIdleCallback(quietly, { timeout: 5000 }) : setTimeout(quietly, 500));
  if (navigator.connection?.saveData) return; // the visitor asked for few bytes: the finished pages of the server are the fewest
  if (document.readyState === "complete") idle();
  else addEventListener("load", idle, { once: true });
})();
