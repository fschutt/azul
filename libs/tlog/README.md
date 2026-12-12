# Trees, signatures and witnesses of a log

Every log has a tree algorithm. It is fixed when the log is made and for the whole life of the log.
New logs use algorithm 2. Algorithm 1 stays for the old logs and for a log that C2SP witnesses must follow.

| | Old log, algorithm 1 | New log, algorithm 2 |
|---|---|---|
| Tree hash | SHA-256, 32 bytes (RFC 9162) | SHA-384, 48 bytes, the same prefixes `0x00` and `0x01` |
| Checkpoint text | The C2SP text, byte for byte | The same text with the line `azlin-tree-alg 2` after the root |
| Log signature | Type `0x01` (Ed25519), or a strong type | A strong type only |
| Witness cosignature | Type `0x04`, or a strong type | A strong type only |
| Who can witness | C2SP witnesses and ours | Ours only |
| Record digest | `sha256:` | `sha384:` |
| Made with | `Log::open` | `Log::open_with(TreeAlg::NEW_LOGS, ...)` |

A strong type is a note type of suite 3: Ed25519 and ML-DSA-87 together, both required.

## What the SHA-384 tree costs

The C2SP texts `tlog-checkpoint`, `tlog-witness` and the tile format carry hashes of 32 bytes. A C2SP
witness reads a root of 32 bytes, checks proof lines of 32 bytes and cosigns with type `0x04`. It cannot
follow a SHA-384 tree. The consequences are these.

- The witnesses of a new log are ours. They hold a key of a strong suite and cosign with both halves.
- A C2SP witness can witness an old log only. That log has to stay on algorithm 1.
- No log has both properties. A log is either a SHA-384 log with our witnesses or a SHA-256 log that C2SP
  witnesses can follow. The choice is made once, when the log is made.
- Nothing converts a log. A log of algorithm 1 that wants algorithm 2 is a new log with a new origin.

The code keeps the two apart.

- A checkpoint of algorithm 2 is signed by a strong key only. A signer that is not strong is refused
  (`SignError::NeedsStrongKey`).
- A policy checks a checkpoint of algorithm 2 under a strong log key only (`PolicyError::LogKeyNotStrong`).
  A cosignature of type `0x04` on such a checkpoint is not looked at, so it is never one vote of the
  quorum.
- A witness cosigns a checkpoint of algorithm 2 only when the log key and its own key are strong
  (`WitnessRefusal::NeedsStrongKey`). A key of type `0x04` refuses to cosign it (`SignError::NeedsStrongKey`).
- A witness fixes the algorithm of a log with the first checkpoint it cosigns. Another algorithm later is
  refused (`WitnessRefusal::TreeAlgorithmChanged`). A monitor raises `Alarm::TreeAlgorithmChanged`.
- A log refuses a record whose digest is not of its tree algorithm (`LogError::DigestAlgorithm`).

## What a verifier does with a new log

- A verifier of this build reads the line `azlin-tree-alg 2`, takes a root of 48 bytes and checks the proof
  with SHA-384. A policy that holds a log key of type `0x01` refuses with `PolicyError::LogKeyNotStrong`.
- A verifier that knows algorithm 1 only reads a root of 48 bytes in a place for 32 and refuses with
  `CheckpointError::RootLength`. It also has no key of a strong type, so it finds no signature of the log.
- An algorithm id that the build does not know is refused with `CheckpointError::UnknownTreeAlgorithm`.
  The algorithm is never guessed from the width of the root.
- A C2SP witness refuses the request. Its proof lines and its root are 32 bytes.

## The two signatures

The checkpoint of a new log carries two signatures of the log key, Ed25519 and ML-DSA-87. A verifier
needs both. They are written as one signature line of a strong type. The payload of the line is the
signature set of the suite: a header and one record for each half, in the order of the suite.

The crypto audit of 2026-12-09 asks for two signature lines. One line is the safer form.

In a note, every line is a signature on its own. A line that holds only the Ed25519 half is a valid line.
A relay could strip the ML-DSA line and leave a note that a verifier with only the Ed25519 key accepts.
Nothing in the note format ties two lines together. In one line the halves cannot be taken apart.

- The key hash and the verifier key name the bundle of both public keys, so one line has one key.
- The set must have the exact length of its suite and the suite of its key. A half cannot be cut off or
  added.
- The records must be the components of the suite, one each, in the order of the suite. A swap of the two
  halves is refused. One signature has one form.
- Each half signs a text that names the suite, the domain and the algorithm, version and key id of both
  halves. A half cannot be moved to a weaker suite or to another place.
- The verifier checks every half. One bad half is a bad signature of the whole note.

The tests `strong.rs` and `trees.rs` strip either half, swap the halves, change the suite and change the
length.

## Limits

Every size limit follows the widest hash and the largest signature set of the registry. A request holds at
most 63 proof lines and a bundle at most 64 path lines. A line is at most 64 characters, the base64 of a
hash of 48 bytes. `max_request_bytes()`, `max_bundle_bytes()` and `max_note_bytes()` give the limits. A text
over a limit is refused with a typed error before it is decoded.
