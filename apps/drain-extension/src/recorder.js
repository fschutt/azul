// Azlin Drain, record mode: reads the real page and writes a flow JSON with the selectors it found. It clicks nothing and exports nothing.
// Step flows are scanned on their own while the person walks the pages. For a list the person points at a row, at the open note, at its title,
// its text and so on. Each time the page shows a mark around what the recording would take (for the list: around every row), the person makes
// it smaller or larger and says that this is it. While "Pick" is armed the page's buttons and rows do not get that press (a
// page that listens on its whole window from its first moment on may still see that there was one). Only the person's own clicks count.
(function (root) {
  "use strict";
  const { find, anchorHit } = root.DrainEngine;
  const norm = (t) => (t || "").replace(/\s+/g, " ").trim();
  const esc = (s) => CSS.escape(s);
  const stableClass = (c) => c && !/\d{3,}|^[a-z]{1,3}-[A-Za-z0-9_-]{5,}$|^css-|^sc-/.test(c);
  // An aria-label can hold the person's own words (the title of a note), so it is used only on the export pages, never for items.
  const ATTRS = ["data-testid", "data-test-id", "data-automation-id", "data-qa", "name"];
  let attrs = ATTRS;

  function unique(doc, sel, el) {
    try { const all = doc.querySelectorAll(sel); return all.length === 1 && all[0] === el; } catch { return false; }
  }
  function part(el) {
    let s = el.tagName.toLowerCase();
    const role = el.getAttribute("role");
    if (role) s += `[role="${esc(role)}"]`;
    const cls = [...el.classList].filter(stableClass).slice(0, 2);
    return s + cls.map((c) => "." + esc(c)).join("");
  }
  // The way from `top` down to `el`, step by step: the last resort, it always finds this very element.
  function pathFrom(top, el) {
    const steps = [];
    for (let e = el; e && e !== top; e = e.parentElement) steps.unshift(`${e.tagName.toLowerCase()}:nth-child(${[...e.parentElement.children].indexOf(e) + 1})`);
    return steps.join(" > ");
  }
  // A selector that matches exactly `el`: id, a stable attribute, else up to 5 ancestor parts, else the way from the page's body.
  function cssFor(el) {
    const doc = el.ownerDocument;
    if (el.id && !/\d{3,}/.test(el.id) && unique(doc, "#" + esc(el.id), el)) return "#" + esc(el.id);
    for (const a of attrs) {
      const v = el.getAttribute(a);
      if (v && v.length < 80) { const s = `${el.tagName.toLowerCase()}[${a}="${esc(v)}"]`; if (unique(doc, s, el)) return s; }
    }
    let sel = part(el), cur = el;
    for (let i = 0; i < 5 && !unique(doc, sel, el) && cur.parentElement && cur.parentElement !== doc.body; i++) {
      cur = cur.parentElement;
      const p = cur.id && !/\d{3,}/.test(cur.id) ? "#" + esc(cur.id) : part(cur);
      sel = p + " > " + sel;
      if (p.startsWith("#") && unique(doc, sel, el)) break;
    }
    if (unique(doc, sel, el)) return sel;
    sel += `:nth-child(${[...el.parentElement.children].indexOf(el) + 1})`;
    return unique(doc, sel, el) ? sel : "body > " + pathFrom(doc.body, el);
  }
  // The same inside the open note: the first match in the pane is `el`.
  function cssInside(pane, paneSel, el) {
    const whole = cssFor(el), short = whole.includes(paneSel + " > ") ? whole.split(paneSel + " > ").pop() : whole;
    const first = (sel) => { try { return pane.querySelector(sel) === el; } catch { return false; } };
    return [short, part(el)].find(first) || ":scope > " + pathFrom(pane, el);
  }
  function scrollParent(el) {
    for (let p = el.parentElement; p && p !== el.ownerDocument.body; p = p.parentElement) {
      const o = getComputedStyle(p).overflowY;
      if ((o === "auto" || o === "scroll") && p.scrollHeight >= p.clientHeight) return p;
    }
    return el.parentElement;
  }
  // The rows a choice of `row` stands for: the elements at the same depth of the list, step by step from the container down. A child
  // combinator at every step: a control inside a row is one step deeper and never among them.
  function rowsAt(container, row) {
    const steps = [];
    for (let e = row; e && e !== container; e = e.parentElement) steps.unshift(part(e));
    const csel = cssFor(container), isel = [csel, ...steps].join(" > ");
    return { csel, isel, rows: [...container.ownerDocument.querySelectorAll(isel)] };
  }
  // The attribute that tells the rows apart. It must look like an id: a title in a data attribute would put the person's words into the
  // browser's storage and into the file names.
  function idAttrOf(rows) {
    const looksLikeId = (v, r) => /^[A-Za-z0-9_:.=+/-]{1,200}$/.test(v) && /\d/.test(v) && !(r.textContent || "").toLowerCase().includes(v.toLowerCase());
    const names = [...rows[0].attributes].map((a) => a.name).filter((n) => n === "id" || (n.startsWith("data-") && !/index|position|row$|col$/i.test(n)));
    return names.find((n) => {
      const vals = rows.map((r) => r.getAttribute(n));
      return rows.length > 1 && vals.every((v, i) => v && looksLikeId(v, rows[i])) && new Set(vals).size === vals.length;
    }) || null;
  }
  // The choices for a picked element: itself and what it stands in, up to the container, each with the rows it means. The first one is the
  // outermost with at least two rows, or the element that says it is a row.
  function choicesFor(target) {
    const container = scrollParent(target);
    const levels = [];
    for (let e = target; e && e !== container; e = e.parentElement) levels.push(e); // the smallest first
    if (!levels.length) levels.push(target);
    const said = levels.findIndex((e) => ["listitem", "option", "row", "treeitem"].includes(e.getAttribute("role")) || e.tagName === "LI" || e.tagName === "TR");
    let at = said;
    if (at < 0) for (at = levels.length - 1; at > 0 && rowsAt(container, levels[at]).rows.length < 2; at--);
    return { container, levels, at };
  }
  function listFor(container, row) {
    const { csel, isel, rows } = rowsAt(container, row);
    return { containerSelector: csel, itemSelector: isel, idAttr: idAttrOf(rows), control: row.matches(root.DrainItems.CONTROL), rowsNow: rows.length };
  }

  const PICKS = {
    item: { de: "Eine Zeile der Liste", en: "A row of the list" },
    pane: { de: "Den Bereich der geöffneten Notiz", en: "The open note's area" },
    title: { de: "Den Titel der geöffneten Notiz", en: "The open note's title" },
    bodyHtml: { de: "Den Text der geöffneten Notiz", en: "The open note's text" },
    folder: { de: "Den Ordnernamen (optional)", en: "The folder name (optional)" },
    created: { de: "Das Erstellungsdatum (optional)", en: "The created date (optional)" },
    modified: { de: "Das Änderungsdatum (optional)", en: "The modified date (optional)" },
  };
  const EXTRACT_PICKS = ["pane", "title", "bodyHtml", "folder", "created", "modified"];
  // every event a button or a row may act on: while a pick is armed it gets none of them
  const PRESSES = ["pointerdown", "pointerup", "mousedown", "mouseup", "click", "dblclick", "auxclick", "contextmenu", "touchstart", "touchend"];

  class Recorder {
    constructor(flow, { doc = root.document, lang = "en", onChange = () => {} } = {}) {
      this.flow = JSON.parse(JSON.stringify(flow));
      this.doc = doc; this.lang = lang; this.onChange = onChange;
      this.found = {};          // step id -> {selector, how} for step flows
      this.picked = {};         // pick name -> selector info for per-item flows
      this.choosing = null;     // what the person looks at before it counts
      this.marked = [];
      this.order = flow.kind === "steps" ? [] : ["item", ...(flow.extract ? EXTRACT_PICKS : [])];
      attrs = flow.kind === "steps" ? [...ATTRS, "aria-label"] : ATTRS;
      this.armed = null;
      this.capture = (e) => {
        if (!this.armed || !e.isTrusted || e.composedPath().some((n) => n.id === "drain-recorder" || n.id === "drain-overlay")) return;
        e.preventDefault(); e.stopPropagation(); e.stopImmediatePropagation();
        if (e.type === "click") this.pick(this.armed, e.target);
      };
      // on the window, before the page's own listeners on the document and on its elements
      for (const t of PRESSES) root.addEventListener(t, this.capture, { capture: true, passive: false });
    }
    nextPick() { return this.order.find((k) => !(k in this.picked)); }
    prompt(k) { return (PICKS[k] || {})[this.lang] || k; }
    arm(k = this.nextPick()) { this.armed = k || null; this.onChange(); }
    skip(k = this.nextPick()) { if (k) this.picked[k] = null; this.armed = null; this.onChange(); }

    // Step flows: which steps are visible now, and the selector each target has on this page.
    scan() {
      if (this.flow.kind !== "steps") return;
      for (const s of this.flow.steps) {
        if (!s.target || this.found[s.id]) continue;
        if (!anchorHit(this.doc, s.anchor, [this.lang, "en"])) continue;
        const byText = find(this.doc, { ...s.target, selectors: [] }, [this.lang, "en"]);
        if (byText) this.found[s.id] = { selector: cssFor(byText.el), how: byText.how };
      }
      this.onChange();
    }

    // What the present choice stands for: all rows of the list, or the one element.
    chosen() {
      const { key, container, levels, at } = this.choosing;
      return key === "item" ? rowsAt(container, levels[at]).rows : [levels[at]];
    }
    // Marks it on the page.
    mark() {
      this.unmark();
      if (!this.choosing) return;
      const c = this.choosing;
      c.rows = this.chosen();
      // what the run would refuse to click is refused here too, and shown in red
      c.bad = c.key === "item" ? root.DrainItems.notRows(c.rows, c.levels[c.at].matches(root.DrainItems.CONTROL)) : new Map();
      for (const el of c.rows) { this.marked.push([el, el.style.outline]); el.style.outline = `3px solid ${c.bad.has(el) ? "#e53935" : "#ffb300"}`; }
    }
    unmark() { for (const [el, was] of this.marked) el.style.outline = was; this.marked = []; }
    // "Smaller" and "Larger": one step into what the person pointed at, or one out of it.
    resize(by) {
      const c = this.choosing;
      if (!c) return;
      c.at = Math.min(c.levels.length - 1, Math.max(0, c.at + by));
      this.mark();
      this.onChange();
    }

    // A press lands on the innermost element: one word of a title, one paragraph of a text. So the person sees what it stands for and says
    // whether that is meant. The first choice for the note's area is all beside the list, for its text all that stands together.
    pick(key, target) {
      this.armed = null;
      const doc = this.doc;
      if (key === "item") this.choosing = { key, ...choicesFor(target) };
      else {
        const pane = key !== "pane" && this.pane(), end = pane && pane.contains(target) && pane !== target ? pane : doc.body;
        const levels = [];
        for (let e = target; e && e !== end && e !== doc.documentElement; e = e.parentElement) levels.push(e);
        if (!levels.length) levels.push(target);
        this.choosing = { key, levels, at: this.first(key, levels) };
      }
      this.mark();
      this.onChange();
    }
    pane() { return this.picked.pane ? this.doc.querySelector(this.picked.pane.selector) : null; }
    first(key, levels) {
      const last = (ok) => { let n = 0; while (n + 1 < levels.length && ok(levels[n + 1])) n++; return n; };
      if (key === "pane") {
        const list = this.picked.item && this.doc.querySelector(this.picked.item.containerSelector);
        return last((e) => !list || !e.contains(list));
      }
      if (key === "bodyHtml") {
        const p = this.picked.title, pane = this.pane(), title = p && (p.global ? this.doc : pane || this.doc).querySelector(p.selector);
        const n = last((e) => !title || !e.contains(title));
        // text goes on beside it: the title is the first line of the text, as in a page of a notebook
        const more = levels[n].nextElementSibling;
        return more && norm(more.textContent) && n + 1 < levels.length ? n + 1 : n;
      }
      const time = levels.findIndex((e) => e.tagName === "TIME");
      return time > 0 ? time : 0;
    }
    // The person has seen the mark and says that this is it.
    confirm() {
      const c = this.choosing;
      if (!c || c.bad.size) return;
      const el = c.levels[c.at];
      if (c.key === "item") this.picked.item = listFor(c.container, el);
      else if (c.key === "pane") this.picked.pane = { selector: cssFor(el) };
      else {
        const pane = this.pane(), inside = pane && pane.contains(el) && pane !== el;
        const attr = el.tagName === "TIME" && el.getAttribute("datetime") ? "datetime" : undefined;
        this.picked[c.key] = { selector: inside ? cssInside(pane, this.picked.pane.selector, el) : cssFor(el), global: !inside, attr };
      }
      this.unmark();
      this.choosing = null;
      this.onChange();
    }

    // The flow with the recorded selectors in front of the bundled ones.
    result() {
      const f = this.flow;
      f.recordedAt = new Date().toISOString();
      f.recordedUrl = this.doc.location.origin; // no path and no query: they can name an item or hold a session
      if (f.kind === "steps") {
        for (const s of f.steps) {
          const r = this.found[s.id];
          if (r && s.target) s.target.selectors = [r.selector, ...(s.target.selectors || []).filter((x) => x !== r.selector)];
        }
        f.recordedSteps = Object.keys(this.found);
        return f;
      }
      const p = this.picked;
      if (p.item) f.list = { ...f.list, containerSelector: p.item.containerSelector, itemSelector: p.item.itemSelector, idAttr: p.item.idAttr, control: p.item.control };
      if (p.pane && f.extract) {
        f.extract = { ...f.extract, paneSelector: p.pane.selector };
        for (const k of ["title", "bodyHtml", "folder", "created", "modified"]) {
          if (p[k] === undefined) continue;
          if (p[k] === null) { delete f.extract.fields[k]; continue; }
          f.extract.fields[k] = { selector: p[k].selector, ...(k === "bodyHtml" ? { prop: "html" } : {}),
            ...(p[k].attr ? { attr: p[k].attr } : {}), ...(p[k].global ? { global: true } : {}) };
        }
      }
      f.recordedPicks = Object.fromEntries(Object.entries(p).map(([k, v]) => [k, v ? "picked" : "skipped"]));
      return f;
    }
    // A recording without a list would leave the run with nothing to open.
    complete() { return this.flow.kind === "steps" || !!(this.picked.item && (!this.flow.extract || (this.picked.pane && this.picked.bodyHtml))); }
    detach() { this.unmark(); for (const t of PRESSES) root.removeEventListener(t, this.capture, { capture: true }); }
  }

  const WORDS = {
    de: { head: "Aufnahme (liest nur)", pick: "Auswählen", skip: "Überspringen", side: "Andere Seite", save: "Speichern", close: "Schließen", smaller: "Kleiner", larger: "Größer", rows: "Das sind die Zeilen", yes: "Das ist es",
      unseen: "noch nicht gesehen", skipped: "übersprungen", now: "Jetzt klicken: ", next: "Weiter mit „Auswählen“: ", all: "Alles erfasst. Speichern.", marked: "{n} Zeilen markiert. Nur ganze Zeilen?", bad: "{n} Zeilen markiert, davon {b} keine Zeilen der Liste (rot). „Größer“ oder „Kleiner“ wählen.",
      whole: { pane: "Markiert. Liegt die ganze Notiz darin?", bodyHtml: "Markiert. Steht der ganze Text darin?" }, one: "Markiert: " },
    en: { head: "Recording (read only)", pick: "Pick", skip: "Skip", side: "Other side", save: "Save", close: "Close", smaller: "Smaller", larger: "Larger", rows: "These are the rows", yes: "This is it",
      unseen: "not seen yet", skipped: "skipped", now: "Click now: ", next: "Next, press Pick: ", all: "All recorded. Save.", marked: "{n} rows marked. Whole rows only?", bad: "{n} rows marked, {b} of them are no rows of the list (red). Choose Larger or Smaller.",
      whole: { pane: "Marked. Is the whole note inside?", bodyHtml: "Marked. Is all of the text inside?" }, one: "Marked: " },
  };
  const CSS_TEXT = `.p{position:fixed;left:16px;bottom:16px;z-index:2147483647;width:360px;max-height:60vh;overflow:auto;font:13px system-ui;background:#0d2b45;color:#fff;
    border-radius:12px;padding:12px;box-shadow:0 6px 24px #0006}.p.r{left:auto;right:16px}code{font-size:11px;word-break:break-all;color:#9fd}.miss{color:#f99}
    button{font:inherit;margin:6px 6px 0 0;padding:4px 10px;border:0;border-radius:8px;cursor:pointer}[hidden]{display:none}.say{margin-top:8px}`;

  // Panel: shows each step's selector (or the next pick) and offers Pick / Skip / Save / Close.
  class RecordPanel {
    constructor(rec, { onSave, onClose } = {}) {
      this.rec = rec; this.w = WORDS[rec.lang] || WORDS.en;
      const doc = rec.doc, el = (tag, cls, text) => { const e = doc.createElement(tag); if (cls) e.className = cls; if (text) e.textContent = text; return e; };
      this.el = el;
      this.host = el("div"); this.host.id = "drain-recorder";
      // closed, and only the person's own click counts: the page's scripts cannot work the recorder
      const sh = this.host.attachShadow({ mode: "closed" });
      const style = el("style"); style.textContent = CSS_TEXT;
      const b = (cls, text, f) => { const e = el("button", cls, text); e.onclick = (ev) => { if (ev.isTrusted) f(); }; return e; };
      this.parts = {
        head: el("b", "", "Azlin Drain · " + this.w.head), body: el("div", "b"),
        smaller: b("sm", this.w.smaller, () => rec.resize(-1)), larger: b("lg", this.w.larger, () => rec.resize(1)), rows: b("ok", this.w.rows, () => rec.confirm()),
        pick: b("pk", this.w.pick, () => rec.arm()), skip: b("sk", this.w.skip, () => rec.skip()),
        save: b("sv", this.w.save, () => { if (rec.complete()) onSave && onSave(rec.result()); }), close: b("cl", this.w.close, () => onClose && onClose()),
        // the panel may lie over what the person wants to point at
        side: b("sd", this.w.side, () => p.classList.toggle("r")),
      };
      this.said = el("div", "say");
      const p = el("div", "p"); p.append(...Object.values(this.parts), this.said);
      sh.append(style, p);
      doc.documentElement.appendChild(this.host);
      rec.onChange = () => this.render();
      this.render();
    }
    render() {
      const r = this.rec, w = this.w, body = this.parts.body, choosing = !!r.choosing, steps = r.flow.kind === "steps";
      for (const k of ["smaller", "larger", "rows"]) this.parts[k].hidden = !choosing || (k === "rows" && r.choosing.bad.size > 0);
      for (const k of ["pick", "skip"]) this.parts[k].hidden = steps || choosing || !r.nextPick();
      this.parts.save.hidden = choosing || !r.complete();
      this.parts.rows.textContent = choosing && r.choosing.key !== "item" ? w.yes : w.rows;
      body.replaceChildren();
      const line = (label, val, miss) => { const d = this.el("div", "", label + ": "); d.append(this.el("code", miss ? "miss" : "", val)); body.append(d); };
      if (steps) {
        for (const s of r.flow.steps.filter((x) => x.target)) { const f = r.found[s.id]; line(s.id, f ? `${f.selector}  (${f.how})` : w.unseen, !f); }
        return;
      }
      for (const k of r.order) {
        const v = r.picked[k];
        line(k, v === undefined ? "-" : v === null ? w.skipped : k === "item" ? `${v.itemSelector}  id=${v.idAttr || "text"}  (${v.rowsNow})` : v.selector, v === undefined);
      }
      const n = r.nextPick();
      body.append(this.el("div", "say", choosing ? this.asks(r.choosing) : r.armed ? w.now + r.prompt(r.armed) : n ? w.next + r.prompt(n) : w.all));
    }
    asks({ key, rows, bad }) { return key === "item" ? (bad.size ? this.w.bad : this.w.marked).replace("{n}", rows.length).replace("{b}", bad.size) : this.w.whole[key] || this.w.one + this.rec.prompt(key); }
    say(text) { this.said.textContent = text; }
    remove() { this.host.remove(); }
  }

  root.DrainRecorder = { Recorder, RecordPanel, cssFor, cssInside, choicesFor, rowsAt, idAttrOf };
})(typeof globalThis !== "undefined" ? globalThis : this);
