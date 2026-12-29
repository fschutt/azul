// node --test scripts/workers/test/npm.test.mjs
//
// The packages of npm below wrangler: a package can bring a script that runs while it is installed, with everything in the environment of npm.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { bareEnv, npmCi } from "../local.mjs";

const LOCAL = join(import.meta.dirname, "..", "local");

test("the install script of a package does not run, and would find no token", (t) => {
  const temp = mkdtempSync(join(tmpdir(), "workers-npm-"));
  t.after(() => rmSync(temp, { recursive: true, force: true }));
  const folder = join(temp, "project"), noted = join(temp, "noted");
  mkdirSync(join(folder, "evil"), { recursive: true });
  writeFileSync(join(folder, "evil", "package.json"), JSON.stringify({ name: "evil", version: "1.0.0", scripts: { install: `env > '${noted}'` } }));
  writeFileSync(join(folder, "package.json"), JSON.stringify({ name: "project", version: "1.0.0", dependencies: { evil: "file:./evil" } }));
  writeFileSync(join(folder, "package-lock.json"), JSON.stringify({ name: "project", version: "1.0.0", lockfileVersion: 3, packages: {
    "": { name: "project", version: "1.0.0", dependencies: { evil: "file:./evil" } }, evil: { version: "1.0.0", hasInstallScript: true }, "node_modules/evil": { resolved: "evil", link: true } } }));
  const names = ["CLOUDFLARE_API_TOKEN", "TOOL_STORE_TOKEN"];
  const before = names.map((name) => process.env[name]);
  t.after(() => names.forEach((name, i) => (before[i] === undefined ? delete process.env[name] : (process.env[name] = before[i]))));
  for (const name of names) process.env[name] = "a-token-of-this-test";

  const done = npmCi(folder, temp);
  assert.ok(done.ok, done.err);
  assert.ok(existsSync(join(folder, "node_modules", "evil", "package.json")), "the package is installed");
  assert.equal(existsSync(noted), false, "its script ran");
  // The same package with its scripts, in the environment that npm gets: the script runs, and the token is not there.
  const rebuilt = spawnSync("npm", ["rebuild"], { cwd: folder, env: bareEnv(temp), encoding: "utf8" });
  assert.equal(rebuilt.status, 0, rebuilt.stderr);
  assert.match(readFileSync(noted, "utf8"), /^HOME=/m);
  assert.ok(!readFileSync(noted, "utf8").includes("a-token-of-this-test"));
});

test("the lock file names wrangler's exact version, and every package with its SHA-512 from the registry of npm", () => {
  const wanted = JSON.parse(readFileSync(join(LOCAL, "package.json"), "utf8")).devDependencies.wrangler;
  assert.match(wanted, /^\d+\.\d+\.\d+$/);
  const { packages } = JSON.parse(readFileSync(join(LOCAL, "package-lock.json"), "utf8"));
  assert.equal(packages["node_modules/wrangler"].version, wanted);
  for (const [name, one] of Object.entries(packages)) {
    if (name) assert.ok(one.resolved.startsWith("https://registry.npmjs.org/") && one.integrity.startsWith("sha512-"), name);
  }
});
