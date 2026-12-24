// Tests of the page script check.mjs and of the way it is made from the Rust side of `azci check`.
//
//   node check-test.mjs
//
// It needs no store and no network: the tools of the store are a small list made here. The fixtures are in check-fixtures/. The
// last line says how many checks ran.

import assert from "node:assert/strict";
import { copyFileSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import {
  LIMITS,
  STATES,
  TABLE,
  YamlError,
  blockerText,
  checkWorkflow,
  classify,
  githubVariables,
  readYaml,
  reportText,
  scriptCommands,
  showReport,
  start,
  storeOf,
  summaryText,
} from "./check.mjs";
import { SCRIPT, SCRIPT_JSON, SOURCES, fill, generate, readTable } from "./make-check-script.mjs";

let checks = 0;
// The reader makes mappings without a prototype (a key such as __proto__ is a key); they are compared as plain objects.
const plain = (value) =>
  Array.isArray(value)
    ? value.map(plain)
    : value !== null && typeof value === "object" && !(value instanceof Map)
      ? Object.fromEntries(Object.entries(value).map(([key, item]) => [key, plain(item)]))
      : value;
const eq = (actual, expected, what) => {
  assert.deepEqual(plain(actual), plain(expected), what);
  checks += 1;
};
const yes = (value, what) => {
  assert.ok(value, what);
  checks += 1;
};
const fixture = (name) => readFileSync(join(fileURLToPath(new URL("./check-fixtures/", import.meta.url)), name), "utf8");

// The tools of the store, as GET /v1/index.json lists them (one row for each tool and platform).
const rows = (names) => ({ tools: names.map(([name, version]) => ({ name, version, target: "-" })), tables: { artifacts: { rows: [] } } });
const store = storeOf(
  rows([
    ["azci-bash", "5.2.1"],
    ["coreutils", "9.5"],
    ["grep", "3.11"],
    ["git", "2.51.0"],
    ["curl", "8.4.0"],
    ["tar", "1.35"],
    ["cargo", "1.100.1"],
    ["rustc", "1.100.1"],
    ["python", "3.13.1"],
    ["node", "22.1"],
    ["node-tools", "1.1.0"],
    ["jq", "1.7"],
  ]),
);

// --- the table is the Rust side: the page cannot say something else than `azci check`
{
  const made = generate();
  eq(readFileSync(SCRIPT, "utf8") === made.script, true, "check.mjs holds the table of the Rust side (run node make-check-script.mjs)");
  eq(readFileSync(SCRIPT_JSON, "utf8") === made.json, true, "check-script.json holds the text of check.mjs (run node make-check-script.mjs)");
  eq(JSON.parse(JSON.stringify(TABLE)), readTable(), "the table of the script is the table read from libs/azci/src");
  eq(JSON.parse(made.json).text, readFileSync(SCRIPT, "utf8"), "the Worker serves the script as it is");
  yes(TABLE.actions.length > 20 && TABLE.provides.length > 10 && TABLE.native.length > 10 && TABLE.builtins.includes("echo"), "the table is not empty");
  yes(TABLE.github.references.some(([name, kind]) => name === "secrets" && kind === "secret"), "the names of GitHub are in the table");
  yes(TABLE.network.always.includes("curl") && TABLE.network.words.some(([names]) => names.includes("npm")), "the network programs are in the table");

  // A change of the Rust side that the script does not follow is found: a new native program, with and without the new length.
  const folder = mkdtempSync(join(tmpdir(), "check-sources-"));
  try {
    for (const file of readdirSync(SOURCES).filter((name) => ["check.rs", "catalogue.rs", "shell.rs", "ready.rs", "inventory.rs", "github.rs"].includes(name))) {
      copyFileSync(join(SOURCES, file), join(folder, file));
    }
    const text = readFileSync(join(folder, "check.rs"), "utf8");
    const extra = '    ("defaults", "preferences: a Mac node"),\n    ("newtool", "a new program: a Mac node"),\n';
    assert.ok(text.includes('    ("defaults", "preferences: a Mac node"),\n'));
    writeFileSync(join(folder, "check.rs"), text.replace('    ("defaults", "preferences: a Mac node"),\n', extra));
    assert.throws(() => readTable(folder), /NATIVE says 25 items and 26 were read/);
    checks += 1;
    writeFileSync(join(folder, "check.rs"), text.replace('    ("defaults", "preferences: a Mac node"),\n', extra).replace("static NATIVE: [(&str, &str); 25]", "static NATIVE: [(&str, &str); 26]"));
    const changed = readTable(folder);
    yes(changed.native.some(([name]) => name === "newtool"), "a new entry is read");
    yes(JSON.stringify(changed) !== JSON.stringify(TABLE), "the changed Rust side differs from the table of the script");
    yes(fill(readFileSync(SCRIPT, "utf8"), changed) !== readFileSync(SCRIPT, "utf8"), "the changed table makes a different script");
    writeFileSync(join(folder, "ready.rs"), "// no statics here\n");
    assert.throws(() => readTable(folder), /ready\.rs: there is no static/);
    checks += 1;
  } finally {
    rmSync(folder, { recursive: true, force: true });
  }
}

// --- YAML
{
  const doc = readYaml(`# a workflow
name: demo   # the name
on:
  push:
    branches: [main, 'release/*']
  workflow_dispatch: {}
env:
  A: "one\\ntwo"
  B: 'it''s'
  C: plain text that goes
    on a second line
jobs:
  one:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - name: Literal
        run: |
          echo a
            echo b

          echo c
      - name: Folded
        run: >-
          one
          two

          three
      - run: echo "x: y"
        env: { K: v, L: "w, z" }
    needs:
    - base
    - other
`);
  eq(doc.name, "demo", "a comment after a value");
  eq(doc.on.push.branches, ["main", "release/*"], "a flow list with a quoted item");
  eq(Object.keys(doc.on.workflow_dispatch), [], "an empty flow mapping");
  eq(doc.env.A, "one\ntwo", "an escape in a double quoted text");
  eq(doc.env.B, "it's", "a doubled quote in a single quoted text");
  eq(doc.env.C, "plain text that goes on a second line", "a plain text on two lines");
  eq(doc.jobs.one.steps[0].uses, "actions/checkout@v4", "a mapping in a list item");
  eq(doc.jobs.one.steps[1].run, "echo a\n  echo b\n\necho c\n", "a literal text keeps its lines and its deeper indent");
  eq(doc.jobs.one.steps[2].run, "one two\nthree", "a folded text with its chomp");
  eq(doc.jobs.one.steps[3].run, 'echo "x: y"', "a colon inside a plain text");
  eq({ ...doc.jobs.one.steps[3].env }, { K: "v", L: "w, z" }, "a flow mapping with a quoted value");
  eq(doc.jobs.one.needs, ["base", "other"], "a list at the indent of its key");
  eq(readYaml("a:\n"), { a: null }, "a key with no value");
  eq(readYaml(""), null, "an empty file");
  eq(readYaml("\uFEFFa: 1\n"), { a: "1" }, "a file that starts with a byte order mark");
  eq(readYaml("---\na: 1\n"), { a: "1" }, "a start of document");
  eq(readYaml("- a\n- - b\n  - c\n- d: e\n  f: g\n"), ["a", ["b", "c"], { d: "e", f: "g" }], "lists in lists and mappings in lists");
  eq(readYaml("k: [a,\n  b]\n"), { k: ["a", "b"] }, "a flow list on two lines");
  eq(readYaml("k: 'a\n  b'\n"), { k: "a b" }, "a quoted text on two lines");

  const line = (text) => {
    try {
      readYaml(text);
    } catch (error) {
      assert.ok(error instanceof YamlError, "an error of the reader");
      return error.line;
    }
    return assert.fail(`not an error: ${JSON.stringify(text)}`);
  };
  eq(line("a: 1\n\tb: 2\n"), 2, "a tab");
  eq(line("a: 1\na: 2\n"), 2, "a key twice");
  eq(line("a: &x 1\n"), 1, "an anchor");
  eq(line("a: *x\n"), 1, "an alias");
  eq(line("a: !tag 1\n"), 1, "a tag");
  eq(line("a: 1\n---\nb: 2\n"), 2, "a second document");
  eq(line("a: [1, 2\nb: 3\n"), 1, "a list that is not closed");
  eq(line('a: "x\nb: 1\n'), 1, "a quote that is not closed");
  eq(line("a: b\n  c: d\n  e\nf\n"), 4, "a line that is not a key");
  eq(line("a:\n    b: 1\n  c: 2\n"), 3, "an indent that fits no level");
  const why = (text) => {
    try {
      readYaml(text);
    } catch (error) {
      return error.message;
    }
    return "no error";
  };
  yes(/nested deeper than 32 levels/.test(why(`${"[".repeat(LIMITS.depth + 2)}${"]".repeat(LIMITS.depth + 2)}`)), "lists nested too deep");
  const nested = `${Array.from({ length: LIMITS.depth + 3 }, (_, i) => `${" ".repeat(i * 2)}k${i}:`).join("\n")}\n${" ".repeat((LIMITS.depth + 3) * 2)}v\n`;
  yes(/nested deeper than 32 levels/.test(why(nested)), "mappings nested too deep");
  yes(/more than \d+ lines/.test(why("a: 1\n".repeat(LIMITS.lines + 1))), "a file with too many lines");
}

// --- the shell
{
  const names = (script) => scriptCommands(script).filter((c) => c.kind !== "builtin").map((c) => c.program);
  eq(names("cargo build && cargo test | tee out; echo done"), ["cargo", "cargo", "tee"], "a list and a pipe");
  eq(names("FOO=1 BAR=2 make all"), ["make"], "assignments before a program");
  eq(names("sudo -E env X=1 timeout 10 curl -s x"), ["curl"], "wrappers and their words");
  eq(names("if ! command -v jq > /dev/null; then echo no; fi"), [], "keywords and builtins");
  eq(names("for f in a b; do cat $f; done"), ["cat"], "a loop");
  eq(names("x=$(git rev-parse HEAD) && echo `uname`"), ["git", "uname"], "a substitution and a backtick");
  eq(names("echo 'a; rm -rf x' \"b && c\""), [], "a quoted text is one word");
  eq(names("cat <<EOF > f\nrm -rf /\nEOF\nls"), ["cat", "ls"], "the body of a here-document is data");
  eq(names("cat <<-'EOF'\n\tgit push\n\tEOF\nls"), ["cat", "ls"], "a here-document with tabs");
  eq(names("# no\nls # not me\n"), ["ls"], "a comment");
  eq(names("a() { echo hi; }\na\nfunction b { :; }\nb\nls"), ["ls"], "a function of the script is not a program");
  eq(names("case $x in a) tar x;; b) git y ;; esac"), ["tar", "git"], "the commands of a case");
  eq(names("ls \\\n  -la"), ["ls"], "a line that goes on");
  eq(names("(cd x && make)"), ["make"], "a subshell");
  eq(names("arr=(a b c); ls ${arr[@]}"), ["ls"], "an array is data");
  eq(names("while read -r l; do echo $l; done < f"), [], "a loop that reads");
  eq(names("[[ -f a && -f b ]] && ls"), ["ls"], "a test with && inside");
  eq(scriptCommands("$CMD x").map((c) => c.kind), ["dynamic"], "a program that is made up when the script runs");
  eq(scriptCommands("${{ matrix.x }} build").map((c) => c.kind), ["dynamic"], "a program from an expression");
  eq(scriptCommands("x".repeat(LIMITS.script + 1)).map((c) => c.kind), ["dynamic"], "a script over the limit is not read");
  eq(scriptCommands(`${"ls\n".repeat(LIMITS.commands + 5)}`).length, LIMITS.commands, "the commands of a script are capped");
  eq(githubVariables("echo $GITHUB_RUN_NUMBER ${RUNNER_DEBUG}/a $GITHUB_SHA $GITHUB_STEP_SUMMARY ${RUNNER_TEMP}/b ${GITHUB_TRIGGERING_ACTOR:-} $HOME"), ["GITHUB_RUN_NUMBER", "RUNNER_DEBUG"], "the variables that only GitHub sets");
  eq(classify("secrets.NPM_TOKEN"), { kind: "secret", what: "NPM_TOKEN" }, "a secret");
  eq(classify("github.run_number"), { kind: "context", what: "github.run_number" }, "a context of GitHub");
  eq(classify("github.sha"), null, "a context that a run has");
  eq(classify("matrix.os"), null, "a name of the job itself");
}

// --- the fixtures
const read = (name, tools = store) => checkWorkflow(fixture(name), tools);
const state = (report, key) => report.jobs.find((job) => job.key === key)?.state;
{
  const repo = read("repo-workflow.yml");
  eq(repo.diagnostics, [], "the repository workflow reads without a note");
  eq(repo.jobs.map((job) => [job.key, job.state]), [["deploy", "github"]], "the repository workflow needs its secrets");
  yes(repo.jobs[0].blockers.some((entry) => entry.what === "secrets.CLOUDFLARE_API_TOKEN" && entry.step === null), "a secret of the job is named");
  yes(repo.jobs[0].blockers.some((entry) => entry.step === 4 && entry.what === "npx"), "the step that reaches the network is named");

  eq(state(read("unknown-tool.yml"), "lint"), "ready", "cargo fmt has its rustfmt from the package of rustc");
  const unknown = read("unknown-tool.yml", storeOf(rows([["bash", "1"], ["cargo", "1.100.1"], ["coreutils", "1"]])));
  eq(unknown.jobs.map((job) => [job.key, job.state]), [["lint", "tool"], ["odd", "tool"]], "a tool that the store does not have");
  const odd = unknown.jobs[1].blockers.map((entry) => [entry.step, entry.what, entry.kind]);
  eq(odd, [[2, "frobnicate", "tool"], [3, "some-org/market-action", "tool"], [4, "actions/setup-java", "tool"]], "each blocked step is named");
  eq(unknown.jobs[0].blockers[0].what, "rustfmt", "cargo fmt needs rustfmt");
  eq(unknown.jobs[0].tools, [{ name: "cargo", version: "1.100.1" }], "a tool of the store shows its version");
  const withFrobnicate = checkWorkflow(fixture("unknown-tool.yml"), storeOf(rows([["bash", "1"], ["frobnicate", "0.3"], ["cargo", "1"], ["rustfmt", "1"], ["coreutils", "1"]])));
  eq(state(withFrobnicate, "odd"), "tool", "the other blockers stay");
  eq(withFrobnicate.jobs[1].blockers.map((entry) => entry.what), ["some-org/market-action", "actions/setup-java"], "a tool that the store has is not a blocker");
  eq(state(withFrobnicate, "lint"), "ready", "a job with every tool is ready");
  eq(withFrobnicate.jobs[1].tools.find((tool) => tool.name === "frobnicate"), { name: "frobnicate", version: "0.3" }, "the version of the tool");

  const matrix = read("matrix.yml");
  eq(matrix.diagnostics, [], "the matrix file reads without a note");
  const test = matrix.jobs[0];
  eq([test.key, test.cells, test.state], ["test", 6, "native"], "the cells of a matrix: the product, less exclude, plus include");
  const notes = test.blockers.map((entry) => [entry.what, entry.cells]);
  eq(notes.find(([what]) => what === "brew"), ["brew", ["macos-14, stable", "macos-14, beta"]], "a step with an `if:` on the system runs in those cells only");
  eq(notes.find(([what]) => what === "runs-on windows-latest")[1], ["windows-latest, stable"], "the excluded cell is not there");
  eq(notes.find(([what]) => what === "cargo-miri")[1], ["ubuntu-latest, nightly"], "the cell that include added");
  yes(!notes.some(([what]) => what === "docker"), "a step with `if: false` is left out");
  yes(!test.blockers.some((entry) => entry.what.startsWith("github.")), "the expression of the workflow env is known for a push");
  eq(matrix.jobs[1], { ...matrix.jobs[1], key: "only-include", cells: 2, state: "ready", blockers: [] }, "a matrix of include entries only");

  const broken = read("broken-tab.yml");
  eq([broken.jobs, broken.diagnostics], [[], ["the file cannot be read: line 7: a tab indents this line; YAML wants spaces"]], "a file that cannot be read says its line");
  eq(read("broken-quote.yml").diagnostics, ["the file cannot be read: line 7: a quoted text that does not end"], "a quote that is not closed says its line");

  const only = read("github-only.yml");
  eq(only.jobs.map((job) => [job.key, job.state]), [["publish", "github"], ["fetch", "native"]], "secrets and the network");
  eq(only.jobs[0].blockers.map((entry) => entry.what), ["secrets.NPM_TOKEN", "github.run_number"], "what only GitHub has; what a run has is not a blocker");
  eq(only.jobs[1].blockers.map((entry) => entry.what), ["curl", "git clone"], "a command that reaches out; git status stays on the machine");

  const none = read("repo-workflow.yml", null);
  yes(none.diagnostics.some((note) => /list of tools of the store could not be loaded/.test(note)), "without the list of the store the page says so");
  eq(checkWorkflow("jobs:\n  a:\n    runs-on: ubuntu-latest\n    steps:\n      - run: git status\n", null).jobs[0].state, "unsure", "without the list a tool is not decided");

  const text = reportText(unknown);
  yes(text.startsWith("2 jobs: 2 needs a tool the store does not have\n"), "the first line counts the jobs");
  yes(text.includes("step 2 (Run the frobnicator): frobnicate: no tool provides it"), "a blocked step is one sentence");
  yes(text.includes("tools of the store: cargo 1.100.1"), "the versions are in the text");
  eq(blockerText({ step: null, label: "", what: "secrets.X", note: "n", cells: [] }), "job: secrets.X: n", "a blocker of the job");
  eq(summaryText({ jobs: [] }), "no jobs were read", "no jobs");

  // the workflows of this repository, when the checkout has them
  const workflows = fileURLToPath(new URL("../../../.github/workflows/", import.meta.url));
  let readable = 0;
  for (const file of readdirSync(workflows).filter((name) => name.endsWith(".yml"))) {
    const report = checkWorkflow(readFileSync(join(workflows, file), "utf8"), store);
    eq(report.diagnostics.filter((note) => !/not read|skipped/.test(note)), [], `${file}: reads without a note`);
    yes(report.jobs.length > 0 && report.jobs.every((job) => Object.hasOwn(STATES, job.state)), `${file}: every job has a state`);
    readable += 1;
  }
  yes(readable > 0, "the workflows of the repository");
}

// --- classes of things
{
  const one = (steps, runsOn = "ubuntu-latest", extra = "") =>
    checkWorkflow(`jobs:\n  j:\n    runs-on: ${runsOn}\n${extra}    steps:\n${steps}\n`, store).jobs[0];
  eq(one("      - run: ls | sort").state, "ready", "programs of the store");
  eq(one("      - run: brew install x").state, "native", "a program that needs a Mac node");
  eq(one("      - run: bash -c 'ls; brew x'").state, "native", "bash -c is read");
  eq(one("      - run: sh ./x.sh").blockers.map((entry) => entry.what), ["./x.sh"], "a script of the checkout");
  eq(one("      - run: ls", "macos-15").state, "native", "a Mac runner");
  eq(one("      - run: ls", "windows-2022").blockers[0].note, "no Windows node: a job that tests Windows needs a Windows machine", "a Windows runner");
  eq(one("      - run: ls", "[self-hosted, linux]").state, "ready", "a list of labels");
  eq(one("      - run: ls", "mystery").state, "unsure", "a runner that is not known");
  eq(one("      - run: ls", "ubuntu-latest", "    container: rust:1\n").state, "unsure", "a container: only azci has the list of images");
  eq(one("      - run: ls", "ubuntu-latest", "    services:\n      db: { image: postgres }\n").state, "native", "services need docker");
  eq(one("      - run: docker run --rm ubuntu ls").state, "unsure", "docker: only azci has the list of images");
  eq(one("      - run: sudo apt-get install -y libssl-dev").state, "tool", "apt is not in the WASM lane");
  eq(one("      - uses: actions/setup-python@v5\n      - uses: actions/cache@v4").state, "ready", "actions that azci handles");
  eq(one("      - uses: browser-actions/setup-chrome@v1").state, "native", "a browser");
  eq(one("      - uses: ./.github/actions/x").state, "unsure", "an action of the checkout is read by azci check");
  eq(one("      - run: ./scripts/build.sh").state, "unsure", "a script of the checkout is read by azci check");
  eq(one("      - run: $TOOL --version").state, "unsure", "a program made up at run time");
  eq(one("      - run: cargo install cargo-nextest\n      - run: cargo nextest run").blockers.map((entry) => entry.kind), ["native", "unsure"], "a crate that the job installed: cargo install reaches the network, cargo-nextest is not known");
  eq(one("      - run: cargo nextest run").blockers.map((entry) => entry.kind), ["tool"], "a cargo program that no tool provides");
  eq(one("      - run: echo ${{ secrets.TOKEN }}").state, "github", "a secret");
  eq(one("      - run: echo ${{ inputs.x }} ${{ vars.Y }}").blockers.length, 2, "inputs and vars");
  eq(one("      - run: echo ${{ matrix.x }}", "ubuntu-latest", "    strategy:\n      matrix: ${{ fromJSON(needs.a.outputs.m) }}\n").blockers.map((entry) => entry.kind), ["unsure"], "a matrix made up when the run starts");
  eq(one("      - if: github.event_name == 'push'\n        run: brew x").state, "native", "an `if:` on the event is not decided here");
  eq(one("      - if: false\n        run: brew x").state, "ready", "an `if: false` leaves the step out");
  eq(one("      - run: echo 1\n", "ubuntu-latest", "    if: false\n").state, "skipped", "a job with `if: false`");
  eq(one("      - uses: actions/checkout@v4\n        with:\n          repository: other/repo").state, "native", "a checkout of another repository reaches the network");
  eq(one("      - run: pip install x").state, "native", "pip install reaches the network");
  eq(one("      - run: python3 -m pip install x").state, "native", "python -m pip install reaches the network");
  eq(one("      - run: cargo build && git log && npm test && rustup show").state, "ready", "commands that stay on the machine");
  const reusable = checkWorkflow("jobs:\n  a:\n    uses: ./.github/workflows/x.yml\n  b:\n    needs: a\n    if: false\n    runs-on: ubuntu-latest\n    steps:\n      - run: ls\n  c:\n    needs: b\n    runs-on: ubuntu-latest\n    steps:\n      - run: ls\n  d:\n    needs: b\n    if: always()\n    runs-on: ubuntu-latest\n    steps:\n      - run: ls\n", store);
  eq(reusable.jobs.map((job) => [job.key, job.state]), [["a", "unsure"], ["b", "skipped"], ["c", "skipped"], ["d", "ready"]], "a reusable workflow; a job that needs a job that is left out; a status function");
  eq(summaryText(reusable), "4 jobs: 1 ready for the WASM lane, 1 cannot be told from the file alone, 2 left out by an `if:` of the run", "the counts");
}

// --- limits: a file over a limit gets a note, never an error
{
  const big = checkWorkflow(`jobs:\n  a:\n    steps:\n      - run: ls\n#${"x".repeat(LIMITS.bytes)}\n`, store);
  eq([big.jobs, big.diagnostics], [[], ["the file is larger than 2 MiB: it is not read"]], "a file that is too large");
  const jobs = `jobs:\n${Array.from({ length: LIMITS.jobs + 3 }, (_, i) => `  j${i}:\n    runs-on: ubuntu-latest\n    steps:\n      - run: ls\n`).join("")}`;
  const many = checkWorkflow(jobs, store);
  eq([many.jobs.length, many.diagnostics[0]], [LIMITS.jobs, `more than ${LIMITS.jobs} jobs: the first ${LIMITS.jobs} are read`], "more jobs than the limit");
  const steps = checkWorkflow(`jobs:\n  a:\n    runs-on: ubuntu-latest\n    steps:\n${"      - run: ls\n".repeat(LIMITS.steps + 5)}`, store);
  eq(steps.diagnostics[0], `a: more than ${LIMITS.steps} steps: the first ${LIMITS.steps} are read`, "more steps than the limit");
  const axes = Array.from({ length: 4 }, (_, i) => `        a${i}: [1, 2, 3, 4, 5, 6, 7, 8, 9, 10]\n`).join("");
  const cells = checkWorkflow(`jobs:\n  a:\n    runs-on: ubuntu-latest\n    strategy:\n      matrix:\n${axes}    steps:\n      - run: ls\n`, store);
  eq([cells.jobs[0].cells, cells.diagnostics[0]], [LIMITS.cells, `a: the matrix has more than ${LIMITS.cells} cells: the first ${LIMITS.cells} are read`], "a matrix with more cells than the limit");
  // work is counted for each cell: two jobs of 256 cells and 300 steps pass the limit of steps in all
  const axisA = Array.from({ length: 16 }, (_, i) => i).join(", ");
  const heavy = (name) => `  ${name}:\n    runs-on: ubuntu-latest\n    strategy:\n      matrix:\n        a: [${axisA}]\n        b: [${axisA}]\n    steps:\n${"      - run: ls\n".repeat(300)}`;
  const worked = checkWorkflow(`jobs:\n${heavy("one")}${heavy("two")}${heavy("three")}`, store);
  yes(worked.jobs.length === 2 && worked.diagnostics.some((note) => /steps in all/.test(note)), "more steps in all than the limit");
  eq(checkWorkflow("- just\n- a list\n", store).diagnostics, ["the file is not a workflow: it is not a mapping with jobs"], "a file that is not a workflow");
  eq(checkWorkflow("name: x\n", store).diagnostics, ["the file has no jobs: it is not a workflow"], "a file without jobs");
  eq(checkWorkflow("jobs:\n  a: nope\n", store).diagnostics, ["a: the job is not a mapping: it is not read"], "a job that is not a mapping");
  eq(checkWorkflow("jobs:\n  a:\n    steps: 5\n    runs-on: ubuntu-latest\n", store).jobs[0].state, "ready", "steps that are not a list");
  eq(storeOf({ tools: [{ name: "a", version: "1.9" }, { name: "a", version: "1.10" }, { name: "x-install", version: "1", target: "manifest" }, null, 5] }).tools, new Map([["a", "1.10"]]), "the newest version stands; the install files are not tools");
  eq(storeOf(null).tools.size, 0, "no index");
}

// --- the page: the file stays in the page, and the one request is the list of the store
{
  class Element {
    constructor(tag) {
      Object.assign(this, { tag, children: [], textContent: "", value: "", listeners: {}, files: [] });
    }

    append(child) {
      this.children.push(child);
    }

    replaceChildren() {
      this.children = [];
    }

    addEventListener(type, listener) {
      this.listeners[type] = listener;
    }

    text() {
      return [this.textContent, ...this.children.map((child) => child.text())].join("\n");
    }
  }
  const make = () => {
    const elements = Object.fromEntries(["workflow", "file", "result", "check"].map((id) => [id, new Element(id)]));
    return { elements, getElementById: (id) => elements[id], createElement: (tag) => new Element(tag) };
  };
  const secret = "SECRET-WORKFLOW-TEXT";
  const calls = [];
  const answers = (ok) => async (...args) => {
    calls.push(args);
    return { ok, json: async () => rows([["bash", "5.2"], ["coreutils", "9.5"]]) };
  };
  const doc = make();
  start(doc, answers(true));
  doc.elements.workflow.value = `name: ${secret}\njobs:\n  a:\n    runs-on: ubuntu-latest\n    steps:\n      - run: echo hi\n`;
  await doc.elements.check.listeners.click();
  await doc.elements.check.listeners.click();
  eq(calls, [["/v1/index.json"]], "the list of the store is asked once, with no body and no options");
  yes(!JSON.stringify(calls).includes(secret), "the file is not in a request");
  yes(doc.elements.result.text().includes("1 job: 1 ready for the WASM lane") && doc.elements.result.text().includes("bash 5.2") === false, "the result is shown");

  const failed = make();
  start(failed, answers(false));
  failed.elements.workflow.value = "jobs:\n  a:\n    runs-on: ubuntu-latest\n    steps:\n      - run: ls\n";
  await failed.elements.check.listeners.click();
  yes(failed.elements.result.text().includes("could not be loaded"), "a list that cannot be loaded is said");

  const picked = make();
  start(picked, answers(true));
  picked.elements.file.files = [{ size: 10, text: async () => `jobs:\n  a:\n    runs-on: ubuntu-latest\n    steps:\n      - run: ls\n  b:\n    runs-on: macos-14\n    steps:\n      - run: ls\n` }];
  await picked.elements.file.listeners.change();
  yes(picked.elements.workflow.value.includes("macos-14") && picked.elements.result.text().includes("1 needs a native node"), "a file chosen from the disk is read in the page");
  picked.elements.file.files = [{ size: LIMITS.bytes + 1, text: async () => assert.fail("a file over the limit is not read") }];
  await picked.elements.file.listeners.change();
  yes(picked.elements.result.text().includes("larger than 2 MiB"), "a file over the limit is said");

  const shown = make();
  showReport(shown, shown.elements.result, { jobs: [], diagnostics: ["<script>alert(1)</script>"] });
  eq(shown.elements.result.children.at(-1).children[0].textContent, "<script>alert(1)</script>", "text of the file goes in as text");
}

// --- the Worker: the page and the script are fixed texts, the same for every caller
{
  const { default: worker } = await import("./worker.mjs");
  const hosts = JSON.parse(readFileSync(fileURLToPath(new URL("../install/hosts.json", import.meta.url)), "utf8")).hosts;
  const installHost = Object.entries(hosts).find(([, program]) => program === "azci")[0];
  const env = { LIMITER: { limit: async () => ({ success: true }) } };
  const ctx = { waitUntil: () => {} };
  const get = (path, init = {}) => worker.fetch(new Request(`https://tools.azlin.io${path}`, init), env, ctx);

  const page = await get("/check");
  eq(page.status, 200, "GET /check");
  eq(page.headers.get("content-type"), "text/html; charset=utf-8", "the page is html");
  eq(page.headers.get("x-content-type-options"), "nosniff", "the page is not sniffed");
  eq(page.headers.get("set-cookie"), null, "the page sets no cookie");
  const policy = page.headers.get("content-security-policy");
  yes(/^default-src 'none'; script-src 'self'; connect-src 'self'/.test(policy) && policy.includes("frame-ancestors 'none'"), "the page runs its own script and asks its own host only");
  const html = await page.text();
  yes(html.includes('<script type="module" src="/check.js"></script>') && html.includes('id="check-page"'), "the page loads the script");
  yes(![...html.matchAll(/<script\b[^>]*>/g)].some((tag) => !tag[0].includes('src="/check.js"')), "no other script, no inline script");
  yes([...html.matchAll(/\b(?:href|src)="([^"]*)"/g)].every((found) => found[1].startsWith("/")), "no link to another site");
  yes(!/\son[a-z]+\s*=/i.test(html) && !/javascript:/i.test(html) && !/<(link|img|iframe|object|embed|form)\b/i.test(html), "no handler, no loaded file");
  for (const text of [
    "stays in your browser",
    "azci check gives the exact answer",
    `<pre>curl -fsSL https://${installHost}/install.sh | bash</pre>`,
    `<pre>irm https://${installHost}/install.ps1 | iex</pre>`,
    "<pre>azci check .github/workflows/ci.yml</pre>",
    ...Object.values(STATES).slice(0, 5),
  ]) {
    yes(html.includes(text), `the page says "${text}"`);
  }
  const script = await get("/check.js");
  eq([script.status, script.headers.get("content-type"), script.headers.get("x-content-type-options")], [200, "text/javascript; charset=utf-8", "nosniff"], "GET /check.js");
  eq(await script.text(), readFileSync(SCRIPT, "utf8"), "the Worker sends check.mjs as it is");
  eq(((await (await get("/check.js")).text()).match(/\bfetch\(/g) ?? []).length, 0, "the script calls no fetch itself: the page gives it the one it may use");
  const origin = (await (await get("/check.js")).text()).match(/https?:\/\/[^\s"'`)]+/g) ?? [];
  eq(origin.filter((url) => !url.startsWith("https://tools.azlin.io/")), [], "the script names no other host");
  for (const method of ["POST", "PUT", "DELETE"]) eq((await get("/check", { method, body: "<x>" })).status, 405, `${method} /check`);
  eq((await get("/check/")).status, 404, "a path that is not the page is not the page");
}

console.log(`check-test: ok, ${checks} checks; the table is the Rust side of azci check (${TABLE.actions.length} actions, ${TABLE.provides.length} tools, ${TABLE.native.length + TABLE.unavailable.length} programs that are not for WASM)`);
