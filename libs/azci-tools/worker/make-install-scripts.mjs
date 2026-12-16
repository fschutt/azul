// make-install-scripts.mjs PUBLIC_KEY_FILE [--test-key]
//
// Fills install.sh and install.ps1 with fill.sh for every host of ../install/hosts.json and writes the texts into
// install-scripts.json, which worker.mjs serves on GET /install.sh. The file in the repository is an empty
// table: the workflow tools-worker.yml replaces it before the test and before the deploy (prepare-install.sh).
//
// PUBLIC_KEY_FILE   the public key of the release (5,248 hex digits). It reaches the scripts only through this file.
// --test-key        the key is a test key: every script says so in its first line.
//
// test.mjs imports fill() and hosts from here and makes the same texts again.

import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { baselines } from "./make-baselines.mjs";

const HERE = dirname(fileURLToPath(import.meta.url));
const INSTALL = join(HERE, "..", "install");

export const hosts = JSON.parse(readFileSync(join(INSTALL, "hosts.json"), "utf8"));
for (const [host, program] of Object.entries(hosts.hosts)) {
  // The names go into scripts and into a page: only these characters.
  if (!/^[a-z0-9]([a-z0-9.-]*[a-z0-9])?$/.test(host) || !/^[a-z0-9-]+$/.test(program)) {
    throw new Error(`hosts.json: '${host}' or '${program}' is not a host and a program name`);
  }
}

// The platforms that the signed manifest of a program has a file for (hosts.json, "builds"): the front page says so.
const PLATFORM_NAMES = ["x86_64-linux", "aarch64-linux", "x86_64-macos", "aarch64-macos", "x86_64-windows", "aarch64-windows"];
export function builds(program) {
  const list = hosts.builds?.[program];
  if (!Array.isArray(list) || !list.every((name) => PLATFORM_NAMES.includes(name))) {
    throw new Error(`hosts.json: "builds" has no list of platform names for ${program}`);
  }
  return list;
}

// The processor levels of x86_64 that the scripts pick from, the lowest first (BASELINES of libs/azci/src/artifact.rs): the front page names them.
export const levels = () => baselines().x86.map((baseline) => baseline.name).reverse();

// The check tools the scripts pin: install/check-tools.json, one sha256 per platform. A platform that is not there gets "none".
export const pins = JSON.parse(readFileSync(join(INSTALL, "check-tools.json"), "utf8"));
const checks = Object.entries(pins.tools).map(([platform, pin]) => `${platform}=sha256:${pin.sha256}`);

// The text of one script, as fill.sh makes it.
export function fill(template, program, keyFile, testKey) {
  const folder = mkdtempSync(join(tmpdir(), "install-"));
  try {
    const out = join(folder, "script");
    const run = spawnSync("bash", [join(INSTALL, "fill.sh"), join(INSTALL, template), out, program, keyFile, hosts.tools_source, ...checks], {
      env: { ...process.env, AZLIN_FILL_TEST_KEY: testKey ? "1" : "" },
      encoding: "utf8",
    });
    if (run.status !== 0) throw new Error(`fill.sh ${template} for ${program} stopped: ${run.stderr}`);
    return readFileSync(out, "utf8");
  } finally {
    rmSync(folder, { recursive: true, force: true });
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const [keyFile, flag] = process.argv.slice(2);
  if (!keyFile || (flag !== undefined && flag !== "--test-key")) {
    console.error("usage: node make-install-scripts.mjs PUBLIC_KEY_FILE [--test-key]");
    process.exit(2);
  }
  const testKey = flag === "--test-key";
  const table = {};
  for (const [host, program] of Object.entries(hosts.hosts)) {
    const sh = fill("install.sh", program, keyFile, testKey);
    const keyId = /^KEY_ID="([0-9a-f]{32})"$/m.exec(sh)?.[1];
    if (!keyId) throw new Error(`the script of ${host} has no key id`);
    table[host] = { program, keyId, builds: builds(program), levels: levels(), sh, ps1: fill("install.ps1", program, keyFile, testKey) };
  }
  writeFileSync(join(HERE, "install-scripts.json"), `${JSON.stringify(table, null, 1)}\n`);
  const id = Object.values(table)[0].keyId;
  console.log(`install-scripts.json: ${Object.keys(table).join(", ")}; ${testKey ? "TEST key" : "release key"}, key id ${id}`);
}
