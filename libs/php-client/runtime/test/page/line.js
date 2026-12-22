// open() of the tests: a WebSocket for each stream (server.mjs). On a real site this is azl.line.php of /_azl/line.js.
export function open(kind, name, port) {
  const socket = new WebSocket(`ws://${location.host}/ws?kind=${kind}&name=${encodeURIComponent(name)}&port=${port}`);
  socket.binaryType = "arraybuffer";
  const parts = [];
  let over = null;
  let wake = null;
  const news = () => {
    wake?.();
    wake = null;
  };
  const stream = {
    async read() {
      while (!parts.length && !over) await new Promise((done) => (wake = done));
      if (parts.length) return parts.shift();
      if (over.code === 1000) return null;
      throw new Error(over.reason);
    },
    write: (bytes) => socket.send(bytes),
    close: () => socket.close(),
  };
  return new Promise((done, fail) => {
    socket.onmessage = ({ data }) => {
      if (typeof data === "string") return done(stream);
      parts.push(new Uint8Array(data));
      news();
    };
    socket.onclose = (event) => {
      over = event;
      fail(new Error(event.reason || "closed"));
      news();
    };
  });
}
