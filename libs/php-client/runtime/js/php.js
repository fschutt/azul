// PHP in the browser: starts php.wasm, runs one request after the other, each on a clean copy of the memory.
//
//   const php = await Php.start({ module: fetch("php.wasm"), mounts: [{ at: "/app", pak }], open, file, extension });
//   const answer = await php.run({ url: "https://site/blog/x", script: "/app/index.php", root: "/app", headers, body });
//   answer: { status, headers: [[name, value], ...], body: Uint8Array, log, exit, runs, files }
//
// Works in a page, a worker and a service worker. No eval: a Content-Security-Policy needs 'wasm-unsafe-eval' and nothing else.
//
// Waiting. PHP waits for an answer of the database in the middle of its C code. Three ways, one php.wasm:
//   "jspi"   the browser puts the whole call aside (WebAssembly.Suspending) until the answer is there.
//   "block"  the worker of PHP sleeps in Atomics.wait() and another thread talks to the network (serveBlocking below). Needs a page that is
//            isolated (COOP and COEP), and no service worker.
//   "again"  works everywhere: the run ends at the wait, and when the answer is there the request starts again from the clean copy, with all
//            it was told before (answers, time, random numbers) told again. What PHP sent is compared, not sent twice.
// Left to itself, start() takes "jspi", then "block" when options.block is given, then "again".

export const KINDS = ["mysql", "tcp", "udp", "mail"];
const NEED_EXTENSION = 2;
const RECV_END = 0, RECV_BROKEN = -1, RECV_TIMEOUT = -2;
const PAGE = 65536;

const LIMITS = {
  seconds: 60, //            PHP's own time; max_execution_time (30) comes first and says so in PHP's words
  waitSeconds: 60, //        for one answer of the page
  bodyBytes: 64 << 20,
  logBytes: 1 << 20,
  writableBytes: 64 << 20,
  streams: 32,
  runs: 300, //              of one request in the way "again"
};

const INI = {
  memory_limit: "128M",
  max_execution_time: 30,
  display_errors: 0,
  log_errors: 1,
  html_errors: 0,
  error_reporting: 32767,
  "date.timezone": "UTC",
  short_open_tag: 0,
  expose_php: 0,
  output_buffering: 4096,
  variables_order: "GPCS",
  request_order: "GP",
  realpath_cache_size: "4096K",
  realpath_cache_ttl: 86400,
  allow_url_include: 0,
  "session.save_path": "/tmp",
  "session.gc_probability": 0,
  upload_tmp_dir: "/tmp",
  sys_temp_dir: "/tmp",
  post_max_size: "64M",
  upload_max_filesize: "64M",
  "mysqlnd.collect_statistics": 0,
  "mysqlnd.collect_memory_statistics": 0,
  "mysqli.allow_local_infile": 0,
  "mysqli.allow_persistent": 0,
  "opcache.enable": 1,
  "opcache.memory_consumption": 32,
  "opcache.interned_strings_buffer": 4,
  "opcache.max_accelerated_files": 4000,
  "opcache.validate_timestamps": 0,
  "opcache.file_update_protection": 0,
  "opcache.save_comments": 1,
  "opcache.max_file_size": 0,
  // There are no programs in a browser: function_exists() must say so.
  disable_functions: "exec,shell_exec,system,passthru,popen,proc_open,proc_close,proc_get_status,proc_terminate,proc_nice,dl",
};

/** What a stopped run throws inside; run() turns it into an answer. */
class Stop extends Error {
  constructor(code, message) {
    super(message);
    this.code = code;
  }
}
const encoder = new TextEncoder();
const decoder = new TextDecoder();
const bytesOf = (value) =>
  value == null ? new Uint8Array(0)
  : typeof value === "string" ? encoder.encode(value)
  : value instanceof Uint8Array ? value
  : ArrayBuffer.isView(value) ? new Uint8Array(value.buffer, value.byteOffset, value.byteLength)
  : new Uint8Array(value);

/** A compiled module from a Response (or a promise of one), bytes, or a module. */
export async function compile(source) {
  source = await source;
  if (source instanceof WebAssembly.Module) return source;
  if (typeof Response === "function" && source instanceof Response) {
    if (!source.ok) throw new Error(`The runtime was not loaded: ${source.status} ${source.url}`);
    return WebAssembly.compileStreaming(source);
  }
  return WebAssembly.compile(source);
}

/** The archive of a site: "AZLPAK1 N\n", a list of N bytes, then the bytes of the files. The list: one line with the time (seconds since
 *  1970), then sorted lines "SIZE OFFSET PATH"; OFFSET counts from the end of the list, "-" names a file that options.file() brings. */
export function readPak(bytes) {
  bytes = bytesOf(bytes);
  const end = bytes.subarray(0, 32).indexOf(10);
  const match = end < 0 ? null : /^AZLPAK1 ([0-9]+)$/.exec(decoder.decode(bytes.subarray(0, end)));
  const at = end + 1;
  if (!match || at + Number(match[1]) > bytes.length) throw new Error("This is no archive of a site (AZLPAK1).");
  return { list: bytes.subarray(at, at + Number(match[1])), data: bytes.subarray(at + Number(match[1])) };
}

/** Packs files { path: bytes } (null: only named, with sizes[path]) into such an archive. */
export function writePak(files, time = 0, sizes = {}) {
  const paths = Object.keys(files).sort((a, b) => {
    const [x, y] = [a.lastIndexOf("/"), b.lastIndexOf("/")].map((n, i) => [a, b][i].slice(0, n + 1));
    return x < y ? -1 : x > y ? 1 : a < b ? -1 : a > b ? 1 : 0;
  });
  let offset = 0;
  let list = `${time}\n`;
  const parts = [];
  for (const path of paths) {
    const data = files[path] === null ? null : bytesOf(files[path]);
    list += data ? `${data.length} ${offset} ${path}\n` : `${sizes[path] ?? 0} - ${path}\n`;
    if (data) {
      parts.push(data);
      offset += data.length;
    }
  }
  const lines = encoder.encode(list);
  return join([encoder.encode(`AZLPAK1 ${lines.length}\n`), lines, ...parts]);
}

function join(parts) {
  let n = 0;
  for (const part of parts) n += part.length;
  const all = new Uint8Array(n);
  let at = 0;
  for (const part of parts) {
    all.set(part, at);
    at += part.length;
  }
  return all;
}

// ---- the page's side: connections, files, time ------------------------------------------------------------------------------------------

const wait = (ms) => new Promise((done) => setTimeout(done, Math.min(ms, 2 ** 31 - 1)));

/** promise, or "late" after ms. */
function within(promise, ms) {
  let timer;
  const late = new Promise((done) => {
    timer = setTimeout(done, Math.min(ms, 2 ** 31 - 1), "late");
  });
  return Promise.race([promise, late]).finally(() => clearTimeout(timer));
}

/** One stream of the page, read ahead by one read() at a time. */
class Line {
  constructor(stream, whole) {
    this.stream = stream;
    this.whole = whole; // datagrams and mail: a part is a message, never joined or split
    this.parts = [];
    this.over = null; // RECV_END or RECV_BROKEN
    this.reading = null;
  }
  /** At most n bytes that are here, a code when the stream is over, null when there is nothing yet. */
  take(n) {
    const part = this.parts[0];
    if (!part) return this.over;
    if (part.length > n && !this.whole) {
      this.parts[0] = part.subarray(n);
      return part.subarray(0, n);
    }
    this.parts.shift();
    return part.length > n ? part.subarray(0, n) : part;
  }
  /** Settles when take() has something. */
  more() {
    this.reading ??= (async () => {
      try {
        const part = await this.stream.read();
        if (part === null || part === undefined) this.over = RECV_END;
        else if (part.length) this.parts.push(part);
      } catch {
        this.over = RECV_BROKEN;
      }
      this.reading = null;
      if (this.over === null && !this.parts.length) await this.more();
    })();
    return this.reading;
  }
  close() {
    try {
      this.stream.close();
    } catch {
      // it was closed already
    }
  }
}

/** What a request asks of the page. Every answer is a value, or a promise of one when PHP has to wait. */
class Desk {
  constructor(options, limits) {
    this.options = options;
    this.limits = limits;
    this.lines = [];
  }
  longest(ms) {
    const most = this.limits.waitSeconds * 1000;
    return ms < 0 ? most : Math.min(ms, most);
  }
  /** { id } or { why } */
  async open(kind, name, port, ms) {
    if (this.lines.length >= this.limits.streams) return { why: "Too many connections" };
    if (!this.options.open) return { why: "This page has no line to the network" };
    const id = this.lines.push(null) - 1;
    try {
      const opening = Promise.resolve(this.options.open(KINDS[kind], name, port));
      const stream = await within(opening, this.longest(ms));
      if (stream === "late") {
        opening.then((late) => late.close(), () => {});
        return { why: "Connection timed out" };
      }
      this.lines[id] = new Line(stream, kind >= 2);
      return { id };
    } catch (error) {
      return { why: String(error?.message || error?.code || error) };
    }
  }
  /** Bytes or a code. */
  recv(id, n, ms) {
    const line = this.lines[id];
    if (!line) return RECV_BROKEN;
    return line.take(n) ?? within(line.more(), this.longest(ms)).then(() => line.take(n) ?? RECV_TIMEOUT);
  }
  send(id, data) {
    try {
      this.lines[id].stream.write(data);
      return data.length;
    } catch {
      return -1;
    }
  }
  close(id) {
    this.lines[id]?.close();
    this.lines[id] = null;
  }
  /** The bytes of a file that the archive only names, or null. */
  async file(path) {
    try {
      const data = await within(Promise.resolve(this.options.file?.(path)), this.longest(-1));
      return data === "late" || data == null ? null : bytesOf(data);
    } catch {
      return null;
    }
  }
  sleep(ms) {
    return wait(this.longest(ms));
  }
  end() {
    for (const line of this.lines) line?.close();
    this.lines = [];
  }
}

// ---- waiting "block": the desk is in another thread --------------------------------------------------------------------------------------

const AREA = 1 << 20; // bytes of one answer; the four numbers before it: state, code, length, bytes that follow

/** The memory that both threads share. Only an isolated page may make one. */
export const blockMemory = () => new SharedArrayBuffer(16 + AREA);

/** Runs on the thread that stays awake: answers what the PHP worker at the other end of `port` asks. options: open, file, limits. */
export function serveBlocking(port, memory, options) {
  const numbers = new Int32Array(memory, 0, 4);
  const area = new Uint8Array(memory, 16);
  const limits = { ...LIMITS, ...options.limits };
  let desk = new Desk(options, limits);
  let rest = null;
  const answer = (code, data = new Uint8Array(0)) => {
    const part = data.subarray(0, AREA);
    rest = data.length > AREA ? data.subarray(AREA) : null;
    area.set(part);
    numbers[1] = code;
    numbers[2] = part.length;
    numbers[3] = data.length - part.length;
    Atomics.store(numbers, 0, 1);
    Atomics.notify(numbers, 0);
  };
  const work = {
    async open(...args) {
      const { id, why } = await desk.open(...args);
      return id === undefined ? [-1, encoder.encode(why)] : [id];
    },
    async recv(id, n, ms) {
      const got = await desk.recv(id, Math.min(n, AREA), ms);
      return typeof got === "number" ? [got] : [got.length, got];
    },
    send: (id, data) => [desk.send(id, data)],
    close: (id) => void desk.close(id),
    async file(path) {
      const data = await desk.file(path);
      return data ? [data.length, data] : [-1];
    },
    rest: () => [0, rest],
    async sleep(ms) {
      await desk.sleep(ms);
      return [0];
    },
    end() {
      desk.end();
      desk = new Desk(options, limits);
    },
  };
  port.onmessage = async ({ data: [name, ...args] }) => {
    if (!Object.hasOwn(work, name)) return;
    const result = await work[name](...args);
    if (result) answer(...result);
  };
}

/** The desk as the PHP worker sees it: every call sleeps until the other thread has answered. */
class FarDesk {
  constructor({ port, memory }) {
    this.port = port;
    this.numbers = new Int32Array(memory, 0, 4);
    this.area = new Uint8Array(memory, 16);
  }
  ask(...message) {
    Atomics.store(this.numbers, 0, 0);
    this.port.postMessage(message);
    Atomics.wait(this.numbers, 0, 0);
    const [, code, n, more] = this.numbers;
    const data = this.area.slice(0, n);
    return { code, data: more ? join([data, this.ask("rest").data]) : data };
  }
  open(...args) {
    const { code, data } = this.ask("open", ...args);
    return code < 0 ? { why: decoder.decode(data) } : { id: code };
  }
  recv(id, n, ms) {
    const { code, data } = this.ask("recv", id, n, ms);
    return code > 0 ? data : code;
  }
  send(id, data) {
    return this.ask("send", id, data).code;
  }
  close(id) {
    this.port.postMessage(["close", id]);
  }
  file(path) {
    const { code, data } = this.ask("file", path);
    return code < 0 ? null : data;
  }
  sleep(ms) {
    this.ask("sleep", ms);
  }
  end() {
    this.port.postMessage(["end"]);
  }
}

// ---- waiting "again": what a request was told, for the next run of the same request ---------------------------------------------------------

/** The way "again" ends a run with this; `until` settles when the next one can start. */
class Again {
  constructor(until) {
    this.until = until;
  }
}

class Journal {
  constructor(desk) {
    this.desk = desk;
    this.told = [];
    this.sent = [];
    this.rewind();
  }
  rewind() {
    this.at = 0;
    this.sendAt = 0;
  }
  /** The value of this place in the request: the one of the run before, or a new one. */
  tell(make) {
    if (this.at < this.told.length) return this.told[this.at++];
    const value = make();
    if (value instanceof Promise) throw new Again(value.then((answer) => void this.told.push(answer)));
    this.told.push(value);
    this.at++;
    return value;
  }
  send(id, data) {
    const before = this.sent[this.sendAt++];
    if (!before) {
      this.sent.push([id, data]);
      return this.desk.send(id, data);
    }
    if (before[0] !== id || before[1].length !== data.length || before[1].some((byte, i) => byte !== data[i])) {
      throw new Stop("repeat", "The request did not repeat itself.");
    }
    return data.length;
  }
}

// ---- one run, and the machine it runs on ----------------------------------------------------------------------------------------------------

class Run {
  constructor(limits, desk, journal) {
    this.limits = limits;
    this.desk = desk;
    this.journal = journal;
    this.status = 0;
    this.headers = [];
    this.body = [];
    this.bodyBytes = 0;
    this.log = [];
    this.logBytes = 0;
    this.files = new Map();
    this.why = "";
    this.waited = 0;
    this.stopAt = performance.now() + limits.seconds * 1000;
  }
  told(make) {
    return this.journal ? this.journal.tell(make) : make();
  }
}

/** One instance of php.wasm with its side modules. */
class Machine {
  constructor(php, sides) {
    this.php = php;
    this.run = null;
    const e = new WebAssembly.Instance(php.module, { azl: this.imports() }).exports;
    this.e = e;
    this.memory = e.memory;
    e._initialize?.();
    this.entries = sides.map((side) => loadSide(this, side));
    this.start = php.waiting === "jspi" ? WebAssembly.promising(e.azl_run) : e.azl_run;
  }

  bytes(at, n) {
    return new Uint8Array(this.memory.buffer, at >>> 0, n);
  }
  text(at, n) {
    return decoder.decode(this.bytes(at, n));
  }
  /** Copies a value into the memory of PHP: [address, length]. */
  put(value) {
    const data = bytesOf(value);
    const at = this.e.azl_alloc(data.length) >>> 0;
    if (!at) throw new Stop("memory", "No memory for the request.");
    this.bytes(at, data.length).set(data);
    return [at, data.length];
  }

  /** The state: all of the linear memory and the one global that changes (build.sh checks that there is no other). */
  copy() {
    const words = new BigUint64Array(this.memory.buffer);
    let n = words.length;
    while (n && words[n - 1] === 0n) n--;
    return { bytes: this.bytes(0, n * 8).slice(), stack: this.e.__stack_pointer.value };
  }
  /** Puts a state back. What lies behind it is zero again. */
  restore({ bytes, stack }) {
    const missing = bytes.length - this.memory.buffer.byteLength;
    if (missing > 0) this.memory.grow(Math.ceil(missing / PAGE));
    const all = new Uint8Array(this.memory.buffer);
    all.set(bytes);
    all.fill(0, bytes.length);
    this.e.__stack_pointer.value = stack;
  }

  imports() {
    const m = this;
    const { php } = this;

    // A call that can wait. work() gives a value or a promise of one, use() writes it into the memory of PHP when PHP goes on.
    const waits = (work, use = (run, value) => value) => {
      if (php.waiting === "again") return (...args) => use(m.run, m.run.journal.tell(() => work(m.run, ...args)), ...args);
      if (php.waiting === "block") return (...args) => use(m.run, work(m.run, ...args), ...args);
      return new WebAssembly.Suspending((...args) => {
        const { run } = m;
        const value = work(run, ...args);
        if (!(value instanceof Promise)) return use(run, value, ...args);
        const begin = performance.now();
        return value.then((answer) => {
          const ms = performance.now() - begin;
          run.stopAt += ms;
          run.waited += ms;
          return use(run, answer, ...args);
        });
      });
    };
    const clock = (kind) => (kind ? performance.now() : Date.now());
    const noise = (n) => {
      const all = new Uint8Array(n);
      for (let i = 0; i < n; i += PAGE) crypto.getRandomValues(all.subarray(i, i + PAGE));
      return all;
    };

    return {
      now: (kind) => (m.run ? m.run.told(() => clock(kind)) : clock(kind)),
      random: (at, n) => m.bytes(at, n).set(m.run ? m.run.told(() => noise(n)) : noise(n)),
      tick() {
        const now = performance.now();
        if (m.run && now > m.run.stopAt) throw new Stop("time", `The page was stopped after ${m.run.limits.seconds} seconds.`);
        return now;
      },
      out(at, n) {
        const { run } = m;
        if (!run) return;
        run.bodyBytes += n;
        if (run.bodyBytes > run.limits.bodyBytes) throw new Stop("body", "The answer is too large.");
        run.body.push(m.bytes(at, n).slice());
      },
      head(status, at, n) {
        const { run } = m;
        if (!run) return;
        run.status = status;
        run.headers = m.text(at, n).split("\n").filter(Boolean).map((line) => {
          const colon = line.indexOf(":");
          return colon < 0 ? [line, ""] : [line.slice(0, colon), line.slice(colon + 1).trim()];
        });
      },
      log(at, n) {
        const text = m.text(at, n);
        const { run } = m;
        if (!run) {
          php.startLog += text;
        } else if ((run.logBytes += n) <= run.limits.logBytes) {
          run.log.push(text.endsWith("\n") ? text : `${text}\n`);
        }
      },
      pak: (pak, offset, to, n) => m.bytes(to, n).set(php.paks[pak].subarray(offset, offset + n)),
      file: (at, n, data, size) => void m.run?.files.set(m.text(at, n), m.bytes(data, size).slice()),
      need: waits(
        (run, what, at, n) => {
          const name = m.text(at, n);
          if (what === NEED_EXTENSION) throw new Stop("extension", name);
          return php.fetched.get(name) ?? run.desk.file(name);
        },
        (run, data, what, at, n) => {
          if (typeof data === "number") return data;
          return data ? php.keep(m.text(at, n), data) : -1;
        },
      ),
      open: waits(
        (run, kind, at, n, port, ms) => run.desk.open(kind, m.text(at, n), port, ms),
        (run, { id, why }) => {
          run.why = why ?? "";
          return id ?? -1;
        },
      ),
      why(to, n) {
        const text = encoder.encode(m.run.why).subarray(0, n);
        m.bytes(to, text.length).set(text);
        return text.length;
      },
      recv: waits(
        (run, id, to, n, ms) => run.desk.recv(id, n, ms),
        (run, got, id, to) => {
          if (typeof got === "number") return got;
          m.bytes(to, got.length).set(got);
          return got.length;
        },
      ),
      send(id, at, n) {
        const data = m.bytes(at, n).slice();
        return (m.run.journal ?? m.run.desk).send(id, data);
      },
      // A run that is repeated finds its connections open; they are closed when the request is over.
      close: (id) => void (m.run.journal || m.run.desk.close(id)),
      // In the way "again" the time would pass in every run once more.
      sleep: waits((run, ms) => (run.journal ? 0 : run.desk.sleep(ms)), () => undefined),
    };
  }
}

// ---- side modules (gd, intl) ------------------------------------------------------------------------------------------------------------

/** Loads an extension that was linked as a side module (dylink.0). The main module is an ordinary one: its exports are what a side module may
 *  use, functions as they are and data as globals that hold the address. */
function loadSide(machine, { name, module }) {
  const [section] = WebAssembly.Module.customSections(module, "dylink.0");
  if (!section) throw new Error(`${name} is no side module.`);
  const info = readDylink(new Uint8Array(section));
  const { e } = machine;
  const table = e.__indirect_function_table;
  const align = 1 << info.memoryAlign;
  const block = info.memorySize ? e.azl_alloc(info.memorySize + align) >>> 0 : 0;
  if (info.memorySize && !block) throw new Error(`No memory for ${name}.`);
  const memoryBase = Math.ceil(block / align) * align;
  machine.bytes(memoryBase, info.memorySize).fill(0);
  const tableBase = table.grow(info.tableSize);
  const global = (value) => new WebAssembly.Global({ value: "i32", mutable: true }, value);
  const inTable = new Map();
  let exports;
  const lookup = (symbol) => exports?.[symbol] ?? e[symbol];
  const indexOf = (symbol) => {
    const f = lookup(symbol);
    if (typeof f !== "function") throw new Error(`${name} needs ${symbol}.`);
    if (!inTable.size) for (let i = 0; i < table.length; i++) if (table.get(i)) inTable.set(table.get(i), i);
    if (!inTable.has(f)) {
      const at = table.grow(1);
      table.set(at, f);
      inTable.set(f, at);
    }
    return inTable.get(f);
  };
  const env = { memory: e.memory, __indirect_function_table: table, __stack_pointer: e.__stack_pointer, __memory_base: memoryBase, __table_base: tableBase };
  const got = { "GOT.mem": {}, "GOT.func": {} };
  const own = [];
  for (const { module: from, name: symbol, kind } of WebAssembly.Module.imports(module)) {
    if (from in got) {
      got[from][symbol] = global(0);
      own.push([from, symbol]);
    } else if (from === "env" && !(symbol in env)) {
      const value = lookup(symbol);
      if (kind === "tag" ? !(value instanceof WebAssembly.Tag) : typeof value !== "function") throw new Error(`${name} needs ${symbol}.`);
      env[symbol] = value;
    }
  }
  exports = new WebAssembly.Instance(module, { env, ...got }).exports;
  for (const [from, symbol] of own) {
    if (from === "GOT.func") {
      got[from][symbol].value = indexOf(symbol);
    } else {
      const mine = exports[symbol];
      const address = mine instanceof WebAssembly.Global ? memoryBase + mine.value : e[symbol]?.value;
      if (address === undefined) throw new Error(`${name} needs ${symbol}.`);
      got[from][symbol].value = address;
    }
  }
  exports.__wasm_apply_data_relocs?.();
  exports.__wasm_call_ctors?.();
  return exports.get_module();
}

function readDylink(bytes) {
  let at = 0;
  const number = () => {
    let value = 0;
    for (let shift = 0; ; shift += 7) {
      const byte = bytes[at++];
      value |= (byte & 127) << shift;
      if (byte < 128) return value >>> 0;
    }
  };
  while (at < bytes.length) {
    const kind = bytes[at++];
    const size = number();
    if (kind === 1) return { memorySize: number(), memoryAlign: number(), tableSize: number(), tableAlign: number() };
    at += size;
  }
  return { memorySize: 0, memoryAlign: 0, tableSize: 0, tableAlign: 0 };
}

// ---- PHP --------------------------------------------------------------------------------------------------------------------------------

export class Php {
  /** options: module; mounts [{ at, pak }]; writable ["/tmp"]; ini {}; compile [paths]; instances 1; limits {}; waiting; block { port, memory };
   *  open(kind, name, port); file(path); extension(name). */
  static async start(options) {
    const php = new Php();
    php.options = options;
    php.limits = { ...LIMITS, ...options.limits };
    php.waiting = options.waiting ?? (typeof WebAssembly.Suspending === "function" ? "jspi" : options.block ? "block" : "again");
    php.module = await compile(options.module);
    php.mounts = (options.mounts ?? []).map(({ at, pak }) => ({ at, ...readPak(pak) }));
    php.paks = php.mounts.map((mount) => mount.data);
    php.fetched = new Map();
    php.queue = [];
    php.stopped = false;
    php.prepare([]);
    return php;
  }

  /** Starts PHP, mounts the site, compiles the files of options.compile, and keeps the state from which every request starts. */
  prepare(sides) {
    const { options } = this;
    this.startLog = "";
    const m = new Machine(this, sides);
    const check = (what, ok) => {
      if (!ok) throw new Error(`PHP did not start (${what}). ${this.startLog}`.trim());
    };
    for (const entry of m.entries) check("extension", m.e.azl_extension(entry) === 0);
    const ini = Object.entries({ ...INI, ...options.ini }).map(([key, value]) => `${key}="${String(value).replace(/["\n\0]/g, "")}"\n`);
    check("settings", m.e.azl_start(...m.put(ini.join(""))) === 0);
    m.e.azl_writable_limit(this.limits.writableBytes);
    for (const path of options.writable ?? ["/tmp"]) check(path, m.e.azl_writable(...m.put(path)) === 0);
    this.mounts.forEach(({ at, list }, pak) => check(`the archive at ${at}`, m.e.azl_mount(...m.put(at), pak, ...m.put(list)) >= 0));
    this.compiled = options.compile?.length ? m.e.azl_compile(...m.put(options.compile.join("\n"))) : 0;
    this.base = { sides, state: m.copy() };
    m.base = this.base;
    m.clean = true;
    this.free = [m];
    this.count = 1;
  }

  /** Runs one request: { url, method, headers, body, script, root, pathInfo, uri, server {}, env {}, files { path: bytes }, keepFiles }.
   *  Does not throw for what PHP does: a crash or a limit is an answer with status 500 and `stopped` { code, message }. */
  async run(request) {
    const vars = variables(request);
    const body = bytesOf(request.body);
    const begin = performance.now();
    let m = await this.take();
    const desk = this.waiting === "block" ? new FarDesk(this.options.block) : new Desk(this.options, this.limits);
    let journal = this.waiting === "again" ? new Journal(desk) : null;
    let run, stopped, exit;
    let runs = 0;
    for (;;) {
      runs++;
      let error;
      try {
        if (m.base !== this.base) {
          m = new Machine(this, this.base.sides);
          m.base = this.base;
        }
        if (!m.clean) m.restore(this.base.state);
        m.clean = false;
        run = m.run = new Run(this.limits, desk, journal);
        for (const [path, data] of Object.entries(request.files ?? {})) {
          if (m.e.azl_put(...m.put(path), ...m.put(data))) throw new Stop("files", `${path} cannot be written.`);
        }
        exit = await m.start(...m.put(vars), ...m.put(body), request.keepFiles ? 1 : 0);
      } catch (caught) {
        error = caught;
      }
      m.run = null;
      if (error instanceof Again) {
        if (runs < this.limits.runs) {
          await error.until;
          journal.rewind();
          continue;
        }
        error = new Stop("runs", "The request waited too often.");
      } else if (error instanceof Stop && error.code === "extension") {
        // The page brings the extension, PHP starts anew with it, and so does the request. What it sent stays sent: a write before the first
        // use of an extension is refused rather than done twice.
        const failed = journal || !run.desk.lines?.length ? await this.extend(error.message) : new Stop("extension", `${error.message} was needed too late.`);
        journal?.rewind();
        if (!failed) continue;
        error = failed;
      }
      if (error) stopped = { code: error instanceof Stop ? error.code : "crash", message: String(error?.message ?? error) };
      break;
    }
    desk.end();
    this.give(m);
    const about = { log: run?.log.join("") ?? "", exit: exit ?? 255, runs, ms: performance.now() - begin, waited: run?.waited ?? 0 };
    if (stopped) return { status: 500, headers: [], body: new Uint8Array(0), files: new Map(), stopped, ...about };
    return { status: run.status || 200, headers: run.headers, body: join(run.body), files: run.files, stopped: null, ...about };
  }

  take() {
    if (this.stopped) throw new Error("PHP was stopped.");
    if (this.free.length) return this.free.pop();
    if (this.count < (this.options.instances ?? 1)) {
      this.count++;
      const m = new Machine(this, this.base.sides);
      m.base = this.base;
      return m;
    }
    return new Promise((done) => this.queue.push(done));
  }
  give(m) {
    if (this.stopped) return;
    const next = this.queue.shift();
    if (next) next(m);
    else this.free.push(m);
  }

  keep(path, data) {
    const known = this.fetched.get(path);
    if (known !== undefined) return known;
    const pak = this.paks.push(data) - 1;
    this.fetched.set(path, pak);
    return pak;
  }

  /** Adds an extension; what went wrong, or nothing. */
  async extend(name) {
    try {
      if (this.base.sides.some((side) => side.name === name)) return undefined;
      if (!this.options.extension) throw new Error(`The extension ${name} is not here.`);
      const module = await compile(this.options.extension(name));
      const { count, free } = this;
      if (!this.base.sides.some((side) => side.name === name)) {
        this.prepare([...this.base.sides, { name, module }]);
        this.count = count; // the machines of before are replaced when they are used next
        this.free = free;
      }
      return undefined;
    } catch (error) {
      return error instanceof Stop ? error : new Stop("extension", String(error?.message ?? error));
    }
  }

  stop() {
    this.stopped = true;
    this.free = [];
    this.base = null;
    for (const next of this.queue) next(Promise.reject(new Error("PHP was stopped.")));
  }
}

/** The variables of a request as a web server gives them, NAME\0VALUE\0. */
export function variables(request) {
  const url = new URL(request.url ?? "http://localhost/");
  const root = request.root ?? "/app";
  const { script } = request;
  if (!script) throw new Error("run() needs the path of a script.");
  const name = script.startsWith(`${root}/`) ? script.slice(root.length) : script;
  const pathInfo = request.pathInfo ?? "";
  const vars = {
    GATEWAY_INTERFACE: "CGI/1.1",
    SERVER_SOFTWARE: "azproxy",
    SERVER_PROTOCOL: "HTTP/1.1",
    SERVER_NAME: url.hostname,
    SERVER_PORT: url.port || (url.protocol === "https:" ? "443" : "80"),
    SERVER_ADDR: "127.0.0.1",
    REMOTE_ADDR: request.remote ?? "127.0.0.1",
    REMOTE_PORT: "0",
    REQUEST_SCHEME: url.protocol.slice(0, -1),
    REQUEST_METHOD: (request.method ?? "GET").toUpperCase(),
    REQUEST_URI: request.uri ?? url.pathname + url.search,
    QUERY_STRING: url.search.slice(1),
    DOCUMENT_ROOT: root,
    SCRIPT_FILENAME: script,
    SCRIPT_NAME: name,
    PHP_SELF: name + pathInfo,
    HTTP_HOST: url.host,
  };
  if (url.protocol === "https:") vars.HTTPS = "on";
  if (pathInfo) vars.PATH_INFO = pathInfo;
  const headers = request.headers ?? {};
  for (const [key, value] of typeof headers[Symbol.iterator] === "function" ? headers : Object.entries(headers)) {
    const upper = key.toUpperCase().replace(/[^A-Z0-9]/g, "_");
    if (upper === "PROXY") continue; // HTTP_PROXY would be read as a setting (httpoxy)
    vars[upper === "CONTENT_TYPE" || upper === "CONTENT_LENGTH" ? upper : `HTTP_${upper}`] = value;
  }
  if (request.body != null) vars.CONTENT_LENGTH = String(bytesOf(request.body).length);
  Object.assign(vars, request.server);
  let text = "";
  for (const [key, value] of Object.entries(vars)) text += `${key}\0${String(value).replace(/\0/g, "")}\0`;
  for (const [key, value] of Object.entries(request.env ?? {})) text += `:env\0${key}=${String(value).replace(/\0/g, "")}\0`;
  return text;
}
