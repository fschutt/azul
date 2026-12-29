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
    `libs/drop`, built as a WebAssembly module from `libs/drop-wasm`. The
    module imports nothing; the Worker draws its random bytes with `crypto.getRandomValues`.
- **A plain bucket** (not an Azlin drive), only when you say so with `AZLIN_PLAIN_DRIVE = "yes"`
  in `wrangler.toml`: each message's exact bytes go to `mail/Inbox/<stamp>-<hash>.eml` (or
  `mail/Spam/` when an upstream filter flagged it), the names AzMail uses
  (`apps/mail/AZLIN_MAIL.md`). The same message delivered twice lands on the same name.
  The operator of the bucket can read these messages.
- **Neither:** the Worker **fails closed**. Without the drop key and without that word it files
  nothing, the delivery fails, and the sending server tries again later - a Worker whose key was
  not set yet, or whose secret was removed, never writes your mail in the clear.

The Worker logs nothing of a message. When the bucket does not answer, the delivery fails and
the sending server tries again later.

## Install

1. Edit `wrangler.toml` in this folder: the drive's endpoint, bucket and id. Then build the
   suite 5 module with `sh build-wasm.sh`; it needs Rust with the target
   (`rustup target add wasm32-unknown-unknown`). The module is `src/azlin_drop.wasm` and is
   not kept in git.
2. Put **your own** Cloudflare API token ("Workers Scripts: Edit" on your account) into a file
   that only you can read, and upload the Worker. This needs Python 3.11 and no package:

   ```sh
   export CF_API_TOKEN_FILE=~/cloudflare-token CLOUDFLARE_ACCOUNT_ID=...
   python3 -I ../../scripts/workers/cloudflare.py deploy .
   python3 -I ../../scripts/workers/cloudflare.py set-secret azlin-mail-worker S3_ACCESS_KEY_ID
   python3 -I ../../scripts/workers/cloudflare.py set-secret azlin-mail-worker S3_SECRET_ACCESS_KEY
   ```

   The two secrets are the drive's credentials for incoming mail. The program asks for each one.
3. For an encrypted drive (every Azlin drive), turn on incoming mail **before** any mail is
   routed here: `azdrive cloud mail-drop` makes the drive's hybrid drop key and, with `--cloudflare-account`
   and `--cloudflare-token-file`, sets `AZLIN_DROP_PUBLIC_KEY` on this Worker to its key record.
   The token is the one of step 2; it goes from your computer to Cloudflare only. Without them the command prints the record, and
   `cloudflare.py set-secret azlin-mail-worker AZLIN_DROP_PUBLIC_KEY` takes it. It is the JSON of the `drop` member
   of `drop.json`. Until the variable is set the Worker files nothing (mail waits at the sender,
   which tries again). `azdrive cloud mail-drop --classic` gives the 64 hex digits of the AZD1 key
   instead, for a Worker that was installed before it read the record.
4. Cloudflare dashboard -> your domain -> Email -> Email Routing -> Routing rules: send the
   addresses you want (or the catch-all) to the Worker `azlin-mail-worker`.

## Test

```sh
sh build-wasm.sh                           # the suite 5 module, once and after a change of azlin-drop
npm test                                   # node --test: the AZD1 vector, suite 5, SigV4, the handler
python3 ../../scripts/azlin_drop.py --vector   # the same vector in a standard-library reference
```

`test/azd1-vector.json` is the vector the Worker, the Python reference and azlin-storage's Rust
side (`crypto::drops`) all check. For suite 5 the vector is `libs/drop/vectors/suite5.kat`:
the module must give the bytes of its sealed file from its three random draws.

## Limits of suite 5

Measured on the CI runner (Node 22) with the module `build-wasm.sh` makes:

| what | measured |
|---|---|
| the module | 350,727 bytes, 151,380 gzipped; imports nothing |
| sealing a message of 2 KB | 0.8 ms |
| 100 KB | 1.4 ms |
| 1 MB | 6.2 ms |
| 10 MB | 54 ms |
| 25 MB | 134 ms |
| the memory of Node at 10 MB / 25 MB | 122 MiB / 218 MiB, of which about 55 MiB is Node's own |

- The module fits the script size of a Worker (3 MB compressed on the free plan, 10 MB on the
  paid one). A Worker on the free plan has 10 ms of CPU time per message: a message of up to
  about 1 MB seals inside it, with the rest of the Worker's work (the upload) on top. A drive
  whose mail is bigger needs the paid plan.
- A Worker has 128 MB of memory. The message is held in the Worker, in the module's memory as
  the plaintext, and as the sealed file, so a message of 25 MiB does not fit. A Worker with a
  hybrid drop key refuses a message over 10 MiB (`Message too large`; the sending server tells
  its user). `AZLIN_MAX_MESSAGE_BYTES` in `wrangler.toml` changes the limit, up to the 25 MiB
  that Email Routing takes.
- A new module instance is made for each message, and its memory is freed with it.
