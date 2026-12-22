// The web server of the browser tests: the runtime as azproxy would serve it, a WebSocket for each stream of PHP, and the results.
import { createHash } from "node:crypto";
import fs from "node:fs";
import http from "node:http";
import net from "node:net";
import path from "node:path";

const TYPES = { ".html": "text/html; charset=utf-8", ".js": "text/javascript; charset=utf-8", ".wasm": "application/wasm", ".json": "application/json", ".pak": "application/octet-stream", ".txt": "text/plain" };
// The strict policy of a site: no eval, only what a WebAssembly module needs.
const POLICY = "default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; connect-src 'self'; worker-src 'self'; style-src 'self'";

/** files: { "/path": absolute file or bytes }. line(kind, name, port) gives [host, port] or throws. onResult(json). */
export function serve({ files, line, onResult, isolated = false }) {
  const requests = [];
  const server = http.createServer((request, response) => {
    const { pathname } = new URL(request.url, "http://x");
    requests.push(pathname);
    if (process.env.SHOW) console.error(request.method, request.url);
    if (request.method === "POST" && pathname === "/result") {
      let text = "";
      request.on("data", (part) => (text += part)).on("end", () => {
        response.writeHead(204).end();
        onResult(JSON.parse(text));
      });
      return;
    }
    const file = files[pathname];
    if (file === undefined) return void response.writeHead(404).end();
    const headers = { "content-type": TYPES[pathname.endsWith("/") ? ".html" : path.extname(pathname)] ?? "application/octet-stream", "content-security-policy": POLICY, "x-content-type-options": "nosniff" };
    if (isolated) Object.assign(headers, { "cross-origin-opener-policy": "same-origin", "cross-origin-embedder-policy": "require-corp" });
    headers["cache-control"] = /\.(wasm|pak)$/.test(pathname) ? "public, max-age=31536000, immutable" : "no-cache";
    if (typeof file === "string" && file.endsWith(".br")) headers["content-encoding"] = "br";
    response.writeHead(200, headers).end(typeof file === "string" ? fs.readFileSync(file) : file);
  });
  server.on("upgrade", (request, socket) => {
    const url = new URL(request.url, "http://x");
    const key = createHash("sha1").update(`${request.headers["sec-websocket-key"]}258EAFA5-E914-47DA-95CA-C5AB0DC85B11`).digest("base64");
    socket.write(`HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: ${key}\r\n\r\n`);
    bridge(socket, () => line(url.searchParams.get("kind"), url.searchParams.get("name"), Number(url.searchParams.get("port"))));
  });
  return new Promise((done) => server.listen(0, "127.0.0.1", () => done({ server, requests, port: server.address().port })));
}

function frame(code, body) {
  const n = body.length;
  const head = n < 126 ? [0x80 | code, n] : n < 65536 ? [0x80 | code, 126, n >> 8, n & 255] : [0x80 | code, 127, 0, 0, 0, 0, n >>> 24, (n >> 16) & 255, (n >> 8) & 255, n & 255];
  return Buffer.concat([Buffer.from(head), body]);
}

/** One WebSocket is one TCP connection. The first message to the page is "open"; a refusal is close code 4403 with the reason. */
function bridge(socket, to) {
  let waiting = Buffer.alloc(0);
  let far = null;
  const early = [];
  const over = (code, reason) => {
    if (!socket.destroyed) socket.end(frame(8, Buffer.concat([Buffer.from([code >> 8, code & 255]), Buffer.from(reason)])));
    far?.destroy?.();
  };
  socket.on("error", () => far?.destroy?.());
  socket.on("close", () => far?.destroy?.());
  socket.on("data", (part) => {
    waiting = Buffer.concat([waiting, part]);
    for (;;) {
      if (waiting.length < 2) return;
      let n = waiting[1] & 127;
      let at = 2;
      if (n === 126) [n, at] = [waiting.length < 4 ? Infinity : waiting.readUInt16BE(2), 4];
      else if (n === 127) [n, at] = [waiting.length < 10 ? Infinity : Number(waiting.readBigUInt64BE(2)), 10];
      if (waiting.length < at + 4 + n) return;
      const mask = waiting.subarray(at, at + 4);
      const body = Buffer.from(waiting.subarray(at + 4, at + 4 + n)).map((byte, i) => byte ^ mask[i & 3]);
      const code = waiting[0] & 15;
      waiting = waiting.subarray(at + 4 + n);
      if (code === 8) return over(1000, "");
      if (code === 2) far?.write ? far.write(body) : early.push(body);
    }
  });
  try {
    const target = to();
    if (typeof target === "function") {
      far = { write: (bytes) => target(bytes, (answer) => (answer === null ? over(1000, "") : socket.write(frame(2, Buffer.from(answer))))) };
      socket.write(frame(1, Buffer.from("open")));
    } else {
      const tcp = net.connect({ host: target[0], port: target[1], noDelay: true }, () => {
        far = tcp;
        socket.write(frame(1, Buffer.from("open")));
        for (const part of early) tcp.write(part);
      });
      tcp.on("data", (part) => socket.write(frame(2, part)));
      tcp.on("end", () => over(1000, ""));
      tcp.on("error", (error) => over(4403, error.code ?? "failed"));
    }
  } catch (error) {
    over(4403, error.message);
  }
}
