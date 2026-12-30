# The compile cache, format 2 (beta)

AzCI keeps what a compile made (the files of a crate and what rustc said) under a key, so the next build takes the files
instead of compiling. This page is the format of that data, for the folder on a machine and for the database behind
cache.azlin.io. Beta: the format may still change; a change of the number below makes every reader skip the data of another number.

The format number is `2` (`FORMAT` in `libs/azci/src/cache.rs`). A reader takes entries of format 2; a cache that was
filled by an older AzCI is filled again once, by the next build.

The same data is written below as folders. In the folder form of a machine every name is a file under
`<cache dir>/v2/`. In the database every folder is a table of `libs/azci-cache/schema.sql` (the file that creates and migrates
it). The reading side asks the Worker for the same names (`GET /v2/...`).

```
v2/
  blobs/<id>                          one file of an output, named by the digest of its bytes
  entries/<namespace>/<key>.json      one signed entry: what a compile made, and who vouches for it
  meta/<namespace>/<day>.jsonl        measurements, one line each
  evicted/<namespace>/<day>.jsonl     what was taken out, and why
pool-list                             the text of the list of signing keys (the release key signed it)
pool-list.sig                         its signature
```

## Names

- **id**: `<algorithm number>-<hex digits>`, at most 140 bytes (`33-` and 96 digits today). The algorithm number is part of the
  name, so a stronger hash replaces this one under its own number. A blob is named by the id of its bytes. This is the id string of
  AzCI itself. Algorithm 33 is SHA-384 (`libs/crypto/src/ids.rs`, the default hash of public
  ids), so `33-<hex>` is the `sha384-<hex>` digest of the bytes, and the public folder holds the files as `blobs/33-<hex>`.
- **key**: the id of what a compile depends on (the sources, the flags, the compiler, the target). An entry is kept under its key
  and its signature covers the key, so an entry belongs to its key.
- **namespace**: `pool`, the one every machine may read. A private namespace stays on its machine, and the Worker routes `pool` only.
- **day**: `YYYY-MM-DD`, UTC.

## blobs/<id>

The bytes of one file (an `.rlib`, an `.rmeta`, a `.so`). In the database a blob is cut into parts of at most 1 MiB of PLAIN bytes and
each part is stored on its own: `blob_chunks (id, seq, parts, encoding, plain, data)`, with `parts` repeated in every part row so that one
part is one row read, `encoding` the way `data` is stored and `plain` the number of plain bytes the part holds, and a row of
`blob_files (id, size, stored, parts)` that is written after the last part (a file with a row of `blob_files` is whole; `size` is the
plain size and `stored` the sum of the stored bytes of its parts). A reader joins the decoded parts in the order of `seq` and checks the id
of the whole before it writes a file. A part keeps its bytes for good: the Worker answers it with
`cache-control: public, max-age=31536000, immutable, no-transform`.

**Encodings.** `identity` (the bytes as they are) and `zstd` (one zstd frame, level 9 when written). A part is
stored `zstd` when that is shorter, else `identity`. The id of the file (`33-<hex>`) and the signature of the entry are over the PLAIN
bytes, so an encoding can change under the same id. The Worker serves `data` as it is, with the headers `x-azci-parts`, `x-azci-encoding`
and `x-azci-plain-size`, and `x-azci-encoding` says how to decode it, so a proxy in between passes the bytes on as they are. The reader decodes into a buffer of
`x-azci-plain-size` bytes: a frame that decodes to more or to less is refused with one line, the size must be the
one that follows from the size of the file in the signed entry, and the digest of the plain file is checked before a file is written.
The public folder form keeps `blobs/33-<hex>` as the plain bytes; a stored form would carry its encoding as a suffix (`blobs/33-<hex>.zst`).

**Sizes.** One file is at most 1 GiB of plain bytes (`--max-file-bytes` of `azci cache store` only lowers it; a file over it is
named with its crate and size, in `--dry` too). The capacity (`max_bytes`, 2,500,000,000 set by the owner), `used_bytes`, the percent in
`x-azci-cache-fill` and the 80 and 90 percent lines all count STORED bytes (the parts as stored, the entry documents, the measurement
rows and the pool lists); the plain bytes are shown next to them.

**Reading.** The entries answer carries `x-azci-stored`: the bytes stored for each entry (files and document), in the order of the
documents. Before a reader fetches an entry it estimates the time (stored bytes over the speed measured on its last files, 8 MB a second
at first, and a round of 80 ms for each 8 parts) and leaves the entry out when that is longer than the `compile_ms` of the entry; the
crate is compiled and `azci cache summary` counts it as "skipped, slower to fetch than to compile". Parts are fetched up to 8 at a time. A
429 answer ends the fetch of the file: one line, the crate is compiled, and requests wait for 30 seconds.

## entries/<namespace>/<key>.json

One document for each signer. The signed text is the label `azci-cache-entry 1 suite 3`, then every field
that says what the entry is (the JSON is a copy of those fields), each as `name <length>:<value>`; see `entry_text` in `libs/azci/src/cache_trust.rs`. Fields:

| field | meaning |
| --- | --- |
| `format` | `2` |
| `key` | the key the entry is kept under (signed) |
| `crate`, `version` | the crate and its version (signed) |
| `target` | the target triple (signed) |
| `toolchain` | the id of the digest of the compiler program, its libraries and the `lib/rustlib` folders of the host and of the target (`rustc_toolchain.rs`); the same digest is in the key (signed) |
| `scope` | the namespace; `pool` (signed) |
| `producer` | `azci`, `rustc`, `os`, `arch`, `at_s`; `node` is always empty (signed) |
| `meta` | `profile`, `target_cpu`, `edition`, `in_files`, `in_bytes`, `cores`, `memory` (a bucket), `cpu` (a baseline), `registry` (signed) |
| `outputs` | a list of `{name, blob, size}`, at most 16 (signed) |
| `stderr` | what the compiler said, with placeholders for paths (its digest is signed) |
| `compile_ms` | what the compile took where the entry was made (signed) |
| `signer` | `{suite, key_id, sig}`: suite 3 (Ed25519 and ML-DSA-87, both must verify), the id of the key bundle, the signature set in hex |
| `verified` | how many times a hit was compiled again and gave the same files (outside the signature, since it changes later) |
| `bad` | a compile again gave other files (outside the signature) |

A reader believes an entry only when the signature verifies, the key of the signer is in the pool list, enough hosts made the
same files (`AZCI_POOL_QUORUM`, else the line `quorum N` of the pool list, else 2 as soon as its signers may be on two hosts), the scope is `pool`, and every file has the digest it
names. All of it is checked before a single file is written. A refusal is one line that names the check and the key id.

## meta/<namespace>/<day>.jsonl

One line for each compile or hit of a crate of the registry: the event, the time, the crate and version, the key, the compile
and hit times, where the hit came from, the sizes, the compiler line, the target, the AzCI version, and the `meta` of the entry.
A line holds the crate, the target, the times and the sizes. A path, git or workspace crate stays on its machine, and its name stays there. In the database a line is the row `meta_rows (namespace, day, id, line)` with the digest of
the line as `id`, so a line sent twice is stored once.

## evicted/<namespace>/<day>.jsonl

One line for each entry taken out because the database was over 90 percent of its capacity: the key, the signer, the crate and
version, the bytes, the hits and the time saved (0 until hits are counted), the time, the reason (the value of the entry and
the number of lock files that name it) and the capacity epoch. In the database the table `evicted` has these columns, and the
primary key includes the capacity epoch: an entry that was evicted is held back until `azci cache set-capacity` raises
the capacity and with it the epoch.

## The rest of the database

`settings (name, value)`: `format`, `capacity_epoch`, `quorum`, `cutoff` (the highest value of an entry evicted last), `max_bytes`
(the payload the database may hold), `used_bytes` (every command of `azci cache` that writes records it as the sum of the stored sizes in the tables, summed again each time,
so a run that was stopped half way is corrected by the next one; the Worker reads it for the fill header).
`entry_blobs (namespace, key, signer, blob)` says which files an entry names, so a file is deleted only with its last entry.
`pool_lists (serial, text, sig, stored_at)`: the lists the release key signed; the highest serial is in force.

## The pool list

A text file; its first line is its label, which is also what keeps its signature apart from any other signed file:

```
azci-cache-pool-list 1 suite 3
namespace pool
serial 2
issued 1781570000
lane required
quorum 1
signer <32 hex digits of the key id> 3 <5,248 hex digits of the public keys> host <name>
```

`lane required`: readers take only entries of the lanes `wasm` and `pin`. `azci cache pool-list text` writes the line always. `quorum N` and `host <name>` may be missing. A signer without a host counts as
one more host when a reader decides how many have to agree, and never as one more when it counts who does. `quorum 1` is the only way in which
one of several signers is enough; an azci before 0.2.1 refuses a list with a quorum line.

One `signer` line for each key, sorted by id; at most 64; all lines end with a line end and the file is plain ASCII, at most
1 MiB. The signature is the detached signature set of `azlin_sign` (suite 3) over the bytes of the file, in the domain
`azlin-install-manifest v1`: the same helper and domain that sign a release, so the person who holds the release key signs the
file with `tools/release_sign.sh FILE SIG` and `azci cache pool-list verify FILE SIG` checks it with the release public key that
the build of azci holds. The list is read from `<file>` and `<file>.sig`; a serial lower than one seen before is refused.
AzCI holds the public part of the release key; the secret key stays with the release signature script.

## Limits

| what | limit |
| --- | --- |
| an entry document | 1 MiB |
| outputs of one entry | 16 |
| one file | 1 GiB of plain bytes (`--max-file-bytes` lowers it); a reader takes at most 1 GiB |
| all files of one entry | 2 GiB of plain bytes |
| a part of a file | 1 MiB |
| signers in a pool list | 64 |
| entries of different signers read for one key | 32 |
| a quorum | 1 to 16 |
| measurement rows sent in one run | 5,000 |

## Who writes

Only the commands of `azci cache` that take `--url` and `--token`, on the machine of the owner, with the read-write token of the
database. Each has one effect: `init-schema` makes or migrates the tables, `set-capacity BYTES` sets `max_bytes`, `set-pool-list FILE`
stores the pool list (and `--quorum N` the quorum), `store` sends entries (it is the only command that does), `evict` takes the entries of
least value out, and `remove-entries` takes out those of one signer and day (`--signer ID --day YYYY-MM-DD`) or those named in a file
(`--keys-file FILE`): each goes to `evicted`, its rows of `entry_blobs` and `entries` go, the files that only removed entries name go with
it (a file that a kept entry names stays), and `used_bytes` is written in the same batch. Each flag belongs to one command.
`--token -` reads the token from one line of standard input, which keeps it out of the process list and the shell history. The Worker
reads this database with the read-only token. A reader takes entries from the shared cache. A `--dry` on `store`, `evict`
and `remove-entries` lists what would go.

## The counter database

The hits are counted in a SECOND database, with its own address and token, that holds the counters only: `hits (day, key, n)` with the primary
key `(day, key)` (`libs/azci-cache/hits-schema.sql`; `azci cache init-hits-db --url URL --token TOKEN` makes it). When the Worker answers
an entries request that found entries it adds one to the row of the key of the entry and the UTC day, after the answer, and an error of
the counter is dropped: the counter runs after the answer. A row holds the key and the day; a leaked counter token can
only edit counters. `azci cache evict --hits-url URL --hits-token TOKEN` reads the sums of the last 90 days; a daily job of the Worker
deletes the rows older than that.

## Eviction

At 90 percent of `max_bytes` the entries of least value go until 80 percent are left. The value of an entry is
`(compile_ms - hit_ms) / bytes` times the number of Cargo.lock files, given to the store with `--lockfile`, that name the crate and
version; `bytes` are the STORED bytes of the entry (its files as stored and its document) and `hit_ms` is calculated from the same
stored bytes at 10 MB a second. A tie goes to the oldest. The Worker reports the
fill (`used_bytes` against the cap) in the header `x-azci-cache-fill` of every answer; a reader prints one line when it is over 80.
