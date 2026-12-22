// node scripts.mjs php.wasm [WAITING] [NAME]: the small scripts in Node, against expected.json.
import fs from "node:fs";
import path from "node:path";
import { Php, writePak } from "../js/php.js";
import { readCases, SETTINGS } from "./cases.mjs";

const [wasm, waiting, only] = process.argv.slice(2);
const here = path.join(import.meta.dirname, "scripts");
const { output } = JSON.parse(fs.readFileSync(path.join(here, "expected.json"), "utf8"));
const cases = Object.assign({}, ...fs.readdirSync(here).filter((name) => name.endsWith(".txt")).map((name) => readCases(fs.readFileSync(path.join(here, name), "utf8"))));
const module = await WebAssembly.compile(fs.readFileSync(wasm));
const php = await Php.start({ module, waiting, ini: SETTINGS, mounts: [{ at: "/app", pak: writePak({ "none.php": "" }, 1700000000) }] });
let bad = 0;
let ran = 0;
for (const [name, code] of Object.entries(cases)) {
  if (only && only !== name) continue;
  ran++;
  const answer = await php.run({ script: "/app/t.php", files: { "/app/t.php": code } });
  const got = Buffer.from(answer.body).toString("latin1");
  const want = output[name];
  if (got === want && !answer.stopped) continue;
  bad++;
  let at = 0;
  while (at < got.length && got[at] === want?.[at]) at++;
  const near = (text) => JSON.stringify(Buffer.from((text ?? "").slice(Math.max(0, at - 40), at + 160), "latin1").toString());
  console.log(`--- ${name} at ${at}${answer.stopped ? ` stopped: ${JSON.stringify(answer.stopped)}` : ""}\n  want ${near(want)}\n  got  ${near(got)} ${answer.log.slice(0, 300)}`);
}
console.log(`${ran} scripts, ${bad} differ`);
process.exit(bad || !ran ? 1 : 0);
