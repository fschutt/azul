// The page behind a link in a real browser that knows nothing but the link.
//
//   node run.mjs SITE DATA chrome|firefox BROWSER OUT LINKS
//
// SITE is what build.sh made. DATA is what the example `links` made for the address http://127.0.0.1:48731 (its bucket, the links, the
// digests of the files), and LINKS is the program of that example. Two servers stand in for the web server and for the bucket: the
// bucket hands out sealed objects to signed addresses only, knows ranges, and writes down every request. The web server passes the
// questions of a storage on to LINKS. OUT gets pictures and the zip file. Exit code 0 when everything was right.
import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { createHash } from "node:crypto";
import fs from "node:fs";
import http from "node:http";
import path from "node:path";
import { createInterface } from "node:readline";
import { start } from "../../php-client/web/test/driver.mjs";

const [site, data, kind, program, out, answers] = process.argv.slice(2);
const BUCKET = 48731;
const PASSWORD = "apfel baum";
const read = (name) => JSON.parse(fs.readFileSync(path.join(data, name), "utf8"));
const links = read("links.json");
const digests = read("files.json");
fs.mkdirSync(out, { recursive: true });

const texts = new Function(`${/const TEXTS = \{[\s\S]*?\n\};/.exec(fs.readFileSync(path.join(site, "page.js"), "utf8"))[0]} return TEXTS;`)();
/** The texts in the language that the page chose: it is the one of the browser. */
let say = texts.en;

// ---- the web server ----

const asked = [];
const note = (where, request) => asked.push(`${where} ${request.method} ${request.url} ${JSON.stringify(request.headers)}`);
/** What the bucket does wrong for the objects whose key has this in it. */
const faults = new Map();

const TYPES = { ".html": "text/html; charset=utf-8", ".css": "text/css", ".js": "text/javascript", ".wasm": "application/wasm" };
const rules = JSON.parse(fs.readFileSync(path.join(site, "azproxy.json"), "utf8")).headers[0].set;
/** Added to the worker, for one visit: the module stops in the middle of the first file. */
let trap = "";
const web = http.createServer((request, reply) => {
  note("web", request);
  // What azproxy.json says about the links of a storage.
  const name = request.url === "/" ? "index.html" : /^\/[lr]\/[^/]+$/.test(request.url) ? "link.html" : request.url.slice(1);
  const file = path.join(site, path.basename(name));
  if (!fs.existsSync(file)) return reply.writeHead(404).end();
  // The stand-ins have no certificate: this is the one thing the test loosens.
  const { port } = web.address();
  const loose = (text) => text.replace("wss://open.azlin.io https://*.azlin.io", `ws://127.0.0.1:${port} http://127.0.0.1:${BUCKET}`);
  const headers = { ...rules, "Content-Security-Policy": loose(rules["Content-Security-Policy"]) };
  let body = fs.readFileSync(file);
  if (name === "worker.js") body = `${body}${trap}`;
  if (name.endsWith(".html")) body = loose(String(body));
  reply.writeHead(200, { ...headers, "Content-Type": TYPES[path.extname(file)] || "application/octet-stream" });
  return reply.end(body);
});
await new Promise((done) => web.listen(0, "127.0.0.1", done));
const page = `http://127.0.0.1:${web.address().port}/`;

// ---- the storage, behind the web server ----

const storage = spawn(answers, ["answer"], { stdio: ["pipe", "pipe", "inherit"] });
const waiting = [];
createInterface({ input: storage.stdout }).on("line", (line) => waiting.shift().done(JSON.parse(line)));
storage.on("exit", (code) => {
  for (const { fail } of waiting.splice(0)) fail(new Error(`the storage stopped with ${code}`));
});
/** Says a line to LINKS and gives its answer. It answers in the order of the lines. */
const tell = (line) =>
  new Promise((done, fail) => {
    waiting.push({ done, fail });
    storage.stdin.write(`${JSON.stringify(line)}\n`);
  });

/** The sockets that are open, and every message that went through them. */
const sockets = new Set();
const passed = [];
/** Whether this web server knows a way to the storage. */
let way = true;
let connections = 0;

/** The first whole frame of a WebSocket in `bytes`, or `null`. */
function unwrap(bytes) {
  if (bytes.length < 2) return null;
  let [at, length] = [2, bytes[1] & 127];
  if (length === 126) {
    if (bytes.length < 4) return null;
    [at, length] = [4, bytes.readUInt16BE(2)];
  } else if (length === 127) {
    if (bytes.length < 10) return null;
    [at, length] = [10, Number(bytes.readBigUInt64BE(2))];
  }
  const end = at + 4 + length;
  if (bytes.length < end) return null;
  const mask = bytes.subarray(at, at + 4);
  return { kind: bytes[0] & 15, last: bytes[0] >= 128, end, body: Buffer.from(bytes.subarray(at + 4, end).map((byte, n) => byte ^ mask[n & 3])) };
}

function wrap(kind, body) {
  const head = Buffer.alloc(body.length < 126 ? 2 : body.length < 65536 ? 4 : 10);
  head[0] = 128 | kind;
  head[1] = body.length < 126 ? body.length : body.length < 65536 ? 126 : 127;
  if (head.length === 4) head.writeUInt16BE(body.length, 2);
  if (head.length === 10) head.writeBigUInt64BE(BigInt(body.length), 2);
  return Buffer.concat([head, body]);
}

web.on("upgrade", (request, socket) => {
  note("web", request);
  if (!way || request.url !== "/_azl/storage" || request.headers["sec-websocket-protocol"] !== "azlin1") return socket.destroy();
  const accept = createHash("sha1").update(`${request.headers["sec-websocket-key"]}258EAFA5-E914-47DA-95CA-C5AB0DC85B11`).digest("base64");
  socket.write(`HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: ${accept}\r\nSec-WebSocket-Protocol: azlin1\r\n\r\n`);
  connections += 1;
  const connection = connections;
  sockets.add(socket);
  socket.on("close", () => sockets.delete(socket));
  socket.on("error", () => {});
  /** The number stays as it is, and the frame goes to the storage. */
  const pass = async (message) => {
    const { answer } = await tell({ connection, frame: message.subarray(4).toString("hex") });
    const back = Buffer.from(answer, "hex");
    passed.push(message, back);
    if (!socket.destroyed) socket.write(wrap(2, Buffer.concat([message.subarray(0, 4), back])));
  };
  let held = Buffer.alloc(0);
  let parts = [];
  return socket.on("data", (bytes) => {
    held = Buffer.concat([held, bytes]);
    for (let frame = unwrap(held); frame; frame = unwrap(held)) {
      held = held.subarray(frame.end);
      if (frame.kind === 8) return socket.end(wrap(8, frame.body));
      if (frame.kind === 9) socket.write(wrap(10, frame.body));
      if (frame.kind > 2) continue;
      parts.push(frame.body);
      if (!frame.last) continue;
      pass(Buffer.concat(parts)).catch(() => socket.destroy());
      parts = [];
    }
    return undefined;
  });
});

// ---- the bucket ----

const bucket = http.createServer((request, reply) => {
  note("bucket", request);
  const url = new URL(request.url, "http://x");
  const key = decodeURIComponent(url.pathname.slice(1));
  const cors = { "Access-Control-Allow-Origin": page.slice(0, -1) };
  const fault = [...faults].find(([part]) => key.includes(part))?.[1] || {};
  if (fault.times !== undefined && fault.times-- > 0) return reply.writeHead(503, cors).end("<Error><Code>SlowDown</Code></Error>");
  const file = path.join(data, "bucket", key);
  if (url.searchParams.get("X-Amz-Signature") !== "f00d" || fault.expired) return reply.writeHead(403, cors).end("<Error><Code>AccessDenied</Code></Error>");
  if (!path.resolve(file).startsWith(path.resolve(data)) || !fs.existsSync(file)) return reply.writeHead(404, cors).end("<Error><Code>NoSuchKey</Code></Error>");
  let bytes = fs.readFileSync(file);
  if (fault.flip !== undefined) bytes[fault.flip < 0 ? bytes.length + fault.flip : fault.flip] ^= 1;
  const range = !fault.whole && /^bytes=(\d+)-(\d+)$/.exec(request.headers.range || "");
  if (fault.endless) {
    reply.writeHead(206, cors);
    const more = () => {
      while (!reply.destroyed && reply.write(Buffer.alloc(1 << 20)));
    };
    reply.on("drain", more);
    return more();
  }
  if (!range) return reply.writeHead(200, { ...cors, "Content-Length": bytes.length }).end(bytes);
  const [from, to] = [Number(range[1]), Math.min(Number(range[2]), bytes.length - 1)];
  const size = bytes.length;
  bytes = bytes.subarray(from, fault.short ? from + Math.floor((to - from) / 2) : to + 1);
  return reply.writeHead(206, { ...cors, "Content-Length": bytes.length, "Content-Range": `bytes ${from}-${to}/${size}` }).end(bytes);
});
await new Promise((done) => bucket.listen(BUCKET, "127.0.0.1", done));

// ---- the browser ----

const browser = await start(kind, program, path.join(out, `profile-${kind}-${process.pid}`));
let bad = 0;
const pause = (ms) => new Promise((done) => setTimeout(done, ms));
const HOOK = `(() => {
  if (window.saved) return 1;
  window.saved = [];
  const blobs = new Map(), make = URL.createObjectURL;
  URL.createObjectURL = (blob) => { const url = make.call(URL, blob); blobs.set(url, blob); return url; };
  window.typeOf = (url) => blobs.get(url)?.type;
  HTMLAnchorElement.prototype.click = function () { window.saved.push({ name: this.download, blob: blobs.get(this.href) }); };
  return 1;
})()`;
const SHA = `(async (blob) => [...new Uint8Array(await crypto.subtle.digest("SHA-256", await blob.arrayBuffer()))].map((b) => b.toString(16).padStart(2, "0")).join(""))`;

/** Opens a link in a new tab, runs `work` with it and closes it. */
async function visit(what, fragment, work) {
  const tab = await browser.tab();
  const run = (code) => browser.run(tab, code);
  const until = async (code, ms = 60000) => {
    const end = Date.now() + ms;
    for (;;) {
      const found = await run(code);
      if (found) return found;
      if (Date.now() > end) throw new Error(`never: ${code}; the page says: ${await run("document.body.innerText")}`);
      await pause(50);
    }
  };
  const press = (text) => until(`(() => { const b = [...document.querySelectorAll("button")].find((b) => (b.querySelector(".name") || b).textContent === ${JSON.stringify(text)} && !b.disabled); if (!b) return false; b.click(); return true; })()`);
  const head = (text) => until(`document.querySelector("h1")?.textContent === ${JSON.stringify(text)}`);
  const body = () => run("document.body.innerText");
  const saved = (n) => until(`window.saved.length >= ${n} && { name: window.saved[${n - 1}].name, size: window.saved[${n - 1}].blob.size }`, 180000);
  const begun = Date.now();
  try {
    await browser.go(tab, page + fragment);
    await run(HOOK);
    say = texts[await until("document.documentElement.lang === 'en' && document.title === 'Shared files' ? 'en' : document.title === 'Geteilte Dateien' && 'de'")];
    await work({ tab, run, until, press, head, body, saved });
    console.log(JSON.stringify({ browser: kind, right: true, what, ms: Date.now() - begun }));
  } catch (error) {
    bad += 1;
    console.log(JSON.stringify({ browser: kind, right: false, what, why: String(error.message).slice(0, 900) }));
  } finally {
    await browser.close(tab);
  }
}

async function picture(tab, name, width) {
  let image;
  if (kind === "chrome") {
    const more = { sessionId: tab.sessionId };
    await browser.wire.send("Emulation.setDeviceMetricsOverride", { width, height: 800, deviceScaleFactor: 1, mobile: width < 600 }, more);
    await pause(300);
    image = (await browser.wire.send("Page.captureScreenshot", { format: "png" }, more)).data;
  } else {
    await browser.wire.send("browsingContext.setViewport", { context: tab.context, viewport: { width, height: 800 } });
    await pause(300);
    image = (await browser.wire.send("browsingContext.captureScreenshot", { context: tab.context })).data;
  }
  fs.writeFileSync(path.join(out, `${kind}-${name}.png`), Buffer.from(image, "base64"));
}

const change = (text, at) => text.slice(0, at) + (text[at] === "0" ? "1" : "0") + text.slice(at + 1);
const listKey = (link) => decodeURIComponent(/m=([^&]*)/.exec(link)[1]).split("/").pop().split("?")[0];
const digest = (n) => `${SHA}(window.saved[${n - 1}].blob)`;

await visit("a file opens, is shown and is saved as it was", links.file, async ({ run, until, press, head, saved, tab }) => {
  await head("letter.txt");
  assert.equal(await until(`document.querySelector(".look pre")?.textContent`), "Grüße aus Köln\n");
  assert.match(await run(`document.querySelector(".facts").textContent`), /^18 B · (Until|Bis) /);
  await press(say.download);
  assert.equal((await saved(1)).name, "letter.txt");
  assert.equal(await run(digest(1)), digests["one/letter.txt"]);
  assert.equal(await run("document.title"), say.title);
  assert.equal(await run(`localStorage.length + sessionStorage.length + document.cookie.length`), 0);
  await picture(tab, "file", 1000);
});

await visit("a link with a password opens with it only", links.password, async ({ run, until, press, head, tab }) => {
  await head(say.title);
  await picture(tab, "password", 390);
  const type = (text) => run(`(() => { const i = document.getElementById("password"); i.value = ${JSON.stringify(text)}; return 1; })()`);
  await type("birne baum");
  await press(say.open);
  await until(`document.querySelector(".bad")?.textContent === ${JSON.stringify(say.wrong)}`);
  await type(PASSWORD);
  await press(say.open);
  await head("letter.txt");
  assert.equal(await until(`document.querySelector(".look pre")?.textContent`), "Grüße aus Köln\n");
});

trap = `\n{ const { next } = calls; let n = 0; calls.next = (more) => { if (n++) return next(more); throw new WebAssembly.RuntimeError("planted"); }; }`;
await visit("a file that stops the module does not lock the others, also behind a password", links.password, async ({ run, until, press, head, saved }) => {
  await head(say.title);
  await run(`(() => { const i = document.getElementById("password"); i.value = ${JSON.stringify(PASSWORD)}; return 1; })()`);
  await press(say.open);
  await until(`document.querySelector("h1")?.textContent === "letter.txt"`);
  await until(`document.body.innerText.includes(${JSON.stringify(say.damaged)})`);
  await press(say.download);
  assert.deepEqual(await saved(1), { name: "letter.txt", size: 18 });
});
trap = "";

await visit("a folder is a list, and nothing in it runs", links.folder, async ({ run, until, press, head, tab, body }) => {
  await head("folder");
  const names = () => run(`[...document.querySelectorAll(".files .name")].map((n) => n.textContent)`);
  assert.deepEqual(await names(), ["deep", "odd.png", "page.html", "paper.pdf", "picture.svg", "red.png"]);
  await picture(tab, "folder", 1000);
  await picture(tab, "folder-phone", 360);
  assert.equal(await run("document.documentElement.scrollWidth <= innerWidth"), true, "nothing sticks out on a phone");
  await press("red.png");
  assert.equal(await until(`document.querySelector(".look img")?.naturalWidth`), 1);
  await press(say.back);
  await head("folder");
  await press("paper.pdf");
  assert.equal(await until(`window.typeOf(document.querySelector(".look iframe")?.src)`), "application/pdf");
  // One red page. Firefox draws it; a headless Chromium leaves its viewer dark in every picture, with and without the policy.
  await pause(1500);
  await picture(tab, "paper", 1000);
  await press(say.back);
  for (const name of ["page.html", "picture.svg", "odd.png"]) {
    await press(name);
    assert.match(await until(`document.querySelector(".look pre")?.textContent`), /<script>/, name);
    await press(say.back);
    await head("folder");
  }
  await press("deep");
  await head("deep");
  assert.deepEqual(await names(), ["9.txt", "10 äöü.txt", "big.bin", "empty", "lines.txt"], "numbers in the order of numbers");
  await run("history.back()");
  await head("folder");
  assert.equal(await run("document.title"), say.title);
  assert.match(await body(), /10 (files|Dateien) · 12 MB/);
});

// A drive stores these in another form: they were "damaged" in every browser while the decoder of photos wanted a clock.
await visit("photos and documents come out as they were", links.photos, async ({ run, until, press, head, saved, tab }) => {
  await head("photos");
  let n = 0;
  for (const [name, seen] of [
    ["photo.jpg", "img"], ["progressive.jpg", "img"], ["large.jpg", "img"], ["report.pdf", "iframe"], ["letter.docx", null], ["picture.png", "img"], ["data.gz", null],
  ]) {
    await press(name);
    await head(name);
    if (seen === "img") assert.ok((await until(`document.querySelector(".look img")?.naturalWidth`)) > 8, name);
    if (seen === "iframe") assert.equal(await until(`window.typeOf(document.querySelector(".look iframe")?.src)`), "application/pdf");
    if (name === "photo.jpg" || name === "report.pdf") {
      await pause(1500);
      await picture(tab, name.replace(/\..*/, ""), 1000);
    }
    await press(say.download);
    n += 1;
    assert.equal((await saved(n)).name, name);
    assert.equal(await run(digest(n)), digests[`photos/${name}`], name);
    await press(say.back);
    await head("photos");
  }
});

await visit("a large file and a whole folder are saved", links.folder, async ({ run, press, head, saved, tab }) => {
  await head("folder");
  await press("deep");
  await press("big.bin");
  await head("big.bin");
  await press(say.download);
  assert.deepEqual(await saved(1), { name: "big.bin", size: 11_000_000 });
  assert.equal(await run(digest(1)), digests["folder/deep/big.bin"]);
  await run("history.go(-2)");
  await head("folder");
  await press(say.all);
  assert.equal((await saved(2)).name, "folder.zip");
  const text = await run(`new Promise((done) => { const r = new FileReader(); r.onload = () => done(r.result.split(",")[1]); r.readAsDataURL(window.saved[1].blob); })`);
  const zip = path.join(out, `${kind}.zip`);
  fs.writeFileSync(zip, Buffer.from(text, "base64"));
  const check = "import hashlib,json,sys,zipfile; z=zipfile.ZipFile(sys.argv[1]); assert z.testzip() is None; print(json.dumps({i.filename: hashlib.sha256(z.read(i)).hexdigest() for i in z.infolist()}))";
  const found = JSON.parse(execFileSync("python3", ["-I", "-c", check, zip], { maxBuffer: 1e8 }));
  assert.deepEqual(found, Object.fromEntries(Object.entries(digests).filter(([name]) => name.startsWith("folder/"))));
});

await visit("a folder with 3,000 files", links.many, async ({ run, press, head, saved, body }) => {
  await head("many");
  assert.match(await body(), /3[,.]000 (files|Dateien)/);
  await press("29");
  await head("29");
  assert.equal(await run(`document.querySelectorAll(".files li").length`), 100);
  await press("2999.txt");
  await head("2999.txt");
  await press(say.download);
  assert.equal((await saved(1)).size, 9);
});

// Whatever is wrong with a link, the page says the same: a stranger who tries hears nothing.
const wrong = {
  "a link that was stopped": links.stopped,
  "a link with another key": change(links.file, links.file.indexOf("&k=") + 10),
  "a link to another list": change(links.file, links.file.indexOf(listKey(links.file)) + 3),
  "a link to an address that is none": links.file.replace(/m=[^&]*/, "m=javascript%3Aalert(1)"),
};
for (const [what, link] of Object.entries(wrong)) await visit(what, link, ({ head }) => head(say.gone));
for (const [what, fault] of [["a link that is over", { expired: true }], ["a list with a changed byte", { flip: 90 }]]) {
  faults.set(listKey(links.file), fault);
  await visit(what, links.file, ({ head }) => head(say.gone));
  faults.clear();
}
for (const link of ["", links.file.split("&k=")[0], links.file.replace(/m=[^&]*&/, "")]) {
  await visit("a link that was cut", link, ({ head }) => head(say.incomplete));
}

// The bucket is slow, knows no ranges, or hands out something else.
const objects = (await import("node:fs")).readdirSync(path.join(data, "bucket"), { recursive: true }).map(String).filter((name) => !name.includes(".azlin") && fs.statSync(path.join(data, "bucket", name)).isFile());
const bigKey = path.basename(objects.sort((a, b) => fs.statSync(path.join(data, "bucket", b)).size - fs.statSync(path.join(data, "bucket", a)).size)[0]);
for (const [what, fault, good] of [
  ["a bucket that is busy at first", { times: 2 }, true],
  ["a bucket without ranges", { whole: true }, true],
  ["a file with a changed byte at its end", { flip: -9 }, false],
  ["a file with a changed byte in its middle", { flip: 9_000_000 }, false],
  ["a bucket that hands out half", { short: true }, false],
  ["a bucket that never stops", { endless: true }, false],
]) {
  faults.set(bigKey, fault);
  await visit(what, links.damaged, async ({ run, until, press, head, saved }) => {
    await head("big.bin");
    if (good) {
      await press(say.download);
      await saved(1);
      assert.equal(await run(digest(1)), digests["folder/deep/big.bin"]);
    } else {
      await until(`document.querySelector(".look .bad")?.textContent === ${JSON.stringify(say.damaged)}`);
      await press(say.download);
      await until(`document.querySelector(".row .bad")?.textContent === ${JSON.stringify(say.damaged)}`);
      assert.equal(await run("window.saved.length"), 0, "nothing is saved of it");
    }
  });
  faults.clear();
}

// ---- links of a storage ----

/** Opens the link of the example `links` with this name. The tools of `visit`, and `link` and `drive`: the same link in the app. */
async function guest(what, name, work) {
  const { link, big } = await tell({ begin: name, base: page.slice(0, -1) });
  const rest = link.slice(page.length);
  await visit(what, rest, async (tools) => {
    const { run, until, press, head } = tools;
    const type = (text) => until(`(() => { const i = document.getElementById("password"); if (!i) return false; i.value = ${JSON.stringify(text)}; return true; })()`);
    const names = () => until(`(() => { const all = [...document.querySelectorAll(".files .name")]; return all.length > 0 && all.map((n) => n.textContent); })()`);
    /** Opens the link without a password. */
    const opened = async () => {
      await head("Offer");
      await press(say.open);
      return names();
    };
    const drive = () => run(`document.querySelector("a.button")?.getAttribute("href") === ${JSON.stringify(`azlin://drive/${rest}`)}`);
    await work({ ...tools, type, names, opened, drive, big });
  });
}
const text = `document.querySelector(".look pre")?.textContent`;
const LETTER = "Grüße aus Köln\n";

await guest("a folder of a storage", "folder", async ({ run, until, press, head, body, saved, opened, big, tab }) => {
  await head("Offer");
  assert.match(await body(), /Hello Ben/);
  assert.equal(await run(`document.querySelectorAll(".files").length`), 0, "it opens when somebody presses the button");
  await picture(tab, "front", 390);
  assert.deepEqual(await opened(), ["deep", "letter.txt", "red.png"]);
  await picture(tab, "storage", 1000);
  assert.equal(await run("localStorage.length + sessionStorage.length + document.cookie.length"), 0);
  await press("red.png");
  assert.equal(await until(`document.querySelector(".look img")?.naturalWidth`), 1);
  await press(say.back);
  await press("deep");
  await press("big.bin");
  await head("big.bin");
  await press(say.download);
  assert.deepEqual(await saved(1), { name: "big.bin", size: 3_000_000 });
  assert.equal(await run(digest(1)), big);
});

await guest("a password of a storage counts the tries", "password", async ({ until, press, head, type, names }) => {
  await head(say.title);
  await type("birne baum");
  await press(say.open);
  await until(`document.querySelector(".bad")?.textContent === ${JSON.stringify(say.left.replace("{n}", "4"))}`);
  await type(PASSWORD);
  await press(say.open);
  await names();
  // The computer slept, and the storage lets nobody in with what he had. The password is not asked for again.
  await tell({ does: "sleep" });
  await press("letter.txt");
  assert.equal(await until(text), LETTER);
});

trap = `\n{ const { next } = calls; let n = 0; calls.next = (more) => { if (n++) return next(more); throw new WebAssembly.RuntimeError("planted"); }; }`;
await guest("a file that stops the module does not end the visit", "password", async ({ until, press, head, saved, type, names }) => {
  await head(say.title);
  await type(PASSWORD);
  await press(say.open);
  await names();
  await press("letter.txt");
  await until(`document.body.innerText.includes(${JSON.stringify(say.damaged)})`);
  await press(say.download);
  assert.deepEqual(await saved(1), { name: "letter.txt", size: 18 });
});
trap = "";

await guest("the connection breaks", "folder", async ({ until, press, opened }) => {
  await opened();
  for (const socket of sockets) socket.destroy();
  await press("letter.txt");
  assert.equal(await until(text), LETTER);
});

await guest("a folder that got other files", "folder", async ({ until, press, opened }) => {
  await opened();
  await tell({ does: "newer" });
  // The storage says so when something is read, and the page shows the folder as it is now.
  await press("letter.txt");
  await until(`[...document.querySelectorAll(".files .name")].map((n) => n.textContent).join() === "new.txt,newer.txt"`);
  await press("new.txt");
  assert.equal(await until(text), "new");
});

await guest("a link that ends while it is open", "folder", async ({ press, head, opened }) => {
  await opened();
  await tell({ does: "end" });
  await press("letter.txt");
  await head(say.ended);
});

await guest("a link that counts devices", "devices", async ({ run, opened }) => {
  await opened();
  assert.deepEqual(await run("Object.keys(localStorage)"), ["azlin.device./l/abcdefghijkl"]);
  assert.match(await run("Object.values(localStorage)[0]"), /^[0-9a-f]{32}$/);
  await run("(localStorage.clear(), 1)");
});

await guest("a file to look at only", "look", async ({ run, until, press, head, tab }) => {
  await head("Offer");
  await press(say.open);
  await head("red.png");
  assert.equal(await until(`document.querySelector(".look img")?.naturalWidth`), 1);
  assert.match(await run(`document.querySelector(".mark span").textContent`), /abcdefghijkl/);
  assert.equal(await run(`document.querySelectorAll("button").length`), 0, "no button saves it");
  await picture(tab, "look", 390);
});

await guest("who opens it is told that he is seen", "named", async ({ until, opened }) => {
  await until(`document.querySelector(".seen")?.textContent === ${JSON.stringify(say.named)}`);
  await opened();
});

await guest("a link that takes files leads to the app", "takes files", async ({ opened, drive }) => {
  await opened();
  assert.ok(await drive());
});

await guest("a link for the apps", "app", async ({ head, drive }) => {
  await head(say.app);
  assert.ok(await drive());
});

await guest("a link that names its storage opens where the web server asks that storage", "elsewhere", async ({ run, until, press, opened }) => {
  assert.ok(await run(`location.hash.includes("&at=")`));
  assert.deepEqual(await opened(), ["deep", "letter.txt", "red.png"]);
  await press("letter.txt");
  assert.equal(await until(text), LETTER);
});

await guest("a link of another storage leads to the app, which can go there", "elsewhere only", async ({ head, drive }) => {
  await head(say.app);
  assert.ok(await drive());
});

await guest("a link that has ended", "ended", ({ head }) => head(say.ended));
for (const whose of ["tries", "tries_of_all"]) {
  await guest(`too many wrong passwords: ${whose}`, whose, async ({ run, press, head, type }) => {
    await head(say.title);
    await type(PASSWORD);
    await press(say.open);
    await head(await run(`say(${JSON.stringify(whose)}, { day: day(1800000000) })`));
  });
}

way = false;
await guest("a host without a way to the storage leads to the app", "folder", async ({ head, drive }) => {
  await head(say.app);
  assert.ok(await drive());
});
way = true;
await visit("a request for files leads to the app", "r/abcdefghijkl#x", ({ head }) => head(say.app));

await browser.quit();
storage.stdin.end();
web.close();
bucket.close();

// ---- what the servers learned ----

const check = (what, good) => {
  if (!good) bad += 1;
  console.log(JSON.stringify({ browser: kind, right: Boolean(good), what }));
};
const again = asked.filter((line) => line.includes(bigKey)).length;
check(`a bucket without ranges sends a file once for each time it is read (${again} requests)`, again < 60);
const keys = Object.values(links).map((link) => /k=([0-9a-f]{64})/.exec(link)[1]);
const log = asked.join("\n");
fs.writeFileSync(path.join(out, `${kind}-requests.txt`), log);
check(`no key and no password in ${asked.length} requests`, asked.length > 50 && !keys.some((key) => log.includes(key)) && !/apfel|birne|&k=|#/.test(log));
const through = Buffer.concat(passed);
const secrets = [Buffer.alloc(32, 7), PASSWORD, "Offer", "Hello Ben", "letter.txt", LETTER];
check(`the web server passed on ${passed.length} messages and could read none`, passed.length > 50 && !secrets.some((secret) => through.includes(secret)));
check("no request has a referrer, a cookie or a sign-in", !/"referer"|"cookie"|"authorization"/i.test(log));
check("no script of a shared file ran: it would have asked the bucket", !log.includes("/ran"));
check("the web server was asked for the files of the page only", asked.filter((line) => line.startsWith("web")).every((line) => /^web GET \/(index\.html|page\.(css|js)|worker\.js|link_page\.wasm|favicon\.ico|[lr]\/abcdefghijkl|_azl\/storage)? /.test(line)));

const shape = (language) => Object.entries(texts[language]).map(([key, text]) => `${key}:${(text.match(/\{\w+\}/g) || []).sort()}`).sort().join();
check("both languages have the same texts", shape("en") === shape("de"));
console.log(`${bad === 0 ? "VERDICT ok" : "VERDICT red"} ${kind} ${bad} wrong`);
process.exit(bad === 0 ? 0 : 1);
