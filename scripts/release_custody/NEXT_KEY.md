# Proposal: a way to a new release key

Status: built for the apps (`ROOT_KEY.md`, `release_root.sh`, `libs/app-release`). For azci, azproxy and the install scripts it is still a proposal: they can take the
same root and the same statement (`libs/app-release/src/keys.rs` reads it). Read on master 8afc999f20.

## Today there is none

The public key is fixed when a program is built, one key for each program, and no program learns another one:

| Where | What it checks with the key |
|---|---|
| `libs/azproxy/src/server_program.rs` (`RELEASE_KEY`, `release_keys`), also used by AzWorkspace | the manifest of the server programs |
| `libs/azci/src/cache_trust.rs` (`RELEASE_KEY`, `release_key`, `verify_release_text`) | tools list, pool list, records of the programs for nodes |
| `install.sh`, `install.ps1` (filled by `make-install-scripts.mjs`) | the install manifests; the scripts come fresh from the server each time |

A change today: make a key, set `INSTALL_PUBLIC_KEY`, `AZCI_RELEASE_PUBLIC_KEY` and `AZPROXY_RELEASE_PUBLIC_KEY`, build everything, sign every manifest, list and
record again, deploy the Worker. The install scripts work at once. Every program that is installed refuses the new lists and programs until its user runs
install.sh again, and it goes on trusting the old key. A new release key has new parts, so the backup of the Android key is written again too
(`release_key_android.sh backup`).

A next key signed by the release key itself would not help after a theft: the thief signs one of his own.

## The proposal: a root key that only names the release key

Two keys with two jobs.

- **Root key:** made once, split in three parts at once, never in a keychain, used only at a change. The SHA-384 of its public key is fixed in every build
  (`AZCI_ROOT_KEY`, `AZPROXY_ROOT_KEY`).
- **Release key:** the daily key in the keychain, as today. It cannot name a successor.

At a change the root key signs one text, published as `<source>/release-key/N` and `.sig`:

```
azlin-release-key 1
number 2
issued 1781234567
until 1844306567
root <5,248 hex digits>
key <5,248 hex digits>
```

`azlin_sign` can sign it as it is (domain `azlin-install-manifest v1`; the first line tells it from a manifest or a list, as for the pool list).

A program asks for a number above its own before it reads a manifest or a list, and takes the text when every field is in form, the number is higher
than the one it holds, the SHA-384 of `root` is the one of its build, and the signature verifies under `root` (suite 3, both parts). From then on it refuses
every older release key. It stores the text beside its other state; when that is lost, it starts from its build and asks again.

Two rules belong to it:

- **Serials count for each release key.** Tools list and pool list keep the highest serial seen (`tools_list.rs`, `cache_trust.rs`). A thief can sign a list with
  the largest serial there is, and the node then refuses every later list, under a new key too. So a new key starts at the floor of the build.
- **A key ends.** Without an answer a program cannot tell "no change" from "somebody holds the change back". After `until` (or the end date in the build for
  the first key) it says so and takes nothing new but the text of a next key.

## Who can do what

| Somebody has | He can | He cannot |
|---|---|---|
| the release key | sign manifests and lists; to deliver them he also needs the server (Cloudflare) or the user's connection | name another key; go on with programs that have seen the change (the others believe him until `until`) |
| the root key (two parts) and the server | move every program to a key of his own, for good | - |
| the server only | hold a change back until `until` | sign anything |

So the parts of the root key lie in other places than the parts of the release key. If the root key is lost, it is as today: a new install.

What does not help against old manifests today: the azproxy manifest has an age limit (400 days) and no serial, the age of a pool list is only shown, and
the record of a program for a node has neither.

## Work

One function in `libs/crypto` (text, hash, signature, no file access), called by `cache_trust::release_key` and `server_program::release_keys`, which then take the
stored text; the build variables; the paths in the Worker; a `new` command in `release_key_custody.py` (keygen, split, print the SHA-384, forget). Estimate:
400 lines with tests.

**The hash of the root key has to be in the first public release.** A program that was built without it can only be moved by a new install.
