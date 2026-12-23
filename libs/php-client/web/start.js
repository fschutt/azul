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

  const hex = (bytes) => Array.from(new Uint8Array(bytes), (byte) => byte.toString(16).padStart(2, "0")).join("");
  const digest = async (bytes) => hex(await crypto.subtle.digest("SHA-256", bytes));

  const state = async () => caches.open(STATE);
  async function read(path) {
    const found = await (await state()).match(path);
    return found ? found.json() : null;
  }
  const write = async (path, value) => (await state()).put(path, new Response(JSON.stringify(value), { headers: { "Content-Type": "application/json" } }));

  async function get(path, version) {
    const answer = await fetch(path, { headers: version ? { "Azl-Version": version } : {}, credentials: "same-origin", cache: "no-cache" });
    if (answer.status !== 200 || answer.redirected) throw new Error(`${path}: ${answer.status}`);
    return answer;
  }

  /** The list of a version from the cache. Every script of the site can write there: it counts when its name is the first half of the hash of its bytes. */
  async function known(version) {
    const path = `/_azl/m/${version}.json`;
    const cache = await state();
    const bytes = version && (await (await cache.match(path))?.arrayBuffer());
    if (!bytes) return null;
    if ((await digest(bytes)).startsWith(version)) return JSON.parse(new TextDecoder().decode(bytes));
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
  async function load(files, path, [hash], version, sure) {
    const at = `/_azl/f/${hash}`;
    const have = await files.match(at);
    if (have && (sure || (await digest(await have.arrayBuffer())) === hash)) return;
    const bytes = await (await get(path, version)).arrayBuffer();
    if ((await digest(bytes)) !== hash) throw new Error(`${path} is not the file of this version.`);
    await files.put(at, new Response(bytes));
  }

  /** Loads a version completely, then says that it is whole. A stop anywhere before the one write leaves the version of before whole. Of a version that
   *  is whole already it loads again what was thrown away since. */
  async function prepare(version) {
    const now = await read("/_azl/state");
    const whole = now?.cur === version;
    const next = await list(version);
    const before = whole ? null : await known(now?.cur);
    const files = await caches.open(FILES);
    const wanted = new Set(next.start);
    // What this visitor has used of the version of before is wanted of the new one as well.
    for (const path of Object.keys(before?.files || {})) {
      if (Object.hasOwn(next.files, path) && !wanted.has(path) && (await files.match(`/_azl/f/${before.files[path][0]}`))) wanted.add(path);
    }
    const paths = [...wanted];
    await Promise.all(
      Array.from({ length: AT_ONCE }, async () => {
        for (let path = paths.shift(); path; path = paths.shift()) await load(files, path, next.files[path], version, whole);
      }),
    );
    if (whole) return now;
    const flipped = { cur: version, prev: now?.cur ?? null };
    await write("/_azl/state", flipped);
    // The worker answers from the version that its own text names. The browser asks for that text after a navigation; a page that stays open asks here.
    await (await navigator.serviceWorker.getRegistration("/"))?.update().catch(() => {});
    return flipped;
  }

  /** Deletes every list and every file that neither the current version nor the one before it names. */
  async function sweep({ cur, prev }) {
    const lists = await state();
    const named = new Set();
    for (const request of await lists.keys()) {
      const version = /\/_azl\/m\/([^/]+)\.json$/.exec(request.url)?.[1];
      if (!version) continue;
      const list = version === cur || version === prev ? await known(version) : void (await lists.delete(request));
      if (list) for (const [hash] of [...Object.values(list.files), ...Object.values(list.forms || {}).flat()]) named.add(hash);
    }
    const files = await caches.open(FILES);
    for (const request of await files.keys()) if (!named.has(request.url.slice(request.url.lastIndexOf("/") + 1))) await files.delete(request);
    (await worker())?.postMessage({ azl: "tabs" });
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
      return;
    }
    // The owner has every browser start clean: this page and its script are from before.
    if (clean !== CLEAN) return again(`clean ${clean}`);
    if (who || server) await write("/_azl/who", { server: Boolean(server) });
    settled?.();
    const failed = await read("/_azl/failed");
    if (failed?.v === v && Math.abs(Date.now() - failed.at) < TOO_LATE) return;
    let now;
    try {
      now = await prepare(v);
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
    const first = !(await read("/_azl/state"));
    const once = (force, settled) => navigator.locks.request("azl-version", { ifAvailable: true }, (lock) => (lock ? check(force, settled) : undefined));
    if (first) await once(true); // the files first: a worker without a version has nothing to answer from
    if (!(await read("/_azl/state"))) return;
    // The browser itself asks for a newer sw.js after each navigation; registering again would ask a second time.
    if (!serviceWorker.controller) {
      await serviceWorker.register("/_azl/sw.js", { scope: "/", updateViaCache: "none" });
      await serviceWorker.ready;
    }
    if (first) {
      if (!version) [version, sure] = [(await read("/_azl/state")).cur, true]; // a browser without Server-Timing: the page is seconds old
      (await serviceWorker.ready).active?.postMessage({ azl: "hello", version });
    }
    const start = () => startPhp(version).catch((error) => console.debug("azl:", error?.message || error));
    await start();
    if (!first) await once(false, start);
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
