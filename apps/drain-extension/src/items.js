// Azlin Drain, item runner: copies the items of a list one by one (iCloud Notes, Outlook on the web), in the person's own session.
//
// - It copies. The only clicks are on a row of the list, to open the item. What a row is and what not is one function ([`notRows`]) that the
//   recorder asks too, whatever kind of element it is: a row has its line for itself, a text with letters in it, no label that says "Delete",
//   and it is no part of another row and nothing that comes back in every row.
// - It looks at the whole list: a page draws only the rows in view, so the run goes down by less than what is in view. What it counted and
//   then did not find again is a number at its end.
// - A text counts as the item's when the page says so: the pane's id, or the whole title in the row, and a text that is not the one of the
//   item before. It is looked at again after the pause, right before it is saved: a word like "Loading" or a first line that gave way to the
//   text is read anew. An item without a text, one that could not be compared, a text two items have, text outside the recorded area: each is
//   said at the end. What a page changes later than that nobody sees.
// - It goes slowly: a pause with some chance in it after every item, a shorter one after every page of the list and every file, at most
//   `maxPerRun` items a run. When the site says it is asked too often (429, 503) the run waits as long as the site wants, and ends when that
//   is more than ten minutes or the third time. A stopped run goes on where it was. It waits while its tab is behind another one: a page
//   that is not in view draws nothing.
// - A file counts as copied when the browser says it is on the disk with every byte of it. An item that cannot be copied is written down
//   with its reason and the run goes on; five in a row stop it.
// - Every request it makes is counted: only for an address the page itself shows, on the page's own site or a host of the flow's own list. A
//   redirect is not followed: nobody checked where it leads.
(function (root) {
  "use strict";
  const { find } = root.DrainEngine;
  const norm = (s) => (s || "").replace(/\s+/g, " ").trim();
  const low = (s) => norm(s).toLowerCase();
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
  const MAX_FILE = 40 * 1024 * 1024;
  const MAX_FAILURES = 5;
  const MAX_STALE = 20; // items in a row whose text did not change
  const MAX_FILES = 200; // the files of one note
  const MAX_ITEMS = 50_000; // a list that never ends
  const MAX_IDLE = 200; // pages of the list in a row without a new row
  const MAX_WAIT_S = 600; // the longest pause a run waits for
  const MAX_LOAD_MS = 5 * 60 * 1000; // one file
  const MAX_READS = 4; // a text that is another one after every pause is taken as it is, and that is said
  const MAX_BESIDE = 40; // characters an open item may show beside what was read before that is said
  const PATIENCE_MS = 30 * 60 * 1000; // a paused run ends after this: the site access is not left open over night
  const SLOW = [429, 503];
  const CONTROL = "button,input,select,textarea,a[download],[role=button],[role=menuitem],[role=checkbox],[role=switch],[role=menu],[role=toolbar],[contenteditable=true]";
  const BUSY = "[aria-busy=true],[role=progressbar],progress";
  // What no row of a list is called, in the languages of the flows: the whole text of anything, and a word in a label or in the short text of a
  // button. (The text of a note may well say "delete".)
  const DO = "delete|remove|trash|erase|discard|move|archive|share|send|pin|unpin|lock|unlock|report|block|unsubscribe|löschen|entfernen|papierkorb|leeren|verwerfen|verschieben|archivieren|teilen|senden|anheften|sperren|entsperren|melden|blockieren|abmelden";
  const THING = "note|message|mail|e-mail|email|item|entry|file|conversation|notiz|nachricht|element|eintrag|datei|unterhaltung";
  const NO_ROW = new RegExp(`^(move to trash|recently deleted|empty( trash| folder)?|new( note| message| mail)?|compose|more|edit|menu|options|settings|sign out|log out|in den papierkorb|zuletzt gelöscht|(papierkorb|ordner) leeren|mehr|bearbeiten|menü|optionen|einstellungen|neu(e notiz|e nachricht)?|(${DO})( this| the| all| alle)?( (${THING})s?)?|((diese|alle) )?(${THING})(en|n|s)? (${DO}))$`, "iu");
  const IN_NAME = new RegExp(`(^|[^\\p{L}])(${DO})($|[^\\p{L}])`, "iu");
  const IN_CLASS = /(^|[^a-z])(delete|trash|remove)([^a-z]|$)/i;
  // What a page shows while the text is on its way.
  const PLACEHOLDER = /^((is )?loading|please wait|one moment|lädt|laden|wird geladen|bitte warten|einen moment)( (the |your |die |der |den )?(note|text|content|message|page|notiz|nachricht|seite|inhalt)s?)?(,? (please|bitte))?[\s.…]*$/i;
  const FILE_LINK = /\.(pdf|docx?|xlsx?|pptx?|od[tsp]|pages|numbers|key|zip|rtf|txt|csv|epub|jpe?g|png|gif|heic|webp|avif|bmp|tiff?|mp[34]|m4[av]|mov|webm|wav|flac|aac|ogg|opus|vcf|ics)$/i;
  // Two letters or digits, or one of a script whose letters are words.
  const isName = (n) => { const l = n.match(/[\p{L}\p{N}]/gu) || []; return l.length > 1 || (l.length === 1 && l[0] > "\u024f"); };

  // Why each of `rows` is no row of a list, by element: [code, word]. `control`: the recorded row is a button itself. `ids`: every row has an id
  // of its own, so rows that say the same are different rows.
  function notRows(rows, control, ids = false) {
    const all = new Set(rows), out = new Map();
    const textOf = new Map(rows.map((el) => [el, norm((el.textContent || "").slice(0, 5000))]));
    // a label that says what the text says ("Shopping, yesterday") is the text; any other one is the name of what a click does
    const labelsOf = (el) => {
      const words = new Set(low(textOf.get(el)).match(/[\p{L}\p{N}]+/gu) || []);
      return [el.getAttribute("aria-label"), el.getAttribute("title")].map(norm).filter((l) => { const own = low(l).match(/[\p{L}\p{N}]+/gu) || []; return own.length && own.filter((w) => words.has(w)).length * 2 < own.length; });
    };
    for (const el of all) {
      const text = textOf.get(el), labels = labelsOf(el), isButton = el.matches(CONTROL);
      const said = [text, ...labels].find((n) => NO_ROW.test(n)) || labels.find((n) => n.length <= 80 && IN_NAME.test(n)) || (isButton && text.length <= 60 && IN_NAME.test(text) ? text : null);
      const marks = text.length <= 20 && [el.id, el.getAttribute("class"), el.getAttribute("data-testid"), el.getAttribute("data-action")].find((m) => m && IN_CLASS.test(m));
      let why = null;
      for (let p = el.parentElement; p && !why; p = p.parentElement) if (all.has(p)) why = ["inside"];
      if (said) why = ["called", said.slice(0, 40)];
      else if (marks) why = ["called", marks.slice(0, 40)];
      else if (![text, ...labels].some(isName)) why = ["nameless"];
      else if (isButton && !control) why = ["button"];
      if (why) out.set(el, why);
    }
    // two that stand beside each other: at most one of them opens the item, and nobody knows what the other one does
    const lines = rows.filter((el) => !out.has(el)).map((el) => ({ el, r: el.getBoundingClientRect() })).filter((x) => x.r.height > 0).sort((x, y) => x.r.top - y.r.top);
    for (let i = 0; i < lines.length; i++) {
      for (let j = i + 1; j < lines.length && lines[j].r.top < lines[i].r.bottom; j++) {
        const [x, y] = [lines[i], lines[j]], common = Math.min(x.r.bottom, y.r.bottom) - y.r.top;
        if (common * 2 > Math.min(x.r.height, y.r.height)) for (const { el } of [x, y]) out.set(el, ["beside"]);
      }
    }
    // the parts of one row, under each other: "Note 1" and "Delete Note 1" of one parent; the same words, or the words of the one before and more,
    // in every second (third ...) place from the first row to the last
    const left = rows.filter((el) => !out.has(el)), text = (el) => low(textOf.get(el)), words = (el) => text(el).match(/[\p{L}\p{N}]+/gu) || [];
    // the words `more` has beside those of `less`, or null
    const beyond = (more, less) => { const rest = words(more); for (const w of words(less)) { const n = rest.indexOf(w); if (n < 0) return null; rest.splice(n, 1); } return rest.length && words(less).length ? rest : null; };
    const same = new Map(), longer = [];
    left.forEach((el, n) => {
      same.set(text(el), [...(same.get(text(el)) || []), n]);
      const next = left[n + 1];
      if (!next || next.parentElement !== el.parentElement) return;
      for (const [more, less] of [[next, el], [el, next]]) {
        const rest = beyond(more, less);
        if (rest && IN_NAME.test(rest.join(" "))) out.set(more, ["called", norm(more.textContent).slice(0, 40)]);
        else if (rest) longer.push(n);
      }
    });
    if (ids) return out;
    const parents = new Set(left.map((el) => el.parentElement)).size;
    const through = (at, times) => { const step = at[1] - at[0]; return at.length >= times && step > 1 && at[0] < step && at.at(-1) >= left.length - step && at.every((p, n) => p === at[0] + n * step); };
    // two notes may say the same, and two pairs of notes may begin alike: three times, all the way down, is no chance any more
    for (const at of same.values()) if (through(at, 3)) for (const n of at) out.set(left[n], ["everywhere"]);
    if (through(longer, parents > 1 ? 2 : 3)) for (const n of longer) for (const el of [left[n], left[n + 1]]) if (!out.has(el)) out.set(el, ["everywhere"]);
    return out;
  }

  // A date as a page shows it, in ISO form when it says one moment and nothing else; else the words as they are.
  const MONTHS = ["january|januar|jan", "february|februar|feb", "march|märz|mar|mär|mrz", "april|apr", "may|mai", "june|juni|jun", "july|juli|jul", "august|aug", "september|sept|sep", "october|oktober|oct|okt", "november|nov", "december|dezember|dec|dez"];
  const FILLER = /(^|[^\p{L}])(at|on|um|uhr|am|den|the|of|mon|tue|wed|thu|fri|sat|sun|monday|tuesday|wednesday|thursday|friday|saturday|sunday|mo|di|mi|do|fr|sa|so|montag|dienstag|mittwoch|donnerstag|freitag|samstag|sonnabend|sonntag)(?=$|[^\p{L}])/giu;
  function isoDate(said) {
    const s = norm(said);
    if (!s || /^\d{4}-\d\d-\d\dT.*(Z|[+-]\d\d:?\d\d)$/.test(s)) return s || null;
    const plain = /^(\d{4})-(\d\d)-(\d\d)(?:[T ](\d\d):(\d\d)(?::(\d\d))?(?:\.\d+)?)?$/.exec(s)?.slice(1).map((n) => Number(n || 0));
    if (plain) return new Date(plain[0], plain[1] - 1, plain[2], s.length > 10 ? plain[3] : 12, plain[4], plain[5]).toISOString();
    // the time, then the day in one of three forms; when anything else is left over it is more than one date, or none
    let rest = s.toLowerCase(), hit;
    const cut = (re) => { hit = re.exec(rest); if (hit) rest = rest.slice(0, hit.index) + " " + rest.slice(hit.index + hit[0].length); return hit; };
    const time = cut(/(?<!\d)(\d{1,2}):(\d\d)(?::(\d\d))?(?:\s*([ap])\.?m\.?(?!\p{L}))?(?!\d)/u) || cut(/(?<!\d)(\d{1,2})\.(\d\d)(?=\s*uhr)/u);
    const month = `(${MONTHS.join("|")})`;
    let d, m, y;
    if (cut(/(?<!\d)(\d{1,2})\.\s?(\d{1,2})\.\s?(\d{4}|\d\d)(?!\d)/)) [d, m, y] = [hit[1], hit[2], hit[3]];
    else if (cut(new RegExp(`(?<!\\p{L})${month}\\.?\\s+(\\d{1,2})(?:st|nd|rd|th)?,?\\s+(\\d{4})(?!\\d)`, "u"))) [m, d, y] = [hit[1], hit[2], hit[3]];
    else if (cut(new RegExp(`(?<!\\d)(\\d{1,2})(?:st|nd|rd|th)?\\.?\\s+(?:of\\s+)?${month}\\.?,?\\s+(\\d{4})(?!\\d)`, "u"))) [d, m, y] = [hit[1], hit[2], hit[3]];
    else return s; // "Yesterday", "3/12/26": nobody knows which day that is
    if (/[\p{L}\p{N}]/u.test(rest.replace(FILLER, "$1"))) return s;
    if (!/^\d+$/.test(m)) m = MONTHS.findIndex((names) => names.split("|").includes(m)) + 1;
    if (y.length === 2) y = 2000 + Number(y);
    let h = time ? Number(time[1]) : 12;
    if (time?.[4]) h = (h % 12) + (time[4] === "p" ? 12 : 0);
    const min = time ? Number(time[2]) : 0, date = new Date(Number(y), Number(m) - 1, Number(d), h, min, Number(time?.[3] || 0));
    return h < 24 && min < 60 && date.getMonth() === Number(m) - 1 && date.getDate() === Number(d) ? date.toISOString() : s;
  }

  // The file has to be what it is said to be before it counts.
  const VALIDATE = {
    eml(t) {
      const cut = t.search(/\r?\n\r?\n/);
      if (cut <= 0) return false;
      const lines = t.slice(0, cut).split(/\r?\n/);
      return lines.every((l) => /^[!-9;-~]+:/.test(l) || /^[ \t]/.test(l)) && /^(from|date|message-id):/im.test(t.slice(0, cut));
    },
    note(t) {
      try { const n = JSON.parse(t); return !!n.id && !!(n.title || n.bodyHtml); } catch { return false; }
    },
  };
  const EXT = { "image/jpeg": "jpg", "image/png": "png", "image/gif": "gif", "image/webp": "webp", "image/heic": "heic", "application/pdf": "pdf" };

  class Slow extends Error {} // the site asked for a pause three times
  class Stopped extends Error {}

  class ItemRunner {
    // opts: store {get, set}, save(blob, name) -> {ok, size, file}, confirm(count, more) -> bool, onEvent, limit, folder, say(code, n), scale (tests)
    constructor(flow, opts) {
      if (flow.trash) throw new Error("a flow only copies");
      this.flow = flow;
      this.doc = opts.doc || root.document;
      this.store = opts.store;
      this.save = opts.save;
      this.confirm = opts.confirm || (async () => true);
      this.onEvent = opts.onEvent || (() => {});
      this.locales = opts.locales || ["en"];
      this.tscale = opts.timeoutScale || 1;
      this.thr = opts.throttleScale ?? 1;
      this.limit = opts.limit || 0;
      this.folder = opts.folder || "";
      this.fetch = opts.fetch || ((u, o) => root.fetch(u, o));
      this.visible = opts.visible || (() => true);
      this.behind = opts.behind || (() => this.doc.hidden);
      this.say = opts.say || root.DrainWords.say("en");
      this.patience = opts.patience || PATIENCE_MS;
      this.maxIdle = opts.maxIdle || MAX_IDLE;
      this.abort = new AbortController();
      this.requests = 0;
      this.refused = new Map(); // what the list's selector finds and what is no row: by words, with the reason
      this.noId = new Set();
      this.places = new Map(); // rows without an id: the places in the list where each row's words were seen
      this.rows = new Set(); // where a row was seen, by its id or its place: a look in the middle of drawing may have refused it
      this.texts = new Map(); // which items have this text
      this.said = { noText: 0, unchecked: 0, partial: 0, moving: 0 };
      this.last = null; // the text read last, as the page had it
      this.stopped = false;
      this.paused = false;
    }
    stop() { this.stopped = true; this.abort.abort(); }
    setPaused(p) { this.paused = !!p; this.emit(p ? "paused" : "resumed"); }
    emit(type, d = {}) { this.onEvent({ type, ...d, requests: this.requests }); }
    // The moment between two actions: a paused run stays here, and one whose tab is behind another; a stopped one ends here, and one whose
    // panel the page took away too.
    async breathe() {
      const since = Date.now();
      let told = false;
      while (!this.stopped && (this.paused || this.behind())) {
        if (Date.now() - since > this.patience) throw new Stopped(this.say("patience"));
        if (!this.paused && !told) { told = true; this.emit("behind", { on: true }); }
        await sleep(100);
      }
      if (told) this.emit("behind", { on: false });
      if (this.stopped) throw new Stopped();
      if (!this.visible()) throw new Stopped(this.say("panel"));
    }
    // A pause of `ms` (and up to as much again by chance), as the flow wants it.
    async pause(ms, chance = ms) { await this.wait((ms + Math.random() * chance) * this.thr); }
    async wait(ms) {
      const end = Date.now() + ms;
      while (Date.now() < end) { await this.breathe(); await sleep(Math.min(250, Math.max(1, end - Date.now()))); }
      await this.breathe();
    }
    async waitFor(fn, ms, every = 25) {
      let end = Date.now() + ms * this.tscale;
      for (;;) {
        if (this.stopped) throw new Stopped();
        const v = fn();
        if (v) return v;
        if (Date.now() > end) return null;
        const at = Date.now();
        if (this.behind()) { await this.breathe(); end += Date.now() - at; } // nothing is drawn meanwhile: the time does not count
        await sleep(every);
      }
    }

    // ---- the list ----

    container() { return this.doc.querySelector(this.flow.list.containerSelector); }
    // What scrolls when the list goes on: the list itself, what it stands in, or the page.
    scroller() {
      for (let p = this.container(); p && p !== this.doc.body; p = p.parentElement) if (/^(auto|scroll|overlay)$/.test(getComputedStyle(p).overflowY) && p.scrollHeight > p.clientHeight + 2) return p;
      return this.doc.scrollingElement || this.doc.documentElement;
    }
    // The rows that are drawn now, each with its id. Without an id attribute a row is known by its words, and rows of the same words by their
    // place in the list: how far the list as a whole has moved is seen on the rows whose words are there once.
    items() {
      const l = this.flow.list, found = [...this.doc.querySelectorAll(l.itemSelector)], bad = notRows(found, l.control, !!l.idAttr);
      const box = this.scroller(), from = box === this.doc.scrollingElement || box === this.doc.documentElement ? -this.doc.documentElement.getBoundingClientRect().top : box.scrollTop - box.getBoundingClientRect().top;
      // never by its words: two rows may say the same
      const where = (el) => (l.idAttr && el.getAttribute(l.idAttr)) || norm(el.textContent).slice(0, 80) + "@" + Math.round((el.getBoundingClientRect().top + from) / 8);
      for (const [el, [code, word]] of bad) {
        // an item that is really called "Archive" is not opened either, but it is named
        if (this.refused.size < MAX_ITEMS) this.refused.set(where(el), { title: norm(el.textContent).slice(0, 80), reason: this.say("refused", this.say(code, word)) });
      }
      const rows = found.filter((el) => !bad.has(el));
      for (const el of rows) this.rows.add(where(el));
      if (l.idAttr) {
        return rows.map((el) => {
          const id = el.getAttribute(l.idAttr), title = norm(el.textContent).slice(0, 80);
          if (id) this.noId.delete(title); else this.noId.add(title);
          return { el, id };
        }).filter((i) => i.id);
      }
      const often = new Map();
      const now = rows.map((el) => {
        let h = 0;
        for (const ch of low(el.textContent).slice(0, 400)) h = (h * 31 + ch.codePointAt(0)) >>> 0;
        const r = el.getBoundingClientRect(), key = "t" + h.toString(36);
        often.set(key, (often.get(key) || 0) + 1);
        return { el, key, at: r.top + from, tall: r.height };
      });
      const moved = now.filter((r) => often.get(r.key) === 1 && this.places.get(r.key)?.length === 1).map((r) => r.at - this.places.get(r.key)[0]).sort((x, y) => x - y);
      const shift = moved.length ? moved[moved.length >> 1] : 0;
      return now.map((r) => {
        if (!this.places.has(r.key)) this.places.set(r.key, []);
        const places = this.places.get(r.key);
        let n = places.findIndex((p) => Math.abs(p + shift - r.at) < Math.max(4, r.tall / 2));
        if (n < 0) n = places.push(r.at - shift) - 1;
        return { el: r.el, id: n ? `${r.key}-${n + 1}` : r.key };
      });
    }
    // What was refused and is no row at any other look.
    notOpened() { return [...this.refused].filter(([where]) => !this.rows.has(where)).map(([, r]) => r); }
    // Waits until the rows in view are drawn and stay as they are for a moment.
    async drawn() {
      const l = this.flow.list;
      let before = null, same = 0;
      await this.waitFor(() => {
        const rows = [...this.doc.querySelectorAll(l.itemSelector)], now = rows.map((e) => (l.idAttr && e.getAttribute(l.idAttr)) || e.textContent).join("\n");
        same = now === before && rows.length && rows.every((e) => norm(e.textContent)) ? same + 1 : 0;
        before = now;
        return same >= 3;
      }, l.loadMoreMs || 1500, 50);
    }
    // Down the list by less than what is in view, so that no row is jumped over; at its end a wait for more. False when nothing more comes.
    async further(seen) {
      const list = this.container();
      if (!list) return false;
      const box = this.scroller(), at = box.scrollTop, tall = box.scrollHeight;
      const tell = () => { for (const e of new Set([list, box])) e.dispatchEvent(new Event("scroll")); };
      if (at + box.clientHeight < tall - 2) {
        box.scrollTo({ top: at + Math.max(8, box.clientHeight * 0.7), behavior: "instant" });
        tell();
        if (box.scrollTop > at) { await this.drawn(); return true; }
      }
      tell();
      const more = await this.waitFor(() => box.scrollHeight > tall + 2 || this.items().some((i) => !seen.has(i.id)), this.flow.list.loadMoreMs || 1500, 100);
      if (more) await this.drawn();
      return !!more;
    }
    async top() {
      const box = this.scroller();
      if (box.scrollTop > 0) {
        box.scrollTo({ top: 0, behavior: "instant" });
        this.container()?.dispatchEvent(new Event("scroll"));
      }
      await this.drawn();
    }
    // Counts the list by going through it, a page at a time; opens nothing. A test run looks no further than it needs. Answers the ids and
    // whether there may be more.
    async count() {
      const seen = new Set(), enough = this.limit || MAX_ITEMS;
      const look = () => { const n = seen.size; for (const i of this.items()) seen.add(i.id); return seen.size > n; };
      await this.top();
      look();
      let more = true, idle = 0;
      while (more && seen.size < enough && idle < this.maxIdle) {
        await this.pause(this.flow.list.scrollMs || 600);
        more = await this.further(seen);
        idle = look() ? 0 : idle + 1;
      }
      await this.top();
      return { seen, more };
    }

    // ---- one item ----

    // Waits until `el()` stays the same for a while and nothing in it says that it is still loading.
    async settled(el) {
      const x = this.flow.extract, quiet = (x.quietMs || (x.paneIdAttr ? 200 : 800)) * this.tscale;
      let before = null, since = 0;
      return this.waitFor(() => {
        const e = el(), now = e?.innerHTML;
        if (!e || now !== before || e.matches(BUSY) || e.querySelector(BUSY)) { before = now; since = Date.now(); return false; }
        return Date.now() - since >= quiet;
      }, x.timeoutMs || 10_000);
    }
    // Whether `title` is what the row `texts` (its pieces of text) is called: a whole piece, the beginning of one that the page cut with "…",
    // or whole words inside one. "Note 1" is not the row "Note 12".
    static belongs(texts, title) {
      const t = low(title), all = texts.map(low).filter(Boolean);
      if (!t) return null;
      if (all.includes(t)) return true;
      if (all.some((s) => { const cut = /^(.{3,}?)\s*(…|\.{3})$/.exec(s); return cut && t.startsWith(cut[1]); })) return true;
      const line = all.join("\n");
      for (let at = line.indexOf(t); at >= 0; at = line.indexOf(t, at + 1)) {
        const [a, b] = [line[at - 1] || " ", line[at + t.length] || " "];
        if (!/[\p{L}\p{N}]/u.test(a) && !/[\p{L}\p{N}]/u.test(b)) return true;
      }
      return t.length >= 12 && all.join("").includes(t);
    }

    pane() { return this.doc.querySelector(this.flow.extract.paneSelector); }
    field(k) { const spec = this.flow.extract.fields[k]; return spec ? (spec.global ? this.doc : this.pane())?.querySelector(spec.selector) : null; }
    words(el) { const out = [], walk = this.doc.createTreeWalker(el, NodeFilter.SHOW_TEXT); for (let t = walk.nextNode(); t; t = walk.nextNode()) if (norm(t.nodeValue)) out.push(t.nodeValue); return out; }
    locked() { const l = this.flow.extract.lockedSelector; return l && this.pane()?.querySelector(l); }
    // Whether the page shows this item: the pane's id says so, or the title in the row, or (without a title) the first line of the text. `null`:
    // there is nothing to compare.
    right(item, said) {
      const x = this.flow.extract, pane = this.pane();
      if (!pane) return false;
      if (x.paneIdAttr) return pane.getAttribute(x.paneIdAttr) === item.id;
      const title = norm(this.field("title")?.textContent);
      if (title) return ItemRunner.belongs(said, title);
      const body = this.field("bodyHtml"), first = body && this.words(body)[0];
      return first && ItemRunner.belongs(said, first) ? true : null;
    }
    // Whether there is a text (or a picture, a file); a word that says "loading" is none.
    hasText() {
      const b = this.field("bodyHtml"), text = norm(b?.textContent);
      return !!b && ((text && !PLACEHOLDER.test(text)) || !!b.querySelector("img,svg,canvas,video,audio,object,embed,iframe,a[href]"));
    }

    // Opens the item (a click on its row) and waits until the page shows it. Answers the code of a reason, or the words of its row.
    async open(item) {
      const x = this.flow.extract;
      // the row as it is now: a list that reuses its rows may have put something else there
      const row = this.items().find((i) => i.el === item.el);
      if (!row || row.id !== item.id) return "changed";
      const said = this.words(row.el), html = () => this.field("bodyHtml")?.innerHTML;
      const before = this.pane()?.innerHTML, old = html(), open = this.right(item, said) === true;
      row.el.click();
      await this.waitFor(() => { const r = this.right(item, said); return r || (r === null && this.pane().innerHTML !== before); }, x.timeoutMs || 10_000);
      if (this.right(item, said) === false) return !this.pane() || x.paneIdAttr || this.pane().innerHTML === before ? "closed" : "other";
      if (this.locked()) return "locked";

      // Its text is there, and is not the one of the item before: a page may show the title first and the text later. (The first item may have
      // been open already, when the run began.) A short text that another item had too may be a sign of loading: it gets a moment to go.
      const own = () => { const now = html(); return this.last === null ? open || now !== old : now !== old && now !== this.last; };
      const known = () => { const t = norm(this.field("bodyHtml")?.textContent); return t.length > 0 && t.length <= 200 && this.texts.has(t); };
      await this.waitFor(() => (this.hasText() && own()) || this.locked(), x.textMs || 15_000, 50);
      if (this.hasText() && known()) {
        const earlier = this.texts.get(norm(this.field("bodyHtml").textContent));
        // it went away: so it was a word of the page, and the item it was saved for has no text of its own
        await this.waitFor(() => !known() || this.locked(), (x.textMs || 15_000) / 3, 50);
        if (!known() && !this.locked()) earlier.word = true;
      }
      if (this.locked()) return "locked";
      return this.hasText() && !own() ? "stale" : said;
    }
    // Reads the fields of the open item once it is drawn to its end. Returns the record, or the code of a reason.
    async read(item, said) {
      const x = this.flow.extract;
      if (!(await this.settled(() => this.pane()))) return "drawing";
      const sure = this.right(item, said);
      if (sure === false) return "other";
      const rec = { source: this.flow.id, id: item.id, copied: new Date().toISOString() }, took = [];
      if (!this.flow.list.idAttr) rec.idFrom = "words";
      for (const [k, spec] of Object.entries(x.fields)) {
        const e = this.field(k);
        if (e) took.push(e);
        rec[k] = e ? (spec.attr ? e.getAttribute(spec.attr) : spec.prop === "html" ? e.innerHTML : e.textContent.trim()) : null;
        if (k === "created" || k === "modified") rec[k] = isoDate(rec[k]);
      }
      if (!this.hasText()) rec.empty = true;
      if (sure === null) rec.unchecked = true;
      const beside = this.beside(this.pane(), took);
      if (beside > MAX_BESIDE) rec.beside = beside;
      return rec;
    }
    // One item, whole: opened, read, and after the pause looked at again. A text that is another one by then is read anew.
    async extract(item) {
      const said = await this.open(item), t = this.flow.throttle || {};
      if (typeof said === "string") return said;
      const html = () => this.field("bodyHtml")?.innerHTML;
      for (let n = 1; ; n++) {
        const rec = await this.read(item, said);
        if (typeof rec === "string") return rec;
        const was = rec.bodyHtml;
        await this.pause(t.minMs ?? 1500, t.jitterMs ?? 1500);
        this.rested = true;
        if ((html() ?? null) !== was) {
          if (n < MAX_READS) continue;
          rec.moving = true;
        }
        if (html() !== undefined) this.last = html();
        const text = norm(this.field("bodyHtml")?.textContent);
        if (text && !rec.empty) {
          if (!this.texts.has(text)) this.texts.set(text, []);
          this.texts.get(text).push({ id: item.id, title: norm(rec.title || item.el.textContent).slice(0, 80) });
        }
        return rec;
      }
    }
    // How many characters the pane shows outside the fields that were read, buttons left out: a recording that took only the first paragraph
    // is noticed in every note it copies.
    beside(pane, took) {
      const walk = this.doc.createTreeWalker(pane, NodeFilter.SHOW_TEXT);
      let n = 0;
      for (let t = walk.nextNode(); t; t = walk.nextNode()) {
        const p = t.parentElement;
        if (!norm(t.nodeValue) || took.some((e) => e.contains(t)) || p.closest("script,style,template,[hidden],[aria-hidden=true]")) continue;
        const control = p.closest(CONTROL);
        if (control && pane.contains(control) && !control.matches("[contenteditable=true]")) continue;
        n += norm(t.nodeValue).length;
      }
      return n;
    }

    // Whether an address may be asked: the page's memory, the page's own site, or https on a host the flow names.
    allowed(url) {
      let u; try { u = new URL(url, this.doc.location.href); } catch { return null; }
      if (u.protocol === "blob:" || u.protocol === "data:") return u.href;
      // the page's own address: the run was given access to it
      if (/^https?:$/.test(u.protocol) && u.origin === this.doc.location.origin) return u.href;
      const ok = u.protocol === "https:" && (this.flow.hosts || []).some((h) => u.hostname === h || (h.startsWith("*.") && u.hostname.endsWith(h.slice(1))));
      return ok ? u.href : null;
    }
    // How long the site wants to be left alone, in seconds: `Retry-After` is a number or a date; without one 30 s, then 60 s.
    asked(r, tries) {
      const said = (r.headers.get("retry-after") || "").trim();
      const date = Date.parse(said);
      const s = /^\d+$/.test(said) ? Number(said) : Number.isNaN(date) ? NaN : Math.ceil((date - Date.now()) / 1000);
      return s > 0 ? s : 30 * 2 ** tries;
    }
    // One file the page shows. A site that says "too often" gets the pause it asks for.
    async download(url) {
      for (let tries = 0; ; tries++) {
        await this.breathe();
        if (!/^(blob|data):/.test(url)) this.requests++;
        let r;
        try {
          r = await this.fetch(url, { credentials: "same-origin", redirect: "error", referrerPolicy: "same-origin", signal: AbortSignal.any([this.abort.signal, AbortSignal.timeout(MAX_LOAD_MS)]) });
        } catch (e) {
          if (this.stopped) throw new Stopped();
          throw new Error(this.say("slowFile"));
        }
        if (!SLOW.includes(r.status)) {
          if (!r.ok) throw new Error(this.say("answered", r.status));
          if (Number(r.headers.get("content-length")) > MAX_FILE) { r.body?.cancel().catch(() => {}); throw new Error(this.say("large")); }
          let blob;
          // not r.blob(): Chromium writes what is over 5 MB of such a stream into the browser's profile and leaves it there
          try { blob = new Blob([await r.arrayBuffer()], { type: r.headers.get("content-type") || "" }); } catch (e) { if (this.stopped) throw new Stopped(); throw new Error(this.say("slowFile")); }
          if (blob.size > MAX_FILE) throw new Error(this.say("large"));
          return blob;
        }
        const wait = this.asked(r, tries);
        if (tries >= 2 || wait > MAX_WAIT_S) throw new Slow(this.say("pause", wait));
        this.emit("slow", { seconds: wait });
        await this.wait(wait * 1000 * this.thr);
      }
    }
    async put(blob, name) {
      const saved = await this.save(blob, name);
      if (!saved || !saved.ok || saved.size !== blob.size) throw new Error(this.say("notSaved") + (saved?.error ? ": " + saved.error : ""));
      return saved.file || name.split("/").pop();
    }

    // Everything in a note that is no text: its address (null when the page has none for it), its name, and what it is.
    shown(body) {
      const out = [], put = (src, name, kind) => out.push({ src: src || null, name: norm(name).slice(0, 200), kind });
      const wide = (svg) => Number.parseFloat(svg.getAttribute("width") || (svg.getAttribute("viewBox") || "").split(/[\s,]+/)[2]) >= 100; // a smaller one is an icon
      for (const e of body.querySelectorAll("img,video,audio,object,embed,iframe,canvas,svg,a[href],[style*='url(']")) {
        const label = e.getAttribute("download") || e.getAttribute("alt") || e.getAttribute("title") || e.getAttribute("aria-label") || "";
        const tag = e.localName;
        if (tag === "img") put(e.getAttribute("src") || (e.getAttribute("srcset") || "").trim().split(/[\s,]/)[0], label, "embedded");
        else if (tag === "video" || tag === "audio") put(e.getAttribute("src") || e.querySelector("source[src]")?.getAttribute("src"), label, tag === "video" ? "film" : "sound");
        else if (tag === "object") put(e.getAttribute("data"), label, "embedded");
        else if (tag === "embed") put(e.getAttribute("src"), label, "embedded");
        else if (tag === "iframe") put(null, label || e.getAttribute("src"), "page");
        else if (tag === "canvas" || (tag === "svg" && wide(e))) put(null, label, "drawing2");
        else if (tag === "a") {
          // a link that is a file of the site; any other link stays a link in the text
          const href = e.getAttribute("href"), url = this.allowed(href);
          if (e.hasAttribute("download") || (url && FILE_LINK.test(new URL(url).pathname))) put(href, label || e.textContent, "embedded");
        } else if (tag !== "svg") put(/url\(\s*["']?([^"')]+)/.exec(e.getAttribute("style"))?.[1], label, "embedded");
      }
      return out;
    }
    // The files a note shows, saved beside it; what cannot be had is named in the note.
    async files(rec, safeId) {
      const files = [], missing = [];
      const body = new DOMParser().parseFromString(rec.bodyHtml || "", "text/html");
      let asked = 0;
      for (const w of this.shown(body)) {
        if (w.src && (files.some((f) => f.src === w.src) || w.src.startsWith("data:"))) continue; // a data: address holds the file itself
        const url = w.src && this.allowed(w.src);
        try {
          if (!w.src) throw new Error(this.say("noAddress"));
          if (asked >= MAX_FILES) throw new Error(this.say("many", MAX_FILES));
          if (url && asked++) await this.pause(this.flow.throttle?.fileMs || 400);
          if (!url) throw new Error(this.say("site"));
          const blob = await this.download(url);
          if (!blob.size) throw new Error(this.say("empty"));
          const own = /\.([A-Za-z0-9]{1,8})$/.exec(w.name) || /\.([A-Za-z0-9]{1,8})$/.exec(/^https?:/.test(url) ? new URL(url).pathname : "");
          // The ending comes from the note, and a stranger can have shared that one: "setup.exe" becomes "….exe.bin", which no double click starts.
          const said = own ? own[1].toLowerCase() : "", isDocument = FILE_LINK.test("." + said);
          const ext = isDocument ? said : EXT[blob.type.split(";")[0]] || (said ? said + ".bin" : "bin");
          const file = await this.put(blob, `files/${safeId}-${files.length + 1}.${ext}`);
          files.push({ src: w.src, file: "files/" + file, name: w.name, size: blob.size });
        } catch (e) {
          if (e instanceof Slow || e instanceof Stopped) throw e;
          missing.push({ src: w.src, name: w.name || this.say(w.kind), reason: e.message });
        }
      }
      return { files, missing };
    }

    async one(item) {
      const f = this.flow;
      const safeId = String(item.id).replace(/[^A-Za-z0-9_-]/g, "_").slice(0, 100) || "item";
      let blob, rec = null;
      if (f.download.source === "extract") {
        rec = await this.extract(item);
        if (typeof rec === "string") throw Object.assign(new Error(this.say(rec)), { stale: rec === "stale" });
        Object.assign(rec, await this.files(rec, safeId));
        blob = new Blob([JSON.stringify(rec, null, 1)], { type: "application/json" });
      } else {
        const dl = find(item.el, f.download.target, this.locales);
        const href = dl?.el.getAttribute(f.download.linkAttr || "href");
        const url = href && this.allowed(href);
        if (!url) throw new Error(this.say(href ? "site" : "noLink"));
        blob = await this.download(url);
      }
      if (!blob.size) throw new Error(this.say("empty"));
      if (!VALIDATE[f.download.kind](await blob.text())) throw new Error(this.say("invalid", f.download.kind));
      const name = await this.put(blob, `${safeId}.${f.download.ext || f.download.kind}`);
      if (rec) {
        for (const [k, on] of [["noText", rec.empty], ["unchecked", rec.unchecked], ["partial", rec.beside], ["moving", rec.moving]]) if (on) this.said[k]++;
      }
      return { name, size: blob.size };
    }
    // The items that have one and the same text, or one that another item showed for a moment: perhaps it is so, perhaps it was a word of the page.
    sameText() { return [...this.texts.values()].filter((items) => items.length > 1 || items.word).flat(); }
    // What the person should know of a run that is over, each with its number.
    remarks() {
      const alike = [...this.places.values()].reduce((n, p) => n + p.length - 1, 0);
      return Object.entries({ ...this.said, same: this.sameText().length, alike }).filter(([, n]) => n > 0).map(([code, n]) => this.say(code, n));
    }

    // What stays in the browser between two parts of a run: ids, file names and reasons, no title and no text. A run that is over leaves
    // only that it was there.
    async keep(over = false) {
      const s = this.state;
      const none = { done: [], files: [], failed: [] };
      await this.store.set(over ? { ...s, ...none } : { ...s, failed: s.failed.map(({ id, reason }) => ({ id, reason })) });
    }

    fresh() { return { flowId: this.flow.id, folder: this.folder, started: new Date().toISOString(), done: [], files: [], failed: [], total: null }; }

    async run() {
      const f = this.flow;
      const prev = await this.store.get();
      const state = prev && prev.flowId === f.id && prev.folder === this.folder ? { ...this.fresh(), ...prev, failed: [] } : this.fresh();
      this.state = state;
      const done = new Set(state.done);
      const end = async (status, reason) => {
        let n = 0;
        for (const title of this.noId) this.refused.set(title + "noId", { title, reason: this.say("refused", this.say("noId")) });
        for (const r of this.notOpened()) state.failed.push({ id: "refused-" + ++n, ...r });
        this.refused.clear();
        this.noId.clear();
        if (n) this.emit("failed", { id: null, reason: this.say("refused", ""), failed: state.failed.length });
        reason = [reason, ...this.remarks()].filter(Boolean).join("; ");
        await this.index(status);
        await this.keep(status === "done" || !!this.limit);
        this.emit("ended", { status, reason });
        return { status, reason: reason || null, state };
      };
      try {
        const { seen: counted, more } = await this.count();
        for (const id of done) counted.add(id); // a part of the run that is over may have seen what a test run does not look at
        state.total = counted.size;
        await this.keep();
        this.emit("count", { total: state.total, done: done.size });
        const refused = this.notOpened().length;
        if (refused > Math.max(3, state.total) || (refused && !state.total)) return await end("failed", this.say("again"));
        if (!(await this.confirm(Math.max(0, state.total - done.size), more))) return await end("stopped");
        const max = this.limit || f.maxPerRun || Infinity;
        const tried = new Set(done), seen = new Set();
        let n = 0, row = 0, stale = 0, idle = 0;
        for (;;) {
          await this.breathe();
          const all = this.items();
          // a page is idle when it shows nothing this pass has not seen: the pages of what was copied before are not
          if (all.some((i) => !seen.has(i.id))) idle = 0;
          all.forEach((i) => seen.add(i.id));
          const next = all.find((i) => !tried.has(i.id));
          if (!next) {
            await this.pause(f.list.scrollMs || 600);
            if (tried.size < MAX_ITEMS && idle++ < this.maxIdle && (await this.further(seen))) continue;
            // what was counted and did not come again: the run is not done
            const lost = [...counted].filter((id) => !tried.has(id)).length;
            return lost ? await end("limit", this.say("unreached", lost)) : await end("done");
          }
          if (n >= max) return await end("limit");
          n++;
          tried.add(next.id);
          state.total = Math.max(state.total, tried.size);
          const title = norm(next.el.textContent).slice(0, 80);
          this.rested = false;
          try {
            const got = await this.one(next);
            state.done.push(next.id);
            state.files.push({ name: got.name, size: got.size });
            row = stale = 0;
            await this.keep();
            this.emit("copied", { id: next.id, done: state.done.length, total: state.total });
          } catch (e) {
            if (e instanceof Stopped || e instanceof Slow) throw e;
            state.failed.push({ id: next.id, title, reason: e.message });
            await this.keep();
            this.emit("failed", { id: next.id, reason: e.message, failed: state.failed.length });
            if (e.stale ? ++stale >= MAX_STALE : ++row >= MAX_FAILURES) return await end("failed", e.message);
          }
          // an item that was read has had its pause, before it was looked at again
          if (!this.rested) await this.pause(f.throttle?.minMs ?? 1500, f.throttle?.jitterMs ?? 1500);
        }
      } catch (e) {
        if (e instanceof Stopped) return end("stopped", e.message);
        return end("failed", e.message);
      }
    }

    // The list of what this run saved, for the import: with it a file that is missing is noticed.
    async index(status) {
      const s = this.state;
      if (!s.files.length && !s.failed.length) return;
      const list = { format: "azlin.drain", version: 1, service: this.flow.service, flow: this.flow.id, status, test: !!this.limit, started: s.started, ended: new Date().toISOString(),
        total: this.limit ? s.files.length + s.failed.length : s.total, done: s.done.length, files: s.files, failed: s.failed, same: this.sameText() };
      try { await this.save(new Blob([JSON.stringify(list, null, 1)], { type: "application/json" }), "drain.json"); } catch {}
    }
  }

  root.DrainItems = { ItemRunner, VALIDATE, CONTROL, notRows, isoDate };
})(typeof globalThis !== "undefined" ? globalThis : this);
