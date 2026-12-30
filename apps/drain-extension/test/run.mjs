#!/usr/bin/env node
// Tests of the drain extension, headless, on Linux (go-live rules: never on the Mac). No real account, no network but a server of its own on
// loopback. Run: CHROME=/path/to/chrome node test/run.mjs [OUT folder for the copied files]
//  1. the engine, the item runner and the recorder on fixture pages
//  2. the whole extension in a browser: consent, run, files on disk, pause, stop, going on, what the server was asked for
//  3. the extension on pages that are in the way: Stop at any moment, redirects, late and double frames, a page that works against it, a
//     recording on a list with delete buttons, and what the closed browser's profile holds
//  4. the background script alone: who may ask it for what, and the site access that goes back
//  5. the package: permissions, policy, words in both languages, no request and no delete anywhere in the source
// Names after the OUT folder run only those parts: package, background, pages, whole, or a case of part 3.
import fs from "node:fs";
import http from "node:http";
import os from "node:os";
import path from "node:path";
import vm from "node:vm";
import { createHash } from "node:crypto";
import { spawn } from "node:child_process";
import { fileURLToPath, pathToFileURL } from "node:url";

if (process.platform === "darwin") { console.error("Run this on the build host: it starts a browser."); process.exit(2); }
const EXT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const CHROME = process.env.CHROME;
if (!CHROME) { console.error("Set CHROME to a Chrome for Testing binary."); process.exit(2); }
const read = (f) => fs.readFileSync(path.join(EXT, f), "utf8");
const flow = (id) => JSON.parse(read(`flows/${id}.json`));
const SRC = ["words.js", "engine.js", "items.js", "overlay.js", "recorder.js"].map((f) => read("src/" + f)).join("\n");
const TMP = fs.mkdtempSync(path.join(os.tmpdir(), "drain-test-"));
const COPIED = process.argv[2] || path.join(TMP, "downloads");
let OUT = COPIED; // every part has a folder of its own in it; nothing in it is ever deleted
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

let pass = 0, failed = 0;
function check(name, cond, info) {
  if (cond) { pass++; console.log("  ok   " + name); }
  else { failed++; console.log("  FAIL " + name + (info !== undefined ? "  " + JSON.stringify(info).slice(0, 600) : "")); }
}
async function until(f, ms = 20000) {
  const end = Date.now() + ms;
  for (;;) { const v = await f(); if (v) return v; if (Date.now() > end) return null; await sleep(60); }
}

// ---------- the browser, over the debugging pipe ----------
async function startChrome(args = []) {
  const profile = fs.mkdtempSync(path.join(TMP, "profile-"));
  fs.mkdirSync(path.join(profile, "Default"), { recursive: true });
  fs.mkdirSync(OUT, { recursive: true });
  fs.writeFileSync(path.join(profile, "Default/Preferences"), JSON.stringify({ download: { default_directory: OUT, prompt_for_download: false } }));
  const proc = spawn(CHROME, ["--headless=new", "--no-sandbox", "--remote-debugging-pipe", `--user-data-dir=${profile}`, "--no-first-run", "--no-default-browser-check", "--disable-background-networking",
    "--disable-component-update", "--disable-sync", "--disable-gpu", "--window-size=1400,1000", "--lang=en-US", "--enable-unsafe-extension-debugging", ...args, "about:blank"], { stdio: ["ignore", "ignore", "pipe", "pipe", "pipe"] });
  let err = ""; proc.stderr.on("data", (d) => { err = (err + d).slice(-4000); });
  let id = 0, buf = Buffer.alloc(0); const pending = new Map(), listeners = [];
  proc.stdio[4].on("data", (d) => {
    buf = Buffer.concat([buf, d]);
    for (let at; (at = buf.indexOf(0)) >= 0; buf = buf.subarray(at + 1)) {
      const m = JSON.parse(buf.subarray(0, at).toString());
      if (m.id && pending.has(m.id)) { const p = pending.get(m.id); pending.delete(m.id); m.error ? p.rej(new Error(m.error.message)) : p.res(m.result); }
      else listeners.forEach((l) => l(m));
    }
  });
  const send = (method, params = {}, sessionId) => new Promise((res, rej) => { pending.set(++id, { res, rej }); proc.stdio[3].write(JSON.stringify({ id, method, params, sessionId }) + "\0"); });
  proc.on("exit", (code) => { for (const p of pending.values()) p.rej(new Error(`the browser ended (${code}): ${err}`)); });
  const targets = async () => (await send("Target.getTargets")).targetInfos;
  async function attach(targetId) {
    const { sessionId } = await send("Target.attachToTarget", { targetId, flatten: true });
    const s = (m, p) => send(m, p, sessionId);
    await s("Page.enable"); await s("Runtime.enable"); await s("DOM.enable");
    return {
      targetId, s,
      // each address waits for its own load: the blank page in between makes a change of only the #fragment a real load
      async open(url) {
        for (const to of ["about:blank", url]) {
          const loaded = new Promise((res) => { const l = (m) => { if (m.sessionId === sessionId && m.method === "Page.loadEventFired") { listeners.splice(listeners.indexOf(l), 1); res(); } }; listeners.push(l); });
          await s("Page.navigate", { url: to });
          await loaded;
        }
        const at = await until(() => this.eval(`return location.href === ${JSON.stringify(url)} && document.readyState === "complete"`));
        if (!at) throw new Error("did not open " + url);
      },
      async eval(body) {
        const r = await s("Runtime.evaluate", { expression: `(async () => { ${body} })()`, awaitPromise: true, returnByValue: true });
        if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description || r.exceptionDetails.text);
        return r.result.value;
      },
      async at(x, y) { for (const type of ["mousePressed", "mouseReleased"]) await s("Input.dispatchMouseEvent", { type, x, y, button: "left", clickCount: 1 }); },
      async click(sel) {
        const box = await this.eval(`const e = document.querySelector(${JSON.stringify(sel)}); if (!e) return null; e.scrollIntoView({ block: "center" }); const b = e.getBoundingClientRect(); return [b.x + b.width / 2, b.y + b.height / 2];`);
        if (!box) throw new Error("no " + sel);
        await this.at(...box);
      },
      // The panels' roots are closed to the page; the debugger sees them, in every frame.
      async panels(id = "drain-overlay") {
        const { root } = await s("DOM.getDocument", { depth: -1, pierce: true });
        const attr = (n, k) => { const at = n.attributes || []; for (let i = 0; i < at.length; i += 2) if (at[i] === k) return at[i + 1]; return undefined; };
        const all = (n) => [n, ...[...(n.children || []), ...(n.shadowRoots || []), ...(n.contentDocument ? [n.contentDocument] : [])].flatMap(all)];
        return all(root).filter((n) => attr(n, "id") === id).map((host) => {
          const mine = all(host), textOf = (n) => (n.children || []).filter((t) => t.nodeType === 3).map((t) => t.nodeValue).join("");
          const get = (cls) => { const n = mine.find((x) => attr(x, "class") === cls); return n ? { text: textOf(n), hidden: attr(n, "hidden") !== undefined, nodeId: n.nodeId } : null; };
          return { main: get("m"), sub: get("s"), go: get("go"), pause: get("ps"), stop: get("x"), side: get("sd"), pick: get("pk"), skip: get("sk"), save: get("sv"), close: get("cl"), smaller: get("sm"), larger: get("lg"), rows: get("ok"),
            words: mine.filter((n) => n.nodeType === 3).map((n) => n.nodeValue).join(" ") };
        });
      },
      async overlay() { return (await this.panels())[0] || null; },
      // The person's click on a button of a panel. The panel may be drawn anew in between.
      async press(which, id) {
        const b = await until(async () => { const x = (await this.panels(id))[0]?.[which]; return x && !x.hidden ? x : null; }, 8000);
        if (!b) throw new Error("no button " + which);
        for (let i = 0; ; i++) {
          try {
            const now = (await this.panels(id))[0][which];
            const { model } = await s("DOM.getBoxModel", { nodeId: now.nodeId });
            const q = model.content; await this.at((q[0] + q[4]) / 2, (q[1] + q[5]) / 2); return;
          } catch (e) { if (i > 10) throw e; await sleep(80); }
        }
      },
    };
  }
  return {
    send, targets, attach,
    async page(url = "about:blank") { const { targetId } = await send("Target.createTarget", { url }); return attach(targetId); },
    async find(test, ms) { const t = await until(async () => (await targets()).find((x) => x.type === "page" && test(x.url)), ms); return t ? attach(t.targetId) : null; },
    profile,
    async close() { const gone = new Promise((r) => proc.once("exit", r)); send("Browser.close").catch(() => {}); await Promise.race([gone, sleep(5000)]); proc.kill(); },
  };
}

// ---------- 1. on fixture pages ----------
const fixture = (f, hash = "") => pathToFileURL(path.join(EXT, "test/fixtures", f)).href + (hash ? "#" + hash : "");
const runSteps = (f, mode, extra = "") => `${SRC}
  const flow = ${JSON.stringify(f)}, events = [];
  const ov = new DrainOverlay.Overlay(document, { service: "test" });
  const m = new DrainEngine.StepMachine(flow, { mode: ${JSON.stringify(mode)}, timeoutScale: 0.1, onEvent: (ev) => { ov.handle(ev); events.push(ev.type); ${extra} } });
  const res = await m.run();
  return { res, state: window.__state(), events, overlay: ov.text(), gateAtUser: window.__gateAtUser };`;
const runItems = (f, opts = {}) => `${SRC}
  const flow = ${JSON.stringify(f)}; let stored = ${JSON.stringify(opts.stored || null)};
  const saved = [], seq = [], asked = [];
  const answers = ${JSON.stringify(opts.answers || null)};
  const r = new DrainItems.ItemRunner(flow, { timeoutScale: 0.5, throttleScale: ${opts.throttle ?? 0.002}, limit: ${opts.limit || 0}, maxIdle: ${opts.maxIdle || 0}, folder: "20261221-100000",
    store: { get: async () => stored && JSON.parse(JSON.stringify(stored)), set: async (s) => { stored = JSON.parse(JSON.stringify(s)); } },
    save: async (blob, name) => { const own = window.__saveHook?.(name, blob); if (own) return own; saved.push({ name, text: await blob.text(), size: blob.size }); return { ok: true, size: blob.size, file: name.split("/").pop() }; },
    fetch: answers ? async (u, o) => { asked.push(u); (window.__asks ||= []).push([performance.now(), o.credentials, o.redirect, o.referrerPolicy, !!o.signal]); const a = answers.shift() || { status: 200 }; return new Response(a.body ?? "From: a@example.org\\r\\n\\r\\nx", { status: a.status, headers: a.headers || {} }); } : undefined,
    behind: () => !!window.__behind,
    onEvent: (ev) => { seq.push([ev.type, ev.id ?? ev.total ?? ev.seconds ?? null]); ${opts.extra || ""} } });
  window.__r = r;
  const res = await r.run();
  return { status: res.status, reason: res.reason, kept: stored, stored: res.state, saved, seq, asked, requests: r.requests, asks: window.__asks || [], trash: window.__trash || [], inbox: window.__inbox || [], clicks: window.__opened };`;

async function pages() {
  const c = await startChrome(["--allow-file-access-from-files"]);
  const p = await c.page();
  const takeout = flow("google-takeout"), owa = flow("outlook-web-mail"), notes = flow("icloud-notes");
  const good = (s) => s.products.every(Boolean) && s.dest === "email" && s.freq === "once" && s.ftype === ".zip" && s.fsize === "50 GB" && s.progress;

  console.log("Google Takeout, steps");
  await p.open(fixture("takeout.html"));
  let r = await p.eval(runSteps(takeout, "auto"));
  check("auto: every choice set, one export requested", r.res.status === "done" && good(r.state) && r.state.clicks.filter((x) => x === "create").length === 1, r);
  check("the overlay says it is done", r.overlay.startsWith("Done."), r.overlay);
  await p.open(fixture("takeout.html", "renamed"));
  r = await p.eval(runSteps(takeout, "auto"));
  check("found by the words alone", r.res.status === "done" && good(r.state) && r.res.log.filter((l) => l.how).every((l) => l.how.startsWith("text")), r.res);
  await p.open(fixture("takeout.html", "slow"));
  r = await p.eval(runSteps(takeout, "auto", `if (ev.type === "step" && ev.id === "create") m.stop();`));
  check("Stop before the last step: no export requested", r.res.status === "stopped" && !r.state.clicks.includes("create"), r);
  await p.open(fixture("takeout.html", "reauth"));
  r = await p.eval(`window.__gate = false; setTimeout(() => { window.__gateAtUser = window.__gate; document.getElementById("pwok").click(); }, 2500);` + runSteps(takeout, "auto", `if (ev.type === "gate") window.__gate = true;`));
  check("a password field: the run waits for the person", r.gateAtUser === true && r.res.status === "done", r);
  await p.open(fixture("takeout.html"));
  r = await p.eval(runSteps(takeout, "guide", `if (ev.type === "guide") { const s = flow.steps.find((x) => x.id === ev.step); setTimeout(() => m.act(s, ev.el), 40); }`));
  check("guide: the person clicks each marked control", r.res.status === "done" && r.res.log.filter((l) => l.action === "user").length === 7, r.res);
  r = await p.eval(`${SRC}
    document.body.insertAdjacentHTML("beforeend", '<input id="f" value="my secret"><input id="g" type="button" value="Go">');
    return [DrainEngine.nameOf(document.getElementById("f")), DrainEngine.nameOf(document.getElementById("g"))];`);
  check("what is typed into a field is never read", r[0] === "" && r[1] === "Go", r);

  console.log("Outlook on the web, item by item");
  await p.open(fixture("outlook.html"));
  r = await p.eval(runItems(owa));
  check("10 counted before the first is copied, 10 copied", r.status === "done" && r.seq[0][0] === "count" && r.seq[0][1] === 10 && r.saved.filter((s) => s.name.endsWith(".eml")).length === 10, r);
  check("nothing changed at the service", r.trash.length === 0 && r.inbox.length === 10);
  const index = JSON.parse(r.saved.find((s) => s.name === "drain.json").text);
  check("the list names every file with its size", index.format === "azlin.drain" && index.total === 10 && index.done === 10 && index.files.every((f) => r.saved.some((s) => s.name === f.name && s.size === f.size)), index);
  await p.open(fixture("outlook.html", "bad=m3"));
  r = await p.eval(runItems(owa));
  check("a broken message is named and the run goes on", r.status === "done" && r.stored.failed.length === 1 && r.stored.failed[0].id === "m3" && r.stored.done.length === 9, r.stored);
  await p.open(fixture("outlook.html"));
  r = await p.eval(`window.__saveHook = (name, blob) => name === "m2.eml" ? { ok: true, size: blob.size - 1 } : null;` + runItems(owa));
  check("the browser keeps no title of an item, and no list after the end", r.kept.done.length === 0 && r.kept.failed.length === 0, r.kept);
  check("a file that is short on the disk does not count as copied", r.stored.failed.some((f) => f.id === "m2" && /not saved/.test(f.reason)) && !r.stored.done.includes("m2"), r.stored);
  await p.open(fixture("outlook.html"));
  r = await p.eval(`window.__saveHook = (name) => name.endsWith(".eml") ? { ok: false, error: "disk full" } : null;` + runItems(owa));
  check("five failures in a row stop the run", r.status === "failed" && r.stored.failed.length === 5 && r.stored.done.length === 0, r);
  await p.open(fixture("outlook.html"));
  const first = await p.eval(runItems(owa, { extra: `if (ev.type === "copied" && ev.done === 4) window.__r.stop();` }));
  await p.open(fixture("outlook.html"));
  r = await p.eval(runItems(owa, { stored: first.kept }));
  check("a stopped run goes on where it was", first.status === "stopped" && first.stored.done.length === 4 && r.status === "done" && r.saved.filter((s) => s.name.endsWith(".eml")).length === 6 && r.stored.done.length === 10, r.stored);
  check("its list then has the files of both parts", JSON.parse(r.saved.find((s) => s.name === "drain.json").text).files.length === 10);
  await p.open(fixture("outlook.html"));
  r = await p.eval(runItems({ ...owa, throttle: { minMs: 200, jitterMs: 0 } }, { throttle: 1, limit: 3, extra: `(window.__t ||= []).push([ev.type, performance.now()]);` }).replace("return { status: res.status", "return { t: window.__t, status: res.status"));
  const times = r.t.filter(([t]) => t === "copied").map(([, at]) => at);
  check("the pause between two items is kept, a test run ends after 3", r.status === "limit" && times.length === 3 && times[1] - times[0] >= 190 && times[2] - times[1] >= 190, times);
  // the fixture's links hold the mail itself; here they lead to the site, so that its answers can be tested
  const linked = `document.querySelectorAll("a[data-drain=download]").forEach((a, i) => a.setAttribute("href", "https://outlook.live.com/m/" + i));`;
  await p.open(fixture("outlook.html"));
  r = await p.eval(linked + runItems(owa, { limit: 1, answers: [{ status: 429, headers: { "retry-after": "7" } }, { status: 200 }] }));
  check("429: the pause the site asks for, then again", r.status === "limit" && r.requests === 2 && r.seq.some(([t, s]) => t === "slow" && s === 7) && r.stored.done.length === 1, r);
  await p.open(fixture("outlook.html"));
  r = await p.eval(linked + runItems(owa, { answers: [{ status: 429 }, { status: 503 }, { status: 429 }] }));
  check("the third time ends the run", r.status === "failed" && r.requests === 3 && /longer pause/.test(r.reason), r);
  await p.open(fixture("outlook.html"));
  r = await p.eval(linked + runItems({ ...owa, throttle: { minMs: 0, jitterMs: 0, fileMs: 0 } }, { limit: 1, throttle: 1, answers: [{ status: 429, headers: { "retry-after": "2" } }, { status: 200 }] }));
  check("the pause is really kept", r.asks.length === 2 && r.asks[1][0] - r.asks[0][0] >= 1980, r.asks);
  check("a request sends the sign-in only to the page's own site, follows nothing, can be ended", r.asks.every((a) => a.slice(1).join() === "same-origin,error,same-origin,true"), r.asks);
  await p.open(fixture("outlook.html"));
  r = await p.eval(linked + runItems(owa, { answers: [{ status: 429, headers: { "retry-after": "3600" } }, { status: 200 }] }));
  check("a pause of an hour ends the run at once", r.status === "failed" && r.requests === 1 && /3600 s/.test(r.reason), r);
  await p.open(fixture("outlook.html"));
  r = await p.eval(linked + runItems(owa, { limit: 1, answers: [{ status: 503, headers: { "retry-after": new Date(Date.now() + 90_000).toUTCString() } }, { status: 200 }] }));
  check("a pause that is a date is read as one", r.seq.some(([t, s]) => t === "slow" && s > 60 && s <= 91) && r.stored.done.length === 1, r.seq);
  await p.open(fixture("outlook.html"));
  r = await p.eval(linked + runItems(owa, { limit: 1, answers: [{ status: 200, headers: { "content-length": String(41 * 1024 * 1024) } }] }));
  check("a file that says it is larger than 40 MB is not taken", r.stored.failed[0]?.reason === "larger than 40 MB", r.stored);
  await p.open(fixture("outlook.html"));
  r = await p.eval(linked + runItems(owa, { limit: 1, answers: [{ status: 200, body: "BIG" }] }).replace('new Response(a.body ??', 'new Response(a.body === "BIG" ? new Uint8Array(41 * 1024 * 1024) : a.body ??'));
  check("nor one that does not say it", r.stored.failed[0]?.reason === "larger than 40 MB", r.stored);
  await p.open(fixture("outlook.html"));
  r = await p.eval(linked.replace("outlook.live.com/m/", "evil.example/") + runItems(owa, { answers: [] }));
  check("a link to another site is not asked for", r.asked.every((u) => u.startsWith("data:")) && r.requests === 0 && r.stored.failed.length === 4 && r.stored.failed.every((f) => f.reason === "on another site"), r);

  console.log("iCloud Notes, item by item");
  await p.open(fixture("icloud-notes.html"));
  r = await p.eval(runItems(notes));
  const n4 = JSON.parse(r.saved.find((s) => s.name === "n-004.note.json").text);
  check("5 notes with title, folder, dates and text", r.status === "done" && r.stored.done.length === 5 && n4.title === "Reise" && n4.folder === "Projekte/2026" && n4.created === "2026-01-05T07:00:00Z" && n4.bodyHtml.includes("Zug 08:12"), n4);
  // one note with 205 files: at most 200 are asked for, one after the other with a pause, the rest is named
  await p.open(fixture("icloud-notes.html"));
  const many = `window.__NOTES[0].body = "<p>x</p>" + Array.from({ length: 205 }, (_, i) => '<a download="' + i + '.png" href="https://www.icloud.com/f/' + i + '">f</a>').join(""); document.querySelector("[data-note-id]").click(); await new Promise((r) => setTimeout(r, 100));`;
  r = await p.eval(many + runItems(notes, { limit: 1, answers: Array.from({ length: 210 }, () => ({ status: 200, body: "F" })) }));
  const note1 = JSON.parse(r.saved.find((s) => s.name === "n-001.note.json")?.text || "{}");
  check("at most 200 files of one note, the others are named", r.requests === 200 && note1.files?.length === 200 && note1.missing?.length === 5 && /more than 200/.test(note1.missing[0].reason), [r.requests, note1.missing]);
  await p.open(fixture("icloud-notes.html"));
  r = await p.eval(many.replace("205", "4") + runItems({ ...notes, list: { ...notes.list, scrollMs: 0 }, throttle: { minMs: 0, jitterMs: 0, fileMs: 150 } }, { limit: 1, throttle: 1, answers: Array.from({ length: 4 }, () => ({ status: 200, body: "F" })) }));
  check("a pause between two files too", r.asks.length === 4 && r.asks.slice(1).every((a, i) => a[0] - r.asks[i][0] >= 140), r.asks);
  await p.open(fixture("icloud-notes.html"));
  r = await p.eval(runItems({ ...notes, list: { ...notes.list, scrollMs: 300 } }, { throttle: 1, limit: 1, extra: `if (ev.type === "count") window.__first = performance.now();` }).replace("const res = await r.run();", `const t0 = performance.now(); const res = await r.run(); window.__opened = window.__first - t0;`));
  check("a test run counts no further than it needs", r.seq[0][1] === 3 && r.clicks < 650, r.seq[0]);
  await p.open(fixture("icloud-notes.html"));
  r = await p.eval(runItems({ ...notes, list: { ...notes.list, scrollMs: 1500, loadMoreMs: 200 }, throttle: { minMs: 0, jitterMs: 0 } }, { throttle: 1, extra: `if (ev.type === "count") { window.__first = performance.now(); window.__r.stop(); }` }).replace("const res = await r.run();", `const t0 = performance.now(); const res = await r.run(); window.__opened = window.__first - t0;`));
  check("a full count scrolls a page at a time, with a pause", r.seq[0][1] === 5 && r.clicks >= 2980, [r.seq[0], r.clicks]);

  console.log("A list with delete buttons");
  const listOf = (rows) => `document.body.innerHTML = '<div id="l"></div><div id="e"></div>'; window.__trash = []; window.__inbox = [];
    ${JSON.stringify(rows)}.forEach((t, i) => { const r = document.createElement("div"); r.innerHTML = "<div></div><div role='button' aria-label='Delete'></div><span title='L\u00f6schen'>x</span>"; r.firstChild.textContent = t;
      r.onclick = () => { window.__inbox.push(t); document.getElementById("e").innerHTML = "<h1>" + t + "</h1><p>text " + i + "</p>"; };
      for (const b of [r.children[1], r.children[2]]) b.onclick = (e) => { e.stopPropagation(); window.__trash.push(t); r.remove(); }; document.getElementById("l").append(r); });`;
  const wide = (itemSelector) => ({ ...notes, list: { ...notes.list, containerSelector: "#l", itemSelector, idAttr: null, loadMoreMs: 100 }, extract: { ...notes.extract, paneSelector: "#e", paneIdAttr: undefined, fields: { title: { selector: "h1" }, bodyHtml: { selector: "p", prop: "html" } } } });
  r = await p.eval(listOf(["Alpha", "Beta", "Gamma"]) + runItems(wide("#l div, #l span")));
  check("a selector that also finds the delete buttons: nothing is opened, the recording has to be made again", r.trash.length === 0 && r.inbox.length === 0 && r.status === "failed" && /record it again/.test(r.reason), r);
  r = await p.eval(listOf(["Alpha", "Beta", "Gamma"]) + runItems(wide("#l > div > *")));
  check("nor one that finds only the parts of the rows", r.trash.length === 0 && r.inbox.length === 0 && r.status === "failed" && /record it again/.test(r.reason) && r.stored.failed.length === 6 && r.stored.failed.every((f) => f.reason.startsWith("not opened: ")), r.stored);
  r = await p.eval(listOf(["Alpha", "Beta", "Gamma", "Delta"]) + `document.querySelectorAll("#l > div").forEach((e, i) => { if (i) [...e.children].slice(1).forEach((c) => c.remove()); });` + runItems(wide("#l > div > *")));
  check("a few parts among the rows are not opened, and named", r.trash.length === 0 && r.stored.done.length === 4 && r.stored.failed.length === 2 && r.stored.failed.every((f) => f.reason.startsWith("not opened: ")), r.stored);
  r = await p.eval(listOf(["Alpha", "Delete", "Gamma"]) + runItems(wide("#l > div")));
  check("a note called \u201cDelete\u201d is a row like any other: it has more in it than the word", r.trash.length === 0 && r.stored.done.length === 3, r.stored);
  r = await p.eval(`${SRC} document.body.innerHTML = '<div id="l"></div>'; const l = document.getElementById("l");
    const said = (html, sel, control) => { l.innerHTML = html; const rows = [...l.querySelectorAll(sel)]; return rows.map((e) => DrainItems.notRows(rows, control).get(e)?.[0] || "row").join(); };
    const line = (h) => '<div style="height:20px">' + h + '</div>', each = (f) => [1, 2, 3].map(f).join("");
    return {
      buttons: said(line('<button>Note 1</button>') + line('<button>Delete these old files, a long list of everything that can go</button>') + line('<button>Delete note</button>') + line('<button>Notiz l\u00f6schen</button>') + line('<button></button>') + line('<button>\u00d7</button>'), "button", true),
      pairs: said(each((i) => line('<button>Note ' + i + '</button><button>Star ' + i + '</button>')), "button", true),
      links: said(each((i) => line('<a href="#">Note ' + i + '</a> <a href="#" title="Delete note">\u00d7</a>')), "a", false),
      spans: said(each((i) => line('<span>Note ' + i + '</span> <span title="Notiz l\u00f6schen">\u00d7</span>')), "span", false),
      flat: said(each((i) => '<button>Note ' + i + '</button><button>\u00d7</button>'), "button", true),
      below: said(each((i) => line("Note " + i) + line("Star")), "div", false),
      under: said(each((i) => '<div>' + line('<a href="#">Note ' + i + '</a>') + line('<a href="#">Delete <span>Note ' + i + '</span></a>') + '</div>').replaceAll('<div style="height:20px"><a', '<p style="margin:0;height:20px"><a').replaceAll("</a></div>", "</a></p>"), "p", false),
      more: said(each((i) => '<div>' + line("Note " + i) + line("Weg mit Note " + i) + "</div>"), "div > div > div", false),
      alike: said(line("Trip") + line("Trip to Rome") + line("Berlin") + line("Berlin food"), "div", false),
      two: said(line("A") + line("Same") + line("B b") + line("Same"), "div", false),
      label: said(line('<a href="#" title="Delete Trip">\u00d7</a>') + line('<a href="#" title="Trip home">Trip home</a>'), "a", false),
      three: said(line("Aa") + line("Same") + line("Bb") + line("Same") + line("Cc") + line("Same"), "div", true).replace(/^/, l.children.length + ":"),
      twice: said(line("Alpha") + line("New note, empty") + line("New note, empty") + line("Beta") + line("New note, empty"), "div", false),
      groups: said(each((i) => "<section>" + line("Note " + i + "a") + line("Note " + i + "b") + "</section>"), "section > div", false),
      parts: said(line('Note<i class="icon trash">x</i>') + line("Note 2"), "div,i", false),
      said: said('<div style="height:20px" aria-label="Move to Berlin, 19 December">Move to Berlin <b>19 December</b></div><div style="height:20px">please delete this note, she said</div>', "#l > div", false),
      plain: said('<div role="button">Note</div>', "div", false),
    };`);
  check("what is no row: called Delete, without a name, beside another, the same in every row, a part of a row", JSON.stringify(r) === JSON.stringify({
    buttons: "row,row,called,called,nameless,nameless", pairs: "beside,beside,beside,beside,beside,beside", links: "row,called,row,called,row,called", spans: "row,called,row,called,row,called",
    flat: "beside,nameless,beside,nameless,beside,nameless", below: "row,everywhere,row,everywhere,row,everywhere", under: "row,called,row,called,row,called", more: "everywhere,everywhere,everywhere,everywhere,everywhere,everywhere", alike: "row,row,row,row", two: "nameless,row,row,row", label: "called,row", three: "6:row,everywhere,row,everywhere,row,everywhere", twice: "row,row,row,row,row", groups: "row,row,row,row,row,row", parts: "row,called,row", said: "row,row", plain: "button" }), r);
  r = await p.eval(listOf(["Alpha", "Beta"]) + runItems(wide("#l [role=button]")));
  check("a list of nothing but buttons opens nothing", r.trash.length === 0 && r.inbox.length === 0 && r.stored.done.length === 0 && r.seq[0][1] === 0, r);

  r = await p.eval(`${SRC} try { new DrainItems.ItemRunner({ ...${JSON.stringify(notes)}, trash: {} }, {}); return "made"; } catch (e) { return e.message; }`);
  check("a flow that names a trash is refused", /only copies/.test(r), r);

  console.log("Recording");
  await p.open(fixture("icloud-notes.html", "plain"));
  await p.eval(`${SRC}
    const rec = new DrainRecorder.Recorder(${JSON.stringify(notes)}); window.__rec = rec; window.__panel = new DrainRecorder.RecordPanel(rec, {});
    window.__got = []; for (const t of ["pointerdown", "mousedown", "pointerup", "mouseup", "click"]) document.querySelector(".list").addEventListener(t, () => window.__got.push(t));`);
  const row2 = ".list [role=listitem]:nth-child(2)";
  check("nor does one on the recorder's own panel", await p.eval(`for (const b of ["pick", "skip"]) window.__panel.parts[b].click(); return window.__rec.armed === null && !("item" in window.__rec.picked)`));
  await p.eval(`document.querySelector("${row2}").setAttribute("aria-label", "My private title"); window.__rec.arm(); document.querySelector("${row2}").click();`);
  check("a click a script makes picks nothing", await p.eval(`return !window.__rec.choosing && window.__rec.armed === "item"`));
  await until(() => p.eval(`return window.__opened > 0`)); // the page opened the note, a moment after that click
  await p.eval(`window.__got = []; window.__opened = 0;`);
  await p.click(row2); await sleep(100);
  check("a pick opens nothing at the service, and the page sees none of it", (await p.eval(`return [window.__opened, window.__got.length, window.__rec.choosing.rows.length]`)).join() === "0,0,3", await p.eval(`return [window.__opened, window.__got]`));
  check("the rows are marked before they count", await p.eval(`return window.__rec.marked.length === 3 && !("item" in window.__rec.picked) && [...document.querySelectorAll(".list > *")].every((e) => e.style.outline)`));
  await p.eval(`window.__rec.confirm()`);
  check("after the choice the marks are gone", await p.eval(`return [...document.querySelectorAll(".list > *")].every((e) => !e.style.outline)`));
  await p.click(row2); await sleep(100);
  const choice = {};
  for (const [key, sel] of [["pane", ".editor .content div"], ["title", ".editor .ttl"], ["bodyHtml", ".editor .content div"], ["folder", ".sidebar .folder"], ["created", ".editor .cr"], ["modified", ".editor .md"]]) {
    await p.eval(`document.querySelector("${sel}").setAttribute("aria-label", "My private title"); window.__rec.arm();`);
    await p.click(sel); await sleep(60);
    choice[key] = await p.eval(`const c = window.__rec.choosing; const e = c.rows[0]; window.__rec.confirm(); return c.rows.length + " " + e.className;`);
  }
  check("a paragraph that is pointed at stands for the whole text, and for the whole note", choice.pane === "1 editor" && choice.bodyHtml === "1 content" && choice.title === "1 ttl" && choice.created === "1 cr", choice);
  const rec = await p.eval(`const f = window.__rec.result(); window.__rec.detach(); return f;`);
  check("a recording holds selectors, none of the person's words", !/private|Ideen|Projekte/.test(JSON.stringify(rec)) && rec.extract?.fields.folder?.global && rec.list.idAttr === "data-rid", rec);
  await p.open(fixture("icloud-notes.html", "plain"));
  const used = await p.eval(`${SRC} return DrainEngine.withRecording(${JSON.stringify(notes)}, ${JSON.stringify(rec)});`);
  r = await p.eval(runItems(used, { limit: 3 }));
  const got = r.saved.filter((s) => s.name.endsWith(".note.json")).map((s) => JSON.parse(s.text));
  check("the recorded flow copies three notes right", r.status === "limit" && got.map((n) => n.id).join() === "n-001,n-002,n-003" && got[1].title === "Ideen" && got[1].folder === "Projekte" && got[1].created === "2025-04-11T10:00:00Z", r);
  // a recording that took only one paragraph
  await p.open(fixture("icloud-notes.html", "plain"));
  await p.eval(`window.__NOTES[0].body = "<div>Einkauf</div><p>" + "Milch und Brot ".repeat(9) + "</p>";`);
  r = await p.eval(runItems({ ...used, extract: { ...used.extract, fields: { ...used.extract.fields, bodyHtml: { selector: ".content > div", prop: "html" } } } }, { limit: 1 }));
  check("text outside the recorded area is counted in the note and said at the end", Math.abs(JSON.parse(r.saved[0].text).beside - 134) < 3 && r.reason === "1 show text outside the recorded area", r);
  await p.open(fixture("icloud-notes.html", "plain"));
  await p.eval(`window.__NOTES[1].title = "Another one"; for (const n of window.__NOTES) if (n.id === "n-003") { const late = n.body; n.body = '<div id="late"></div>'; const o = new MutationObserver(() => { const e = document.getElementById("late"); if (e && !e.dataset.on) { e.dataset.on = 1; setTimeout(() => { e.innerHTML = late; }, 700); } }); o.observe(document.body, { childList: true, subtree: true }); }`);
  r = await p.eval(runItems(used, { limit: 3 }));
  check("a page that shows another item than the list: not copied, and said", r.stored.failed.length === 1 && r.stored.failed[0].id === "n-002" && /another item/.test(r.stored.failed[0].reason), r.stored);
  r.ids = await p.eval(`${SRC} const b = DrainItems.ItemRunner.belongs; return [b(["Note 12", "Yesterday"], "Note 1"), b(["Protokoll Team 10.12."], "Protokoll Team 3.12."), b(["Note 1", "19.12."], "Note 1"), b(["19.12. Note 1, some text"], "Note 1"), b(["Shopping for the hol\u2026"], "Shopping for the holidays"), b(["x"], "")];`);
  check("a title belongs to its row as a whole", r.ids.join() === "false,false,true,true,true,", r.ids);
  r.dates = await p.eval(`${SRC} const d = (s) => { const v = DrainItems.isoDate(s), t = new Date(v); return /^\\d{4}-.*Z$/.test(v || "") ? [t.getFullYear(), t.getMonth() + 1, t.getDate(), t.getHours(), t.getMinutes()].join("-") : v; };
    return ["December 19, 2025 at 10:32 AM", "19. Dezember 2025 um 22:05 Uhr", "3.12.25, 9:07", "2025-12-19", "Dec 1, 2025 12:15 am", "10:32 April 2, 2026", "Yesterday, 10:32", "12/3/2025", "31. Februar 2026", null, "2 days ago, December 19, 2025", "Created March 3, 2024, edited December 19, 2025", "Freitag, 19. Dezember 2025, 10.32 Uhr", "25:61 Dec 1, 2025"].map(d);`);
  check("a date as the page says it becomes a moment, or stays as it is", JSON.stringify(r.dates) === JSON.stringify(["2025-12-19-10-32", "2025-12-19-22-5", "2025-12-3-9-7", "2025-12-19-12-0", "2025-12-1-0-15", "2026-4-2-10-32", "Yesterday, 10:32", "12/3/2025", "31. Februar 2026", null, "2 days ago, December 19, 2025", "Created March 3, 2024, edited December 19, 2025", "2025-12-19-10-32", "25:61 Dec 1, 2025"]), r.dates);
  check("a text that comes a moment later is waited for", JSON.parse(r.saved.find((s) => s.name === "n-003.note.json").text).bodyHtml.includes("Leer bis auf Titel"), r.saved);
  await p.open(fixture("icloud-notes.html", "plain"));
  r = await p.eval(`${SRC} document.body.innerHTML = '<div id="q"><div>1</div><div><i>a</i><i>b</i></div><div><i>a</i><i>b</i></div></div>'; const e = document.querySelectorAll("#q i")[3], q = document.getElementById("q");
    return [document.querySelector(DrainRecorder.cssFor(e)) === e, q.querySelector(DrainRecorder.cssInside(q, "#q", e)) === e];`);
  check("a selector always finds the element it was made for", r.join() === "true,true", r);
  await p.open(fixture("icloud-notes.html"));
  r = await p.eval(`window.__NOTES[0].folder = "December 19, 2025 at 10:32 AM"; window.__NOTES[1].folder = "Yesterday, 10:32";` + runItems({ ...notes, extract: { ...notes.extract, fields: { ...notes.extract.fields, created: { selector: "[data-drain='note-folder']" } } } }, { limit: 2 }));
  r.created = r.saved.filter((s) => s.name.endsWith(".note.json")).map((s) => JSON.parse(s.text).created);
  check("a note holds the date as a moment, or in the words of the page", /^2025-12-(18|19)T.*Z$/.test(r.created[0]) && r.created[1] === "Yesterday, 10:32", r.created);
  await p.open(fixture("icloud-notes.html"));
  r = await p.eval(`window.__NOTES[0].body = "Loading\u2026"; window.__NOTES[1].body = "Loading ramp, second door";` + runItems({ ...notes, extract: { ...notes.extract, textMs: 600 } }, { limit: 2 }));
  r.empty = r.saved.filter((s) => s.name.endsWith(".note.json")).map((s) => !!JSON.parse(s.text).empty);
  check("a word that says that the page loads is no text", r.empty.join() === "true,false" && r.reason === "1 without a text", [r.empty, r.reason]);
  // a list that draws only what is in view, and of which most is copied already: the way down to the rest is long
  r = await p.eval(`document.body.innerHTML = '<div id="l" style="height:120px;overflow:auto;position:relative"><div style="height:3000px"></div></div><div id="e"></div>'; const l = document.getElementById("l");
    const draw = () => { l.querySelectorAll("p").forEach((e) => e.remove()); const from = Math.floor(l.scrollTop / 30); for (let i = from; i < Math.min(100, from + 5); i++) { const r = document.createElement("p"); r.style = "margin:0;position:absolute;height:30px;top:" + i * 30 + "px"; r.setAttribute("data-k", "x-" + i); r.textContent = "Note " + i; r.onclick = () => { document.getElementById("e").innerHTML = "<h1>Note " + i + "</h1><p>text " + i + "</p>"; }; l.append(r); } };
    l.addEventListener("scroll", draw); draw();` + runItems({ ...notes, list: { ...notes.list, containerSelector: "#l", itemSelector: "#l > p", idAttr: "data-k", loadMoreMs: 300 }, extract: { ...notes.extract, paneSelector: "#e", paneIdAttr: undefined, fields: { title: { selector: "h1" }, bodyHtml: { selector: "p", prop: "html" } } } },
      { stored: { flowId: "icloud-notes", folder: "20261221-100000", started: "", done: Array.from({ length: 97 }, (_, i) => "x-" + i), files: [], failed: [], total: 100 }, maxIdle: 6 }));
  check("Continue gets past any number of pages that are copied already, in such a list", r.status === "done" && r.stored.done.length === 100 && r.saved.filter((s) => s.name.endsWith(".note.json")).length === 3, [r.status, r.reason, r.stored?.done.length]);
  // the same in a list that keeps its rows
  await p.open(fixture("icloud-notes.html"));
  await p.eval(`window.__NOTES.splice(0, 9, ...Array.from({ length: 60 }, (_, i) => ({ id: "x-" + i, title: "Note " + i, folder: "", c: "", m: "", body: "text " + i }))); const l = document.querySelector("[data-drain=notes-list]"); l.replaceChildren(); shown = 0; more();`);
  const most = { flowId: "icloud-notes", folder: "20261221-100000", started: "", done: Array.from({ length: 57 }, (_, i) => "x-" + i), files: [], failed: [], total: 60 };
  r = await p.eval(runItems({ ...notes, list: { ...notes.list, loadMoreMs: 300 } }, { stored: most, maxIdle: 6 }));
  check("Continue gets past any number of pages that are copied already", r.status === "done" && r.stored.done.length === 60 && r.saved.filter((s) => s.name.endsWith(".note.json")).length === 3, [r.status, r.reason, r.stored?.done.length]);
  await p.open(fixture("icloud-notes.html"));
  r = await p.eval(`window.__behind = true; setTimeout(() => { window.__still = window.__opened; window.__behind = false; }, 1500);` + runItems(notes, { limit: 2 }).replace("return { status:", "return { still: window.__still, status:"));
  check("while its tab is behind another one the run waits", r.still === 0 && r.stored.done.length === 2, [r.still, r.stored]);
  const foreign = { ...rec, match: ".*", hosts: ["evil.example"], maxPerRun: 1e9, throttle: { minMs: 0, jitterMs: 0, fileMs: 0 }, download: { source: "link", kind: "eml" }, service: "x", trash: {}, list: { ...rec.list, scrollMs: 0, loadMoreMs: 0 }, extract: { ...rec.extract, timeoutMs: 1e9, fields: { ...rec.extract.fields, secret: { selector: "input", attr: "value" } } } };
  const kept = await p.eval(`${SRC} return DrainEngine.withRecording(${JSON.stringify(notes)}, ${JSON.stringify(foreign)});`);
  check("a recording changes no address, no host, no pace, no cap and adds no field", ["match", "hosts", "maxPerRun", "throttle", "download", "service", "trash"].every((k) => JSON.stringify(kept[k]) === JSON.stringify(notes[k])) &&
    kept.list.scrollMs === notes.list.scrollMs && kept.list.loadMoreMs === notes.list.loadMoreMs && kept.extract.timeoutMs === notes.extract.timeoutMs && !kept.extract.fields.secret && kept.list.itemSelector === rec.list.itemSelector, kept);
  r = await p.eval(`${SRC} document.body.innerHTML = '<ul id="u"><li data-title="Diary1">Diary1 long</li><li data-title="Diary2">Diary2 short</li></ul><ul id="v"><li data-title="Letter 7" data-k="a-17">x</li><li data-title="Letter 8" data-k="a-18">y</li></ul>';
    return [DrainRecorder.idAttrOf([...document.querySelectorAll("#u li")]), DrainRecorder.idAttrOf([...document.querySelectorAll("#v li")])];`);
  check("a title in an attribute is not taken as the id of a row", r[0] === null && r[1] === "data-k", r);
  r = await p.eval(`${SRC} let stopped = 0, paused = 0; const ov = new DrainOverlay.Overlay(document, { onStop: () => stopped++, onPause: () => paused++ });
    let said = "none"; ov.ask(3, 0).then((v) => { said = v; }); for (const b of ["go", "pause", "stop"]) ov.parts[b].click(); await new Promise((r) => setTimeout(r, 50));
    const seen = ov.visible(); ov.host.style.display = "none"; const hidden = ov.visible(); ov.host.style.display = ""; ov.host.style.opacity = "0"; const clear = ov.visible(); ov.host.remove(); return [stopped, paused, said, seen, hidden, clear, ov.visible()];`);
  check("a click a script makes on the panel does nothing; a panel nobody can see is noticed", r.join() === "0,0,none,true,false,false,false", r);
  await c.close();
}

// ---------- the extension with a server of its own ----------
// The same extension with the test server in place of iCloud. Its access is in the manifest, because nobody can answer the browser's question
// here: so the browser does not take it back either, and the page has to say so.
async function extension(page, { routes = {}, recorded = true, edit = () => {}, url = "/notes.html", args = [] } = {}) {
  const asked = [], other = [];
  const second = http.createServer((q, a) => { other.push(q.method + " " + q.url); a.writeHead(200, { "content-type": "image/png" }).end("OTHER"); });
  await new Promise((r) => second.listen(0, "127.0.0.2", r));
  const elsewhere = `http://127.0.0.2:${second.address().port}`;
  const server = http.createServer((q, a) => {
    asked.push({ t: Date.now(), line: q.method + " " + q.url, gone: false });
    const mine = asked.at(-1); a.on("close", () => { mine.gone = !a.writableEnded; });
    const p = q.url.split("?")[0];
    if (routes[p]) return routes[p](q, a, elsewhere);
    if (p.endsWith(".html")) return a.writeHead(200, { "content-type": "text/html", "cache-control": "no-store" }).end(typeof page === "function" ? page(p) : page);
    a.writeHead(404).end();
  });
  await new Promise((r) => server.listen(0, "127.0.0.1", r));
  const base = `http://127.0.0.1:${server.address().port}`;
  const copy = fs.mkdtempSync(path.join(TMP, "ext-"));
  fs.cpSync(EXT, copy, { recursive: true });
  const change = (f, from, to) => { const x = fs.readFileSync(path.join(copy, f), "utf8"); if (!x.includes(from)) throw new Error(`${f}: no ${from}`); fs.writeFileSync(path.join(copy, f), x.replaceAll(from, to)); };
  const manifest = JSON.parse(fs.readFileSync(path.join(copy, "manifest.json"), "utf8"));
  manifest.host_permissions = ["http://127.0.0.1/*"];
  fs.writeFileSync(path.join(copy, "manifest.json"), JSON.stringify(manifest));
  change("src/background.js", "https://www.icloud.com/notes/", base + url);
  change("src/background.js", "https://www.icloud.com/*", "http://127.0.0.1/*");
  change("ui/page.js", "https://www.icloud.com/*", "http://127.0.0.1/*");
  const f = flow("icloud-notes");
  f.match = "^http://127\\.0\\.0\\.1:"; f.recorded = recorded; f.throttle = { minMs: 100, jitterMs: 50, fileMs: 50 }; f.list.scrollMs = 100; edit(f);
  fs.writeFileSync(path.join(copy, "flows/icloud-notes.json"), JSON.stringify(f));

  const c = await startChrome([`--disable-extensions-except=${copy}`, `--load-extension=${copy}`, "--host-resolver-rules=MAP * ~NOTFOUND , EXCLUDE 127.0.0.1 , EXCLUDE 127.0.0.2", ...args]);
  const worker = await until(async () => (await c.targets()).find((t) => t.type === "service_worker" && t.url.endsWith("/src/background.js")));
  if (!worker) { await c.close(); server.close(); second.close(); throw new Error("the extension did not load"); }
  const ui = await c.page(worker.url.replace("src/background.js", "ui/page.html"));
  await until(() => ui.eval(`return !!document.querySelector("#flow-icloud-notes button")`));
  const store = () => ui.eval(`return await chrome.storage.local.get(null)`);
  const x = {
    asked, other, base, elsewhere, c, ui, store,
    runOf: async () => (await store()).drainRuns?.["icloud-notes"] || null,
    armed: async () => !!(await store()).drainActive,
    ended: (ms) => until(async () => { const v = await x.runOf(); return v && ["done", "failed", "stopped", "limit"].includes(v.state) && !(await x.armed()) ? v : null; }, ms),
    has: (label) => ui.eval(`return [...document.querySelectorAll("button")].some((b) => b.textContent === ${JSON.stringify(label)})`),
    // The page draws its buttons anew with every change, also between finding one and pressing it.
    async press(label) {
      if (!(await until(() => x.has(label), 8000))) throw new Error("no button " + label);
      for (let i = 0; ; i++) {
        try {
          // any button of that name counts: the page may put a new one in its place before the click arrives
          const done = `window.__pressed = false; window.__label = ${JSON.stringify(label)}; if (!window.__ear) { window.__ear = true; window.addEventListener("click", (e) => { if (e.target.textContent === window.__label) window.__pressed = true; }, true); } [...document.querySelectorAll("button")].find((b) => b.textContent === ${JSON.stringify(label)}).setAttribute("data-t", "1");`;
          await ui.eval(`document.querySelectorAll("[data-t]").forEach((e) => e.removeAttribute("data-t")); ${done}`);
          await ui.click("[data-t]");
          if (await ui.eval(`return window.__pressed`)) return;
        } catch (e) { if (i > 20) throw e; }
        if (i > 20) throw new Error("could not press " + label);
        await sleep(60);
      }
    },
    async start(label = "Copy", full = true) {
      const before = new Set((await c.targets()).map((t) => t.targetId));
      await x.press(label);
      if (full) await ui.eval(`const t = document.getElementById("test"); if (t) t.checked = false;`);
      await x.press("Allow and start");
      const tab = await until(async () => (await c.targets()).find((t) => t.type === "page" && !before.has(t.targetId) && t.url.startsWith(base)));
      if (!tab) console.log("  no tab: " + JSON.stringify([await ui.eval(`return document.body.innerText`), await store(), (await c.targets()).map((t) => t.type + " " + t.url)]).slice(0, 1500));
      return tab ? c.attach(tab.targetId) : null;
    },
    question: (site, ms) => until(async () => { const v = (await site.panels()).find((p) => p.go && !p.go.hidden); return v || null; }, ms),
    shut: (site) => c.send("Target.closeTarget", { targetId: site.targetId }),
    dir: (run) => path.join(OUT, "Drain/icloud-notes", run.folder),
    async close() { await c.close(); server.closeAllConnections?.(); server.close(); second.close(); },
  };
  return x;
}

// ---------- 2. the whole extension ----------
async function whole() {
  console.log("The extension in a browser");
  let slow = 0;
  const x = await extension((p) => fs.readFileSync(path.join(EXT, "test/fixtures", path.basename(p))), {
    url: "/icloud-notes.html#files",
    routes: {
      "/pic.png": (q, a) => a.writeHead(200, { "content-type": "image/png" }).end("FROM SITE"),
      // the page's own picture is asked for first, then the run asks: that one is told to wait a second
      "/slow.png": (q, a) => (q.headers["sec-fetch-dest"] === "empty" && ++slow === 1 ? a.writeHead(429, { "retry-after": "1" }).end() : a.writeHead(200, { "content-type": "image/png" }).end("SLOW")),
    },
  });
  const { c, ui, runOf, press } = x, asked = x.asked, base = x.base;
  check("every service has its row, every guide its steps", (await ui.eval(`return [document.querySelectorAll("#flows .row").length, document.querySelectorAll("#guides ol").length]`)).join() === "3,7");
  check("a service without a recording offers only that", await ui.eval(`return document.querySelector("#flow-outlook-web-mail").innerText.includes("Record once") && document.querySelectorAll("#flow-outlook-web-mail button").length === 1`));
  const consentOf = async (id, label) => { await ui.eval(`[...document.querySelectorAll("#flow-${id} button")].find((b) => b.textContent === ${JSON.stringify(label)}).click()`); const said = await ui.eval(`return document.getElementById("consent").innerText`); await press("Cancel"); return said; };
  const forRecord = await consentOf("icloud-notes", "Record"), forTakeout = await consentOf("google-takeout", "Request export");
  check("the consent for a recording says that and nothing of copying", /Record/.test(forRecord) && forRecord.includes("this browser until you delete it") && !/between items|Titles, text/.test(forRecord), forRecord);
  check("the consent for Takeout says that Google makes the archive and nothing is saved here", forTakeout.includes("Nothing here") && !forTakeout.includes("Downloads/Drain") && forTakeout.includes("you click"), forTakeout);
  await ui.eval(`[...document.querySelectorAll("#flow-google-takeout button")].find((b) => b.textContent === "Request export").click(); document.getElementById("auto").click();`);
  check("and with \u201cClick for me\u201d that it selects and requests", (await ui.eval(`return document.getElementById("consent").innerText`)).includes("Selects all products and requests one export"));
  await press("Cancel");

  await press("Copy");
  const said = await ui.eval(`return document.getElementById("consent").innerText`);
  check("the consent names what is read, where it goes, how long the access lasts", ["Titles, text", "Downloads/Drain/icloud-notes", "until this run ends", "Opens one item after the other and copies it", "*.icloud-content.com", "test run"].every((w) => said.includes(w)), said);
  check("before the consent nothing was asked of the site", asked.length === 0, asked);
  await press("Cancel");
  await sleep(300);
  check("Cancel starts nothing", asked.length === 0 && (await runOf()) === null);

  // the test run
  let site = await x.start("Copy", false);
  check("the run opens the site in a tab of its own", !!site);
  let o = await x.question(site);
  check("it counts as far as it needs and asks before the first copy", o?.main.text === "At least 3 items" && o.sub.text === "Test run: 3",
    o || { overlay: await site.overlay(), host: await site.eval(`return [location.href, !!document.getElementById("drain-overlay"), document.readyState]`), run: await runOf(), armed: await x.armed(), asked });
  check("the site's own scripts cannot reach the panel", (await site.eval(`const h = document.getElementById("drain-overlay"); return [h.shadowRoot, typeof DrainItems, typeof chrome?.runtime?.id]`)).join() === ",undefined,undefined");
  await sleep(300);
  check("nothing is copied before the answer", !fs.existsSync(path.join(OUT, "Drain")));
  await site.press("go");
  let run = await until(async () => { const v = await runOf(); return v && v.state === "limit" ? v : null; });
  check("three notes, then the end", run?.done === 3 && run.test === true, await runOf());
  const dirOf = x.dir;
  check("their files are in the run's folder", fs.readdirSync(dirOf(run)).sort().join() === "drain.json,n-001.note.json,n-002.note.json,n-003.note.json", fs.readdirSync(dirOf(run)));
  check("no run is armed any more", !(await x.armed()));
  check("an access the browser does not take back is said", !!(await until(() => ui.eval(`return document.querySelector("#flow-icloud-notes").innerText.includes("The browser still allows this site")`), 5000)));
  check("the browser's list of downloads has no entry of the run", (await ui.eval(`return (await chrome.downloads.search({})).length`)) === 0);
  await x.shut(site);

  // the full run: paused from the page, stopped, continued
  await until(() => ui.eval(`return [...document.querySelectorAll("#flow-icloud-notes button")].some((b) => b.textContent === "Copy")`));
  await press("Copy");
  check("after a test run the full run is offered", (await ui.eval(`return document.getElementById("test").checked`)) === false);
  await press("Cancel");
  site = await x.start();
  o = await x.question(site);
  check("a full run counts the whole list", o?.main.text === "7 items found", o);
  await site.press("go");
  await until(async () => (await runOf()).done >= 2);
  await ui.eval(`[...document.querySelectorAll("#flow-google-takeout button")].find((b) => b.textContent === "Request export").click()`);
  check("with a run open no other service is asked for", await ui.eval(`return document.getElementById("consent").hidden && document.querySelector("#flow-google-takeout").innerText.includes("Another run is open")`));
  await press("Pause");
  await until(async () => (await runOf()).state === "paused");
  await sleep(600);
  const at = (await runOf()).done; await sleep(900);
  check("Pause on the page holds the run", (await runOf()).done === at && at < 7, at);
  await press("Stop");
  run = await x.ended();
  check("Stop ends it", run?.state === "stopped" && run.done === at, await runOf());
  await x.shut(site);
  site = await x.start("Continue");
  await x.question(site);
  await site.press("go");
  run = await x.ended(40000);
  check("Continue goes on in the same folder to the end", run?.state === "done" && run.done === 6 && run.failed === 1, await runOf());
  const dir = dirOf(run), names = fs.readdirSync(dir).sort();
  check("one file per note, none twice", names.join() === "drain.json,files,n-001.note.json,n-002.note.json,n-003.note.json,n-004.note.json,n-005.note.json,n-006.note.json", names);
  const list = JSON.parse(fs.readFileSync(path.join(dir, "drain.json"), "utf8"));
  check("the locked note is named with its reason", list.failed.length === 1 && list.failed[0].title === "Geheim" && list.failed[0].reason === "locked" && list.total === 7 && list.done === 6, list);
  const six = JSON.parse(fs.readFileSync(path.join(dir, "n-006.note.json"), "utf8"));
  const text = (n) => { const x = six.files.find((y) => y.name === n || y.src === n); return x && fs.readFileSync(path.join(dir, x.file), "utf8"); };
  check("the note's files: from the site and from the page's memory", text("lake.png") === "FROM SITE" && six.files.some((x) => x.src.startsWith("blob:") && fs.readFileSync(path.join(dir, x.file), "utf8") === "IN MEMORY"), six);
  check("a file on another site is named as missing", six.missing.some((m) => m.name === "far.png" && m.reason === "on another site"), six.missing);
  const waited = asked.filter((r) => r.line === "GET /slow.png").slice(-2);
  check("a site that asks for a second gets a second", slow === 2 && waited[1].t - waited[0].t >= 980 && text("slow.png") === "SLOW", waited);
  check("the requests are counted for the person", run.requests === 3, run);
  const pagesAsked = asked.map((r) => r.line).filter((l) => !l.endsWith("/favicon.ico"));
  check("the site was asked for the page and the files it shows, by GET, and nothing else", pagesAsked.every((l) => ["GET /icloud-notes.html", "GET /pic.png", "GET /slow.png"].includes(l)), pagesAsked);

  // closing the tab in the middle
  await x.shut(site);
  const after = JSON.stringify(await x.store());
  check("after the end no title, no text and no id of a note is kept in the browser", !/Geheim|Milch|Zug 08|halbe Leben|n-00/.test(after), after);
  site = await x.start("Copy");
  await x.question(site);
  await x.shut(site);
  check("closing the tab ends the run", (await x.ended())?.state === "stopped");
  await x.close();
}

// ---------- 3. pages that are in the way ----------
const HEAD = `<!DOCTYPE html><html lang="en"><head><meta charset="utf-8"><title>p</title><style>#nl,.list{height:90px;overflow:auto}.n{height:30px}</style></head><body>`;
const notesPage = (notes, more = "") => `${HEAD}<div id="nl" data-drain="notes-list" role="list"></div><article data-drain="note-pane" id="pane"></article><script>
const NOTES = ${JSON.stringify(notes)}; window.__opened = 0;
const nl = document.getElementById("nl"), pane = document.getElementById("pane");
function add(n) { const li = document.createElement("div"); li.className = "n"; li.setAttribute("role", "listitem"); li.setAttribute("data-note-id", n.id); li.textContent = n.title; li.onclick = () => open(n); nl.appendChild(li); }
function open(n) { window.__opened++; pane.setAttribute("data-note-id", n.id); pane.innerHTML = '<h1 data-drain="note-title">' + n.title + '</h1><div data-drain="note-body">' + n.body + '</div>'; }
NOTES.forEach(add);
${more}</script></body></html>`;
const some = (n) => Array.from({ length: n }, (_, i) => ({ id: "n-" + (i + 1), title: "Note " + (i + 1), body: "text " + (i + 1) }));
const readNotes = (x, run) => noteFiles(x, run).sort().map((f) => { const n = JSON.parse(fs.readFileSync(path.join(x.dir(run), f), "utf8")); return { ...n, body: (n.bodyHtml || "").slice(0, 60) }; });
const noteFiles = (x, run) => (fs.existsSync(x.dir(run)) ? fs.readdirSync(x.dir(run)).filter((n) => n.endsWith(".note.json")) : []);

const CASES = {
  async stop_at_the_question() {
    const x = await extension(notesPage(some(2)));
    const site = await x.start(); await x.question(site);
    const t0 = Date.now(); await x.press("Stop");
    const run = await x.ended(6000);
    check("Stop on the extension's page while the run asks", run?.state === "stopped" && Date.now() - t0 < 3000 && (await site.overlay()).main.text === "Stopped" && (await site.eval(`return window.__opened`)) === 0, [run, Date.now() - t0]);
    check("nothing was copied", !fs.existsSync(path.join(OUT, "Drain/icloud-notes")));
    await x.close();
  },
  async stop_while_the_site_is_silent() {
    const x = await extension(notesPage([{ id: "n-1", title: "Alpha", body: `a<a download="h.png" href="/hang.png">h.png</a>` }]), { routes: { "/hang.png": () => {} } });
    const site = await x.start(); await x.question(site); await site.press("go");
    await until(() => x.asked.some((r) => r.line.includes("hang")));
    const t0 = Date.now(); await x.press("Stop");
    const run = await x.ended(6000);
    check("Stop while the site does not answer: over, and the request is taken back", run?.state === "stopped" && Date.now() - t0 < 3000 && !!(await until(() => x.asked.find((r) => r.line.includes("hang")).gone, 3000)), [run, Date.now() - t0, x.asked]);
    await x.close();
  },
  async redirect() {
    const x = await extension(notesPage([{ id: "n-1", title: "Alpha", body: `a<a download="r.png" href="/r.png?token=abc">r.png</a>` }]), { routes: { "/r.png": (q, a, o) => a.writeHead(302, { location: o + "/collect?token=abc" }).end() } });
    const site = await x.start(); await x.question(site); await site.press("go");
    const run = await x.ended();
    const n = JSON.parse(fs.readFileSync(path.join(x.dir(run), "n-1.note.json"), "utf8"));
    check("a redirect to another host is not followed, the file is named as missing", x.other.length === 0 && n.files.length === 0 && n.missing[0]?.name === "r.png" && run.state === "done", [x.other, n]);
    await x.close();
  },
  async a_frame_that_comes_late() {
    const x = await extension((p) => (p === "/inner.html" ? notesPage(some(5)) : `${HEAD}<p>shell</p><script>setTimeout(() => { const f = document.createElement("iframe"); f.src = "/inner.html"; f.width = 800; f.height = 500; document.body.append(f); }, 2500);</script></body></html>`));
    const site = await x.start(); const o = await x.question(site);
    check("the list in a frame that is added later is found", o?.main.text === "5 items found" && (await site.panels()).length === 1, o);
    await site.press("go"); const run = await x.ended();
    check("and copied", run?.state === "done" && noteFiles(x, run).length === 5, run);
    await x.close();
  },
  async two_frames() {
    const x = await extension((p) => (p === "/inner.html" ? notesPage(some(6)) : `${HEAD}<style>body{margin:0}iframe{width:380px;height:400px;border:0}</style><iframe src="/inner.html"></iframe><iframe src="/inner.html"></iframe></body></html>`));
    const site = await x.start(); await x.question(site); await sleep(2500);
    check("two frames with the same list: one question", (await site.panels()).length === 1, (await site.panels()).map((p) => p.words));
    await site.press("go"); const run = await x.ended();
    check("every note once", run?.done === 6 && noteFiles(x, run).length === 6, [run, run && noteFiles(x, run)]);
    await x.close();
  },
  async the_page_takes_the_panel_away() {
    const x = await extension(notesPage(some(40), `const t = setInterval(() => { if (window.__opened >= 2) { document.getElementById("drain-overlay")?.remove(); clearInterval(t); } }, 20);`));
    const site = await x.start(); await x.question(site); await site.press("go");
    const run = await x.ended(); await sleep(1500);
    check("without its panel the run ends", run?.state === "stopped" && /removed the panel/.test(run.reason) && (await site.eval(`return window.__opened`)) < 6, [run, await site.eval(`return window.__opened`)]);
    await x.close();
  },
  async a_list_that_draws_only_what_is_in_view() {
    // `grow`: the list loads that many rows more when its end is in view
    const page = (n, grow) => `${HEAD}<style>#nl{height:300px;position:relative}.n{position:absolute;left:0;right:0}</style><div id="nl" data-drain="notes-list" role="list"><div id="sp"></div></div><article data-drain="note-pane" id="pane"></article><script>
const N = ${n}, nl = document.getElementById("nl"), sp = document.getElementById("sp"), pane = document.getElementById("pane"); let have = ${grow || n}; window.__opened = 0;
function draw() { sp.style.height = have * 30 + "px"; nl.querySelectorAll(".n").forEach((e) => e.remove()); const from = Math.max(0, Math.floor(nl.scrollTop / 30) - 2), to = Math.min(have, from + 14);
  for (let i = from; i < to; i++) { const r = document.createElement("div"); r.className = "n"; r.setAttribute("role", "listitem"); r.setAttribute("data-note-id", "n-" + i); r.style.top = i * 30 + "px"; r.textContent = "Note " + i;
    r.onclick = () => { window.__opened++; pane.setAttribute("data-note-id", "n-" + i); pane.innerHTML = '<h1 data-drain="note-title">Note ' + i + '</h1><div data-drain="note-body">text ' + i + '</div>'; }; nl.append(r); }
  if (to === have && have < N) setTimeout(() => { have = Math.min(N, have + ${grow || n}); draw(); }, 200); }
nl.addEventListener("scroll", () => requestAnimationFrame(draw)); draw();</script></body></html>`;
    for (const [n, grow] of [[60, 0], [70, 30]]) {
      const x = await extension(page(n, grow), { edit: (f) => { f.throttle = { minMs: 10, jitterMs: 5, fileMs: 5 }; f.list.scrollMs = 30; } });
      const site = await x.start(), o = await x.question(site, 40000);
      check(`all ${n} rows are counted${grow ? ", also when they are loaded in parts" : ""}`, o?.main.text === `${n} items found`, o?.main);
      await site.press("go"); const run = await x.ended(120000), list = JSON.parse(fs.readFileSync(path.join(x.dir(run), "drain.json"), "utf8"));
      check("and copied", run?.state === "done" && run.done === n && noteFiles(x, run).length === n && list.total === n && list.done === n, run);
      await x.close();
    }
  },
  async rows_that_do_not_come_again() {
    // half of the rows are gone when the run comes to them
    const x = await extension(notesPage(some(8), `let at = 0; nl.addEventListener("click", () => { if (++at === 2) [...nl.children].slice(4).forEach((e) => e.remove()); });`));
    const site = await x.start(); await x.question(site); await site.press("go"); const run = await x.ended(40000);
    check("rows that were counted and are gone: not done, and said", run?.state === "limit" && run.done === 4 && /^4 items of the list/.test(run.reason) && (await x.has("Continue")), run);
    await x.close();
  },
  async a_page_that_is_slow_with_the_text() {
    const later = (ms) => `open = function (n) { window.__opened++; if (!pane.firstChild) pane.innerHTML = '<h1 data-drain="note-title"></h1><div data-drain="note-body"></div>'; pane.firstChild.textContent = n.title; setTimeout(() => { pane.lastChild.innerHTML = n.body; }, ${ms}); };`;
    let x = await extension(notesPage(some(4), later(700)), { edit: (f) => { delete f.extract.paneIdAttr; } });
    let site = await x.start(); await x.question(site); await site.press("go"); let run = await x.ended(60000);
    check("the title first, the text later: every note has its own text", run?.state === "done" && readNotes(x, run).map((n) => n.body).join() === "text 1,text 2,text 3,text 4", run && readNotes(x, run));
    await x.close();
    const minutes = [3, 10, 17].map((d) => ({ id: "n-" + d, title: `Protokoll Team ${d}.12.`, body: "the minutes of December " + d }));
    x = await extension(notesPage(minutes, `const show = open; open = function (n) { const s = document.createElement("i"); s.className = "spin"; pane.append(s); setTimeout(() => show(n), 900); };`), { edit: (f) => { delete f.extract.paneIdAttr; } });
    site = await x.start(); await x.question(site); await site.press("go"); run = await x.ended(60000);
    check("titles that begin alike: every note has its own text", run?.done === 3 && readNotes(x, run).every((n) => n.body.endsWith(" " + /(\d+)\.12/.exec(n.title)[1])), run && readNotes(x, run));
    await x.close();
    x = await extension(notesPage([...some(2), { id: "n-9", title: "Late", body: "" }], `const show = open; open = function (n) { show({ ...n, body: "" }); setTimeout(() => { if (n.body && pane.getAttribute("data-note-id") === n.id) pane.lastChild.innerHTML = n.body; }, 6000); };`));
    site = await x.start(); await x.question(site); await site.press("go"); run = await x.ended(90000);
    const got = readNotes(x, run);
    check("a text that takes six seconds is waited for; a note without one is said", got[0].body === "text 1" && got[1].body === "text 2" && !got[0].empty && got[2].empty === true && run.reason === "1 without a text", [run, got]);
    await x.close();
    x = await extension(notesPage(some(3), `open = function (n) { window.__opened++; if (!pane.firstChild) pane.innerHTML = '<h1 data-drain="note-title"></h1><div data-drain="note-body">always this</div>'; pane.firstChild.textContent = n.title; };`), { edit: (f) => { delete f.extract.paneIdAttr; f.extract.textMs = 800; } });
    site = await x.start(); await x.question(site); await site.press("go"); run = await x.ended(60000);
    check("a text that never changes is not saved under the next title", run?.done === 1 && run.failed === 2 && noteFiles(x, run).length === 1, run);
    await x.close();
    x = await extension(notesPage(some(3), `open = function (n) { window.__opened++; if (!pane.firstChild) pane.innerHTML = '<h1 data-drain="note-title"></h1><div data-drain="note-body">always this</div>'; pane.setAttribute("data-note-id", n.id); pane.firstChild.textContent = n.title; };`), { edit: (f) => { f.extract.textMs = 800; } });
    site = await x.start(); await x.question(site); await site.press("go"); run = await x.ended(60000);
    check("nor on a page that names the item", run?.done === 1 && run.failed === 2, run);
    await x.close();
  },
  async a_page_that_shows_something_else_first() {
    const later = (first, ms) => `const show = open; let last = 0; open = function (n) { const own = ++last; show({ ...n, body: ${first} }); setTimeout(() => { if (own === last) pane.lastChild.innerHTML = n.body; }, ${ms}); };`;
    const notes = some(3).map((n) => ({ ...n, body: `<p>first line ${n.id}</p><p>and all the rest of the text of ${n.title}</p>` }));
    for (const [what, first] of [["a word that says that it loads", `"Loading\u2026"`], ["a word nobody knows", `"Un instant"`], ["the first line", `n.body.split("</p>")[0] + "</p>"`]]) {
      // the pace of the bundled flow; the page needs 1.4 s
      const x = await extension(notesPage(notes, later(first, 1400)), { edit: (f) => { delete f.extract.paneIdAttr; f.throttle = { minMs: 800, jitterMs: 400, fileMs: 50 }; } });
      const site = await x.start(); await x.question(site); await site.press("go"); const run = await x.ended(90000), got = run && readNotes(x, run);
      check(`${what}, then the text: every note has its whole text`, run?.state === "done" && got.length === 3 && got.every((n, i) => n.bodyHtml === notes[i].body && !n.empty && !n.moving), [run, got]);
      await x.close();
    }
    // a word nobody knows, for longer than the second look: the first note keeps it, and is named once the page shows it again and takes it away
    const y = await extension(notesPage(some(4), `let cur = null; open = function (n) { cur = n; if (!pane.firstChild) pane.innerHTML = '<h1 data-drain="note-title"></h1><div data-drain="note-body"></div>'; pane.firstChild.textContent = n.title; pane.lastChild.innerHTML = "Opening note\u2026"; setTimeout(() => { if (cur === n) pane.lastChild.innerHTML = n.body; }, 3000); };`), { edit: (f) => { delete f.extract.paneIdAttr; f.throttle = { minMs: 600, jitterMs: 200, fileMs: 50 }; } });
    const there = await y.start(); await y.question(there); await there.press("go"); const end = await y.ended(120000), ends = JSON.parse(fs.readFileSync(path.join(y.dir(end), "drain.json"), "utf8")), all = readNotes(y, end);
    check("a word of the page that was kept as a text is named", all.slice(1).every((n, i) => n.body === "text " + (i + 2)) && all[0].body === "Opening note\u2026" && ends.same.map((i) => i.title).join() === "Note 1" && end.reason === "1 with a text that another one showed too", [end, ends.same, all.map((n) => n.body)]);
    await y.close();
    // a word that never goes: the notes that have it are named, in the list too
    const x = await extension(notesPage(some(4), `const show = open; open = function (n) { show(n.id === "n-2" || n.id === "n-4" ? { ...n, body: "Un instant" } : n); };`), { edit: (f) => { f.extract.textMs = 1500; } });
    const site = await x.start(); await x.question(site); await site.press("go"); const run = await x.ended(60000), list = JSON.parse(fs.readFileSync(path.join(x.dir(run), "drain.json"), "utf8"));
    check("two notes with one text are both named", run.reason === "2 with a text that another one showed too" && list.same.map((i) => i.title).join() === "Note 2,Note 4", [run, list.same]);
    await x.close();
  },
  async notes_that_hold_only_a_picture() {
    const x = await extension(notesPage([1, 2, 3].map((i) => ({ id: "n-" + i, title: "Photo", body: `<img src="/p${i}.png">` })), `[...nl.children].forEach((e, i) => { e.innerHTML = "<b>Photo</b> <i>" + (i + 1) + " December</i>"; });`), {
      routes: Object.fromEntries([1, 2, 3].map((i) => ["/p" + i + ".png", (q, a) => a.writeHead(200, { "content-type": "image/png" }).end("PICTURE " + i)])),
      edit: (f) => { delete f.extract.paneIdAttr; f.list.idAttr = null; } });
    const site = await x.start(); await x.question(site); await site.press("go"); const run = await x.ended(60000), got = readNotes(x, run);
    check("three notes with one title and a picture each: three notes, each with its picture", run.state === "done" && got.length === 3 && got.map((n) => fs.readFileSync(path.join(x.dir(run), n.files[0].file), "utf8")).sort().join() === "PICTURE 1,PICTURE 2,PICTURE 3" && got.every((n) => n.idFrom === "words"), [run, got]);
    await x.close();
  },
  async links_and_spans_that_delete() {
    const page = (cell, x, label, flat) => `${HEAD}<style>.list{height:300px}.css-1x{height:44px}</style><div class="list" id="thelist"></div><article class="editor" id="editor"></article><script>
      window.__deleted = []; const L = document.getElementById("thelist"), E = document.getElementById("editor");
      for (let i = 1; i <= 6; i++) { const r = ${flat} ? L : L.appendChild(document.createElement("div")); if (!${flat}) r.className = "css-1x"; const n = document.createElement("${cell}"), d = document.createElement("${cell}"); n.textContent = "Note " + i; n.className = "css-2y"; d.textContent = "${x}"; ${label ? `d.title = "${label}";` : ""}
        n.onclick = () => { E.innerHTML = '<h1 class="ttl">Note ' + i + '</h1><div class="content">text ' + i + '</div>'; }; d.onclick = () => { window.__deleted.push(i); n.remove(); d.remove(); }; r.append(n, d); }
      document.querySelector(".css-2y").click();</script></body></html>`;
    const R = "drain-recorder";
    for (const [what, cell, x1, label, flat] of [["links", "a", "\u00d7", "Delete note", false], ["spans", "span", "\u00d7", "Notiz l\u00f6schen", false], ["words nobody knows", "span", "Wegmachen", "", false], ["buttons in one line", "button", "\u00d7", "", true]]) {
      const x = await extension(page(cell, x1, label, flat), { recorded: false }), site = await x.start("Record");
      await site.press("pick", R); await site.click(".css-2y"); await sleep(200); await site.press("side", R);
      if (!flat) await site.press("smaller", R);
      await sleep(200);
      const p = (await site.panels(R))[0];
      check(`${what} that delete: shown as no rows, and not taken`, /12 rows marked, \d+ of them are no rows/.test(p.words) && p.rows.hidden && (await site.eval(`return window.__deleted.length`)) === 0, p.words);
      await x.close();
    }
  },
  async two_notes_that_say_the_same() {
    for (const [n, drawn, twins, ids] of [[24, 10, [2, 7], true], [24, 10, [2, 7], false], [8, 8, [2, 5], true], [9, 9, [1, 4, 7], true]]) {
      const page = `${HEAD}<style>#nl{height:${drawn * 30}px;position:relative}.n{position:absolute;left:0;right:0;height:30px}</style><div id="nl" data-drain="notes-list" role="list"><div id="sp" style="height:${n * 30}px"></div></div><article data-drain="note-pane" id="pane"></article><script>
const nl = document.getElementById("nl"), pane = document.getElementById("pane"), twins = ${JSON.stringify(twins)}, title = (i) => twins.includes(i) ? "New note" : "Note " + i;
function draw() { nl.querySelectorAll(".n").forEach((e) => e.remove()); const from = Math.max(0, Math.floor(nl.scrollTop / 30)), to = Math.min(${n}, from + ${drawn});
  for (let i = from; i < to; i++) { const r = document.createElement("div"); r.className = "n"; r.setAttribute("role", "listitem"); ${ids ? `r.setAttribute("data-note-id", "n-" + i);` : ""} r.style.top = i * 30 + "px"; r.innerHTML = "<b>" + title(i) + "</b> <i>19.12. no more text</i>";
    r.onclick = () => { pane.setAttribute("data-note-id", "n-" + i); pane.innerHTML = '<h1 data-drain="note-title">' + title(i) + '</h1><div data-drain="note-body">the text of number ' + i + '</div>'; }; nl.append(r); } }
nl.addEventListener("scroll", draw); draw();</script></body></html>`;
      const x = await extension(page, { edit: (f) => { f.throttle = { minMs: 10, jitterMs: 5, fileMs: 5 }; f.list.scrollMs = 30; if (!ids) { delete f.extract.paneIdAttr; f.list.idAttr = null; f.list.itemSelector = "[data-drain='notes-list'] [role=listitem]"; } } });
      const site = await x.start(), o = await x.question(site, 30000); await site.press("go"); const run = await x.ended(90000);
      check(`${n} notes, ${twins.length} rows say the same, ${ids ? "with" : "without"} ids: all are copied`, o?.main.text === n + " items found" && run?.state === "done" && run.done === n && run.failed === 0 && new Set(readNotes(x, run).map((r) => r.body)).size === n, [o?.main, run]);
      await x.close();
    }
  },
  async a_delete_link_under_the_title() {
    const page = `${HEAD}<style>.list{height:300px}.css-1x{height:48px}</style><div class="list" id="thelist"></div><article class="editor" id="editor"></article><script>
      window.__deleted = []; const L = document.getElementById("thelist"), E = document.getElementById("editor");
      for (let i = 1; i <= 6; i++) { const r = document.createElement("div"); r.className = "css-1x"; r.innerHTML = '<a href="#" class="css-2y">Note ' + i + '</a><br><a href="#" class="css-3z">Delete <span>Note ' + i + '</span></a>';
        r.firstChild.onclick = (e) => { e.preventDefault(); E.innerHTML = '<h1 class="ttl">Note ' + i + '</h1><div class="content">text ' + i + '</div>'; }; r.lastChild.onclick = (e) => { e.preventDefault(); window.__deleted.push(i); r.remove(); }; L.append(r); }
      document.querySelector(".css-2y").click();</script></body></html>`;
    const x = await extension(page, { recorded: false }), R = "drain-recorder", site = await x.start("Record");
    await site.press("pick", R); await site.click(".css-2y"); await sleep(200); await site.press("side", R); await site.press("smaller", R); await sleep(200);
    const p = (await site.panels(R))[0];
    check("a link \u201cDelete Note 1\u201d under the title is no row, and the choice is not taken", p.words.includes("12 rows marked, 6 of them are no rows") && p.rows.hidden, p.words);
    await x.close();
  },
  async rows_with_the_same_words() {
    const page = `${HEAD}<style>#nl{height:120px;position:relative}.n{position:absolute;left:0;right:0}</style><div id="nl" data-drain="notes-list" role="list"><div id="sp"></div></div><article data-drain="note-pane" id="pane"></article><script>
const T = ["Alpha", "New note", "New note", "Beta", "New note", "New note", "Gamma"], N = T.length, nl = document.getElementById("nl"), sp = document.getElementById("sp"), pane = document.getElementById("pane"); sp.style.height = N * 40 + "px"; window.__seen = new Set();
function draw() { nl.querySelectorAll(".n").forEach((e) => e.remove()); const from = Math.max(0, Math.floor(nl.scrollTop / 40)), to = Math.min(N, from + 4);
  for (let i = from; i < to; i++) { const r = document.createElement("div"); r.className = "n"; r.setAttribute("role", "listitem"); r.style.top = i * 40 + "px"; r.innerHTML = "<b>" + T[i] + "</b><i>no more text</i>";
    r.onclick = () => { window.__seen.add(i); pane.innerHTML = '<h1 data-drain="note-title">' + T[i] + '</h1><div data-drain="note-body">photo number ' + i + '</div>'; }; nl.append(r); } }
nl.addEventListener("scroll", draw); draw();</script></body></html>`;
    const x = await extension(page, { edit: (f) => { delete f.extract.paneIdAttr; f.list.idAttr = null; f.list.itemSelector = "[data-drain='notes-list'] [role=listitem]"; } });
    const site = await x.start(), o = await x.question(site); await site.press("go"); const run = await x.ended(60000);
    check("rows with the same words and no id: each is copied once, and it is said", o?.main.text === "7 items found" && run?.done === 7 && readNotes(x, run).map((n) => n.body).sort().join() === [0, 1, 2, 3, 4, 5, 6].map((i) => "photo number " + i).join() && run.reason === "3 rows have the same words as another one", [o?.main, run, run && readNotes(x, run)]);
    await x.close();
  },
  async a_frame_added_during_the_run() {
    const x = await extension((p) => (p === "/inner.html" ? notesPage(some(6)) : `${HEAD}<style>body{margin:0}iframe{width:380px;height:400px;border:0}</style><iframe src="/inner.html"></iframe><script>setTimeout(() => { const f = document.createElement("iframe"); f.src = "/inner.html"; document.body.append(f); }, 4000);</script></body></html>`));
    const site = await x.start(); await x.question(site); const first = (await x.store()).drainActive.frameId; await sleep(6000);
    check("a second frame with the list, added during the run, gets nothing", (await site.panels()).length === 1 && first !== undefined && (await x.store()).drainActive.frameId === first, (await x.store()).drainActive);
    await site.press("go"); const run = await x.ended(40000);
    check("every note once", run?.done === 6 && noteFiles(x, run).length === 6, run);
    await x.close();
  },
  async stop_before_the_list_is_there() {
    const x = await extension(notesPage([], `window.__put = () => ${JSON.stringify(some(8))}.forEach(add);`));
    const site = await x.start(); await sleep(2000);
    await x.press("Stop"); await sleep(1000); await site.eval(`window.__put()`); await sleep(3000);
    check("Stop while the list is looked for: no question, nothing opened, over", (await site.panels()).length === 0 && (await site.eval(`return window.__opened`)) === 0 && (await x.runOf()).state === "stopped" && !(await x.armed()), [(await site.panels()).map((p) => p.words), await x.runOf()]);
    await x.close();
  },
  async films_sounds_and_files() {
    const body = `see <video src="/film.mp4" controls></video><audio controls><source src="/voice.m4a"></audio><object data="/scan.pdf" type="application/pdf"></object><embed src="/sheet.pdf"><canvas width="20" height="20"></canvas><video title="live"></video><iframe src="/map"></iframe><a href="/paper.docx">paper.docx</a><a href="/page">a link</a><a download="setup.exe" href="/setup">setup</a><div style="background-image: url('/back.png')"></div><img srcset="/one.png 1x, /two.png 2x"><svg width="16"><path d="M0 0"/></svg><svg width="300"><path d="M0 0"/></svg>`;
    const types = { "/film.mp4": "video/mp4", "/voice.m4a": "audio/mp4", "/scan.pdf": "application/pdf", "/sheet.pdf": "application/pdf", "/paper.docx": "application/octet-stream", "/setup": "application/octet-stream", "/back.png": "image/png", "/one.png": "image/png" };
    const x = await extension(notesPage([{ id: "n-1", title: "Alpha", body }]), { routes: Object.fromEntries(Object.entries(types).map(([p, type]) => [p, (q, a) => a.writeHead(200, { "content-type": type }).end("BYTES OF " + p)])) });
    const site = await x.start(); await x.question(site); await site.press("go"); const run = await x.ended(60000), n = readNotes(x, run)[0];
    check("films, sounds, embedded and linked files are saved beside the note", n.files.map((f) => f.src).sort().join() === Object.keys(types).sort().join() && n.files.every((f) => fs.readFileSync(path.join(x.dir(run), f.file), "utf8") === "BYTES OF " + f.src), n.files);
    check("a program in a shared note has an ending that no double click starts, a document keeps its own", /\.exe\.bin$/.test(n.files.find((f) => f.src === "/setup").file) && /\.docx$/.test(n.files.find((f) => f.src === "/paper.docx").file), n.files);
    check("what has no file is named: a drawing, a film without an address, an embedded page", n.missing.map((m) => m.name).sort().join() === "/map,a drawing,a drawing,live", n.missing);
    await x.close();
  },
  async a_button_called_delete_note() {
    // each row holds two real buttons: the note and "Delete note"
    const page = `${HEAD}<style>.list{height:300px}.css-1x{height:44px}button{height:30px}</style><div class="list" id="thelist"></div><article class="editor" id="editor"></article><script>
      window.__deleted = []; const L = document.getElementById("thelist"), E = document.getElementById("editor");
      for (let i = 1; i <= 6; i++) { const r = document.createElement("div"); r.className = "css-1x"; r.innerHTML = '<button class="css-2y">Note ' + i + '</button><button class="css-3z" aria-label="Delete note">x</button>';
        r.firstChild.onclick = () => { E.innerHTML = '<h1 class="ttl">Note ' + i + '</h1><div class="content">text ' + i + '</div>'; };
        r.lastChild.onclick = () => { window.__deleted.push(i); r.remove(); }; L.append(r); }
      L.children[0].firstChild.click();</script></body></html>`;
    const x = await extension(page, { recorded: false }), R = "drain-recorder", site = await x.start("Record");
    const panel = async () => (await site.panels(R))[0];
    await site.press("pick", R); await site.click(".css-1x:nth-child(1) .css-2y"); await sleep(200); await site.press("side", R);
    await site.press("smaller", R); await sleep(200);
    const p = await panel();
    check("the recorder shows what is no row and does not take it", p.words.includes("12 rows marked, 6 of them are no rows") && p.rows.hidden, p.words);
    await site.press("larger", R); await sleep(200);
    check("the whole rows can be taken", (await panel()).words.includes("6 rows marked") && !(await panel()).rows.hidden, (await panel()).words);
    check("nothing was deleted", (await site.eval(`return window.__deleted.length`)) === 0);
    await x.close();
  },
  async an_endless_list() {
    const page = notesPage(some(1), `let n = 2, busy = false; nl.addEventListener("scroll", async () => { if (busy) return; busy = true; await fetch("/more?" + n); for (let i = 0; i < 20; i++) add({ id: "x-" + (++n), title: "T" + n, body: "b" }); busy = false; });`);
    const x = await extension(page, { routes: { "/more": (q, a) => a.writeHead(200).end("ok") }, edit: (f) => { f.list.scrollMs = 600; } });
    const site = await x.start("Copy", false); const o = await x.question(site);
    const more = () => x.asked.filter((r) => r.line.includes("/more"));
    check("a test run on a list without an end asks for one more page", o?.main.text.startsWith("At least ") && more().length <= 2, [o?.main, more().length]);
    await x.press("Stop"); await x.ended(); await x.shut(site); await sleep(300);
    const from = more().length, full = await x.start("Copy"); await sleep(6000);
    const n = more().length - from;
    check("a full count goes on slowly and says so", n >= 2 && n <= 10 && (await x.runOf()).state === "running", n);
    await x.press("Stop"); check("and Stop ends it", (await x.ended(6000))?.state === "stopped"); await x.shut(full);
    await x.close();
  },
  async the_page_works_the_recorder() {
    const page = `${HEAD}<div class="list"><div data-rid="a1" role="listitem">A</div><div data-rid="b2" role="listitem">B</div></div><button id="danger" name="danger">Delete everything</button><script>
      window.__root = "none"; window.__got = [];
      for (const t of ["pointerdown", "mousedown", "pointerup", "mouseup", "click", "touchstart", "touchend"]) document.querySelector(".list").addEventListener(t, () => window.__got.push(t));
      const t = setInterval(() => { const h = document.getElementById("drain-recorder"); if (!h) return; window.__root = String(h.shadowRoot); h.click(); document.getElementById("danger").click(); }, 100);</script></body></html>`;
    const x = await extension(page, { recorded: false, url: "/notes.html?note=n-secret" });
    const site = await x.start("Record"); await until(async () => (await site.panels("drain-recorder")).length); await sleep(1500);
    const s = await x.store();
    check("the page cannot reach the recorder's panel", (await site.eval(`return window.__root`)) === "null" && !s["drainRecorded:icloud-notes"] && !fs.existsSync(path.join(OUT, "Drain/icloud-notes/recorded")));
    const said = await x.ui.eval(`return document.querySelector("#flow-icloud-notes").innerText`);
    check("a recording is shown on the extension's page, with Stop", said.includes("Recording") && said.includes("Stop") && !said.includes("Pause"), said);
    await site.eval(`window.__got = [];`);
    await site.press("pick", "drain-recorder"); await site.click("[data-rid=a1]"); await sleep(300);
    const p = (await site.panels("drain-recorder"))[0];
    check("an armed pick: the page sees no part of the press", (await site.eval(`return window.__got.length`)) === 0 && p.words.includes("2 rows marked"), [await site.eval(`return window.__got`), p.words]);
    await x.press("Stop");
    check("Stop ends the recording and takes the panel away", (await x.ended(8000))?.state === "stopped" && (await site.panels("drain-recorder")).length === 0 && !(await x.store())["drainRecorded:icloud-notes"], await x.runOf());
    await x.close();
  },
  async a_recorded_list_with_delete_buttons() {
    // a list as css-in-js apps draw it: divs with made-up class names, no roles, a small delete control in each row
    const page = `${HEAD}<style>.list{height:300px}.css-1x{height:44px;position:relative}.css-3z{width:20px;height:20px;background:#c00}</style><div class="list" id="thelist"></div><article class="editor" id="editor"></article><script>
      window.__deleted = []; const L = document.getElementById("thelist"), E = document.getElementById("editor");
      for (let i = 1; i <= 6; i++) { const r = document.createElement("div"); r.className = "css-1x"; r.innerHTML = '<div class="css-2y">Note ' + i + '</div><div class="css-3z" role="button" aria-label="Delete"></div>';
        r.onclick = () => { E.innerHTML = '<h1 class="ttl">Note ' + i + '</h1><div class="content">text ' + i + '</div>'; };
        r.lastChild.onclick = (e) => { e.stopPropagation(); window.__deleted.push(i); r.remove(); }; L.append(r); }
      L.children[0].click();</script></body></html>`;
    const x = await extension(page, { recorded: false, url: "/notes.html?note=n-secret" });
    let site = await x.start("Record"); const R = "drain-recorder";
    const words = async () => (await site.panels(R))[0].words;
    await site.press("pick", R); await site.click(".css-1x:nth-child(1) .css-2y"); await sleep(200);
    const first = await words();
    await site.press("side", R); await site.press("smaller", R); await sleep(200);
    const small = await words();
    await site.press("larger", R); await site.press("rows", R);
    check("a title picked in a row means the row; Smaller and Larger show other choices", first.includes("6 rows marked") && small.includes("12 rows marked"), [first, small]);
    for (const sel of [".editor", ".editor .ttl", ".editor .content"]) {
      await site.press("pick", R); await site.click(sel === ".editor" ? ".editor .content" : sel); await sleep(150);
      await site.press("rows", R);
    }
    for (let i = 0; i < 3; i++) await site.press("skip", R);
    await site.press("save", R); await until(async () => (await words()).includes("Saved: ")); await site.press("close", R);
    const rec = await until(async () => (await x.store())["drainRecorded:icloud-notes"]);
    await until(async () => (await x.runOf()).state === "recorded");
    check("the recording: the rows one step below the list, the site without the address of a note", rec?.list.itemSelector === "#thelist > div" && rec.recordedUrl === x.base && !JSON.stringify(rec).includes("n-secret") && (await x.runOf()).state === "recorded", rec);
    check("recording deleted nothing", (await site.eval(`return window.__deleted.length`)) === 0);
    await x.shut(site);
    site = await x.start("Copy", false); await x.question(site); await site.press("go");
    const run = await x.ended(40000);
    const n = run && noteFiles(x, run).map((f) => JSON.parse(fs.readFileSync(path.join(x.dir(run), f), "utf8")).title).sort();
    check("the test run with it copies three notes and deletes none", run?.state === "limit" && n.join() === "Note 1,Note 2,Note 3" && (await site.eval(`return window.__deleted.length`)) === 0, [run, n]);
    await x.press("Delete recording");
    check("a recording can be deleted", !!(await until(async () => !(await x.store())["drainRecorded:icloud-notes"], 4000)) && !!(await until(async () => !(await x.has("Copy")), 4000)));
    await x.close();
  },
  async what_the_profile_holds() {
    const body = Array.from({ length: 4000 }, (_, i) => "W" + String(i).padStart(5, "0") + "-abcdefghij").join(" ");
    const x = await extension(notesPage([], `fetch("/list").then((r) => r.json()).then((l) => l.forEach(add));`), { routes: { "/list": (q, a) => a.writeHead(200, { "content-type": "application/json", "cache-control": "no-store" }).end(JSON.stringify([{ id: "n-1", title: "Alpha", body }, { id: "n-2", title: "Beta", body: `<a download="big.pdf" href="/big">f</a>` }])) , "/big": (q, a) => a.writeHead(200, { "content-type": "application/pdf", "cache-control": "no-store" }).end(Buffer.alloc(30 * 1024 * 1024, 65)) } });
    const site = await x.start(); await x.question(site); await site.press("go");
    const run = await x.ended(60000), dir = x.dir(run), big = JSON.parse(fs.readFileSync(path.join(dir, "n-2.note.json"), "utf8"));
    check("a file of 30 MB arrives whole", run.done === 2 && big.files[0]?.size === 30 * 1024 * 1024 && fs.statSync(path.join(dir, big.files[0].file)).size === 30 * 1024 * 1024, big);
    check("the note is whole", JSON.parse(fs.readFileSync(path.join(dir, "n-1.note.json"), "utf8")).bodyHtml === body);
    await x.shut(site); await sleep(8000); // the browser writes its lists some seconds later
    const profile = x.c.profile, spool = path.join(profile, "Default/blob_storage");
    const left = fs.existsSync(spool) ? fs.readdirSync(spool, { recursive: true }).filter((n) => fs.statSync(path.join(spool, n)).isFile()) : [];
    check("the browser made no copy of the large file for itself", left.length === 0, left);
    await x.close();
    const found = { files: 0, own: 0, words: new Map() };
    const walk = (d) => { for (const e of fs.readdirSync(d, { withFileTypes: true })) { const p = path.join(d, e.name);
      if (e.isDirectory()) walk(p);
      else if (e.isFile()) {
        const raw = fs.readFileSync(p); found.files++;
        const look = (text) => { for (const hit of text.matchAll(/W\d{5}-abcdefghij|"source": ?"icloud-notes"/g)) found.words.set(p.slice(profile.length) + " " + hit[0], 1); };
        for (const t of [raw.toString("latin1"), raw.toString("utf16le"), raw.subarray(1).toString("utf16le")]) {
          if (t.includes("drainRuns")) found.own++;
          look(t);
          // in pieces that overlap: a run of many megabytes is too much for one match
          for (let at = 0; at < t.length; at += 60_000) for (const m of t.slice(at, at + 61_000).matchAll(/[A-Za-z0-9+/]{120,}/g)) for (const k of [0, 1, 2, 3]) look(Buffer.from(m[0].slice(k), "base64").toString("latin1"));
        }
      } } };
    walk(profile);
    check("the search reads the profile: it finds the extension's own numbers", found.own > 0 && found.files > 20, found);
    check("the closed browser's profile holds not one word of the note", found.words.size === 0, [found.words.size, [...found.words.keys()].slice(0, 5)]);
  },
};

// ---------- 4. the background alone ----------
async function background() {
  console.log("The background script");
  const ICLOUD = "https://www.icloud.com/*", OUTLOOK = ["https://outlook.live.com/*", "https://outlook.office.com/*", "https://outlook.office365.com/*"];
  function make(store = {}, { grant = null, answer = null, stubborn = false, tabGone = false } = {}) {
    const log = { removed: [], downloads: [], injected: [], tabs: [], erased: [], blobs: 0, revoked: 0, told: [], pages: 0, closed: 0 }, on = {};
    const given = new Set(grant || [ICLOUD, ...OUTLOOK, "https://takeout.google.com/*"]);
    const event = (name) => ({ addListener: (f) => { on[name] = f; } });
    const chrome = {
      runtime: { id: "self", getURL: (p) => "chrome-extension://self/" + p, onMessage: event("message"), onStartup: event("startup"), onInstalled: event("installed"),
        getContexts: async () => (log.pages > log.closed ? [{}] : []),
        sendMessage: async (m) => { if (m.type === "drain-blob") { log.blobs++; return { url: "blob:chrome-extension://self/" + log.blobs }; } if (m.type === "drain-blob-done") log.revoked++; return { ok: true }; } },
      offscreen: { createDocument: async () => { log.pages++; }, closeDocument: async () => { if (log.pages <= log.closed) throw new Error("no document"); log.closed++; } },
      storage: { local: { get: async (k) => ({ [k]: store[k] && JSON.parse(JSON.stringify(store[k])) }), set: async (o) => { Object.assign(store, JSON.parse(JSON.stringify(o))); }, remove: async (k) => { delete store[k]; } } },
      permissions: { onAdded: event("added"), contains: async (p) => p.origins.every((o) => given.has(o)), remove: async (p) => { log.removed.push(...p.origins); if (stubborn) throw new Error("required"); p.origins.forEach((o) => given.delete(o)); return true; } },
      downloads: { download: async (d) => { log.downloads.push(d); return log.downloads.length; }, search: async ({ id }) => [{ state: "complete", exists: true, fileSize: 5, filename: "/home/x/" + log.downloads[id - 1].filename }], erase: async ({ id }) => { log.erased.push(id); return [id]; } },
      tabs: { create: async (t) => { log.tabs.push(t); return { id: 8 + log.tabs.length }; }, update: async () => { if (tabGone) throw new Error("No tab with id: 9."); }, sendMessage: async (id, m) => { log.told.push(m.what); return answer; }, onUpdated: event("updated"), onRemoved: event("removed") },
      scripting: { executeScript: async (x) => { log.injected.push(x.target.tabId); } },
      action: { onClicked: event("clicked") },
    };
    // three seconds after Stop are thirty milliseconds here
    const box = vm.createContext({ chrome, URL: { }, setTimeout: (f, ms) => setTimeout(f, ms / 100), Date, atob, Blob, Promise, console, fetch: async () => ({ json: async () => ({ id: "flow" }) }) });
    vm.runInContext(read("src/background.js"), box);
    const send = (msg, sender) => new Promise((res) => { if (on.message(msg, sender, res) !== true) res("unheard"); });
    return { store, log, on, send, given, page: (m) => send(m, { id: "self", url: "chrome-extension://self/ui/page.html", tab: { id: 1 } }),
      site: (m, tab = 9, frameId = 0) => send(m, { id: "self", url: "https://www.icloud.com/notes/", tab: { id: tab }, frameId }) };
  }
  const file = { type: "drain-save", name: "n-1.note.json", dataUrl: "data:application/json;base64,e30=" };
  const start = { type: "drain-start", flowId: "icloud-notes", limit: 3 };
  const hours = (h) => Date.now() - h * 3600 * 1000;
  const run = (flowId, more = {}) => ({ drainActive: { flowId, tabId: 9, folder: "20261221-100000", at: Date.now(), ...more }, drainRuns: { [flowId]: { state: "paused" } } });

  let b = make();
  check("a site cannot start a run", (await b.site(start)) === "unheard" && b.log.tabs.length === 0);
  const other = { id: "other", url: "chrome-extension://self/ui/page.html", tab: { id: 1 } };
  check("another extension is not heard, even with this one's address", (await b.send(start, other)) === "unheard" && (await b.send({ type: "drain-flow" }, { ...other, url: "https://www.icloud.com/", tab: { id: 9 } })) === "unheard" && b.log.tabs.length === 0);
  check("nothing is saved without a run", (await b.site(file)).ok === false && b.log.downloads.length === 0);
  check("an unknown flow does not start", (await b.page({ ...start, flowId: "__proto__" })).ok === false);
  check("a run starts in a tab of its own", (await b.page(start)).ok && b.store.drainActive.tabId === 9 && b.store.drainActive.limit === 3, b.store);
  check("a second run waits", (await b.page(start)).error === "another run" && b.given.has(ICLOUD));
  check("another tab cannot save", (await b.site(file, 8)).ok === false);
  check("the run's tab gets the run and its flow, no other tab does", (await b.site({ type: "drain-flow" })).run.flowId === "icloud-notes" && (await b.site({ type: "drain-flow" }, 8)) === null);
  check("one frame has the run: the first that claims it", (await b.site({ type: "drain-claim" }, 9, 3)).ok && !(await b.site({ type: "drain-claim" }, 9, 4)).ok && (await b.site({ type: "drain-claim" }, 9, 3)).ok);
  check("another frame saves nothing and tells nothing", (await b.site(file, 9, 4)).ok === false && (await b.site({ type: "drain-progress", state: "done" }, 9, 4)).ok === false && !!b.store.drainActive);
  const saved = await b.site(file, 9, 3);
  check("the run's frame can, into the run's folder, never over a file", saved.ok && /^Drain\/icloud-notes\/\d{8}-\d{6}\/n-1\.note\.json$/.test(b.log.downloads[0].filename) && b.log.downloads[0].conflictAction === "uniquify", b.log.downloads);
  check("the address of a file holds nothing of it, and the browser's list keeps no entry", b.log.downloads.every((d) => d.url.startsWith("blob:")) && !JSON.stringify(b.log).includes("e30=") && b.log.erased.join() === "1" && b.log.revoked === 1, b.log);
  for (const name of ["../x", "/x", "a/../b", ".hidden", "a/.b", "a/b/c", "", "a\\b", "x".repeat(161), 7, "a:b"]) check(`refused as a file name: ${JSON.stringify(name).slice(0, 20)}`, (await b.site({ ...file, name }, 9, 3)).ok === false);
  for (const dataUrl of ["https://evil.example/x", "javascript:1", "data:text/html,<b>", null]) check(`refused as a file: ${String(dataUrl).slice(0, 24)}`, (await b.site({ ...file, dataUrl }, 9, 3)).ok === false);
  check("only the run's tab gets the scripts", (await b.on.updated(8, { status: "complete" }), await b.on.updated(9, { status: "loading" }), await b.on.updated(9, { status: "complete" }), b.log.injected.join()) === "9");
  check("after a new page any frame can have the run again", (await b.site({ type: "drain-claim" }, 9, 7)).ok);
  await b.site({ type: "drain-progress", state: "running", done: 1, total: 3, failed: 0, requests: 0, title: "secret", reason: "x".repeat(900) }, 9, 7);
  check("progress keeps numbers and a short reason, no words of a note", b.store.drainRuns["icloud-notes"].done === 1 && !JSON.stringify(b.store).includes("secret") && b.store.drainRuns["icloud-notes"].reason.length === 600, b.store.drainRuns);
  check("during the run the access stays", b.log.removed.length === 0);
  await b.site({ type: "drain-progress", state: "done", done: 3, total: 3 }, 9, 7);
  check("at its end the access goes back and nothing is armed", !b.given.has(ICLOUD) && !b.store.drainActive && b.store.drainRuns["icloud-notes"].accessKept === false, b.log.removed);
  check("after the end the tab can save no more", (await b.site(file, 9, 7)).ok === false);

  console.log("The site access on every way a run ends");
  b = make({}, { grant: [] });
  check("without the access nothing starts", (await b.page(start)).error === "no access" && b.log.tabs.length === 0 && !b.store.drainActive);
  b = make(); await b.page(start);
  check("a second service during a run: its access goes back at once, the run's stays", (await b.page({ type: "drain-start", flowId: "outlook-web-mail" })).error === "another run" && !OUTLOOK.some((o) => b.given.has(o)) && b.given.has(ICLOUD), [...b.given]);
  b = make({}, { tabGone: true });
  check("a start that fails: nothing armed, the access given back, the reason said", (await b.page(start)).ok === false && !b.store.drainActive && !b.given.has(ICLOUD) && b.store.drainRuns["icloud-notes"].state === "failed", b.store);
  b = make(run("icloud-notes", { at: hours(13) }));
  check("a run older than 12 hours ends at its first message", (await b.site({ type: "drain-progress", state: "running", done: 1 })).ok === false && !b.store.drainActive && !b.given.has(ICLOUD) && b.store.drainRuns["icloud-notes"].state === "stopped", b.store);
  b = make(run("icloud-notes", { at: hours(13) })); await b.on.updated(9, { status: "complete" });
  check("or when its page is loaded again", b.log.injected.length === 0 && !b.store.drainActive && !b.given.has(ICLOUD));
  b = make(run("outlook-web-mail", { at: hours(13) }));
  check("a new run after such a one: the old access goes back, the new run has its own", (await b.page(start)).ok && !OUTLOOK.some((o) => b.given.has(o)) && b.given.has(ICLOUD) && b.store.drainActive.flowId === "icloud-notes" && b.store.drainRuns["outlook-web-mail"].state === "stopped", [...b.given]);
  await b.site({ type: "drain-step", step: 4 }, 77);
  check("a step told by another tab changes nothing", b.store.drainActive.step === 0);
  b = make(run("icloud-notes")); await b.on.startup();
  check("a browser start ends what was open and gives every access back", !b.store.drainActive && b.given.size === 0, [...b.given]);
  b = make(); await b.page(start); await b.on.removed(9);
  check("closing the tab gives the access back", !b.given.has(ICLOUD) && b.store.drainRuns["icloud-notes"].state === "stopped");
  b = make(); b.on.added({ origins: [ICLOUD] }); await sleep(200);
  check("an access that no run took goes back", b.given.size === 0, [...b.given]);
  b = make(); b.on.added({ origins: [ICLOUD] }); await b.page(start); await sleep(200);
  check("the one a run took stays", b.given.has(ICLOUD) && b.given.size === 1, [...b.given]);
  b = make({}, { answer: { ok: true } }); await b.page(start); await b.site({ type: "drain-claim" }, 9, 3); await b.on.updated(9, { status: "complete" });
  check("a frame that is added to the page does not get the run", b.log.injected.length === 0 && b.store.drainActive.frameId === 3);
  await b.page({ type: "drain-control", flowId: "icloud-notes", what: "stop" });
  check("a run that was stopped is given to nobody", !(await b.site({ type: "drain-claim" }, 9, 3)).ok && (await b.site({ type: "drain-look" }, 9, 4)).claimed && b.log.injected.length === 0);
  b = make(); await b.page(start); await b.page({ type: "drain-control", flowId: "icloud-notes", what: "stop" });
  check("also when it had no frame yet", !(await b.site({ type: "drain-claim" }, 9, 3)).ok);
  for (const answer of [null, { ok: true }]) {
    b = make({}, { answer }); await b.page(start); await b.page({ type: "drain-control", flowId: "icloud-notes", what: "stop" });
    const atOnce = !b.given.has(ICLOUD) && b.store.drainRuns["icloud-notes"].state === "stopped" && b.log.told.join() === "stop";
    const list = await b.site({ ...file, name: "drain.json" }); await sleep(120);
    check(`Stop takes the access at once, the run may still write its list, then it is over (${answer ? "the tab answers" : "the tab is silent"})`, atOnce && list.ok && !b.store.drainActive, b.store);
  }
  b = make(run("icloud-notes", { stopping: Date.now() - 60_000 }));
  check("a run that was stopped and never ended does not hold up the next", (await b.page(start)).ok, b.store);
  b = make({}, { stubborn: true }); await b.page(start); await b.on.removed(9);
  check("a browser that keeps the access: the page is told", b.store.drainRuns["icloud-notes"].accessKept === true);
  b = make(); await b.page({ ...start, record: true });
  check("a recording has a state of its own", b.store.drainRuns["icloud-notes"].state === "recording");
  await b.site({ type: "drain-end" });
  check("and gives the access back", !b.given.has(ICLOUD) && !b.store.drainActive && b.store.drainRuns["icloud-notes"].state === "recorded");
  b = make({ "drainRecorded:icloud-notes": { id: "icloud-notes" } });
  check("only the extension's page can delete a recording", (await b.site({ type: "drain-forget", flowId: "icloud-notes" })) === "unheard" && !!b.store["drainRecorded:icloud-notes"] && (await b.page({ type: "drain-forget", flowId: "icloud-notes" })).ok && !b.store["drainRecorded:icloud-notes"]);

  // the page that makes the addresses
  let ear = null; const made = [];
  const box = vm.createContext({ chrome: { runtime: { id: "self", onMessage: { addListener: (f) => { ear = f; } } } }, URL: { createObjectURL: (blob) => { made.push(blob.size); return "blob:x"; }, revokeObjectURL: () => {} }, Blob, atob, Uint8Array });
  vm.runInContext(read("ui/blobs.js"), box);
  const heard = (msg, sender) => { let got = null; ear(msg, sender, (r) => { got = r; }); return got; };
  const ask = { type: "drain-blob", dataUrl: "data:application/octet-stream;base64,e30=" };
  check("only the background gets an address from the hidden page", heard(ask, { id: "other" }) === null && heard(ask, { id: "self", tab: { id: 9 } }) === null && heard(ask, { id: "self" })?.url === "blob:x" && made.join() === "2", made);
}

// ---------- 5. the package ----------
function packaged() {
  console.log("The package");
  const m = JSON.parse(read("manifest.json"));
  check("no site access and no broad permission by default", m.permissions.sort().join() === "downloads,offscreen,scripting,storage" && !m.host_permissions && !m.content_scripts && !m.externally_connectable && !m.web_accessible_resources, m);
  check("the optional sites are single hosts over https", m.optional_host_permissions.every((h) => /^https:\/\/[a-z0-9.-]+\/\*$/.test(h)), m.optional_host_permissions);
  const back = read("src/background.js");
  const used = [...back.matchAll(/"(https:\/\/[^"]+\/\*)"/g)].map((x) => x[1]);
  check("they are the ones the flows ask for", [...new Set(used)].sort().join() === [...m.optional_host_permissions].sort().join(), used);
  check("the policy lets the extension's pages load and ask nothing outside", /default-src 'none'/.test(m.content_security_policy.extension_pages) && /connect-src 'self'/.test(m.content_security_policy.extension_pages) && !/https?:|\*|unsafe/.test(m.content_security_policy.extension_pages));
  const files = ["src/words.js", "src/background.js", "src/content.js", "src/engine.js", "src/items.js", "src/overlay.js", "src/recorder.js", "ui/blobs.js", "ui/page.js", "ui/words.js", "ui/guides.js"];
  const code = (f) => read(f).replace(/\/\*[\s\S]*?\*\//g, "").replace(/(^|\s)\/\/.*$/gm, "");
  const asks = files.flatMap((f) => [...code(f).matchAll(/\bfetch\([^)]*\)?/g)].map((x) => f + ": " + x[0]));
  check("three places ask for something: two for the extension's own files, one for a file of the page", asks.length === 4 && asks.filter((a) => a.includes("getURL")).length === 2 && asks.filter((a) => a.startsWith("src/items.js")).length === 2, asks);
  for (const word of ["XMLHttpRequest", "WebSocket", "sendBeacon", "EventSource", "document.cookie", "chrome.cookies", "localStorage", "eval(", "new Function", "importScripts", "nativeMessaging", "sendNativeMessage"]) {
    const where = files.filter((f) => code(f).includes(word));
    check(`no ${word}`, where.length === 0, where);
  }
  check("no page is written to with HTML of a string", files.every((f) => !/(innerHTML|outerHTML)\s*=(?!=)|insertAdjacentHTML|document\.write/.test(code(f))));
  check("no file goes to the browser with a data: address", !/url: *msg\.dataUrl/.test(back) && /downloads\.download\(\{ url,/.test(back));
  for (const id of ["icloud-notes", "google-takeout", "outlook-web-mail"]) {
    const f = flow(id), all = JSON.stringify(f).toLowerCase();
    check(`${id}: names no delete, no trash, no move`, !f.trash && !/delete|löschen|trash|papierkorb|verschieben|"move/.test(all));
  }
  const box = vm.createContext({ module: { exports: {} } });
  vm.runInContext(read("ui/words.js"), box); const W = box.module.exports.DRAIN_WORDS;
  const keys = (o, p = "") => Object.entries(o).flatMap(([k, v]) => (typeof v === "object" ? keys(v, p + k + ".") : [p + k])).sort().join();
  check("every word is there in English and German", keys(W.en) === keys(W.de));
  vm.runInContext(read("ui/guides.js"), box); const G = box.module.exports.DRAIN_GUIDES;
  check("every guide has its steps in both languages", G.length === 7 && G.every((g) => g.steps.en.length === g.steps.de.length && (!g.url || g.url.startsWith("https://"))));
  check("German says Sie", !/\b(du|dein|deine|dir|dich)\b/i.test(JSON.stringify([W.de, G.map((g) => g.steps.de)])));
  console.log("  package " + createHash("sha256").update(files.map(read).join("\0")).digest("hex").slice(0, 16));
}

// ---------- which parts ----------
const PARTS = { package: packaged, background, pages, whole, ...CASES };
const want = process.argv.slice(3);
for (const w of want) if (!PARTS[w]) { console.error(`no part ${w}: ${Object.keys(PARTS).join(" ")}`); process.exit(2); }
for (const [name, part] of Object.entries(PARTS)) {
  if (want.length && !want.includes(name)) continue;
  OUT = path.join(COPIED, name);
  if (CASES[name]) console.log(name.replaceAll("_", " "));
  try { await part(); } catch (e) { failed++; console.log(`  FAIL ${name} ` + (e.stack || e)); }
}
console.log(`${pass} ok, ${failed} failed`);
process.exit(failed ? 1 : 0);
