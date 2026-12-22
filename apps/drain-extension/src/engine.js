// Azlin Drain, step machine: walks a recorded flow (flows/*.json) on the service's own export page.
// Pure DOM, no network, no storage, reads no input values. Exposes globalThis.DrainEngine.
(function (root) {
  "use strict";

  class StopError extends Error {}

  const norm = (s) => (s || "").replace(/\s+/g, " ").trim().toLowerCase();
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

  function visible(el) {
    if (!el || !el.isConnected) return false;
    if (el.closest("[hidden],[aria-hidden='true']")) return false;
    const st = el.ownerDocument.defaultView.getComputedStyle(el);
    if (st.visibility === "hidden" || st.display === "none") return false;
    return el.getClientRects().length > 0;
  }

  // Accessible name, simplified: aria-label, aria-labelledby, <label>, text.
  function nameOf(el) {
    const doc = el.ownerDocument;
    if (el.getAttribute("aria-label")) return el.getAttribute("aria-label");
    const lb = el.getAttribute("aria-labelledby");
    if (lb) return lb.split(/\s+/).map((id) => doc.getElementById(id)?.textContent || "").join(" ");
    if (el.id) {
      const l = doc.querySelector(`label[for="${CSS.escape(el.id)}"]`);
      if (l) return l.textContent;
    }
    const wrap = el.closest("label");
    if (wrap) return wrap.textContent;
    // only the caption of a button: what a person typed into a field is never read
    if (el.tagName === "INPUT") return ["button", "submit", "reset"].includes(el.type) ? el.value : "";
    return el.textContent;
  }

  const ROLE_QUERY = {
    button: "button,[role=button],a,input[type=button],input[type=submit]",
    radio: "input[type=radio],[role=radio]",
    checkbox: "input[type=checkbox],[role=checkbox]",
    combobox: "select,[role=combobox],[role=listbox]",
    option: "option,[role=option]",
  };

  function texts(spec, locales) {
    const t = spec.text || {};
    const order = [...locales, ...Object.keys(t).filter((l) => !locales.includes(l))];
    return order.flatMap((l) => t[l] || []);
  }

  // Find one element for a target spec: selectors first, then role+text (exact, then prefix;
  // spec.exact turns the prefix match off).
  function find(doc, spec, locales) {
    for (const sel of spec.selectors || []) {
      const el = [...doc.querySelectorAll(sel)].find(visible);
      if (el) return { el, how: "selector " + sel };
    }
    const cands = [...doc.querySelectorAll(ROLE_QUERY[spec.role || "button"])].filter(visible);
    for (const want of texts(spec, locales).map(norm)) {
      const exact = cands.find((c) => norm(nameOf(c)) === want);
      if (exact) return { el: exact, how: "text " + want };
      if (spec.exact) continue;
      const pre = cands.find((c) => norm(nameOf(c)).startsWith(want));
      if (pre) return { el: pre, how: "text~ " + want };
    }
    return null;
  }

  // An anchor proves which page/step we are on: a visible selector or visible text.
  function anchorHit(doc, spec, locales) {
    if (!spec) return true;
    if (spec.url && !new RegExp(spec.url).test(doc.location.href)) return false;
    for (const sel of spec.selectors || []) if ([...doc.querySelectorAll(sel)].some(visible)) return true;
    const body = norm(doc.body?.innerText);
    const t = texts(spec, locales);
    if (!t.length) return !!spec.url && !(spec.selectors || []).length;
    return t.some((x) => body.includes(norm(x)));
  }

  // Login, re-auth and 2FA belong to the user: the machine waits while such a field is visible.
  function userGate(doc) {
    const q = "input[type=password],input[autocomplete='one-time-code']";
    return [...doc.querySelectorAll(q)].some(visible);
  }

  // A recording brings selectors. Where a flow may run, which hosts it may ask, how fast it goes and what it does stay the bundled flow's.
  function withRecording(bundled, recorded) {
    if (!recorded || recorded.id !== bundled.id || recorded.kind !== bundled.kind) return bundled;
    const flow = JSON.parse(JSON.stringify(bundled));
    const text = (v) => (typeof v === "string" && v.length < 2000 ? v : undefined);
    if (flow.kind === "steps") {
      for (const s of flow.steps) {
        const r = (recorded.steps || []).find((x) => x.id === s.id);
        if (s.target && Array.isArray(r?.target?.selectors)) s.target.selectors = r.target.selectors.map(text).filter(Boolean).slice(0, 10);
      }
      return flow;
    }
    const l = recorded.list || {};
    if (text(l.containerSelector) && text(l.itemSelector)) flow.list = { ...flow.list, containerSelector: l.containerSelector, itemSelector: l.itemSelector, idAttr: text(l.idAttr) || null, control: l.control === true };
    if (flow.extract && text(recorded.extract?.paneSelector)) {
      const fields = {};
      for (const [k, spec] of Object.entries(flow.extract.fields)) {
        const r = recorded.extract.fields?.[k];
        if (r && text(r.selector)) fields[k] = { ...spec, selector: r.selector, attr: text(r.attr), global: r.global === true };
      }
      flow.extract = { ...flow.extract, paneSelector: recorded.extract.paneSelector, fields };
      delete flow.extract.paneIdAttr; // the runner waits for the pane's content to change instead
    }
    return flow;
  }

  class StepMachine {
    constructor(flow, opts = {}) {
      this.flow = flow;
      this.doc = opts.doc || root.document;
      this.mode = opts.mode || flow.defaultMode || "auto"; // "auto" | "guide"
      this.locales = opts.locales || [norm(this.doc.documentElement.lang).slice(0, 2) || "en", "en"];
      this.scale = opts.timeoutScale || 1;
      this.onEvent = opts.onEvent || (() => {});
      this.stopped = false;
      this.paused = false;
      this.log = [];
    }
    stop() { this.stopped = true; }
    setPaused(p) { this.paused = !!p; }
    emit(type, data = {}) { this.onEvent({ type, ...data }); }
    title(step) { const t = step.title || {}; return t[this.locales[0]] || t.en || step.id; }

    async waitUntil(fn, ms) {
      const end = Date.now() + ms * this.scale;
      let gated = false;
      for (;;) {
        if (this.stopped) throw new StopError();
        if (this.paused || userGate(this.doc)) {
          if (!gated) { gated = true; this.emit("gate", { reason: this.paused ? "paused" : "auth" }); }
          await sleep(100);
          continue; // time spent with the user does not count against the step
        }
        if (gated) { gated = false; this.emit("resume"); }
        const v = fn();
        if (v) return v;
        if (Date.now() > end) return null;
        await sleep(50);
      }
    }

    async act(step, el) {
      const a = step.action;
      el.scrollIntoView?.({ block: "center" });
      if (a === "click") el.click();
      else if (a === "check" || a === "uncheck") {
        const on = el.checked ?? el.getAttribute("aria-checked") === "true";
        if (on !== (a === "check")) el.click();
      } else if (a === "select") {
        const want = texts({ text: step.value }, this.locales).map(norm);
        if (el.tagName === "SELECT") {
          const opt = [...el.options].find((o) => want.includes(norm(o.textContent)));
          if (!opt) throw new Error("option not found");
          el.value = opt.value;
          el.dispatchEvent(new Event("input", { bubbles: true }));
          el.dispatchEvent(new Event("change", { bubbles: true }));
        } else {
          el.click();
          const o = await this.waitUntil(() => find(this.doc, { role: "option", text: step.value }, this.locales), 3000);
          if (!o) throw new Error("option not found");
          o.el.click();
        }
      }
    }

    // Guide mode: highlight and wait for the user's own click/change inside the target.
    async guide(step, el) {
      let done = false;
      const h = () => { done = true; };
      el.addEventListener("click", h, true);
      el.addEventListener("change", h, true);
      this.emit("guide", { step: step.id, el });
      try {
        const ok = await this.waitUntil(() => done || (step.expect && anchorHit(this.doc, step.expect, this.locales)), 1e9);
        return !!ok;
      } finally {
        el.removeEventListener("click", h, true);
        el.removeEventListener("change", h, true);
      }
    }

    async run(from = 0) {
      const steps = this.flow.steps;
      try {
        for (let i = from; i < steps.length; i++) {
          const s = steps[i];
          this.emit("step", { index: i, total: steps.length, id: s.id, title: this.title(s) });
          const t = s.timeoutMs || 10000;
          if (!(await this.waitUntil(() => anchorHit(this.doc, s.anchor, this.locales), t))) {
            return this.finish("failed", i, "anchor");
          }
          if (s.action === "none" || !s.target) { this.log.push({ step: s.id, action: "none" }); continue; }
          const hit = await this.waitUntil(() => find(this.doc, s.target, this.locales), s.optional ? (s.optionalMs || 800) : t);
          if (!hit) {
            if (s.optional) { this.log.push({ step: s.id, action: "skip" }); continue; }
            return this.finish("failed", i, "target");
          }
          this.emit("found", { step: s.id, el: hit.el, how: hit.how });
          const mode = s.mode || this.mode;
          if (mode === "guide") await this.guide(s, hit.el);
          else {
            if (this.stopped) throw new StopError();
            await this.act(s, hit.el);
          }
          this.log.push({ step: s.id, action: mode === "guide" ? "user" : s.action, how: hit.how });
          if (s.expect && !(await this.waitUntil(() => anchorHit(this.doc, s.expect, this.locales), t))) {
            return this.finish("failed", i, "expect");
          }
          this.emit("advanced", { index: i + 1 });
        }
        return this.finish("done", steps.length);
      } catch (e) {
        if (e instanceof StopError) return this.finish("stopped", null);
        return this.finish("failed", null, String(e && e.message));
      }
    }

    finish(status, step, reason) {
      const r = { status, step, reason: reason || null, log: this.log };
      this.emit("finished", r);
      return r;
    }
  }

  root.DrainEngine = { StepMachine, find, anchorHit, userGate, nameOf, withRecording };
})(typeof globalThis !== "undefined" ? globalThis : this);
