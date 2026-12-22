// Azlin Drain, the page: what can be copied, the consent for each run, the progress of the runs, and the guides to the official exports.
(function () {
  "use strict";
  const api = globalThis.browser || globalThis.chrome;
  const lang = navigator.language.startsWith("de") ? "de" : "en";
  const W = DRAIN_WORDS[lang];
  const fmt = (s, v) => s.replace(/\{(\w+)\}/g, (_, k) => v[k] ?? "");
  const $ = (id) => document.getElementById(id);
  const el = (tag, props = {}, ...kids) => { const e = Object.assign(document.createElement(tag), props); e.append(...kids.filter(Boolean)); return e; };
  const button = (label, onclick, cls = "") => el("button", { type: "button", textContent: label, onclick, className: cls });

  // `origins` is what the browser asks the person for; the background starts nothing without it.
  const FLOWS = [
    { id: "icloud-notes", name: "iCloud Notes", app: "AzNotes", origins: ["https://www.icloud.com/*"], items: true },
    { id: "google-takeout", name: "Google Takeout", origins: ["https://takeout.google.com/*"] },
    { id: "outlook-web-mail", name: "Outlook", origins: ["https://outlook.live.com/*", "https://outlook.office.com/*", "https://outlook.office365.com/*"], items: true },
  ];
  const flows = {}; // the flows' own files: pace and limits come from there
  let runs = {}, progress = {}, recorded = {}, message = {}, armed = false;

  document.documentElement.lang = lang;
  $("copy-title").textContent = W.copy;
  $("files-title").textContent = W.files;

  function closeConsent() { $("consent").hidden = true; $("consent").replaceChildren(); }

  // What this run reads and does, where it puts it, how long it has access. The person's click on the button starts it; the browser asks too,
  // unless it was given this access before.
  function consentRows(f, { record, auto }) {
    const j = flows[f.id] || {}, sites = f.origins.map((o) => new URL(o.replace("/*", "/")).hostname);
    const access = [W.access, fmt(W.accessValue, { sites: sites.join(", ") })];
    if (record) return [[W.reads, W.recordReads], [W.does, W.records], [W.savesTo, fmt(W.recordFolder, { id: f.id })], access];
    if (!f.items) return [[W.reads, W.exportReads], [W.does, auto ? W.exportAuto : W.exportGuide], [W.savesTo, W.exportSaves], access];
    const t = j.throttle || {}, more = (j.hosts || []).filter((h) => !sites.includes(h));
    return [[W.reads, W.data[f.id]], [W.does, W.copies], [W.savesTo, fmt(W.folder, { id: f.id })], access,
      more.length ? [W.loads, fmt(W.loadsValue, { hosts: more.join(", ") })] : null,
      [W.pace, fmt(W.paceItems, { min: t.minMs / 1000, max: (t.minMs + t.jitterMs) / 1000, n: j.maxPerRun })]].filter(Boolean);
  }

  function consent(f, { record = false, resume = false } = {}) {
    // one run at a time: with another one open the browser is not even asked, or its access would be given for nothing
    if (armed) { message[f.id] = W.busy; draw(); return; }
    const box = $("consent");
    const test = f.items && !record && !resume ? el("input", { type: "checkbox", id: "test", checked: !progress[f.id + ":test"] }) : null;
    const auto = !f.items && !record ? el("input", { type: "checkbox", id: "auto" }) : null;
    const list = el("dl");
    const fill = () => list.replaceChildren(...consentRows(f, { record, auto: !!auto?.checked }).flatMap(([k, v]) => [el("dt", { textContent: k }), el("dd", { textContent: v })]));
    fill();
    if (auto) auto.onchange = fill;
    const go = () => {
      if (armed) { closeConsent(); message[f.id] = W.busy; draw(); return; }
      // the browser wants its question inside the click: nothing is awaited before it
      const asked = api.permissions.request({ origins: f.origins });
      const msg = { type: "drain-start", flowId: f.id, record, resume, auto: !!auto?.checked, limit: test?.checked ? 3 : 0 };
      asked.then(async (given) => {
        closeConsent();
        const r = given ? await api.runtime.sendMessage(msg) : { ok: false, error: "no access" };
        message[f.id] = r?.ok ? "" : r?.error === "another run" ? W.busy : r?.error === "no access" ? W.noAccess : fmt(W.error, { why: r?.error || "?" });
        draw();
      }, (e) => { message[f.id] = fmt(W.error, { why: e.message }); draw(); });
    };
    const start = button(W.allow, go, "first");
    box.replaceChildren(...[el("h3", { id: "consent-title", textContent: f.name + (record ? ": " + W.record : "") }), list, test && el("label", {}, test, " " + W.test),
      auto && el("label", {}, auto, " " + W.auto), start, " ", button(W.cancel, closeConsent)].filter(Boolean));
    box.hidden = false;
    start.focus();
  }

  const control = (f, what) => api.runtime.sendMessage({ type: "drain-control", flowId: f.id, what });

  function row(f) {
    const run = runs[f.id], live = run && ["running", "paused", "recording"].includes(run.state);
    const head = el("div", { className: "head" }, el("h3", { textContent: f.name }));
    const canGoOn = progress[f.id] && progress[f.id].done.length > 0 && !live && run && run.state !== "done";
    const usable = !f.items || flows[f.id]?.recorded || recorded[f.id];
    if (live) {
      if (run.state !== "recording") head.append(button(run.state === "paused" ? W.resume : W.pause, () => control(f, run.state === "paused" ? "resume" : "pause")));
      head.append(button(W.stop, () => control(f, "stop")));
    } else {
      if (canGoOn) head.append(button(W.goOn, () => consent(f, { resume: true }), "first"));
      if (usable) head.append(button(f.items ? (canGoOn ? W.again : W.begin) : W.request, () => consent(f), canGoOn ? "" : "first"));
      if (f.items) head.append(button(W.record, () => consent(f, { record: true }), usable ? "" : "first"));
      if (recorded[f.id]) head.append(button(W.forget, () => api.runtime.sendMessage({ type: "drain-forget", flowId: f.id })));
    }
    const box = el("div", { className: "row", id: "flow-" + f.id }, head);
    if (!usable && !live) box.append(el("div", { className: "state", textContent: W.needsRecording }));
    if (run) {
      const words = [run.test ? W.testRun : "", W[run.state] || run.state, run.total == null ? (run.state === "running" && f.items ? W.counting : "") : fmt(W.numbers, { done: run.done, total: run.total }),
        run.failed ? fmt(W.notCopied, { n: run.failed }) : "", run.requests ? fmt(W.requests, { n: run.requests }) : "", run.reason || ""];
      box.append(el("div", { className: "state" + (run.state === "failed" ? " bad" : ""), role: "status", textContent: words.filter(Boolean).join(" · ") }));
      if (live && run.total) box.append(el("progress", { max: run.total, value: run.done }));
      if (f.app && run.state !== "running" && run.done) box.append(el("div", { className: "into", textContent: fmt(W.importWith, { app: f.app }) }));
    }
    if (run?.accessKept) box.append(el("div", { className: "state bad", role: "alert", textContent: W.accessKept }));
    if (message[f.id]) box.append(el("div", { className: "state bad", role: "alert", textContent: message[f.id] }));
    return box;
  }

  function draw() { $("flows").replaceChildren(...FLOWS.map(row)); }

  function guide(g) {
    const steps = el("ol", {}, ...g.steps[lang].map((s) => el("li", { textContent: s })));
    return el("details", { className: "row", id: "guide-" + g.id }, el("summary", { textContent: g.name }), steps,
      g.url && button(W.open, () => api.tabs.create({ url: g.url })), el("div", { className: "into", textContent: fmt(W.importWith, { app: g.app }) }));
  }

  async function load() {
    const all = await api.storage.local.get(null);
    runs = all.drainRuns || {};
    const a = all.drainActive;
    armed = !!a && !(a.stopping && Date.now() - a.stopping > 6000); // as in the background: a stopped run is over soon
    progress = Object.fromEntries(Object.entries(all).filter(([k]) => k.startsWith("drainProgress:")).map(([k, v]) => [k.slice("drainProgress:".length), v]));
    recorded = Object.fromEntries(Object.keys(all).filter((k) => k.startsWith("drainRecorded:")).map((k) => [k.slice("drainRecorded:".length), true]));
    draw();
  }
  api.storage.onChanged.addListener((_, area) => { if (area === "local") load(); });
  $("guides").replaceChildren(...DRAIN_GUIDES.map(guide));
  Promise.all(FLOWS.map(async (f) => { flows[f.id] = await (await fetch(api.runtime.getURL(`flows/${f.id}.json`))).json(); })).then(load);
})();
