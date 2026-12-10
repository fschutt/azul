// The Cloudflare Email Worker that files a domain's incoming mail into an Azlin drive. It runs on
// the CUSTOMER's own Cloudflare account (Email Routing -> this Worker); Azlin never runs a mail
// server and never sees the mail.
//
// - An encrypted drive (every Azlin drive; the variable AZLIN_DROP_PUBLIC_KEY is set - the app
//   sets it with the customer's own Cloudflare API token): the message is sealed to the drive's
//   drop key and put at `.azlin/drop/<random>`; a device of the drive opens it and files it into
//   the encrypted mail folders. Neither the bucket nor this Worker keeps it in the clear. The
//   variable holds one of two keys:
//     - 64 hex digits: an X25519 key, the message is sealed as AZD1 (src/azd1.js, Web Crypto);
//     - a JSON key record (what azdrive writes into drop.json): the hybrid X25519 and ML-KEM-1024
//       key, the message is sealed as azlin-drop's suite 5 (src/azd5.js, a WebAssembly module
//       built from examples/azlin-drop-wasm). A Worker deployed without that module fails closed.
// - A plain bucket (NOT an Azlin drive), only when the configuration says so in so many words
//   (AZLIN_PLAIN_DRIVE = "yes"): the message's exact bytes go to `mail/Inbox/<stamp>-<hash>.eml`
//   (or `mail/Spam/`), the names AzMail reads (examples/azul-mail/AZLIN_MAIL.md).
// - Neither: the Worker FAILS CLOSED. A drive whose key was not set yet (the routing rules come
//   before it in a hurried install), or whose secret was removed, gets no plain message: the
//   node's operator would read it, and the drive's owner would not see it in the index.
//
// The Worker logs nothing of a message (no address, no subject). A failed PUT, and a delivery
// that fails closed, throw: the delivery fails and the sending server tries again later.

import { hexToBytes, newDropObjectKey, sealDrop } from "./azd1.js";
import { parseDropRecord, sealDrop5, SUITE as HYBRID_SUITE } from "./azd5.js";
import { messageKey, objectName } from "./mailname.js";
import { putObject } from "./s3.js";

/** Cloudflare Email Routing takes messages up to 25 MiB. */
export const MAX_MESSAGE_BYTES = 25 * 1024 * 1024;

/**
 * The most a Worker seals for a drive with a hybrid drop key: 10 MiB. The module holds the
 * plaintext and the sealed file in its memory beside the message, and a Worker has 128 MB in all
 * (README: "Limits of suite 5"). A bigger message is refused with a reason instead of failing the
 * Worker with no word. `AZLIN_MAX_MESSAGE_BYTES` in `wrangler.toml` changes it, up to the 25 MiB
 * that Email Routing takes.
 */
export const MAX_HYBRID_MESSAGE_BYTES = 10 * 1024 * 1024;

/** The folder of a message: Spam when an upstream filter flagged it, else Inbox. */
export function folderOf(headers) {
  const flag = (headers.get("x-spam-flag") || "").trim().toUpperCase();
  const status = (headers.get("x-spam-status") || "").trim().toLowerCase();
  return flag === "YES" || status.startsWith("yes") ? "Spam" : "Inbox";
}

/** Whether the configuration says, in so many words, that the bucket is a plain one. */
export function plainDriveSwitch(env) {
  return String(env.AZLIN_PLAIN_DRIVE || "").trim().toLowerCase() === "yes";
}

/**
 * The drop public key of an encrypted drive's configuration, as `{ suite: 1, key }` (64 hex
 * digits, sealed as AZD1) or `{ suite: 5, record }` (a JSON key record, sealed as suite 5); `null`
 * only for a bucket that the configuration declares plain (AZLIN_PLAIN_DRIVE = "yes"). Without a
 * key and without that word it throws: no message is written, the sender tries again once the
 * key is set.
 */
export function dropKey(env) {
  const text = (env.AZLIN_DROP_PUBLIC_KEY || "").trim();
  if (!text) {
    if (plainDriveSwitch(env)) {
      return null;
    }
    throw new Error(
      "AZLIN_DROP_PUBLIC_KEY is not set: this Worker writes no plain mail into a drive unless " +
        'AZLIN_PLAIN_DRIVE is "yes" (a bucket that is not an Azlin drive)',
    );
  }
  if (text.startsWith("{")) {
    return { suite: HYBRID_SUITE, record: parseDropRecord(text) };
  }
  if (!/^[0-9a-fA-F]{64}$/.test(text)) {
    throw new Error("AZLIN_DROP_PUBLIC_KEY is not 64 hex digits and not a drop key record");
  }
  if (!env.AZLIN_DRIVE_ID) {
    throw new Error("AZLIN_DRIVE_ID is missing (an encrypted drive's drops name their drive)");
  }
  return { suite: 1, key: hexToBytes(text) };
}

/**
 * The most bytes of one message this Worker files: [`MAX_MESSAGE_BYTES`], or
 * [`MAX_HYBRID_MESSAGE_BYTES`] for a drive with a hybrid drop key, or the number in
 * `AZLIN_MAX_MESSAGE_BYTES` (never over [`MAX_MESSAGE_BYTES`]). A value that is not a whole
 * number of at least 1 throws: the delivery fails and nothing is filed.
 */
export function messageLimit(env) {
  const text = String(env.AZLIN_MAX_MESSAGE_BYTES ?? "").trim();
  if (text !== "") {
    const wanted = Number(text);
    if (!/^[0-9]+$/.test(text) || !Number.isSafeInteger(wanted) || wanted < 1) {
      throw new Error("AZLIN_MAX_MESSAGE_BYTES is not a whole number of bytes (1 or more)");
    }
    return Math.min(wanted, MAX_MESSAGE_BYTES);
  }
  // Only the shape of the variable is read here; `dropKey` checks the key when the message is filed.
  const hybrid = String(env.AZLIN_DROP_PUBLIC_KEY ?? "").trim().startsWith("{");
  return hybrid ? MAX_HYBRID_MESSAGE_BYTES : MAX_MESSAGE_BYTES;
}

/**
 * Files `raw` (the RFC 5322 bytes) into the drive. Returns `{ key, folder, encrypted }`.
 * `dropWasm` is the compiled suite 5 module (a WebAssembly.Module), which only a drive with a
 * hybrid drop key needs. `now` (milliseconds) and `fetchImpl` are for the tests.
 */
export async function deliver({ raw, headers, env, dropWasm, now = Date.now(), fetchImpl }) {
  const received = Math.floor(now / 1000);
  const folder = folderOf(headers);
  const dropKeyOfDrive = dropKey(env);
  let key;
  let body;
  let contentType;
  if (dropKeyOfDrive) {
    key = newDropObjectKey();
    if (dropKeyOfDrive.suite === HYBRID_SUITE) {
      body = await sealDrop5({
        wasm: dropWasm,
        record: dropKeyOfDrive.record,
        objectKey: key,
        received,
        folder,
        raw,
      });
    } else {
      body = await sealDrop({
        dropPublicKey: dropKeyOfDrive.key,
        driveId: String(env.AZLIN_DRIVE_ID),
        objectKey: key,
        received,
        folder,
        raw,
      });
    }
    contentType = "application/octet-stream";
  } else {
    key = messageKey(folder, await objectName(raw, received));
    body = raw;
    contentType = "message/rfc822";
  }
  await putObject({ env, key, body, contentType, now, fetchImpl });
  return { key, folder, encrypted: dropKeyOfDrive !== null };
}

/**
 * The Worker's handler. `dropWasm` is the suite 5 module that `src/entry.js` imports; without
 * it a drive with a hybrid drop key is refused (the sender tries again after a new deploy).
 */
export function handler({ dropWasm } = {}) {
  return {
    async email(message, env) {
      if (message.rawSize > messageLimit(env)) {
        message.setReject("Message too large");
        return;
      }
      const raw = new Uint8Array(await new Response(message.raw).arrayBuffer());
      await deliver({ raw, headers: message.headers, env, dropWasm });
    },
  };
}

export default handler();
