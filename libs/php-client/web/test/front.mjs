// Stands between a browser and azproxy and writes down every request that reaches the server: "from the cache", said by a page, is no proof. It can also
// be gone (offline), cut an answer in the middle, or put another text in the place of an answer. For a site without its program on the server it gives
// a page of its own (`page`), and it can be the line to a database (`database`: a port of this computer): one WebSocket for each connection. With
// `line` the WebSockets go on to azproxy as they are. `port` is for an app that sends its visitors to one address.
// `heard` gets the bytes of the WebSockets, for a test that has to say why.
import { createHash } from "node:crypto";
import http from "node:http";
import net from "node:net";

export async function front(target, { page = null, database = null, line = false, port = 0, heard = null } = {}) {
  const self = { log: [], away: false, ends: () => false, cut: () => false, instead: () => null, connections: 0, questions: 0 };
  const server = http.createServer({ maxHeaderSize: 1 << 20 }, (request, response) => {
    const at = new URL(request.url, "http://x").pathname;
    const entry = { path: request.url, version: request.headers["azl-version"] || null, status: 0, bytes: 0 };
    if (self.away || self.ends(request)) return request.socket.destroy();
    self.log.push(entry);
    const other = self.instead(at);
    if (other !== null) {
      entry.status = 200;
      return response.writeHead(200, { "Content-Type": "text/javascript", "Cache-Control": "no-cache", "Service-Worker-Allowed": "/" }).end(other);
    }
    const onward = http.request({ host: "127.0.0.1", port: target, method: request.method, path: request.url, headers: request.headers }, (answer) => {
      entry.status = answer.statusCode;
      if (page && answer.statusCode >= 400 && /text\/html/.test(request.headers.accept || "")) {
        answer.resume();
        return page(request.url).then((made) => response.writeHead(200, made.headers).end(made.text));
      }
      response.writeHead(answer.statusCode, answer.rawHeaders);
      answer.on("data", (part) => {
        entry.bytes += part.length;
        if (self.cut(at)) {
          response.write(part.subarray(0, Math.floor(part.length / 2)));
          response.destroy();
          onward.destroy();
        } else response.write(part);
      });
      answer.on("end", () => response.end());
      answer.on("error", () => response.destroy());
    });
    onward.on("error", () => response.destroy());
    request.pipe(onward);
  });
  server.on("upgrade", (request, socket, head) => {
    if (line && !self.away) {
      self.connections += 1;
      const far = net.connect({ host: "127.0.0.1", port: target, noDelay: true });
      const names = request.rawHeaders.flatMap((name, at) => (at % 2 ? [] : [`${name}: ${request.rawHeaders[at + 1]}`]));
      far.write(`${request.method} ${request.url} HTTP/1.1\r\n${names.join("\r\n")}\r\n\r\n`);
      far.write(head);
      if (heard) for (const [end, from] of [[socket, "browser"], [far, "azproxy"]]) end.on("data", (part) => heard(self.connections, from, part));
      for (const [end, other] of [[socket, far], [far, socket]]) end.on("error", () => other.destroy()).on("close", () => other.destroy()).pipe(other);
      return;
    }
    if (!database || self.away) return socket.destroy();
    const key = createHash("sha1").update(`${request.headers["sec-websocket-key"]}258EAFA5-E914-47DA-95CA-C5AB0DC85B11`).digest("base64");
    socket.write(`HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: ${key}\r\n\r\n`);
    self.connections += 1;
    bridge(socket, net.connect({ host: "127.0.0.1", port: database, noDelay: true }), () => (self.questions += 1));
  });
  await new Promise((done) => server.listen(port, "127.0.0.1", done));
  self.port = server.address().port;
  self.close = () => {
    server.closeAllConnections();
    server.close();
  };
  /** The requests since the last call. */
  self.asked = () => self.log.splice(0);
  return self;
}

function frame(code, body) {
  const n = body.length;
  const head = n < 126 ? [0x80 | code, n] : n < 65536 ? [0x80 | code, 126, n >> 8, n & 255] : [0x80 | code, 127, 0, 0, 0, 0, n >>> 24, (n >> 16) & 255, (n >> 8) & 255, n & 255];
  return Buffer.concat([Buffer.from(head), body]);
}

/** The frames of a WebSocket to and from a TCP connection. Only for the tests: the line of azproxy (libs/azproxy/src/line) has rules, this has none. */
function bridge(socket, far, asked) {
  let waiting = Buffer.alloc(0);
  const over = () => {
    socket.destroy();
    far.destroy();
  };
  for (const end of [socket, far]) end.on("error", over).on("close", over);
  far.on("data", (part) => socket.write(frame(2, part)));
  socket.on("data", (part) => {
    waiting = Buffer.concat([waiting, part]);
    while (waiting.length >= 2) {
      let n = waiting[1] & 127;
      let at = 2;
      if (n === 126) [n, at] = [waiting.length < 4 ? Infinity : waiting.readUInt16BE(2), 4];
      else if (n === 127) [n, at] = [waiting.length < 10 ? Infinity : Number(waiting.readBigUInt64BE(2)), 10];
      if (waiting.length < at + 4 + n) return;
      const mask = waiting.subarray(at, at + 4);
      const body = Buffer.from(waiting.subarray(at + 4, at + 4 + n)).map((byte, i) => byte ^ mask[i & 3]);
      const code = waiting[0] & 15;
      waiting = waiting.subarray(at + 4 + n);
      if (code === 8) return over();
      if (code === 2) {
        asked();
        far.write(body);
      }
    }
  });
}

/** `/_azl/line.js` for the tests: what a page or a worker finds as `azl.line.php`. */
export const LINE = `self.azl = { line: { php: (kind, name, port) => new Promise((done, fail) => {
  if (kind !== "mysql") throw new Error(name + ":" + port + " is not in the list of this site");
  const socket = new WebSocket("ws://" + location.host + "/line");
  socket.binaryType = "arraybuffer";
  const parts = [];
  let over = false;
  let wake = () => {};
  socket.onopen = () => done({
    async read() {
      while (!parts.length && !over) await new Promise((next) => (wake = next));
      return parts.shift() ?? null;
    },
    write: (bytes) => socket.send(bytes),
    close: () => socket.close(),
  });
  socket.onmessage = ({ data }) => { parts.push(new Uint8Array(data)); wake(); };
  socket.onclose = () => { over = true; wake(); fail(new Error("closed")); };
}) } };
`;
