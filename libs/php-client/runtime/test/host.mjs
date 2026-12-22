// What the tests give the runtime in Node: a line that is plain TCP, and archives made from folders.
import fs from "node:fs";
import net from "node:net";
import path from "node:path";
import { writePak } from "../js/php.js";

/** open() over TCP. rules: { mysql: [host, port], tcp: { "name:port": [host, port] } }; everything else is refused. */
export function tcpLine(rules, seen = {}) {
  return (kind, name, port) => {
    const to = kind === "mysql" ? rules.mysql : rules[kind]?.[`${name}:${port}`];
    if (!to) {
      const error = new Error(`${kind} ${name}:${port} is not in the list of this site`);
      error.code = "AZ_REFUSED";
      throw error;
    }
    seen.opened = (seen.opened ?? 0) + 1;
    const socket = net.connect({ port: to[1], host: to[0], noDelay: true });
    const parts = [];
    let over = null;
    let wake = null;
    const news = () => {
      wake?.();
      wake = null;
    };
    socket.on("data", (part) => {
      parts.push(new Uint8Array(part));
      seen.received = (seen.received ?? 0) + part.length;
      news();
    });
    socket.on("end", () => {
      over ??= "end";
      news();
    });
    socket.on("error", (error) => {
      over = error;
      news();
    });
    const stream = {
      async read() {
        seen.waits = (seen.waits ?? 0) + 1;
        while (!parts.length && !over) await new Promise((done) => (wake = done));
        if (parts.length) return parts.shift();
        if (over === "end") return null;
        throw over;
      },
      write(bytes) {
        seen.sent = (seen.sent ?? 0) + bytes.length;
        seen.writes = (seen.writes ?? 0) + 1;
        socket.write(bytes);
      },
      close() {
        seen.closed = (seen.closed ?? 0) + 1;
        socket.destroy();
      },
    };
    return new Promise((done, fail) => {
      socket.once("connect", () => done(stream));
      socket.once("error", fail);
    });
  };
}

/** All files of a folder as an archive; keep(path) leaves files out, or gives "named" for a file whose bytes stay outside. */
export function pakOf(folder, keep = () => true) {
  const files = {};
  const sizes = {};
  const walk = (dir, prefix) => {
    for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
      const name = prefix + entry.name;
      if (entry.isDirectory()) walk(path.join(dir, entry.name), `${name}/`);
      else if (entry.isFile()) {
        const how = keep(name);
        if (!how) continue;
        const file = path.join(dir, entry.name);
        if (how === "named") {
          files[name] = null;
          sizes[name] = fs.statSync(file).size;
        } else files[name] = new Uint8Array(fs.readFileSync(file));
      }
    }
  };
  walk(folder, "");
  return writePak(files, 1700000000, sizes);
}

export const text = (bytes) => new TextDecoder().decode(bytes);
