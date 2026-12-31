//! The admin documents' wire form (src/admin_doc.rs): what the node writes reads back as the
//! same value, a failed restore is never a passing one, and a field the type does not have is
//! refused (the tests build with `deny_unknown_fields`).

use serde_json::json;

use crate::admin_doc::*;
use crate::time_doc::{
    ClockSaid, ClockState, Deletions, EntryTimes, OtherClock, ServerAnswer, TimeCheck, TimeServer,
};
use crate::units::{ByteSize, Days, Millis, Secs, UnixSecs};

fn report(done: u64, total: u64, kept: u64, failed: &[&str]) -> RestoreReport {
    RestoreReport {
        done,
        total,
        bytes: ByteSize::new(10 * done),
        kept,
        failed: failed.iter().map(|f| f.to_string()).collect(),
        buckets: vec![RestoredBucket {
            bucket: "d-a".into(),
            as_of: Some(1000),
        }],
        listing_ms: Millis::new(5),
        writing_ms: Millis::new(70),
        ..Default::default()
    }
}

/// ARCH27 K5-12: a restore that stopped is `failed` on the wire with its error, and never
/// passes; before, the node wrote `{"state": "done", "error": ...}` and the backup drill and the
/// R44 check read it as a whole restore.
#[test]
fn k5_12_a_failed_restore_is_failed_and_never_passes() {
    let failed = RestoreState::Failed {
        error: "the copy does not list".into(),
    };
    let wire = serde_json::to_value(&failed).unwrap();
    assert_eq!(
        wire,
        json!({"state": "failed", "error": "the copy does not list"})
    );
    let back: RestoreState = serde_json::from_value(wire).unwrap();
    assert_eq!(back, failed);
    assert!(back.ended() && !back.running());
    let why = back.passes().unwrap_err();
    assert!(why.contains("the copy does not list"), "{why}");
    // the old form of a failure does not read as a finished restore
    let old = serde_json::from_value::<RestoreState>(json!({"state": "done", "error": "x"}));
    assert!(old.is_err(), "{old:?}");
}

/// X-DELTA-NODE5-7: a restore that passes is whole by what the copy can tell, and says what that
/// leaves: the deletions made since the snapshot it took its own from (up to its staleness limit,
/// which is this crate's one constant) come back. The line is the one the CLI, the drill and the GUI
/// show for a whole restore; a restore that is not whole says why instead.
#[test]
fn x_delta_node5_7_a_whole_restore_says_what_comes_back() {
    let line = RestoreState::Done(report(2, 2, 0, &[])).passes().unwrap();
    assert_eq!(
        line,
        "2 of 2 objects written back, 0 kept as newer; deletions made since the copy's snapshot come back: up to 3 h before the copy's last round, and every deletion the server made after that round"
    );
    assert_eq!(SNAPSHOT_STALE.get(), 3 * 3_600);
    let why = RestoreState::Done(report(1, 2, 0, &[]))
        .passes()
        .unwrap_err();
    assert!(
        !why.contains("come back"),
        "a restore that is not whole says why: {why}"
    );
}

/// The operator went back to a snapshot of Sunday, and the copy ran until Friday. RED when the line says that only the deletions of the last hours
/// come back.
#[test]
fn a_storage_that_went_back_to_a_day_says_which_one() {
    let back = RestoreReport {
        rows_of: Some(UnixSecs::new(1_800_000_000)),
        last_round: Some(UnixSecs::new(1_800_400_000)),
        ..report(2, 2, 0, &[])
    };
    assert_eq!(
        RestoreState::Done(back).passes().unwrap(),
        "2 of 2 objects written back, 0 kept as newer; the storage is the one of 2027-01-15T08:00:00Z: what was deleted after that is there again"
    );
}

/// X-DELTA-OFFSITE4-2: the "up to 3 h" of the whole line is measured to the copy's last CHANGED round,
/// not to the loss: a copier that could not reach its target for three days leaves that round three days
/// before it, and every deletion of those days comes back too. The line names the round and says so; the
/// round is on the wire only when it is known (a report from before the field reads None, and its line
/// still names the base). On the old line the bound read as the age of the loss: its first assertion
/// fails ("(up to 3 h) come back" with no round and no "after that round").
#[test]
fn x_delta_offsite4_2_the_whole_line_names_the_copy_s_last_round_and_what_came_after_it() {
    let last = UnixSecs::<crate::units::NodeClock>::new(1_791_255_600);
    let known = RestoreReport {
        last_round: Some(last),
        ..report(2, 2, 0, &[])
    };
    let line = RestoreState::Done(known.clone()).passes().unwrap();
    assert_eq!(
        line,
        "2 of 2 objects written back, 0 kept as newer; deletions made since the copy's snapshot come back: up to 3 h before the copy's last round at 2026-10-06T03:00:00Z, and every deletion the server made after that round"
    );
    // on the wire: the round is a number, additive, and absent when unknown
    let wire = serde_json::to_value(&known).unwrap();
    assert_eq!(wire["last_round"], json!(1_791_255_600));
    let back: RestoreReport = serde_json::from_value(wire).unwrap();
    assert_eq!(back, known);
    let unknown = serde_json::to_value(report(2, 2, 0, &[])).unwrap();
    assert!(unknown.get("last_round").is_none(), "{unknown}");
    let old: RestoreReport = serde_json::from_value(unknown).unwrap();
    assert_eq!(old.last_round, None);
    // a restore that is not whole says why and names no round (it brings back what it says it does not)
    let why = RestoreState::Done(RestoreReport {
        last_round: Some(last),
        ..report(1, 2, 0, &[])
    })
    .passes()
    .unwrap_err();
    assert!(!why.contains("last round"), "{why}");
}

/// A restore passes only when it ran to its end, nothing failed, and every live object of the
/// copy is here: written now or kept as a newer version.
#[test]
fn a_restore_passes_only_whole() {
    assert!(RestoreState::Done(report(2, 2, 0, &[])).passes().is_ok());
    assert!(
        RestoreState::Done(report(1, 2, 1, &[])).passes().is_ok(),
        "one written, one kept as newer"
    );
    assert!(RestoreState::Done(report(1, 2, 0, &["d-a/k: 500"]))
        .passes()
        .is_err());
    assert!(RestoreState::Done(report(1, 2, 0, &[])).passes().is_err());
    assert!(
        RestoreState::Done(report(0, 0, 0, &[])).passes().is_err(),
        "a restore of nothing"
    );
    for running in [
        RestoreState::Idle,
        RestoreState::Starting,
        RestoreState::Listing,
        RestoreState::Writing(RestoreProgress::default()),
    ] {
        assert!(running.passes().is_err(), "{running:?}");
    }
}

/// REVIEW28 B4-2: a restore that took a group's deletions from nothing it could verify wrote
/// every object and failed none, and was reported whole. With an unverified group it is not;
/// the snapshots it passed over are information. A report from a node before the fields reads.
#[test]
fn b4_2_a_restore_with_deletions_the_copy_cannot_confirm_is_not_whole() {
    let mut r = report(5, 5, 0, &[]);
    assert!(RestoreState::Done(r.clone()).passes().is_ok());
    r.passed_over = vec!["root: snap-1.db: no .json beside it".into()];
    assert!(
        RestoreState::Done(r.clone()).passes().is_ok(),
        "a snapshot passed over for an older one is information"
    );
    r.unverified = vec!["groups/000001-aa/: no snapshot checks".into()];
    let why = RestoreState::Done(r.clone()).passes().unwrap_err();
    assert!(
        why.contains("cannot confirm") && why.contains("groups/000001-aa/"),
        "{why}"
    );
    let back: RestoreReport = serde_json::from_value(serde_json::to_value(&r).unwrap()).unwrap();
    assert_eq!(back, r);
    let mut old = serde_json::to_value(report(1, 1, 0, &[])).unwrap();
    old.as_object_mut().unwrap().remove("unverified");
    old.as_object_mut().unwrap().remove("passed_over");
    let read: RestoreReport = serde_json::from_value(old).unwrap();
    assert!(read.unverified.is_empty() && read.passed_over.is_empty());
}

/// Each state reads back as itself; its name is the wire's `state`.
#[test]
fn every_restore_state_reads_back_as_itself() {
    let progress = RestoreProgress {
        dirs: 1,
        of_dirs: 3,
        done: 40,
        total: 100,
        bytes: ByteSize::new(4000),
        kept: 2,
        failed: 1,
        writing_ms: Millis::new(1200),
    };
    for st in [
        RestoreState::Idle,
        RestoreState::Starting,
        RestoreState::Listing,
        RestoreState::Writing(progress),
        RestoreState::Done(report(2, 2, 0, &[])),
        RestoreState::Failed { error: "e".into() },
    ] {
        let wire = serde_json::to_value(&st).unwrap();
        assert_eq!(wire["state"], st.name(), "{wire}");
        let back: RestoreState = serde_json::from_value(wire).unwrap();
        assert_eq!(back, st);
    }
    assert_eq!(
        serde_json::to_value(RestoreState::Done(report(2, 2, 0, &[]))).unwrap()["buckets"],
        json!([{"bucket": "d-a", "as_of": 1000}])
    );
}

/// `/admin/offsite` as the node writes it reads back whole; a field the type does not have is
/// refused, so a reader of a field the node never wrote does not compile and one the node added
/// shows in the tests.
#[test]
fn the_offsite_status_reads_back_and_refuses_a_field_it_does_not_have() {
    let st = OffsiteStatus {
        target: Some("https://box.example/azlin/".into()),
        lag_secs: Some(crate::units::Secs::new(3)),
        waiting: Some(false),
        last_error: None,
        copied_objects: Some(12),
        copied_bytes: Some(crate::units::ByteSize::new(3000)),
        snapshot_index: Some(40),
        snapshot_age_secs: Some(crate::units::Secs::new(7_200)),
        snapshot_stale: Some(false),
        snapshot_ask_error: Some("no core running".into()),
        unreadable: Some(2),
        unreadable_since: Some(UnixSecs::new(1_699_990_000)),
        unreadable_bytes: Some(crate::units::ByteSize::new(5_000)),
        refused: Some(1),
        purges_waiting: Some(12_000),
        purge_hold: Some(true),
        updated_at: Some(UnixSecs::new(1_700_000_000)),
        audit: Some(OffsiteAudit {
            running: false,
            checked: 0,
            swept_at: Some(UnixSecs::new(1_699_000_000)),
            last: Some(AuditPass {
                started_at: UnixSecs::new(1),
                done_at: UnixSecs::new(2),
                checked: 40,
                read_back: 2,
                read_bytes: ByteSize::new(10),
                by_blake3: 1,
                by_md5: 1,
                size_only: 3,
                found: 1,
                rewritten: 1,
                gaps: vec![AuditGap {
                    path: "objects/a/1.obj".into(),
                    version: 1,
                    kind: GapKind::Damaged("short".into()),
                    rewritten: true,
                }],
                unverified: 2,
            }),
        }),
        restore: RestoreState::Writing(RestoreProgress::default()),
    };
    let wire = serde_json::to_value(&st).unwrap();
    let back: OffsiteStatus = serde_json::from_value(wire.clone()).unwrap();
    assert_eq!(back, st);
    let mut extra = wire;
    extra["started_at"] = json!(5);
    assert!(serde_json::from_value::<OffsiteStatus>(extra).is_err());
    // a node before its copier's first round: every copier field null, no restore yet
    let fresh: OffsiteStatus = serde_json::from_value(json!({
        "target": null, "lag_secs": null, "waiting": null, "last_error": null,
        "copied_objects": null, "copied_bytes": null, "snapshot_index": null,
        "unreadable": null, "updated_at": null, "audit": null, "restore": {"state": "idle"},
    }))
    .unwrap();
    assert_eq!(fresh, OffsiteStatus::default());
}

/// A node's `/admin/status` with every part filled in, as the node builds it.
fn full_status() -> NodeAdminStatus {
    let mut faults = std::collections::BTreeMap::new();
    faults.insert(
        "azlin-data1".to_string(),
        DiskFault {
            read_eio: Some(EioRule {
                ranges: vec![(0, 4096)],
                volume: None,
                per_million: 10,
            }),
            ..Default::default()
        },
    );
    let mut fault_disks = std::collections::BTreeMap::new();
    fault_disks.insert(
        "azlin-data1".to_string(),
        DiskFaultState {
            fault: faults["azlin-data1"].clone(),
            writes: 3,
            ios: 9,
            bytes: ByteSize::new(12_288),
            dead: false,
            failed_reads: 2,
            failed_writes: 0,
            hits: 11,
            delays: 5,
            spikes: 1,
            errors: 2,
            flips: 3,
        },
    );
    NodeAdminStatus {
        node_id: 3,
        name: "n3".into(),
        release: "2026.10.31".into(),
        dev_build: true,
        node_toml: Some("/boot/azlin/node.toml".into()),
        strong_box_pubkey: "s3:AAM=".into(),
        ready: true,
        reason: "serving".into(),
        draining: false,
        uptime_secs: Secs::new(4_000),
        role: RaftRole::Leader,
        term: 7,
        leader: Some(3),
        applied_index: Some(120),
        last_log_index: Some(121),
        slot: 0,
        layout: Layout { k: 4, m: 2 },
        peers: vec![Peer {
            id: 3,
            slot: 0,
            name: "n3".into(),
            cluster_addr: "10.0.0.3:9400".into(),
            public_url: "https://n3.s3.test".into(),
            link: PeerLink::ThisNode,
        }],
        disks: vec![BlockDisk {
            label: "azlin-data1".into(),
            dir: "/data/azlin-data1".into(),
            failed: false,
            evacuating: false,
        }],
        iroh_id: None,
        iroh_addrs: vec![],
        disk_used: 10,
        disk_total: 100,
        stored_bytes: Some(ByteSize::new(5)),
        objects: Some(2),
        tombstones: Some(0),
        garbage_bytes: Some(ByteSize::new(0)),
        missing_pieces: 0,
        missing_pieces_block: -1,
        repair_bytes_left: 0,
        repair_rate: 0,
        audit: SlotAudit::default(),
        control_fetched_at: UnixSecs::new(1_700_000_000),
        control_fresh: true,
        control_error: None,
        requests: 40,
        errors: 1,
        s3_connections: 2,
        faults,
        fault_state: FaultState {
            disks: fault_disks,
            ..Default::default()
        },
        clock_offset: 0,
        master_trust: MasterTrustStatus {
            mode: crate::master::TrustMode::Anchored,
            trusted: vec![1],
            newest: Some(1),
            keys: vec![TrustedKey {
                gen: 1,
                key_id: "k1".into(),
                activated_at: UnixSecs::new(1),
                retires_at: None,
            }],
            refused: vec![crate::master::Refusal {
                gen: 0,
                why: "not vouched".into(),
            }],
            overlap_secs: Secs::new(86_400),
        },
        cluster_map: Some(HeldMap {
            cluster: "c1".into(),
            epoch: Some(4),
            hash: Some("ab".into()),
            usable: true,
            anchored: true,
            dispute: Some(crate::placement::sign::Dispute {
                epoch: 5,
                since: 4,
                hashes: [[1; 48], [2; 48]]
                    .map(crate::placement::names::MapHash::from_bytes)
                    .into(),
            }),
            last_poll: MapPoll {
                at: UnixSecs::new(5),
                took: None,
                refused: vec![crate::placement::sign::MapRefusal {
                    epoch: 5,
                    refusal: crate::placement::sign::Refusal::Unsigned,
                }],
                error: None,
            },
        }),
        tls: TlsStatus {
            loaded: true,
            expired: Some(false),
            not_after: Some(2_000_000_000),
            expires_in_days: Some(Days::new(60)),
            fingerprint: Some("ff".into()),
            names: Some(vec!["n3.s3.test".into()]),
            refused: None,
            domains: Default::default(),
            own: CertStatus::default(),
            enabled: true,
            plain_port: Some(9000),
        },
        placement: None,
        dns: DnsStatus {
            stale_names: vec![StaleName {
                name: "turso.example".into(),
                addrs: vec!["10.0.0.7".parse().unwrap()],
                answered_at: UnixSecs::new(1),
                stale_since: 2,
                nxdomain: false,
                own: false,
                error: "timeout".into(),
            }],
            ..Default::default()
        },
        store_v1: StoreV1 {
            map_epoch: Some(4),
            placed: true,
            disks: Some(vec![ShardDiskStats {
                disk: 1,
                label: "azlin-data1".into(),
                failed: false,
                full: false,
                queued_bytes: ByteSize::new(0),
                queued_peak_bytes: ByteSize::new(4096),
                puts: 9,
                written_bytes: ByteSize::new(900),
                batches: 3,
                index_on_hdd: None,
                opened: IndexOpened::Kept,
                read: ReadStats::default(),
                burnin: None,
                shards: Some(9),
            }]),
            meta: MetaFiles {
                primary: "/m".into(),
                mirror: Some("/d1/meta".into()),
                copies: vec![LogCopy {
                    name: "ssd".into(),
                    path: "/m/raft.db".into(),
                    failed: false,
                    writes: Some(3),
                    entries: Some(10),
                }],
                snapshots: Snapshots {
                    current: Some(SnapshotInfo {
                        file: "snap-1".into(),
                        index: Some(7),
                        blake3: Some("ab".into()),
                    }),
                    previous: None,
                },
            },
            offsite: OffsiteStatus::default(),
            gc: GcStatus {
                every_secs: Secs::new(300),
                last: Some(GcPass {
                    at: UnixSecs::new(1),
                    queued: 2,
                    dropped: 2,
                    errors: 0,
                }),
            },
            liveness: vec![LivenessEntry {
                subject: crate::placement::liveness::Subject::Disk(1),
                state: crate::placement::liveness::Liveness::Up,
            }],
        },
        store_io: StoreIo {
            written: 900,
            read: 100,
        },
        net: Some(NetStatus {
            firewall: FirewallStatus {
                state: FirewallState::On,
                enabled: true,
                applied: true,
                peers: 2,
                ..Default::default()
            },
            vswitch: VswitchStatus::default(),
            time: TimeStatus::default(),
            upgrade: UpgradeStatus::default(),
            started_by: StartedBy::Disk,
            at: Some(UnixSecs::new(5)),
        }),
        admin_token: AdminTokenLife {
            set_at: UnixSecs::new(1),
            expires_at: UnixSecs::new(2),
        },
        memory: json!({"mem_total": 8}),
        object_cache: json!({"bytes": 0}),
        memory_pressure: json!({"level": "ok"}),
        release_floor: ReleaseFloor::default(),
        heartbeat: HeartbeatStatus {
            signals_failing: vec![SignalFailing {
                name: "conditions".into(),
                beats: 4,
                answer: "rejected".into(),
                schema_gap: true,
            }],
        },
        shape: vec!["dev-poll-interval".into(), "intervals-dev".into()],
        meta_log: Some(full_meta_log()),
        time_check: Some(full_time_check()),
    }
}

/// The leader of three servers. The clock of server 3 is wrong.
fn full_time_check() -> TimeCheck {
    TimeCheck {
        clock: ClockState::Certain { ahead_ms: -12 },
        clock_for: Secs::new(3600),
        deletions: Deletions::Allowed,
        deletions_for: Secs::new(60),
        asked: vec![TimeServer {
            address: "roughtime.example:5319".into(),
            operator: "example".into(),
            said: ServerAnswer::Time {
                clock_ahead_ms: -12,
            },
        }],
        entries: EntryTimes::Agreed,
        others: vec![
            OtherClock {
                server: 2,
                said: ClockSaid::Fits {
                    ahead_of_mine_ms: 40,
                },
                ago: Secs::new(1),
            },
            OtherClock {
                server: 3,
                said: ClockSaid::Wrong,
                ago: Secs::new(1),
            },
        ],
    }
}

/// ARCH27 RF1: `/admin/status` as the node builds it reads back as the same value through the
/// shared type, every part of it; a field the type does not have is refused at any depth, so a
/// reader of `started_at` (K9-1), `store_v1.features` (K9-7) or `config_source` (K9-3) cannot
/// compile, and a node that writes a field its type lacks shows in the harness. The fields the
/// security scripts need are written: `dev_build` (K9-5) and `node_toml` (K9-3).
#[test]
fn rf1_the_node_status_reads_back_whole_and_refuses_a_field_it_does_not_have() {
    let st = full_status();
    let wire = serde_json::to_value(&st).unwrap();
    let back: NodeAdminStatus = serde_json::from_value(wire.clone()).unwrap();
    assert_eq!(back, st);
    assert_eq!(wire["dev_build"], json!(true));
    assert_eq!(wire["node_toml"], json!("/boot/azlin/node.toml"));
    for (path, field) in [
        ("", "started_at"),
        ("", "config_source"),
        ("/store_v1", "features"),
        ("/store_v1", "pgs"),
        ("/store_v1", "repair"),
        ("/store_v1/meta", "index_digest"),
        ("/net/firewall", "state_text"),
        ("/fault_state/disks/azlin-data1", "touched"),
        ("/heartbeat", "last_beat"),
        ("/heartbeat/signals_failing/0", "since"),
        ("/meta_log", "voters"),
        ("/meta_log/stuck", "term"),
    ] {
        let mut extra = wire.clone();
        let at = if path.is_empty() {
            Some(&mut extra)
        } else {
            extra.pointer_mut(path)
        };
        at.and_then(|v| v.as_object_mut())
            .unwrap_or_else(|| panic!("{path} is an object"))
            .insert(field.into(), json!(1));
        let read = serde_json::from_value::<NodeAdminStatus>(extra);
        assert!(read.is_err(), "{path}/{field} was taken: {read:?}");
    }
}

fn log_entry(index: u64) -> LogEntryName {
    LogEntryName {
        index,
        entry: "ab".repeat(48),
    }
}

/// How a node stands to its log, with every part filled in.
fn full_meta_log() -> MetaLog {
    MetaLog {
        applied: 49,
        stuck: Some(log_entry(50)),
        skips: vec![log_entry(60)],
        state: Some(GroupState {
            servers: vec![1, 2, 3],
            passed_over: vec![log_entry(12)],
        }),
        writes: LogWrites {
            batches: 3,
            requests: 40,
            max_queued: 25,
            peak_per_second: 38,
            waits: vec![4, 0, 36],
        },
    }
}

/// AzCtl decides by this document whether an entry can be passed over. It reads back whole, and "could not be read" never turns into
/// "there is none".
#[test]
fn how_a_node_stands_to_its_log_reads_back_whole() {
    let full = full_meta_log();
    let wire = serde_json::to_value(&full).unwrap();
    assert_eq!(
        wire["stuck"],
        json!({ "index": 50, "entry": "ab".repeat(48) })
    );
    assert_eq!(serde_json::from_value::<MetaLog>(wire).unwrap(), full);

    let unread = MetaLog {
        state: None,
        ..full
    };
    let wire = serde_json::to_value(&unread).unwrap();
    assert_eq!(wire["state"], json!(null));
    assert_eq!(serde_json::from_value::<MetaLog>(wire).unwrap(), unread);
}

/// A node of an older release writes no word about its log. That reads as "not known", so AzCtl does not count it among those that have
/// not applied an entry.
#[test]
fn a_status_without_a_word_about_the_log_reads_as_not_known() {
    let mut wire = serde_json::to_value(full_status()).unwrap();
    assert!(wire.as_object_mut().unwrap().remove("meta_log").is_some());
    let old: NodeAdminStatus = serde_json::from_value(wire).unwrap();
    assert_eq!(old.meta_log, None);
}

/// The answers to the operator's orders about an entry, word for word: an AzCtl of another release reads them.
#[test]
fn the_answers_about_an_entry_keep_their_words() {
    for (answer, wire) in [
        (MetaSkipAnswer::Waits, json!({ "state": "waits" })),
        (
            MetaSkipAnswer::WaitedAlready,
            json!({ "state": "waited_already" }),
        ),
        (
            MetaSkipAnswer::BehindUs { applied: 70 },
            json!({ "state": "behind_us", "applied": 70 }),
        ),
    ] {
        assert_eq!(serde_json::to_value(answer).unwrap(), wire);
        let back: MetaSkipAnswer = serde_json::from_value(wire).unwrap();
        assert_eq!(back, answer);
    }
    for (answer, wire) in [
        (
            MetaRetryAnswer::TriesAgain,
            json!({ "state": "tries_again" }),
        ),
        (MetaRetryAnswer::SkipWaits, json!({ "state": "skip_waits" })),
        (
            MetaRetryAnswer::NotStuck { applied: 70 },
            json!({ "state": "not_stuck", "applied": 70 }),
        ),
    ] {
        assert_eq!(serde_json::to_value(answer).unwrap(), wire);
        let back: MetaRetryAnswer = serde_json::from_value(wire).unwrap();
        assert_eq!(back, answer);
    }
    assert!(serde_json::from_value::<MetaSkipAnswer>(json!({ "state": "done" })).is_err());
}

/// ARCH27 K13: a fault with a misspelled key was a no-op the node took, so a scenario passed
/// with nothing injected; the fault types refuse any field they do not have, always (they are
/// not documents a newer node may add to).
#[test]
fn k13_a_misspelled_fault_is_refused() {
    let good: FaultRequest =
        serde_json::from_value(json!({"disk": "azlin-data1", "fault": {"fail_reads": true}}))
            .unwrap();
    assert_eq!(good.fault.map(|f| f.fail_reads), Some(true));
    for bad in [
        json!({"disk": "azlin-data1", "fault": {"fail_read": true}}),
        json!({"disk": "azlin-data1", "fault": {"read_eio": {"per_milion": 5}}}),
        json!({"disks": {"azlin-data1": {"latency": {"base": 5}}}}),
        json!({"clear_all": true}),
        json!({"power_cut": {"torn": true}}),
    ] {
        assert!(
            serde_json::from_value::<FaultRequest>(bad.clone()).is_err(),
            "{bad} was taken"
        );
    }
}

/// ARCH27 K9-6 (the wire side): init's firewall says `on`, its VLAN `up`; each reads only as its
/// own state, so a reader that matched the firewall's word for the VLAN cannot compile.
#[test]
fn k9_6_the_firewall_and_the_vlan_have_their_own_states() {
    assert_eq!(
        serde_json::to_value(FirewallState::On).unwrap(),
        json!("on")
    );
    assert_eq!(serde_json::to_value(VlanState::Up).unwrap(), json!("up"));
    assert!(serde_json::from_value::<VlanState>(json!("on")).is_err());
    assert!(serde_json::from_value::<FirewallState>(json!("up")).is_err());
}

// ---- RF34 (ARCH28, class K31): a composite result is whole, degraded or failed -----------------

/// The kinds are the enum: every variant is listed once in `ALL` (an exhaustive `match` here, so
/// a new kind that is not listed does not compile), and a kind's name is its wire name.
#[test]
fn rf34_every_shortfall_kind_is_listed_once_and_named_as_on_the_wire() {
    fn index(k: ShortfallKind) -> usize {
        match k {
            ShortfallKind::ObjectsFailed => 0,
            ShortfallKind::ObjectsMissing => 1,
            ShortfallKind::VersionsSetAside => 2,
            ShortfallKind::DeletionsUnverified => 3,
            ShortfallKind::SnapshotPassedOver => 4,
            ShortfallKind::SnapshotOlderThanCopy => 5,
            ShortfallKind::SidecarUnreadable => 6,
            ShortfallKind::Unknown => 7,
        }
    }
    let mut seen = [0u8; 8];
    for k in ShortfallKind::ALL {
        seen[index(k)] += 1;
        assert_eq!(serde_json::to_value(k).unwrap(), json!(k.name()), "{k:?}");
        assert!(!k.what().is_empty(), "{k:?}");
    }
    assert_eq!(seen, [1; 8], "ALL lists each kind once");
}

/// `passes()` is the one exit: a restore that wrote every object and failed none is not whole with
/// any shortfall that loses something, and the line names the kind and the first of it. A snapshot
/// passed over for an older good one is information.
#[test]
fn rf34_a_shortfall_of_any_blocking_kind_makes_the_restore_not_whole() {
    for kind in ShortfallKind::ALL {
        let mut r = report(5, 5, 0, &[]);
        Shortfall::record(
            &mut r.shortfalls,
            kind,
            Some("groups/000001-aa/"),
            "e3b0c442",
        );
        let got = RestoreState::Done(r).passes();
        if kind == ShortfallKind::ObjectsFailed {
            // the objects that could not be written are the report's counts line
            let why = got.unwrap_err();
            assert!(
                why.contains("1 failed")
                    && why.contains("(the first: groups/000001-aa/: e3b0c442)"),
                "{kind:?}: {why}"
            );
        } else if kind.blocks_whole() {
            let why = got.unwrap_err();
            assert!(
                why.contains(kind.what()) && why.contains("groups/000001-aa/: e3b0c442"),
                "{kind:?}: {why}"
            );
        } else {
            assert!(got.is_ok(), "{kind:?} is information: {got:?}");
        }
    }
    // an entry that counts nothing yet still blocks: it exists because something was found
    let mut r = report(5, 5, 0, &[]);
    r.shortfalls
        .push(Shortfall::new(ShortfallKind::ObjectsMissing, None));
    assert!(r.passes().is_err());
}

/// B4-2 wrote two lists; they are two kinds of shortfall, and the line `passes()` says for them is
/// the one the lists gave.
#[test]
fn rf34_the_b4_2_lists_are_two_kinds_of_shortfall() {
    let mut r = report(5, 5, 0, &[]);
    r.unverified = vec![
        "groups/000001-aa/: no snapshot checks".into(),
        "groups/000002-bb/: no snapshot checks".into(),
    ];
    r.passed_over = vec!["root: snap-1.db: no .json beside it".into()];
    let all = r.all_shortfalls();
    assert_eq!(all.len(), 3, "{all:?}");
    assert_eq!(all[0].kind, ShortfallKind::DeletionsUnverified);
    assert_eq!(all[0].group.as_deref(), Some("groups/000001-aa/"));
    assert_eq!(all[0].first, vec!["no snapshot checks".to_string()]);
    assert_eq!(all[2].kind, ShortfallKind::SnapshotPassedOver);
    assert_eq!(
        all[2].first,
        vec!["snap-1.db: no .json beside it".to_string()]
    );
    assert_eq!(
        r.passes().unwrap_err(),
        "2 group(s) with deletions the copy cannot confirm \
         (the first: groups/000001-aa/: no snapshot checks)"
    );
    // the same restore reported through `shortfalls` says the same
    let mut now = report(5, 5, 0, &[]);
    Shortfall::record(
        &mut now.shortfalls,
        ShortfallKind::DeletionsUnverified,
        Some("groups/000001-aa/"),
        "no snapshot checks",
    );
    Shortfall::record(
        &mut now.shortfalls,
        ShortfallKind::DeletionsUnverified,
        Some("groups/000002-bb/"),
        "no snapshot checks",
    );
    assert_eq!(now.passes(), r.passes());
}

/// K7 (the lane-2 follow-up of RF34): a restore of a million failures is a report of a few
/// kilobytes, counted whole.
#[test]
fn rf34_a_million_failures_serialise_in_bounded_size() {
    let mut r = report(0, 1_000_000, 0, &[]);
    for i in 0..1_000_000u32 {
        r.note_failed(format!("d-a/k{i}: 500"));
    }
    assert_eq!(r.failed.len(), FAILED_SHOWN);
    assert_eq!(r.failed_total, 1_000_000);
    assert_eq!(r.failed_count(), 1_000_000);
    let wire = serde_json::to_string(&r).unwrap();
    assert!(wire.len() < 16 * 1024, "{} bytes", wire.len());
    let why = r.passes().unwrap_err();
    assert!(
        why.contains("1000000 failed") && why.contains("(the first: d-a/k0: 500)"),
        "{why}"
    );
    // a report from before the count has only the list, and counts from it
    let mut old = report(0, 3, 0, &["d-a/x: 500", "d-a/y: 500"]);
    assert_eq!(old.failed_total, 0);
    assert_eq!(old.failed_count(), 2);
    old.note_failed("d-a/z: 500");
    assert_eq!(old.failed_count(), 3);
}

/// A shortfall keeps the first few lines and the whole count; the entries of a big copy stay
/// bounded and lose nothing from the count.
#[test]
fn rf34_a_shortfall_keeps_the_first_lines_and_the_whole_count() {
    let mut s = Shortfall::new(ShortfallKind::SidecarUnreadable, Some("groups/000001-aa/"));
    for i in 0..50 {
        s.note(format!("id{i}"));
    }
    assert_eq!(s.count, 50);
    assert_eq!(s.first.len(), SHORTFALL_FIRST);
    assert_eq!(s.first[0], "id0");
    let mut list = Vec::new();
    for g in 0..10_000 {
        Shortfall::record(
            &mut list,
            ShortfallKind::ObjectsMissing,
            Some(&format!("groups/{g:06}/")),
            format!("id{g}"),
        );
    }
    assert!(
        list.len() <= SHORTFALL_ENTRIES + ShortfallKind::ALL.len(),
        "{}",
        list.len()
    );
    assert_eq!(list.iter().map(|s| s.count).sum::<u64>(), 10_000);
    assert!(list.iter().all(|s| s.first.len() <= SHORTFALL_FIRST));
}

/// A report from a node before the fields reads, an empty report writes neither, and a kind a
/// newer node wrote is a shortfall this build cannot describe: not whole.
#[test]
fn rf34_a_report_from_before_reads_and_a_kind_from_after_is_not_whole() {
    let mut wire = serde_json::to_value(report(1, 1, 0, &[])).unwrap();
    assert!(
        wire.get("shortfalls").is_none() && wire.get("failed_total").is_none(),
        "an empty report writes neither: {wire}"
    );
    let read: RestoreReport = serde_json::from_value(wire.clone()).unwrap();
    assert!(read.shortfalls.is_empty() && read.failed_total == 0);
    assert!(read.passes().is_ok());
    wire["shortfalls"] =
        json!([{"kind": "from_the_future", "group": null, "count": 2, "first": []}]);
    let read: RestoreReport = serde_json::from_value(wire).unwrap();
    assert_eq!(read.shortfalls[0].kind, ShortfallKind::Unknown);
    assert!(read.passes().is_err());
    // a done restore with shortfalls reads back as itself, under deny_unknown_fields
    let mut r = report(2, 2, 0, &[]);
    Shortfall::record(
        &mut r.shortfalls,
        ShortfallKind::VersionsSetAside,
        None,
        "d-a/3f2a",
    );
    r.note_failed("d-a/k: 500");
    let st = RestoreState::Done(r);
    let back: RestoreState = serde_json::from_value(serde_json::to_value(&st).unwrap()).unwrap();
    assert_eq!(back, st);
}

// ---- RF27 (ARCH28, class K22): the bodies of the POST routes are types ----------------------------

/// `Patch`: a key that is not there leaves the setting, `null` clears it, a value sets it; and a
/// field written without its skip refuses to serialise `Unchanged`, never turning it into a clear.
#[test]
fn rf27_absence_never_means_clear() {
    let none: VswitchRequest = serde_json::from_value(json!({})).unwrap();
    assert!(
        none.vswitch.is_unchanged(),
        "{none:?}: B2-11 read this as a removal"
    );
    let clear: VswitchRequest = serde_json::from_value(json!({"vswitch": null})).unwrap();
    assert_eq!(clear.vswitch, Patch::Clear);
    let set: VswitchRequest = serde_json::from_value(
        json!({"vswitch": {"vlan_id": 4000, "address": "10.42.0.11/24", "mtu": 1400}}),
    )
    .unwrap();
    match &set.vswitch {
        Patch::Set(v) => assert_eq!((v.vlan_id, v.mtu), (4000, 1400)),
        other => panic!("{other:?}"),
    }
    // the three round trip as they were read; the unchanged one writes no key at all
    for (req, wire) in [
        (none, json!({})),
        (clear, json!({"vswitch": null})),
        (
            set,
            json!({"vswitch": {"vlan_id": 4000, "address": "10.42.0.11/24", "mtu": 1400, "iface": null}}),
        ),
    ] {
        assert_eq!(serde_json::to_value(&req).unwrap(), wire);
        assert_eq!(serde_json::from_value::<VswitchRequest>(wire).unwrap(), req);
    }
    // a malformed section is an error, not a removal
    assert!(serde_json::from_value::<VswitchRequest>(json!({"vswitch": 5})).is_err());
    assert!(serde_json::from_value::<VswitchRequest>(json!({"vlan": 5})).is_err());
    // a Patch field without the skip cannot write Unchanged
    #[derive(serde::Serialize)]
    struct Careless {
        a: Patch<u8>,
    }
    let err = serde_json::to_string(&Careless {
        a: Patch::Unchanged,
    })
    .unwrap_err();
    assert!(err.to_string().contains("skip_serializing_if"), "{err}");
}

/// The bodies azctl sends today read as the types, and a body that is not the type is an error and
/// never the defaults: `{"bucket": 5}` was the bucket "".
#[test]
fn rf27_the_post_bodies_read_as_their_types_and_no_other() {
    let moved: PurgeMovedRequest =
        serde_json::from_value(json!({"bucket": "d-a", "early": true})).unwrap();
    assert_eq!((moved.bucket.as_str(), moved.early), ("d-a", true));
    let moved: PurgeMovedRequest = serde_json::from_value(json!({"bucket": "d-a"})).unwrap();
    assert!(!moved.early, "early is the one optional flag");
    let archived: PurgeArchivedRequest = serde_json::from_value(json!({"bucket": "d-a"})).unwrap();
    assert_eq!(archived.bucket, "d-a");
    assert!(
        !serde_json::from_value::<ColdExportRequest>(json!({}))
            .unwrap()
            .all
    );
    assert!(
        serde_json::from_value::<ColdExportRequest>(json!({"all": true}))
            .unwrap()
            .all
    );
    let key: KeyRequest = serde_json::from_value(json!({"bucket": "d-a", "key": "k/1"})).unwrap();
    assert_eq!((key.bucket.as_str(), key.key.as_str()), ("d-a", "k/1"));
    let evac: EvacuateRequest = serde_json::from_value(json!({"label": "azlin-data3"})).unwrap();
    assert_eq!(evac.label, "azlin-data3");
    let tok: AdminTokenRequest = serde_json::from_value(json!({"sha256": "ab12"})).unwrap();
    assert_eq!(tok.sha256, "ab12");
    let renew: RenewRequest = serde_json::from_value(
        json!({"renewal": {"at": 1_700_000_000, "sig": "c2ln"}, "sha256": "ab12"}),
    )
    .unwrap();
    assert_eq!(
        (renew.renewal.at, renew.sha256.as_str()),
        (1_700_000_000, "ab12")
    );
    for (what, bad) in [
        ("a number for a bucket", json!({"bucket": 5})),
        ("no bucket at all", json!({"early": true})),
        (
            "a misspelt flag (denied under test)",
            json!({"bucket": "d-a", "erly": true}),
        ),
        ("an empty body", json!(null)),
    ] {
        assert!(
            serde_json::from_value::<PurgeMovedRequest>(bad.clone()).is_err(),
            "{what}: {bad} was taken"
        );
    }
    assert!(serde_json::from_value::<KeyRequest>(json!({"bucket": "d-a"})).is_err());
    assert!(serde_json::from_value::<EvacuateRequest>(json!({})).is_err());
    assert!(serde_json::from_value::<RenewRequest>(json!({"sha256": "ab12"})).is_err());
    // what azctl writes is what the node reads
    for req in [
        serde_json::to_value(&PurgeMovedRequest {
            bucket: "d-a".into(),
            early: false,
        })
        .unwrap(),
        serde_json::to_value(&KeyRequest {
            bucket: "d-a".into(),
            key: "k".into(),
        })
        .unwrap(),
    ] {
        assert!(req.get("bucket").is_some());
    }
}

/// RF27: the last three bodies of the admin port are types too, and what azctl writes today reads as
/// them: the first line of an image push (`ctl/image.rs`), the downgrade permission of `rollback
/// --permission` (`ctl/release.rs`) and the anchor of a node-admin anchoring (`ctl/node_admin.rs`).
/// A key that is not there, a key of the wrong type and (under test) a key nobody knows are errors.
#[test]
fn rf27_the_image_downgrade_and_master_key_bodies_read_as_their_types() {
    let head: ImagePushHead = serde_json::from_value(json!({
        "image_slug": "azlin-node",
        "version": "v1.2.3",
        "manifest": "{}",
        "sigs": ["c2ln"],
        "approvals": ["approved"],
        "approvers": [{"seq": 1, "doc": "doc", "sigs": "sigs"}],
    }))
    .unwrap();
    assert_eq!(
        (head.image_slug.as_str(), head.version.as_str()),
        ("azlin-node", "v1.2.3")
    );
    let row = ApproverListRow {
        seq: 1,
        doc: "doc".into(),
        sigs: "sigs".into(),
    };
    assert_eq!(head.approvers, vec![row]);
    // what the node reads back is what it was written as
    let again: ImagePushHead =
        serde_json::from_value(serde_json::to_value(&head).unwrap()).unwrap();
    assert_eq!(again, head);
    // a dev image has no approvals and no lists
    let dev: ImagePushHead = serde_json::from_value(
        json!({"image_slug": "s", "version": "v1", "manifest": "m", "sigs": []}),
    )
    .unwrap();
    assert!(dev.approvals.is_empty() && dev.approvers.is_empty());
    let down: AllowDowngradeRequest = serde_json::from_value(
        json!({"version": "v1", "permission": "azlin-downgrade-v1 key v1 sig"}),
    )
    .unwrap();
    assert_eq!(down.version, "v1");
    let keys: MasterKeysRequest = serde_json::from_value(json!({"keys": ["g1:abc"]})).unwrap();
    assert_eq!(keys.keys, ["g1:abc"]);
    for (what, bad) in [
        (
            "a head without a version",
            json!({"image_slug": "s", "manifest": "m"}),
        ),
        (
            "a head with a number for the slug",
            json!({"image_slug": 1, "version": "v", "manifest": "m"}),
        ),
        (
            "a head with a misspelt key",
            json!({"image_slug": "s", "version": "v", "manifest": "m", "sig": []}),
        ),
    ] {
        assert!(
            serde_json::from_value::<ImagePushHead>(bad.clone()).is_err(),
            "{what}: {bad} was taken"
        );
    }
    for (what, bad) in [
        ("no permission", json!({"version": "v1"})),
        ("no version", json!({"permission": "p"})),
        ("a misspelt key", json!({"version": "v1", "permision": "p"})),
    ] {
        assert!(
            serde_json::from_value::<AllowDowngradeRequest>(bad.clone()).is_err(),
            "{what}: {bad} was taken"
        );
    }
    for (what, bad) in [
        ("no keys", json!({})),
        (
            "a key among the keys that is no text",
            json!({"keys": ["g1:abc", 5]}),
        ),
        ("text for the list", json!({"keys": "g1:abc"})),
        ("a misspelt key", json!({"key": ["g1:abc"]})),
    ] {
        assert!(
            serde_json::from_value::<MasterKeysRequest>(bad.clone()).is_err(),
            "{what}: {bad} was taken"
        );
    }
}

/// RF27 and RF21: `POST /admin/firewall` has a type. `enabled` is needed; an absent `admin_from` and
/// a `null` one are the same (the node keeps its own list) and `[]` is the empty one; `lock_out` is
/// false unless the body says so. A body that is not the type is an error, never the defaults, and
/// what azctl writes has only the keys that were asked for.
#[test]
fn rf21_the_firewall_body_reads_as_its_type_and_no_other() {
    let on: FirewallRequest = serde_json::from_value(json!({"enabled": true})).unwrap();
    assert_eq!(
        (on.enabled, on.admin_from.as_deref(), on.lock_out),
        (true, None, false)
    );
    let null: FirewallRequest =
        serde_json::from_value(json!({"enabled": true, "admin_from": null})).unwrap();
    assert_eq!(
        null, on,
        "null keeps the node's own list as an absent key does"
    );
    let anyone: FirewallRequest =
        serde_json::from_value(json!({"enabled": true, "admin_from": []})).unwrap();
    assert_eq!(anyone.admin_from, Some(vec![]));
    let range: FirewallRequest = serde_json::from_value(
        json!({"enabled": false, "admin_from": ["198.51.100.7"], "lock_out": true}),
    )
    .unwrap();
    assert!(!range.enabled && range.lock_out);
    assert_eq!(range.admin_from, Some(vec!["198.51.100.7".to_string()]));
    for (what, bad) in [
        ("no enabled", json!({})),
        ("text for enabled", json!({"enabled": "yes"})),
        (
            "text for the list",
            json!({"enabled": true, "admin_from": "198.51.100.7"}),
        ),
        (
            "a number in the list",
            json!({"enabled": true, "admin_from": [7]}),
        ),
        (
            "lock_out as text",
            json!({"enabled": true, "lock_out": "true"}),
        ),
        (
            "a misspelt key (denied under test)",
            json!({"enabled": true, "admin_form": []}),
        ),
        ("an empty body", json!(null)),
    ] {
        assert!(
            serde_json::from_value::<FirewallRequest>(bad.clone()).is_err(),
            "{what}: {bad} was taken"
        );
    }
    assert_eq!(serde_json::to_value(&on).unwrap(), json!({"enabled": true}));
    assert_eq!(
        serde_json::to_value(&anyone).unwrap(),
        json!({"enabled": true, "admin_from": []})
    );
    assert_eq!(
        serde_json::to_value(&range).unwrap(),
        json!({"enabled": false, "admin_from": ["198.51.100.7"], "lock_out": true})
    );
}

/// RF27 step 4 (REVIEW28 X-AR4-6): the table of the node's admin routes is consistent. Each route has
/// a method the router knows and a path under the admin prefix, no two routes share a method and a
/// path (nor a path: a path answers one method), and a route parses back from its own method and
/// path and from nothing else.
#[test]
fn rf27_the_route_table_is_consistent_and_parses_back() {
    let mut seen = std::collections::BTreeSet::new();
    let mut paths = std::collections::BTreeSet::new();
    for r in Route::ALL {
        assert!(matches!(r.method(), "GET" | "POST"), "{r:?}");
        assert!(r.path().starts_with(Route::PREFIX), "{r:?}: {}", r.path());
        assert!(
            !r.path().ends_with('/') && !r.path().contains(' '),
            "{r:?}: {}",
            r.path()
        );
        assert!(seen.insert((r.method(), r.path())), "{r:?} twice");
        assert!(paths.insert(r.path()), "{r:?}: a path answers one method");
        assert_eq!(Route::parse(r.method(), r.path()), Some(*r));
        let other = if r.method() == "GET" { "POST" } else { "GET" };
        assert_eq!(Route::parse(other, r.path()), None, "{r:?} with {other}");
    }
    assert_eq!(Route::parse("GET", "/admin/nope"), None);
    assert_eq!(Route::parse("GET", "/health"), None);
    assert!(Route::PG_PREFIX.starts_with(Route::PREFIX));
    for r in Route::ALL {
        let is_pg = matches!(
            r,
            Route::PgStatus
                | Route::PgCheck
                | Route::PgLocate
                | Route::PgDisk
                | Route::PgObject
                | Route::PgRepair
                | Route::PgScrub
                | Route::PgCompact
                | Route::PgIndex
        );
        assert_eq!(
            r.path().starts_with(Route::PG_PREFIX),
            is_pg,
            "{r:?}: the placement groups' routes, and only they, are under {}",
            Route::PG_PREFIX
        );
    }
}

/// X-DELTA-NODE-DATA-17: serde reads a struct from an array as well (field by field, in order), so
/// `[null]` was `{"vswitch": null}` - a removal - and `[true]` was `{"enabled": true}`. The reader
/// of the admin API's bodies takes a JSON object and nothing else; the words say so; whitespace
/// before the brace is JSON's.
#[test]
fn x_delta_node_data_17_a_body_is_a_json_object_or_it_is_refused() {
    // the positional forms serde accepts, shown on the types: this is what `parse_object` is for
    let positional: VswitchRequest = serde_json::from_slice(b"[null]").expect("serde takes it");
    assert_eq!(positional.vswitch, Patch::Clear, "a removal from an array");
    let positional: FirewallRequest = serde_json::from_slice(b"[true]").expect("serde takes it");
    assert!(positional.enabled);
    let positional: PurgeMovedRequest =
        serde_json::from_slice(br#"["d-x", true]"#).expect("serde takes it");
    assert_eq!(
        (positional.bucket.as_str(), positional.early),
        ("d-x", true)
    );
    // ... and the admin port's reader refuses all of them
    for (what, body) in [
        ("an array", b"[null]".as_slice()),
        ("an array with a value", b"[true]"),
        ("two positions", br#"["d-x", true]"#),
        ("a bare null", b"null"),
        ("a bare string", b"\"d-x\""),
        ("a number", b"7"),
        ("nothing", b""),
        ("blanks", b" \n\t\r"),
    ] {
        let refused = parse_object::<PurgeMovedRequest>(body).expect_err(what);
        assert!(
            refused.to_string().contains("JSON object"),
            "{what}: {refused}"
        );
    }
    let refused = parse_object::<VswitchRequest>(b"[null]").expect_err("a removal from an array");
    assert!(refused.to_string().contains("JSON object"), "{refused}");
    // an object is serde's: with JSON's whitespace in front, a bad one stays serde's refusal
    let ok: PurgeMovedRequest = parse_object(b" \n\t\r{\"bucket\":\"d-x\"}").unwrap();
    assert_eq!((ok.bucket.as_str(), ok.early), ("d-x", false));
    let removal: VswitchRequest = parse_object(br#"{"vswitch": null}"#).unwrap();
    assert_eq!(
        removal.vswitch,
        Patch::Clear,
        "the explicit null still removes"
    );
    let bad = parse_object::<PurgeMovedRequest>(br#"{"bucket": 5}"#).expect_err("a bucket of 5");
    assert!(!bad.to_string().contains("JSON object"), "{bad}");
}

/// X-DELTA-NODE-DATA-18: the body of `POST /admin/control-token` is a type of `admin_doc` like the
/// other eight: the three keys, typed, none optional; what azctl sends is what the node reads.
#[test]
fn x_delta_node_data_18_the_control_token_request_is_typed_and_round_trips() {
    let sent = ControlTokenRequest {
        token: "eyJ.a.b".into(),
        gen: 3,
        sig: "c2ln".into(),
    };
    let wire = serde_json::to_value(&sent).unwrap();
    assert_eq!(wire, json!({"token": "eyJ.a.b", "gen": 3, "sig": "c2ln"}));
    let back: ControlTokenRequest = parse_object(wire.to_string().as_bytes()).unwrap();
    assert_eq!(back, sent);
    // the token is a `Secret`: the derived `Debug` of the request (a log line, a panic message, an
    // error chain) never shows it (the secret gate reads a field named like a token; it was a
    // plain `String`)
    let shown = format!("{sent:?}");
    assert!(!shown.contains("eyJ.a.b"), "{shown}");
    assert!(shown.contains("<redacted>"), "{shown}");
    for bad in [
        json!({"token": "t", "gen": 3}),
        json!({"token": "t", "sig": "s"}),
        json!({"gen": 3, "sig": "s"}),
        json!({"token": "t", "gen": "3", "sig": "s"}),
        json!({"token": "t", "gen": 3, "sig": "s", "extra": 1}),
    ] {
        assert!(
            parse_object::<ControlTokenRequest>(bad.to_string().as_bytes()).is_err(),
            "{bad} was taken (the tests build with deny_unknown_fields)"
        );
    }
}

/// X-DELTA-NODE2-4: init's status says whether this boot runs a release that is pending its promotion,
/// and s3d reads it (a node in that state must not tell its Raft group it speaks a protocol the
/// release before it cannot read). The new writer's `pending` reads back as it was written; a status
/// from an init before the part - no `upgrade` key at all - reads as no upgrade, so a node that never
/// heard of the field is never held at the base protocol.
#[test]
fn x_delta_node2_4_init_s_status_says_whether_the_release_is_pending_and_an_older_init_says_nothing(
) {
    let pending = NetStatus {
        upgrade: UpgradeStatus { pending: true },
        ..Default::default()
    };
    let text = serde_json::to_string(&pending).unwrap();
    assert!(text.contains(r#""upgrade":{"pending":true}"#), "{text}");
    let back: NetStatus = serde_json::from_str(&text).unwrap();
    assert_eq!(back, pending);
    // an older init: the document has no `upgrade`
    let mut old = serde_json::to_value(NetStatus::default()).unwrap();
    old.as_object_mut()
        .and_then(|o| o.remove("upgrade"))
        .expect("the part is written");
    let read: NetStatus = serde_json::from_value(old).unwrap();
    assert!(
        !read.upgrade.pending,
        "a status without the part read as pending"
    );
}

/// X-DELTA-EDGE T29 and T30: the two faults the node's writer tests plant (`fsync_error`, a failed
/// `fdatasync` after the appends landed; `create_error`, the rollover meeting a full file system)
/// are fields of the document `/admin/fault` takes, by the names the harness sends. A misspelled
/// field or error name is refused, never a no-op (K13); a disk fault that sets neither writes a
/// document without them, so a status of this node still reads where the fields are not known
/// (the document's rules: a new field is optional).
#[test]
fn x_delta_edge_the_fsync_and_the_create_faults_read_by_their_names_and_a_misspelling_is_refused() {
    let f: DiskFault = serde_json::from_value(json!({
        "fsync_error": "enospc",
        "create_error": {"after_creates": 1, "error": "eio"},
    }))
    .unwrap();
    assert_eq!(f.fsync_error, Some(DiskError::Enospc));
    assert_eq!(
        f.create_error,
        Some(CreateFault {
            after_creates: 1,
            error: DiskError::Eio
        })
    );
    let back: DiskFault = serde_json::from_value(serde_json::to_value(&f).unwrap()).unwrap();
    assert_eq!(back, f, "the faults read back as they were written");
    // a creation fault that names no error is a full file system, and one that lets none through
    let all: DiskFault = serde_json::from_value(json!({"create_error": {}})).unwrap();
    assert_eq!(all.create_error, Some(CreateFault::default()));
    assert_eq!(CreateFault::default().error, DiskError::Enospc);
    // neither set: the fields are left out of the document
    let plain = serde_json::to_value(DiskFault::default()).unwrap();
    assert!(
        plain.get("fsync_error").is_none() && plain.get("create_error").is_none(),
        "{plain}"
    );
    for bad in [
        json!({"fsync_err": "eio"}),
        json!({"fsync_error": "enospace"}),
        json!({"create_error": {"after": 1}}),
        json!({"create_error": {"error": "ebadf"}}),
    ] {
        assert!(
            serde_json::from_value::<DiskFault>(bad.clone()).is_err(),
            "{bad} was taken"
        );
    }
}

/// REVIEW28 X-AR3-NC4: the audit counted one "read back" whether it had compared BLAKE3 hashes, the
/// MD5 an ETag is, or only the size. `count_read` is the one place the counts move: `read_back` is
/// the versions a hash vouched for (BLAKE3 plus MD5), a size alone is its own count and never a
/// verified one, and every read adds its bytes. A pass from a node of before the fields reads with
/// zeros, and the methods have their names on the wire.
#[test]
fn x_ar3_nc4_a_read_back_counts_by_its_method_and_a_size_alone_is_no_verification() {
    let mut p = AuditPass::default();
    p.count_read(VerifyMethod::Blake3, ByteSize::new(10));
    p.count_read(VerifyMethod::Blake3, ByteSize::new(2));
    p.count_read(VerifyMethod::Md5, ByteSize::new(5));
    p.count_read(VerifyMethod::SizeOnly, ByteSize::new(7));
    assert_eq!(
        (p.read_back, p.by_blake3, p.by_md5, p.size_only),
        (3, 2, 1, 1),
        "a size alone is not a read back that was verified: {p:?}"
    );
    assert_eq!(p.read_back, p.by_blake3 + p.by_md5);
    assert_eq!(
        p.read_bytes.get(),
        24,
        "every read counts toward the budget"
    );
    let verifying: Vec<&str> = VerifyMethod::ALL
        .iter()
        .filter(|m| m.verifies())
        .map(|m| m.name())
        .collect();
    assert_eq!(verifying, ["blake3", "md5"]);
    assert_eq!(
        serde_json::to_value(VerifyMethod::SizeOnly).unwrap(),
        json!("size_only")
    );
    for m in VerifyMethod::ALL {
        assert_eq!(serde_json::to_value(m).unwrap(), json!(m.name()));
    }
    // a pass written before the fields
    let old: AuditPass = serde_json::from_value(json!({
        "started_at": 1, "done_at": 2, "checked": 3, "read_back": 2, "read_bytes": 10,
        "found": 0, "rewritten": 0, "gaps": [],
    }))
    .unwrap();
    assert_eq!((old.by_blake3, old.by_md5, old.size_only), (0, 0, 0));
    assert_eq!(old.read_back, 2);
}

/// Whether a peer answers is one word of a short list; a word of a newer node is "not known" to this build, never "answers".
#[test]
fn a_word_for_a_peer_s_link_that_nobody_knows_is_not_known() {
    let words = [
        (PeerLink::ThisNode, "\"this_node\""),
        (PeerLink::NotListed, "\"not_listed\""),
        (PeerLink::NotAsked, "\"not_asked\""),
        (PeerLink::NeverAnswered, "\"never_answered\""),
        (PeerLink::Answers, "\"answers\""),
        (PeerLink::Doubtful, "\"doubtful\""),
        (PeerLink::Silent, "\"silent\""),
        (PeerLink::Returning, "\"returning\""),
        (PeerLink::NotKnown, "\"not_known\""),
    ];
    for (link, word) in words {
        assert_eq!(serde_json::to_string(&link).unwrap(), word);
        assert_eq!(serde_json::from_str::<PeerLink>(word).unwrap(), link);
    }
    let newer = serde_json::from_str::<PeerLink>("\"half_open\"").unwrap();
    assert_eq!(newer, PeerLink::NotKnown);
}
