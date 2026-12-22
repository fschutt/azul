// Stands between a browser and azproxy and writes down every request that reaches the server: "from the cache", said by a page, is no proof. It can also
// be gone (offline), cut an answer in the middle, or put another text in the place of an answer.
import http from "node:http";

export async function front(target) {
  const self = { log: [], away: false, cut: () => false, instead: () => null };
  const server = http.createServer((request, response) => {
    const at = new URL(request.url, "http://x").pathname;
    const entry = { path: request.url, version: request.headers["azl-version"] || null, status: 0, bytes: 0 };
    if (self.away) return request.socket.destroy();
    self.log.push(entry);
    const other = self.instead(at);
    if (other !== null) {
      entry.status = 200;
      return response.writeHead(200, { "Content-Type": "text/javascript", "Cache-Control": "no-cache", "Service-Worker-Allowed": "/" }).end(other);
    }
    const onward = http.request({ host: "127.0.0.1", port: target, method: request.method, path: request.url, headers: request.headers }, (answer) => {
      entry.status = answer.statusCode;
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
  await new Promise((done) => server.listen(0, "127.0.0.1", done));
  self.port = server.address().port;
  self.close = () => {
    server.closeAllConnections();
    server.close();
  };
  /** The requests since the last call. */
  self.asked = () => self.log.splice(0);
  return self;
}
