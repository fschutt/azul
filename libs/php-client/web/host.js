// Runs the PHP of one tab. start.js starts it as a module worker from /_azl/rt/HASH/host.js; beside it lie php.js and php.wasm of the runtime.
//
//   in   { start: list.php, origin }                                             out  { ready: true }
//   in   { id, url, referrer, cookies, agent, languages }                        out  { id, status, headers, body } or { id, no: true }
//
// `no` means: the server gives this page. It is the answer for a path that is no page of the site's PHP, for a run that broke, for a page that sets a
// cookie (it begins a session, and sessions are at the server), and for one that says itself that it needs the server (the header Azl-Server). PHP here is the visitor's own: what it may read and write is decided by the line and by the relay behind it, never here.
import { Php, readPak } from "./php.js";

const encoder = new TextEncoder();
const decoder = new TextDecoder();
let php = null;
let site = null;
let env = {};
let scripts = new Set(); // the .php files of the archive, as the app sees them

/** A value for a secret of the site: the real one never comes here. It is random, so nothing that is signed with it holds on the server. */
const stranger = () => Array.from(crypto.getRandomValues(new Uint8Array(32)), (byte) => byte.toString(16).padStart(2, "0")).join("");

async function get(path) {
  const answer = await fetch(path, { credentials: "same-origin" });
  if (answer.status !== 200 || answer.redirected) throw new Error(`${path}: ${answer.status}`);
  return answer;
}

async function start(list, origin) {
  site = { ...list, origin };
  const host = new URL(origin).host;
  // Only the line reaches the network. It is loaded by the worker, so the page itself never holds it.
  await import("/_azl/line.js");
  const pak = new Uint8Array(await (await get(list.pak)).arrayBuffer());
  const inside = decoder.decode(readPak(pak).list).split("\n").slice(1);
  scripts = new Set(inside.map((line) => line.split(" ").slice(2).join(" ")).filter((path) => path.endsWith(".php")).map((path) => `${list.root}/${path}`));
  for (const [name, value] of Object.entries(list.env || {})) env[name] = value.replaceAll("${HOST}", host);
  for (const name of list.secrets || []) env[name] = stranger();
  // A file that the archive only names lies beside it, under the name of the archive.
  const folder = list.pak.replace(/\.pak$/, "/");
  php = await Php.start({
    module: get(list.wasm),
    mounts: [{ at: list.root, pak }],
    writable: ["/tmp", ...(list.writable || [])],
    ini: list.ini || {},
    compile: (list.compile || []).filter((path) => scripts.has(path)),
    open: (kind, name, port) => self.azl.line.php(kind, name, port),
    file: async (path) => (await get(folder + path.replace(`${list.root}/`, "").split("/").map(encodeURIComponent).join("/"))).arrayBuffer(),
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
  if (!found) return self.postMessage({ id, no: true });
  const headers = [["Accept", "text/html,application/xhtml+xml,*/*;q=0.8"], ["User-Agent", agent], ["Accept-Language", languages.join(",")]];
  if (cookies) headers.push(["Cookie", cookies]);
  if (referrer) headers.push(["Referer", referrer]);
  const answer = await php.run({ url, script: found.script, root: site.docroot, headers, env });
  // Nothing of a run that broke is shown: the server has the finished page. A router that says "this is a file" answers with nothing.
  const server = answer.headers.find(([name]) => /^(set-cookie|azl-server)$/i.test(name));
  if (server || answer.stopped || answer.exit !== 0 || (found.front && !answer.body.length && answer.status === 200)) {
    if (answer.log || answer.stopped) console.debug("azl php:", answer.stopped?.message || "", answer.log);
    return self.postMessage({ id, no: true });
  }
  let { body } = answer;
  const type = answer.headers.find(([name]) => name.toLowerCase() === "content-type")?.[1] || "text/html; charset=UTF-8";
  if (type.startsWith("text/html")) body = marked(body);
  const buffer = body.buffer.byteLength === body.byteLength ? body.buffer : body.slice().buffer;
  self.postMessage({ id, status: answer.status, headers: answer.headers, body: buffer }, [buffer]);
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
    start(data.start, data.origin).catch((error) => console.debug("azl php:", error?.message || error));
  } else {
    page(data).catch((error) => {
      console.debug("azl php:", error?.message || error);
      self.postMessage({ id: data.id, no: true });
    });
  }
};
