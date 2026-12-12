// Reproduction: with Wasmer 7.6.0 a Worker in the WASIX node (wasmer/edgejs 0.2.5) never
// starts, and so `pnpm install` hangs.
//   wasmer run --experimental-napi wasmer/edgejs --entrypoint node --volume .:/w -- /w/napi-worker.js
// Expected: "worker 42". Seen: "[callback trampoline] ... out of bounds memory access",
// "Failed to execute builtin 'internal/main/worker_thread'", then nothing.
const { Worker } = require("worker_threads");
const w = new Worker('require("worker_threads").parentPort.postMessage(42)', { eval: true });
w.on("message", (m) => {
  console.log("worker", m);
  process.exit(0);
});
