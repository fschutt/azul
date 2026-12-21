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
  "error_reporting": "E_ALL",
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
/** The way "again": the run ends here, `until` settles when it can go on. */
class Again {
  constructor(until) {
    this.until = until;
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

// ---- one connection ------------------------------------------------------------------------------------------------------------------

/** Reads ahead from a stream of the page, one read() at a time. */
class Line {
  constructor(stream) {
    this.stream = stream;
    this.parts = [];
    this.ended = null; // RECV_END or RECV_BROKEN
    this.reading = null;
  }
  /** Settles when there is something to take. */
  more() {
    this.reading ??= Promise.resolve()
      .then(() => this.stream.read())
      .then(
        (part) => {
          if (part === null || part === undefined) this.ended = RECV_END;
          else if (part.length) this.parts.push(part);
        },
        () => {
          this.ended = RECV_BROKEN;
        },
      )
      .then(() => {
        this.reading = null;
      });
    return this.reading;
  }
  /** At most n bytes of what is there, a code when it is over, null when there is nothing yet. A datagram is never joined or split. */
  take(n, whole) {
    const part = this.parts[0];
    if (!part) return this.ended;
    if (part.length <= n || whole) {
      this.parts.shift();
      return part.length <= n ? part : part.subarray(0, n);
    }
    this.parts[0] = part.subarray(n);
    return part.subarray(0, n);
  }
  close() {
    try {
      this.stream.close();
    } catch {
      // it was closed already
    }
  }
}

const sleep = (ms) => new Promise((done) => setTimeout(done, ms));

/** promise, or "late" after ms (negative: never). */
function within(promise, ms) {
  if (ms < 0) return promise;
  let timer;
  const late = new Promise((done) => {
    timer = setTimeout(() => done("late"), Math.min(ms, 2 ** 31 - 1));
  });
  return Promise.race([promise, late]).finally(() => clearTimeout(timer));
}

// ---- one run: all that JavaScript keeps for a request -------------------------------------------------------------------------------

class Run {
  constructor(php, journal) {
    this.php = php;
    this.limits = php.limits;
    this.body = [];
    this.bodyBytes = 0;
    this.status = 0;
    this.headers = [];
    this.log = [];
    this.logBytes = 0;
    this.files = new Map();
    this.why = "";
    this.stopAt = performance.now() + this.limits.seconds * 1000;
    this.journal = journal;
    this.at = 0;
  }

  // What must be the same when a run is repeated is written down once and told again.
  told(make) {
    const { journal } = this;
    if (!journal) return make();
    if (this.at < journal.told.length) return journal.told[this.at++];
    const value = make();
    journal.told.push(value);
    this.at++;
    return value;
  }
}

/** What outlives the runs of one request: its connections, and in the way "again" all it was told. */
class Journal {
  constructor() {
    this.told = [];
    this.lines = [];
    this.sent = []; // for each connection the bytes that went out
  }
  close() {
    for (const line of this.lines) line?.close();
    this.lines = [];
  }
}

// ---- the machine: one instance of php.wasm --------------------------------------------------------------------------------------------

class Machine {
  constructor(php, module, sides) {
    this.php = php;
    this.run = null;
    this.instance = new WebAssembly.Instance(module, { azl: this.imports() });
    const e = this.instance.exports;
    this.e = e;
    this.memory = e.memory;
    this.sides = [];
    for (const side of sides) this.sides.push(loadSide(this, side));
    this.call = php.waiting === "jspi" ? WebAssembly.promising(e.azl_run) : e.azl_run;
  }

  bytes(at, n) {
    return new Uint8Array(this.memory.buffer, at, n);
  }
  text(at, n) {
    return decoder.decode(this.bytes(at, n));
  }
  /** Copies bytes into the memory of PHP. */
  put(value) {
    const data = bytesOf(value);
    const at = this.e.azl_alloc(data.length) >>> 0;
    if (!at) throw new Stop("memory", "No memory for the request.");
    this.bytes(at, data.length).set(data);
    return [at, data.length];
  }

  /** The state after the start: all of the linear memory and the one global that changes (build.sh checks that there is no other). */
  copy() {
    const all = new Uint8Array(this.memory.buffer);
    let n = all.length;
    const words = new BigUint64Array(this.memory.buffer);
    while (n && words[n / 8 - 1] === 0n) n -= 8;
    return { bytes: all.slice(0, n), stack: this.e.__stack_pointer.value };
  }
  /** Puts it back; what lies behind it is zero again. */
  restore(copy) {
    const missing = copy.bytes.length - this.memory.buffer.byteLength;
    if (missing > 0) this.memory.grow(Math.ceil(missing / PAGE));
    const all = new Uint8Array(this.memory.buffer);
    all.set(copy.bytes);
    all.fill(0, copy.bytes.length);
    this.e.__stack_pointer.value = copy.stack;
  }

  imports() {
    const m = this;
    const { php } = this;
    const { waiting, options } = php;

    // A function that can wait. work(run) gives the answer, or a promise of it.
    const waits = (work) => {
      if (waiting === "jspi") {
        return new WebAssembly.Suspending(async (...args) => {
          const { run } = m;
          const value = await work(run, ...args);
          run.stopAt += 0;
          return value;
        });
      }
      return (...args) => {
        const { run } = m;
        const value = work(run, ...args);
        if (value instanceof Promise) throw new Again(value);
        return value;
      };
    };

    const lineOf = (run, id) => run.journal.lines[id];

    const open = (run, kind, at, n, port, timeout) => {
      const name = m.text(at, n);
      const { journal } = run;
      if (journal.lines.length >= run.limits.streams) {
        run.why = "Too many connections.";
        return -1;
      }
      const ms = timeout < 0 ? run.limits.waitSeconds * 1000 : Math.min(timeout, run.limits.waitSeconds * 1000);
      const done = (value) => {
        if (value === "late") return { why: "Connection timed out" };
        if (value instanceof Error) return { why: value.message || String(value.code) };
        const id = journal.lines.length;
        journal.lines.push(new Line(value));
        journal.sent.push([]);
        return { id };
      };
      let made;
      try {
        if (!options.open) throw new Error("This page has no line to the network.");
        made = options.open(KINDS[kind], name, port);
      } catch (error) {
        made = Promise.reject(error);
      }
      const opening = Promise.resolve(made).catch((error) => (error instanceof Error ? error : new Error(String(error))));
      return within(opening, ms).then((value) => {
        if (value === "late") {
          opening.then((stream) => {
            if (!(stream instanceof Error)) stream.close();
          });
        }
        return done(value);
      });
    };

    const recv = (run, id, n, timeout) => {
      const line = lineOf(run, id);
      if (!line) return RECV_BROKEN;
      const whole = line.whole;
      const there = line.take(n, whole);
      if (there !== null) return there;
      const ms = timeout < 0 ? run.limits.waitSeconds * 1000 : Math.min(timeout, run.limits.waitSeconds * 1000);
      return within(line.more(), ms).then((late) => {
        const got = line.take(n, whole);
        return got !== null ? got : late === "late" ? RECV_TIMEOUT : RECV_TIMEOUT;
      });
    };
    const deliver = (got, to) => {
      if (typeof got === "number") return got;
      m.bytes(to, got.length).set(got);
      return got.length;
    };

    // In the way "again" an answer is written down, so that the next run gets it at the same place.
    const remembered = (run, work, use) => {
      if (waiting !== "again") {
        const value = work();
        return value instanceof Promise ? value.then(use) : use(value);
      }
      const { journal } = run;
      if (run.at < journal.told.length) return use(journal.told[run.at++]);
      const value = work();
      if (value instanceof Promise) {
        throw new Again(value.then((answer) => void journal.told.push(answer)));
      }
      journal.told.push(value);
      run.at++;
      return use(value);
    };

    return {
      now: (clock) => m.run ? m.run.told(() => (clock ? performance.now() : Date.now())) : clock ? performance.now() : Date.now(),
      tick() {
        const now = performance.now();
        if (m.run && now > m.run.stopAt) throw new Stop("time", `The page was stopped after ${m.run.limits.seconds} seconds.`);
        return now;
      },
      random(at, n) {
        const make = () => {
          const all = new Uint8Array(n);
          for (let i = 0; i < n; i += PAGE) crypto.getRandomValues(all.subarray(i, i + PAGE));
          return all;
        };
        m.bytes(at, n).set(m.run ? m.run.told(make) : make());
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
          return [line.slice(0, colon), line.slice(colon + 1).trim()];
        });
      },
      log(at, n) {
        const { run } = m;
        const text = m.text(at, n);
        if (!run) return void php.startLog.push(text);
        run.logBytes += n;
        if (run.logBytes <= run.limits.logBytes) run.log.push(text);
      },
      pak(pak, offset, to, n) {
        m.bytes(to, n).set(php.paks[pak].subarray(offset, offset + n));
      },
      file(at, n, data, size) {
        m.run?.files.set(m.text(at, n), m.bytes(data, size).slice());
      },
      need: waits((run, what, at, n) => {
        const name = m.text(at, n);
        if (what === NEED_EXTENSION) throw new Stop("extension", name);
        return php.fetchFile(name, run?.limits ?? php.limits);
      }),
      open: waits((run, kind, at, n, port, timeout) =>
        remembered(run, () => open(run, kind, at, n, port, timeout), (answer) => {
          if (typeof answer === "number") return answer;
          if (answer.why !== undefined) {
            run.why = answer.why;
            return -1;
          }
          run.journal.lines[answer.id].whole = kind >= 2;
          return answer.id;
        })),
      why(to, n) {
        const text = encoder.encode(m.run.why).subarray(0, n);
        m.bytes(to, text.length).set(text);
        return text.length;
      },
      recv: waits((run, id, to, n, timeout) => remembered(run, () => recv(run, id, n, timeout), (got) => deliver(got, to))),
      send(id, at, n) {
        const { run } = m;
        const line = lineOf(run, id);
        if (!line) return -1;
        const data = m.bytes(at, n).slice();
        if (waiting === "again" && !repeat(run, id, data)) return n;
        try {
          line.stream.write(data);
        } catch {
          return -1;
        }
        return n;
      },
      close(id) {
        const { run } = m;
        // A run that repeats closes only what the page has open: the numbers stay the same.
        if (waiting === "again") return;
        lineOf(run, id)?.close();
        run.journal.lines[id] = undefined;
      },
      sleep: waits((run, ms) => {
        if (waiting === "again") return undefined; // the time would pass in every run again
        return sleep(Math.min(ms, run.limits.waitSeconds * 1000));
      }),
    };
  }
}

/** True when these bytes are new. The bytes of a repeated run must be the ones of the run before. */
function repeat(run, id, data) {
  const sent = run.journal.sent[id];
  run.sentAt ??= [];
  const n = (run.sentAt[id] ??= 0);
  run.sentAt[id]++;
  if (n >= sent.length) {
    sent.push(data);
    return true;
  }
  const before = sent[n];
  if (before.length !== data.length || before.some((byte, i) => byte !== data[i])) {
    throw new Stop("repeat", "The request did not repeat itself.");
  }
  return false;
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
  return { name, entry: exports.get_module() };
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
  static async start(options) {
    const php = new Php();
    php.options = options;
    php.limits = { ...LIMITS, ...options.limits };
    php.module = await compile(options.module);
    php.waiting = options.waiting ?? (typeof WebAssembly.Suspending === "function" ? "jspi" : options.block ? "block" : "again");
    if (php.waiting === "block") php.options = { ...options, ...blockingHost(options.block) };
    php.mounts = (options.mounts ?? []).map(({ at, pak }) => ({ at, ...readPak(pak) }));
    php.paks = php.mounts.map((mount) => mount.data);
    php.fetched = new Map();
    php.sides = [];
    php.startLog = [];
    php.free = [];
    php.queue = [];
    php.count = 0;
    php.stopped = false;
    php.prepare();
    return php;
  }

  /** Starts PHP, mounts the site, compiles what options.compile names, and keeps the copy that every request starts from. */
  prepare() {
    const { options, limits } = this;
    const m = new Machine(this, this.module, this.sides);
    const fail = (what) => {
      throw new Error(`PHP did not start (${what}). ${this.startLog.join("")}`.trim());
    };
    m.run = null;
    for (const side of m.sides) if (m.e.azl_extension(side.entry)) fail(side.name);
    const ini = { ...INI, ...options.ini };
    const text = Object.entries(ini).map(([key, value]) => `${key}=${/^[\w.]*$/.test(String(value)) ? value : `"${String(value).replace(/"/g, "'")}"`}\n`).join("");
    if (m.e.azl_start(...m.put(text))) fail("start");
    m.e.azl_writable_limit(limits.writableBytes);
    for (const path of options.writable ?? ["/tmp"]) if (m.e.azl_writable(...m.put(path))) fail(path);
    this.mounts.forEach(({ at, list }, pak) => {
      if (m.e.azl_mount(...m.put(at), pak, ...m.put(list)) < 0) fail(`the archive at ${at}`);
    });
    this.compiled = 0;
    if (options.compile?.length) this.compiled = m.e.azl_compile(...m.put(options.compile.join("\n")));
    this.copy = m.copy();
    this.free = [m];
    this.count = 1;
    this.ready = true;
  }

  /** Runs one request. Never throws for what PHP does: a crash, a limit or a stop is an answer with status 500 and `stopped`. */
  async run(request) {
    if (this.stopped) throw new Error("PHP was stopped.");
    const machine = await this.machine();
    try {
      return await this.runOn(machine, request);
    } finally {
      this.give(machine);
    }
  }

  machine() {
    if (this.free.length) return this.free.pop();
    if (this.count < (this.options.instances ?? 1)) {
      this.count++;
      const m = new Machine(this, this.module, this.sides);
      m.used = true;
      m.copyOf = null;
      return m;
    }
    return new Promise((done) => this.queue.push(done));
  }
  give(machine) {
    machine.run = null;
    if (this.stopped) return;
    const next = this.queue.shift();
    if (next) next(machine);
    else this.free.push(machine);
  }

  async runOn(machine, request) {
    const block = variables(request);
    const body = bytesOf(request.body);
    const journal = new Journal();
    let runs = 0;
    let stopped = null;
    let exit = 255;
    let run;
    try {
      for (;;) {
        runs++;
        if (machine.used || machine.copyOf !== this.copy) machine.restore(this.copy);
        machine.used = true;
        machine.copyOf = this.copy;
        run = new Run(this, journal);
        machine.run = run;
        try {
          for (const [path, data] of Object.entries(request.files ?? {})) {
            if (machine.e.azl_put(...machine.put(path), ...machine.put(data))) throw new Stop("files", `${path} cannot be written.`);
          }
          exit = await machine.call(...machine.put(block), ...machine.put(body), request.keepFiles ? 1 : 0);
          break;
        } catch (error) {
          if (error instanceof Again) {
            if (runs >= this.limits.runs) throw new Stop("runs", "The request waited too often.");
            await error.until;
            continue;
          }
          if (error instanceof Stop && error.code === "extension") {
            await this.addExtension(error.message);
            journal.close();
            journal.told = [];
            journal.sent = [];
            if (machine.sides.length !== this.sides.length) Object.assign(machine, { replaced: true });
            machine = this.replace(machine);
            continue;
          }
          throw error;
        }
      }
    } catch (error) {
      stopped = { code: error instanceof Stop ? error.code : "crash", message: String(error?.message ?? error) };
    } finally {
      journal.close();
      machine.run = null;
    }
    if (stopped) {
      return { status: 500, headers: [["Content-Type", "text/plain; charset=utf-8"]], body: new Uint8Array(0), log: run?.log.join("") ?? "", exit: 255, runs, files: new Map(), stopped };
    }
    return { status: run.status || 200, headers: run.headers, body: join(run.body), log: run.log.join(""), exit, runs, files: run.files, stopped: null };
  }

  /** The content of a file that the archive only names: the number of its pak. The answer is kept, so it is asked for once. */
  fetchFile(path, limits) {
    const known = this.fetched.get(path);
    if (known !== undefined) return known;
    const { file } = this.options;
    if (!file) return -1;
    const loading = within(Promise.resolve().then(() => file(path)), limits.waitSeconds * 1000).then(
      (data) => {
        if (data === "late" || data == null) return -1;
        const pak = this.paks.push(bytesOf(data)) - 1;
        this.fetched.set(path, pak);
        return pak;
      },
      () => -1,
    );
    return loading;
  }

  stop() {
    this.stopped = true;
    this.free = [];
    this.copy = null;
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
