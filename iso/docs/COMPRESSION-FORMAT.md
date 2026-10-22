# AzDrive compression format (azlin-compress)

AzDrive compresses every file on the client, before it encrypts it (D17). The server only ever
stores ciphertext. This page specifies the bytes `iso/crates/azlin-compress` writes. It covers
the per-segment codec bytes (the same table AZL1 uses), the whole-file transforms, the shipped
dictionaries, and the standalone AZC1 container.

## The rule: decoders forever

A file written today must still open in twenty years. So:

- Every format version, transform id and version, codec byte and dictionary id that a released
  build ever **wrote** is decoded by every later build. Decoders are never removed.
- A writer may stop writing something. A reader never stops reading it.
- Dependencies that produce stored bytes are pinned exactly (`lepton_jpeg = "=0.5.8"`,
  `zstd = "=0.13.3"`). Moving to another Lepton version needs either a proof that the new
  version decodes every stream the old one wrote, checked against the golden files, or a new
  transform version that keeps the old crate as a second, renamed dependency.
- A shipped dictionary file is never changed. A better dictionary gets a new id; the old one
  stays in `dicts/`.
- `tests/golden.rs` decodes containers that earlier builds wrote (`tests/golden/`) and checks
  them byte for byte. A change that breaks one of them breaks the build.
- What a reader does not know (a newer version, flag, transform, codec or dictionary) it refuses
  **by name** (`Error::Unsupported`). It never guesses and never skips.

## Segment codec bytes

A file, or a transform's output, is cut into segments (1 MiB by default). Each segment is stored
with its codec byte first:

| byte | codec | the data after the byte |
|---|---|---|
| 0 | stored | the segment as it is |
| 1 | zstd | one zstd frame, any level (1 to 19), no dictionary |
| 2 | brotli | one brotli stream, any quality, window 2^16 to 2^24 |
| 3 | reserved (JPEG XL) | never written; refused by name |
| 4 | zstd with a shipped dictionary | the dictionary id (u16 little endian), then one zstd frame |
| 5 to 254 | free | refused as a newer version |
| 255 | end of the segments (AZC1 only) | the end record |

A compressed segment is kept only when it is at least 5 % smaller than the segment. Otherwise it
is stored. The writer decodes every compressed segment and compares it with the input before it
keeps it.

Bytes 0, 1 and 2 mean exactly what they mean in AZL1 (azul-storage `crypto/codec.rs`) today. AZL1
takes byte 4 over unchanged.

## Shipped dictionaries

| id | kind | file | trained on |
|---|---|---|---|
| (filled in by the dictionaries unit) | | | |

Small text files (up to 128 KiB) try their kind's dictionary as a third candidate, next to plain
zstd and brotli. The smallest of the three is kept. Dictionaries are trained on public corpora
only (see the crate README) and contain nothing from any user's drive.

## Transforms

A transform rewrites the whole file into a stream that compresses better, and back, bit for
bit. It runs before the file is cut into segments.

| id | version | transform | status |
|---|---|---|---|
| 0 | 0 | none | written |
| 1 | 1 | JPEG images through Lepton (`lepton_jpeg` 0.5.8) | written |
| 2 | - | reserved: deflate reconstruction (PDF, ZIP, PNG, gzip) | never written; refused by name |

The writer keeps a transform only after it has decoded the transform's output and compared it
with the input. On any error, mismatch, time budget or memory cap, the file goes through with
no transform.

### Transform 1, version 1: JPEG (Lepton)

The transformed stream is a list of records (integers little endian):

```text
0x00 literal   u32 length, then that many bytes, copied as they are
0x01 lepton    u32 length of the JPEG, u16 width, u16 height, u32 length of the Lepton data,
               then the Lepton data (lepton_jpeg's format)
0xFF end       nothing may follow
```

The records cover the file from its first byte to its last. A JPEG file is usually a single
Lepton record. A second picture that phones append (a gain map or a depth map) gets its own
record. A PDF, Office, ZIP or camera RAW file is a run of literals, with a Lepton record for each
embedded JPEG of at least 16 KiB.

The decoder refuses a record before it allocates for it:

- when the record would take the decoded file past the cap (`max_decoded_len`);
- when width x height is over the pixel cap (`max_jpeg_pixels`, 26 million by default).

It also passes width, height and length to Lepton as hard limits, and checks that the JPEG it
gets back has exactly the length the record says.

Lepton's output is dense, so the segments of a JPEG file are stored without a trial. A container
file (PDF, Office) is compressed per segment as usual.

## The AZC1 container

AZC1 is the standalone form: one file in one byte string. The tests, the fuzzers and `estimate`
use it, and so can any caller that does not have AZL1's framing. AZL1 objects do not use AZC1.
They carry the transform id in their sealed info and the codec byte in each sealed segment (see
the integration plan).

```text
[header]                                   all integers little endian
   0  4  magic "AZC1"
   4  1  format version (1)
   5  1  flags (0; a set bit is a newer version's)
   6  1  transform id
   7  1  transform version
   8  4  segment size: transformed bytes per segment (1 KiB to 16 MiB)
  12  2  length of the transform's parameters (0 in version 1), then the parameters
[segments], each:
   0  1  codec byte (0, 1, 2 or 4)
   1  4  its transformed bytes: the segment size; less in the last segment; never 0
   5  4  its stored bytes: equal for codec 0, fewer for the others
   9     the stored bytes
[end]
   0  1  0xFF
   1  8  transformed length (the sum of the segments' bytes)
   9  8  original length
  17 32  BLAKE3 of the original
```

The lengths and the hash come last, so a stream can be written in one pass. A decoder:

- checks the header and refuses unknown versions, flags, transforms and parameters by name;
- checks each segment's lengths before it allocates (at most one segment, 16 MiB);
- decodes the transform from the segments as they come;
- at the end, compares the transformed length, the original length and the BLAKE3 of what it
  produced with the end record.

A damaged container is therefore an error, never other bytes. Bytes after the end record are an
error too.

## Version history

| date | what changed |
|---|---|
| 2026-10-22 | AZC1 format version 1; codec bytes 0, 1, 2, 4; transform 1 version 1 (Lepton 0.5.8) |
