// A drop sealed to the drive's HYBRID drop key: the file azlin-drop writes for suite 5 (X25519 and
// ML-KEM-1024 together, then XChaCha20-Poly1305). Web Crypto has no ML-KEM, so the sealing is
// the Rust code of examples/azlin-drop, built as a WebAssembly module (examples/azlin-drop-wasm,
// `sh build-wasm.sh`). This file loads that module and calls it.
//
//   bytes    0  24  header: "AZX", kind 1, format 1, suite 5 (two bytes), the key id (16), flags 0
//           24  32  the X25519 public key made for this message only
//           56  1568  the ML-KEM-1024 ciphertext
//         1624  24  the XChaCha20 nonce
//         1648   4  the length of the sealed plaintext, big endian
//         1652   *  the ciphertext, then its 16-byte tag
//
//   context    = "drop:" + the 32 hex digits of the drop's name (the last part of its object key)
//   plaintext  = the same as AZD1's: {"v":1,"received":<seconds>,"folder":"Inbox"|"Spam"} "\n" raw message
//   record     = the drive's public key record, the JSON that azdrive writes into drop.json:
//                {"suite":5,"key_id":"<32 hex>","public":"<base64 of the 1600-byte bundle>"}
//
// The module imports nothing. This file draws the random bytes the sealing needs with
// `crypto.getRandomValues` and hands them over, so the module has no random source of its own.
// A new instance is made for each message: the memory of a module only grows, and a Worker that
// kept one would hold the biggest message it ever sealed. The buffers go with the instance.
//
// Opening is the devices' work (azul-storage's `crypto::hybrid_drop`); this file only seals.

import { DROP_PREFIX, FOLDERS } from "./azd1.js";

export const SUITE = 5;
export const HEADER_LEN = 24;

const encoder = new TextEncoder();

// The codes of the module's functions, as azlin-drop-wasm/src/lib.rs names them.
const REFUSALS = new Map([
  [-1, "the drop key record is not what azdrive writes into drop.json"],
  [-2, "the drop key record names a suite this module does not know, or a key that is not valid"],
  [-3, "the message is over the cap of a drop"],
  [-4, "the random bytes the module was given are too few"],
  [-5, "the sealing failed (a key of low order, the post-quantum half, the cipher)"],
  [-6, "the output buffer is too small"],
  [-7, "a length or a pointer the module was given is not usable"],
]);

/**
 * The record of a hybrid drop key (`text` starts with `{`) as the bytes the module reads, after a
 * look at its shape: JSON with `suite` 5, a `key_id` of 32 hex digits and a `public` text. The module checks the rest
 * (the key id is the bundle's, the bundle is a valid key).
 */
export function parseDropRecord(text) {
  let record;
  try {
    record = JSON.parse(text);
  } catch {
    throw new Error("AZLIN_DROP_PUBLIC_KEY is neither 64 hex digits nor a drop key record (JSON)");
  }
  if (record.suite !== SUITE) {
    throw new Error(
      `AZLIN_DROP_PUBLIC_KEY: this Worker seals suite ${SUITE}, the record names ${record.suite ?? "none"}`,
    );
  }
  if (typeof record.key_id !== "string" || !/^[0-9a-fA-F]{32}$/.test(record.key_id)) {
    throw new Error("AZLIN_DROP_PUBLIC_KEY: the record's key_id is not 32 hex digits");
  }
  if (typeof record.public !== "string" || record.public.length === 0) {
    throw new Error("AZLIN_DROP_PUBLIC_KEY: the record has no public key");
  }
  return encoder.encode(JSON.stringify({ suite: record.suite, key_id: record.key_id, public: record.public }));
}

/** The context a drop is sealed under: "drop:" and the name, which is the last 32 hex digits of the object key. */
export function dropContext(objectKey) {
  const name = objectKey.startsWith(DROP_PREFIX) ? objectKey.slice(DROP_PREFIX.length) : "";
  if (!/^[0-9a-f]{32}$/.test(name)) {
    throw new Error("a drop's object key is .azlin/drop/ and 32 lowercase hex digits");
  }
  return encoder.encode(`drop:${name}`);
}

/** The line and the message a drop holds: the same text as AZD1's (one JSON line, a line feed, the message). */
export function plaintextParts(received, folder, raw) {
  if (!Number.isSafeInteger(received) || received < 0) {
    throw new Error("received must be whole seconds since 1970");
  }
  if (!FOLDERS.includes(folder)) {
    throw new Error(`folder must be one of ${FOLDERS.join(", ")}`);
  }
  return [encoder.encode(JSON.stringify({ v: 1, received, folder }) + "\n"), raw];
}

/**
 * Seals `parts` (their bytes one after the other are the plaintext) to `record` under `context`.
 * `wasm` is the compiled module (a WebAssembly.Module). `random` is for the test vector only:
 * left out, the bytes are drawn here, as they must be for real mail.
 *
 * The buffers are never given back (`az_free`): the instance is dropped with this call.
 */
export async function sealWith(wasm, { record, context, parts, random }) {
  if (!(wasm instanceof WebAssembly.Module)) {
    throw new Error("the suite 5 module is missing: build it with build-wasm.sh and deploy again");
  }
  const { exports } = await WebAssembly.instantiate(wasm, {});
  const entropyLen = exports.az_entropy_len();
  const bytes = random ?? crypto.getRandomValues(new Uint8Array(entropyLen));
  if (bytes.length < entropyLen) {
    throw new Error(`the sealing draws ${entropyLen} random bytes`);
  }
  const plaintextLen = parts.reduce((n, part) => n + part.length, 0);
  const outLen = plaintextLen + exports.az_overhead();
  const at = {
    record: exports.az_alloc(record.length),
    context: exports.az_alloc(context.length),
    plaintext: exports.az_alloc(plaintextLen),
    random: exports.az_alloc(bytes.length),
    out: exports.az_alloc(outLen),
  };
  // The memory grows with an allocation and a view of it before that is of no use: take it now.
  const memory = new Uint8Array(exports.memory.buffer);
  memory.set(record, at.record);
  memory.set(context, at.context);
  let next = at.plaintext;
  for (const part of parts) {
    memory.set(part, next);
    next += part.length;
  }
  memory.set(bytes, at.random);
  const written = exports.az_seal(
    at.record,
    record.length,
    at.context,
    context.length,
    at.plaintext,
    plaintextLen,
    at.random,
    bytes.length,
    at.out,
    outLen,
  );
  if (written < 0) {
    throw new Error(REFUSALS.get(written) ?? `the suite 5 module refused (code ${written})`);
  }
  return new Uint8Array(exports.memory.buffer).slice(at.out, at.out + written);
}

/**
 * The bytes of `raw` (the RFC 5322 message) sealed to the hybrid drop key `record` (from
 * `parseDropRecord`), to be stored at `objectKey`. `random` is for the test vector only.
 */
export async function sealDrop5({ wasm, record, objectKey, received, folder, raw, random }) {
  return sealWith(wasm, {
    record,
    context: dropContext(objectKey),
    parts: plaintextParts(received, folder, raw),
    random,
  });
}
