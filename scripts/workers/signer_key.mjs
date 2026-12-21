// The RSA key of the Domain Connect signer: made on this Mac, kept in its keychain, sent to the Worker as a secret, never shown.

import { createHash, createPrivateKey, createPublicKey, generateKeyPairSync, verify } from "node:crypto";
import { Stop, keychainAdd, keychainGet, say } from "./programs.mjs";

export const KEY_NAME = "_dcpubkeyv1";
const ENTRY = "signer/_dcpubkeyv1";
const BITS = 3072;
/** The characters of the key in one record, as in apps/workspace-signer/src/dnskey.rs. */
const CHUNK = 150;

const read = (base64) => createPrivateKey({ key: Buffer.from(base64, "base64"), format: "der", type: "pkcs8" });

export const generateKey = (bits = BITS) => generateKeyPairSync("rsa", { modulusLength: bits }).privateKey.export({ format: "der", type: "pkcs8" }).toString("base64");

/** The key in the keychain, made when there is none. The base64 of its PKCS#8 bytes. */
export function signerKey({ create }) {
  let key = keychainGet(ENTRY);
  if (key === null) {
    if (!create) return null;
    key = generateKey();
    keychainAdd(ENTRY, key);
    say(`  made a key of ${BITS} bits. It is in the keychain of this Mac (io.azlin.workers, ${ENTRY}) and nowhere else`);
  }
  read(key);
  return key;
}

/** The TXT records of the public half: `p=1,a=RS256,d=<150 characters>`. */
export function dnsRecords(privateKey) {
  const spki = createPublicKey(read(privateKey)).export({ format: "der", type: "spki" }).toString("base64");
  return spki.match(new RegExp(`.{1,${CHUNK}}`, "g")).map((piece, i) => `p=${i + 1},a=RS256,d=${piece}`);
}

/** The public key that TXT records hold, read as a provider does. Throws what is wrong with them. */
export function keyOfRecords(records) {
  const parts = new Map();
  for (const record of records) {
    const fields = Object.fromEntries(record.split(",").map((f) => [f.slice(0, f.indexOf("=")).trim(), f.slice(f.indexOf("=") + 1).trim()]));
    if (!/^[1-8]$/.test(fields.p ?? "") || !fields.d || (fields.a ?? "RS256") !== "RS256") throw new Stop("a record is not of the form p=1,a=RS256,d=...");
    if (parts.has(Number(fields.p))) throw new Stop(`the part p=${fields.p} is there twice`);
    parts.set(Number(fields.p), fields.d);
  }
  let base64 = "";
  for (let p = 1; p <= parts.size; p += 1) {
    if (!parts.has(p)) throw new Stop(`the part p=${p} is missing`);
    base64 += parts.get(p);
  }
  try {
    return createPublicKey({ key: Buffer.from(base64, "base64"), format: "der", type: "spki" });
  } catch {
    throw new Stop("the parts together are not a public key");
  }
}

/** The SHA-256 of the public halves of the two keys in apps/workspace-signer/src/throwaway.rs (a test reads them there). */
const PUBLISHED = new Set(["7acea3ff587602eaaac15e587a18eed81428addc36b11b0280a6860fcc0ef8c5", "680410e2653dfd9bf18084c67827d565919e29c18783394f69dc98e7e7e60e85"]);

/** Whether everybody knows this key, because it is printed in the repository. */
export const isPublishedKey = (privateKey) => PUBLISHED.has(createHash("sha256").update(createPublicKey(read(privateKey)).export({ format: "der", type: "spki" })).digest("hex"));

export const publicOf = (privateKey) => createPublicKey(read(privateKey));
export const verifies = (publicKey, message, base64) => verify("RSA-SHA256", Buffer.from(message), publicKey, Buffer.from(base64, "base64"));
