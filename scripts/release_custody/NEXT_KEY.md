# Proposal: a signed next key

Status: proposal, nothing of it is built. Read on master 8afc999f20.

## Today there is no way to a new release key

The public key is fixed when a program is built, one key for each program, and no program learns another one:

| Where | What it checks with the key |
|---|---|
| `libs/azproxy/src/server_program.rs` (`RELEASE_KEY`, `release_keys`), also used by AzWorkspace | the manifest of the server programs |
| `libs/azci/src/cache_trust.rs` (`RELEASE_KEY`, `release_key`, `verify_release_text`) | tools list, pool list, records of the programs for nodes |
| `install.sh`, `install.ps1` (filled by `make-install-scripts.mjs`) | the install manifests; the scripts come fresh from the server each time |

So a change means today: make a key, set `INSTALL_PUBLIC_KEY`, `AZCI_RELEASE_PUBLIC_KEY` and `AZPROXY_RELEASE_PUBLIC_KEY`, build everything, sign every manifest,
list and record again, deploy the Worker. The install scripts work at once. Every program already installed refuses the new lists and programs until its
user runs install.sh again, and it goes on trusting the old key.

A next key signed by the old key alone would not help after a theft: the thief could sign one as well, for a key of his own.

## The proposal: name the next key before it is needed

1. **Now:** make the next key, split it in three parts at once, and keep it nowhere else (never in a keychain). Only the SHA-384 of its public key goes
   into the builds, beside the release key: `AZCI_NEXT_RELEASE_KEY`, `AZPROXY_NEXT_RELEASE_KEY`.
2. **At a change:** restore the next key from two of its parts, make the key after it in the same way, and publish `<source>/release-key/2` and
   `<source>/release-key/2.sig`:

   ```
   azlin-release-key 1
   number 2
   issued 1781234567
   key <5,248 hex digits>
   next <SHA-384 of the public key number 3>
   ```

   The key in the text signs it, with `azlin_sign` as it is (domain `azlin-install-manifest v1`; the first line tells it from a manifest or a list, as for
   the pool list and the tools list).
3. **A program** that holds key N asks for `release-key/N+1` before it reads a manifest or a list, at most 8 steps in one go. It takes the statement when
   - the first line and every field are in form, the number is N+1, and `issued` is at most two days ahead,
   - the SHA-384 of `key` is the `next` that the program holds (from the build, or from the last statement it took),
   - the signature verifies under `key` (suite 3, both parts).

   It then stores number, key and `next` beside its other state and refuses the old key from that moment on. When the state is lost it starts again from the
   key of its build.

What this gives:

- A thief with the release key cannot name a successor: he does not have the key whose hash the programs hold.
- The change works when the old key is lost, because the old key signs nothing in it.
- What stays: until a program has seen the statement, it believes the old key. To use that, the thief also needs the download server (Cloudflare account) or
  the user's connection. The serial and the age limit (400 days) hold against old manifests.

## Work

One function in `libs/crypto` (text, hash, signature; no file access), called by `cache_trust::release_key` and `server_program::release_keys`, which then take the
stored state; the two build variables; one line in the Worker for the new paths; a `next` command in `release_key_custody.py` (keygen on the RAM disk,
split, print the SHA-384). Estimate: about 300 lines with tests.

**It has to be in the first public release.** A program that was built without the hash of the next key can only be moved by a new install.
