# Shard store v2: what to measure on the stage-0 box (P0)

The shard store (`crates/azinit/src/s3d/store/shard/`) has knobs whose right values depend on the
real disks. This is the list to run on the rented Dell T640 (12 x 16 TB SATA HDD, 240 GB SSD,
10 Gbit/s) before the defaults are fixed. Every number goes into a table with the disk model, the
kernel and the date.

None of it has run yet: the server is not rented, and its hardware profile (`t640-x86-v4-xfs12disk`) is a
draft until it is captured on the machine ([../STATUS.md](../STATUS.md) §3.2). Until then the defaults are the estimates of planning/architecture.md §2.13, §2.15 and §2.17.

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

## 6. Memory: the budget, the object cache and the kernel

The OS and s3d need about 30 MB; the box has 64 to 128 GB. s3d puts the rest to work for reads
(`crates/azinit/src/s3d/memory/`).

### The budget

At start s3d splits `MemTotal` once and logs it (`memory budget: ...`, target `azlin::memory`):

- **Reserve**: the kernel, init and s3d's base (512 MiB plus 1/32 of the RAM), the free-page floor
  init sets (below), every S3 and cluster connection (64 KiB each), the heals', scrub's and
  compaction's chunks (256 MiB), each disk's reader buffers (4 threads x 4 MiB) and write queue
  (64 MiB), and as many PUTs (24 MiB each) and GETs (28 MiB each) as the node admits write slots
  (one per 64 MiB of RAM, at most 256). Unused, all of it serves as page cache.
- **Index caches**: 5 % of the rest, as SQLite's page cache per index connection (three per disk:
  the store's, a scrub's, a compaction's), 16 to 256 MiB each. That holds every interior page of a
  16 TB disk's index and its hot leaves; the kernel's page cache keeps the rest of the file
  (`mmap_size` stays 0: a vanished disk must never SIGBUS the node).
- **Object cache**: half of what is left.
- **Page cache headroom**: the remainder. Shard reads go through the page cache (`FADV_RANDOM`, no
  read-ahead), so it also holds the shards the object cache does not.

| RAM | reserve | index cache per connection (all) | object cache | page cache headroom |
|---|---|---|---|---|
| 4 GiB VM, 3 disks | all of it | 16 MiB (144 MiB) | 128 MiB (1/32 of the RAM, borrowed) | 0 |
| 64 GiB, 12 disks | 17.2 GiB | 66.6 MiB (2.3 GiB) | 22.2 GiB | 22.2 GiB |
| 128 GiB, 12 disks | 19.5 GiB | 154 MiB (5.4 GiB) | 51.6 GiB | 51.6 GiB |

In process mode (several nodes on one machine) each node keeps at most 128 MiB of object cache.

### The knobs: node.toml `[memory]`

```toml
[memory]
object_cache_bytes = 0              # 0 is off; else a size in bytes. Default: from the budget
object_cache_percent = 50           # its share of the free budget after the index caches, at most 90
index_cache_mib = 128               # SQLite page cache per index connection. Default: from the budget
reserve_bytes = 17179869184         # replaces the computed reserve
available_floor_bytes = 2147483648  # the pressure guard's MemAvailable floor. Default: RAM/32, at least 256 MiB
```

### The object cache

- **What it holds**: chunk bytes as client GETs read them, in 64 KiB blocks: the block an encrypted
  drive reads from a pack object, and the block the shards' own checks cover. A range GET reads the
  block-aligned span it misses in one read. A hit skips the shard reads, their checks and, for a
  degraded chunk, the parity decode. Writes never touch it: a PUT is synced before it is
  acknowledged, exactly as without it. The off-site copy reads through it but admits nothing.
- **Never stale**: a block's key is its chunk's id (drawn once per write), a placed chunk's BLAKE3
  and the block's index. An overwrite's or a delete's next GET reads the new meta first, which
  names other chunks or none (404). The state machine still tells the cache of every applied
  entry: Put, Commit, Delete and MultipartComplete give their name's blocks back, a bucket purge
  and a restore those under them, a moved piece of a block chunk its chunk; an installed snapshot
  clears it.
- **Never corrupt**: each block keeps the BLAKE3 of its bytes, checked on every hit; a mismatch is
  dropped, counted (`corrupt`) and read from the disks.
- **Fair between drives**: the server sees ciphertext under random keys (D17); the one thing it
  knows of a read's owner is the bucket (the drive). Each bucket's blocks form a share, and room is
  always taken from the share that holds the most. A drive streaming a lot evicts its own blocks;
  a share may borrow what others leave unused and gives it back as soon as they read.
- **Disk time saved per byte**: an HDD read costs a seek (about 8 ms) whatever its size. Each block
  carries the cost of the read that brought it in, in seeks per MiB (data shards touched plus bytes
  at 200 MB/s): a pack block read by range is one seek per 64 KiB, a small object four seeks (its
  four data shards; small objects are 4+2 coded like everything else) for a few KiB, a chunk of a
  large sequential read four seeks for 4 MiB. Eviction is GreedyDual-Size-Frequency: the block with
  the lowest `clock + hits x cost per MiB` goes and the clock rises to it, so blocks nobody reads
  age out. A new block displaces a block of a share over its fair part only when it is worth at
  least as much, its earlier hits remembered, so a large object read once admits nothing over hot
  pack blocks and small objects; read again and again, it gets in. Hit counts halve every eight
  events per entry.
- **Memory pressure**: every 2 s a guard reads `MemAvailable` and, with `CONFIG_PSI`,
  `/proc/pressure/memory`. Tight (below twice the floor, or PSI `some avg10` from 2 %): the cache
  admits nothing and does not grow. Critical (below the floor, or PSI from 10 %): it sheds half its
  bytes at each look. It returns to its budget only from three times the floor and PSI under 1 %.
  The kernel reclaims page cache on its own; the object cache is s3d's heap, so the guard is what
  keeps it from ever being the reason for an OOM.

### The kernel's settings (init, scaled to the RAM)

| setting | 4 GiB | 64 GiB | 128 GiB | why |
|---|---|---|---|---|
| `vm.min_free_kbytes` | 16 MiB | 256 MiB | 512 MiB | network buffers are allocated where nothing can be reclaimed; a 10 Gbit burst needs pages ready |
| `vm.watermark_scale_factor` | 100 | 100 | 100 | kswapd reclaims from 1 % above the floor, so bursts do not stall s3d in direct reclaim |
| `vm.vfs_cache_pressure` | 50 | 50 | 50 | keep XFS's inodes and dentries, small and needed by every read |
| `vm.dirty_background_bytes` | 64 MiB | 256 MiB | 512 MiB | writeback starts early and steady |
| `vm.dirty_bytes` | 512 MiB | 2 GiB | 4 GiB | above the 12 write queues (768 MiB), bounded; s3d syncs every batch, so the data-loss window does not change |
| transparent huge pages | never | never | never | the cache's bytes are its memory; khugepaged would add memory the budget does not see |

No `vm.swappiness`: the kernel has no swap (`CONFIG_SWAP=n`). XFS stays mounted
`noatime,logbsize=256k`; its defaults (`inode64`, 8 log buffers) already suit metadata caching.

### The numbers, and sizing from the hit ratio

`/admin/status` (`curl -sk -H "Authorization: Bearer $TOKEN" https://<node>:9100/admin/status`):

- `memory`: the budget as computed (`reserve`, `free`, `index_cache_kib`, `object_cache`,
  `page_cache`, `available_floor`).
- `object_cache`: `budget`, `limit` (lower under pressure), `bytes`, `blocks`, `hits`, `misses`,
  `hit_ratio`, `hit_bytes`, `miss_bytes` (bytes read from the disks), `byte_hit_ratio`,
  `rejected` (admissions turned away as worth less), `evictions`, `invalidations`, `corrupt`, and
  `drives`: the busiest buckets' `bytes`, `hits`, `misses`, `hit_ratio`, `admitted`, `rejected`,
  `evicted`. Counters only: object keys are never shown or logged.
- `memory_pressure`: `level` (`normal`, `tight`, `critical`, or `unread` while the node cannot read
  how much memory it has left), `mem_available`, `mem_not_read` (why there is no number),
  `unread_since`, `psi` (`read`, `not_counted` by this kernel, `not_read`), `psi_some_avg10`,
  `pressured_looks`, `available_floor`. A node whose level is `unread` begins no transfer of more
  than 4 MiB and admits no more to the object cache; what runs goes on, and the alert
  `memory-unread` tells the operator.

How to size it: take two status readings an hour apart under real traffic and compare the
deltas. A `hit_ratio` that keeps rising when `object_cache_percent` goes up (with `evictions`
high) means a larger cache pays; a flat `hit_ratio` with `bytes` well under `limit` means the
working set fits already, and the RAM is better left to the page cache. A drive with a low
`hit_ratio` and high `evicted` is streaming: expected, and it costs the others nothing.
`pressured_looks` above zero means the reserve is too small for the load: raise `reserve_bytes`.
`corrupt` above zero is a RAM fault: check the ECC counters (EDAC) at once.

### NEXT on the box

1. Read-heavy warp with the cache on, then off, same data: `azctl test warp --mode get --duration 5m`
   (1 MiB objects, 16 clients), then `[memory] object_cache_bytes = 0` in node.toml, restart s3d,
   and the same run again. Expected: GET throughput up and p99 down with the cache on;
   `object_cache.hit_ratio` near 1 once warp's objects fit; the disks' reads (`iostat -x 5`) near 0.
2. Small reads: a drive's pack reads (`local/fullsim-drive.sh --pack-files 5000`, read twice):
   that drive's `hit_ratio` in `object_cache.drives` on the second read.
3. Fairness: two drives at once, one streaming large files (warp `--obj.size 64MiB` on its bucket),
   one reading packs; the pack drive's `hit_ratio` must not drop when the stream starts.
4. Pressure: `stress-ng --vm 1 --vm-bytes 90%` beside a warp run: `memory_pressure.level` goes
   tight or critical, `object_cache.bytes` falls, no OOM kill in `dmesg`; `normal` again after.
5. Record `free -m`, `/proc/meminfo` and the status's `memory` on the real box in the table above.
