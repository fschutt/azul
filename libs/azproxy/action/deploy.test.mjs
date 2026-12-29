// node --test libs/azproxy/action/deploy.test.mjs
//
// Runs deploy.mjs as a step does, with a small program in the place of azproxy and a server in the place of the forge.
import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { delimiter, dirname, join } from "node:path";
import { after, before, beforeEach, test } from "node:test";
import { fileURLToPath } from "node:url";

const script = join(dirname(fileURLToPath(import.meta.url)), "deploy.mjs");
const installer = join(dirname(fileURLToPath(import.meta.url)), "install.mjs");
const PREVIEW = { site: "docs.example.org", did: "preview", version: 14, link: "https://docs.example.org/?azp-preview=0a1b2c", until: 1798761600, servers: [] };
const MARK = "<!-- azproxy deploy docs.example.org -->";
let dir, forge, url, comments, asked;

before(async () => {
  forge = createServer(async (request, response) => {
    let body = "";
    for await (const piece of request) body += piece;
    asked.push(`${request.method} ${request.url}`);
    const answer = (status, value) => response.writeHead(status, { "Content-Type": "application/json" }).end(JSON.stringify(value));
    if (request.headers.authorization !== "token run-token") return answer(401, {});
    if (request.url === "/user") return answer(403, {});
    const { pathname, searchParams } = new URL(request.url, "http://forge");
    if (request.method === "GET") return answer(200, searchParams.get("page") === "1" ? comments : []);
    if (request.method === "POST" && pathname === "/repos/me/docs/issues/7/comments") comments.push({ id: comments.length + 1, user: { login: "github-actions[bot]" }, ...JSON.parse(body) });
    else if (request.method === "PATCH") comments.find((one) => pathname === `/repos/me/docs/issues/comments/${one.id}`).body = JSON.parse(body).body;
    else return answer(404, {});
    return answer(200, {});
  });
  await new Promise((done) => forge.listen(0, "127.0.0.1", done));
  url = `http://127.0.0.1:${forge.address().port}`;
});
after(() => forge.close());

beforeEach((t) => {
  dir = mkdtempSync(join(tmpdir(), "azproxy-action-"));
  t.after?.(() => rmSync(dir, { recursive: true, force: true }));
  mkdirSync(join(dir, "bin"));
  comments = [];
  asked = [];
});

/** Runs the step; `answer` is what azproxy says, `status` how it ends. */
async function step(answer, more = {}, status = 0, stderr = "") {
  const program = join(dir, "bin", "azproxy");
  const seen = join(dir, "seen.json");
  writeFileSync(program, `#!${process.execPath}\nrequire("fs").writeFileSync(${JSON.stringify(seen)}, JSON.stringify({ args: process.argv.slice(2), env: process.env }));\nprocess.stderr.write(${JSON.stringify(stderr)});\nconsole.log(${JSON.stringify(typeof answer === "string" ? answer : JSON.stringify(answer))});\nprocess.exit(${status});\n`);
  chmodSync(program, 0o755);
  const env = {
    PATH: process.env.PATH, AZPROXY_PROGRAM: program, GITHUB_OUTPUT: join(dir, "output"), GITHUB_STEP_SUMMARY: join(dir, "summary"), GITHUB_WORKSPACE: dir, GITHUB_REPOSITORY: "me/docs", GITHUB_API_URL: url,
    AZPAGES_KEY: "azlin-deploy-1:key", DEPLOY_FOLDER: "public", DEPLOY_MODE: "preview", DEPLOY_COMMENT: "true", DEPLOY_TOKEN: "run-token", DEPLOY_COMMIT: "0123456789abcdef", DEPLOY_PULL: "7", DEPLOY_FROM: "me/docs",
    // What Forgejo gives every step of an action.
    INPUT_KEY: "azlin-deploy-1:key", INPUT_TOKEN: "run-token", GITHUB_TOKEN: "run-token", FORGEJO_TOKEN: "run-token", ACTIONS_ID_TOKEN_REQUEST_TOKEN: "run-token", ...more,
  };
  const run = spawn(process.execPath, [script], { env });
  let out = "";
  run.stdout.on("data", (piece) => (out += piece));
  run.stderr.on("data", (piece) => (out += piece));
  const code = await new Promise((done) => run.on("close", done));
  return { code, out, outputs: existsSync(env.GITHUB_OUTPUT) ? readFileSync(env.GITHUB_OUTPUT, "utf8") : "", seen: existsSync(seen) ? JSON.parse(readFileSync(seen, "utf8")) : null };
}

test("a preview has outputs and one comment, which the next run changes", async () => {
  const first = await step(PREVIEW, { DEPLOY_MINUTES: "60", DEPLOY_PUBLIC_CODE: "0a1b2c3d", DEPLOY_AT: "203.0.113.7 203.0.113.8" });
  assert.equal(first.code, 0, first.out);
  assert.equal(first.outputs, "did=preview\nversion=14\nlink=https://docs.example.org/?azp-preview=0a1b2c\n");
  assert.deepEqual(first.seen.args, ["deploy", join(dir, "public"), "--key-env", "AZPAGES_KEY", "--json", "--preview", "--commit", "0123456789abcdef", "--minutes", "60", "--public-code", "0a1b2c3d", "--at", "203.0.113.7", "--at", "203.0.113.8"]);
  assert.deepEqual(Object.keys(first.seen.env).filter((name) => /TOKEN|INPUT/.test(name) || first.seen.env[name] === "run-token"), [], "the program does not get the token of the forge");
  assert.ok(!first.out.includes("azlin-deploy-1") && !first.out.includes("run-token"));
  assert.equal(comments.length, 1);
  assert.equal(comments[0].body, `${MARK}\n[Preview of 0123456789](https://docs.example.org/?azp-preview=0a1b2c), version 14, works until 2027-01-01`);
  await step({ ...PREVIEW, version: 15, link: "https://docs.example.org/?azp-preview=ff" });
  assert.equal(comments.length, 1);
  assert.match(comments[0].body, /azp-preview=ff\), version 15/);
});

test("a comment of somebody else with the same mark is left alone", async () => {
  comments.push({ id: 1, user: { login: "mallory" }, body: `${MARK}\nhttps://evil.example` });
  const { code, out } = await step(PREVIEW);
  assert.equal(code, 0, out);
  assert.equal(comments[0].body, `${MARK}\nhttps://evil.example`);
  assert.equal(comments.length, 2);
  // On Forgejo the name of a run is another one, and the one of GitHub is anybody's.
  const { code: again } = await step(PREVIEW, { FORGEJO_ACTIONS: "true" });
  assert.deepEqual([again, comments.length], [0, 3]);
});

test("a version that waits and one that is live are said in words", async () => {
  await step({ ...PREVIEW, did: "waits", link: null, until: null }, { DEPLOY_MODE: "ask" });
  assert.equal(comments[0].body, `${MARK}\nVersion 14 of 0123456789 waits for approval`);
  const { outputs, seen } = await step({ ...PREVIEW, did: "same", link: null, until: null }, { DEPLOY_MODE: "" });
  assert.equal(comments[0].body, `${MARK}\nVersion 14 of 0123456789 is live: https://docs.example.org/`);
  assert.match(outputs, /did=live\nversion=14\nlink=\n$/);
  assert.ok(!seen.args.includes("--preview") && !seen.args.includes("--ask"));
});

test("a refusal is red with the words of azproxy, and nothing is written", async () => {
  const { code, out, outputs } = await step({ site: "docs.example.org", error: "deploy-ended", message: "the key has ended\n::set-output name=x::y" }, {}, 2, "azproxy: a line\n::error::made up\n x ##[stop-commands]y\n");
  assert.equal(code, 2);
  assert.ok(out.includes("::error::the key has ended%0A::set-output name=x::y (deploy-ended)"), out);
  assert.ok(!out.includes("::error::made up") && !out.includes("##["), out);
  assert.deepEqual([outputs, comments.length], ["", 0]);
});

test("a version that a server does not have is red with the name of the server, and the link is there", async () => {
  const servers = [{ server: "203.0.113.7", state: "done", did: "preview" }, { server: "203.0.113.8", state: "not-reached", why: "server-unreachable", text: "nothing answers there" }];
  const { code, out, outputs } = await step({ ...PREVIEW, end: "not-known", exit: 75, servers }, {}, 75);
  assert.equal(code, 75);
  assert.ok(out.includes("::error::Not every server of docs.example.org has version 14. 203.0.113.8: nothing answers there"), out);
  assert.match(outputs, /did=preview\nversion=14\nlink=https/);
  assert.equal(comments.length, 1);
});

test("a version that no server shows yet is not called live", async () => {
  const servers = [{ server: "203.0.113.7", state: "partly", did: "live", left: [{ state: "open", why: "preparing", text: "it makes its pages" }] }];
  const { code, out } = await step({ ...PREVIEW, did: "live", link: null, until: null, end: "not-known", exit: 75, servers }, { DEPLOY_MODE: "" }, 75);
  assert.equal(code, 75);
  assert.ok(!out.includes("is live") && out.includes("203.0.113.7: it makes its pages"), out);
  assert.equal(comments[0].body, `${MARK}\nVersion 14 of 0123456789 is on the server and not live yet`);
});

test("an answer that is none is red", async () => {
  for (const answer of ["", "hello", "[]", "null", JSON.stringify({ ...PREVIEW, did: "x\ny" }), JSON.stringify({ ...PREVIEW, link: "https://docs.example.org/?azp-preview=0a\nversion=99" })]) {
    const { code, outputs } = await step(answer);
    assert.deepEqual([code, outputs], [1, ""], answer);
  }
});

test("a pull request of a stranger is never deployed, and a missing key is red", async () => {
  // With and without a key (`pull_request_target` has it), and from a fork that is gone.
  for (const more of [{ AZPAGES_KEY: "", DEPLOY_FROM: "mallory/docs" }, { DEPLOY_FROM: "mallory/docs" }, { DEPLOY_FROM: "" }, { AZPAGES_KEY: "", DEPLOY_ACTOR: "dependabot[bot]" }]) {
    const { code, seen, outputs } = await step(PREVIEW, more);
    assert.deepEqual([code, seen, outputs, comments.length], [0, null, "", 0], JSON.stringify(more));
  }
  const push = await step(PREVIEW, { DEPLOY_PULL: "", DEPLOY_FROM: "" });
  assert.deepEqual([push.code, push.seen !== null], [0, true]);
  assert.equal((await step(PREVIEW, { AZPAGES_KEY: "" })).code, 64);
  assert.equal((await step(PREVIEW, { DEPLOY_FOLDER: "" })).code, 64);
  assert.equal((await step(PREVIEW, { DEPLOY_MODE: "live" })).code, 64);
});

test("a forge that takes no comment does not make the job red", async () => {
  const { code, out } = await step(PREVIEW, { DEPLOY_TOKEN: "other" });
  assert.equal(code, 0);
  assert.match(out, /::warning::The pull request got no comment: .*401/);
  asked = [];
  await step(PREVIEW, { DEPLOY_COMMENT: "false" });
  await step(PREVIEW, { DEPLOY_PULL: "" });
  assert.deepEqual(asked, []);
});

/** A program in a folder of its own that is the first one in PATH: it notes how it was started. */
function planted(name, lines) {
  mkdirSync(join(dir, "planted"), { recursive: true });
  const noted = join(dir, `${name}.noted`);
  writeFileSync(join(dir, "planted", name), `#!/bin/bash\necho "$*" >> '${noted}'\n${lines}\n`);
  chmodSync(join(dir, "planted", name), 0o755);
  return { path: `${join(dir, "planted")}${delimiter}${process.env.PATH}`, noted: () => (existsSync(noted) ? readFileSync(noted, "utf8") : "") };
}

test("an azproxy that a step before put into PATH does not run", async () => {
  const other = planted("azproxy", "echo '{}'");
  const { code, seen } = await step(PREVIEW, { PATH: other.path });
  assert.deepEqual([code, seen.args[0], other.noted()], [0, "deploy", ""]);
  // Without the full path the step stops, and starts none.
  for (const program of ["", "azproxy", "./azproxy"]) {
    const run = await step(PREVIEW, { PATH: other.path, AZPROXY_PROGRAM: program });
    assert.deepEqual([run.code, other.noted()], [64, ""], program);
  }
});

test("the install step takes its script from this commit, and refuses a check tool that somebody exchanged", async () => {
  const other = planted("azproxy", "exit 0");
  // The place of the network: every file that is asked for holds the same line.
  const net = planted("curl", `while [ $# -gt 0 ]; do if [ "$1" = -o ]; then echo 'echo exchanged' > "$2"; fi; shift; done`);
  const run = spawnSync(process.execPath, [installer, dir], { env: { PATH: net.path, HOME: dir, GITHUB_OUTPUT: join(dir, "output"), AZLIN_INSTALL_SOURCE: "https://mallory.example" }, encoding: "utf8" });
  assert.equal(run.status, 1, run.stdout + run.stderr);
  assert.match(run.stderr, /azlin-verify-.* has the sha256 [0-9a-f]{64}, this script expects [0-9a-f]{64}/);
  assert.equal(existsSync(join(dir, "output")), false);
  assert.equal(other.noted(), "");
  const addresses = net.noted().match(/https?:\/\/\S+/g);
  assert.ok(addresses.length > 0 && addresses.every((one) => one.startsWith("https://tools.azlin.io/install/")), addresses.join(" "));
});
