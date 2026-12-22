// Azlin Drain, content script: the background injects it into every frame of a run's tab. One frame does the run: the one that has the list
// (or the page itself for an export page). What it reads goes to the background as a file of the download folder and nowhere else.
(async function () {
  if (globalThis.__drainContentRan) return; // injected twice into the same page
  globalThis.__drainContentRan = true;
  const api = globalThis.browser || globalThis.chrome;
  const tell = (msg) => api.runtime.sendMessage(msg).catch(() => null);
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
  // Stop is heard from the first moment on, also while the list is still looked for. Only the frame that has the run says that it is there.
  let stopped = false, mine = false, control = () => {};
  api.runtime.onMessage.addListener((msg, sender, reply) => {
    if (sender.id !== api.runtime.id) return false;
    if (msg?.type === "drain-alive") reply({ ok: mine });
    else if (msg?.type === "drain-control") {
      if (msg.what === "stop") stopped = true;
      control(msg.what);
      reply({ ok: true });
    }
    return false;
  });
  const armed = await tell({ type: "drain-flow" });
  if (!armed) return;
  const { run, flow: bundled } = armed;
  const recKey = "drainRecorded:" + bundled.id;
  const recorded = (await api.storage.local.get(recKey))[recKey];
  const flow = run.record ? bundled : DrainEngine.withRecording(bundled, recorded);
  const re = new RegExp(flow.match);
  if (!re.test(location.href)) return;
  // the panel and the reasons speak the browser's language, as the extension's page does; the buttons of a site are looked for in the site's
  const lang = DrainWords.lang(), say = DrainWords.say(lang);
  const locales = [(document.documentElement.lang || lang).slice(0, 2) === "de" ? "de" : "en", "en"];

  // ---- which frame ----
  const outer = window.top === window;
  let ready;
  if (flow.kind === "steps") ready = () => outer;
  else if (run.record) {
    // the frame of the web app: the innermost one, and of several the largest first
    const inner = () => [...document.querySelectorAll("iframe")].some((f) => re.test(f.src));
    for (let n = 0; outer && !inner() && n < 8; n++) await sleep(500); // the app may add its frame late
    if (inner()) { if (outer) await tell({ type: "drain-look" }); return; }
    if (!outer) await sleep(Math.max(0, 600 - (innerWidth * innerHeight) / 2000));
    ready = () => true;
  } else ready = () => !!document.querySelector(flow.list.containerSelector) && !!document.querySelector(flow.list.itemSelector);
  const until = Date.now() + 30_000;
  for (let n = 1; !ready(); n++) {
    if (stopped) return;
    if (Date.now() > until) {
      if (outer && (await tell({ type: "drain-claim" }))?.ok) await tell({ type: "drain-progress", state: "failed", reason: say("noList"), done: 0, total: null, failed: 0, requests: 0 });
      return;
    }
    await sleep(500);
    if (outer && n % 4 === 0 && (await tell({ type: "drain-look" }))?.claimed) return;
  }
  if (stopped || !(await tell({ type: "drain-claim" }))?.ok) return;
  mine = true;

  const toDataUrl = (blob) => new Promise((res, rej) => { const f = new FileReader(); f.onload = () => res(f.result); f.onerror = () => rej(f.error); f.readAsDataURL(blob); });
  const save = async (blob, name) => tell({ type: "drain-save", name, dataUrl: (await toDataUrl(blob)).replace(/^data:[^,]*,/, "data:application/octet-stream;base64,") });

  if (run.record) {
    const rec = new DrainRecorder.Recorder(flow, { lang });
    const t = setInterval(() => rec.scan(), 1000);
    const close = () => { rec.detach(); panel.remove(); clearInterval(t); };
    const panel = new DrainRecorder.RecordPanel(rec, {
      onSave: async (f) => {
        await api.storage.local.set({ [recKey]: f });
        const saved = await save(new Blob([JSON.stringify(f, null, 2)], { type: "application/json" }), `${f.id}.json`);
        panel.say(saved?.ok ? (lang === "de" ? "Gespeichert: " : "Saved: ") + `Drain/${f.id}/recorded/${saved.file}` : lang === "de" ? "Nicht gespeichert" : "Not saved");
      },
      onClose: async () => { close(); await tell({ type: "drain-end" }); },
    });
    control = (what) => { if (what === "stop") close(); };
    if (stopped) return close();
    rec.scan();
    return;
  }

  let runner = null;
  const numbers = { state: "running", done: 0, total: null, failed: 0, requests: 0, reason: "" };
  const report = (patch) => { Object.assign(numbers, patch); return tell({ type: "drain-progress", ...numbers }); };
  const overlay = new DrainOverlay.Overlay(document, { lang, service: flow.service, onStop: () => control("stop"), onPause: (p) => control(p ? "pause" : "resume") });
  control = (what) => {
    if (what === "stop") { overlay.answer?.(false); runner?.stop(); }
    else if (runner) { runner.setPaused(what === "pause"); overlay.showPaused(what === "pause"); report({ state: what === "pause" ? "paused" : "running" }); }
  };

  if (flow.kind === "steps") {
    const total = flow.steps.length;
    const onEvent = async (ev) => {
      overlay.handle(ev);
      if (ev.type === "advanced") {
        await tell({ type: "drain-step", step: ev.index });
        await report({ done: ev.index, total });
      }
    };
    runner = new DrainEngine.StepMachine(flow, { mode: run.auto ? "auto" : "guide", locales, onEvent });
    if (stopped) runner.stop();
    let r;
    try { r = await runner.run(run.step || 0); } catch (e) { r = { status: "failed", reason: String(e?.message || e) }; }
    await report({ state: r.status === "done" ? "done" : r.status === "stopped" ? "stopped" : "failed", reason: r.reason ? say(r.reason) : "", ...(r.status === "done" ? { done: total, total } : {}) });
    return;
  }

  // A test run keeps its own progress, so that the full run starts from the top.
  const key = "drainProgress:" + flow.id + (run.limit ? ":test" : "");
  const onEvent = (ev) => {
    overlay.handle(ev);
    numbers.requests = ev.requests ?? numbers.requests;
    if (ev.type === "count") return report({ total: ev.total, done: ev.done });
    if (ev.type === "copied") return report({ done: ev.done });
    if (ev.type === "failed") return report({ failed: ev.failed });
    if (ev.type === "slow") return report({ reason: `429, ${ev.seconds} s` });
    if (ev.type === "behind") return report({ reason: ev.on ? say("hidden") : "" });
  };
  let r;
  try {
    runner = new DrainItems.ItemRunner(flow, {
      locales, say, onEvent, limit: run.limit || 0, folder: run.folder,
      store: { get: async () => (await api.storage.local.get(key))[key], set: (s) => api.storage.local.set({ [key]: s }) },
      save, confirm: (n, more) => overlay.ask(n, run.limit, more), visible: () => overlay.visible(),
    });
    if (stopped) runner.stop();
    r = await runner.run();
  } catch (e) { r = { status: "failed", reason: e.message }; }
  await report({ state: r.status, reason: r.reason || "" });
})();
