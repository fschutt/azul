import { test } from "node:test";
import assert from "node:assert/strict";

import { isProduct, normalizeEmail, parseOrigins, parseProducts, visitorKey } from "../validate.js";

test("normalizeEmail keeps what is valid", () => {
  const cases = {
    "ada@example.com": "ada@example.com",
    " ADA@Example.COM ": "ada@example.com",
    "first.last+tag@sub.example.co.uk": "first.last+tag@sub.example.co.uk",
    "o'brien@example.com": "o'brien@example.com",
    "a_b-c@example-site.org": "a_b-c@example-site.org",
    "ada@bücher.example": "ada@xn--bcher-kva.example",
    "ada@xn--bcher-kva.example": "ada@xn--bcher-kva.example",
  };
  for (const [input, expected] of Object.entries(cases)) assert.equal(normalizeEmail(input), expected, input);
});

test("normalizeEmail refuses the length limits", () => {
  assert.equal(normalizeEmail(`${"a".repeat(64)}@example.com`), `${"a".repeat(64)}@example.com`);
  assert.equal(normalizeEmail(`${"a".repeat(65)}@example.com`), null);
  const long = `a@${"b".repeat(63)}.${"c".repeat(63)}.${"d".repeat(63)}.${"e".repeat(61)}`;
  assert.ok(long.length > 254);
  assert.equal(normalizeEmail(long), null);
});

test("visitorKey", () => {
  assert.equal(visitorKey(""), "unknown");
  assert.equal(visitorKey(null), "unknown");
  assert.equal(visitorKey("203.0.113.9"), "203.0.113.9");
  assert.equal(visitorKey("2001:DB8:1:2:3:4:5:6"), "2001:db8:1:2::/64");
  assert.equal(visitorKey("2001:db8::1"), "2001:db8:0:0::/64");
  assert.equal(visitorKey("::1"), "0:0:0:0::/64");
  assert.equal(visitorKey("2001:db8:1:2::"), "2001:db8:1:2::/64");
  assert.equal(visitorKey("::ffff:203.0.113.9"), "::ffff:203.0.113.9");
  assert.equal(visitorKey("1::2::3"), "1::2::3");
});

test("the product and origin lists", () => {
  const products = parseProducts("ui, workspace,Bad Slug,,storage-server,x'y");
  assert.deepEqual([...products], ["ui", "workspace", "storage-server"]);
  assert.ok(isProduct("blog", new Set()));
  assert.ok(isProduct("ui", products));
  assert.ok(!isProduct("wasm-ci", products));
  assert.ok(!isProduct(undefined, products));
  assert.deepEqual([...parseOrigins("https://azul.rs , http://localhost:8792,,")], ["https://azul.rs", "http://localhost:8792"]);
  assert.deepEqual([...parseOrigins(undefined)], []);
});
