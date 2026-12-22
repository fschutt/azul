// node pack.mjs FOLDER WORK: checks php.wasm in FOLDER and writes what is served beside it: php.wasm.br, php.js, LICENSES.txt, SHA256SUMS.
import { createHash } from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import zlib from "node:zlib";

const [out, work] = process.argv.slice(2);
const at = (...parts) => path.join(...parts);
const wasm = fs.readFileSync(at(out, "php.wasm"));

// js/php.js puts back the memory and __stack_pointer between two requests. That is all of the state only while no other global changes
// and nothing writes to the table: look into the file itself.
let p = 8;
const number = () => {
  let value = 0;
  for (let shift = 0; ; shift += 7) {
    const byte = wasm[p++];
    value += (byte & 127) * 2 ** shift;
    if (byte < 128) return value;
  }
};
let mutable = 0;
while (p < wasm.length) {
  const id = wasm[p++];
  const end = number() + p;
  if (id === 6) {
    for (let n = number(); n > 0; n--) {
      p++; // type
      mutable += wasm[p++];
      while (wasm[p] !== 0x0b) {
        if (![0x41, 0x42].includes(wasm[p])) throw new Error("a global starts with more than a number");
        p++;
        while (wasm[p++] > 127);
      }
      p++;
    }
  }
  p = end;
}
const module = new WebAssembly.Module(wasm);
if (mutable !== 1 || !WebAssembly.Module.exports(module).some(({ name }) => name === "__stack_pointer")) {
  throw new Error(`php.wasm has ${mutable} globals that change; js/php.js puts back one, __stack_pointer.`);
}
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
const names = ["LICENSES.txt", "php.js", "php.wasm", "php.wasm.br"];
fs.writeFileSync(at(out, "SHA256SUMS"), names.map((name) => `${createHash("sha256").update(fs.readFileSync(at(out, name))).digest("hex")}  ${name}\n`).join(""));
for (const name of names) console.log(name, fs.statSync(at(out, name)).size);
console.log("php.js.br", pack(js).length);
