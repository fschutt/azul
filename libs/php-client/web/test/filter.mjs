// node filter.mjs PORT chrome|firefox BROWSER FOLDER PLAN
// Pages of a real app with a database: a real browser, a real azproxy on PORT and a real database behind it. PLAN is a JSON file:
//   host      the host of the site
//   port      the port in the address of the site: the browser asks there, and the requests go on to PORT
//   pages     [{ path, by: "browser" | "server", has, hasNot }]: who makes the page, a text that is in it, and one that is not
//   planted   texts that nobody may get
//   handles   the approved statements, asked by hand with each of `values`
// A page that the browser made has to be the one of the server, byte for byte but for what is new in each page. Each check prints one line of JSON; the
// exit code is 0 when all are right.
import fs from "node:fs";
import http from "node:http";
import path from "node:path";
import { start } from "./driver.mjs";
import { front } from "./front.mjs";
import { pause } from "./proxy.mjs";

const [port, kind, program, folder, planFile] = process.argv.slice(2);
const plan = JSON.parse(fs.readFileSync(planFile, "utf8"));
let bad = 0;
const check = (what, good, more) => {
  if (!good) bad += 1;
  console.log(JSON.stringify({ browser: kind, right: Boolean(good), what, ...more }));
};
const line = path.join(folder, `line-${kind}.txt`);
const heard = (number, from, part) => fs.appendFileSync(line, `${Date.now()} ${number} ${from} ${part.toString("hex")}\n`);
const server = await front(Number(port), { line: true, port: plan.port, heard });
const ORIGIN = `http://${plan.host}:${server.port}`;
const send = (method, where, headers, body) =>
  new Promise((done, fail) => {
    const request = http.request({ host: "127.0.0.1", port, method, path: where, headers: { Host: `${plan.host}:${plan.port}`, "Accept-Encoding": "identity", ...headers } }, (answer) => {
      const parts = [];
      answer.on("data", (part) => parts.push(part)).on("end", () => done({ status: answer.statusCode, text: Buffer.concat(parts).toString("utf8") }));
    });
    request.on("error", fail).end(body);
  });
/** Without what the way of a page makes different and no visitor sees: the place of the page script, and the hint for the site's own name, which
 *  WordPress leaves out when PHP knows by which name it was asked. */
const plain = (text) => text.replaceAll(/<script src="\/_azl\/start\.js"[^>]*><\/script>/g, "").replaceAll(/<link rel="dns-prefetch" href="\/\/[^"]*">\n?/g, "").trim();
const difference = (one, two) => {
  const at = [...one].findIndex((letter, n) => letter !== two[n]);
  return one === two ? null : { at, browser: one.slice(Math.max(0, at - 80), at + 160), server: two.slice(Math.max(0, at - 80), at + 160) };
};

/** The pages of the server as this browser has them once their scripts have run: another profile, in which no worker can begin. */
const theirs = new Map();
{
  server.ends = (request) => request.url.startsWith("/_azl/sw.js");
  const other = await start(kind, program, path.join(folder, `profile-server-${kind}`));
  const tab = await other.tab();
  for (const where of new Set(plan.pages.filter((page) => page.by === "browser").map((page) => page.path))) {
    await other.go(tab, ORIGIN + where);
    await pause(4000);
    theirs.set(where, await other.run(tab, `document.documentElement.outerHTML`));
  }
  await other.quit();
  server.ends = () => false;
}

const browser = await start(kind, program, path.join(folder, `profile-${kind}`));
try {
  const tab = await browser.tab();
  const look = async (where) => {
    server.asked();
    const from = Date.now();
    await browser.go(tab, ORIGIN + where);
    const ms = Date.now() - from;
    const page = await browser.run(tab, `({ title: document.title, text: document.body.innerText, status: performance.getEntriesByType("navigation")[0]?.responseStatus })`);
    const asked = server.asked().map((entry) => entry.path);
    return { ...page, ms, by: asked.includes(where) ? "server" : "browser", asked };
  };
  const first = await look("/");
  check("the first page comes from the server", first.by === "server", { ms: first.ms, title: first.title });
  for (const { path: where, by, has, hasNot } of plan.pages) {
    let page = await look(where);
    // Its PHP needs a few seconds, and the next page ends it.
    for (let tries = 0; page.by !== by && tries < 8; tries += 1) {
      await pause(6000);
      page = await look(where);
    }
    const right = page.by === by && (!has || page.text.includes(has)) && (!hasNot || !page.text.includes(hasNot));
    check(`${where} is made by the ${by}`, right, { by: page.by, ms: page.ms, title: page.title, status: page.status, text: right ? undefined : page.text.slice(0, 400), asked: page.asked.slice(0, 6) });
    if (by !== "browser" || page.by !== "browser") continue;
    await pause(4000);
    const mine = await browser.run(tab, `document.documentElement.outerHTML`);
    fs.writeFileSync(path.join(folder, `mine-${kind}.html`), plain(mine));
    fs.writeFileSync(path.join(folder, `theirs-${kind}.html`), plain(theirs.get(where)));
    const found = difference(plain(mine), plain(theirs.get(where)));
    check(`${where} of the browser is the one of the server`, !found, { bytes: mine.length, difference: found });
  }
  // A stranger asks by hand.
  const got = { 200: 0, 400: 0, 403: 0, 429: 0 };
  const leaks = [];
  for (const handle of plan.handles) {
    for (const value of plan.values) {
      for (const args of [[], [value], [value, 1], [value, 0, 100], [JSON.stringify([value])], [JSON.stringify([value]), 0, 100], [value, JSON.stringify([value])]]) {
        const answer = await send("POST", "/_azl/sql", { "Content-Type": "application/json", Origin: ORIGIN, "Sec-Fetch-Site": "same-origin" }, JSON.stringify({ handle, args }));
        got[answer.status] = (got[answer.status] ?? 0) + 1;
        if (plan.planted.some((text) => answer.text.includes(text))) leaks.push({ handle, args, text: answer.text.slice(0, 300) });
      }
    }
  }
  check("nothing that is held back comes to one who asks by hand", !leaks.length && got[200] > plan.handles.length, { got, leaks: leaks.slice(0, 5) });
} catch (error) {
  bad += 1;
  console.log(JSON.stringify({ browser: kind, error: String(error?.stack || error).slice(0, 1500) }));
} finally {
  await browser.quit();
  server.close();
}
console.log(bad ? `${bad} are wrong` : "all good");
process.exit(bad ? 1 : 0);
