// Opens the link and its files, away from the page so that the page stays quick. The key of the link is only here and in
// link_page.wasm: no request holds it. What is fetched are sealed bytes: from the address that the link of a bucket names, or
// from the storage behind the host of this page.
"use strict";

const LIST_MAX = 16 * 1024 * 1024;

// What link_page.wasm answers (src/abi.rs).
const WHOLE = 0;
const FETCH = 1;
const BYTES = 2;
const ASK = 3;
const WORK = 4;
const DEVICE = 5;
const SHOW = 6;
const OLD_CREDENTIAL = 7;
const STOPPED = 8;
const NO_LINK = -1;
const NO_KEY = -2;
const NO_MEMORY = -5;
const NEWER = -8;
const OTHER_STORAGE = -9;
/** What the person did, and what the page does by itself. */
const DO = { open: 1, agree: 2, password: 3, again: 4, work: 5, device: 6, goOn: 7, take: 8 };

/** Where the host of this page passes questions on to a server of the storage. One socket is one connection. Every message is a number
 * of 4 bytes and a whole question, and it is answered by one message with the same number and the whole answer. */
const STORAGE = new URL("/_azl/storage", self.location.href.replace(/^http/, "ws"));
const PROTOCOL = "azlin1";
/** A connection opens in this time, or there is none. */
const OPENS_IN = 15_000;
/** The longest answer has 4 MB: this is a minute and a half with 400 kbit/s. */
const ANSWERS_IN = 90_000;
/** The storage lets a visitor read for a quarter of an hour. Before that is over, he asks for the next one. */
const GO_ON_AFTER = 10 * 60_000;

/** What went wrong, in a word that the page has a sentence for. */
class Bad extends Error {
  constructor(word) {
    super(word);
    this.word = word;
  }
}

const program = fetch(new URL("link_page.wasm", self.location.href))
  .then((reply) => {
    if (!reply.ok) throw new Bad("offline");
    return reply.arrayBuffer();
  })
  .then((bytes) => WebAssembly.compile(bytes));
const begin = () => program.then((code) => WebAssembly.instantiate(code, {})).then((instance) => instance.exports);

let module = begin();
/** What the module was asked, to ask a new one the same. */
let asked = {};
/** A link to a bucket, and its list. */
let link = 0;
let address = "";
let sealed = null;
let list = 0;
/** The visitor of a link of a storage, what there is to show of him, and what the page has of it: its numbers of files belong to that. */
let guest = 0;
let shown = "";
let given = "";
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

/** Runs `call` with a block for six numbers, and answers what it answers with the block. */
function ask(az, call) {
  // 8 bytes more: the numbers begin at a multiple of 8.
  const at = az.az_alloc(56);
  try {
    const out = at + ((8 - (at % 8)) % 8);
    const said = call(out);
    const numbers = [...new BigUint64Array(az.memory.buffer, out, 6)].map(Number);
    return { said, numbers };
  } finally {
    az.az_free(at, 56);
  }
}

const copy = (az, at, length) => new Uint8Array(az.memory.buffer, at, length).slice();
const text = (az, at, length) => new TextDecoder().decode(new Uint8Array(az.memory.buffer, at, length));
const pause = (ms) => new Promise((done) => setTimeout(done, ms));

// ---- a bucket ----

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
    if (!again) throw new Bad("gone");
    if (turn === 2) throw new Bad(reply || self.navigator.onLine === false ? "offline" : "gone");
    await pause(400 * 4 ** turn);
  }
}

/** Fetches a part of a sealed object that has at most `object` bytes, or a whole list. No answer is read further than it can be long. */
function get(url, from, length, object) {
  const headers = length === undefined ? {} : { Range: `bytes=${from}-${from + length - 1}` };
  return request(url, { headers }, async (reply) => {
    const whole = reply.status !== 206;
    const bytes = await read(reply, length === undefined ? LIST_MAX : whole ? object : length);
    if (!bytes) throw new Bad(length === undefined ? "gone" : "damaged");
    return { whole, bytes };
  });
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

// ---- a storage ----

/** What a question gets when its connection broke. */
const NOTHING = new Uint8Array();

/** One connection to a server of the storage. */
class Line {
  constructor() {
    this.over = false;
    this.count = 0;
    /** Who waits for the answer with which number. */
    this.waiting = new Map();
    this.socket = new WebSocket(STORAGE, PROTOCOL);
    this.socket.binaryType = "arraybuffer";
    this.opened = new Promise((done) => {
      const late = setTimeout(() => this.end(), OPENS_IN);
      this.socket.onopen = () => {
        clearTimeout(late);
        reached = true;
        done(true);
      };
      this.socket.onclose = () => {
        clearTimeout(late);
        this.end();
        done(false);
      };
    });
    this.socket.onmessage = ({ data }) => {
      const number = data instanceof ArrayBuffer && data.byteLength >= 4 ? new DataView(data).getUint32(0) : 0;
      const waits = this.waiting.get(number);
      // An answer to no question: whatever this is, it is no storage.
      if (!waits) this.end();
      else waits(new Uint8Array(data, 4));
    };
  }

  /** Sends a whole question, and gives the whole answer or [`NOTHING`]. */
  ask(question) {
    if (this.over) return Promise.resolve(NOTHING);
    this.count += 1;
    const number = this.count;
    const message = new Uint8Array(4 + question.length);
    new DataView(message.buffer).setUint32(0, number);
    message.set(question, 4);
    return new Promise((done) => {
      const late = setTimeout(() => this.end(), ANSWERS_IN);
      this.waiting.set(number, (answer) => {
        clearTimeout(late);
        this.waiting.delete(number);
        done(answer);
      });
      this.socket.send(message);
    });
  }

  end() {
    if (this.over) return;
    this.over = true;
    this.socket.close();
    for (const waits of [...this.waiting.values()]) waits(NOTHING);
  }
}

/** The connections by the number that the module gives them. 0 is the one of somebody without a name. */
const lines = new Map();
/** Whether one has ever opened. When none does, this host has no way to a storage. */
let reached = false;

/** Asks a question over the connection `number`, and opens it when it is not there. */
async function talk(number, question) {
  let line = lines.get(number);
  if (!line || line.over) {
    line = new Line();
    line.refused = greet(line, number);
    lines.set(number, line);
    // The credential before this one runs out in some minutes. A part that is on its way still comes.
    for (const [old, one] of lines) {
      if (old !== 0 && old < number && !one.waiting.size) {
        one.end();
        lines.delete(old);
      }
    }
  }
  return (await line.refused) ?? line.ask(question);
}

/** The first question on a connection. Answers `null` when the storage lets us in, and else what the question that waits gets. */
async function greet(line, number) {
  const az = await module;
  const { said, numbers } = ask(az, (out) => az.az_hello(guest, number, out));
  const hello = said === 0 ? copy(az, numbers[0], numbers[1]) : NOTHING;
  if (!hello.length || !(await line.opened)) {
    line.end();
    return NOTHING;
  }
  const answer = await line.ask(hello);
  if (lend(az, answer, (at, length) => az.az_welcome(at, length)) === 1) return null;
  line.end();
  return answer;
}

let queue = Promise.resolve();
/** What changes the visit happens one after the other: the person presses a button while the page asks for the next quarter of an hour. */
function inTurn(work) {
  queue = queue.then(work, work);
  return queue;
}

let clock = 0;

/** Goes on with the visit until there is something to show, and answers that. */
async function forward() {
  const az = await module;
  for (;;) {
    const { said, numbers } = ask(az, (out) => az.az_next(guest, out));
    if (said === ASK) {
      const answer = await talk(numbers[2], copy(az, numbers[0], numbers[1]));
      if (az !== (await module)) throw new Bad("stopped");
      lend(az, answer, (at, length) => az.az_heard(guest, at, length));
    } else if (said === WORK) {
      await work(az);
    } else if (said === DEVICE) {
      return { show: "device" };
    } else if (said === SHOW) {
      shown = text(az, numbers[0], numbers[1]);
      const now = JSON.parse(shown);
      clearTimeout(clock);
      if (now.show === "files") {
        // Whatever follows goes over the connection of the credential.
        lines.get(0)?.end();
        clock = setTimeout(goOn, GO_ON_AFTER);
      }
      // No connection ever opened, and the network is there: this host has no way to a storage. The app has one.
      if (now.why === "offline" && !reached && self.navigator.onLine !== false) return { ...now, why: "app" };
      return now;
    } else {
      throw new Bad("odd");
    }
  }
}

/** Works out the password. The module stops when the browser gives it no memory for that: a new one stands before the link again, and
 * the person can close other pages and type it once more. */
async function work(az) {
  try {
    az.az_do(guest, DO.work, 0, 0);
  } catch {
    module = begin();
    readings.clear();
    await visitor(asked.visit);
    await forward();
    throw new Bad("memory");
  }
}

/** Does something, and goes on. */
async function act(what, data) {
  const az = await module;
  lend(az, data, (at, length) => az.az_do(guest, DO[what], at, length));
  return forward();
}

/** Hands `now` to the page. From here on a file is read from this list. */
async function give(now) {
  given = shown;
  if (now.show === "files") (await module).az_do(guest, DO.take, 0, 0);
  return now;
}

/** The visit went on without the page. It hears of that only when something is new, a file in a live folder or the end of the link, and asks
 * for it when it has saved what it is saving. */
async function settle(now) {
  if (shown === given) await give(now);
  else self.postMessage({ news: true });
  return now;
}

/** Asks for the next quarter of an hour. */
function goOn() {
  // When it fails, the next part of a file says so.
  inTurn(async () => settle(await act("goOn", NOTHING))).catch(() => {});
}

/** A part of a file that lies in the storage. */
async function part(az, one, numbers, turn) {
  const answer = await talk(numbers[2], copy(az, numbers[0], numbers[1]));
  // It was closed while the answer was on its way.
  if (!readings.has(one.reading)) throw new Bad("stopped");
  const came = lend(az, answer, (at, length) => ask(az, (out) => az.az_came(one.at, guest, at, length, out)));
  if (came.said === 0) return 0;
  if (came.said === OLD_CREDENTIAL) {
    // The computer slept, for example. The link is opened once more, without the person.
    const now = await inTurn(async () => settle(await forward()));
    if (now.show === "files") return turn;
    throw new Bad("stopped");
  }
  if (came.said !== STOPPED) throw new Bad("damaged");
  const { why, wait } = JSON.parse(text(az, came.numbers[0], came.numbers[1]));
  if ((why !== "offline" && why !== "busy") || turn === 2) throw new Bad(why);
  await pause(wait ? Math.min(wait * 1000, 30_000) : 400 * 4 ** turn);
  return turn + 1;
}

// ---- what the page asks ----

/** A module that stopped in the middle of a file is not used any more. A new one opens the same link, and the other files can be
 * read. */
async function again() {
  module = begin();
  readings.clear();
  const { visit, fragment, password, device } = asked;
  if (visit) await inTurn(async () => settle(await visitAgain(visit, password, device)));
  else if (list) {
    // Reading the link forgets the password.
    await calls.link({ fragment });
    await calls.open({ password });
  }
}

/** The person pressed the button before and typed the password: he does neither again. */
async function visitAgain(visit, password, device) {
  await visitor(visit);
  let now = await forward();
  for (const [show, what, data] of [
    ["front", "open", NOTHING],
    ["password", "password", password],
    ["named", "agree", NOTHING],
    ["device", "device", device],
  ]) {
    if (now.show === show && data) now = await act(what, data);
  }
  return now;
}

/** A new visitor stands before the link `visit`. The connections of the one before end: the numbers count from the beginning. */
async function visitor(visit) {
  for (const line of lines.values()) line.end();
  lines.clear();
  const az = await module;
  const { said, numbers } = lend(az, new TextEncoder().encode(visit), (at, length) => ask(az, (out) => az.az_visit(at, length, out)));
  if (said === NO_LINK || said === NO_KEY) throw new Bad("incomplete");
  if (said === OTHER_STORAGE) throw new Bad("app");
  if (said < 0) throw new Bad("incomplete");
  guest = numbers[0];
}

const calls = {
  /** Begins with the link of a storage, the whole address of the page. Answers what is shown in front of it. */
  async visit({ visit }) {
    asked = { visit };
    await visitor(visit);
    return inTurn(async () => give(await forward()));
  },

  /** What there is to show now, after the page heard that there is something new. */
  fresh: () => inTurn(() => give(JSON.parse(shown))),

  /** The person did something: a word of `DO`. The password, and the number of this browser for the link, are in `data`. */
  async act({ what, data }) {
    const bytes = typeof data === "string" ? new TextEncoder().encode(data) : (data ?? NOTHING);
    if (what === "password") asked.password = bytes;
    if (what === "device") asked.device = bytes;
    return inTurn(async () => {
      // The field for the password stands beside the button already.
      if (what === "password" && JSON.parse(shown).show === "front") {
        const az = await module;
        az.az_do(guest, DO.open, 0, 0);
      }
      return give(await act(what, bytes));
    });
  },

  /** Reads the link of a bucket, the part of the address behind the `#`. Answers whether it needs a password. */
  async link({ fragment }) {
    const az = await module;
    const { said, numbers } = lend(az, new TextEncoder().encode(fragment), (at, length) => ask(az, (out) => az.az_link(at, length, out)));
    if (said === NO_LINK || said === NO_KEY) throw new Bad("incomplete");
    if (said < 0) throw new Bad("gone");
    asked = { fragment, password: "" };
    link = numbers[0];
    address = text(az, numbers[1], numbers[2]);
    return { password: said === 1 };
  },

  /** Fetches the list of a bucket and opens it. Answers the names and sizes of the files. */
  async open({ password }) {
    const az = await module;
    sealed ??= (await get(address)).bytes;
    const typed = new TextEncoder().encode(password || "");
    const { said, numbers } = lend(az, sealed, (listAt, listLength) =>
      lend(az, typed, (at, length) => ask(az, (out) => az.az_open(link, at, typed.length ? length : 0, listAt, listLength, out))),
    );
    if (said === NO_MEMORY) throw new Bad("memory");
    if (said === NEWER) throw new Bad("newer");
    if (said !== 0) throw new Bad(typed.length ? "password" : "gone");
    list = numbers[0];
    asked.password = password || "";
    return JSON.parse(text(az, numbers[1], numbers[2]));
  },

  /** Begins to read a file. */
  async read({ file }) {
    const az = await module;
    const { said, numbers } = ask(az, (out) => (guest ? az.az_visit_read(guest, file, out) : az.az_read(list, file, out)));
    if (said !== 0) throw new Bad("damaged");
    count += 1;
    readings.set(count, { reading: count, at: numbers[0], sum: 0 });
    return { reading: count };
  },

  /** The next bytes of a file, or its end with the sum that a zip file keeps. */
  async next({ reading }) {
    const az = await module;
    let turn = 0;
    for (;;) {
      const one = readings.get(reading);
      if (!one) throw new Bad("stopped");
      const { said, numbers } = ask(az, (out) => az.az_step(one.at, guest, out));
      if (said === FETCH) {
        const [from, length, object, urlAt, urlLength] = numbers;
        const { whole, bytes } = await get(text(az, urlAt, urlLength), from, length, object);
        // It was closed while the bytes were on their way.
        if (!readings.has(reading)) throw new Bad("stopped");
        if (!bytes.length) throw new Bad("damaged");
        const at = az.az_alloc(bytes.length);
        new Uint8Array(az.memory.buffer, at, bytes.length).set(bytes);
        az.az_feed(one.at, whole ? 0 : from, at, bytes.length);
      } else if (said === ASK) {
        turn = await part(az, one, numbers, turn);
      } else if (said === BYTES) {
        one.sum = az.az_crc32(one.sum, numbers[0], numbers[1]) >>> 0;
        return { bytes: copy(az, numbers[0], numbers[1]).buffer };
      } else if (said === WHOLE) {
        const { sum } = one;
        await calls.close({ reading });
        return { sum };
      } else {
        await calls.close({ reading });
        throw new Bad(said === NEWER ? "unread" : "damaged");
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
