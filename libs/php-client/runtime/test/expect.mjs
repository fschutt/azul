// node expect.mjs PHP FOLDER: runs the small scripts with a native PHP and writes scripts/expected.json. FOLDER is for its files.
import { execFileSync, spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { readCases, SETTINGS } from "./cases.mjs";

const [php, folder] = process.argv.slice(2);
const here = import.meta.dirname;
const app = path.join(folder, "app");
const tmp = path.join(folder, "tmp");
fs.mkdirSync(app, { recursive: true });
fs.mkdirSync(tmp, { recursive: true });
const version = execFileSync(php, ["-n", "-r", "echo PHP_VERSION;"]).toString();
const settings = Object.entries({ ...SETTINGS, "session.save_path": tmp, sys_temp_dir: tmp }).flatMap(([key, value]) => ["-d", `${key}=${value}`]);
const expected = {};
for (const file of fs.readdirSync(path.join(here, "scripts")).filter((name) => name.endsWith(".txt")).sort()) {
  for (const [name, code] of Object.entries(readCases(fs.readFileSync(path.join(here, "scripts", file), "utf8")))) {
    fs.writeFileSync(path.join(app, "t.php"), code.replaceAll("/tmp", tmp).replaceAll("/app", app));
    const run = spawnSync(php, ["-n", ...settings, path.join(app, "t.php")], { cwd: app, maxBuffer: 1 << 28 });
    if (name in expected) throw new Error(`two scripts are called ${name}`);
    expected[name] = run.stdout.toString("latin1").replaceAll(tmp, "/tmp").replaceAll(app, "/app").replaceAll(tmp.replaceAll("/", "\\/"), "\\/tmp");
    if (run.signal) throw new Error(`${name}: ${run.signal}`);
  }
}
fs.writeFileSync(path.join(here, "scripts", "expected.json"), `${JSON.stringify({ version, output: expected }, null, 1)}\n`);
console.log(version, Object.keys(expected).length, "scripts");
