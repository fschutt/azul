// Measures the room Worker's signature module under Node (V8, as a Cloudflare Worker is): the size,
// the compile and instantiate times, the first (cold) check, the later (warm) checks, and the
// Web Crypto check of a plain Ed25519 signature for comparison.
//
//   node bench.mjs <module.wasm> <vector file of the `vector` example>

import { readFileSync } from "node:fs";
import { performance } from "node:perf_hooks";
import { brotliCompressSync, gzipSync } from "node:zlib";

const [wasmPath, vectorPath] = process.argv.slice(2);
const bytes = readFileSync(wasmPath);
const fields = new Map(
  readFileSync(vectorPath, "utf8").split("\n").filter((l) => l.includes("=")).map((l) => [l.slice(0, l.indexOf("=")), l.slice(l.indexOf("=") + 1)]),
);
const fromHex = (h) => Uint8Array.from(h.match(/../g) ?? [], (b) => Number.parseInt(b, 16));
const keys = fromHex(fields.get("keys"));
const domain = fromHex(fields.get("domain"));
const message = fromHex(fields.get("message"));
const set = fromHex(fields.get("set"));

const ms = (from) => performance.now() - from;
const stats = (values) => {
  const sorted = [...values].sort((a, b) => a - b);
  const mean = values.reduce((a, b) => a + b, 0) / values.length;
  return `mean ${mean.toFixed(3)} ms, median ${sorted[Math.floor(sorted.length / 2)].toFixed(3)} ms, min ${sorted[0].toFixed(3)} ms, max ${sorted[sorted.length - 1].toFixed(3)} ms (n=${values.length})`;
};
const say = (line) => console.log(line);

say(`node ${process.version}, v8 ${process.versions.v8}, ${process.arch}`);
say(`module: ${bytes.length} bytes, gzip ${gzipSync(bytes, { level: 9 }).length}, brotli ${brotliCompressSync(bytes).length}`);
say(`keys ${keys.length} bytes, set ${set.length} bytes, message ${message.length} bytes`);

let t = performance.now();
const module = new WebAssembly.Module(bytes);
say(`compile (sync): ${ms(t).toFixed(3)} ms`);
say(`imports: ${JSON.stringify(WebAssembly.Module.imports(module))}, exports: ${WebAssembly.Module.exports(module).map((e) => e.name).join(",")}`);

function check(exports, k = keys, d = domain, m = message, s = set) {
  const put = (data) => {
    const p = exports.az_alloc(data.length);
    new Uint8Array(exports.memory.buffer, p, data.length).set(data);
    return p;
  };
  const pk = put(k), pd = put(d), pm = put(m), ps = put(s);
  const result = exports.az_verify_set(pk, k.length, pd, d.length, pm, m.length, ps, s.length);
  for (const [p, len] of [[pk, k.length], [pd, d.length], [pm, m.length], [ps, s.length]]) exports.az_free(p, len);
  return result;
}

// Instantiate cost.
const inst = [];
for (let i = 0; i < 50; i += 1) {
  t = performance.now();
  new WebAssembly.Instance(module, {});
  inst.push(ms(t));
}
say(`instantiate: ${stats(inst)}`);

// The first check of a fresh instance (code not yet compiled by the second tier).
const first = new WebAssembly.Instance(module, {}).exports;
t = performance.now();
const r0 = check(first);
const coldMs = ms(t);
say(`first check of an instance: ${coldMs.toFixed(3)} ms, result ${r0}`);
const cold = [];
for (let i = 0; i < 10; i += 1) {
  const e = new WebAssembly.Instance(module, {}).exports;
  t = performance.now();
  check(e);
  cold.push(ms(t));
}
say(`first check of a new instance, 10 instances: ${stats(cold)}`);

// The later checks of one instance.
const warm = [];
for (let i = 0; i < 200; i += 1) {
  t = performance.now();
  const r = check(first);
  warm.push(ms(t));
  if (r !== 1) throw new Error(`check ${i} gave ${r}`);
}
say(`later checks of one instance: ${stats(warm)}`);
say(`last 100 of them: ${stats(warm.slice(100))}`);

// A set that does not verify (a flipped bit in the ML-DSA signature) costs the same or less.
const broken = Uint8Array.from(set);
broken[broken.length - 3] ^= 1;
const bad = [];
for (let i = 0; i < 50; i += 1) {
  t = performance.now();
  const r = check(first, keys, domain, message, broken);
  bad.push(ms(t));
  if (r !== 0) throw new Error(`broken set gave ${r}`);
}
say(`checks of a broken set: ${stats(bad)}`);
say(`memory after the checks: ${first.memory.buffer.byteLength} bytes`);

// Web Crypto, the check the Worker makes today.
const edPublic = fromHex(fields.get("ed_public"));
const edMessage = fromHex(fields.get("ed_message"));
const edSignature = fromHex(fields.get("ed_signature"));
const edTimes = [];
for (let i = 0; i < 100; i += 1) {
  t = performance.now();
  const key = await crypto.subtle.importKey("raw", edPublic, { name: "Ed25519" }, false, ["verify"]);
  const ok = await crypto.subtle.verify({ name: "Ed25519" }, key, edSignature, edMessage);
  edTimes.push(ms(t));
  if (!ok) throw new Error("the Ed25519 vector does not verify");
}
say(`Web Crypto Ed25519 import and verify: ${stats(edTimes)}`);
