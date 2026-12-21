import { test } from "node:test";
import assert from "node:assert/strict";
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { createHash } from "node:crypto";
import { join } from "node:path";

import { openWorld } from "./world.mjs";

const sha256 = (b) => createHash("sha256").update(b).digest("hex");
let world;
let folder;
let flags;
const it = (name, body) =>
  test(name, async () => {
    world = await openWorld();
    folder = join(world.root, "list");
    writeFileSync(join(world.root, "key.hex"), "public\n");
    flags = ["--verify", join(world.bin, "azlin_verify"), "--public-key", join(world.root, "key.hex")];
    const sources = { sources: [{ app: "docs", repo: "fschutt/azul", tag: "0.2.0", files: "AzWriter-*" }, { app: "ci", repo: "fschutt/azul", tag: "not-yet", files: "*" }] };
    writeFileSync(join(world.azul, "doc/workers/downloads/sources.json"), JSON.stringify(sources));
    await world.git("commit", "-qam", "sources");
    for (const file of ["AzWriter-linux.tar.gz", "AzWriter-macos.tar.gz", "Other.zip"]) release(file, Buffer.from(`the bytes of ${file}`));
    try {
      await body();
    } finally {
      await world.close();
    }
  });
function release(name, bytes) {
  world.release.set(name, bytes);
  world.assets = [...world.assets.filter(([n]) => n !== name), [name, bytes.length, `sha256:${sha256(bytes)}`, "uploaded"]];
}
async function ok(run) {
  const { code, text } = await run;
  assert.equal(code, 0, text);
  return text;
}
async function no(run, words) {
  const { code, text } = await run;
  assert.equal(code, 1, text);
  assert.match(text, words);
}
const sign = (dir = folder) => writeFileSync(join(dir, "list.json.sig"), `signed ${readFileSync(join(dir, "list.json"), "utf8").length}`);
const puts = () => world.calls.filter((c) => c.name === "npx" && c.args[4] === "put").map((c) => c.args[5].replace("azlin-downloads/", ""));

it("a list is made, signed, uploaded and served, and every file is compared", async () => {
  assert.match(await ok(world.deploy("downloads")), /There is no list of files yet/);
  assert.ok(world.buckets.has("azlin-downloads"));
  assert.match(await ok(world.downloads("make", folder)), /ci: the release fschutt\/azul@not-yet does not exist yet/);
  const list = JSON.parse(readFileSync(join(folder, "list.json"), "utf8"));
  assert.deepEqual(Object.keys(list.files), ["docs/AzWriter-linux.tar.gz", "docs/AzWriter-macos.tar.gz"]);
  assert.ok(!/github|fschutt/i.test(JSON.stringify(list)), "the signed list, which is served, names no other host");
  sign();
  await ok(world.downloads("upload", folder, ...flags));
  const order = puts();
  assert.deepEqual(order.slice(-2), [`list/${list.serial}.json`, "list/current.json"], "the list goes last");
  assert.deepEqual(order.slice(0, -2).sort(), Object.values(list.files).map((f) => `sha256/${f.sha256}`).sort());
  assert.match(await ok(world.downloads("check", ...flags)), /All 2 files have the bytes of the signed list/);
  assert.equal((await world.deploy("downloads", "--check")).code, 0);

  // A second list puts only what is new.
  world.calls.length = 0;
  release("AzWriter-linux.tar.gz", Buffer.from("new bytes"));
  const next = join(world.root, "next");
  await new Promise((r) => setTimeout(r, 1100));
  await ok(world.downloads("make", next));
  sign(next);
  assert.match(await ok(world.downloads("upload", next, ...flags)), /AzWriter-macos\.tar\.gz: there already/);
  assert.equal(puts().filter((k) => k.startsWith("sha256/")).length, 1);
  await no(world.downloads("upload", folder, ...flags), /it is not newer/);
});

it("nothing is put without a good signature", async () => {
  await ok(world.deploy("downloads"));
  await ok(world.downloads("make", folder));
  await no(world.downloads("upload", folder, ...flags), /Sign the list first/);
  sign();
  await no(world.downloads("upload", folder), /--verify PROGRAM --public-key FILE/);
  writeFileSync(join(folder, "list.json"), `${readFileSync(join(folder, "list.json"), "utf8")} `);
  await no(world.downloads("upload", folder, ...flags), /the signature of the list is not good/);
  assert.deepEqual(puts(), []);
});

it("a release with other bytes, and a bucket that fails, leave the live list as it was", async () => {
  await ok(world.deploy("downloads"));
  await ok(world.downloads("make", folder));
  sign();
  world.release.set("AzWriter-macos.tar.gz", Buffer.from("the bytes of AzWriter-macos.tar.gX"));
  await no(world.downloads("upload", folder, ...flags), /other bytes than the signed list/);
  assert.ok(!puts().includes("list/current.json"));
  world.release.set("AzWriter-macos.tar.gz", Buffer.from("the bytes of AzWriter-macos.tar.gz"));
  world.putFails = (key) => key.startsWith("list/") && key !== "list/current.json";
  await no(world.downloads("upload", folder, ...flags), /the bucket did not take list/);
  assert.ok(!world.bucket.objects.has("list/current.json"));
  // The next run goes on: the files are there already.
  world.putFails = null;
  world.calls.length = 0;
  await ok(world.downloads("upload", folder, ...flags));
  assert.equal(puts().filter((k) => k.startsWith("sha256/")).length, 0);
  assert.equal((await world.downloads("check", ...flags)).code, 0);
});

it("a check finds a file that is wrong", async () => {
  await ok(world.deploy("downloads"));
  await ok(world.downloads("make", folder));
  sign();
  await ok(world.downloads("upload", folder, ...flags));
  const key = [...world.bucket.objects.keys()].find((k) => k.startsWith("sha256/"));
  world.bucket.objects.set(key, Buffer.from(world.bucket.objects.get(key).map((b) => b ^ 1)));
  await no(world.downloads("check", ...flags), /1 files are wrong/);
  await no(world.deploy("downloads", "--check"), /has the bytes of the list/);
});

it("an upload in a dry run asks nobody, and R2 that is off is explained", async () => {
  await ok(world.downloads("make", folder));
  sign();
  world.calls.length = 0;
  assert.match(await ok(world.downloads("upload", folder, "--dry-run", ...flags)), /would put docs\/AzWriter-linux/);
  assert.deepEqual([world.calls.map((c) => c.name), world.api], [["azlin_verify"], []]);
  world.r2 = false;
  await no(world.deploy("downloads"), /R2 is not switched on/);
  assert.ok(!world.scripts.has("azlin-downloads"));
  assert.ok(existsSync(folder));
});
