// node site.mjs AZPROXY chrome|firefox BROWSER RUNTIME FOLDER
// A PHP site of its own whose pages a real browser makes, with a password in each place where people keep one: a file of settings, a script that a
// page loads, a comment, a data file. azproxy packs it with the runtime of the folder RUNTIME; the first page is a stand-in for the finished page of
// the server (front.mjs): it says "server". Then everything that a stranger can fetch is searched for the password. The exit code is 0 when every
// page was right and nothing was found.
import assert from "node:assert/strict";
import fs from "node:fs";
import net from "node:net";
import path from "node:path";
import { start } from "./driver.mjs";
import { front } from "./front.mjs";
import { pause, Proxy } from "./proxy.mjs";

const [azproxy, kind, program, runtime, folder] = process.argv.slice(2);
const PLANTED = "Kq7vR2xLm9Tz4w";
const FILES = {
  "azproxy.json": JSON.stringify({
    format: 3,
    site: { name: "Shop", hosts: ["site.localhost"], kind: "php", php: { runs: "browser" } },
    package: { root: "app" },
    run: {
      runtime: { tool: "php", version: "8.3.38", sha256: "sha256-c34e6e4a190fed982fdc202b6e7324b657e12f6a05414e01abb5f4d3cf3b878c" },
      command: ["php", "-S", "127.0.0.1:${PORT}", "-t", "/app/public"],
      workdir: "/app",
      mounts: [{ guest: "/app", from: "tree" }],
    },
    routes: { static: ["/css/*"] },
  }),
  "app/public/index.php": "<?php require __DIR__ . '/../lib/page.php'; page('Front', 'Two and two is ' . (2 + 2));",
  "app/public/about.php": "<?php require __DIR__ . '/../lib/page.php'; page('About', strrev('tuoba'));",
  "app/public/order.php": "<?php require __DIR__ . '/../lib/page.php'; require __DIR__ . '/../lib/mail.php'; page('Order', 'sent');",
  "app/public/css/a.css": "p { color: black }",
  "app/lib/page.php": "<?php function page($title, $text) { echo \"<!DOCTYPE html><html><head><title>$title</title></head><body><p>$text</p></body></html>\"; }",
  // The scan knows this password for sure. A page loads the script, so nothing is packed until the person takes it out.
  "app/lib/mail.php": `<?php $smtp['server']['password'] = '${PLANTED}';`,
  "app/lib/old.php": `<?php // $dbpass = '${PLANTED}';`,
  "app/config/db.php": `<?php return ['host' => 'db', 'password' => '${PLANTED}'];`,
  "app/data/customers.json": `[{ "mail": "a@b.test", "token": "${PLANTED}" }]`,
};
for (const [name, text] of Object.entries(FILES)) {
  fs.mkdirSync(path.dirname(path.join(folder, "site", name)), { recursive: true });
  fs.writeFileSync(path.join(folder, "site", name), text);
}
const proxy = new Proxy(azproxy, folder, "site.localhost");
// There is no app runner here: its socket is there and hangs up, so the proxy has no page of the server, and the stand-in takes its place.
const runner = net.createServer((socket) => socket.destroy()).listen(path.join(proxy.root, "azrun.sock"));
const deploy = (...more) => proxy.deploy(path.join(folder, "site"), "--php-runtime", runtime, ...more);

let bad = 0;
const check = (what, good, more) => {
  if (!good) bad += 1;
  console.log(JSON.stringify({ browser: kind, right: Boolean(good), what, ...more }));
};
const refusal = () => {
  try {
    deploy();
    return "";
  } catch (error) {
    return String(error.message);
  }
};
const sure = refusal();
check("a password in a script of a page stops the deploy", /lib\/mail\.php:1/.test(sure) && !/--public-code [0-9a-f]{8}/.test(sure) && !sure.includes(PLANTED), { refused: sure.slice(0, 900) });
// The same password where the scan can only suspect one: the file stays on the server, and so does the page that needs it.
fs.writeFileSync(path.join(folder, "site", "app/lib/mail.php"), `<?php function smtp() { return connect_mail('mail.site.test', 'shop', '${PLANTED}'); }`);
fs.writeFileSync(path.join(folder, "site", "app/public/order.php"), "<?php require __DIR__ . '/../lib/page.php'; require __DIR__ . '/../lib/mail.php'; if (isset($_POST['order'])) { smtp(); } page('Order', 'sent');");
// Nothing goes out before the person has read what does.
const refused = refusal();
const code = /--public-code ([0-9a-f]{8})/.exec(refused)?.[1];
check("the first deploy stops with the list", code && /public\/about\.php/.test(refused) && !refused.includes(PLANTED), { refused: refused.slice(0, 900) });
const packed = deploy("--public-code", code);
await proxy.serve();
const server = await front(proxy.port, {
  page: async () => {
    const { v } = await proxy.said();
    return { headers: { "Content-Type": "text/html; charset=utf-8", "Cache-Control": "no-cache", "Azl-Version": v, "Server-Timing": `azl;desc="${v}"` }, text: '<!DOCTYPE html><html><head><title>server</title><script src="/_azl/start.js" defer></script></head><body><p id="server">server</p></body></html>' };
  },
});
const ORIGIN = `http://site.localhost:${server.port}`;
console.log(JSON.stringify({ packed: packed.split("\n").filter(Boolean) }));

const browser = await start(kind, program, path.join(folder, `profile-${kind}`));
try {
  const tab = await browser.tab();
  const look = async (where) => {
    server.asked();
    await browser.go(tab, ORIGIN + where);
    const page = await browser.run(tab, `({ title: document.title, text: document.body.innerText.trim(), server: Boolean(document.getElementById("server")) })`);
    return { ...page, requests: server.asked().map((entry) => entry.path).slice(0, 12) };
  };
  /** Opens a page until the browser makes it. A page needs a few seconds until its PHP is ready, and the next page ends it: so not too often. */
  const patiently = async (where) => {
    let page = await look(where);
    for (let tries = 0; page.server && tries < 12; tries += 1) {
      await pause(5000);
      page = await look(where);
    }
    return page;
  };
  assert.equal((await look("/")).server, true);
  for (const [where, title, text] of [["/", "Front", "Two and two is 4"], ["/about.php", "About", "about"], ["/", "Front", "Two and two is 4"], ["/order.php", "server", "server"], ["/about.php", "About", "about"]]) {
    const page = await (title === "server" ? look : patiently)(where);
    check(`the page ${where}`, page.title === title && page.text === text, page);
  }

  // A stranger with the list of the version fetches all there is, and what he can guess.
  const { v } = await proxy.said();
  const get = async (at) => {
    const answer = await fetch(`http://127.0.0.1:${proxy.port}${at}`, { headers: { Host: "site.localhost", "Accept-Encoding": "identity" } });
    return { status: answer.status, text: Buffer.from(await answer.arrayBuffer()).toString("latin1") };
  };
  const list = JSON.parse((await get(`/_azl/m/${v}.json`)).text);
  const names = Object.keys(list.files);
  const archive = names.find((name) => name.endsWith(".pak"));
  const beside = archive.replace(/\.pak$/, "");
  const guessed = ["config/db.php", "lib/mail.php", "lib/old.php", "data/customers.json"].flatMap((name) => [`/${name}`, `${beside}/${name}`, `/_azl/rt/${name}`, `/_azl//app/${name}`]);
  const found = [];
  for (const name of [...names, ...guessed, "/_azl/version", "/_azl/statements.toml", "/_azl/rt/x", "/_azl/app/x"]) {
    if ((await get(name)).text.includes(PLANTED)) found.push(name);
  }
  check("the password is in no file that a stranger can fetch", !found.length && names.length > 4, { found, fetched: names.length + guessed.length + 4 });
  const code_of_pages = (await get(archive)).text;
  check("the archive has the pages and not the scripts with the password", code_of_pages.includes("Two and two") && !/connect_mail|smtp\(\) \{|dbpass/.test(code_of_pages));
} catch (error) {
  bad += 1;
  console.log(JSON.stringify({ browser: kind, error: String(error?.stack || error).slice(0, 1500) }));
} finally {
  await browser.quit();
  server.close();
  proxy.stop();
  runner.close();
}
console.log(bad ? `${bad} are wrong` : "all good");
process.exit(bad ? 1 : 0);
