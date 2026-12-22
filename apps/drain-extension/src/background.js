// Azlin Drain, background: starts a run in a tab of its own, injects the content scripts into that tab only, saves the files a run
// copied, and gives the site access back when the run ends.
//
// What leaves this extension: nothing. It has no server, makes no request of its own (the content security policy allows none but its
// own files) and keeps no password, cookie or token. A run copies; there is no code here or in src/ that deletes or moves at a service.
const api = globalThis.browser || globalThis.chrome;

// The runs the page may start. `origins` is all the access a run asks for. The extension's own page asks the person before every run; the
// browser asks too, at least the first time (Chromium gives an access that was given back once again without a question).
const FLOWS = {
  "icloud-notes": { url: "https://www.icloud.com/notes/", origins: ["https://www.icloud.com/*"] },
  "google-takeout": { url: "https://takeout.google.com/", origins: ["https://takeout.google.com/*"] },
  "outlook-web-mail": { url: "https://outlook.live.com/mail/0/", origins: ["https://outlook.live.com/*", "https://outlook.office.com/*", "https://outlook.office365.com/*"] },
};
const ALL_ORIGINS = [...new Set(Object.values(FLOWS).flatMap((f) => f.origins))];
const SCRIPTS = ["src/words.js", "src/engine.js", "src/items.js", "src/overlay.js", "src/recorder.js", "src/content.js"];
const MAX_AGE_MS = 12 * 3600 * 1000; // no run is longer; the content script ends one that waits for the person for half an hour
const STOP_MS = 3000; // after Stop the site access is gone at once; the run has this long to write its list
const UNUSED_MS = 10_000; // an access that no run took by then goes back
const MAX_FILE_CHARS = 60 * 1024 * 1024; // one file as base64: a message holds 64 MiB
const FOLDER = /^[0-9]{8}-[0-9]{6}$/;
const STATES = ["running", "paused", "done", "stopped", "failed", "limit"];
const ENDED = ["done", "stopped", "failed", "limit"];

const known = (id) => typeof id === "string" && Object.hasOwn(FLOWS, id);
const fromSelf = (sender) => !!sender && sender.id === api.runtime.id;
const get = async (key) => (await api.storage.local.get(key))[key];
const active = async () => (await get("drainActive")) || null;
const since = (t) => (typeof t === "number" && Date.now() >= t ? Date.now() - t : Infinity);
// a run that was told to stop is over soon, also when this script was not there any more to end it
const fresh = (a) => !!a && since(a.at) < MAX_AGE_MS && !(a.stopping && since(a.stopping) > 2 * STOP_MS);
const text = (v, max) => (typeof v === "string" ? v.replace(/[\u0000-\u001f\u007f]/g, " ").slice(0, max) : "");
const count = (v) => (Number.isInteger(v) && v >= 0 && v <= 10_000_000 ? v : 0);

// One change of a stored value at a time: two messages never write over each other's half.
let queue = Promise.resolve();
function change(key, f) {
  const next = queue.then(async () => {
    const value = f(await get(key));
    if (value !== undefined) await api.storage.local.set({ [key]: value });
    return value;
  });
  queue = next.catch(() => {});
  return next;
}
const note = (flowId, patch) => change("drainRuns", (runs) => ({ ...runs, [flowId]: { ...runs?.[flowId], ...patch, at: Date.now() } }));

// ---- the site access ----

// Gives back the access of `flowId` (all of it without one) that no open run needs. A browser that does not take it back is not kept quiet
// about: the page says that the access is still there.
async function giveBack(flowId) {
  const a = await active();
  const needed = a && !a.stopping && known(a.flowId) ? FLOWS[a.flowId].origins : [];
  const origins = (known(flowId) ? FLOWS[flowId].origins : ALL_ORIGINS).filter((o) => !needed.includes(o));
  if (!origins.length) return;
  try { await api.permissions.remove({ origins }); } catch {}
  let kept = false;
  for (const o of origins) kept = kept || (await api.permissions.contains({ origins: [o] }).catch(() => false));
  if (known(flowId)) await note(flowId, { accessKept: kept });
}

// Ends the armed run: no script is injected any more, nothing is saved, and the site access goes back.
async function disarm(flowId, state, reason) {
  const a = await active();
  if (!a || (flowId && a.flowId !== flowId)) return;
  await api.storage.local.remove("drainActive");
  if (state) await note(a.flowId, { state, ...(reason ? { reason } : {}) });
  await giveBack(a.flowId);
  if (api.offscreen) await api.offscreen.closeDocument().catch(() => {});
}

// The open run, if `sender` is the frame it runs in. A run that is too old ends at the first message that finds it.
async function runOf(sender) {
  const a = await active();
  if (!a || a.tabId !== sender.tab?.id) return null;
  if (!fresh(a)) { await disarm(a.flowId, "stopped"); return null; }
  return a;
}
const ownFrame = (a, sender) => a.frameId === undefined || a.frameId === sender.frameId;

// ---- the files ----

let making = null;
async function blobPage() {
  const there = await api.runtime.getContexts({ contextTypes: ["OFFSCREEN_DOCUMENT"] });
  if (there.length) return;
  making ||= api.offscreen.createDocument({ url: "ui/blobs.html", reasons: ["BLOBS"], justification: "Addresses for the files of a run that hold nothing of their content" }).finally(() => { making = null; });
  await making;
}
// An address for the file that holds nothing of its content: a data: address would stay in the browser's profile with every word.
async function addressOf(dataUrl) {
  if (typeof URL.createObjectURL === "function") { // Firefox: the background is a page
    const bytes = Uint8Array.from(atob(dataUrl.slice(dataUrl.indexOf(",") + 1)), (c) => c.charCodeAt(0));
    const url = URL.createObjectURL(new Blob([bytes], { type: "application/octet-stream" }));
    return { url, done: () => URL.revokeObjectURL(url) };
  }
  await blobPage();
  const made = await api.runtime.sendMessage({ type: "drain-blob", dataUrl });
  if (!made?.url?.startsWith("blob:")) throw new Error("no address for the file");
  return { url: made.url, done: () => api.runtime.sendMessage({ type: "drain-blob-done", url: made.url }).catch(() => {}) };
}

function waitComplete(id) {
  return new Promise((resolve) => {
    const check = async () => {
      const [d] = await api.downloads.search({ id });
      if (!d) return resolve({ ok: false, error: "the browser has no record of the file" });
      if (d.state === "complete") return resolve({ ok: d.exists !== false && d.fileSize > 0, size: d.fileSize, file: d.filename.split(/[\\/]/).pop() });
      if (d.state === "interrupted") return resolve({ ok: false, error: d.error });
      setTimeout(check, 200);
    };
    check().catch((e) => resolve({ ok: false, error: String(e?.message || e) }));
  });
}

// A file name inside the run's folder: at most one folder deep, no dots at the start, nothing but plain characters.
function plainName(n) {
  if (typeof n !== "string" || n.length > 160 || !/^[A-Za-z0-9._/-]+$/.test(n)) return false;
  const parts = n.split("/");
  return parts.length <= 2 && parts.every((p) => p && !p.startsWith("."));
}

async function save(msg, sender) {
  const a = await runOf(sender);
  const why = !a || !ownFrame(a, sender) ? "no run in this frame"
    : typeof msg.dataUrl !== "string" || !/^data:[a-z0-9.+/-]*;base64,/i.test(msg.dataUrl) ? "not a base64 data: URL"
    : msg.dataUrl.length > MAX_FILE_CHARS ? "too large"
    : !plainName(msg.name) ? "bad file name" : null;
  if (why) return { ok: false, error: "refused: " + why };
  const folder = a.record ? "recorded" : a.folder;
  const { url, done } = await addressOf(msg.dataUrl);
  let id;
  try {
    // never over a file: the browser numbers a second one, and the answer says the name it took. The run's own list is the one
    // exception: a run that goes on writes it anew.
    const conflictAction = msg.name === "drain.json" ? "overwrite" : "uniquify";
    id = await api.downloads.download({ url, filename: `Drain/${a.flowId}/${folder}/${msg.name}`, conflictAction, saveAs: false });
    return await waitComplete(id);
  } finally {
    done();
    // the file is there; the browser's list of downloads needs no entry per note
    if (id !== undefined) await api.downloads.erase({ id }).catch(() => {});
  }
}

// ---- the runs ----

const stamp = (d = new Date()) => d.toISOString().slice(0, 19).replace(/[-:]/g, "").replace("T", "-");

// A start from the extension's own page, after the person allowed it there and in the browser. A start that does not end in a run gives the
// access back that was just given.
async function start(msg) {
  if (!known(msg.flowId)) return { ok: false, error: "unknown flow" };
  let r;
  try { r = await arm(msg); } catch (e) {
    const a = await active();
    if (a?.flowId === msg.flowId) await disarm(a.flowId, "failed", text(e?.message, 200));
    r = { ok: false, error: text(String(e?.message || e), 200) };
  }
  if (!r.ok) await giveBack(msg.flowId);
  return r;
}

async function arm(msg) {
  const f = FLOWS[msg.flowId];
  if (!(await api.permissions.contains({ origins: f.origins }))) return { ok: false, error: "no access" };
  const before = await active();
  if (fresh(before)) return { ok: false, error: "another run" };
  // an old run nobody ended: it ends now, with its access, except what this one was just given
  if (before) {
    await api.storage.local.remove("drainActive");
    await note(before.flowId, { state: "stopped" });
    if (before.flowId !== msg.flowId) await giveBack(before.flowId);
  }
  const record = msg.record === true;
  const limit = Number.isInteger(msg.limit) && msg.limit > 0 && msg.limit <= 1000 ? msg.limit : 0;
  // a run that was stopped goes on in its own folder; a test run and a new run get a new one
  const progress = await get("drainProgress:" + msg.flowId);
  const goOn = msg.resume === true && !limit && !record && progress && FOLDER.test(progress.folder || "");
  const folder = goOn ? progress.folder : stamp();
  if (!goOn && !limit && !record) await api.storage.local.remove("drainProgress:" + msg.flowId);
  const tab = await api.tabs.create({ url: "about:blank" });
  await api.storage.local.set({ drainActive: { flowId: msg.flowId, step: 0, record, auto: msg.auto === true, limit, folder, tabId: tab.id, at: Date.now() } });
  await note(msg.flowId, record
    ? { state: "recording", reason: "", accessKept: false }
    : { state: "running", done: goOn ? progress.done.length : 0, total: null, failed: 0, requests: 0, test: !!limit, folder, reason: "", accessKept: false });
  await api.tabs.update(tab.id, { url: f.url });
  return { ok: true, tabId: tab.id };
}

// Stop: the site access is gone at once, whatever the tab does; the run has a moment to write its list, then it is over.
async function stop(a) {
  await change("drainActive", (now) => (now?.tabId === a.tabId ? { ...now, stopping: Date.now() } : undefined));
  api.tabs.sendMessage(a.tabId, { type: "drain-control", what: "stop" }).catch(() => {});
  await giveBack(a.flowId);
  await note(a.flowId, { state: "stopped" });
  setTimeout(async () => { const now = await active(); if (now?.stopping && now.tabId === a.tabId) await disarm(a.flowId, "stopped"); }, STOP_MS);
}

async function control(msg) {
  const a = await active();
  if (!a || a.flowId !== msg.flowId || !["pause", "resume", "stop"].includes(msg.what)) return { ok: false };
  if (msg.what === "stop") await stop(a);
  else await api.tabs.sendMessage(a.tabId, { type: "drain-control", what: msg.what }).catch(() => {});
  return { ok: true };
}

async function inject(tabId) {
  // a page the run has no access to (a sign-in on another address) refuses the scripts: the run waits for the next load
  try { await api.scripting.executeScript({ target: { tabId, allFrames: true }, files: SCRIPTS }); } catch {}
}

const PAGE = {
  "drain-start": start,
  "drain-control": control,
  "drain-forget": async (msg) => { if (known(msg.flowId)) await api.storage.local.remove("drainRecorded:" + msg.flowId); return { ok: true }; },
};
const CONTENT = {
  // the run and its flow, for a frame of its tab
  "drain-flow": async (msg, sender) => {
    const a = await runOf(sender);
    if (!a || !known(a.flowId) || a.stopping) return null;
    return { run: a, flow: await (await fetch(api.runtime.getURL(`flows/${a.flowId}.json`))).json() };
  },
  // One frame does the run: the first that says it has what the run needs. The others go quiet.
  "drain-claim": async (msg, sender) => {
    const a = await runOf(sender);
    if (!a) return { ok: false };
    // a run that was told to stop is nobody's any more
    const now = await change("drainActive", (n) => (n?.tabId === a.tabId && n.frameId === undefined && !n.stopping ? { ...n, frameId: sender.frameId } : undefined)) || (await active());
    return { ok: now?.frameId === sender.frameId && !now.stopping };
  },
  // Nobody has it yet: a web app may have added its frame after the page was loaded.
  "drain-look": async (msg, sender) => {
    const a = await runOf(sender);
    if (a && a.frameId === undefined && !a.stopping) await inject(a.tabId);
    return { claimed: !a || !!a.stopping || a.frameId !== undefined };
  },
  "drain-save": save,
  "drain-step": async (msg, sender) => {
    const a = await runOf(sender);
    if (a && ownFrame(a, sender)) await change("drainActive", (n) => (n?.tabId === a.tabId ? { ...n, step: count(msg.step) } : undefined));
    return { ok: !!a };
  },
  // What the content script tells about its run: numbers, a state and a short reason. Nothing of the person's data is kept.
  "drain-progress": async (msg, sender) => {
    const a = await runOf(sender);
    if (!a || !ownFrame(a, sender) || !STATES.includes(msg.state)) return { ok: false };
    const state = a.stopping && !ENDED.includes(msg.state) ? "stopped" : msg.state;
    await note(a.flowId, { state, done: count(msg.done), total: msg.total === null ? null : count(msg.total), failed: count(msg.failed), requests: count(msg.requests), reason: text(msg.reason, 600) });
    if (ENDED.includes(msg.state)) await disarm(a.flowId);
    return { ok: true };
  },
  "drain-end": async (msg, sender) => {
    const a = await runOf(sender);
    if (a && ownFrame(a, sender)) await disarm(a.flowId, a.record ? "recorded" : undefined);
    return { ok: true };
  },
};
api.runtime.onMessage.addListener((msg, sender, reply) => {
  if (!fromSelf(sender) || !msg || typeof msg.type !== "string") return false;
  // the extension's page is a tab too: its own address tells it from a content script, which has the site's
  const page = typeof sender.url === "string" && sender.url.startsWith(api.runtime.getURL(""));
  const table = page ? PAGE : sender.tab ? CONTENT : {};
  if (!Object.hasOwn(table, msg.type)) return false;
  table[msg.type](msg, sender).then(reply, (e) => reply({ ok: false, error: String(e?.message || e) }));
  return true; // async reply
});

api.action.onClicked.addListener(() => api.tabs.create({ url: api.runtime.getURL("ui/page.html") }));

// Inject into the armed tab only, after each page load in it. A tab also says "complete" when only a frame was added: then the frame that has
// the run is still there and answers, and no other one gets it.
api.tabs.onUpdated.addListener(async (tabId, info) => {
  if (info.status !== "complete") return;
  const a = await active();
  if (!a || a.tabId !== tabId || a.stopping) return;
  if (!fresh(a)) return disarm(a.flowId, "stopped");
  if (a.frameId !== undefined && (await api.tabs.sendMessage(tabId, { type: "drain-alive" }, { frameId: a.frameId }).catch(() => null))?.ok) return;
  await change("drainActive", (n) => (n?.tabId === tabId ? { ...n, frameId: undefined } : undefined));
  await inject(tabId);
});
api.tabs.onRemoved.addListener(async (tabId) => {
  const a = await active();
  if (a && a.tabId === tabId) await disarm(a.flowId, "stopped");
});
// The browser was closed in the middle of a run: its tab is gone, and so is the reason for the access.
async function tidy() {
  const a = await active();
  if (a) await disarm(a.flowId, "stopped");
  await giveBack(null);
}
// The person said yes in the browser and closed the extension's page before it could start the run: nobody needs this access.
api.permissions.onAdded.addListener(() => { setTimeout(() => giveBack(null), UNUSED_MS); });
api.runtime.onStartup.addListener(tidy);
api.runtime.onInstalled.addListener(tidy);
