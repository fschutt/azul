# azlin-mail-worker

A Cloudflare Email Worker that files your domain's incoming mail into your Azlin drive. It runs
on **your** Cloudflare account (Email Routing sends each message to it); Azlin never runs a mail
server and never sees your mail. AzMail and AzDrive read the messages from the drive.

- **An encrypted drive** (every Azlin drive): each message is sealed to the drive's *drop key*
  before it leaves the Worker and stored at `.azlin/drop/<random>`. Only the drive's devices hold
  the drop key's secret; one of them opens the drop, files the message into the encrypted mail
  folders and deletes the drop. The seal depends on the key in `AZLIN_DROP_PUBLIC_KEY`:
  - 64 hex digits, an X25519 key: AZD1 (X25519, HKDF-SHA256, AES-256-GCM through Web Crypto;
    `src/azd1.js`).
  - The JSON key record of the hybrid drop key (what `azdrive` writes into `drop.json`):
    azlin-drop's suite 5, X25519 and ML-KEM-1024 together, then XChaCha20-Poly1305
    (`src/azd5.js`). Web Crypto has no ML-KEM, so the Worker runs the Rust code of
    `examples/azlin-drop`, built as a WebAssembly module from `examples/azlin-drop-wasm`. The
    module imports nothing; the Worker draws its random bytes with `crypto.getRandomValues`.
- **A plain bucket** (not an Azlin drive), only when you say so with `AZLIN_PLAIN_DRIVE = "yes"`
  in `wrangler.toml`: each message's exact bytes go to `mail/Inbox/<stamp>-<hash>.eml` (or
  `mail/Spam/` when an upstream filter flagged it), the names AzMail uses
  (`examples/azul-mail/AZLIN_MAIL.md`). The same message delivered twice lands on the same name.
  The operator of the bucket can read these messages.
- **Neither:** the Worker **fails closed**. Without the drop key and without that word it files
  nothing, the delivery fails, and the sending server tries again later - a Worker whose key was
  not set yet, or whose secret was removed, never writes your mail in the clear.

The Worker logs nothing of a message. When the bucket does not answer, the delivery fails and
the sending server tries again later.

## Install

1. `npx wrangler deploy` in this folder (edit `wrangler.toml` first: the drive's endpoint,
   bucket and id). It builds the suite 5 module first (`sh build-wasm.sh`), so it needs Rust
   with the target: `rustup target add wasm32-unknown-unknown`. The module is
   `src/azlin_drop.wasm` and is not kept in git.
2. `npx wrangler secret put S3_ACCESS_KEY_ID` and `... S3_SECRET_ACCESS_KEY`: the drive's
   credentials for incoming mail.
3. For an encrypted drive (every Azlin drive), turn on incoming mail in the app **before** any
   mail is routed here: it makes the drive's drop key and sets `AZLIN_DROP_PUBLIC_KEY` on this
   Worker with **your own** Cloudflare API token (a token with "Workers Scripts: Edit" on your
   account; it goes from your computer to Cloudflare only). Until it is set the Worker files
   nothing (mail waits at the sender, which tries again). For the hybrid drop key, set the
   variable to the key record: `npx wrangler secret put AZLIN_DROP_PUBLIC_KEY` and paste the
   JSON of the `drop` member of `drop.json`.
4. Cloudflare dashboard -> your domain -> Email -> Email Routing -> Routing rules: send the
   addresses you want (or the catch-all) to the Worker `azlin-mail-worker`.

## Test

```sh
sh build-wasm.sh                           # the suite 5 module, once and after a change of azlin-drop
npm test                                   # node --test: the AZD1 vector, suite 5, SigV4, the handler
python3 ../../scripts/azlin_drop.py --vector   # the same vector in a standard-library reference
```

`test/azd1-vector.json` is the vector the Worker, the Python reference and azul-storage's Rust
side (`crypto::drops`) all check. For suite 5 the vector is `examples/azlin-drop/vectors/suite5.kat`:
the module must give the bytes of its sealed file from its three random draws.

## Limits of suite 5

- The module is about as fast as the Rust code is in WebAssembly. A Worker on the free plan has
  10 ms of CPU time per message; sealing is fast for a mail of ordinary size and slower for a
  big one (the cipher runs over every byte). A drive whose mail is big needs the paid plan.
- A new module instance is made for each message, and its memory is freed with it. A message
  of 25 MiB (the most Email Routing takes) is held three times at once (the message, the
  plaintext in the module's memory, the sealed file).
