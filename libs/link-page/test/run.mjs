// The page behind a link in a real browser that knows nothing but the link.
//
//   node run.mjs SITE DATA chrome|firefox BROWSER OUT
//
// SITE is what build.sh made. DATA is what the example `links` made for the address http://127.0.0.1:48731 (its bucket, the links, the
// digests of the files). Two servers stand in for the web server and for the bucket: the bucket hands out sealed objects to signed
// addresses only, knows ranges, and writes down every request. OUT gets pictures and the zip file. Exit code 0 when everything was right.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { createHmac } from "node:crypto";
import fs from "node:fs";
import http from "node:http";
import path from "node:path";
import { start } from "../../php-client/web/test/driver.mjs";

const [site, data, kind, program, out] = process.argv.slice(2);
const BUCKET = 48731;
const PASSWORD = "apfel baum";
const read = (name) => JSON.parse(fs.readFileSync(path.join(data, name), "utf8"));
const links = read("links.json");
const digests = read("files.json");
fs.mkdirSync(out, { recursive: true });

const texts = new Function(`${/const TEXTS = \{[\s\S]*?\n\};/.exec(fs.readFileSync(path.join(site, "page.js"), "utf8"))[0]} return TEXTS;`)();
/** The texts in the language that the page chose: it is the one of the browser. */
let say = texts.en;

// ---- the two servers ----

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
  const name = request.url === "/" ? "index.html" : request.url.slice(1);
  const file = path.join(site, path.basename(name));
  if (!fs.existsSync(file)) return reply.writeHead(404).end();
  // The stand-in for the bucket has no certificate: this is the one thing the test loosens.
  const headers = { ...rules, "Content-Security-Policy": rules["Content-Security-Policy"].replace("connect-src 'self' https://*.azlin.io", `connect-src 'self' http://127.0.0.1:${BUCKET}`) };
  let body = fs.readFileSync(file);
  if (name === "worker.js") body = `${body}${trap}`;
  if (name === "index.html") body = String(body).replace("connect-src 'self' https://*.azlin.io", `connect-src 'self' http://127.0.0.1:${BUCKET}`);
  reply.writeHead(200, { ...headers, "Content-Type": TYPES[path.extname(file)] || "application/octet-stream" });
  return reply.end(body);
});
await new Promise((done) => web.listen(0, "127.0.0.1", done));
const page = `http://127.0.0.1:${web.address().port}/`;

/** Stands in for the token server: a ticket is the id of the list, and the passes are those of the example `links`. `token.secs` is how
 * long its addresses work, as it says, and `token.mark` is in those that work now. */
const token = { secs: 900, asked: 0, over: false, mark: "a1" };
async function tickets(request, reply, [, ticket, more]) {
  const cors = { "Access-Control-Allow-Origin": "*" };
  const gone = () => reply.writeHead(404, cors).end('{"error":"no_such_link"}');
  const signed = (key) => `http://127.0.0.1:${BUCKET}/${key}?X-Amz-Signature=${token.mark}`;
  const list = `.azlin/shares/${ticket}.azs`;
  if (token.over || !/^[0-9a-f]{32}$/.test(ticket) || !fs.existsSync(path.join(data, "bucket", list))) return gone();
  if (!more) return request.method === "GET" ? reply.writeHead(200, cors).end(JSON.stringify({ list: signed(list), secs: token.secs })) : gone();
  // Anything else than plain text would be asked for first (OPTIONS), and the real server answers no such question.
  if (request.method !== "POST" || !request.headers["content-type"].startsWith("text/plain")) return gone();
  let body = "";
  for await (const part of request) body += part;
  const { objects } = JSON.parse(body);
  const pass = (key) => createHmac("sha256", Buffer.alloc(32, 7)).update(key).digest().subarray(0, 16).toString("base64url");
  if (objects.length > 500 || !objects.every(([key, given]) => given === pass(key))) return gone();
  token.asked += 1;
  return reply.writeHead(200, cors).end(JSON.stringify({ addresses: objects.map(([key]) => signed(key)), secs: token.secs }));
}

const bucket = http.createServer((request, reply) => {
  note("bucket", request);
  const url = new URL(request.url, "http://x");
  const ticket = /^\/l\/([^/]*)(\/objects)?$/.exec(url.pathname);
  if (ticket) return tickets(request, reply, ticket);
  const key = decodeURIComponent(url.pathname.slice(1));
  const cors = { "Access-Control-Allow-Origin": page.slice(0, -1) };
  const fault = [...faults].find(([part]) => key.includes(part))?.[1] || {};
  if (fault.times !== undefined && fault.times-- > 0) return reply.writeHead(503, cors).end("<Error><Code>SlowDown</Code></Error>");
  const file = path.join(data, "bucket", key);
  if (!["f00d", token.mark].includes(url.searchParams.get("X-Amz-Signature")) || fault.expired) return reply.writeHead(403, cors).end("<Error><Code>AccessDenied</Code></Error>");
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

// A link that lasts longer than an address of the storage: the token server gives the addresses.
await visit("a link of the token server, with a password", links.served, async ({ run, until, press, head, saved }) => {
  await head(say.title);
  await run(`(() => { const i = document.getElementById("password"); i.value = ${JSON.stringify(PASSWORD)}; return 1; })()`);
  await press(say.open);
  await head("folder");
  await press("red.png");
  assert.equal(await until(`document.querySelector(".look img")?.naturalWidth`), 1);
  assert.equal(token.asked, 1, "all addresses at once");
  await press(say.back);
  await head("folder");
  await press("deep");
  await press("big.bin");
  await head("big.bin");
  await press(say.download);
  await saved(1);
  assert.equal(await run(digest(1)), digests["folder/deep/big.bin"]);
  assert.equal(token.asked, 1, "they are used again");
});
// The computer slept: the addresses are over, and the page does not know it yet.
token.asked = 0;
await visit("addresses that ended while the computer slept", links.served, async ({ run, until, press, head }) => {
  await head(say.title);
  await run(`(() => { const i = document.getElementById("password"); i.value = ${JSON.stringify(PASSWORD)}; return 1; })()`);
  await press(say.open);
  await head("folder");
  await press("red.png");
  assert.equal(await until(`document.querySelector(".look img")?.naturalWidth`), 1);
  token.mark = "b2";
  await press(say.back);
  await head("folder");
  await press("deep");
  await press("big.bin");
  await head("big.bin");
  await press(say.download);
  await until("window.saved.length === 1");
  assert.equal(token.asked, 2, "asked once more");
});
token.asked = 0;
await visit("3,000 files of a link of the token server", links["served many"], async ({ press, head, saved }) => {
  await head("many");
  await press(say.all);
  assert.equal((await saved(1)).name, "many.zip");
  assert.ok(token.asked >= 6 && token.asked <= 9, `asked ${token.asked} times`);
});
// They work for less than half a minute: each file is asked for anew, and all is well.
Object.assign(token, { asked: 0, secs: 20 });
await visit("addresses that end soon", links["served many"], async ({ run, press, head, saved }) => {
  await head("many");
  for (const [folder, file] of [["00", "0.txt"], ["29", "2999.txt"]]) {
    await press(folder);
    await press(file);
    await head(file);
    await press(say.download);
    await saved(folder === "00" ? 1 : 2);
    await run("history.go(-2)");
    await head("many");
  }
  assert.equal(token.asked, 2, "once for each file, which is kept for saving it");
});
Object.assign(token, { over: true, secs: 900 });
await visit("a link of the token server that was stopped", links.served, ({ head }) => head(say.gone));
token.over = false;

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

await browser.quit();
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
check("no request has a referrer, a cookie or a sign-in", !/"referer"|"cookie"|"authorization"/i.test(log));
check("no script of a shared file ran: it would have asked the bucket", !log.includes("/ran"));
check("the web server was asked for the files of the page only", asked.filter((line) => line.startsWith("web")).every((line) => /^web GET \/(index\.html|page\.(css|js)|worker\.js|link_page\.wasm|favicon\.ico)? /.test(line)));

const shape = (language) => Object.entries(texts[language]).map(([key, text]) => `${key}:${(text.match(/\{\w+\}/g) || []).sort()}`).sort().join();
check("both languages have the same texts", shape("en") === shape("de"));
console.log(`${bad === 0 ? "VERDICT ok" : "VERDICT red"} ${kind} ${bad} wrong`);
process.exit(bad === 0 ? 0 : 1);
