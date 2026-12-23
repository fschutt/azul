// An azproxy of the tests' own: its folder, its keys, a plain port of this computer. Nothing outside FOLDER is written.
import { execFileSync, spawn } from "node:child_process";
import fs from "node:fs";
import net from "node:net";
import path from "node:path";

export const pause = (ms) => new Promise((done) => setTimeout(done, ms));

export async function until(what, test, ms = 30000) {
  const end = Date.now() + ms;
  for (;;) {
    const got = await test().catch((error) => ({ error: String(error) }));
    if (got && !got.error) return got;
    if (Date.now() > end) throw new Error(`${what}: not in ${ms} ms (${JSON.stringify(got)})`);
    await pause(150);
  }
}

const freePort = () =>
  new Promise((done) => {
    const server = net.createServer().listen(0, "127.0.0.1", () => {
      const { port } = server.address();
      server.close(() => done(port));
    });
  });

export class Proxy {
  constructor(program, folder, host) {
    Object.assign(this, { program, folder, host, env: { ...process.env, AZPROXY_HOME: path.join(folder, "home") } });
    fs.mkdirSync(path.join(folder, "state"), { recursive: true, mode: 0o700 });
    this.root = path.join(folder, "state");
    this.run("keygen", "--root", this.root);
    fs.writeFileSync(path.join(folder, "control.pub"), this.run("control-key"));
    this.run("trust", path.join(folder, "control.pub"), "--root", this.root);
  }
  /** Runs a command of azproxy; what it says is the answer. */
  run(...words) {
    const { status, stdout, stderr } = (() => {
      try {
        return { status: 0, stdout: execFileSync(this.program, words, { env: this.env, encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] }), stderr: "" };
      } catch (error) {
        return error;
      }
    })();
    if (status !== 0) throw new Error(`azproxy ${words.join(" ")}: ${stderr || stdout}`);
    return stdout;
  }
  /** Packs a folder and gives it to the proxy. */
  deploy(site, ...more) {
    return this.run("deploy", site, "--root", this.root, "--site", this.host, ...more);
  }
  async serve() {
    this.port = await freePort();
    const conf = path.join(this.folder, "azproxy.conf");
    const log = path.join(this.folder, "serve.log");
    fs.writeFileSync(conf, `azproxy-config 1\nroot ${this.root}\nbind 127.0.0.1\nport ${this.port}\npoll 5\n`);
    const out = fs.openSync(log, "a");
    this.child = spawn(this.program, ["serve", "--config", conf], { env: this.env, stdio: ["ignore", out, out] });
    this.child.on("exit", (code) => code && console.log(JSON.stringify({ error: `azproxy ended (${code})`, log: fs.readFileSync(log, "utf8").slice(-2000) })));
    await until("azproxy", async () => (await this.said()).v);
  }
  /** What the proxy says now about the version, past the browser and past the count. */
  async said() {
    const answer = await fetch(`http://127.0.0.1:${this.port}/_azl/version`, { headers: { Host: this.host }, signal: AbortSignal.timeout(2000) });
    return answer.json();
  }
  /** Runs `work` and waits until the proxy serves another version than before. */
  async change(work) {
    const before = (await this.said()).v;
    const made = work();
    const { v } = await until("the new version", async () => {
      const now = await this.said();
      return now.v && now.v !== before && now;
    });
    return { made, v };
  }
  /** `on`, `reload` or `off` for the browsers. */
  async switch(word) {
    this.run("site", "client", this.host, word, "--root", this.root, "--yes");
    await until(`the switch: ${word}`, async () => ((await this.said()).kill?.do ?? "on") === word);
  }
  /** Every browser starts clean. */
  async clean() {
    const before = (await this.said()).clean ?? 0;
    this.run("site", "client", this.host, "clean", "--root", this.root, "--yes");
    await until("the number of the clean start", async () => ((await this.said()).clean ?? 0) > before);
  }
  stop() {
    this.child?.kill();
  }
}
