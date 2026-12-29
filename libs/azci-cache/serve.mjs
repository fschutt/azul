// Serves the Worker on this machine for tests of azci: node serve.mjs, with TURSO_READ_URL and TURSO_READ_TOKEN set (the fake
// database of fake-cache.py and its read token). DELAY_MS makes every answer late. The first line it prints is its address.

import { createServer } from "node:http";
import worker from "./worker/worker.mjs";

const store = new Map();
globalThis.caches = {
  default: {
    match: async (request) => store.get(request.url)?.clone(),
    put: async (request, response) => void store.set(request.url, response),
  },
};
const env = {
  TURSO_READ_URL: process.env.TURSO_READ_URL,
  TURSO_READ_TOKEN: process.env.TURSO_READ_TOKEN,
  CACHE_STORE_MAX_BYTES: process.env.CACHE_STORE_MAX_BYTES ?? "",
  LIMITER: { limit: async () => ({ success: true }) },
  INDEX_LIMITER: { limit: async () => ({ success: true }) },
};
const delay = Number(process.env.DELAY_MS ?? 0);
const server = createServer(async (request, response) => {
  await new Promise((resolve) => setTimeout(resolve, delay));
  const answer = await worker.fetch(new Request(`https://cache.azlin.io${request.url}`, { method: request.method }), env, { waitUntil: () => {} });
  response.writeHead(answer.status, Object.fromEntries(answer.headers));
  response.end(Buffer.from(await answer.arrayBuffer()));
});
server.listen(0, "127.0.0.1", () => console.log(`http://127.0.0.1:${server.address().port}`));
