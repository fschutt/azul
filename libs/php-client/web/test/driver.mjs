// Drives a real browser without a window: Chromium over the DevTools protocol, Firefox over WebDriver BiDi. Only what real.mjs needs: open a tab,
// go to an address, run a line of JavaScript, close the tab, end the browser. Needs Node 22 (WebSocket) and nothing else.
import { spawn } from "node:child_process";
import fs from "node:fs";
import path from "node:path";

const QUIET = {
  "browser.shell.checkDefaultBrowser": false, "browser.aboutwelcome.enabled": false, "datareporting.policy.dataSubmissionEnabled": false, "toolkit.telemetry.enabled": false, "app.update.enabled": false,
  "browser.newtabpage.enabled": false, "extensions.getAddons.cache.enabled": false, "browser.startup.homepage_override.mstone": "ignore", "browser.startup.page": 0, "browser.safebrowsing.malware.enabled": false,
  "browser.safebrowsing.phishing.enabled": false, "network.captive-portal-service.enabled": false, "network.connectivity-service.enabled": false, "app.normandy.enabled": false, "services.settings.server": "",
};

class Wire {
  constructor(url) {
    this.waiting = new Map();
    this.watchers = new Set();
    this.count = 0;
    this.socket = new WebSocket(url);
    this.socket.onmessage = ({ data }) => {
      const message = JSON.parse(data);
      const done = this.waiting.get(message.id);
      this.waiting.delete(message.id);
      if (done) done(message);
      else for (const watcher of [...this.watchers]) watcher(message);
    };
    this.open = new Promise((done, fail) => {
      this.socket.onopen = done;
      this.socket.onerror = () => fail(new Error(`no connection to ${url}`));
    });
  }
  async send(method, params = {}, more = {}) {
    await this.open;
    const id = ++this.count;
    const answer = await new Promise((done, fail) => {
      const timer = setTimeout(() => fail(new Error(`${method}: no answer in 60 s`)), 60000);
      this.waiting.set(id, (message) => {
        clearTimeout(timer);
        done(message);
      });
      this.socket.send(JSON.stringify({ id, method, params, ...more }));
    });
    if (answer.error) throw new Error(`${method}: ${answer.message || answer.error.message || JSON.stringify(answer.error)}`);
    return answer.result;
  }
  /** The first message that `wanted` takes. */
  next(wanted, ms, what) {
    return new Promise((done, fail) => {
      const timer = setTimeout(() => {
        this.watchers.delete(watcher);
        fail(new Error(`${what}: not in ${ms} ms`));
      }, ms);
      const watcher = (message) => {
        if (!wanted(message)) return;
        clearTimeout(timer);
        this.watchers.delete(watcher);
        done(message);
      };
      this.watchers.add(watcher);
    });
  }
}

/** Starts the browser with a profile folder; `quota` is the most bytes that a site may store (null: as the browser decides). */
export async function start(kind, program, profile, { quota = null } = {}) {
  fs.mkdirSync(profile, { recursive: true });
  let child;
  if (kind === "chrome") {
    child = spawn(program, ["--headless=new", "--no-sandbox", "--disable-gpu", "--disable-dev-shm-usage", "--no-first-run", "--disable-background-networking", "--disable-component-update", "--remote-debugging-port=0", `--user-data-dir=${profile}`, "about:blank"], { stdio: ["ignore", "ignore", "pipe"] });
  } else {
    const prefs = quota === null ? QUIET : { ...QUIET, "dom.quotaManager.temporaryStorage.fixedLimit": Math.ceil(quota / 1024) };
    fs.writeFileSync(path.join(profile, "user.js"), Object.entries(prefs).map(([name, value]) => `user_pref(${JSON.stringify(name)}, ${JSON.stringify(value)});\n`).join(""));
    child = spawn(program, ["--headless", "--no-remote", "--remote-debugging-port=0", "--profile", profile, "about:blank"], { stdio: ["ignore", "ignore", "pipe"], env: { ...process.env, HOME: profile, LD_LIBRARY_PATH: `${path.dirname(program)}:${process.env.LD_LIBRARY_PATH ?? ""}` } });
  }
  let said = "";
  const address = await new Promise((done, fail) => {
    const timer = setTimeout(() => fail(new Error(`${kind} did not start: ${said.slice(-2000)}`)), 90000);
    child.stderr.setEncoding("utf8").on("data", (text) => {
      said = (said + text).slice(-20000);
      const found = /listening on (ws:\/\/\S+)/.exec(said);
      if (!found) return;
      clearTimeout(timer);
      done(found[1]);
    });
    child.on("exit", (code) => fail(new Error(`${kind} ended (${code}): ${said.slice(-2000)}`)));
  });
  const wire = new Wire(kind === "chrome" ? address : `${address.replace(/\/$/, "")}/session`);
  const quit = async () => {
    const ended = new Promise((done) => child.on("exit", done));
    child.kill();
    await Promise.race([ended, new Promise((done) => setTimeout(done, 5000))]);
    if (child.exitCode === null && child.signalCode === null) child.kill("SIGKILL");
  };
  if (kind === "chrome") return new Chrome(wire, quit, quota);
  await wire.send("session.new", { capabilities: {} });
  return new Firefox(wire, quit);
}

class Chrome {
  constructor(wire, quit, quota) {
    Object.assign(this, { wire, quit, quota, name: "chrome" });
  }
  async tab() {
    const { targetId } = await this.wire.send("Target.createTarget", { url: "about:blank" });
    const { sessionId } = await this.wire.send("Target.attachToTarget", { targetId, flatten: true });
    await this.wire.send("Page.enable", {}, { sessionId });
    return { targetId, sessionId };
  }
  async go(tab, url) {
    const more = { sessionId: tab.sessionId };
    if (this.quota !== null) await this.wire.send("Storage.overrideQuotaForOrigin", { origin: new URL(url).origin, quotaSize: this.quota }, more);
    const loaded = this.wire.next((message) => message.method === "Page.loadEventFired" && message.sessionId === tab.sessionId, 60000, `the page ${url}`);
    loaded.catch(() => {});
    const { errorText } = await this.wire.send("Page.navigate", { url }, more);
    if (errorText) throw new Error(`${url}: ${errorText}`);
    await loaded;
  }
  async run(tab, code) {
    const { result, exceptionDetails } = await this.wire.send("Runtime.evaluate", { expression: `(async () => JSON.stringify(await (${code})))()`, awaitPromise: true }, { sessionId: tab.sessionId });
    if (exceptionDetails) throw new Error(`${code}: ${exceptionDetails.exception?.description || exceptionDetails.text}`);
    return result.value === undefined ? undefined : JSON.parse(result.value);
  }
  close(tab) {
    return this.wire.send("Target.closeTarget", { targetId: tab.targetId });
  }
}

class Firefox {
  constructor(wire, quit) {
    Object.assign(this, { wire, quit, name: "firefox" });
  }
  async tab() {
    return this.wire.send("browsingContext.create", { type: "tab" });
  }
  async go(tab, url) {
    await this.wire.send("browsingContext.navigate", { context: tab.context, url, wait: "complete" });
  }
  async run(tab, code) {
    const answer = await this.wire.send("script.evaluate", { expression: `(async () => JSON.stringify(await (${code})))()`, target: { context: tab.context }, awaitPromise: true });
    if (answer.type === "exception") throw new Error(`${code}: ${answer.exceptionDetails.text}`);
    return answer.result.type === "undefined" ? undefined : JSON.parse(answer.result.value);
  }
  close(tab) {
    return this.wire.send("browsingContext.close", { context: tab.context });
  }
}
