// Runs the PHP of one tab. start.js starts it as a module worker from /_azl/rt/HASH/host.js; beside it lie php.js and php.wasm of the runtime.
//
//   in   { start: list.php, files: list.files, version, cache, origin }          out  { ready: true }
//   in   { id, url, referrer, cookies, agent, languages }                        out  { id, status, headers, body } or { id, no: true }
//
// `no` means: the server gives this page. It is the answer for a path that is no page of the site's PHP, for a run that broke, for a page that sets a
// cookie (it begins a session, and sessions are at the server), for a run whose database or network refused something (an app that goes on without the answer
// makes a wrong page), and for one that says itself that it needs the server (the header Azl-Server). PHP here is the visitor's own: what it may read and write is decided by the line and by the relay behind it, never here.
import { Php, readPak } from "./php.js";

const encoder = new TextEncoder();
const decoder = new TextDecoder();
let php = null;
let site = null; // .azl/site.json of the archive
let env = {};
let scripts = new Set(); // the .php files of the archive, as the app sees them

/** The word that the server sends in the place of a secret value, and its SHA-256 and MD5. Example: the e-mail address of an author, whose hash is in
 *  the address of his picture. A finished page with one of them shows a wrong value, so the server makes that page. */
const HELD = ["azlheld0", "6ae0bfe677974317953c308aea81c60fe852143cbca9855a4829e0c774ff5ec3", "8ec46e97d3ee25443211fa611e56b248"];

/** How many statements and connections the server has refused so far. When the number grows while PHP makes a page, the page is thrown away: PHP may
 *  have gone on without the answer. */
let refused = 0;
/** The number of the page that PHP is making, or null when the answer for it was sent. */
let running = null;
/** Whether PHP is still running. After a refusal the answer goes out at once, and PHP needs a moment longer to end. */
let busy = false;

/** The answer for the running page, once. */
function answered(data, more) {
  if (running === null) return;
  self.postMessage({ id: running, ...data }, more);
  running = null;
}

/** Hands the page to the server at once. Waiting for PHP to finish would only cost the visitor time, since its page is thrown away. */
function refuse() {
  refused += 1;
  answered({ no: true });
}

/** A stream to the database that notices each packet with an error: MySQL's packets are three bytes of length, one number, and a body that begins
 *  with 0xFF for an error. No other packet begins so. */
function watched(stream) {
  let head = []; // of the packet that has begun: its first five bytes
  let left = 0; // of its body
  const look = (bytes) => {
    for (let at = 0; at < bytes.length; ) {
      if (left) {
        const now = Math.min(left, bytes.length - at);
        left -= now;
        at += now;
        continue;
      }
      head.push(bytes[at]);
      at += 1;
      if (head.length < 4) continue;
      const size = head[0] | (head[1] << 8) | (head[2] << 16);
      if (head.length === 4 && size) continue;
      if (head[4] === 0xff) refuse();
      left = Math.max(size - 1, 0);
      head = [];
    }
  };
  return {
    ...stream,
    read: async () => {
      try {
        const bytes = await stream.read();
        if (bytes) look(bytes);
        return bytes;
      } catch (error) {
        refuse();
        throw error;
      }
    },
  };
}

/** A value for a secret of the site: the real one never comes here. It is random, so nothing that is signed with it holds on the server. */
const stranger = () => Array.from(crypto.getRandomValues(new Uint8Array(32)), (byte) => byte.toString(16).padStart(2, "0")).join("");

async function get(path, headers = {}) {
  const answer = await fetch(path, { credentials: "same-origin", headers });
  if (answer.status !== 200 || answer.redirected) throw new Error(`${path}: ${answer.status}`);
  return answer;
}

/** The bytes of a file of the archive. */
function inside(pak, path) {
  const { list, data } = readPak(pak);
  const line = decoder.decode(list).split("\n").find((row) => row.split(" ").slice(2).join(" ") === path);
  const [size, offset] = line.split(" ").map(Number);
  return data.subarray(offset, offset + size);
}

/** A file that the archive only names: a script lies under the name of the archive; a style or a picture is one of the site, kept by its hash. */
async function later(path, { pak, files, version, cache }) {
  const at = path.slice(site.root.length + 1).split("/").map(encodeURIComponent).join("/");
  const own = `${pak.replace(/\.pak$/, "/")}${at}`;
  const open = path.startsWith(`${site.docroot}/`) ? path.slice(site.docroot.length) : null;
  const file = open && Object.hasOwn(files, open) ? files[open] : null;
  if (!file) return (await get(own).catch(() => get(open.split("/").map(encodeURIComponent).join("/"), { "Azl-Version": version }))).arrayBuffer();
  const right = async (bytes) => Array.from(new Uint8Array(await crypto.subtle.digest("SHA-256", bytes)), (byte) => byte.toString(16).padStart(2, "0")).join("") === file[0];
  const kept = await caches.open(cache).catch(() => null);
  const name = `/_azl/f/${file[0]}`;
  // Every script of the site can write into the cache, so its bytes count when they are the ones of the list.
  const have = await kept?.match(name).then((found) => found?.blob()).then((body) => (body?.size === file[1] ? body.arrayBuffer() : null)).catch(() => null);
  if (have && (await right(have))) return have;
  const bytes = await (await get(open.split("/").map(encodeURIComponent).join("/"), { "Azl-Version": version })).arrayBuffer();
  if (!(await right(bytes))) throw new Error(`${path} is not the file of this version`);
  await kept?.put(name, new Response(bytes)).catch(() => {});
  return bytes;
}

async function start({ start: list, files, version, cache, origin }) {
  const host = new URL(origin).host;
  // Only the line reaches the network. It is loaded by the worker, so the page itself never holds it.
  await import("/_azl/line.js").catch((error) => console.debug("azl php: no line,", error?.message));
  const pak = new Uint8Array(await (await get(list.pak)).arrayBuffer());
  site = JSON.parse(decoder.decode(inside(pak, ".azl/site.json")));
  const names = decoder.decode(readPak(pak).list).split("\n").slice(1);
  scripts = new Set(names.map((line) => line.split(" ").slice(2).join(" ")).filter((path) => path.endsWith(".php")).map((path) => `${site.root}/${path}`));
  for (const [name, value] of Object.entries(site.env)) env[name] = value.replaceAll("${HOST}", host);
  for (const name of site.secrets) env[name] = stranger();
  php = await Php.start({
    module: get(list.wasm),
    mounts: [{ at: site.root, pak }],
    writable: ["/tmp", ...site.writable],
    ini: { ...site.ini, auto_prepend_file: `${site.root}/.azl/prelude.php` },
    compile: site.compile.filter((path) => scripts.has(path)),
    open: async (kind, name, port) => {
      if (!self.azl?.line) throw new Error("This site has no line to its server.");
      try {
        const stream = await self.azl.line.php(kind, name, port);
        return kind === "mysql" ? watched(stream) : stream;
      } catch (error) {
        refuse();
        throw error;
      }
    },
    file: (path) => later(path, { pak: list.pak, files, version, cache }),
  });
  self.postMessage({ ready: true });
}

/** The script for a path: the PHP file at the path or in its folder, else the front of the site. null: the server knows better. */
function scriptOf(path) {
  const { docroot, router } = site;
  const plain = `${docroot}${path}`.replace(/\/+/g, "/");
  if (plain.split("/").includes("..")) return null;
  if (scripts.has(plain)) return { script: plain };
  const folder = `${plain.replace(/\/$/, "")}/index.php`;
  if (scripts.has(folder)) return path.endsWith("/") ? { script: folder } : null; // the server sends the visitor to the address with the slash
  if (plain.endsWith(".php")) return null;
  if (router && scripts.has(router)) return { script: router, front: true };
  const front = `${docroot}/index.php`;
  return scripts.has(front) ? { script: front } : null;
}

async function page({ id, url, referrer, cookies, agent, languages }) {
  const { pathname } = new URL(url);
  let found;
  try {
    found = scriptOf(decodeURIComponent(pathname));
  } catch {
    found = null;
  }
  if (!found || busy) return self.postMessage({ id, no: true });
  const headers = [["Accept", "text/html,application/xhtml+xml,*/*;q=0.8"], ["User-Agent", agent], ["Accept-Language", languages.join(",")]];
  if (cookies) headers.push(["Cookie", cookies]);
  if (referrer) headers.push(["Referer", referrer]);
  // A router sees what the PHP server shows it for an address without a file.
  const server = found.front && site.router ? { SCRIPT_NAME: "/index.php", PHP_SELF: `/index.php${decodeURIComponent(pathname)}`, PATH_INFO: decodeURIComponent(pathname), SCRIPT_FILENAME: `${site.docroot}/index.php` } : {};
  const before = refused;
  [running, busy] = [id, true];
  const answer = await php.run({ url, script: found.script, root: site.docroot, headers, env, server }).finally(() => (busy = false));
  // Nothing of a run that broke is shown: the server has the finished page. A router that says "this is a file" answers with nothing.
  const wanted = answer.headers.some(([name]) => /^(set-cookie|azl-server)$/i.test(name));
  const shown = decoder.decode(answer.body);
  if (refused !== before || wanted || HELD.some((word) => shown.includes(word)) || answer.stopped || answer.exit !== 0 || (found.front && !answer.body.length && answer.status === 200)) {
    if (answer.log || answer.stopped) console.debug("azl php:", answer.stopped?.message || "", answer.log);
    return answered({ no: true });
  }
  let { body } = answer;
  const type = answer.headers.find(([name]) => name.toLowerCase() === "content-type")?.[1] || "text/html; charset=UTF-8";
  if (type.startsWith("text/html")) body = marked(body);
  const buffer = body.buffer.byteLength === body.byteLength ? body.buffer : body.slice().buffer;
  answered({ status: answer.status, headers: answer.headers, body: buffer }, [buffer]);
}

/** Puts the page script into a page that does not have it: the PHP on the server gets it from the file that runs before each script. */
function marked(body) {
  const text = decoder.decode(body);
  if (text.includes("/_azl/start.js")) return body;
  const at = text.search(/<\/head\s*>/i);
  return at < 0 ? body : encoder.encode(`${text.slice(0, at)}<script src="/_azl/start.js" defer></script>${text.slice(at)}`);
}

self.onmessage = ({ data }) => {
  if (data.start) {
    // A worker that cannot start says nothing: the tab never offers it a page, and the server goes on.
    start(data).catch((error) => console.debug("azl php:", error?.message || error));
  } else {
    page(data).catch((error) => {
      console.debug("azl php:", error?.message || error);
      answered({ no: true });
    });
  }
};
