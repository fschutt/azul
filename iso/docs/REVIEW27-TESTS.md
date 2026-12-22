# REVIEW27's findings and their regression tests (REGRESS27)

One regression test per finding of REVIEW27, the production-bar review of storage v1 (R01-R46, 2026-10-29). Each
reproduces the failure REVIEW27 describes, at the lowest level that shows it: a chaos scenario on a process-mode
stack where the failure is visible end to end, an integration test with the store's fault layer where a crash point
or an interleaving has to be forced, a unit test for pure logic.

A test of a finding that is still **open** is recorded as a known open bug, so main stays green:

- Rust tests: `#[ignore = "RNN open: <what is wrong>"]`, named `rNN_<what>`, in `crates/azinit/src/s3d/review27/`
  (each file is a child of the module whose internals it needs). Run one with
  `cargo test -p azinit --features dev rNN_ -- --ignored`.
- Chaos scenarios: the store catalogue's `rNN-*` rows (`crates/azctl/src/ctl/testing/chaos_v1/review27.rs`, and
  `review27_offsite.rs` for the restore). An open one is listed in `OPEN` there: `--scenario` reports it pending
  ("pending: needs the RNN fix (RNN open: ...)") without bringing a stack up, and the catalogue counts it apart
  from the failures. Run one anyway: `AZLIN_CHAOS_RUN_OPEN=rNN ONLY=<scenario> tests/chaos-catalogue.sh review27 0 1`
  (from iso/; `review27` is the store catalogue's `rNN-*` rows alone, and `store` runs them too).

**A fix lane** removes the marker (the `#[ignore]`, or the scenario's row in `OPEN`) in the commit of its fix,
and moves the row below to fixed.

Many findings were fixed while their tests were written (2026-10-29, the fix lanes worked from REVIEW27 at the same
time); their tests run as normal tests and guard the fix. Their RED could not be shown on a build without the fix
any more. Nothing here was compiled when it landed (the owner's compile freeze). The final compile (INTEGRATE27,
2026-10-29) ran them: every Rust test here passes (R02's compaction half needed d4cd390c; R10, R22 and R26's
tests asked for what the code never did and were corrected in e99e677a); the chaos rows run on its release
build with `tests/chaos-catalogue.sh review27 0 1`.

| R | level | test | status |
|---|---|---|---|
| R01 | chaos | `r01-meta-disk-unmounted` (stage 0 without the metadata SSD: 20 objects, a restart with azlin-data0 unmounted, writes, a restart with it back) | fixed by d8f30fa8 (the group stays on the disks that hold it, mirrored, and a node never founds a second one) and 178f26fb (the disklife guard); the SSD is provisioned and mounted by its label since c4e1db75 (NODEFRONT27: `node provision` / `node move` / `node replace --meta-disk`, init mounts `azlin-meta`, s3d uses `[meta] dir` only when something is mounted there) |
| R02 | integration | `store::shard::review27::r02_an_index_restored_from_a_copy_older_than_a_compaction_still_reads_every_shard` | shard index half fixed by 4658fff4 |
| R02 | integration | `pg::compact::review27::r02_after_a_compaction_the_index_copy_names_no_deleted_volume` | compaction half fixed by 706747fe and d4cd390c (the final compile found the copy still naming the old volumes: it is refreshed again once they are gone) |
| R03 | chaos + azctl | `r03-later-server-leads` (stage 1': a PUT and a multipart upload through every server, while n1 leads and with the leadership moved to a later server); `ctl::control::cluster_keys_tests` (a cluster in two blocks, the control database faked by the stand-in: each server holds and opens both blocks' buckets, keys and block secrets, stamps their quota and sees a lockdown) | fixed by 78fdf443 (`server add` puts a cluster's later servers into its block; `dev add-server` since 897dc7c9), and at the root since: the control poll loads every block of the cluster |
| R04 | integration | `raft::review27::r04_a_raft_core_stopped_by_a_full_log_disk_serves_again_once_it_has_space` | fixed by abd59771, 54951a79 (the `/health` half needs a whole node: `meta-ssd-full`) |
| R05 | chaos | `r05-fd-shortage` (soft NOFILE 256, 400 idle clients) | fixed: the disks' half 6d1761e9, d495deb9; the limit raised at start by init and s3d (e3110c62) |
| R06 | integration | `store::shard::review27::r06_a_shard_found_unsynced_after_a_crash_is_never_receipted_before_it_is_synced` | fixed by 4408de9b |
| R07 | chaos | `r07-disk-fails-elsewhere` (stage 1', a disk of n2 fails, no `map apply`) | fixed by e83f6168 |
| R08 | integration | `pg::review27::r08_orphan_shards_of_a_failed_write_are_not_counted_lost` | fixed by 680aeddb |
| R09 | chaos | `r09-scrub-with-a-lost-chunk` | fixed by 2f5a18b8 |
| R10 | unit | `meta::db::review27::r10_a_repeated_session_open_is_answered_as_the_first`, `r10_a_repeated_multipart_complete_is_answered_as_the_first` | fixed by 8a188db8 |
| R11 | integration | `pg::review27::r11_a_full_disk_gets_its_space_back_from_volumes_without_live_shards` | fixed by 706747fe |
| R12 | chaos | `r12-dense-drain-rate` (a 200 ms disk drained at 5 shards/s or more, no `shard_forgotten`) | fixed by b3cfd04c and drop_moved (897dc7c9); `drain-on-latency` too |
| R13 | integration | `offsite::review27::r13_purges_after_a_quiet_month_all_reach_the_copy` | copier half fixed by 73fdbb06 |
| R13 | integration | `offsite::review27::r13_purges_after_a_quiet_month_the_copier_missed_all_reach_the_copy` (the cleanup and the new purges while the copier is down) | schema half fixed by 5ef50fe0 |
| R14 | chaos | `r14-three-disks-die-with-uncopied` (lost chunks of versions the copy lacks: since R08's fix garbage no longer reaches the off-site repair) | fixed by 772e04c4, 309605cd |
| R15 | chaos | `r15-offsite-restore-under-writes` | fixed by 1c52411f |
| R16 | integration | `offsite::review27::r16_a_snapshot_upload_cut_off_leaves_no_torn_snapshot_in_the_copy` (and the restore takes the newest whole one) | fixed by ab957c88 |
| R17 | integration | `offsite::review27::r17_a_version_the_target_refuses_is_set_aside_and_later_ones_copy` | fixed by d19f75ef |
| R18 | integration | `offsite::review27::r18_a_set_aside_version_is_not_uploaded_again_every_round` | fixed by d19f75ef |
| R19 | chaos | `r19-blackholed-server-reads` (stage 1', a server frozen by SIGSTOP, a 64 MiB read) | fixed by 1d4e996a |
| R20 | integration | `ingest::review27::r20_a_ranged_read_does_not_wait_out_a_hung_data_disk` | fixed by 4d9e5c8e |
| R21 | integration | `ingest::review27::r21_a_stale_map_answer_refreshes_the_map_instead_of_failing_the_write` | fixed by d81de066, 6a918077 |
| R22 | unit | `meta::db::review27::r22_an_uploads_head_is_read_without_its_parts_chunk_lists` | fixed by a74e7967 |
| R23 | chaos | `r23-isolated-leader-holds-puts` (stage 1', every cluster call blackholed, a PUT to the leader) | fixed by 5e03a18b |
| R24 | chaos | `r24-stalled-readers` (32 GETs of 32 MiB that stop reading for 150 s) | fixed: a 60 s write deadline per connection and per GET piece, a node-wide read bound (d090dc2d) |
| R25 | integration | `pg::review27::r25_no_compaction_while_another_servers_disk_of_its_groups_is_down` | fixed by 706747fe |
| R26 | chaos | `r26-restart-mid-backfill`; engine companion `pg::review27::r26_a_restart_mid_rebalance_does_not_count_moved_chunks_as_lost` (its old disks draining, e99e677a: an `Out` disk is gone) | fixed by 56e32614 |
| R27 | integration | `store::shard::review27::r27_one_disk_slow_to_open_does_not_keep_the_others_closed` | fixed by 42493f5d |
| R28 | integration | `meta::logstore::review27::r28_a_copy_that_failed_one_write_catches_up_without_a_restart` | fixed by ae9ac489 |
| R29 | unit (source) | `review27::r29_the_propose_rpc_refuses_leader_only_entries_from_a_peer` | fixed: the propose arm refuses them from a peer (0718b99c) |
| R30 | unit | `store::shard::writer::review27::r30_a_batch_of_tiny_shards_never_writes_more_than_the_tail_clear_between_two_syncs` | fixed by 8e67d528 |
| R31 | integration | `store::shard::review27::r31_an_index_that_cannot_be_opened_for_a_passing_reason_is_not_moved_aside` | fixed by 19dee1fa |
| R32 | integration | `store::shard::review27::r32_a_failed_disk_that_hangs_does_not_hold_up_reads_the_other_disks_answer` | fixed by 29b5f80b |
| R33 | integration | `store::shard::review27::r33_a_volume_left_empty_by_a_crash_at_its_creation_is_not_appended_to_unallocated` | fixed by 5a5cb50c |
| R34 | chaos | `r34-burnin-before-the-map` | fixed by 78e991a7 |
| R35 | integration | `meta::sm::review27::r35_a_failed_snapshot_install_keeps_the_old_meta_db` | fixed by abd59771 |
| R36 | unit (source) | `meta::sm::review27::r36_every_meta_rename_is_followed_by_a_directory_sync` | fixed by b3c73b5d |
| R37 | integration | `raft::review27::r37_a_voter_that_lost_its_log_grants_no_vote_before_an_election_timeout` (asks `RaftNode::vote`, as `/raft/vote` does) | fixed by 2b718559 |
| R38 | unit | `meta::db::review27::r38_a_value_that_does_not_encode_is_an_error_not_a_panic` | fixed by 0659d24e |
| R39 | unit (source) | `review27::r39_an_unknown_length_put_opens_a_session_sized_for_5_gib_at_most` | fixed by f5abb8f3 (5 GiB cap: 1280 chunk ids) |
| R40 | integration | `pg::review27::r40_a_full_home_is_not_pushed_to_once_per_stray_and_errors_stay_bounded` | fixed by 9c1e680c |
| R41 | integration | `offsite::review27::r41_a_huge_listing_is_cut_off_at_its_cap` | fixed by 0de37fd3 |
| R42 | integration | `offsite::review27::r42_the_copy_of_a_multipart_object_carries_a_hash_to_check_it_by` (the copier's half; the restore's check: `offsite::tests::a_restore_checks_the_bytes_against_the_chunk_hashes_of_the_sidecar`) | fixed by 3777c8b8 |
| R43 | integration | `offsite::review27::r43_a_torn_cursor_in_the_copy_does_not_stop_the_copier` (a cursor write cut off keeps the last whole one; a torn plain cursor starts the copy again) | fixed by fb27c028 |
| R44 | chaos | `r44-offsite-restore-in-parallel` (60 objects over a 300 ms target; the node's timer and the harness's clock), `r44-offsite-restore-many-objects` (50 000 objects of one bucket, the node's RSS sampled each second within 256 MiB of its RSS before, or within 128 MiB of what the same node reached while clients wrote the same objects) | fixed by ee5c1fe6 (parallelism); memory: a13fe0e0 reads a bucket's sidecars 8 at a time, a bucket's sidecars are still held at once |
| R45 | chaos | `r45-disk-changes-while-turso-down` | fixed by 7de24ce8 |
| R46 | chaos | `three-disks-die`'s two checks that could not fail now wait for a pass with lost groups | fixed by 0e67a5e4 (CHAOS27) |

Test paths are under `azinit::s3d::` for the Rust tests. "unit (source)": the code it checks needs a whole node, so
the test reads the source (as `util::safe_fs`'s test does): it passes once the code names the refusal (R29), syncs
the directory after each rename (R36), or passes the 5 GiB cap (R39).

## Where REVIEW27 was not exact

- R39: 5 TiB (`MAX_OBJECT_SIZE`) gives 1,310,720 chunk ids, not 1,192,093 (that is 5 TB); f5abb8f3 passes
  `MAX_PUT_SIZE` (5 GiB, 1280 ids) since.
- R38: nothing the state machine stores today fails to encode; the panic needs a value postcard refuses (the test
  makes one). A robustness finding.
- R04: before B02 (fbc9c58a) an apply error became `RaftResponse::Error` and the core went on, so a full meta.db
  alone did not stop it; a failed log append did. Since B02 both do.
- R03: a cluster stays in one block by default (78fdf443: `server add` without `--block` joins the block of the
  cluster's servers), and REVIEW27's root fix is in too: a node's control poll loads the buckets, long-lived keys,
  shares, revocations, link blocks and block secrets of every block a server of its cluster map stands in
  (`ControlSnapshot::cluster_blocks`, each block row signed), and every map publish seals each such block's key to
  the map's servers that lack it (`Ctl::seal_cluster_keys`; a replace rekeys the cluster blocks the lost node held).
  So a cluster spread over blocks (`--block`, or stage 1' clusters from before 78fdf443) has its leader stamp the
  quota of every bucket, and every server front S3, run the lockdown's delete pause, the share writes and the
  retention ticks for all of them, whichever block leads.
- R14: since R08's fix (680aeddb) a purged chunk is an orphan, not a lost chunk, so garbage no longer starves the
  off-site repair; lost chunks of versions the copy lacks (inside the copier's lag, set aside) still do.
