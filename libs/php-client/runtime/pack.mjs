// node pack.mjs FOLDER WORK: checks php.wasm in FOLDER and writes what is served beside it: php.wasm.br, php.js, LICENSES.txt, SHA256SUMS.
// php-browser is the same four in one file, for the release: `azlin-php-browser 1`, a line `file NAME SIZE` for each, an empty line, their bytes in that order
// (read by Kit::unpack in libs/azproxy/src/package/browser.rs).
import { spawn } from "node:child_process";
import { createHash } from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import { createInterface } from "node:readline";
import zlib from "node:zlib";

const [out, work] = process.argv.slice(2);
const at = (...parts) => path.join(...parts);
const wasm = fs.readFileSync(at(out, "php.wasm"));

// js/php.js puts back the memory and __stack_pointer between two requests. That is all of the state only while no other global changes
// after the start and nothing writes to the table: look into the program itself.
const globals = new Map(); // name -> what is written into it: a constant, or null for anything else
let stack = null;
let written = null;
let current = null;
const tables = [];
const text = spawn(at(work, "tc", "install", "bin", "wasm-dis"), [at(out, "php.wasm"), "-o", "-"], { stdio: ["ignore", "pipe", "ignore"] });
for await (const line of createInterface({ input: text.stdout })) {
  if (written) globals.get(written).push(/^\s+\(i(?:32|64)\.const (-?\d+)\)$/.exec(line)?.[1] ?? null);
  written = null;
  let found;
  if ((found = /^ \(global (\S+) \(mut /.exec(line))) globals.set(found[1], []);
  else if ((found = /^ \(export "__stack_pointer" \(global (\S+?)\)/.exec(line))) stack = found[1];
  else if ((found = /^ \(func (\S+)/.exec(line))) current = found[1];
  else if ((found = /\(global\.set (\S+)$/.exec(line))) written = found[1];
  else if (/\(table\.(set|grow|fill|copy|init)\b/.test(line)) tables.push(current);
}
if (!stack || !globals.get(stack)?.length) throw new Error("php.wasm does not export __stack_pointer.");
for (const [name, values] of globals) {
  // the end and the base of the stack are written by the start code, one constant each
  if (name !== stack && (values.length > 1 || values.includes(null))) throw new Error(`the global ${name} of php.wasm changes; js/php.js does not put it back.`);
}
if (tables.length) throw new Error(`php.wasm writes to its table in ${tables.join(", ")}`);
const module = new WebAssembly.Module(wasm);
const strangers = WebAssembly.Module.imports(module).filter((item) => item.module !== "azl");
if (strangers.length) throw new Error(`php.wasm asks for ${strangers.map(({ module: from, name }) => `${from}.${name}`).join(", ")}`);

const { BROTLI_PARAM_QUALITY, BROTLI_PARAM_LGWIN, BROTLI_PARAM_SIZE_HINT } = zlib.constants;
const pack = (bytes) => zlib.brotliCompressSync(bytes, { params: { [BROTLI_PARAM_QUALITY]: 11, [BROTLI_PARAM_LGWIN]: 24, [BROTLI_PARAM_SIZE_HINT]: bytes.length } });
fs.writeFileSync(at(out, "php.wasm.br"), pack(wasm));
const js = fs.readFileSync(at(import.meta.dirname, "js", "php.js"));
fs.writeFileSync(at(out, "php.js"), js);

const licences = [
  ["PHP 8.3.38 (with the parts its source ships)", "src/php-8.3.38/LICENSE"],
  ["PCRE2 and the other parts of PHP's source", "src/php-8.3.38/README.REDIST.BINS"],
  ["timelib", "src/php-8.3.38/ext/date/lib/LICENSE.rst"],
  ["libmbfl", "src/php-8.3.38/ext/mbstring/libmbfl/LICENSE"],
  ["libxml2 2.15.4", "src/libxml2-2.15.4/Copyright"],
  ["zlib 1.4", "src/zlib-1.4/LICENSE"],
  ["Emscripten 7.0.5", "tc/install/emscripten/LICENSE"],
  ["musl", "tc/install/emscripten/system/lib/libc/musl/COPYRIGHT"],
  ["compiler-rt", "tc/install/emscripten/system/lib/compiler-rt/LICENSE.TXT"],
];
fs.writeFileSync(
  at(out, "LICENSES.txt"),
  licences
    .filter(([name, file]) => {
      if (fs.existsSync(at(work, file))) return true;
      throw new Error(`no licence text of ${name}: ${file}`);
    })
    .map(([name, file]) => `==== ${name} ====\n\n${fs.readFileSync(at(work, file), "utf8").trim()}\n`)
    .join("\n\n"),
);
const parts = ["LICENSES.txt", "php.js", "php.wasm", "php.wasm.br"];
const bytes = parts.map((name) => fs.readFileSync(at(out, name)));
const head = `azlin-php-browser 1\n${parts.map((name, index) => `file ${name} ${bytes[index].length}\n`).join("")}\n`;
fs.writeFileSync(at(out, "php-browser"), Buffer.concat([Buffer.from(head), ...bytes]));
const names = [...parts, "php-browser"];
fs.writeFileSync(at(out, "SHA256SUMS"), names.map((name) => `${createHash("sha256").update(fs.readFileSync(at(out, name))).digest("hex")}  ${name}\n`).join(""));
for (const name of names) console.log(name, fs.statSync(at(out, name)).size);
console.log("php.js.br", pack(js).length);
