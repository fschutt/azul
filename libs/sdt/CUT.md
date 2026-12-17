# The cut of the `.sdt` container in `azlin-sdt`

## The zip form (version 2 of the format)

A `.sdt` file that this build makes is a zip file. Its entries, in this order: `sdt.toml` (the signed bytes: the site, its
hosts, its kind, the routes, the headers, the cache rules, the `[deploy]` table and a `[generated]` table with the version,
the time, the generator, the site id, the suite, the publisher and the digest of every file), `sdt.sig` (the signature over
the bytes of `sdt.toml`), then `files/...` sorted by name, then `variants/br/...` and `variants/gzip/...`
(a compressed copy of a file that gets at least 5 percent smaller; the folder `variants/zstd/` is in the layout and this version
makes and reads br and gzip). The build id is the digest of `azlin-sdt/v4 build` and the
bytes of `sdt.toml`; rollout records name it. The reader (`sdtfile`) checks the signature, the table against the entries, and
every file and every copy against its digest, and applies the caps of `Limits` (entries, bytes, ratio) before it inflates.
The writer is `sdtfile::write`, the folder checks are `pack`, the converter from the first form is `convert`, and the
templates are `templates`. The design is `azproxy_sdt_design_2026-12-16.md`, sections 3 to 5.

A proxy reads only this form. The sealed container below is read by `azproxy package OLD.sdt NEW.sdt --site HOST` to make the
zip form from it, and by nothing else; a proxy that is given it answers `sdt-old-form`.

## The first form (a sealed container, version 1 of the format)

The format is version 1 of the specification (`planning/pages-sdt.md`, sections 2.1 to 2.15). This crate writes and
reads a part of it. What it does not write or read, it refuses with the code `sdt-not-in-cut` and one sentence. It never
guesses and never skips a thing it does not understand, with one exception that the specification itself makes: an
unknown member that is not named in `crit` is ignored (section 2.14, last line).

Section numbers below are the specification's.

This is a draft of version 1. Where the specification left a byte layout open, this file fixes it (the key-derivation info, the info of a
key slot, the rows of the prelude, the layout of the footer and the META block), and the test vectors pin the result. The layout may still
change before the first real page is published; after that, a change is a new format version.

## In

- The prelude and the head with up to 16 key slots (2.4, 2.5). The head is 4096 bytes in suite 1 and a multiple of 4096 in suite 3
  (see "Suite 3" below). Slot types `empty` and `hpke`. The reader skips a slot of type `sym` (a browser's key) and never opens
  it. A slot of any other type is refused (rule 2).
- Suite 1 (2.2): SHA-256, HKDF-SHA-256, AES-256-GCM, X25519 with HPKE (RFC 9180, base mode, DHKEM(X25519, HKDF-SHA256),
  HKDF-SHA256, AES-256-GCM), Ed25519. Every primitive is reached through `azlin-crypto` in `src/suite.rs`, under the number
  of the suite that the prelude carries. No other file names a primitive. The HPKE steps are checked against the
  known-answer vector of RFC 9180, appendix A.1.1.
- Suite 3: the symmetric half of suite 1 (the hashes, the tree, the key derivation, the blocks and the meta pages), key slots
  sealed with `seal_to` of `azlin-crypto` suite 3 (P-384 and ML-KEM-1024 together), and a footer signed with Ed25519 and
  ML-DSA-87 together. It is the suite of every key and every file this build makes.
- Two kinds of recipient for the file key: a slot for the bridge (flag bit 0) and a slot for the owner. Both are `hpke`.
  The writer takes 1 to 16 recipients.
- The key hierarchy of 2.5: `FK = HKDF(SK, "sdt1 file", site_id || epoch)`, `BK = HKDF(FK, "sdt1 block" || SHA-256(plain
  block))`, `MK = HKDF(FK, "sdt1 meta" || container_id)`. One epoch per container; the writer writes the epoch it is
  given (default 0).
- Blocks without compression (2.6): the placement rule (bodies of up to B/4 share blocks, in path order, whatever their
  folder, and come first; larger bodies come after them, each at a block boundary; the last block of a large body is padded
  with zeros; rule 7), blocks of
  `2^block_log2` bytes with 18 to 22, default 20, sealed under their own key with a zero nonce.
- The manifest (2.8) with the members this cut needs: `name`, `lang`, `start_url`, `scope`, `icons` (a list of `src`), and
  in `sdt`: `format`, `site_id`, `container_id`, `version`, `built_at`, `generator`, `base`, `entry`, `not_found`,
  `trailing_slash` (only `keep`), `index`, `block_log2`, `keys.epoch`, `counts`, `crit`, the members of an application
  (`app`, `runtimes`, `requires`, see "Apps" below), and `files` as an inline list of
  rows of kind `file` with one `identity` body each, the content type, the ETag, and the flags `hot` and `immutable`
  (read and kept; the hot set and the tier hints are not acted on).
- The hash tree, the footer and the signature (2.9). The reader always checks the whole tree against the root in
  the footer, and the leaf of every block it reads. A reader that is given a publisher id refuses a container that is
  not signed by exactly that publisher.
- The strict JSON of the manifest (2.8, rule 15): depth up to 12, no duplicate key, no `__proto__`, `constructor` or
  `prototype`, integers from 0 to 2^53 - 1 only, no lone surrogate, no control character, strings up to 4096 bytes, member
  names up to 64 bytes.
- The rules of 2.14 that are about what this cut reads: 1, 2, 3, 4, 5, 6, 7, 9, 10, 11, 13, 15, 16, 17 and 20.
- The builder refuses the names `.env`, `*.pem`, `id_*` and `.git/` (as a whole path segment) unless the owner names the
  path (2.6, rule 3 of the brief).
- Range reads by arithmetic (2.13): `read_range` reads only the stored blocks the range lies in.
- A network of proxies (`src/network.rs`, `package.rs`): a page is sealed to 1 to 15 proxies and to the owner, one slot each, so
  each proxy opens the same file with its own key. The epoch of the network is the epoch of the file key. A proxy that is
  taken out of a network cannot derive the key of the next epoch.

## Apps: `sdt.app`, `sdt.runtimes`, `sdt.requires`

A container with `sdt.app` is a client-run application (section 6 of the specification); a container without it is a site. All three
members are in the cut, and each one that is present is named in `crit`, so that a reader that does not know it refuses the container.
The writer writes `crit` only then: a plain site's manifest is the bytes it was before.

- `app`: `{kind, shell, state: {persist, quota_mb}, network}`. `kind` is `client-run`, the only kind of version 1 (it may be left out when
  reading). `shell` is a file of the container. `persist` is `opfs`, `idb` or `none`; `quota_mb` is 0 to 1,048,576 and 0 with `none`.
  `network` is `"none"` (also when left out) or 1 to 32 hosts: plain host names in lower case, `*.example.org` allowed, no scheme, port,
  path or other character, because the build writes them into a content security policy.
- `runtimes`: at most 64 of `{id, src, size, load, requires}`. `id` is 1 to 64 letters, digits, `-`, `_` or `.`, none twice. `src` is a file of the container;
  a `.wasm` file must have the type `application/wasm`; `size` is the length of that file. `load` is `eager`, `idle`, `visible` or
  `interaction` and is always written. `requires` is a list of `wasm`, `own-service-worker`, `cross-origin-isolation`, `opfs`.
  The writer sets the `hot` flag on the files of the runtimes (the flag is kept; the tier hint is not acted on).
- `requires`: a list of `own-service-worker`, `cross-origin-isolation`, `opfs`, none twice. A runtime may require only what the site
  requires (and `wasm`), and an app with `persist: "opfs"` needs `opfs` in the list. Both are checked on writing and on reading.

The owner declares them in the file `.sdt-app.json` at the top of the folder, with the members in the shape above and without `size`
(the writer counts it). The file is strict (a member it does not know is refused, up to 64 KiB) and is not part of the page; a file of that
name deeper in the folder is a file like any other. Both `azproxy package` and AzDrive read it, since both go through
`package::package`. The refusals are `sdt-input-declaration` (the file), `sdt-reject-closure` (a shell or runtime that is no file),
`sdt-reject-runtime` (a type or a size) and `sdt-reject-requires` (the words among themselves).

`serviceworker` and `headers` stay out: the loader's own worker and the header rules are the next step.

## Suite 3, and suite 1 for tests

The suite of this build is suite 3. Every key and every file it makes is of suite 3. Suite 1 (X25519, Ed25519, not post-quantum)
is read by every build and written by the test fixtures only. The vectors of suite 1 keep reading byte for byte. Suite 3 has
its own new vectors.

A secret is 32 bytes in both suites, so a key file and a keyring entry are as large as before. The key pair of a key slot is
made from the secret (a KDF under the label `azlin-sdt/v3 key slot seed`, then `kem_keygen_from_seed` of `azlin-crypto`). The two
signing keys are made from the signing seed (a KDF under `azlin-sdt/v3 signing seeds`, 64 bytes: the Ed25519 seed and the ML-DSA-87
seed). Only the public keys, the wraps and the signature are larger:

| | suite 1 | suite 3 |
|---|---|---|
| public key of a key slot | 32 bytes | 1,665 bytes |
| wrap of the file key in a slot | 80 bytes | 1,765 bytes (the envelope of `seal_to` for 32 bytes of data) |
| key slot | 128 bytes | 1,792 bytes (14 bytes of its own and the wrap, up to a multiple of 128) |
| public key of the signer | 32 bytes | 2,624 bytes |
| signature | 64 bytes | 4,765 bytes (the signature set of `azlin-crypto`) |
| head | 4096 bytes | 4096 for 1 or 2 slots, 8192 for 3 or 4, 12288 for 5 or 6, and so on up to 32768 for 16 |
| footer | 256 bytes | 256 unsigned, 7,645 signed |

These sizes are read from `libs/crypto/src/seal.rs`, `kem.rs` and `sig.rs` (the numbers they document), and a test pins them. A reader
reads the first 4096 bytes, takes the suite and the number of slots from them, and reads the rest of the head. The head size is
`round_up(256 + slots x slot size, 4096)`. A slot of suite 3 has zero bytes after its wrap. The CRC-32C covers the whole head.

The publisher id (what `#pk=`, a place file and `--publisher` carry) is 32 bytes in both suites. In suite 1 it is the Ed25519 public
key. In suite 3 it is the SHA-256 of `azlin-sdt/v3 publisher` and the 2,624 bytes of the public key of the signer.

An owner of one suite cannot seal to a proxy of the other. The packager refuses it with a sentence that names both suites. The
secret of a proxy is the same in both suites, so `azproxy keygen` of a proxy that was made under suite 1 announces its public key
under suite 3, and the files it holds open as before.

## Out (refused with `sdt-not-in-cut`)

- Compression and variants (`gzip`, `br`) (2.6). A row with any body other than `identity`.
- The hot set and the tier hints as actions (section 3 of the specification). The flags `hot` and `immutable` are kept and ignored.
- A manifest in several sealed pages, and `files` in pages (2.8, "Where it lives"). The manifest is page 0 only, at most
  1 MiB minus 64 bytes. With the rows of this cut that is about 4,000 files. A build over it is refused with a sentence
  that says so.
- Rows of kind `alias`, `redirect`, `gone`; a status other than 200; per-row `headers`; `to` (2.8). The members `routes`,
  `urls`, `serviceworker`, `headers`, `redirects`, `negotiate`, `pages` of `sdt`. A
  `trailing_slash` other than `keep`.
- Slots of type `sym` (the browser's key from a link fragment): skipped by the reader, not written.
- `--stream` order of META and TREE after DATA (2.3). The writer writes HEAD, META, TREE, DATA, FOOTER. The reader follows
  the offsets of the prelude and accepts the regions in any order if they do not overlap and lie before the footer.
- Rule 8 (a meta page that inflates), rule 12 (rule chains), rule 14 (a symbolic link in an unpack; the proxy writes bodies
  under names it makes itself), rules 18 and 19 (route patterns, derived entries). Nothing in this cut can break them.
- Test vectors 4, 5, 6, 12, 13, 18, 19 and 21. Vector 12 (a 5 GB virtual site) needs the streaming writer; 13 needs the Sync
  SDK's grid mode.

## What the specification leaves open, and what this crate fixes

These are written down because a second implementation needs them to read our files. They are also in the owner questions
(`briefs/azci_open_questions_2026-12-12.md`, question 2).

1. **META is a versioned envelope**, one frame for each sealed page:
   `[envelope version = 1][kind][suite][flags = 0][page number: u32 LE][n: u32 LE][12 byte nonce][ciphertext][16 byte tag]`,
   with `n` the length of what follows the 12 header bytes (nonce, ciphertext and tag). `kind` 0 is the manifest (page 0),
   kind 1 is a page of the block table (pages 1, 2, ...), 2000 hashes at most each, a `u32 LE` count first and then the
   SHA-256 of each PLAIN block. The associated data of a page is `container_id || kind || page number (u32 LE)`. A reader
   refuses an envelope version, a kind, a suite, or a flag it does not know. It never skips a page. A flag set (bit 0 would
   be "deflated") is `sdt-not-in-cut`. The manifest page is capped (`manifest-bytes`) before it is opened.
2. **The prelude rows** of 2.4 that name an offset and a length: `meta_off` at byte 56 (u64) and `meta_len` at 64 (u32);
   `tree_off` 72 and `tree_len` 80; `data_off` 88; `block_count` 96 (u32); `size_total` 104 (u64); `footer_off` 112. The
   rest, from byte 120, is zero. `tree_len` is `32 x` the number of hashes the tree stores (all levels). The empty tree
   (no blocks) has the length 0 and the root SHA-256 of nothing (RFC 9162).
3. **The footer** of suite 1 is 256 bytes: `"SDTFOOT1"`, `root` at 8, `meta_hash` at 40 (SHA-256 of the whole META region), `version`
   at 72 (u64), `container_id` at 80, `site_id` at 96, the signature type at 112 (0 none, 1 Ed25519), the signer's public key
   at 120, the signature at 152, the rest zero. A reader refuses a byte that must be zero and is not. The footer of suite 3 has the
   same 256 bytes with the type 2 (the signature of `azlin-crypto`), the length of the public key at 120 and the length of the
   signature at 124 (both u32 LE), and zero from 128. The public key and the signature follow the 256 bytes, one after the other.
   A footer with no signature is the 256 bytes with the type 0. The signature covers `"sdt1-root" || site_id || container_id ||
   version || root || meta_hash` under the domain `azlin-sdt/v3 footer`.
4. **HKDF** always has an empty salt; `info` is the label followed by the context bytes, with no separator.
5. **A slot's HPKE `info`** is `"sdt1 slot" || site_id || epoch (u32 LE)`, the associated data of the seal is empty. The
   slot's `epoch` is the epoch of the wrapped `FK`. The wrap is `enc (32) || sealed FK (48)` = 80 bytes. In suite 3 the same
   text is the `ctx` of `seal_to`, and the wrap is the envelope that it makes for the 32 bytes of `FK`.
6. **Block keys**: the plain block is the full `B` bytes (padded). The associated data is empty and the nonce is zero. The
   block table holds the SHA-256 of the plain block, which is the context of `BK`. The reader also checks that the
   decrypted block hashes to its table entry (rule 5).
7. **Placement order.** The small bodies (a quarter of a block or less) come first, in the byte order of their paths. They
   fill the shared blocks back to back, whatever their folder, and a shared block closes only when the next small body does
   not fit. The large bodies come after the shared blocks, in the byte order of their paths, each at a block boundary. The
   rows of the manifest stay in the byte order of the paths. (The first draft of this cut closed the shared block at every
   change of folder and at every large body. A site with a folder for every page then took a whole padded block for every
   page, and a page with an image in its folder took two: 300 pages of 1000 bytes made a file of 300 MiB.) So only the
   last shared block and the last block of every large body are padded. A reader does not check which bodies share a
   block, or in which order the blocks are: it checks only that a small body stays inside one block and that a large body
   starts at a block boundary. The cost of this rule is in what a changed file moves: a file that grows past the free
   space of its shared block moves the small files after it, and so changes the shared blocks from its own to the last
   one. The large bodies keep their blocks. A file that keeps its size, or grows within that free space, changes one block.
8. **`built_at`** is a number the caller passes (seconds since 1970). The writer reads no clock. `version` is a number the
   caller passes; a later build of one site has a higher one.
9. **The ETag** of a row is the base64url (no padding) of the first 16 bytes of the SHA-256 of the identity body.
10. **The size of one body** in a row is capped by `entry-bytes` before the file is read, the number of rows by `entries`,
    the size of the container by `container-bytes`, the length of a path by `path-bytes`, the manifest by `manifest-bytes`.
    The defaults and the hard limits are in `src/limits.rs`; `Limits::describe` prints them for a help text.
11. **The root is not the identity of a build** when only the container id changed: two builds with the same blocks have the
    same tree and so the same root. The footer's `container_id` and `meta_hash` tell them apart. (Vector 9 lists TREE among
    the parts that differ; with identical blocks it does not.)

## Tests

`cargo test -p azlin-sdt` runs the unit tests of every module and the vectors of 2.15 that apply (`src/vectors_test.rs`,
named `vector_NN_...`). The full size vector 3 (2,000 files, over 50 MiB) is ignored unless the feature `slow-tests` is on, and runs
on a runner in release mode: `cargo test --release -p azlin-sdt --features slow-tests`. Vector 8 pins the SHA-256 of a whole file and its root. The first value was taken
from a run on `ubuntu-22.04` (x86_64) and checked on `macos-15` (aarch64). The placement rule of 2.6 changed after that.
The value now pinned was taken from run 49353721252 on `ubuntu-22.04` (x86_64). It has not been run on another platform.
It is a file of suite 1, and the suite 3 step keeps it byte for byte. `vector_08_v3` makes the same files under suite 3: the blocks
and so the root are those of vector 8, and the whole file is another one (the slots and the footer differ). Its hash is pinned
from the first run that had suite 3, and is not run on another platform either. The other vectors, the reader tests and the writer
tests run under both suites.
