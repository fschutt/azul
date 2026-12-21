import { test } from "node:test";
import assert from "node:assert/strict";
import { createPrivateKey, createPublicKey, generateKeyPairSync, verify } from "node:crypto";
import { readFileSync } from "node:fs";

import worker, { clientKey } from "../worker.js";

const source = (name) => readFileSync(new URL(`../../src/${name}`, import.meta.url), "utf8");
// The throw-away key and the signature of the Rust tests: the Worker must give the same bytes as the program.
const KEY_ONE = [...source("throwaway.rs").split("KEY_ONE")[1].split(");")[0].matchAll(/"([^"]+)"/g)].map((m) => m[1]).join("");
const SIGNED = /VECTOR_SIGNED: &str = "([^"]+)"/.exec(source("rs256_tests.rs"))[1];
const SIGNATURE = /VECTOR_SIGNATURE: &str = "([^"]+)"/.exec(source("rs256_tests.rs"))[1];
const URL_SIGN = "https://workspace.azlin.io/domainconnect/sign";

const open = { limit: async () => ({ success: true }) };
const env = (extra = {}) => ({ SIGNER_KEY_V1: KEY_ONE, LIMITER: open, RELEASE: "r1", ...extra });
const post = (body, { type = "application/json", headers = {} } = {}) =>
  new Request(URL_SIGN, { method: "POST", headers: { "Content-Type": type, ...headers }, body: typeof body === "string" ? body : JSON.stringify(body) });

async function call(request, environment = env()) {
  const answer = await worker.fetch(request, environment);
  const text = await answer.text();
  return { status: answer.status, headers: answer.headers, text, json: text.startsWith("{") ? JSON.parse(text) : null };
}

test("a link of ours is signed with the bytes the program gives", async () => {
  const { status, json, headers } = await call(post({ format: 1, query: SIGNED }));
  assert.equal(status, 200);
  assert.deepEqual(json, { format: 1, signatures: [{ algorithm: "rsa-sha256", key: "_dcpubkeyv1", sig: SIGNATURE }] });
  assert.equal(headers.get("Cache-Control"), "no-store");
});

test("a second key gives a second signature, after the first", async () => {
  const { privateKey, publicKey } = generateKeyPairSync("rsa", { modulusLength: 3072 });
  const next = privateKey.export({ type: "pkcs8", format: "der" }).toString("base64");
  const { json } = await call(post({ format: 1, query: SIGNED }), env({ SIGNER_KEY_V2: `${next}\n` }));
  assert.deepEqual(json.signatures.map((s) => s.key), ["_dcpubkeyv1", "_dcpubkeyv2"]);
  assert.ok(verify("RSA-SHA256", Buffer.from(SIGNED), publicKey, Buffer.from(json.signatures[1].sig, "base64")));
  const health = await call(new Request("https://workspace.azlin.io/healthz"), env({ SIGNER_KEY_V2: next }));
  assert.deepEqual(health.json, {
    ok: true, service: "signer", release: "r1",
    keys: [{ name: "_dcpubkeyv1", algorithm: "rsa-sha256", bits: 2048 }, { name: "_dcpubkeyv2", algorithm: "rsa-sha256", bits: 3072 }],
  });
});

test("a link that is not ours is refused with the reason and without the value", async () => {
  const { status, json, text } = await call(post({ format: 1, query: SIGNED.replace("203.0.113.7", "127.0.0.1") }));
  assert.equal(status, 400);
  assert.deepEqual(json, { error: "refused", reason: "value", parameter: "ip" });
  assert.ok(!text.includes("127.0.0.1"));
});

test("a request of another form gets the answers of the program", async () => {
  const cases = [
    [post("{"), 400, { error: "request" }],
    [post("null"), 400, { error: "request" }],
    [post("[]"), 400, { error: "request" }],
    [post({ query: SIGNED }), 400, { error: "request" }],
    [post({ format: "1", query: SIGNED }), 400, { error: "request" }],
    [post({ format: 1, query: 5 }), 400, { error: "request" }],
    [post({ format: 2, query: SIGNED }), 400, { error: "format", supported: [1] }],
    [post({ format: 1, query: SIGNED }, { type: "text/plain" }), 415, { error: "content-type" }],
    [post({ format: 1, query: SIGNED, pad: "x".repeat(9000) }), 413, { error: "too-large" }],
  ];
  for (const [request, status, body] of cases) {
    const got = await call(request);
    assert.equal(got.status, status, JSON.stringify(body));
    assert.deepEqual(got.json, body);
  }
  const get = await call(new Request(URL_SIGN));
  assert.equal(get.status, 405);
  assert.equal(get.headers.get("Allow"), "POST");
  assert.equal((await call(new Request("https://workspace.azlin.io/domainconnect/signature"))).status, 404);
});

test("a client over the limit waits, and without a limiter nothing is signed", async () => {
  const keys = [];
  const over = { limit: async ({ key }) => (keys.push(key), { success: false }) };
  const { status, json, headers } = await call(post({ format: 1, query: SIGNED }, { headers: { "CF-Connecting-IP": "2001:db8:1:2:3::4" } }), env({ LIMITER: over }));
  assert.equal(status, 429);
  assert.deepEqual(json, { error: "rate-limited", retry_after: 60 });
  assert.equal(headers.get("Retry-After"), "60");
  assert.deepEqual(keys, ["2001:db8:1:2::/64"]);
  assert.equal(clientKey("203.0.113.9"), "203.0.113.9");
  assert.equal((await call(post({ format: 1, query: SIGNED }), env({ LIMITER: undefined }))).status, 429);
});

test("no key, a key that is not one and a key that is too short sign nothing", async () => {
  const short = generateKeyPairSync("rsa", { modulusLength: 1024 }).privateKey.export({ type: "pkcs8", format: "der" }).toString("base64");
  const logged = [];
  const real = console.error;
  console.error = (...args) => logged.push(args.join(" "));
  try {
    for (const SIGNER_KEY_V1 of [undefined, "not base64!", "AAAA", short]) {
      const { status, json } = await call(post({ format: 1, query: SIGNED }), env({ SIGNER_KEY_V1 }));
      assert.equal(status, 500);
      assert.deepEqual(json, { error: "internal" });
    }
    assert.equal((await call(new Request("https://workspace.azlin.io/healthz"), env({ SIGNER_KEY_V1: undefined }))).json.ok, false);
  } finally {
    console.error = real;
  }
  assert.ok(logged.length >= 3 && logged.every((l) => /^signer: \w+$/.test(l)), logged.join("|"));
});

test("the key of the tests is the throw-away one", () => {
  const key = createPrivateKey({ key: Buffer.from(KEY_ONE, "base64"), type: "pkcs8", format: "der" });
  assert.ok(verify("RSA-SHA256", Buffer.from(SIGNED), createPublicKey(key), Buffer.from(SIGNATURE, "base64")));
});
