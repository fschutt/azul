// The scripts of the proxy in a page that is none: node client_page_test.js SCRIPT... loads them in this order and prints one line of JSON.
"use strict";
const fs = require("fs"), vm = require("vm"), assert = require("assert");
const asked = [];
const page = { answers: [] };
const reply = (status, body, headers) => ({ ok: status < 300, status, headers: { get: (name) => (headers || {})[name] || null }, json: async () => { if (typeof body === "string") throw new Error("no JSON"); return body; } });
const window = {
  dispatchEvent() { return true; },
  setTimeout: (go) => setTimeout(go, 0),
  async fetch(path, init) {
    const headers = init.headers instanceof Headers ? Object.fromEntries(init.headers) : Object.fromEntries(Object.entries(init.headers || {}).map(([name, value]) => [name.toLowerCase(), value]));
    asked.push({ path: String(path).replace("https://wp.test", ""), headers, body: init.body });
    if (String(path).endsWith("/_azl/auth/token")) return reply(200, { signedIn: true, token: "T0", expiresIn: 900, user: { "user.id": 7 }, name: "Ann", mode: "passkeys" });
    return page.answers.shift() || reply(200, { columns: [{ name: "id" }, { name: "t" }], rows: [[1, "a"], [2, "b"]] });
  },
  location: { href: "https://wp.test/page", origin: "https://wp.test", pathname: "/page", search: "", assign() {} },
};
Object.assign(window, { window, Event: class { constructor(type) { this.type = type; } }, URL, Headers, Promise, Error, JSON, Object, Number, Date, Boolean, console, encodeURIComponent });
const context = vm.createContext(window);
const files = process.argv.slice(2);
for (const file of files) vm.runInContext(fs.readFileSync(file, "utf8"), context, { filename: file });
(async () => {
  const azl = window.azl, signIn = files.length > 1;
  const names = signIn ? ["account", "fetch", "signIn", "signOut", "sql", "user"] : ["sql"];
  assert.deepStrictEqual(Object.keys(azl).sort(), names, "every script has added its names and taken none away");
  const good = await azl.sql("0123456789ab", ["x"]);
  assert.strictEqual(JSON.stringify(good.objects()), JSON.stringify([{ id: 1, t: "a" }, { id: 2, t: "b" }]));
  const sent = asked.filter((one) => one.path === "/_azl/sql");
  assert.strictEqual(sent.length, 1);
  assert.strictEqual(sent[0].body, '{"handle":"0123456789ab","args":["x"]}');
  assert.strictEqual(sent[0].headers["content-type"], "application/json");
  assert.strictEqual(sent[0].headers.authorization, signIn ? "Bearer T0" : undefined, "the token of a visitor who signed in goes along");
  if (signIn) assert.strictEqual((await azl.user()).name, "Ann");
  // A full queue is waited for, twice; everything else is an error with its code, and is not sent again.
  const busy = () => reply(503, { error: "AZ_BUSY", message: "busy" }, { "Retry-After": "2" });
  page.answers = [busy(), busy()];
  assert.strictEqual((await azl.sql("a")).rows.length, 2);
  page.answers = [busy(), busy(), busy()];
  await assert.rejects(azl.sql("a"), (error) => error.code === "AZ_BUSY" && error.status === 503 && error.retryAfter === 2);
  for (const [answer, code] of [[reply(503, "a page"), "away"], [reply(502, "a page"), "away"], [reply(403, { error: "AZ_DENIED_HANDLE", message: "no" }), "AZ_DENIED_HANDLE"], [reply(200, "a page"), "away"], [reply(200, {}), "away"]]) {
    page.answers = [answer];
    await assert.rejects(azl.sql("a"), (error) => error.code === code);
    assert.strictEqual(page.answers.length, 0);
  }
  // The bar of the page hears of each statement, and that the site stays busy; a page without one works as before.
  const said = [];
  window.__azlBusy = { wait: (id) => said.push("wait " + id), done: (id) => said.push("done " + id), busy: (seconds) => said.push("busy " + seconds) };
  await azl.sql("a");
  page.answers = [busy(), busy(), busy()];
  await assert.rejects(azl.sql("a"));
  page.answers = [reply(403, { error: "AZ_DENIED_HANDLE", message: "no" })];
  await assert.rejects(azl.sql("a"));
  const id = (at) => said[at].split(" ")[1];
  assert.deepStrictEqual(said, ["wait " + id(0), "done " + id(0), "wait " + id(2), "done " + id(2), "busy 2", "wait " + id(5), "done " + id(5)]);
  assert.strictEqual(new Set([id(0), id(2), id(5)]).size, 3, "each statement has its own number");
  console.log("ok " + files.length);
})().catch((error) => { console.error(error); process.exit(1); });
