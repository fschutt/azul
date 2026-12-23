// Opens the link and its files, away from the page so that the page stays quick. The key of the link is only here and in
// link_page.wasm: no request holds it. What is fetched are sealed bytes from the address that the link names.
"use strict";

const LIST_MAX = 16 * 1024 * 1024;
/** How many addresses the server of a link is asked for at once. */
const AT_ONCE = 500;
const NEEDS = 1;
const BYTES = 2;
const NO_KEY = -2;
const NO_LINK = -1;
const NO_MEMORY = -5;

/** What went wrong, in a word that the page has a sentence for. */
class Bad extends Error {
  constructor(word) {
    super(word);
    this.word = word;
  }
}

/** The storage takes the signed address no more. */
class Over extends Bad {}

const program = fetch(new URL("link_page.wasm", self.location.href))
  .then((reply) => {
    if (!reply.ok) throw new Bad("offline");
    return reply.arrayBuffer();
  })
  .then((bytes) => WebAssembly.compile(bytes));
const begin = () => program.then((code) => WebAssembly.instantiate(code, {})).then((instance) => instance.exports);

let module = begin();
/** What the module was asked, to ask a new one the same. */
let asked = { fragment: "", password: "" };
let link = 0;
let address = "";
/** Whether `address` is a server that says where the list and the files are. */
let served = false;
/** What it said: for each file its address, and until when (of `performance.now()`) it is used. */
const signed = new Map();
let sealed = null;
let list = 0;
let urls = [];
const readings = new Map();
let count = 0;

/** Runs `call` with a buffer that holds `bytes`. */
function lend(az, bytes, call) {
  const at = az.az_alloc(bytes.length);
  new Uint8Array(az.memory.buffer, at, bytes.length).set(bytes);
  try {
    return call(at, bytes.length);
  } finally {
    az.az_free(at, bytes.length);
  }
}

/** Runs `call` with a block for four numbers, and answers what it answers with the block. */
function ask(az, call) {
  // 8 bytes more: the numbers begin at a multiple of 8.
  const at = az.az_alloc(40);
  try {
    const out = at + ((8 - (at % 8)) % 8);
    const said = call(out);
    const numbers = [...new BigUint64Array(az.memory.buffer, out, 4)].map(Number);
    return { said, numbers };
  } finally {
    az.az_free(at, 40);
  }
}

const text = (az, at, length) => new TextDecoder().decode(new Uint8Array(az.memory.buffer, at, length));
const pause = (ms) => new Promise((done) => setTimeout(done, ms));

/** Only a secure address. On this computer, for a look, the page itself has none, and then neither does the other end. */
function allowed(url) {
  let parsed;
  try {
    parsed = new URL(url);
  } catch {
    throw new Bad("gone");
  }
  if (parsed.protocol !== "https:" && !(parsed.protocol === "http:" && self.location.protocol === "http:")) throw new Bad("gone");
  return parsed.href;
}

/** Asks `url`, and answers what `take` makes of a good answer. A server that is busy, or no connection, is asked three times. */
async function request(url, more, take) {
  for (let turn = 0; ; turn += 1) {
    let reply;
    try {
      reply = await fetch(allowed(url), { ...more, mode: "cors", credentials: "omit", cache: "no-store", redirect: "error", referrerPolicy: "no-referrer" });
      if (reply.ok) return await take(reply);
    } catch (error) {
      if (error instanceof Bad) throw error;
      reply = null;
    }
    const again = !reply || reply.status === 429 || reply.status >= 500;
    if (reply?.status === 403) throw new Over("gone");
    if (!again) throw new Bad("gone");
    if (turn === 2) throw new Bad(reply || self.navigator.onLine === false ? "offline" : "gone");
    await pause(400 * 4 ** turn);
  }
}

/** Fetches a part of a sealed object that has `object` bytes, or a whole list. No answer is read further than it can be long. */
function get(url, from, length, object) {
  const headers = length === undefined ? {} : { Range: `bytes=${from}-${from + length - 1}` };
  return request(url, { headers }, async (reply) => {
    const whole = reply.status !== 206;
    const bytes = await read(reply, length === undefined ? LIST_MAX : whole ? object : length);
    if (!bytes) throw new Bad(length === undefined ? "gone" : "damaged");
    return { whole, bytes };
  });
}

/** Asks the server of the link: where the list is, or where `objects` are. Sent as plain text, which a browser sends to another
 * host without asking it first. */
function tell(url, objects) {
  return request(url, objects ? { method: "POST", body: JSON.stringify({ objects }) } : {}, async (reply) => {
    const bytes = await read(reply, LIST_MAX);
    try {
      return JSON.parse(new TextDecoder().decode(bytes));
    } catch {
      throw new Bad("gone");
    }
  });
}

/** The address of a file. Where the list has a pass in its place, the server of the link gives one for it, and at once for the
 * files around it: whoever saves a folder needs those behind it next, and whoever looks at them goes either way. */
async function addressOf(file) {
  const passOf = (at) => /^pass:([\w-]+):(.+)$/s.exec(urls[at] ?? "");
  if (!served || !passOf(file)) return urls[file];
  const good = (at) => (signed.get(at)?.until ?? 0) > performance.now();
  if (good(file)) return signed.get(file).url;
  const files = [];
  // So few before it that the file itself is always one of them.
  const first = Math.max(0, Math.min(file - AT_ONCE / 4, urls.length - AT_ONCE));
  for (let at = first; at < urls.length && files.length < AT_ONCE; at += 1) if (passOf(at) && !good(at)) files.push(at);
  const begun = performance.now();
  const { addresses, secs } = await tell(`${address}/objects`, files.map((at) => [passOf(at)[2], passOf(at)[1]]));
  if (!Array.isArray(addresses) || addresses.length !== files.length) throw new Bad("gone");
  // Some seconds less than they work: a request that begins with one must not end behind it.
  files.forEach((at, n) => signed.set(at, { url: addresses[n], until: begun + Math.max(Number(secs) * 1000 - 30_000, 0) }));
  return signed.get(file).url;
}

/** A part of the sealed object of a file. An address can be over before its time here: the clock of a page stands still while the
 * computer sleeps. Then the server is asked once more. */
async function partOf(file, from, length, object) {
  const url = await addressOf(file);
  try {
    return await get(url, from, length, object);
  } catch (error) {
    if (!(error instanceof Over) || url === urls[file]) throw error;
    // Another part that failed in the same moment may have asked already.
    if (signed.get(file)?.url === url) signed.clear();
    return get(await addressOf(file), from, length, object);
  }
}

/** The body, or `null` when it is longer than `most` bytes. */
async function read(reply, most) {
  const parts = [];
  let size = 0;
  const reader = reply.body.getReader();
  for (;;) {
    const { done, value } = await reader.read();
    if (done) break;
    size += value.length;
    if (size > most) {
      await reader.cancel();
      return null;
    }
    parts.push(value);
  }
  const bytes = new Uint8Array(size);
  let at = 0;
  for (const part of parts) {
    bytes.set(part, at);
    at += part.length;
  }
  return bytes;
}

/** A module that stopped in the middle of a file is not used any more. A new one opens the same link, and the other files can be
 * read. */
async function again() {
  module = begin();
  readings.clear();
  if (!urls.length) return;
  // Reading the link forgets the password.
  const { fragment, password } = asked;
  await calls.link({ fragment });
  await calls.open({ password });
}

const calls = {
  /** Reads the link. Answers whether it needs a password. */
  async link({ fragment }) {
    const az = await module;
    const { said, numbers } = lend(az, new TextEncoder().encode(fragment), (at, length) => ask(az, (out) => az.az_link(at, length, out)));
    if (said === NO_LINK || said === NO_KEY) throw new Bad("incomplete");
    if (said < 0) throw new Bad("gone");
    asked = { fragment, password: "" };
    link = numbers[0];
    address = text(az, numbers[1], numbers[2]);
    served = numbers[3] === 1;
    return { password: said === 1 };
  },

  /** Fetches the list and opens it. Answers the names and sizes of the files. */
  async open({ password }) {
    const az = await module;
    sealed ??= (await get(served ? (await tell(address)).list : address)).bytes;
    const typed = new TextEncoder().encode(password || "");
    const { said, numbers } = lend(az, sealed, (listAt, listLength) =>
      lend(az, typed, (at, length) => ask(az, (out) => az.az_open(link, at, typed.length ? length : 0, listAt, listLength, out))),
    );
    if (said === NO_MEMORY) throw new Bad("memory");
    if (said !== 0) throw new Bad(typed.length ? "password" : "gone");
    list = numbers[0];
    const { ends, files } = JSON.parse(text(az, numbers[1], numbers[2]));
    asked.password = password || "";
    urls = files.map((file) => file.url);
    return { ends, files: files.map(({ name, size }) => ({ name, size })) };
  },

  /** Begins to read a file. */
  async read({ file }) {
    const az = await module;
    const { said, numbers } = ask(az, (out) => az.az_read(list, file, out));
    if (said !== 0) throw new Bad("damaged");
    count += 1;
    readings.set(count, { at: numbers[0], file, sum: 0 });
    return { reading: count };
  },

  /** The next bytes of a file, or its end with the sum that a zip file keeps. */
  async next({ reading }) {
    const az = await module;
    for (;;) {
      const one = readings.get(reading);
      if (!one) throw new Bad("stopped");
      const { said, numbers } = ask(az, (out) => az.az_step(one.at, out));
      if (said === NEEDS) {
        const [from, length, object] = numbers;
        const { whole, bytes } = await partOf(one.file, from, length, object);
        // It was closed while the bytes were on their way.
        if (!readings.has(reading)) throw new Bad("stopped");
        if (!bytes.length) throw new Bad("damaged");
        const at = az.az_alloc(bytes.length);
        new Uint8Array(az.memory.buffer, at, bytes.length).set(bytes);
        az.az_feed(one.at, whole ? 0 : from, at, bytes.length);
      } else if (said === BYTES) {
        one.sum = az.az_crc32(one.sum, numbers[0], numbers[1]) >>> 0;
        const bytes = new Uint8Array(az.memory.buffer, numbers[0], numbers[1]).slice();
        return { bytes: bytes.buffer };
      } else if (said === 0) {
        const { sum } = one;
        await calls.close({ reading });
        return { sum };
      } else {
        await calls.close({ reading });
        throw new Bad("damaged");
      }
    }
  },

  /** Stops reading a file. */
  async close({ reading }) {
    const az = await module;
    const one = readings.get(reading);
    readings.delete(reading);
    if (one) az.az_drop_file(one.at);
    return {};
  },
};

self.onmessage = async ({ data }) => {
  const { id, call, ...more } = data;
  try {
    const answer = await calls[call](more);
    self.postMessage({ id, answer }, answer.bytes ? [answer.bytes] : []);
  } catch (error) {
    const stopped = error instanceof WebAssembly.RuntimeError;
    if (stopped) await again().catch(() => {});
    self.postMessage({ id, bad: error instanceof Bad ? error.word : stopped ? "damaged" : "old" });
  }
};
