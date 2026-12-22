// Runs one suite, in the page itself or in a worker, and sends the result to the server.
import { suites } from "/test/suites.js";

const query = new URLSearchParams(location.search);
const name = query.get("suite");
const where = query.get("in") ?? "page";
const args = JSON.parse(query.get("args") ?? "{}");

const inWorker = () =>
  new Promise((done, fail) => {
    const worker = new Worker("/test/worker.js", { type: "module" });
    worker.onmessage = ({ data }) => (data.error ? fail(new Error(data.error)) : done(data.result));
    worker.onerror = (event) => fail(new Error(`worker: ${event.message}`));
    worker.postMessage([name, args]);
  });

const inServiceWorker = async () => {
  const registration = await navigator.serviceWorker.register("/test/sw.js", { type: "module", scope: "/test/" });
  await navigator.serviceWorker.ready;
  const worker = registration.active;
  const { port1, port2 } = new MessageChannel();
  const answer = new Promise((done, fail) => {
    port1.onmessage = ({ data }) => (data.error ? fail(new Error(data.error)) : done(data.result));
  });
  worker.postMessage([name, args], [port2]);
  return answer;
};

let result;
try {
  result = { ok: await (where === "worker" ? inWorker() : where === "service" ? inServiceWorker() : suites[name](args)) };
} catch (error) {
  result = { error: `${error?.message ?? error}\n${error?.stack ?? ""}` };
}
await fetch("/result", { method: "POST", body: JSON.stringify({ name, where, args, isolated: self.crossOriginIsolated, ...result }) });
