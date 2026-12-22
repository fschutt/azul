// node wordpress.mjs AZPROXY chrome|firefox BROWSER RUNTIME SITE DB_PORT FOLDER
// A WordPress whose pages a real browser makes: azproxy packs SITE (a folder with azproxy.json and app/) with the runtime of the folder RUNTIME, the
// browser loads it, and PHP in it asks a MySQL or MariaDB on DB_PORT of this computer through a stand-in for the line (front.mjs). The first page
// is a stand-in for the finished page of the server: it says "server". Prints what each page cost; the exit code is 0 when every page was right.
import assert from "node:assert/strict";
import path from "node:path";
import { start } from "./driver.mjs";
import { front, LINE } from "./front.mjs";
import { Proxy, until } from "./proxy.mjs";

const [azproxy, kind, program, runtime, site, database, folder] = process.argv.slice(2);
const proxy = new Proxy(azproxy, folder, "site.localhost");
const packed = proxy.deploy(site, "--php-runtime", runtime);
await proxy.serve();
const server = await front(proxy.port, {
  database: Number(database),
  page: async () => {
    const { v } = await proxy.said();
    return { headers: { "Content-Type": "text/html; charset=utf-8", "Cache-Control": "no-cache", "Azl-Version": v, "Server-Timing": `azl;desc="${v}"` }, text: '<!DOCTYPE html><html><head><title>server</title><script src="/_azl/start.js" defer></script></head><body><p id="server">server</p></body></html>' };
  },
});
server.instead = (at) => (at === "/_azl/line.js" ? LINE : null);
const ORIGIN = `http://site.localhost:${server.port}`;
console.log(JSON.stringify({ packed: packed.split("\n").filter((line) => /packaged|kept|live|warning/.test(line)) }));

let bad = 0;
const browser = await start(kind, program, path.join(folder, `profile-${kind}`));
try {
  const tab = await browser.tab();
  const cost = async (where) => {
    server.asked();
    [server.connections, server.questions] = [0, 0];
    const began = performance.now();
    await browser.go(tab, ORIGIN + where);
    const ms = Math.round(performance.now() - began);
    const page = await browser.run(tab, `({ title: document.title, server: Boolean(document.getElementById("server")), posts: document.querySelectorAll("h1, h2").length, html: document.documentElement.outerHTML.length, first: Math.round(performance.getEntriesByType("navigation")[0].responseStart) })`);
    const list = server.asked();
    return { where, from: page.server ? "server" : "browser", ms, ...page, requests: list.length, later: list.filter((entry) => entry.path.startsWith("/_azl/app/") && !entry.path.endsWith(".pak")).length, bytes: list.reduce((sum, entry) => sum + entry.bytes, 0), connections: server.connections, questions: server.questions, asked: list.map((entry) => entry.path).slice(0, 12) };
  };
  const first = await cost("/");
  assert.equal(first.from, "server");
  console.log(JSON.stringify({ browser: kind, first }));
  // The runtime loads; the first page of the browser is the one after it.
  const began = Date.now();
  let page;
  await until("a page of the browser", async () => {
    page = await cost("/");
    return page.from === "browser";
  }, 180000);
  console.log(JSON.stringify({ browser: kind, ready_ms: Date.now() - began, page }));
  for (const where of ["/", "/beitrag-7-ueber-groesse/", "/?s=ipsum", "/", "/wp-login.php"]) {
    const page = await cost(where);
    const right = where === "/wp-login.php" ? page.from === "server" : page.from === "browser" && page.posts > 0;
    if (!right) bad += 1;
    console.log(JSON.stringify({ browser: kind, right, page }));
  }
  if (bad) console.log(JSON.stringify({ log: await browser.run(tab, `(await caches.keys()).join()`) }));
} catch (error) {
  bad += 1;
  console.log(JSON.stringify({ browser: kind, error: String(error?.stack || error).slice(0, 1500) }));
} finally {
  await browser.quit();
  server.close();
  proxy.stop();
}
console.log(bad ? `${bad} pages are wrong` : "all pages good");
process.exit(bad);
