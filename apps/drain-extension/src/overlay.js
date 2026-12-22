// Azlin Drain, overlay: a panel in the service's page that says what happens, with Pause and Stop in reach at any time.
(function (root) {
  "use strict";
  const S = {
    de: { pause: "Anhalten", resume: "Fortsetzen", stop: "Stoppen", start: "Kopieren", step: "Schritt {i} von {n}",
      auth: "Warten auf Ihre Anmeldung", paused: "Angehalten", guide: "Klicken Sie auf das markierte Feld.",
      doneSteps: "Fertig. Der Export kommt per E-Mail.", done: "Fertig. Drain-Ordner in Ihren Downloads.", limit: "Fertig bis hier. Drain-Ordner in Ihren Downloads.", stopped: "Gestoppt",
      failedSteps: "Schritt nicht gefunden. Von Hand fortfahren.", failed: "Abgebrochen",
      count: "{n} Elemente gefunden", atLeast: "Mindestens {n} Elemente", test: "Testlauf: {k}", copied: "Kopiert: {d} von {n}", missed: "{f} nicht kopiert", slow: "Der Dienst bittet um eine Pause: {s} s" },
    en: { pause: "Pause", resume: "Resume", stop: "Stop", start: "Copy", step: "Step {i} of {n}",
      auth: "Waiting for you to sign in", paused: "Paused", guide: "Click the highlighted control.",
      doneSteps: "Done. The export arrives by email.", done: "Done. Drain folder in your downloads.", limit: "Done so far. Drain folder in your downloads.", stopped: "Stopped",
      failedSteps: "Step not found. Continue by hand.", failed: "Ended early",
      count: "{n} items found", atLeast: "At least {n} items", test: "Test run: {k}", copied: "Copied: {d} of {n}", missed: "{f} not copied", slow: "The site asks for a pause: {s} s" },
  };
  const fmt = (s, v) => s.replace(/\{(\w+)\}/g, (_, k) => v[k] ?? "");
  const CSS = `.p{position:fixed;right:16px;bottom:16px;z-index:2147483647;width:300px;max-height:50vh;overflow:auto;font:14px system-ui;background:#111;color:#fff;
    border-radius:12px;padding:12px;box-shadow:0 6px 24px #0006}.h{font-weight:600;margin-bottom:4px}.s{opacity:.85;margin:4px 0 10px;min-height:1em}
    button{font:inherit;margin-right:6px;padding:4px 10px;border-radius:8px;border:0;cursor:pointer}.x{background:#c62828;color:#fff}[hidden]{display:none}`;

  class Overlay {
    constructor(doc, { lang = "en", service = "", onStop, onPause } = {}) {
      this.t = S[lang] || S.en;
      this.say = root.DrainWords.say(lang);
      this.host = doc.createElement("div");
      this.host.id = "drain-overlay";
      // closed: the page's own scripts cannot press the buttons or read the panel
      const sh = this.host.attachShadow({ mode: "closed" });
      const el = (tag, cls, text) => { const e = doc.createElement(tag); if (cls) e.className = cls; if (text) e.textContent = text; return e; };
      const style = el("style"); style.textContent = CSS;
      const p = el("div", "p"); p.setAttribute("role", "status"); p.setAttribute("aria-live", "polite");
      this.parts = { head: el("div", "h", "Azlin Drain · " + service), main: el("div", "m"), sub: el("div", "s"), go: el("button", "go", this.t.start), pause: el("button", "ps", this.t.pause), stop: el("button", "x", this.t.stop) };
      this.parts.go.hidden = true;
      p.append(...Object.values(this.parts));
      this.box = p;
      this.patience = 30 * 60 * 1000;
      sh.append(style, p);
      this.paused = false; this.done = 0; this.failed = 0; this.total = 0;
      // only the person's own click counts, not one a script makes
      const mine = (f) => (e) => { if (e.isTrusted) f(); };
      this.parts.pause.onclick = mine(() => onPause && onPause(!this.paused));
      this.parts.stop.onclick = mine(() => { this.answer && this.answer(false); onStop && onStop(); });
      this.parts.go.onclick = mine(() => this.answer && this.answer(true));
      doc.documentElement.appendChild(this.host);
      this.mark = null;
    }
    set(main, sub = "") { this.parts.main.textContent = main; this.parts.sub.textContent = sub; }
    text() { return [this.parts.main.textContent, this.parts.sub.textContent].join(" | "); }
    showPaused(p) { this.paused = p; this.parts.pause.textContent = p ? this.t.resume : this.t.pause; this.parts.sub.textContent = p ? this.t.paused : ""; }
    // Whether the person can see the panel, and with it Stop. A page that takes it away or hides it gets no run.
    visible() {
      if (!this.host.isConnected) return false;
      const b = this.box.getBoundingClientRect(), st = getComputedStyle(this.host);
      return b.width > 100 && b.height > 30 && st.display !== "none" && st.visibility !== "hidden" && Number(st.opacity) > 0.5;
    }
    // After the count: nothing is copied before the person says so. Half an hour without an answer is a no: the access is not left open.
    ask(n, limit, more = false) {
      setTimeout(() => this.answer?.(false), this.patience);
      this.set(fmt(more ? this.t.atLeast : this.t.count, { n }), limit ? fmt(this.t.test, { k: Math.min(limit, n) }) : "");
      this.parts.go.hidden = false; this.parts.pause.hidden = true;
      return new Promise((res) => { this.answer = (yes) => { this.answer = null; this.parts.go.hidden = true; this.parts.pause.hidden = false; res(yes); }; });
    }
    highlight(el) {
      this.unmark();
      this.mark = el; this.markPrev = el.style.outline;
      el.style.outline = "3px solid #ffb300";
    }
    unmark() { if (this.mark) this.mark.style.outline = this.markPrev; this.mark = null; }
    handle(ev) {
      const t = this.t, line = () => this.set(fmt(t.copied, { d: this.done, n: this.total }), this.failed ? fmt(t.missed, { f: this.failed }) : "");
      switch (ev.type) {
        case "step": this.set(fmt(t.step, { i: ev.index + 1, n: ev.total }), ev.title); break;
        case "found": this.highlight(ev.el); break;
        case "guide": this.highlight(ev.el); this.parts.sub.textContent = t.guide; break;
        case "gate": this.parts.sub.textContent = ev.reason === "auth" ? t.auth : t.paused; break;
        case "resume": this.parts.sub.textContent = ""; break;
        case "count": this.total = ev.total; this.done = ev.done; line(); break;
        case "copied": this.done = ev.done; line(); break;
        case "failed": this.failed = ev.failed; line(); break;
        case "slow": this.parts.sub.textContent = fmt(t.slow, { s: ev.seconds }); break;
        case "behind": this.parts.sub.textContent = ev.on ? this.say("hidden") : ""; break;
        case "finished": this.unmark(); this.over(); this.set(ev.status === "done" ? t.doneSteps : ev.status === "stopped" ? t.stopped : t.failedSteps, ev.reason && ev.status !== "done" ? this.say(String(ev.reason)) : ""); break;
        case "ended": this.over(); this.set(t[ev.status] || ev.status, [this.failed ? fmt(t.missed, { f: this.failed }) : "", ev.reason].filter(Boolean).join(". ")); break;
      }
    }
    over() { this.parts.pause.hidden = true; this.parts.stop.hidden = true; this.parts.go.hidden = true; }
    remove() { this.unmark(); this.host.remove(); }
  }
  root.DrainOverlay = { Overlay, STRINGS: S };
})(typeof globalThis !== "undefined" ? globalThis : this);
