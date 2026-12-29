// The first step of action.yml: installs azproxy into a new folder and gives its full path to the next step. `node install.mjs FOLDER`
//
// The install script is made here from the files of the commit that the job named with `uses:`, the same way the Worker of proxy.azlin.io makes the
// one it serves (libs/azci-tools/worker/make-install-scripts.mjs). So the public key of the release and the SHA-256 of the program that checks the
// signature are the ones of that commit, and whoever could change the script on the server changes nothing in this job.
//
// An azproxy that is in PATH already is not taken: any step before this one can put a program of that name there, and it would get the deploy key.
import { spawnSync } from "node:child_process";
import { appendFileSync, existsSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const top = join(dirname(fileURLToPath(import.meta.url)), "..", "..", "..");

function fail(text) {
  console.log(`::error::${text}`);
  process.exit(1);
}

if (!process.argv[2]) fail("install.mjs FOLDER");
if (!existsSync(join(top, "libs/azci-tools/install/install.sh"))) fail("this action needs its whole repository: name it as <owner>/<repository>/libs/azproxy/action@<commit>");
const { fill } = await import("../../azci-tools/worker/make-install-scripts.mjs");
const script = fill("install.sh", "azproxy", join(top, "scripts/release_custody/release_public_key_suite3.hex"), false);
const id = readFileSync(join(top, "libs/azci-tools/install/release-key-id"), "utf8").trim();
if (!script.includes(`KEY_ID="${id}"\n`)) fail(`the key in this commit is not the one with the id ${id}`);

const place = mkdtempSync(join(resolve(process.argv[2]), "azproxy-"));
writeFileSync(join(place, "install.sh"), script);
// A step before this one may have set a variable of the script, for example an older manifest to be accepted.
const env = Object.fromEntries(Object.entries(process.env).filter(([name]) => !/^INPUT_|TOKEN|^AZLIN_/.test(name)));
const run = spawnSync("bash", [join(place, "install.sh")], { env: { ...env, AZLIN_INSTALL_DIR: join(place, "bin") }, stdio: ["ignore", "inherit", "inherit"] });
const program = join(place, "bin", "azproxy");
if (run.status !== 0 || !existsSync(program)) fail(`azproxy was not installed (${run.error?.message ?? run.status})`);
if (process.env.GITHUB_OUTPUT) appendFileSync(process.env.GITHUB_OUTPUT, `program=${program}\n`);
