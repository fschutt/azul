// Stand-ins for the bucket binding, the GitHub release and the one stream class only Workers have. The local run of
// scripts/workers/deploy.sh (--local) uses the real ones of workerd.

import { createHash } from "node:crypto";
import { createServer } from "node:http";

import { KIND, SCHEMA, makeBundle } from "../list.js";

export const sha256 = (data) => createHash("sha256").update(data).digest("hex");

globalThis.FixedLengthStream ??= class extends TransformStream {
  constructor(length) {
    let left = length;
    super({
      transform(chunk, controller) {
        left -= chunk.byteLength;
        if (left < 0) throw new TypeError("more bytes than the fixed length");
        controller.enqueue(chunk);
      },
      flush() {
        if (left > 0) throw new TypeError("fewer bytes than the fixed length");
      },
    });
  }
};

/** An R2 bucket in memory. `gets` lists the keys it was asked for. */
export function fakeBucket() {
  const objects = new Map();
  const bucket = {
    objects,
    gets: [],
    fail: false,
    async get(key, options = {}) {
      bucket.gets.push(key);
      if (bucket.fail) throw new Error("bucket down");
      const data = objects.get(key);
      if (data === undefined) return null;
      const { offset = 0, length = data.length } = options.range ?? {};
      const part = data.subarray(offset, offset + length);
      return { size: data.length, body: new Blob([part]).stream(), text: async () => data.toString("utf8") };
    },
  };
  return bucket;
}

/** GitHub: /<repo>/releases/download/<tag>/<name> redirects to the bytes on another host, as the real one does. */
export async function fakeRelease(files) {
  const seen = [];
  const state = { status: null, short: false, ignoreRange: false };
  const server = createServer((req, res) => {
    seen.push({ url: req.url, range: req.headers.range ?? null });
    if (state.status) return res.writeHead(state.status).end("internal words of the other host");
    if (req.url.startsWith("/asset/")) {
      const data = files.get(decodeURIComponent(req.url.slice("/asset/".length)));
      const extra = { "Set-Cookie": "gh=1", "X-GitHub-Request-Id": "ABC", Server: "github.com" };
      const m = state.ignoreRange ? null : /^bytes=(\d+)-(\d+)$/.exec(req.headers.range ?? "");
      const part = m ? data.subarray(Number(m[1]), Number(m[2]) + 1) : data;
      const range = m ? { "Content-Range": `bytes ${m[1]}-${m[2]}/${data.length}` } : {};
      res.writeHead(m ? 206 : 200, { ...extra, ...range, "Content-Length": part.length });
      if (state.short) {
        res.write(part.subarray(0, 3));
        return setTimeout(() => res.destroy(), 20);
      }
      return res.end(part);
    }
    const name = req.url.split("/").pop();
    if (!files.has(decodeURIComponent(name))) return res.writeHead(404).end();
    res.writeHead(302, { Location: `/asset/${name}` }).end();
  });
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  return { origin: `http://127.0.0.1:${server.address().port}`, seen, state, close: () => new Promise((r) => server.close(r)) };
}

/** The object `list/current.json` for files that are given with their origins. */
export function bundle(files, serial = 1, sig = "signature") {
  const signed = Object.fromEntries(Object.entries(files).map(([path, { size, sha256 }]) => [path, { size, sha256 }]));
  const origins = Object.fromEntries(Object.entries(files).map(([path, { r2, github }]) => [path, { r2, github }]));
  return Buffer.from(makeBundle(JSON.stringify({ kind: KIND, schema: SCHEMA, serial, files: signed }), Buffer.from(sig), origins));
}
