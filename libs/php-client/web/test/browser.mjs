// A small browser for the tests: caches, locks, tabs, a service worker and a server, all in memory. The scripts run as they are, in their own
// contexts; nothing of them is replaced. What a real browser does with them is proved elsewhere (test/real.mjs); here every branch is reached.
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import vm from "node:vm";

export const ORIGIN = "https://site.test";
export const sha = (bytes) => createHash("sha256").update(bytes).digest("hex");
const code = (name) => readFileSync(new URL(`../${name}`, import.meta.url), "utf8");
const kindOf = (path) => ({ css: "text/css", html: "text/html", wasm: "application/wasm", png: "image/png" })[path.split(".").pop()] || "application/octet-stream";

const ports = [];
/** A channel of the scripts. A browser forgets a port that nobody holds; Node waits for each one, so the tests close them at the end. */
function Channel() {
  const channel = new MessageChannel();
  ports.push(channel.port1, channel.port2);
  return channel;
}
const timers = [];
/** What a worker waits for. It ends with the tests: a browser stops a worker with everything that it waits for. */
function wait(work, ms, ...rest) {
  const timer = setTimeout(work, ms, ...rest);
  timers.push(timer);
  return timer;
}
/** Ends everything that Node would wait for after the last test. */
export const closeAll = () => {
  ports.splice(0).forEach((port) => port.close());
  timers.splice(0).forEach(clearTimeout);
};

class Cache {
  constructor(browser) {
    this.browser = browser;
    this.map = new Map(); // address: the bytes and the rest of an answer
  }
  at(request) {
    return new URL(typeof request === "string" ? request : request.url, ORIGIN).href;
  }
  async match(request) {
    // An answer of its own for each question. In Node 20 a kept Response ends together with its first copy, when the memory of that copy is taken back.
    const kept = this.map.get(this.at(request));
    return kept && new Response(kept.bytes, { status: kept.status, headers: kept.headers });
  }
  async put(request, response) {
    const kept = { bytes: await response.arrayBuffer(), status: response.status, headers: [...response.headers] };
    const files = [...this.map.keys()].filter((url) => url.includes("/_azl/f/") && url !== this.at(request)).length;
    if (files >= this.browser.room && this.at(request).includes("/_azl/f/")) throw new DOMException("full", "QuotaExceededError");
    this.browser.puts.push(this.at(request).slice(ORIGIN.length));
    this.map.set(this.at(request), kept);
  }
  async delete(request) {
    return this.map.delete(this.at(request));
  }
  async keys() {
    return [...this.map.keys()].map((url) => ({ url }));
  }
}

export class Browser {
  constructor(server) {
    this.server = server;
    this.stores = new Map();
    this.puts = [];
    this.room = Infinity; // how many files of a site fit into the storage
    this.tabs = [];
    this.worker = null;
    this.held = new Set();
    this.count = 0;
    this.registers = 0;
    this.hashed = 0; // bytes that the scripts have hashed
    this.crypto = { subtle: { digest: (name, bytes) => ((this.hashed += bytes.byteLength), globalThis.crypto.subtle.digest(name, bytes)) } };
    this.later = 0; // milliseconds that the clock of the worker is ahead: a minute in no time
    this.faster = 1; // how many times faster the worker waits
    this.stuck = false; // a tab is busy for good, and the browser does not say which tabs there are
    this.hasty = false; // a page is there as soon as it has come, and not only when the worker is done with everything after it
    this.caches = {
      open: async (name) => {
        if (!this.stores.has(name)) this.stores.set(name, new Cache(this));
        return this.stores.get(name);
      },
      keys: async () => [...this.stores.keys()],
      delete: async (name) => this.stores.delete(name),
    };
  }

  /** The number of bytes that lie in the caches. */
  async stored() {
    let bytes = 0;
    for (const cache of this.stores.values()) for (const kept of cache.map.values()) bytes += kept.bytes.byteLength;
    return bytes;
  }

  /** The cache `azl-files` or `azl-state` under the number of the clean start that the server says. */
  store(name) {
    return this.stores.get(`${name}-${this.server.clean}`);
  }

  files() {
    return [...(this.store("azl-files")?.map.keys() || [])].map((url) => url.split("/").pop()).sort();
  }

  async state() {
    const found = await this.store("azl-state")?.match("/_azl/state");
    return found ? found.json() : null;
  }

  /** The browser asks for sw.js and starts it: past the old worker, as browsers do. The old one stays when the server refuses. `stopped`: the new one is
   *  stopped while it waits for the old one to end. */
  async update({ stopped = false } = {}) {
    const answer = await this.server.handle(new Request(`${ORIGIN}/_azl/sw.js`)).catch(() => null);
    if (answer?.status !== 200) return;
    const text = await answer.text();
    if (this.worker?.text === text) return;
    let worker = this.start(text);
    await this.fire(worker, "install", {});
    if (stopped) worker = this.start(text);
    this.worker = worker;
    await this.fire(worker, "activate", {});
  }

  /** A worker that runs, without the events of its life. */
  start(text) {
    const worker = { text, handlers: {} };
    const browser = this;
    const self = {
      location: new URL(`${ORIGIN}/_azl/sw.js`),
      addEventListener: (name, handler) => (worker.handlers[name] = handler),
      skipWaiting: async () => {},
      registration: {
        unregister: async () => void (this.worker === worker && (this.worker = null)),
        get active() {
          const active = browser.worker;
          return active && { postMessage: (data, ports) => browser.fire(active, "message", { data, ports, source: null }) };
        },
        navigationPreload: { disable: async () => void (this.preload = false) },
      },
      clients: {
        claim: async () => this.tabs.forEach((tab) => (tab.controlled = true)),
        matchAll: async ({ includeUncontrolled } = {}) => (this.stuck ? new Promise(() => {}) : this.tabs.filter((tab) => tab.open && (tab.controlled || includeUncontrolled)).map((tab) => tab.client)),
      },
    };
    worker.context = vm.createContext({ self, caches: this.caches, URL, Request, Response, Headers, Blob, MessageChannel: Channel, fetch: (request, init) => this.network(request, init), crypto: this.crypto, setTimeout: (work, ms, ...rest) => wait(work, ms / this.faster, ...rest), clearTimeout, AbortController, decodeURIComponent, console, TextDecoder, Object, Array, Uint8Array, JSON, Date: { now: () => Date.now() + this.later } });
    vm.runInContext(text, worker.context);
    return worker;
  }

  /** The worker is stopped by the browser and starts again: what it held in memory is gone. */
  async restartWorker() {
    this.worker = this.start(this.worker.text);
  }

  async fire(worker, name, event) {
    const waits = [];
    let answer;
    worker.handlers[name]?.({ ...event, waitUntil: (work) => waits.push(work), respondWith: (work) => (answer = work) });
    const result = answer && (await answer);
    if (answer && this.hasty) return result;
    await Promise.all(waits);
    return result;
  }

  async network(request, init) {
    init?.signal?.throwIfAborted();
    return this.server.handle(new Request(typeof request === "string" ? new URL(request, ORIGIN).href : request, init));
  }

  /** A request of a tab: through the worker when the tab has one. */
  async request(tab, path, { mode = "no-cors", headers = {}, method = "GET", cache = "default", target, destination = "" } = {}) {
    const request = new Request(new URL(path, ORIGIN).href, { method, headers, cache });
    Object.defineProperty(request, "mode", { value: mode });
    Object.defineProperty(request, "destination", { value: destination });
    if (this.worker && (mode === "navigate" || tab?.controlled)) {
      const answer = await this.fire(this.worker, "fetch", { request, clientId: mode === "navigate" ? "" : tab.client.id, resultingClientId: target?.client.id || "" });
      if (answer) return answer;
    }
    return this.server.handle(request);
  }

  /** Opens an address in a new tab, or in `from`, whose page is left when the answer is there. */
  async open(path, { from, scripts = true, php = true } = {}) {
    const tab = this.tab();
    const answer = await this.request(from, path, { mode: "navigate", target: tab });
    tab.answer = answer;
    tab.text = await answer.clone().text();
    tab.path = path;
    if (from) this.close(from);
    tab.open = true;
    this.tabs.push(tab);
    tab.controlled = Boolean(this.worker);
    if (scripts) await tab.run(php);
    return tab;
  }

  close(tab) {
    tab.open = false;
    this.tabs = this.tabs.filter((other) => other !== tab);
  }

  tab() {
    const browser = this;
    const listeners = new Map();
    const session = new Map();
    const tab = { id: `tab-${++this.count}`, open: false, visible: true, listeners, reloads: 0, log: [], workers: [] };
    tab.client = {
      get id() {
        return tab.id;
      },
      get focused() {
        return tab === browser.tabs.at(-1);
      },
      get visibilityState() {
        return tab.visible ? "visible" : "hidden";
      },
      postMessage: (data, ports) => (tab.answers || listeners.get("message"))?.({ data, ports }),
      get url() {
        return tab.began ?? ORIGIN + tab.path;
      },
      navigate: async (url) => {
        tab.reloads += 1;
        tab.went = url;
      },
    };
    tab.toWorker = { scriptURL: `${ORIGIN}/_azl/sw.js`, postMessage: (data, ports = []) => browser.fire(browser.worker, "message", { data, source: tab.client, ports }) };
    tab.run = async (php) => {
      const container = {
        addEventListener: (name, handler) => listeners.set(name, handler),
        startMessages() {},
        get controller() {
          return browser.worker && tab.controlled ? tab.toWorker : null;
        },
        register: async () => {
          browser.registers += 1;
          await browser.update();
          tab.controlled = true;
        },
        get ready() {
          return Promise.resolve({ active: browser.worker && tab.toWorker });
        },
        getRegistration: async () => (browser.worker ? { active: tab.toWorker, update: () => browser.update() } : undefined),
        getRegistrations: async () => (browser.worker ? [{ active: { scriptURL: `${ORIGIN}/_azl/sw.js` }, unregister: async () => void (browser.worker = null) }] : []),
      };
      const document = { readyState: "complete", visibilityState: "visible", cookie: "", addEventListener: (name, handler) => listeners.set(name, handler) };
      tab.document = document;
      const version = tab.answer.headers.get("Azl-Version");
      const context = vm.createContext({
        navigator: { serviceWorker: container, locks: { request: async (name, options, work) => browser.lock(name, work) }, userAgent: "test", languages: ["en"] },
        MessageChannel: Channel, document, caches: browser.caches, fetch: (path, init) => tab.fetch(path, init), Response, Headers, URL, TextDecoder, crypto: browser.crypto, Date: tab.Date || Date, setTimeout, performance: { getEntriesByType: () => [{ serverTiming: version ? [{ name: "azl", description: version }] : [] }] },
        location: { origin: ORIGIN, get href() { return ORIGIN + tab.path; }, reload: () => (tab.reloads += 1) },
        sessionStorage: { getItem: (name) => session.get(name) ?? null, setItem: (name, value) => session.set(name, value) },
        console: { debug: (...words) => tab.log.push(words.join(" ")) },
        Worker: class {
          constructor(url) {
            tab.workers.push(this);
            this.url = url;
            this.version = version;
          }
          postMessage(data) {
            if (data.start) setTimeout(() => php && this.onmessage({ data: { ready: true } }), 0);
            else setTimeout(async () => this.onmessage({ data: { id: data.id, ...(await browser.server.php(data, this)) } }), 0);
          }
          terminate() {}
        },
        isSecureContext: true,
        requestIdleCallback: (work) => (tab.idle = work()),
      });
      context.self = context;
      tab.script ??= browser.server.script(); // a page goes on with the script that it came with
      vm.runInContext(tab.script, context);
      await tab.idle;
      await new Promise((done) => setTimeout(done, 5));
    };
    tab.fetch = (path, init = {}) => browser.request(tab, path, { mode: "cors", headers: init.headers || {}, cache: init.cache });
    return tab;
  }

  async lock(name, work) {
    if (this.held.has(name)) return work(null);
    this.held.add(name);
    try {
      return await work({ name });
    } finally {
      this.held.delete(name);
    }
  }
}

/** A server with the versions of a site. Every request that reaches it is in `log`. */
export class Server {
  constructor(kind = "php") {
    this.kind = kind;
    this.versions = new Map();
    this.now = null;
    this.before = null; // the version that was live before the current one
    this.clean = 0; //     the number of the clean start
    this.line = true; //   the server writes its line into the worker
    this.log = [];
    this.kill = undefined;
    this.off = false;
    this.session = false; //  the visitor sends the cookie of a login
    this.broken = null; // (path) => true: the answer is cut
    this.refuses = null; // (path) => status, or "ends" for the connection: what the server does with the cookies that a script has set
    this.hangs = null; // (path) => true: no answer comes, until the browser gives up
    this.given = 0; //    how often it did
    this.paused = false; // by its owner
    this.kept = []; //    what was asked for a version in a way that the browser's own cache may answer
    this.rendered = 0;
  }

  get current() {
    return this.now;
  }
  set current(version) {
    if (this.now !== version) this.before = this.now;
    this.now = version;
  }

  /** The worker and the page script, with what the server writes into them. */
  worker() {
    const digest = (version) => sha(this.versions.get(version).text);
    const site = `const SITE = { now: "${digest(this.current)}", before: ${JSON.stringify(this.before ? [digest(this.before).slice(32)] : [])}, clean: ${this.clean} };`;
    return this.line ? code("sw.js").replace('const SITE = { now: "", before: [], clean: 0 };', site) : code("sw.js");
  }
  script() {
    return code("start.js").replace("const CLEAN = 0;", `const CLEAN = ${this.clean};`);
  }

  /** Makes a version: `site` are its files, `framework` the ones below /_azl/rt/ or /az/fw/, `forms` the other forms of a picture: [[kind, text]]. */
  deploy(site, { framework = "engine one", start = [], routes = [], pages = [["/wp-admin/*", "server"]], never = [], headers = [["/*", { "X-Site": "yes" }]], forms = {}, live = true } = {}) {
    const files = new Map();
    const engine = Buffer.from(framework);
    const dir = this.kind === "php" ? `/_azl/rt/${sha(engine).slice(0, 16)}` : "/az/fw";
    const wasm = this.kind === "php" ? `${dir}/php.wasm` : `${dir}/engine-${sha(engine).slice(0, 16)}.wasm`;
    files.set(wasm, engine);
    for (const [path, text] of Object.entries(site)) files.set(path, Buffer.from(text));
    const list = { azl: 1, kind: this.kind, files: Object.fromEntries([...files].sort().map(([path, bytes]) => [path, [sha(bytes), bytes.length, kindOf(path)]])), start: [wasm, ...start], pages, routes, headers, never };
    if (Object.keys(forms).length) list.forms = Object.fromEntries(Object.entries(forms).map(([path, all]) => [path, all.map(([kind, text]) => [sha(text), text.length, kind])]));
    if (this.kind === "php") list.php = { runs: "browser", host: `${dir}/host.js`, wasm };
    const text = JSON.stringify(list);
    const version = sha(text).slice(0, 32);
    this.versions.set(version, { files, forms, text, site });
    if (live) this.current = version;
    return version;
  }

  /** What the PHP in a tab answers. */
  async php(request, worker) {
    if (this.phpAnswer) return this.phpAnswer(request, worker);
    return { status: 200, headers: [["Content-Type", "text/html"], ["Content-Length", "3"]], body: new TextEncoder().encode(`browser ${new URL(request.url).pathname}`).buffer };
  }

  async handle(request) {
    const { pathname } = new URL(request.url);
    this.log.push(pathname);
    if (this.away) throw new TypeError("offline");
    if (request.headers.has("Azl-Version") && request.cache !== "no-cache") this.kept.push(pathname);
    if (this.hangs?.(pathname)) {
      await new Promise((done, fail) => {
        const over = () => ((this.given += 1), fail(new DOMException("given up", "AbortError")));
        if (request.signal.aborted) over();
        else request.signal.addEventListener("abort", over);
      });
    }
    if (this.paused) return new Response("paused", { status: 503, headers: { "Azl-Paused": "1" } });
    if (this.broken?.(pathname)) return new Response("half", { status: 200 });
    const refused = request.credentials !== "omit" && this.refuses?.(pathname);
    if (refused === "ends") throw new TypeError("the connection was closed");
    if (refused) return new Response("", { status: refused });
    if (pathname === "/_azl/sw.js") return new Response(this.off ? code("off.js") : this.worker());
    if (pathname === "/_azl/version") return Response.json({ v: this.current, ...(this.clean && { clean: this.clean }), ...(this.kill && { kill: this.kill }), ...(this.session && { server: true }) });
    const list = /^\/_azl\/m\/([0-9a-f]{32})\.json$/.exec(pathname);
    if (list) return this.versions.has(list[1]) ? new Response(this.versions.get(list[1]).text) : new Response("", { status: 404 });
    const version = this.versions.get(request.headers.get("Azl-Version")) || this.versions.get(this.current);
    const form = version?.forms[pathname]?.find(([kind]) => (request.headers.get("Accept") || "").includes(kind));
    if (form) return new Response(form[1], { headers: { "Content-Type": form[0] } });
    const file = version?.files.get(pathname);
    if (file && (request.headers.has("Azl-Version") || !pathname.endsWith(".html"))) return new Response(file, { headers: { "Content-Type": kindOf(pathname) } });
    this.rendered += 1;
    return new Response(`server ${pathname}`, { headers: { "Content-Type": "text/html", "Azl-Version": this.current } });
  }

  /** Resolves with the path as soon as it is asked for. */
  async arrived(path) {
    while (!this.log.includes(path)) await new Promise((done) => setTimeout(done, 1));
    return path;
  }

  /** What was asked since the last call. */
  asked() {
    const { log } = this;
    this.log = [];
    return log;
  }
}
