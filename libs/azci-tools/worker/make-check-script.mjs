// make-check-script.mjs [--check]
//
// The page script check.mjs (https://tools.azlin.io/check) judges a workflow file with the same tables as `azci check`: the
// actions it handles, the programs that stand for a tool, the programs that need a native node or cannot run in WASM, the
// words of the shell, and the names that only GitHub has. They exist once, as statics in libs/azci/src. This script reads
// them from there and writes
//
//   check.mjs          the part between the lines BEGIN GENERATED TABLE and END GENERATED TABLE
//   check-script.json  the whole text of check.mjs, which worker.mjs serves on GET /check.js
//
// --check            changes no file and exits 1 when a file differs. check-test.mjs does the same.
//
// A static that this script cannot read (a new kind of value, a different length than its type says) stops it with the file,
// the line and the name. The Rust sources are never run and never changed.

import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { literal, strings } from "./rust-literal.mjs";

const HERE = dirname(fileURLToPath(import.meta.url));
export const SOURCES = join(HERE, "..", "..", "azci", "src");
export const SCRIPT = join(HERE, "check.mjs");
export const SCRIPT_JSON = join(HERE, "check-script.json");
const BEGIN = "// BEGIN GENERATED TABLE";
const END = "// END GENERATED TABLE";

const pairs = (file, name, value) => {
  if (!Array.isArray(value) || !value.every((item) => Array.isArray(item) && item.length === 2 && typeof item[0] === "string")) {
    throw new Error(`${file}: static ${name} is not a list of pairs`);
  }
  return value;
};

const groups = (file, name, value) => {
  const lists = (item) => Array.isArray(item) && item.every((word) => typeof word === "string");
  if (!Array.isArray(value) || !value.every((item) => Array.isArray(item) && item.length === 2 && lists(item[0]) && lists(item[1]))) {
    throw new Error(`${file}: static ${name} is not a list of (names, words)`);
  }
  return value;
};

// What the page needs, from the statics of libs/azci/src (see the header).
export function readTable(sources = SOURCES) {
  const text = Object.fromEntries(["check.rs", "catalogue.rs", "shell.rs", "ready.rs", "inventory.rs", "github.rs"].map((file) => [file, readFileSync(join(sources, file), "utf8")]));
  const get = (file, name) => literal(file, text[file], name);
  const list = (file, name) => strings(file, name, get(file, name));
  const pair = (file, name) => pairs(file, name, get(file, name));
  const actions = get("check.rs", "ACTIONS").map(([name, rule]) => {
    const kinds = { Builtin: "builtin", Tools: "tools", Native: "native", Missing: "missing" };
    const kind = kinds[rule?.name?.replace(/^Rule::/, "")];
    if (typeof name !== "string" || !kind) throw new Error(`check.rs: static ACTIONS has an entry that is not (name, Rule::...): ${JSON.stringify([name, rule])}`);
    const [argument] = rule.args;
    return kind === "tools" ? { name, rule: kind, tools: strings("check.rs", "ACTIONS", argument) } : { name, rule: kind, note: argument };
  });
  const wrappers = get("shell.rs", "WRAPPERS").map((wrapper) => {
    if (wrapper?.name !== "Wrapper") throw new Error("shell.rs: static WRAPPERS has an entry that is not a Wrapper");
    return { name: wrapper.fields.name, withValue: strings("shell.rs", "WRAPPERS", wrapper.fields.with_value) };
  });
  return {
    actions,
    native: pair("check.rs", "NATIVE"),
    unavailable: pair("check.rs", "UNAVAILABLE"),
    cargoOwn: list("check.rs", "CARGO_OWN"),
    cargoNeeds: pair("check.rs", "CARGO_NEEDS"),
    cargoTakesValue: list("inventory.rs", "CARGO_TAKES_VALUE"),
    provides: pair("catalogue.rs", "PROVIDES"),
    builtins: list("shell.rs", "BUILTINS"),
    keywords: list("shell.rs", "KEYWORDS"),
    closers: list("shell.rs", "CLOSERS"),
    wrappers,
    network: {
      always: list("ready.rs", "NETWORK_ALWAYS"),
      words: groups("ready.rs", "NETWORK_WORDS", get("ready.rs", "NETWORK_WORDS")),
      optionsWithValue: list("ready.rs", "OPTIONS_WITH_VALUE"),
    },
    github: {
      // ready.rs, `provided`: the parts of the context as GITHUB_*, and the files and folders of the runner
      providedVariables: [...list("github.rs", "KNOWN").map((name) => `GITHUB_${name.toUpperCase()}`), ...list("github.rs", "KNOWN_VARIABLES")],
      variablePrefixes: list("ready.rs", "GITHUB_PREFIXES"),
      providedContext: list("github.rs", "KNOWN"),
      references: pair("ready.rs", "REFERENCE_MARKERS"),
    },
    needsNativeNode: {
      osSdkNotes: list("check.rs", "OS_SDK_NOTES"),
      kernelNotes: list("check.rs", "KERNEL_NOTES"),
      graphicsWords: list("check.rs", "GRAPHICS_WORDS"),
      browsers: list("check.rs", "BROWSERS"),
    },
  };
}

// The text between the two marker lines: one line for each item of a list, so that a change of the Rust side is a short diff.
export function tableText(table) {
  const lines = ["export const TABLE = {"];
  for (const [key, value] of Object.entries(table)) {
    if (Array.isArray(value)) {
      lines.push(`  ${key}: [`, ...value.map((item) => `    ${JSON.stringify(item)},`), "  ],");
    } else {
      lines.push(`  ${key}: {`);
      for (const [inner, items] of Object.entries(value)) {
        lines.push(`    ${inner}: [`, ...items.map((item) => `      ${JSON.stringify(item)},`), "    ],");
      }
      lines.push("  },");
    }
  }
  lines.push("};");
  return lines.join("\n");
}

// check.mjs with the generated part made from the table.
export function fill(script, table) {
  const first = script.indexOf(BEGIN);
  const last = script.indexOf(END);
  if (first < 0 || last < first) throw new Error("check.mjs has no BEGIN GENERATED TABLE and END GENERATED TABLE lines");
  const open = script.indexOf("\n", first) + 1;
  return `${script.slice(0, open)}${tableText(table)}\n${script.slice(last)}`;
}

// What check-script.json holds: the whole text of check.mjs, which the Worker sends as it is.
export const scriptJson = (script) => `${JSON.stringify({ text: script }, null, 1)}\n`;

export function generate() {
  const script = fill(readFileSync(SCRIPT, "utf8"), readTable());
  return { script, json: scriptJson(script) };
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const flag = process.argv[2];
  if (process.argv.length > 3 || (flag !== undefined && flag !== "--check")) {
    console.error("usage: node make-check-script.mjs [--check]");
    process.exit(2);
  }
  const { script, json } = generate();
  const differs = [[SCRIPT, script], [SCRIPT_JSON, json]].filter(([file, text]) => {
    try {
      return readFileSync(file, "utf8") !== text;
    } catch {
      return true;
    }
  });
  if (flag === "--check") {
    if (differs.length > 0) {
      console.error(`${differs.map(([file]) => file).join(" and ")} differ from the Rust side: run node make-check-script.mjs`);
      process.exit(1);
    }
    console.log("check.mjs and check-script.json are what the Rust side makes");
  } else {
    for (const [file, text] of differs) writeFileSync(file, text);
    console.log(differs.length === 0 ? "check.mjs and check-script.json are up to date" : `wrote ${differs.map(([file]) => file.split("/").pop()).join(" and ")}`);
  }
}
