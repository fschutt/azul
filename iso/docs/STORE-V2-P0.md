# Shard store v2: what to measure on the stage-0 box (P0)

The shard store (`crates/azinit/src/s3d/store/shard/`) has knobs whose right values depend on the
real disks. This is the list to run on the Rack Rental T640 (12 x 16 TB SATA HDD, 240 GB SSD,
10 Gbit/s) before the defaults are fixed. Every number goes into a table with the disk model, the
kernel and the date.

None of it has run yet: the server is not rented, and its kernel target does not exist yet
([../NEXT.md](../NEXT.md)). Until then the defaults are the estimates of monetization5 §5.7, §7 and §9.2.

## Setup

- Data disks: `mkfs.xfs -m crc=1,finobt=1,reflink=0 -K`, mounted `noatime,logbsize=256k`,
  `mq-deadline`, `read_ahead_kb=128` (init's `DATA_QUEUE`). The index files on the SSD.
- Write cache: record `hdparm -W /dev/sdX` (or `sdparm --get=WCE`) per disk, and whether the
  controller passes flushes through (HBA mode, not PERC "non-RAID").
- Raw numbers with `fio` first (no s3d running), then the store end to end through the shard RPCs
  (`azctl` or a small client driving `/rpc/shard/*` from a second machine at 10 Gbit/s).

## 1. Raw disk, per disk and all 12 at once

| what | fio | why |
|---|---|---|
| sequential write and read, 1 MiB blocks | `--rw=write/read --bs=1M --direct=1 --size=50G` | the ceiling for appends, scans and rebuilds |
| random 1 MiB reads, queue depth 1, 4, 16 | `--rw=randread --bs=1M --iodepth=N --ioengine=libaio --direct=1` | whole-shard reads; picks the reader threads per disk |
| random 64 KiB and 4 KiB reads, queue depth 1, 4, 16 | as above with `--bs=64k` / `4k` | range reads of packed small files (one 64 KiB block) |
| the same random reads buffered, with `--fadvise_hint=random` and without | `--direct=0` | FADV_RANDOM against read-ahead |
| `read_ahead_kb` 128 against 4096 | buffered random 1 MiB and 64 KiB reads | confirms the 128 KiB change |
| `fdatasync` latency per batch size: 64 KiB, 1 MiB, 8 MiB, 16 MiB | `--rw=write --bs=<size> --fdatasync=1` | sets the batch window (5 ms / 8 MiB now) |
| the same with the drive's write cache off | `hdparm -W0`, then again | Ceph saw lower commit latency on HDDs with it off |
| the same into fallocate'd (unwritten) extents against pre-zeroed ones | a 4 GiB file made with `fallocate` vs `dd if=/dev/zero` | every batch's first write into unwritten space forces an XFS log write |
| the same on the SSD | | the index and the metadata group's log live there |

## 2. Writes through the store

Shards of 1 MiB (4+2 of 4 MiB chunks) and a mix with small ones (the beta's size mix when known).

- Receipts per second and MB/s per disk and for all 12, p50 / p99 time from request to receipt.
- Batch window 5 ms / 8 MiB (default) against 10 ms / 16 MiB (`writer.rs` uses the v1 constants
  `COMMIT_WINDOW`, `COMMIT_BYTES`).
- `queue_bytes` 64 MiB (default) against 16 and 256 MiB: busy answers per minute under a burst, RSS.
- `preallocate` on (fallocate) against off; `volume_bytes` 4 GiB against 1 GiB.
- Memory: RSS of s3d with 12 disks under full write and read load (the bound per disk is the write
  budget, the reader threads' buffers and the index cache).

## 3. Reads through the store

- Whole 1 MiB shards, random over a full disk: `read.threads` 1, 2, 4, 8 per disk (requests in
  flight to the disk), against fio's queue depths above.
- 64 KiB block reads (range reads of 10 KB files in pack objects): reads/s per disk and p99.
- The elevator: many waiting reads with `read.threads` 1 against 4; `MERGE_GAP` 0, 32 KiB (default),
  128 KiB (`reader.rs`); how often reads merge (`ReadStats.merged`).
- `read.direct` (O_DIRECT) against the page cache: throughput, CPU, and what happens to the index's
  hit rate in the page cache under cold shard reads.
- Sequential object streams with and without `ShardStore::prefetch` (FADV_WILLNEED) for the next
  chunks.
- io_uring against the pread threads (needs a crate; only if the pread numbers fall short).

## 4. The index

- Bytes per shard row (expected about 170 B with the 64-byte block table of a 1 MiB shard); size of
  a full disk's index.
- Lookups per second on the SSD, and on an HDD with the index in the page cache (never mmap: a page-in from a vanished disk is SIGBUS for the whole node).
- `VACUUM INTO` copy time and size for a full disk's index (`ShardStore::copy_index`, planned
  hourly).
- Rebuild from the needles of a full 16 TB disk: the walk reads every needle header (about one per
  MiB), so expect about the time of a sequential read of the disk (a day); measure it once, and the
  restore from the copy plus the catch-up of an hour of writes.
- Catch-up after `kill -9` of s3d under write load (time to open each disk).

## 5. Crashes

- `kill -9` of s3d under write load: covered by the test
  `s3d::store::shard::tests::kill_9_during_group_commits_loses_no_receipted_shard`; repeat on the box.
- Power cut (iDRAC power off) under write load, write cache on and off: every receipt printed by the
  client before the cut must have its shard after the boot. This is the case the process kill does
  not cover (the drive's cache and the order of writes reaching the platter).
