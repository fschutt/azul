// node-rustc.mjs <rustc.wasm> <config.json>: runs the store's rustc.wasm in node (V8) with node:wasi and worker threads.
// config.json: {"args": [...], "env": {...}, "preopens": {"/rust": "<host dir>", "/work": "<host dir>"},
//               "memory": {"initial": pages, "maximum": pages, "shared": true}}
// wasi-threads: the import wasi.thread-spawn starts a worker that instantiates the same module on the same shared memory
// and calls wasi_thread_start(tid, arg). The wasix imports (fd_pipe, proc_spawn3) answer ENOSYS: no child processes here.
// A measurement harness: it is not a product and it keeps no state.
import { WASI } from "node:wasi";
import { Worker, isMainThread, workerData } from "node:worker_threads";
import fs from "node:fs";

const ENOSYS = 52;

function makeImports(cfg, memory, module, spawn) {
  const wasi = new WASI({ version: "preview1", args: ["rustc.wasm", ...cfg.args], env: cfg.env, preopens: cfg.preopens, returnOnExit: true });
  const imports = { ...wasi.getImportObject(), env: { memory } };
  for (const imp of WebAssembly.Module.imports(module)) {
    if (imp.module === "wasix_32v1") {
      imports.wasix_32v1 = imports.wasix_32v1 || {};
      imports.wasix_32v1[imp.name] = () => ENOSYS;
    } else if (imp.module === "wasi" && imp.name.includes("thread")) {
      imports.wasi = imports.wasi || {};
      imports.wasi[imp.name] = spawn;
    }
  }
  return { wasi, imports };
}

function mkSpawn(module, memory, cfg, counter) {
  return (startArg) => {
    const tid = Atomics.add(counter, 0, 1);
    const w = new Worker(new URL(import.meta.url), { workerData: { module, memory, cfg, tid, startArg, counter }, resourceLimits: { stackSizeMb: 64 } });
    w.on("error", (e) => { console.error("worker error:", String(e).split("\n")[0]); });
    return tid;
  };
}

if (isMainThread) {
  const [wasmPath, cfgPath] = process.argv.slice(2);
  const cfg = JSON.parse(fs.readFileSync(cfgPath, "utf8"));
  const t0 = process.hrtime.bigint();
  const module = new WebAssembly.Module(fs.readFileSync(wasmPath));
  const t1 = process.hrtime.bigint();
  const memory = new WebAssembly.Memory({ initial: cfg.memory.initial, maximum: cfg.memory.maximum, shared: !!cfg.memory.shared });
  const counter = new Int32Array(new SharedArrayBuffer(4));
  Atomics.store(counter, 0, 1);
  const { wasi, imports } = makeImports(cfg, memory, module, mkSpawn(module, memory, cfg, counter));
  const instance = new WebAssembly.Instance(module, imports);
  const code = wasi.start(instance);
  const t2 = process.hrtime.bigint();
  console.error(`node: module compile ${(Number(t1 - t0) / 1e9).toFixed(2)} s, run ${(Number(t2 - t1) / 1e9).toFixed(2)} s, threads started ${Atomics.load(counter, 0) - 1}, exit ${code}`);
  process.exit(code ?? 0);
} else {
  const { module, memory, cfg, tid, startArg, counter } = workerData;
  const { wasi, imports } = makeImports(cfg, memory, module, mkSpawn(module, memory, cfg, counter));
  const instance = new WebAssembly.Instance(module, imports);
  wasi.initialize({ exports: { memory: instance.exports.memory, _initialize() {} } });
  instance.exports.wasi_thread_start(tid, startArg);
}
