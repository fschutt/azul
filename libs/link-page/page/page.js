// The page behind a link. It shows what worker.js has opened: a file, or a folder as a list. A link of a storage is
// `/l/<id>#<key>`, and one of a bucket has its whole way behind the `#`.
//
// Nothing of a file runs with the rights of this page: a picture, a film and plain text are shown as such, a PDF goes to the
// browser's own viewer, and everything else is only saved.
"use strict";

const TEXTS = {
  en: {
    title: "Shared files", opening: "Opening…", password: "Password", open: "Open", download: "Download", all: "Download all", cancel: "Cancel", back: "Back",
    until: "Until {day}", files: "{n} files", one: "1 file", loading: "{done} of {size}",
    incomplete: "This link is incomplete. Ask for the whole link.",
    gone: "This link does not work. It may have ended.",
    wrong: "The password is wrong.",
    memory: "This browser has too little memory for the password.",
    offline: "No connection. Try again.",
    damaged: "This file is damaged and cannot be opened.",
    unread: "This page cannot open this file. Reload the page.",
    old: "This browser is too old for this link.",
    again: "Try again",
    left: "The password is wrong. {n} tries left.", left1: "The password is wrong. 1 try left.",
    named: "Whoever sent this link sees that you open it.",
    ended: "This link has ended.",
    used: "This link was for one download, and it has been used.",
    blocked: "This link is blocked.",
    paused: "This link is paused. Try again later.",
    early: "This link opens on {day}.",
    expired: "This link has expired.",
    used_up: "This link has reached its limit of downloads.",
    devices: "This link has been opened on too many devices.",
    today: "This link has reached its limit for today. Try again on {day}.",
    others: "This link is for other people.",
    tries: "Too many wrong passwords. Try again on {day}.",
    tries_of_all: "Too many wrong passwords were typed for this link. Nobody can open it until {day}.",
    newer: "This page is too old for the link. Reload it.",
    busy: "The server is busy. Try again in a moment.",
    odd: "Something went wrong. Try again.",
    app: "Open this link in AzDrive.", drive: "Open in AzDrive",
    broken: "This link cannot take files. Ask for a new one.",
    unseen: "This file cannot be shown here.",
    asked: "Somebody asks you for files.", none: "There are no files here.",
    mark: "Link {id} · {day}",
  },
  de: {
    title: "Geteilte Dateien", opening: "Wird geöffnet …", password: "Passwort", open: "Öffnen", download: "Herunterladen", all: "Alle herunterladen", cancel: "Abbrechen", back: "Zurück",
    until: "Bis {day}", files: "{n} Dateien", one: "1 Datei", loading: "{done} von {size}",
    incomplete: "Dieser Link ist unvollständig. Bitten Sie um den ganzen Link.",
    gone: "Dieser Link funktioniert nicht. Vielleicht ist er abgelaufen.",
    wrong: "Das Passwort ist falsch.",
    memory: "Dieser Browser hat zu wenig Speicher für das Passwort.",
    offline: "Keine Verbindung. Versuchen Sie es noch einmal.",
    damaged: "Diese Datei ist beschädigt und lässt sich nicht öffnen.",
    unread: "Diese Seite kann die Datei nicht öffnen. Laden Sie die Seite neu.",
    old: "Dieser Browser ist zu alt für diesen Link.",
    again: "Noch einmal",
    left: "Das Passwort ist falsch. Sie haben noch {n} Versuche.", left1: "Das Passwort ist falsch. Sie haben noch einen Versuch.",
    named: "Wer Ihnen diesen Link gesendet hat, sieht, dass Sie ihn öffnen.",
    ended: "Dieser Link ist beendet.",
    used: "Dieser Link galt für einen Download und ist schon benutzt.",
    blocked: "Dieser Link ist gesperrt.",
    paused: "Dieser Link ist pausiert. Versuchen Sie es später noch einmal.",
    early: "Dieser Link lässt sich ab {day} öffnen.",
    expired: "Dieser Link ist abgelaufen.",
    used_up: "Dieser Link wurde so oft heruntergeladen, wie er darf.",
    devices: "Dieser Link wurde auf zu vielen Geräten geöffnet.",
    today: "Dieser Link hat seine Grenze für heute erreicht. Versuchen Sie es ab {day} noch einmal.",
    others: "Dieser Link ist für andere Personen.",
    tries: "Zu viele falsche Passwörter. Versuchen Sie es ab {day} noch einmal.",
    tries_of_all: "Für diesen Link wurden zu viele falsche Passwörter eingegeben. Bis {day} kann ihn niemand öffnen.",
    newer: "Diese Seite ist zu alt für den Link. Laden Sie sie neu.",
    busy: "Der Server ist ausgelastet. Versuchen Sie es gleich noch einmal.",
    odd: "Etwas ist schiefgegangen. Versuchen Sie es noch einmal.",
    app: "Öffnen Sie diesen Link in AzDrive.", drive: "In AzDrive öffnen",
    broken: "Dieser Link kann keine Dateien annehmen. Bitten Sie um einen neuen.",
    unseen: "Diese Datei lässt sich hier nicht anzeigen.",
    asked: "Jemand bittet Sie um Dateien.", none: "Hier sind keine Dateien.",
    mark: "Link {id} · {day}",
  },
};
const LANGUAGE = (navigator.languages || [navigator.language || "en"]).map((tag) => tag.slice(0, 2).toLowerCase()).find((tag) => TEXTS[tag]) || "en";
const say = (key, more = {}) => TEXTS[LANGUAGE][key].replace(/\{(\w+)\}/g, (_, name) => more[name]);

/** Up to this size a file is shown as soon as it is chosen. */
const SHOW_MAX = 30e6;
const TEXT_MAX = 1e6;

/** Where worker.js lies: beside this file, also when the address of the page is `/l/<id>`. */
const HERE = document.currentScript.src;
const main = document.getElementById("page");
let list = null;
/** The small file that was read last: to show it and to save it is one fetch. */
let kept = { file: -1, blob: null };
/** What is running now: it stops when something else is shown. */
let run = { over: false };
/** How many files are being saved, and whether the visit has news since they began: the list stays until they are done. */
let saving = 0;
let news = false;

// ---- the worker ----

let worker = null;
const waiting = new Map();
let calls = 0;

function start() {
  worker = new Worker(new URL("worker.js", HERE));
  worker.onmessage = ({ data }) => {
    if (data.news) {
      fresh();
      return;
    }
    const { done, fail } = waiting.get(data.id) || {};
    waiting.delete(data.id);
    if (data.bad && fail) fail(new Error(data.bad));
    else if (done) done(data.answer);
  };
  worker.onerror = () => {
    for (const { fail } of waiting.values()) fail(new Error("old"));
    waiting.clear();
  };
}

function call(name, more = {}) {
  calls += 1;
  const id = calls;
  return new Promise((done, fail) => {
    waiting.set(id, { done, fail });
    worker.postMessage({ id, call: name, ...more });
  });
}

/** Reads the whole file with the number `file`. `step` hears of the bytes as they come. */
async function whole(file, mine, step) {
  const { reading } = await call("read", { file });
  const parts = [];
  let size = 0;
  for (;;) {
    if (mine.over) {
      await call("close", { reading });
      throw new Error("stopped");
    }
    const { bytes, sum } = await call("next", { reading });
    if (!bytes) return { parts, size, sum };
    // A part of its own each: a browser puts them on the disk when they are many.
    parts.push(new Blob([bytes]));
    size += bytes.byteLength;
    step(bytes.byteLength);
  }
}

/** A small file as a whole. */
function small(file) {
  if (kept.file !== file) {
    const blob = whole(file, { over: false }, () => {}).then(({ parts }) => new Blob(parts));
    const mine = { file, blob };
    kept = mine;
    blob.catch(() => {
      if (kept === mine) kept = { file: -1, blob: null };
    });
  }
  return kept.blob;
}

// ---- pieces of the page ----

function el(tag, more = {}, ...children) {
  const node = document.createElement(tag);
  for (const [key, value] of Object.entries(more)) {
    if (key.startsWith("on")) node.addEventListener(key.slice(2), value);
    else if (key === "class") node.className = value;
    else if (typeof value === "boolean") node.toggleAttribute(key, value);
    else node.setAttribute(key, value);
  }
  node.append(...children.filter((child) => child !== null && child !== undefined));
  return node;
}

const button = (text, onclick, more = {}) => el("button", { type: "button", onclick, ...more }, text);

function show(...children) {
  main.replaceChildren(el("div", { class: "card" }, ...children));
  const head = main.querySelector("h1");
  if (head) head.focus();
}

const heading = (text) => el("h1", { tabindex: "-1" }, text);

function amount(bytes) {
  const units = ["B", "KB", "MB", "GB", "TB"];
  let n = bytes;
  let unit = 0;
  while (n >= 1000 && unit < units.length - 1) {
    n /= 1000;
    unit += 1;
  }
  return `${new Intl.NumberFormat(LANGUAGE, { maximumFractionDigits: unit && n < 10 ? 1 : 0 }).format(n)} ${units[unit]}`;
}

const day = (secs) => new Intl.DateTimeFormat(LANGUAGE, { dateStyle: "medium", timeStyle: "short" }).format(new Date(secs * 1000));
const facts = (...texts) => el("p", { class: "facts" }, texts.filter(Boolean).join(" · "));
/** What the sender wrote. It comes with the files, or stands in front of them. */
const message = (text) => (text ? el("p", { class: "message" }, text) : null);
/** Somebody has changed the way back to the sender. */
const broken = () => (list.broken ? el("p", { class: "bad" }, say("broken")) : null);
/** The way into the app, which opens the same link. */
const toDrive = (more = {}) => el("a", { class: "button", href: `azlin://drive${location.pathname}${location.hash}`, ...more }, say("drive"));
const last = (path) => path.slice(path.lastIndexOf("/") + 1);

const PATHS = { folder: "M2.5 5.5h5l2 2h8v8h-15z", file: "M5 2.5h6.5l3.5 3.5v11.5h-10zM11.5 2.5v3.5h3.5" };

function sign(kind) {
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  svg.setAttribute("viewBox", "0 0 20 20");
  svg.setAttribute("class", "sign");
  svg.setAttribute("aria-hidden", "true");
  const path = document.createElementNS("http://www.w3.org/2000/svg", "path");
  path.setAttribute("d", PATHS[kind]);
  svg.append(path);
  return svg;
}

/** A line with how far something is, and a way to stop it. */
function progress(size, onstop) {
  const bar = el("progress", { max: String(Math.max(size, 1)), value: "0", "aria-label": say("download") });
  const text = el("span", { class: "facts" });
  let done = 0;
  const step = (bytes) => {
    done += bytes;
    bar.value = done;
    text.textContent = say("loading", { done: amount(done), size: amount(size) });
  };
  step(0);
  return { node: el("div", { class: "row" }, bar, text, button(say("cancel"), onstop)), step };
}

const bad = (word) => el("p", { class: "bad", role: "alert" }, say(TEXTS.en[word] ? word : "gone"));

// ---- saving ----

function save(blob, name) {
  const address = URL.createObjectURL(blob);
  const link = el("a", { href: address, download: name });
  document.body.append(link);
  link.click();
  link.remove();
  setTimeout(() => URL.revokeObjectURL(address), 60000);
}

/** Does `work` with a line of progress in `place`; what is there comes back afterwards. */
async function busy(place, size, work) {
  const before = [...place.childNodes];
  const mine = { over: false };
  run.over = true;
  run = mine;
  const line = progress(size, () => {
    mine.over = true;
  });
  place.replaceChildren(line.node);
  saving += 1;
  try {
    await work(mine, line.step);
    place.replaceChildren(...before);
  } catch (error) {
    place.replaceChildren(...before);
    if (error.message !== "stopped") place.append(bad(error.message));
  }
  saving -= 1;
  if (news) fresh();
}

const saveOne = (file, place) => {
  const { name, size } = list.files[file];
  return busy(place, size, async (mine, step) => {
    const parts = size <= SHOW_MAX ? [await small(file)] : (await whole(file, mine, step)).parts;
    if (!mine.over) save(new Blob(parts, { type: "application/octet-stream" }), last(name));
  });
};

const saveAll = (files, name, place) =>
  busy(place, files.reduce((sum, file) => sum + list.files[file].size, 0), async (mine, step) => {
    const zip = new Zip();
    for (const file of files) {
      const { parts, size, sum } = await whole(file, mine, step);
      zip.add(list.files[file].name, parts, size, sum);
    }
    save(zip.end(), `${name}.zip`);
  });

/** A zip file of files that are stored as they are, also above 4 GB and 65,535 files. */
class Zip {
  constructor() {
    this.parts = [];
    this.entries = [];
    this.at = 0;
  }

  push(...parts) {
    for (const part of parts) {
      this.parts.push(part);
      this.at += part.size ?? part.byteLength;
    }
  }

  static bytes(...fields) {
    // [length in bytes, number]
    const out = new DataView(new ArrayBuffer(fields.reduce((sum, [length]) => sum + length, 0)));
    let at = 0;
    for (const [length, number] of fields) {
      if (length === 2) out.setUint16(at, number, true);
      else if (length === 4) out.setUint32(at, number, true);
      else out.setBigUint64(at, BigInt(number), true);
      at += length;
    }
    return new Uint8Array(out.buffer);
  }

  add(name, parts, size, sum) {
    const text = new TextEncoder().encode(name);
    const at = this.at;
    const big = size >= 0xffffffff;
    const extra = big ? Zip.bytes([2, 1], [2, 16], [8, size], [8, size]) : new Uint8Array();
    const short = big ? 0xffffffff : size;
    // 2,048: the name is UTF-8. 33: 1 January 1980, a date that says nothing.
    this.push(Zip.bytes([4, 0x04034b50], [2, big ? 45 : 20], [2, 2048], [2, 0], [2, 0], [2, 33], [4, sum], [4, short], [4, short], [2, text.length], [2, extra.length]), text, extra, ...parts);
    this.entries.push({ text, size, sum, at });
  }

  end() {
    const start = this.at;
    for (const { text, size, sum, at } of this.entries) {
      const fields = [];
      if (size >= 0xffffffff) fields.push([8, size], [8, size]);
      if (at >= 0xffffffff) fields.push([8, at]);
      const extra = fields.length ? Zip.bytes([2, 1], [2, fields.length * 8], ...fields) : new Uint8Array();
      const [short, place] = [Math.min(size, 0xffffffff), Math.min(at, 0xffffffff)];
      this.push(Zip.bytes([4, 0x02014b50], [2, 45], [2, fields.length ? 45 : 20], [2, 2048], [2, 0], [2, 0], [2, 33], [4, sum], [4, short], [4, short], [2, text.length], [2, extra.length], [2, 0], [2, 0], [2, 0], [4, 0], [4, place]), text, extra);
    }
    const [count, size] = [this.entries.length, this.at - start];
    if (count >= 0xffff || start >= 0xffffffff || size >= 0xffffffff) {
      const place = this.at;
      this.push(Zip.bytes([4, 0x06064b50], [8, 44], [2, 45], [2, 45], [4, 0], [4, 0], [8, count], [8, count], [8, size], [8, start]), Zip.bytes([4, 0x07064b50], [4, 0], [8, place], [4, 1]));
    }
    const few = Math.min(count, 0xffff);
    this.push(Zip.bytes([4, 0x06054b50], [2, 0], [2, 0], [2, few], [2, few], [4, Math.min(size, 0xffffffff)], [4, Math.min(start, 0xffffffff)], [2, 0]));
    return new Blob(this.parts, { type: "application/zip" });
  }
}

// ---- looking at a file ----

/** What a file is, from its first bytes: its name may say anything. `null` for what is not shown. */
function kindOf(bytes) {
  const at = (from, word) => [...word].every((c, i) => bytes[from + i] === c.charCodeAt(0));
  if (at(0, "\x89PNG")) return ["img", "image/png"];
  if (at(0, "\xff\xd8\xff")) return ["img", "image/jpeg"];
  if (at(0, "GIF8")) return ["img", "image/gif"];
  if (at(0, "RIFF") && at(8, "WEBP")) return ["img", "image/webp"];
  if (at(4, "ftypavif")) return ["img", "image/avif"];
  if (at(0, "%PDF-")) return ["iframe", "application/pdf"];
  if (at(0, "\x1a\x45\xdf\xa3")) return ["video", "video/webm"];
  if (at(4, "ftypM4A")) return ["audio", "audio/mp4"];
  if (["isom", "iso2", "mp41", "mp42", "avc1", "M4V ", "qt  "].some((brand) => at(4, `ftyp${brand}`))) return ["video", "video/mp4"];
  if (at(0, "RIFF") && at(8, "WAVE")) return ["audio", "audio/wav"];
  if (at(0, "OggS")) return ["audio", "audio/ogg"];
  if (at(0, "fLaC")) return ["audio", "audio/flac"];
  if (at(0, "ID3") || (bytes[0] === 0xff && (bytes[1] & 0xe6) === 0xe2)) return ["audio", "audio/mpeg"];
  return null;
}

/** The file as something to look at, or `null`. */
async function look(blob, name) {
  const kind = kindOf(new Uint8Array(await blob.slice(0, 16).arrayBuffer()));
  if (kind) {
    const [tag, type] = kind;
    const src = URL.createObjectURL(new Blob([blob], { type }));
    if (tag === "img") return el("img", { src, alt: name });
    // The viewer has a button that saves the file.
    if (tag === "iframe") return el("iframe", { src: list.download ? src : `${src}#toolbar=0`, title: name });
    if (!list.download) return el(tag, { src, controls: true, controlslist: "nodownload", preload: "metadata", "aria-label": name });
    return el(tag, { src, controls: true, preload: "metadata", "aria-label": name });
  }
  if (blob.size > TEXT_MAX) return null;
  try {
    const text = new TextDecoder("utf-8", { fatal: true }).decode(await blob.arrayBuffer());
    // eslint-disable-next-line no-control-regex
    return !text || /[\x00-\x08\x0e-\x1f]/.test(text) ? null : el("pre", { tabindex: "0" }, text);
  } catch {
    return null;
  }
}

/** The writing over a file that is only to be looked at: a photo of the screen names the link. */
function watermark() {
  const line = say("mark", { id: list.id, day: new Intl.DateTimeFormat(LANGUAGE, { dateStyle: "medium" }).format(new Date()) });
  return el("div", { class: "mark", "aria-hidden": "true" }, ...Array.from({ length: 60 }, () => el("span", {}, line)));
}

async function showFile(file, back) {
  run.over = true;
  const { name, size } = list.files[file];
  const actions = el("div", { class: "row" });
  actions.append(
    ...(list.download ? [button(say("download"), () => saveOne(file, actions), { class: "main" })] : []),
    ...(back ? [button(say("back"), () => history.back())] : []),
    ...(list.app && !back ? [toDrive()] : []),
  );
  const place = el("div", { class: "look" });
  show(heading(last(name)), facts(amount(size), list.ends && !back && say("until", { day: day(list.ends) })), back ? null : message(list.message), back ? null : broken(), actions, place);
  // Who may save the file is not told that he cannot look at it here.
  const unseen = () => (list.download ? [] : [el("p", { class: "facts" }, say("unseen"))]);
  if (size > SHOW_MAX || size === 0) {
    place.append(...unseen());
    return;
  }
  const line = el("p", { class: "facts", role: "status" }, say("opening"));
  place.append(line);
  try {
    const seen = await look(await small(file), last(name));
    place.replaceChildren(...(seen ? [seen, ...(list.watermark ? [watermark()] : [])] : unseen()));
  } catch (error) {
    // The page shows something else by now, for example that the link has ended.
    if (error.message !== "stopped") place.replaceChildren(bad(error.message));
  }
}

// ---- a folder ----

/** What lies in the folder `path` (empty, or with a `/` at its end). */
function inside(path) {
  const folders = new Map();
  const files = [];
  list.files.forEach(({ name, size }, file) => {
    if (!name.startsWith(path)) return;
    const rest = name.slice(path.length);
    const cut = rest.indexOf("/");
    if (cut < 0) files.push({ name: rest, size, file });
    else {
      const folder = folders.get(rest.slice(0, cut)) || { count: 0, size: 0 };
      folder.count += 1;
      folder.size += size;
      folders.set(rest.slice(0, cut), folder);
    }
  });
  const order = new Intl.Collator(LANGUAGE, { numeric: true, sensitivity: "base" });
  return {
    folders: [...folders].map(([name, more]) => ({ name, ...more })).sort((a, b) => order.compare(a.name, b.name)),
    files: files.sort((a, b) => order.compare(a.name, b.name)),
  };
}

const count = (n) => (n === 1 ? say("one") : say("files", { n: new Intl.NumberFormat(LANGUAGE).format(n) }));

/** A link without a file: somebody asks for files, or the last one was removed. */
function showNone() {
  run.over = true;
  show(
    heading(list.title || say("title")),
    message(list.message),
    facts(say(list.takes ? "asked" : "none"), list.ends && say("until", { day: day(list.ends) })),
    broken(),
    list.app ? el("div", { class: "row" }, toDrive(list.takes ? { class: "button main" } : {})) : null,
  );
}

function showFolder(path) {
  run.over = true;
  const { folders, files } = inside(path);
  const under = list.files.map(({ name }, file) => (name.startsWith(path) ? file : -1)).filter((file) => file >= 0);
  const top = path === list.root;
  const folder = last(path.slice(0, -1)) || list.title || say("title");
  const size = under.reduce((sum, file) => sum + list.files[file].size, 0);
  const actions = el("div", { class: "row" });
  actions.append(
    ...(list.download ? [button(say("all"), () => saveAll(under, folder.replace(/[\\/:*?"<>|]/g, "_"), actions), { class: "main" })] : []),
    ...(top ? [] : [button(say("back"), () => history.back())]),
    ...(top && list.app ? [toDrive()] : []),
  );
  const row = (kind, text, right, onclick) => el("li", {}, el("button", { type: "button", onclick }, sign(kind), el("span", { class: "name" }, text), el("span", { class: "size" }, right)));
  show(
    heading((top && list.title) || folder),
    facts(count(under.length), amount(size), top && list.ends && say("until", { day: day(list.ends) })),
    top ? message(list.message) : null,
    top ? broken() : null,
    actions,
    el(
      "ul",
      { class: "files" },
      ...folders.map((one) => row("folder", one.name, count(one.count), () => go({ path: `${path}${one.name}/` }))),
      ...files.map((one) => row("file", one.name, amount(one.size), () => go({ file: list.files[one.file].name }))),
    ),
  );
}

/** Shows a place, so that the Back of the browser leads to the one before. The address stays: the key is in it. */
function go(place) {
  history.pushState(place, "");
  render(place);
}

function render(place) {
  if (!list) return;
  // By its name: a live folder may have another list by now.
  const file = place && place.file !== undefined ? list.files.findIndex(({ name }) => name === place.file) : -1;
  const path = place?.path && list.files.some(({ name }) => name.startsWith(place.path)) ? place.path : list.root;
  if (list.files.length === 0) showNone();
  else if (list.files.length === 1) showFile(0, false);
  else if (file >= 0) showFile(file, true);
  else showFolder(path);
}

// ---- the beginning ----

const wait = () => show(el("p", { class: "note", role: "status" }, say("opening")));

/** Why it does not go on, and what can be done. */
function stopped(word, { again, time, wait } = {}) {
  const known = TEXTS.en[word] ? word : "gone";
  const buttons = [
    ...(known === "app" ? [toDrive({ class: "button main" })] : []),
    ...(again ? [button(say("again"), again, known === "app" ? {} : { class: "main" })] : []),
  ];
  show(heading(say(known, { day: day(time ?? Date.now() / 1000 + (wait ?? 0)) })), buttons.length ? el("div", { class: "row" }, ...buttons) : null);
}

/** The field for the password, with what the sender wrote in front of it. `send` takes what was typed. */
function askPassword(send, wrong, front = {}) {
  const input = el("input", { id: "password", type: "password", autocomplete: "off", required: true, maxlength: "1024" });
  const press = el("button", { type: "submit", class: "main" }, say("open"));
  const form = el("form", { onsubmit: (event) => {
    event.preventDefault();
    press.disabled = true;
    send(input.value);
  } }, el("label", { for: "password" }, say("password")), input, wrong ? el("p", { class: "bad", role: "alert" }, wrong) : null, el("div", { class: "row" }, press));
  show(heading(front.title || say("title")), message(front.message), front.named ? el("p", { class: "note seen" }, say("named")) : null, form);
  input.focus();
}

/** Shows an opened list. */
function opened(now) {
  list = { download: true, ...now };
  kept = { file: -1, blob: null };
  // Where everything lies in one folder, the page begins there.
  const [first] = list.files;
  const cut = first ? first.name.indexOf("/") : -1;
  const root = cut < 0 ? "" : first.name.slice(0, cut + 1);
  list.root = list.files.every(({ name }) => name.startsWith(root)) ? root : "";
  render(history.state);
}

const offline = (word) => (word === "offline" ? { again: () => begin() } : {});

/** Opens the list of a bucket. */
async function open(password) {
  try {
    opened(await call("open", { password }));
  } catch (error) {
    if (error.message === "password") askPassword(open, say("wrong"));
    else if (error.message === "memory") askPassword(open, say("memory"));
    else stopped(error.message, offline(error.message));
  }
}

// ---- a link of a storage ----

/** The number of this browser for this link, so that the link can count devices. Another link gets another one. */
function device() {
  const name = `azlin.device.${location.pathname}`;
  const drawn = crypto.getRandomValues(new Uint8Array(16));
  try {
    const written = localStorage.getItem(name);
    if (/^[0-9a-f]{32}$/.test(written ?? "")) return Uint8Array.from(written.match(/../g), (pair) => parseInt(pair, 16));
    localStorage.setItem(name, [...drawn].map((byte) => byte.toString(16).padStart(2, "0")).join(""));
  } catch {
    // This browser keeps nothing for a page: it counts as a new device each time.
  }
  return drawn;
}

/** The visit has something new without a question: a file in a live folder, or the end of the link. */
async function fresh() {
  news = saving > 0;
  if (news) return;
  try {
    await display(await call("fresh"));
  } catch (error) {
    stopped(error.message, offline(error.message));
  }
}

/** Does what the person wants, and shows what comes of it. */
async function act(what, data) {
  wait();
  try {
    await display(await call("act", { what, data }), what);
  } catch (error) {
    if (error.message === "memory") askPassword((password) => act("password", password), say("memory"));
    else stopped(error.message, offline(error.message));
  }
}

/** Shows what worker.js says. `after` is what the person did before. */
async function display(now, after) {
  const typed = (password) => act("password", password);
  if (now.show !== "files") {
    run.over = true;
    list = null;
  }
  switch (now.show) {
    case "front":
      if (now.app) stopped("app");
      else if (now.password) askPassword(typed, null, now);
      else show(heading(now.title || say("title")), message(now.message), now.named ? el("p", { class: "note seen" }, say("named")) : null, el("div", { class: "row" }, button(say("open"), () => act("open"), { class: "main" })));
      break;
    case "password": {
      const left = now.left === null ? say("wrong") : say(now.left === 1 ? "left1" : "left", { n: now.left });
      askPassword(typed, after === "password" ? left : null);
      break;
    }
    case "named":
      show(heading(say("named")), el("div", { class: "row" }, button(say("open"), () => act("agree"), { class: "main" })));
      break;
    case "device":
      await act("device", device());
      break;
    case "files":
      opened(now);
      break;
    default:
      stopped(now.why, { ...now, again: now.again ? () => act("again") : null });
  }
}

async function begin() {
  run.over = true;
  list = null;
  news = false;
  kept = { file: -1, blob: null };
  wait();
  if (worker) worker.terminate();
  waiting.clear();
  try {
    // Shown inside a page of somebody else, who could lay something over it.
    if (window.top !== window) throw new Error("gone");
    // Whoever wants files has made `/r/<id>`, and the app puts them there.
    if (/\/r\/[^/]+$/.test(location.pathname)) throw new Error("app");
    if (typeof WebAssembly !== "object" || typeof BigUint64Array !== "function") throw new Error("old");
    start();
    if (/\/l\/[^/]+$/.test(location.pathname)) {
      await display(await call("visit", { visit: location.href }));
      return;
    }
    const { password } = await call("link", { fragment: location.hash.slice(1) });
    if (password) askPassword(open);
    else await open();
  } catch (error) {
    stopped(error.message, offline(error.message));
  }
}

document.documentElement.lang = LANGUAGE;
document.title = say("title");
addEventListener("popstate", ({ state }) => render(state));
// Another link in the same tab.
addEventListener("hashchange", () => begin());
begin();
