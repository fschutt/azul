// The second step of action.yml: runs `azproxy deploy` with the key of the job, hands the answer to the later steps, and keeps one comment on the
// pull request. For GitHub and Forgejo, whose API for comments is the same. Needs Node 18 or newer and no package.
import { spawnSync } from "node:child_process";
import { appendFileSync } from "node:fs";
import { isAbsolute, resolve } from "node:path";

const env = process.env;
const MOST_PAGES = 10;

/** For the log of the forge, which reads commands from it (`::name::` and `##[name]`): a text of a server cannot be one. */
const inOneLine = (text) => String(text).replace(/%/g, "%25").replace(/\r/g, "%0D").replace(/\n/g, "%0A");
const plain = (text) => String(text).replace(/::/g, ": :").replace(/##\[/g, "## [");
const warn = (text) => console.log(`::warning::${inOneLine(text)}`);

function fail(text, code) {
  console.log(`::error::${inOneLine(text)}`);
  process.exit(code);
}

/** The answer of azproxy, with nothing in it but what it can be. */
function read(output) {
  let said;
  try {
    said = JSON.parse(output.trim().split("\n").at(-1));
  } catch {
    return null;
  }
  if (!said) return null;
  const like = (value, form) => (form.test(String(value ?? "")) ? String(value) : "");
  return {
    site: like(said.site, /^[a-z0-9.-]{1,253}$/),
    did: like(said.did, /^(preview|waits|live|same)$/),
    version: like(said.version, /^[0-9]{1,16}$/),
    link: like(said.link, /^https:\/\/[a-z0-9.-]+\/\?azp-preview=[0-9a-f]+$/),
    until: Number.isSafeInteger(said.until) ? new Date(said.until * 1000).toISOString().slice(0, 10) : "",
    error: said.error ? `${said.message ?? "azproxy failed"} (${said.error})` : "",
    // Whether one server at least does what `did` says for its visitors: a server that still makes the pages of the version does not.
    there: !Array.isArray(said.servers) || said.servers.length === 0 || said.servers.some((row) => row?.state === "done"),
    // The servers of the site that do not have the version, or of which it is not known.
    without: Array.isArray(said.servers) ? said.servers.filter((row) => row?.state !== "done").map((row) => `${row?.server}: ${row?.text ?? row?.left?.[0]?.text ?? row?.state}`) : [],
  };
}

function words(said) {
  const commit = env.DEPLOY_COMMIT ? ` of ${env.DEPLOY_COMMIT.replace(/[^0-9A-Za-z]/g, "").slice(0, 10)}` : "";
  if (said.link) return `[Preview${commit}](${said.link}), version ${said.version}, works until ${said.until}`;
  if (said.did === "waits") return `Version ${said.version}${commit} waits for approval`;
  if (!said.there) return `Version ${said.version}${commit} is on the server and not live yet`;
  return `Version ${said.version}${commit} is live: https://${said.site}/`;
}

async function api(method, path, body) {
  const answer = await fetch(`${env.GITHUB_API_URL}${path}`, {
    method,
    headers: { Authorization: `token ${env.DEPLOY_TOKEN}`, Accept: "application/json", "Content-Type": "application/json", "User-Agent": "azproxy-deploy" },
    body: body && JSON.stringify(body),
    signal: AbortSignal.timeout(15000),
  });
  if (!answer.ok) throw new Error(`${method} ${path}: ${answer.status}`);
  return answer.json();
}

/** The names that a comment of this token has. Everybody may write the mark into a comment of his own, and could change the link there later. */
async function ownNames() {
  try {
    const name = (await api("GET", "/user")).login;
    if (name) return [name];
  } catch {
    // the token of a run is no user
  }
  // The name that nobody can take on that forge.
  return [env.FORGEJO_ACTIONS ? "forgejo-actions" : env.GITEA_ACTIONS ? "gitea-actions" : "github-actions[bot]"];
}

async function comment(said) {
  const issue = `/repos/${env.GITHUB_REPOSITORY}/issues`;
  const mark = `<!-- azproxy deploy ${said.site} -->`;
  const body = `${mark}\n${words(said)}`;
  const names = await ownNames();
  for (let page = 1; page <= MOST_PAGES; page++) {
    const list = await api("GET", `${issue}/${env.DEPLOY_PULL}/comments?per_page=100&limit=100&page=${page}`);
    const own = list.find((one) => names.includes(one.user?.login) && String(one.body).startsWith(mark));
    if (own) return api("PATCH", `${issue}/comments/${own.id}`, { body });
    if (list.length === 0) break;
  }
  return api("POST", `${issue}/${env.DEPLOY_PULL}/comments`, { body });
}

// First, whatever the key is: `pull_request_target` gives the secrets to a run that may hold the pages of a stranger. A fork that is gone has no name.
if (env.DEPLOY_PULL && env.DEPLOY_FROM !== env.GITHUB_REPOSITORY) {
  console.log("::notice::A pull request from another repository is not deployed.");
  process.exit(0);
}
if (!env.AZPAGES_KEY) {
  if (env.DEPLOY_ACTOR === "dependabot[bot]") {
    console.log("::notice::Dependabot gets no secrets of the repository: nothing was deployed.");
    process.exit(0);
  }
  fail("The deploy key is empty: is the secret set for this repository?", 64);
}
if (!env.DEPLOY_FOLDER) fail("folder is empty", 64);
if (!["", "preview", "ask"].includes(env.DEPLOY_MODE ?? "")) fail("mode is preview or ask", 64);
if (!/^([0-9a-f]{8})?$/.test(env.DEPLOY_PUBLIC_CODE ?? "")) fail("public-code is the eight digits that azproxy package shows", 64);

// The program that install.mjs put there. Found by its name in PATH it could be one that a step before this one made, and it gets the key.
if (!isAbsolute(env.AZPROXY_PROGRAM ?? "")) fail("AZPROXY_PROGRAM is the full path of azproxy", 64);

const args = ["deploy", resolve(env.GITHUB_WORKSPACE ?? ".", env.DEPLOY_FOLDER), "--key-env", "AZPAGES_KEY", "--json"];
if (env.DEPLOY_MODE) args.push(`--${env.DEPLOY_MODE}`);
if (env.DEPLOY_COMMIT) args.push("--commit", env.DEPLOY_COMMIT);
if (env.DEPLOY_MINUTES) args.push("--minutes", env.DEPLOY_MINUTES);
if (env.DEPLOY_PUBLIC_CODE) args.push("--public-code", env.DEPLOY_PUBLIC_CODE);
for (const at of (env.DEPLOY_AT ?? "").split(/[\s,]+/).filter(Boolean)) args.push("--at", at);
const forProgram = Object.fromEntries(Object.entries(env).filter(([name]) => !/^INPUT_|TOKEN/.test(name)));
const run = spawnSync(env.AZPROXY_PROGRAM, args, { env: forProgram, encoding: "utf8", stdio: ["ignore", "pipe", "pipe"], maxBuffer: 8 * 1024 * 1024 });
if (run.error) fail(`azproxy did not run: ${run.error.message}`, 1);
process.stdout.write(plain(run.stderr));
const said = read(run.stdout);
// With a version the deploy reached some of the servers: the link and the outputs are given, and the step is red all the same.
if (run.status !== 0 && (!said?.did || said.error)) fail(said?.error || `azproxy ended with ${run.status}`, run.status || 1);
if (!said?.did || !said.version || !said.site || (said.did === "preview" && !said.link)) fail("azproxy gave an answer that this action does not know", 1);
if (said.did === "same") said.did = "live";

console.log(words(said));
if (env.GITHUB_OUTPUT) appendFileSync(env.GITHUB_OUTPUT, `did=${said.did}\nversion=${said.version}\nlink=${said.link}\n`);
if (env.GITHUB_STEP_SUMMARY) appendFileSync(env.GITHUB_STEP_SUMMARY, `${words(said)}\n`);
if (env.DEPLOY_COMMENT === "true" && env.DEPLOY_PULL && env.DEPLOY_TOKEN) {
  // The version is on the servers: a comment that cannot be written does not make the job red.
  await comment(said).catch((error) => warn(`The pull request got no comment: ${error.message}. On GitHub the job needs "permissions: contents: read, pull-requests: write".`));
}
if (run.status !== 0) fail(`Not every server of ${said.site} has version ${said.version}. ${said.without.join("; ")}`, run.status || 1);
