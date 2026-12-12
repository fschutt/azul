// unkernel-bench.mjs MODE: one set of measurements, run in a guest or natively.
//   node unkernel-bench.mjs guest    the Debian image of unkernel (aarch64 Linux in WebAssembly)
//   node unkernel-bench.mjs docker   the same commands in a debian:trixie container on this runner (Linux only)
//   node unkernel-bench.mjs host     the commands that make sense on the runner itself (compile only)
// Phases: boot, install, hello, compile, box64, fanotify, snapshot, scale, and the Rust pair rust (Debian rustc and cargo, one
// cargo build of a crate with serde, serde_derive and thiserror, from sources vendored on the host) and rustscale (the same
// build with 2 and 4 CPUs). A Rust-only run: UK_PHASES=boot,rust,rustscale.
// Environment: UK_DIR (work directory), UK_NPM (folder with node_modules/unkernel), UK_PHASES, UK_PACKAGES,
// UK_BUDGET_S (the whole process), UK_MEM (guest MiB), UK_CPUS_LIST.
// Every result is a line "RESULT | unkernel MODE | phase | name | value | note".
import { performance } from "node:perf_hooks";
import fsp from "node:fs/promises";
import fs from "node:fs";
import path from "node:path";
import os from "node:os";
import { spawn } from "node:child_process";
import { pathToFileURL } from "node:url";

const MODE = process.argv[2] ?? "guest";
const DIR = process.env.UK_DIR ?? path.join(os.tmpdir(), "azci-uk");
const NPM = process.env.UK_NPM ?? path.join(DIR, "npm");
const WORK = path.join(DIR, "work");
const PHASES = new Set((process.env.UK_PHASES ?? "boot,install,hello,compile,box64,fanotify,snapshot,scale").split(","));
const PACKAGES = (process.env.UK_PACKAGES ?? "clang gfortran fpc golang-go ocaml ruby luajit php-cli python3").split(/\s+/).filter(Boolean);
const BUDGET_S = Number(process.env.UK_BUDGET_S ?? 1100);
const MEM = Number(process.env.UK_MEM ?? 2048);
const CPUS_LIST = (process.env.UK_CPUS_LIST ?? "1,2,4").split(",").map(Number);
const START = performance.now();
const left = () => BUDGET_S - (performance.now() - START) / 1000;
const f1 = (n) => (Math.round(n * 10) / 10).toString();
const MiB = (b) => Math.round(b / 1048576);

function res(phase, name, value, note = "") {
  console.log(`RESULT | unkernel ${MODE} | ${phase} | ${name} | ${value} | ${String(note).replace(/\s+/g, " ").slice(0, 300)}`);
}
const rss = () => `${MiB(process.resourceUsage().maxRSS * 1024)} MiB max, ${MiB(process.memoryUsage().rss)} MiB now`;
const tail = (s, n = 3) => String(s).trim().split("\n").slice(-n).join(" / ").slice(0, 300);

// ---------------------------------------------------------------- runners: sh(cmd) on a guest, in a container or here
const PATHENV = "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin";
function localExec(argv, { env = {}, cwd, timeoutS = 600, input } = {}) {
  return new Promise((resolve) => {
    const t0 = performance.now();
    const p = spawn(argv[0], argv.slice(1), { env: { ...process.env, ...env }, cwd, stdio: ["pipe", "pipe", "pipe"], timeout: timeoutS * 1000 });
    let out = "", err = "";
    p.stdout.on("data", (d) => { out += d; if (out.length > 4e6) out = out.slice(-2e6); });
    p.stderr.on("data", (d) => { err += d; if (err.length > 4e6) err = err.slice(-2e6); });
    p.on("error", (e) => resolve({ s: (performance.now() - t0) / 1000, code: null, out, err, ex: String(e.message) }));
    p.on("close", (code, sig) => resolve({ s: (performance.now() - t0) / 1000, code, out, err, ex: sig ?? "" }));
    p.stdin.end(input ?? "");
  });
}
class HostRunner {
  home = path.join(DIR, "hostroot");
  kind = "host";
  async sh(cmd, o = {}) {
    await fsp.mkdir(this.home, { recursive: true });
    const keep = { RUSTUP_HOME: process.env.RUSTUP_HOME ?? path.join(os.homedir(), ".rustup"), CARGO_HOME: process.env.CARGO_HOME ?? path.join(os.homedir(), ".cargo") };
    return localExec(["sh", "-c", cmd.replaceAll("/work/", WORK + "/")], { env: { HOME: this.home, ...keep, ...(o.env ?? {}) }, cwd: o.cwd ?? this.home, timeoutS: o.timeoutS, input: o.input });
  }
}
class DockerRunner {
  home = "/root";
  kind = "docker";
  name = "azci-uk-native";
  async start(cpus) {
    await localExec(["docker", "rm", "-f", this.name]);
    const args = ["run", "-d", "--name", this.name, "-v", `${WORK}:/work`];
    if (cpus) args.push("--cpus", String(cpus));
    args.push("debian:trixie", "sleep", "infinity");
    const r = await localExec(["docker", ...args], { timeoutS: 600 });
    if (r.code !== 0) throw new Error("docker run: " + tail(r.err));
  }
  async sh(cmd, o = {}) {
    const envs = Object.entries({ DEBIAN_FRONTEND: "noninteractive", HOME: "/root", PATH: PATHENV, ...(o.env ?? {}) }).flatMap(([k, v]) => ["-e", `${k}=${v}`]);
    return localExec(["docker", "exec", ...envs, "-w", o.cwd ?? "/root", this.name, "sh", "-c", cmd], { timeoutS: o.timeoutS, input: o.input });
  }
  async stop() { await localExec(["docker", "rm", "-f", this.name]); }
}
class GuestRunner {
  home = "/root";
  kind = "guest";
  constructor(vm) { this.vm = vm; }
  async sh(cmd, o = {}) {
    const t0 = performance.now();
    try {
      const r = await this.vm.exec("sh", ["-c", cmd], {
        user: "root", cwd: o.cwd ?? "/root", input: o.input,
        env: { DEBIAN_FRONTEND: "noninteractive", HOME: "/root", PATH: PATHENV, ...(o.env ?? {}) },
        signal: AbortSignal.timeout(Math.max(1000, Math.floor((o.timeoutS ?? 600) * 1000))), timeout: 60000, maxBuffer: 16 << 20,
      });
      return { s: (performance.now() - t0) / 1000, code: r.exitCode, out: r.stdout, err: r.stderr, ex: r.signal ? `signal ${r.signal}` : "" };
    } catch (e) {
      return { s: (performance.now() - t0) / 1000, code: null, out: "", err: "", ex: `${e.code ?? ""} ${e.message ?? e}` };
    }
  }
}

// ---------------------------------------------------------------- files the commands use (made on the host, read in the guest through /work)
async function prepareWork() {
  await fsp.mkdir(path.join(WORK, "h"), { recursive: true });
  const w = (n, s) => fsp.writeFile(path.join(WORK, "h", n), s);
  await w("hello.c", '#include <stdio.h>\nint main(void) { puts("hello from c"); return 0; }\n');
  await w("hello.f90", "program hello\n  print *, 'hello from fortran'\nend program hello\n");
  await w("hello.pas", "program hello;\nbegin\n  writeln('hello from pascal');\nend.\n");
  await w("hello.go", 'package main\nimport "fmt"\nfunc main() { fmt.Println("hello from go") }\n');
  await w("hello.ml", 'let () = print_endline "hello from ocaml"\n');
  await w("hello.rb", 'puts "hello from ruby"\n');
  await w("hello.lua", 'print("hello from luajit")\n');
  await w("hello.php", '<?php echo "hello from php\\n";\n');
  await w("hello.py", 'print("hello from python")\n');
  // a static x86-64 Linux program of 153 bytes: write(1, "hello x86-64\n", 13); exit(0)
  const msg = Buffer.from("hello x86-64\n");
  const code = Buffer.from([
    0xb8, 1, 0, 0, 0, 0xbf, 1, 0, 0, 0, 0x48, 0x8d, 0x35, 16, 0, 0, 0, 0xba, msg.length, 0, 0, 0, 0x0f, 0x05,
    0xb8, 60, 0, 0, 0, 0x31, 0xff, 0x0f, 0x05,
  ]);
  const total = 120 + code.length + msg.length;
  const elf = Buffer.alloc(total);
  Buffer.from([0x7f, 0x45, 0x4c, 0x46, 2, 1, 1, 0]).copy(elf, 0);
  elf.writeUInt16LE(2, 16); elf.writeUInt16LE(0x3e, 18); elf.writeUInt32LE(1, 20);
  elf.writeBigUInt64LE(0x400078n, 24); elf.writeBigUInt64LE(64n, 32); elf.writeBigUInt64LE(0n, 40);
  elf.writeUInt32LE(0, 48); elf.writeUInt16LE(64, 52); elf.writeUInt16LE(56, 54); elf.writeUInt16LE(1, 56);
  elf.writeUInt16LE(0, 58); elf.writeUInt16LE(0, 60); elf.writeUInt16LE(0, 62);
  elf.writeUInt32LE(1, 64); elf.writeUInt32LE(5, 68); elf.writeBigUInt64LE(0n, 72);
  elf.writeBigUInt64LE(0x400000n, 80); elf.writeBigUInt64LE(0x400000n, 88);
  elf.writeBigUInt64LE(BigInt(total), 96); elf.writeBigUInt64LE(BigInt(total), 104); elf.writeBigUInt64LE(0x1000n, 112);
  code.copy(elf, 120); msg.copy(elf, 120 + code.length);
  await fsp.writeFile(path.join(WORK, "h", "hello64min"), elf, { mode: 0o755 });
  // a watcher for fanotify: a ctypes client of the kernel interface, nothing to install
  await w("fanwatch.py", `import ctypes, os, signal, struct, sys, time
libc = ctypes.CDLL(None, use_errno=True)
SYS_INIT, SYS_MARK = 262, 263          # aarch64 and every asm-generic port
fd = libc.syscall(SYS_INIT, 0x1 | 0x2, 0)   # FAN_CLASS_NOTIF | FAN_CLOEXEC | FAN_NONBLOCK -> flags 0|1|2
if fd < 0:
    print("FANOTIFY fanotify_init failed, errno", ctypes.get_errno(), os.strerror(ctypes.get_errno())); sys.exit(3)
mask = ctypes.c_uint64(0x20 | 0x1000 | 0x8)  # FAN_OPEN | FAN_OPEN_EXEC | FAN_CLOSE_WRITE
r = libc.syscall(SYS_MARK, fd, 0x1 | 0x10, mask, -100, b"/")  # FAN_MARK_ADD | FAN_MARK_MOUNT, AT_FDCWD
if r < 0:
    print("FANOTIFY fanotify_mark failed, errno", ctypes.get_errno(), os.strerror(ctypes.get_errno())); sys.exit(4)
print("FANOTIFY ready", flush=True)
stop = []
signal.signal(signal.SIGTERM, lambda *a: stop.append(1))
out = open(sys.argv[1], "w")
n = 0
while not stop:
    try:
        buf = os.read(fd, 65536)
    except BlockingIOError:
        time.sleep(0.01); continue
    off = 0
    while off + 24 <= len(buf):
        ln, vers, _, mlen, m, efd, pid = struct.unpack_from("=IBBHQii", buf, off)
        if efd >= 0:
            try: p = os.readlink("/proc/self/fd/%d" % efd)
            except OSError: p = "?"
            os.close(efd)
        else: p = "?"
        try: c = open("/proc/%d/comm" % pid).read().strip()
        except OSError: c = "?"
        out.write("%s %d %#x %s\\n" % (c, pid, m, p)); n += 1
        off += ln
out.close()
print("FANOTIFY events", n)
`);
  if (PHASES.has("rust") || PHASES.has("rustscale")) {
    const rs = path.join(WORK, "rs");
    await fsp.mkdir(path.join(rs, "src"), { recursive: true });
    await fsp.mkdir(path.join(rs, ".cargo"), { recursive: true });
    await fsp.writeFile(path.join(rs, "Cargo.toml"), '[package]\nname = "rsdemo"\nversion = "0.1.0"\nedition = "2021"\n\n[dependencies]\nserde = { version = "1", features = ["derive"] }\nthiserror = "2"\n\n[workspace]\n');
    await fsp.writeFile(path.join(rs, ".cargo", "config.toml"), '[source.crates-io]\nreplace-with = "vendored-sources"\n\n[source.vendored-sources]\ndirectory = "vendor"\n');
    await fsp.writeFile(path.join(rs, "src", "main.rs"), `use serde::{Deserialize, Serialize};
use thiserror::Error;
#[derive(Debug, Error)]
enum AppError {
    #[error("bad value {0}")]
    Bad(u32),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
}
#[derive(Serialize, Deserialize, Debug)]
struct Point { x: i32, y: i32 }
fn needs_serde<T: Serialize + for<'a> Deserialize<'a>>(_: &T) -> &'static str { "serde derive ok" }
fn main() {
    let p = Point { x: 1, y: 2 };
    let _ = AppError::Io(std::io::Error::other("x"));
    println!("hello from rust: {} {:?} {}", needs_serde(&p), p, AppError::Bad(7));
}
`);
    if (!fs.existsSync(path.join(rs, "vendor"))) {
      // the crates are fetched here, on the host, once: the builds in the guest and the container read them and need no network
      const v = await localExec(["sh", "-c", "cargo generate-lockfile 2>&1 | tail -n 2; cargo vendor vendor 2>&1 | tail -n 3"], { cwd: rs, timeoutS: 300 });
      res("setup", "rust project vendored on the host", fs.existsSync(path.join(rs, "vendor")) ? "ok" : "FAIL", tail(v.out + v.err, 2));
    }
  }
  const lua = path.join(WORK, "lua.tgz");
  if (!fs.existsSync(lua)) {
    for (const url of ["https://www.lua.org/ftp/lua-5.4.8.tar.gz", "https://github.com/lua/lua/archive/refs/tags/v5.4.8.tar.gz"]) {
      const r = await localExec(["curl", "-fsSL", "--retry", "5", "--retry-all-errors", "-A", "azci-ingest", "-o", lua, url], { timeoutS: 120 });
      if (r.code === 0) break;
    }
  }
}

// ---------------------------------------------------------------- phases shared by the three modes
const HELLO = {
  clang: ["clang --version | head -n 1", "clang hello.c -o hello_c && ./hello_c"],
  gfortran: ["gfortran --version | head -n 1", "gfortran hello.f90 -o hello_f && ./hello_f"],
  fpc: ["fpc -iV", "fpc -ohello_p hello.pas >/dev/null && ./hello_p"],
  "golang-go": ["go version", "go run hello.go"],
  ocaml: ["ocamlopt -version", "ocamlopt hello.ml -o hello_ml && ./hello_ml; ocaml hello.ml"],
  ruby: ["ruby --version", "ruby hello.rb"],
  luajit: ["luajit -v", "luajit hello.lua"],
  "php-cli": ["php --version | head -n 1", "php hello.php"],
  python3: ["python3 --version", "python3 hello.py"],
};

let aptReady = false;
async function ensureApt(R) {
  if (aptReady) return true;
  const r0 = await R.sh("date -u +%s", {});
  const guestNow = Number(r0.out.trim());
  const hostNow = Math.floor(Date.now() / 1000);
  if (R.kind === "guest" && !(Math.abs(hostNow - guestNow) < 3600)) await R.sh(`date -u -s @${hostNow}`, {});
  const r = await R.sh("apt-get update", { timeoutS: Math.min(900, left()) });
  res("install", "apt-get update", `${f1(r.s)} s`, r.code === 0 ? "ok" : `exit ${r.code} ${r.ex} ${tail(r.err + r.out)}`);
  aptReady = r.code === 0;
  return aptReady;
}

// a cargo build of a crate with serde, serde_derive and thiserror (the proc macros), the sources vendored on the host
let rustReady = false;
async function installRust(R) {
  if (rustReady || R.kind === "host") return true;
  if (!(await ensureApt(R))) return false;
  const t = await R.sh("apt-get install -y --no-install-recommends rustc cargo gcc libc6-dev && apt-get clean", { timeoutS: Math.min(1500, left() - 60) });
  res("rust", "apt-get install rustc cargo gcc libc6-dev", `${f1(t.s)} s`, t.code === 0 ? "ok" : `exit ${t.code} ${t.ex} ${tail(t.err + t.out)}`);
  rustReady = t.code === 0;
  return rustReady;
}
async function rustBuild(R, label, jobs) {
  const d = `${R.home}/rs-${label}-j${jobs}`;
  const cp = await R.sh(`mkdir -p ${d} && cp -r /work/rs/. ${d}/ && ls ${d}/vendor | wc -l`, { timeoutS: 300 });
  if (cp.code !== 0) { res("rust", `copy of the project (${label})`, "FAIL", tail(cp.err + cp.out)); return; }
  const b = await R.sh(`cd ${d} && cargo build --offline -j ${jobs} 2>&1 | tail -n 4; ls target/debug/deps | grep -cE '^lib.*[.](so|dylib)$'`, { timeoutS: Math.max(60, Math.min(1500, left() - 30)) });
  const r = await R.sh(`${d}/target/debug/rsdemo`, { timeoutS: 60 });
  const ok = /hello from rust: serde derive ok/.test(r.out);
  res("rust", `cargo build (dev profile), -j${jobs}, ${R.kind} ${label}`, ok ? `${f1(b.s)} s` : "FAIL",
    `${ok ? tail(r.out, 1) : `exit ${b.code} ${b.ex} ${tail(b.err + b.out, 5)}`}; proc-macro libraries built: ${tail(b.out, 1)}; host process ${rss()}`);
}
async function phaseRust(R, label) {
  if (!fs.existsSync(path.join(WORK, "rs", "vendor"))) { res("rust", "project", "SKIPPED", "no vendor directory"); return; }
  if (!(await installRust(R))) return;
  const v = await R.sh("rustc --version; cargo --version; uname -m");
  res("rust", "toolchain", tail(v.out, 3), R.kind);
  if (left() > 120) await rustBuild(R, label, 1);
}

async function phaseInstall(R) {
  let r = await R.sh("date -u +%s", {});
  const guestNow = Number(r.out.trim());
  const hostNow = Math.floor(Date.now() / 1000);
  res("install", "clock", `${guestNow}`, `host ${hostNow}, difference ${hostNow - guestNow} s`);
  if (!(Math.abs(hostNow - guestNow) < 3600)) {
    r = await R.sh(`date -u -s @${hostNow}`, {});
    res("install", "set the clock", r.code === 0 ? "ok" : "FAIL", tail(r.err || r.ex));
  }
  r = await R.sh("apt-get update", { timeoutS: Math.min(900, left()) });
  res("install", "apt-get update", `${f1(r.s)} s`, r.code === 0 ? "ok" : `exit ${r.code} ${r.ex} ${tail(r.err + r.out)}`);
  if (r.code !== 0) return false;
  aptReady = true;
  let total = 0;
  for (const p of PACKAGES) {
    if (left() < 60) { res("install", p, "skipped", `budget used up, ${f1(left())} s left`); continue; }
    const t = await R.sh(`apt-get install -y --no-install-recommends ${p} && apt-get clean`, { timeoutS: Math.min(1500, left() - 30) });
    total += t.s;
    res("install", `apt-get install ${p}`, `${f1(t.s)} s`, t.code === 0 ? "ok" : `exit ${t.code} ${t.ex} ${tail(t.err + t.out)}`);
    const sz = await R.sh("df -m / | tail -n 1; du -sm /var/lib/dpkg 2>/dev/null | cut -f1");
    res("install", `disk after ${p}`, tail(sz.out, 2), `host process ${rss()}`);
  }
  res("install", "total of the packages", `${f1(total)} s`, "");
  return true;
}

async function phaseHello(R) {
  const base = `cp /work/h/* ${R.home}/ 2>/dev/null; chmod +x ${R.home}/hello64min`;
  await R.sh(base);
  for (const p of PACKAGES) {
    const h = HELLO[p];
    if (!h || left() < 30) continue;
    const v = await R.sh(h[0], { cwd: R.home, timeoutS: 120 });
    const t = await R.sh(h[1], { cwd: R.home, timeoutS: Math.min(600, left()) });
    const ok = t.code === 0 && /hello from/.test(t.out);
    res("hello", p, ok ? "ok" : "FAIL", `${f1(t.s)} s; ${tail(v.out || v.err, 1)}; ${ok ? tail(t.out, 2) : `exit ${t.code} ${t.ex} ${tail(t.err + t.out)}`}`);
  }
}

async function luaBuild(R, tag, jobs, cc = "clang -std=gnu99") {
  const d = `${R.home}/lua-${tag}`;
  const un = await R.sh(`mkdir -p ${d} && tar xzf /work/lua.tgz -C ${d} --strip-components=1`, { timeoutS: 300 });
  if (un.code !== 0) return { s: 0, code: un.code, err: un.err };
  // the sources of the tarball are in src/, or at the top for a GitHub archive
  const mk = await R.sh(`[ -d ${d}/src ] && cd ${d} && [ -f Makefile ] && make -j${jobs} posix CC="${cc}" MYCFLAGS="-O2" 2>&1 | tail -n 3; echo "bin: $(ls ${d}/src/lua 2>/dev/null)"`, { timeoutS: Math.min(1500, left()) });
  return { ...mk, ok: /bin: .*\/lua$/m.test(mk.out) };
}

async function phaseCompile(R, label) {
  await R.sh(`cp /work/h/hello.c ${R.home}/`);
  const times = [];
  for (let i = 0; i < 3 && left() > 60; i++) {
    const t = await R.sh("clang -O2 hello.c -o hello_o2 && ./hello_o2", { cwd: R.home, timeoutS: 300 });
    if (t.code !== 0) { res("compile", "small C file", "FAIL", `exit ${t.code} ${t.ex} ${tail(t.err + t.out)}`); break; }
    times.push(t.s);
  }
  if (times.length) res("compile", "small C file, clang -O2 (compile, link, run), median of " + times.length, `${f1(times.sort((a, b) => a - b)[times.length >> 1])} s`, `all: ${times.map(f1).join(" ")}`);
  if (left() > 120) {
    const m = await luaBuild(R, `c-${label}`, 1);
    res("compile", "lua 5.4.8, make posix, -j1, clang -O2", m.ok ? `${f1(m.s)} s` : "FAIL", m.ok ? "" : `exit ${m.code} ${m.ex ?? ""} ${tail((m.err ?? "") + (m.out ?? ""))}`);
  }
}

// ---------------------------------------------------------------- the guest
async function loadKernelKit() {
  const url = pathToFileURL(path.join(NPM, "node_modules", "unkernel", "dist", "node.mjs")).href;
  return import(url);
}

async function runGuest() {
  const uk = await loadKernelKit();
  const missing = ["createKernel", "fetchDistro", "openDisk", "createImageFromKwsparse", "bundledBoot", "loadKernelModule", "nodeFs", "encodeSnapshot", "decodeSnapshot", "checkSupport"].filter((n) => typeof uk[n] !== "function");
  if (missing.length) res("setup", "SDK names", "MISSING", missing.join(" "));
  const sup = await uk.checkSupport();
  res("setup", "checkSupport", sup.ok ? "ok" : "NOT OK", JSON.stringify(sup).slice(0, 300));
  if (!sup.ok) return;
  const pkgDir = path.join(NPM, "node_modules", "unkernel");
  res("setup", "node", process.version, `${process.platform} ${process.arch}, ${os.cpus().length} cores, ${MiB(os.totalmem())} MiB`);
  const t0 = performance.now();
  const distro = await uk.fetchDistro("debian");
  res("setup", "fetchDistro debian", `${f1((performance.now() - t0) / 1000)} s`, `${distro}, ${MiB(fs.statSync(distro).size)} MiB`);
  const module = await uk.loadKernelModule(path.join(pkgDir, "dist", "unkernel.wasm"));
  const DATA = path.join(DIR, "data.img");
  const made = await uk.createImageFromKwsparse(DATA, uk.bundledBoot(module).datadisk);
  res("setup", "data disk", `${MiB(made.size)} MiB sparse`, DATA);
  await prepareWork();

  const klog = [];
  async function boot({ cpus = 1, restore } = {}) {
    const a = performance.now();
    const vm = await uk.createKernel({
      worker: true, distro, cpus, memoryMiB: MEM,
      net: { kind: "net", backend: { kind: "direct" } },
      disks: [{ kind: "file", path: DATA }],
      mounts: { "/work": { fs: uk.nodeFs(WORK) } },
      restore, log: (m) => { klog.push(m); if (klog.length > 40) klog.shift(); },
    });
    const b = performance.now();
    const R = new GuestRunner(vm);
    const e = await R.sh("echo ready", { timeoutS: 120 });
    const c = performance.now();
    return { vm, R, tCreate: (b - a) / 1000, tShell: (c - a) / 1000, ok: e.code === 0 && /ready/.test(e.out), err: e };
  }
  async function stopVm(vm) {
    try { vm.stop(); await Promise.race([vm.exited, new Promise((r) => setTimeout(r, 15000))]); } catch (e) { res("setup", "stop", "error", e.message); }
    await new Promise((r) => setTimeout(r, 500));
  }

  let cur;
  try {
    // (1) boot to a shell, three times; the first boot is the first use of the data disk
    if (PHASES.has("boot")) {
      for (let i = 1; i <= 3; i++) {
        const b = await boot();
        res("boot", `boot ${i} to a shell`, b.ok ? `${f1(b.tShell)} s` : "FAIL", `createKernel ${f1(b.tCreate)} s, then the first command; ${b.ok ? "" : tail(b.err.err + b.err.ex)}; host process ${rss()}`);
        if (!b.ok) { res("boot", "kernel log", "last lines", klog.slice(-8).join(" / ")); return; }
        if (i === 1) {
          const u = await b.R.sh("uname -a; . /etc/os-release; echo $PRETTY_NAME; nproc; free -m | sed -n 2p; id -un; ls /dev/fanotify 2>/dev/null; zcat /proc/config.gz 2>/dev/null | grep -E '^CONFIG_(FANOTIFY|SMP|NR_CPUS)=' | tr '\\n' ' '");
          res("boot", "guest", tail(u.out, 8), "uname, os-release, nproc, free -m, user, kernel config");
        }
        if (i < 3) await stopVm(b.vm); else cur = b;
      }
    } else cur = await boot();
    const R = cur.R;

    if (PHASES.has("install")) await phaseInstall(R);
    if (PHASES.has("hello")) await phaseHello(R);
    if (PHASES.has("compile")) await phaseCompile(R, "g");
    if (PHASES.has("rust")) await phaseRust(R, "g");

    if (PHASES.has("box64") && left() > 120) {
      const pol = await R.sh("apt-cache policy box64 | head -n 3");
      res("box64", "apt-cache policy box64", tail(pol.out, 3), "");
      const t = await R.sh("apt-get install -y --no-install-recommends box64 && apt-get clean", { timeoutS: Math.min(900, left()) });
      res("box64", "apt-get install box64", `${f1(t.s)} s`, t.code === 0 ? "ok" : `exit ${t.code} ${t.ex} ${tail(t.err + t.out)}`);
      if (t.code === 0) {
        await R.sh(`cp /work/h/hello64* ${R.home}/ 2>/dev/null; chmod +x ${R.home}/hello64*`);
        const v = await R.sh("box64 --version 2>&1 | tail -n 2", {});
        const h = await R.sh("box64 ./hello64min", { cwd: R.home, timeoutS: 120, env: { BOX64_LOG: "0" } });
        res("box64", "x86-64 hello (153-byte static ELF)", /hello x86-64/.test(h.out) ? "ok" : "FAIL", `${f1(h.s)} s; ${tail(v.out, 1)}; ${tail(h.out + h.err + h.ex, 3)}`);
        // a static glibc program, where the host has a gcc that can make one (the Linux runner)
        if (fs.existsSync(path.join(WORK, "h", "hello64s"))) {
          const g = await R.sh("box64 ./hello64s", { cwd: R.home, timeoutS: 120, env: { BOX64_LOG: "0" } });
          res("box64", "x86-64 hello (static glibc)", /hello/.test(g.out) ? "ok" : "FAIL", `${f1(g.s)} s; ${tail(g.out + g.err + g.ex, 3)}`);
        }
      }
    }

    if (PHASES.has("fanotify") && left() > 90) {
      await R.sh(`cp /work/h/fanwatch.py ${R.home}/ && cp /work/h/hello.c ${R.home}/`);
      const w = await R.sh(`cd ${R.home} && (python3 fanwatch.py ${R.home}/fan.log > ${R.home}/fan.out 2>&1 &) ; sleep 3; cat ${R.home}/fan.out`, { timeoutS: 60 });
      res("fanotify", "watcher start", /ready/.test(w.out) ? "ok" : "FAIL", tail(w.out + w.err + w.ex, 3));
      if (/ready/.test(w.out)) {
        const c = await R.sh("clang -O0 hello.c -o hello_fan", { cwd: R.home, timeoutS: 300 });
        await R.sh("sleep 2; pkill -TERM -f fanwatch.py; sleep 2");
        const sum = await R.sh(`wc -l < ${R.home}/fan.log; echo ---; awk '{c[$1]++} END{for(k in c) print c[k], k}' ${R.home}/fan.log | sort -rn | head -n 8; echo ---; grep -E 'stdio.h|hello.c|crt1.o|libc.so|cc1|clang-' ${R.home}/fan.log | head -n 12; echo ---; cat ${R.home}/fan.out`);
        const lines = sum.out.split("\n");
        res("fanotify", "compile of hello.c, clang", c.code === 0 ? "ok" : "FAIL", `${f1(c.s)} s; events: ${lines[0]}`);
        res("fanotify", "events per process", lines.slice(2, 10).join(" ; ").replace(/---.*/, ""), "count name");
        res("fanotify", "files read by the compiler seen", /stdio\.h/.test(sum.out) && /hello\.c/.test(sum.out) ? "yes" : "no", sum.out.split("---")[2]?.trim().split("\n").slice(0, 6).join(" ; "));
      }
    }

    // (4) snapshot, restore, first command
    if (PHASES.has("snapshot") && left() > 120) {
      const SNAP = path.join(DIR, "vm.snap");
      await cur.R.sh("sync");
      await cur.vm.sync?.();
      let size = 0, memB = 0, freeB = 0, tCopy = 0, tWrite = 0;
      const a = performance.now();
      try {
        await cur.vm.snapshot({ commitTimeoutMs: 600000, commit: async (snap) => {
          tCopy = performance.now() - a;
          const bytes = uk.encodeSnapshot(snap);
          size = bytes.length; memB = snap.memory.byteLength; freeB = snap.freeBytes ?? 0;
          const w0 = performance.now();
          await fsp.writeFile(SNAP, bytes);
          tWrite = performance.now() - w0;
        } });
        res("snapshot", "save", `${MiB(size)} MiB file`, `guest memory ${MiB(memB)} MiB, ${MiB(freeB)} MiB free left out; parked and copied ${f1(tCopy / 1000)} s, written ${f1(tWrite / 1000)} s; total ${f1((performance.now() - a) / 1000)} s`);
        await stopVm(cur.vm);
        const r0 = performance.now();
        const snap = uk.decodeSnapshot(new Uint8Array(await fsp.readFile(SNAP)));
        const rDec = performance.now() - r0;
        const b = await boot({ restore: snap, cpus: snap.cpus ?? 1 });
        res("snapshot", "restore", b.ok ? `${f1(b.tCreate)} s to resume, ${f1(b.tShell)} s to the first command` : "FAIL", `file read and decoded ${f1(rDec / 1000)} s; ${b.ok ? "" : tail(b.err.err + b.err.ex)}`);
        if (b.ok) {
          const v = await b.R.sh("clang --version | head -n 1; python3 --version", { timeoutS: 120 });
          res("snapshot", "a command after the restore", `${f1(v.s)} s`, tail(v.out, 2));
        } else res("snapshot", "kernel log", "last lines", klog.slice(-8).join(" / "));
        await stopVm(b.vm);
        cur = undefined;
      } catch (e) {
        res("snapshot", "save/restore", "FAIL", `${e.code ?? ""} ${e.message ?? e}`);
        klog.length && res("snapshot", "kernel log", "last lines", klog.slice(-8).join(" / "));
      }
    }
  } catch (e) {
    res("run", "error", "FAIL", `${e.stack ?? e}`.slice(0, 300));
  } finally {
    if (cur?.vm) await stopVm(cur.vm);
  }

  // (8) cpus 1, 2, 4: boot time, a parallel build and a busy loop per CPU, host memory
  if (PHASES.has("scale")) {
    for (const n of CPUS_LIST) {
      if (left() < 150) { res("scale", `cpus ${n}`, "skipped", `${f1(left())} s left`); continue; }
      try {
        const b = await boot({ cpus: n });
        const st = b.vm.stats?.();
        res("scale", `cpus ${n}: boot to a shell`, b.ok ? `${f1(b.tShell)} s` : "FAIL", `stats.cpus ${st?.cpus}, ${JSON.stringify(st?.cpuLimit ?? "")}; host process ${rss()}`);
        if (b.ok) {
          const nproc = await b.R.sh("nproc");
          const busy = await b.R.sh(`for i in $(seq ${n}); do (i=0; while [ $i -lt 60000 ]; do i=$((i+1)); done) & done; wait`, { timeoutS: 300 });
          res("scale", `cpus ${n}: ${n} busy shell loops of 60000 steps`, `${f1(busy.s)} s`, `nproc ${nproc.out.trim()}`);
          const m = await luaBuild(b.R, `s${n}`, n);
          res("scale", `cpus ${n}: lua make -j${n}`, m.ok ? `${f1(m.s)} s` : "FAIL", `${m.ok ? "" : tail((m.err ?? "") + (m.out ?? ""))} host process ${rss()}`);
        }
        await stopVm(b.vm);
      } catch (e) { res("scale", `cpus ${n}`, "FAIL", `${e.code ?? ""} ${e.message ?? e}`); }
    }
  }
  // the Rust build with 2 and 4 CPUs (the toolchain is on the data disk from the rust phase)
  if (PHASES.has("rustscale")) {
    for (const n of CPUS_LIST.filter((n) => n > 1)) {
      if (left() < 240) { res("rustscale", `cpus ${n}`, "skipped", `${f1(left())} s left`); continue; }
      try {
        const b = await boot({ cpus: n });
        if (b.ok) {
          const has = await b.R.sh("command -v cargo");
          if (has.code === 0) { rustReady = true; await rustBuild(b.R, "g", n); } else res("rustscale", `cpus ${n}`, "skipped", "no cargo on the data disk");
        } else res("rustscale", `cpus ${n}: boot`, "FAIL", tail(b.err.err + b.err.ex));
        await stopVm(b.vm);
      } catch (e) { res("rustscale", `cpus ${n}`, "FAIL", `${e.code ?? ""} ${e.message ?? e}`); }
    }
  }
  res("end", "elapsed", `${f1((performance.now() - START) / 1000)} s`, `host process ${rss()}`);
}

// ---------------------------------------------------------------- the same commands in a container or here
async function runNative() {
  await prepareWork();
  let R;
  if (MODE === "docker") {
    R = new DockerRunner();
    await R.start();
  } else R = new HostRunner();
  res("setup", "native", MODE, `${os.platform()} ${os.arch()}, ${os.cpus().length} cores, ${MiB(os.totalmem())} MiB`);
  if (MODE === "docker") {
    const u = await R.sh("uname -r; . /etc/os-release; echo $PRETTY_NAME; nproc");
    res("setup", "container", tail(u.out, 3), "");
    if (PHASES.has("install")) await phaseInstall(R);
    if (PHASES.has("hello")) await phaseHello(R);
    if (PHASES.has("compile")) await phaseCompile(R, "d");
    if (PHASES.has("rust") || PHASES.has("rustscale")) {
      if (await installRust(R)) {
        const v = await R.sh("rustc --version; cargo --version; uname -m");
        res("rust", "toolchain", tail(v.out, 3), "docker");
        for (const n of CPUS_LIST) await rustBuild(R, "d", n);
      }
    }
    if (PHASES.has("scale")) {
      for (const n of CPUS_LIST) {
        const m = await luaBuild(R, `ds${n}`, n);
        res("scale", `native lua make -j${n}`, m.ok ? `${f1(m.s)} s` : "FAIL", "");
      }
    }
    await R.stop();
  } else {
    // the runner itself: compilers of the image, no apt
    const cc = await R.sh("clang --version | head -n 1");
    res("setup", "host compiler", tail(cc.out, 1), "");
    await R.sh(`cp /work/h/hello.c ${R.home}/`);
    const times = [];
    for (let i = 0; i < 3; i++) times.push((await R.sh("clang -O2 hello.c -o hello_o2 && ./hello_o2", { cwd: R.home })).s);
    res("compile", "small C file, clang -O2, median of 3", `${f1(times.sort((a, b) => a - b)[1])} s`, `all: ${times.map(f1).join(" ")}`);
    if (!PHASES.has("rust") && !PHASES.has("rustscale")) for (const n of CPUS_LIST) {
      const m = await luaBuild(R, `h${n}`, n);
      res("compile", `lua 5.4.8, make posix -j${n}, clang -O2`, m.ok ? `${f1(m.s)} s` : "FAIL", m.ok ? "" : tail((m.err ?? "") + (m.out ?? "")));
    }
    if (PHASES.has("rust") || PHASES.has("rustscale")) {
      const v = await R.sh("rustc --version; cargo --version; uname -m");
      res("rust", "toolchain", tail(v.out, 3), "the runner itself (rustup)");
      for (const n of CPUS_LIST) await rustBuild(R, "h", n);
    }
  }
  res("end", "elapsed", `${f1((performance.now() - START) / 1000)} s`, "");
}

process.on("unhandledRejection", (e) => { res("run", "unhandled rejection", "FAIL", `${e?.stack ?? e}`.slice(0, 300)); });
await fsp.mkdir(WORK, { recursive: true });
try {
  if (MODE === "guest") await runGuest();
  else await runNative();
} catch (e) {
  res("run", "error", "FAIL", `${e.stack ?? e}`.slice(0, 400));
}
process.exit(0);
