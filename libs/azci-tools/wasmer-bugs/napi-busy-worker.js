// Reproduction: with Wasmer 7.6.0 a busy worker in the WASIX node stops the whole process,
// and terminate() cannot end it.
//   wasmer run --experimental-napi wasmer/edgejs --entrypoint node --volume .:/w -- /w/napi-busy-worker.js
// Expected: "worker terminated". Seen: nothing, the process hangs.
// Needs napi-thread-env-ids.patch first, else the worker does not start at all.
const { Worker } = require("worker_threads");
const w = new Worker("for (;;) {}", { eval: true });
w.on("online", () => {
  setTimeout(() => w.terminate().then(() => console.log("worker terminated")), 200);
});
