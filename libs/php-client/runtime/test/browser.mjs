// node browser.mjs OUT chrome|firefox BROWSER FOLDER [--wp FOLDER_OF_WORDPRESS:DB_PORT:FILES] [SUITE...]
// Real browsers, headless, against OUT/php.wasm.br. Each run gets a folder of its own below FOLDER. Prints one JSON line for each run.
import { spawn } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { pakOf } from "./host.mjs";
import { serve } from "./server.mjs";

const args = process.argv.slice(2);
const wpAt = args.indexOf("--wp");
const wp = wpAt < 0 ? null : args.splice(wpAt, 2)[1].split(":");
const [out, kind, program, folder, ...only] = args;
const here = import.meta.dirname;
const read = (...parts) => fs.readFileSync(path.join(here, ...parts));

const files = {
  "/php.wasm": path.join(out, "php.wasm.br"),
  "/js/php.js": path.join(here, "..", "js", "php.js"),
  "/test/": path.join(here, "page", "index.html"),
  "/test/cases.js": path.join(here, "cases.mjs"),
  "/test/expected.json": path.join(here, "scripts", "expected.json"),
  "/test/scripts.json": Buffer.from(JSON.stringify(fs.readdirSync(path.join(here, "scripts")).filter((name) => name.endsWith(".txt")).map((name) => read("scripts", name).toString()))),
};
for (const name of ["page.js", "suites.js", "worker.js", "sw.js", "line.js"]) files[`/test/${name}`] = path.join(here, "page", name);
if (wp) {
  const [site, , list] = wp;
  files["/wp.pak"] = Buffer.from(pakOf(site, (name) => /\.(php|json|css|html|mo|svg|js)$/.test(name) && !/^wp-admin.(?!includes)/.test(name)));
  files["/wp-files.txt"] = list;
}

/** What the page may reach, as azproxy.json of a site would say it. */
function line(what, name, port) {
  if (what === "mysql") {
    if (wp && name === "127.0.0.1") return ["127.0.0.1", Number(wp[1])];
    throw new Error("no database here");
  }
  if (what === "mail") {
    return (bytes, answer) => answer(JSON.stringify(JSON.parse(bytes).to === "self" ? { ok: true } : { ok: false, code: "AZ_DENIED", message: "not this address" }));
  }
  const far = { "tcp echo.test:7": (bytes, answer) => answer(bytes), "udp echo.test:7": (bytes, answer) => answer(bytes), "tcp silent.test:7": () => {}, "tcp half.test:7": (bytes, answer) => {
    answer("half an");
    setTimeout(() => {
      answer(" end");
      answer(null);
    }, 50);
  } }[`${what} ${name}:${port}`];
  if (!far) throw new Error(`${name}:${port} is not in the list`);
  return far;
}

let result = null;
const stdio = process.env.SHOW ? "inherit" : "ignore"; // SHOW=1: what the browser says
const site = await serve({ files, line, onResult: (json) => result?.(json) });
let runs = 0;

function start(profile, url) {
  fs.mkdirSync(profile, { recursive: true });
  if (kind === "chrome") {
    return spawn(program, ["--headless=new", "--no-sandbox", "--disable-gpu", "--disable-dev-shm-usage", "--no-first-run", "--disable-background-networking", `--user-data-dir=${profile}`, ...(process.env.SHOW ? ["--enable-logging=stderr"] : []), url], { stdio });
  }
  fs.writeFileSync(path.join(profile, "user.js"), ["browser.shell.checkDefaultBrowser", "browser.aboutwelcome.enabled", "datareporting.policy.dataSubmissionEnabled", "toolkit.telemetry.enabled", "app.update.enabled", "browser.newtabpage.enabled", "extensions.getAddons.cache.enabled"].map((name) => `user_pref("${name}", false);\n`).join("") + 'user_pref("browser.startup.homepage_override.mstone", "ignore");\nuser_pref("browser.startup.page", 0);\n');
  return spawn(program, ["--headless", "--no-remote", "--profile", profile, url], { stdio, env: { ...process.env, HOME: profile, LD_LIBRARY_PATH: `${path.dirname(program)}:${process.env.LD_LIBRARY_PATH ?? ""}` } });
}

async function run(suite, where, more = {}, profile = path.join(folder, `${kind}-${process.pid}-${++runs}`)) {
  const url = `http://127.0.0.1:${site.port}/test/?suite=${suite}&in=${where}&args=${encodeURIComponent(JSON.stringify(more))}`;
  const child = start(profile, url);
  const answer = await new Promise((done) => {
    result = done;
    setTimeout(done, 240000, { name: suite, where, args: more, error: "no answer in 240 s" });
    child.on("exit", (code) => setTimeout(done, 500, { name: suite, where, args: more, error: `the browser ended (${code})` }));
  });
  result = null;
  // A little time for the browser to keep the compiled code, as a visitor's has.
  await new Promise((done) => setTimeout(done, suite === "start" ? 3000 : 200));
  await new Promise((done) => {
    child.on("exit", done);
    child.kill();
    setTimeout(done, 5000);
  });
  console.log(JSON.stringify({ browser: kind, ...answer }));
  return answer;
}

let bad = 0;
const wanted = (suite) => !only.length || only.includes(suite);
const count = (answer) => {
  if (answer.error) bad++;
  return answer;
};
if (wanted("start")) {
  const median = (list, key) => list.map((answer) => answer.ok?.[key] ?? NaN).toSorted((a, b) => a - b)[list.length >> 1]?.toFixed(0);
  for (const where of ["worker", "service"]) {
    const cold = [];
    const warm = [];
    for (let i = 0; i < 5; i++) {
      const profile = path.join(folder, `${kind}-${process.pid}-start-${where}-${i}`);
      cold.push(count(await run("start", where, {}, profile)));
      warm.push(count(await run("start", where, {}, profile)));
    }
    for (const [name, list] of [["cold", cold], ["warm", warm]]) {
      console.log(`${kind} ${where} ${name}, median of 5 in ms: compile ${median(list, "compile")}, start ${median(list, "start")}, first answer ${median(list, "first")}, all ${median(list, "all")}`);
    }
  }
}
for (const suite of ["scripts", "crash", "ahead", "many", "streams", ...(wp ? ["wordpress"] : [])]) {
  if (!wanted(suite)) continue;
  for (const where of ["page", "worker", "service"]) count(await run(suite, where));
  count(await run(suite, "worker", { waiting: "again" }));
}
site.server.close();
console.log(bad ? `${bad} runs failed` : "all runs good");
process.exit(bad ? 1 : 0);
