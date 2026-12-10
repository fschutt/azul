// The suite 5 sealing of the Worker: azd5.js and the WebAssembly module built from
// examples/azlin-drop-wasm. The module must be built first (`sh build-wasm.sh`); a missing one
// fails these tests, it does not skip them. The known-answer vector is the Rust crate's own
// (examples/azlin-drop/vectors/suite5.kat): the module has to give its bytes.

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

import { bytesToHex, plaintextOf } from "../src/azd1.js";
import { dropContext, parseDropRecord, plaintextParts, sealDrop5, sealWith } from "../src/azd5.js";
import { deliver, handler } from "../src/worker.js";

const encoder = new TextEncoder();
const WASM_PATH = process.env.AZLIN_DROP_WASM ?? new URL("../src/azlin_drop.wasm", import.meta.url);
const KAT_PATH = new URL("../../azlin-drop/vectors/suite5.kat", import.meta.url);

function loadModule() {
  let bytes;
  try {
    bytes = readFileSync(WASM_PATH);
  } catch {
    throw new Error("the suite 5 module is not built: run `sh build-wasm.sh` in this folder first");
  }
  return new WebAssembly.Module(bytes);
}

const wasm = loadModule();

function kat() {
  const fields = new Map();
  for (const line of readFileSync(KAT_PATH, "utf8").split("\n")) {
    const at = line.indexOf("=");
    if (at > 0 && !line.startsWith("#")) {
      fields.set(line.slice(0, at), line.slice(at + 1));
    }
  }
  return fields;
}

const fromHex = (hex) => Uint8Array.from(Buffer.from(hex, "hex"));
const VECTOR = kat();
const RECORD_TEXT = JSON.stringify({
  suite: 5,
  key_id: VECTOR.get("key_id"),
  public: Buffer.from(VECTOR.get("public"), "hex").toString("base64"),
});
const RECORD = parseDropRecord(RECORD_TEXT);
const RAW = encoder.encode("From: a@example.com\r\nSubject: hi\r\n\r\nhello\r\n");

test("the module imports nothing and exports what the Worker calls", () => {
  assert.deepEqual(WebAssembly.Module.imports(wasm), []);
  const names = WebAssembly.Module.exports(wasm).map((e) => e.name);
  for (const name of ["memory", "az_alloc", "az_free", "az_seal", "az_entropy_len", "az_overhead"]) {
    assert.ok(names.includes(name), `${name} is exported`);
  }
});

test("the three draws of the Rust vector make the Rust vector's sealed file", async () => {
  const random = Uint8Array.from([
    ...fromHex(VECTOR.get("eph")),
    ...fromHex(VECTOR.get("kem")),
    ...fromHex(VECTOR.get("nonce")),
  ]);
  const sealed = await sealWith(wasm, {
    record: RECORD,
    context: encoder.encode(VECTOR.get("ctx")),
    parts: [fromHex(VECTOR.get("plaintext"))],
    random,
  });
  assert.equal(bytesToHex(sealed), VECTOR.get("sealed"));
});

test("the plaintext of a drop is AZD1's text, and its context is the drop's name", () => {
  const parts = plaintextParts(1791619200, "Spam", RAW);
  assert.deepEqual(Buffer.concat(parts), Buffer.from(plaintextOf(1791619200, "Spam", RAW)));
  const name = "00112233445566778899aabbccddeeff";
  assert.equal(new TextDecoder().decode(dropContext(`.azlin/drop/${name}`)), `drop:${name}`);
  for (const bad of [name, `.azlin/drop/${name.toUpperCase()}`, `.azlin/drop/${name}/x`, ".azlin/drop/", "mail/Inbox/x"]) {
    assert.throws(() => dropContext(bad), /32 lowercase hex digits/);
  }
  assert.throws(() => plaintextParts(-1, "Inbox", RAW), /whole seconds/);
  assert.throws(() => plaintextParts(1, "Trash", RAW), /folder must be/);
});

test("a drop is the header of the key, the three key halves and the message, and no two are alike", async () => {
  const objectKey = `.azlin/drop/${"ab".repeat(16)}`;
  const args = { wasm, record: RECORD, objectKey, received: 1791619200, folder: "Inbox", raw: RAW };
  const first = await sealDrop5(args);
  const second = await sealDrop5(args);
  assert.equal(first.length, plaintextOf(1791619200, "Inbox", RAW).length + 24 + 32 + 1568 + 24 + 4 + 16);
  assert.equal(bytesToHex(first.slice(0, 7)), "415a5801010005");
  assert.equal(bytesToHex(first.slice(7, 23)), VECTOR.get("key_id"));
  assert.equal(first[23], 0);
  assert.notEqual(bytesToHex(first), bytesToHex(second), "fresh random bytes for each message");
  assert.notEqual(bytesToHex(first.slice(24, 56)), bytesToHex(second.slice(24, 56)));
  assert.ok(!Buffer.from(first).includes("hello"), "the message is not in the file");
  assert.ok(!Buffer.from(first).includes("a@example.com"));
});

test("the module refuses what it cannot seal with its own words", async () => {
  const base = { record: RECORD, context: encoder.encode("drop:x"), parts: [RAW] };
  const refused = (change, why) => assert.rejects(sealWith(wasm, { ...base, ...change }), why);
  await refused({ record: encoder.encode("not json") }, /not what azdrive writes into drop.json/);
  await refused(
    { record: encoder.encode(JSON.stringify({ suite: 5, key_id: "00".repeat(16), public: "AAAA" })) },
    /not valid/,
  );
  await refused(
    { record: encoder.encode(RECORD_TEXT.replace(VECTOR.get("key_id"), "00".repeat(16))) },
    /not what azdrive writes into drop.json/,
  );
  await refused({ random: new Uint8Array(87) }, /draws 88 random bytes/);
  await assert.rejects(sealWith({}, base), /the suite 5 module is missing/);
});

test("a message of megabytes is sealed whole", async () => {
  const big = new Uint8Array(6 * 1024 * 1024).fill(0x61);
  const sealed = await sealDrop5({
    wasm,
    record: RECORD,
    objectKey: `.azlin/drop/${"cd".repeat(16)}`,
    received: 1,
    folder: "Inbox",
    raw: big,
  });
  assert.equal(sealed.length, plaintextOf(1, "Inbox", big).length + 24 + 32 + 1568 + 24 + 4 + 16);
});

test("a hybrid drive's mail goes to the bucket as one sealed drop under a random name", async () => {
  const puts = [];
  const fetchImpl = async (url, init) => {
    puts.push({ url, body: init.body, contentType: init.headers["content-type"] });
    return new Response(null, { status: 200 });
  };
  const env = {
    S3_ENDPOINT: "https://s3.example.test",
    S3_BUCKET: "drive-bucket",
    S3_ACCESS_KEY_ID: "AKIDTEST",
    S3_SECRET_ACCESS_KEY: "secret",
    AZLIN_DROP_PUBLIC_KEY: RECORD_TEXT,
  };
  const result = await deliver({
    raw: RAW,
    headers: new Headers({ "X-Spam-Flag": "YES" }),
    env,
    dropWasm: wasm,
    now: Date.UTC(2026, 9, 10, 8, 0, 0),
    fetchImpl,
  });
  assert.equal(result.encrypted, true);
  assert.equal(result.folder, "Spam");
  assert.match(result.key, /^\.azlin\/drop\/[0-9a-f]{32}$/);
  assert.equal(puts.length, 1);
  assert.equal(puts[0].contentType, "application/octet-stream");
  assert.equal(puts[0].url, `https://s3.example.test/drive-bucket/${result.key}`);
  assert.equal(bytesToHex(puts[0].body.slice(0, 7)), "415a5801010005");
  assert.equal(bytesToHex(puts[0].body.slice(7, 23)), VECTOR.get("key_id"));
});

test("the email handler seals with the module it is given", async () => {
  const originalFetch = globalThis.fetch;
  const puts = [];
  globalThis.fetch = async (url, init) => {
    puts.push({ url, body: init.body });
    return new Response(null, { status: 200 });
  };
  try {
    const message = {
      rawSize: RAW.length,
      raw: new Blob([RAW]).stream(),
      headers: new Headers(),
      setReject: () => assert.fail("not rejected"),
    };
    await handler({ dropWasm: wasm }).email(message, {
      S3_ENDPOINT: "https://s3.example.test",
      S3_BUCKET: "drive-bucket",
      S3_ACCESS_KEY_ID: "AKIDTEST",
      S3_SECRET_ACCESS_KEY: "secret",
      AZLIN_DROP_PUBLIC_KEY: RECORD_TEXT,
    });
  } finally {
    globalThis.fetch = originalFetch;
  }
  assert.equal(puts.length, 1);
  assert.match(puts[0].url, /\/drive-bucket\/\.azlin\/drop\/[0-9a-f]{32}$/);
  assert.equal(bytesToHex(puts[0].body.slice(0, 7)), "415a5801010005");
});
