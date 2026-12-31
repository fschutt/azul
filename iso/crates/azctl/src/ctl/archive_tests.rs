//! `azctl archive`'s rules, on a temporary folder (no Turso, no network): an archive holds every
//! object as stored and reads back whole or names what is wrong; only an export read back whole
//! and MAC'd by us drops a live copy; the review list shows every unpaid drive's timeline and
//! the operator's next step, and no contact Azlin does not have; nothing here deletes data.

use super::super::faulty_db_tests::sign_drives;
use super::*;

const DAY: i64 = 86_400;
const LOCKED: i64 = 1_792_540_800;
/// A day after the read-back the tests stamp (`LOCKED + 2 * DAY`): inside the 48 hours a verification
/// is good for (B4-16).
const AFTER_VERIFY: UnixSecs<OperatorClock> = UnixSecs::new(LOCKED + 3 * DAY);

fn master() -> MasterKey {
    MasterKey::new(0, [7; 32])
}

/// An archive of drive `d_x` in `root` holding `objects` (key, bytes), finished and signed.
fn write(root: &Path, objects: &[(&str, &[u8])]) -> Summary {
    let mut listed = Vec::new();
    for (i, (key, bytes)) in objects.iter().enumerate() {
        let n = i as u64 + 1;
        let mut w = ObjectWriter::create(root, n).unwrap();
        // a big object comes in parts: the writer takes them as they come
        for part in bytes.chunks(3) {
            w.write(part).unwrap();
        }
        let (size, blake3) = w.finish().unwrap();
        listed.push(ManifestObject {
            n,
            key: key.to_string(),
            size,
            blake3,
            etag: format!("\"e{n}\""),
            last_modified: "2026-07-01T00:00:00Z".into(),
            content_type: "application/octet-stream".into(),
            headers: vec![("x-amz-meta-azl1-size".into(), size.to_string())],
        });
    }
    let manifest = Manifest {
        format: FORMAT.into(),
        drive: "d_x".into(),
        bucket: "d-x".into(),
        block_id: 1,
        locked_at: LOCKED,
        exported_at: LOCKED + DAY,
        exported_by: "ctl:op".into(),
        objects: listed,
    };
    let control = json!({"drive": "d_x"});
    finish_archive(root, &manifest, &control, &master()).unwrap()
}

fn trusted() -> Vec<String> {
    vec![master().public_b64()]
}

const OBJECTS: &[(&str, &[u8])] = &[
    (".azlin/index.db", b"encrypted index bytes"),
    ("data/ab/ab12", b"ciphertext, never opened"),
    ("empty", b""),
];

#[test]
fn an_archive_holds_every_object_as_stored_and_reads_back_whole() {
    let dir = tempfile::tempdir().unwrap();
    let summary = write(dir.path(), OBJECTS);
    assert_eq!(summary.objects, 3);
    assert_eq!(summary.bytes, 21 + 24);
    let checked = check_archive(dir.path(), &trusted()).expect("whole");
    assert_eq!(checked.manifest.objects.len(), 3);
    assert_eq!(checked.summary, summary);
    // the bytes on the disk are the ones that came, under a number, never under their key
    let first = std::fs::read(dir.path().join(object_file(1))).unwrap();
    assert_eq!(first, b"encrypted index bytes");
    assert_eq!(object_file(1), "objects/00000/00000001.obj");
    assert_eq!(object_file(12_345), "objects/00012/00012345.obj");
    for name in [MANIFEST, SUMMARY, CONTROL, README] {
        assert!(dir.path().join(name).is_file(), "{name}");
    }
    let readme = std::fs::read_to_string(dir.path().join(README)).unwrap();
    // the one offline copy, with no date: nothing deletes it on its own (the owner, 2026-10-29)
    assert!(readme.contains("the one offline copy"), "{readme}");
    assert!(
        !readme.contains("until") && !readme.contains("at the least"),
        "no time is promised: {readme}"
    );
}

#[test]
fn a_changed_byte_a_missing_object_or_another_manifest_is_named() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), OBJECTS);
    // one byte of an object changed on the disk
    let path = dir.path().join(object_file(2));
    let mut bytes = std::fs::read(&path).unwrap();
    bytes[0] ^= 1;
    std::fs::write(&path, &bytes).unwrap();
    // another object's file gone
    std::fs::remove_file(dir.path().join(object_file(3))).unwrap();
    let problems = check_archive(dir.path(), &trusted())
        .expect_err("not whole")
        .problems()
        .to_vec();
    assert!(
        problems.iter().any(|p| p.contains("data/ab/ab12")),
        "{problems:?}"
    );
    assert!(
        problems.iter().any(|p| p.contains("\"empty\"")),
        "{problems:?}"
    );
    // a manifest that is not the one the summary signed
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), OBJECTS);
    let m = dir.path().join(MANIFEST);
    let text = std::fs::read_to_string(&m)
        .unwrap()
        .replace("ctl:op", "ctl:someone");
    std::fs::write(&m, text).unwrap();
    let problems = check_archive(dir.path(), &trusted())
        .expect_err("another manifest")
        .problems()
        .to_vec();
    assert!(
        problems
            .iter()
            .any(|p| p.contains("not the one the summary names")),
        "{problems:?}"
    );
}

#[test]
fn a_summary_not_signed_by_one_of_our_generations_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), OBJECTS);
    let other = MasterKey::new(1, [9; 32]).public_b64();
    let problems = check_archive(dir.path(), &[other])
        .expect_err("not ours")
        .problems()
        .to_vec();
    assert!(
        problems.iter().any(|p| p.contains("not ours")),
        "{problems:?}"
    );
    // a summary whose counts were edited no longer verifies
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), OBJECTS);
    let s = dir.path().join(SUMMARY);
    let mut summary: Summary = serde_json::from_slice(&std::fs::read(&s).unwrap()).unwrap();
    summary.objects = 2;
    std::fs::write(&s, serde_json::to_vec_pretty(&summary).unwrap()).unwrap();
    let problems = check_archive(dir.path(), &trusted())
        .expect_err("edited")
        .problems()
        .to_vec();
    assert!(
        problems
            .iter()
            .any(|p| p.contains("signature does not verify")),
        "{problems:?}"
    );
}

#[test]
fn an_archive_is_never_written_over() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), OBJECTS);
    assert!(
        ObjectWriter::create(dir.path(), 1).is_err(),
        "an object file"
    );
    let m = Manifest {
        format: FORMAT.into(),
        drive: "d_x".into(),
        bucket: "d-x".into(),
        block_id: 1,
        locked_at: LOCKED,
        exported_at: LOCKED,
        exported_by: "ctl:op".into(),
        objects: vec![],
    };
    assert!(
        finish_archive(dir.path(), &m, &json!({}), &master()).is_err(),
        "a manifest"
    );
    assert_eq!(archive_dir_name("d_x", LOCKED), "d_x-20261021");
}

#[test]
fn a_live_object_the_archive_lacks_or_holds_otherwise_is_named() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), OBJECTS);
    let m = check_archive(dir.path(), &trusted()).unwrap().manifest;
    let live = |key: &str, size: u64, etag: &str| ListedObject {
        key: key.into(),
        size,
        etag: etag.into(),
        last_modified: String::new(),
    };
    let same = vec![
        live(".azlin/index.db", 21, "\"e1\""),
        live("data/ab/ab12", 24, "\"e2\""),
        live("empty", 0, "\"e3\""),
    ];
    assert!(missing_from_archive(&m, &same).is_empty());
    let more = vec![
        live(".azlin/index.db", 21, "\"e1\""),
        live("data/ab/ab12", 24, "\"other\""),
        live("data/cd/cd34", 5, "\"e9\""),
    ];
    let found = missing_from_archive(&m, &more);
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(found
        .iter()
        .any(|p| p.contains("data/cd/cd34") && p.contains("not in the archive")));
    assert!(found
        .iter()
        .any(|p| p.contains("data/ab/ab12") && p.contains("changed")));
}

fn exported(verified: Option<i64>, mac_by: Option<&MasterKey>) -> ArchiveRow {
    let hash = "ab".repeat(32);
    let mac = match (verified, mac_by) {
        (Some(v), Some(m)) => Some(rowsig::row_mac(
            m,
            &export_msg(
                "d_x",
                LOCKED,
                "AZ-COLD-07",
                "/Volumes/AZ-COLD-07/d_x-20261021",
                &hash,
                3,
                45,
                v,
            ),
        )),
        _ => None,
    };
    ArchiveRow {
        locked_at: LOCKED,
        state: "locked".into(),
        disk_label: Some("AZ-COLD-07".into()),
        disk_path: Some("/Volumes/AZ-COLD-07/d_x-20261021".into()),
        exported_at: Some(LOCKED + DAY),
        exported_by: Some("ctl:op".into()),
        objects: Some(3),
        bytes: Some(45),
        manifest_blake3: Some(hash),
        verified_at: verified,
        released_at: None,
        mac,
        proof_at: None,
        proof_key: None,
        restore_requested_at: None,
        restored_at: None,
    }
}

#[test]
fn only_an_export_read_back_whole_and_macd_by_us_drops_a_live_copy() {
    let masters = [master()];
    let mut none = exported(None, None);
    none.disk_label = None;
    none.manifest_blake3 = None;
    assert!(
        VerifiedExport::of("d_x", &none, &masters).is_err(),
        "no export"
    );
    let unread = exported(None, None);
    let e = VerifiedExport::of("d_x", &unread, &masters).unwrap_err();
    assert!(e.contains("archive verify"), "{e}");
    // a database writer who set verified_at without our MAC
    let mut forged = exported(Some(LOCKED + 2 * DAY), None);
    forged.mac = Some("g0:00".into());
    assert!(
        VerifiedExport::of("d_x", &forged, &masters).is_err(),
        "no MAC of ours"
    );
    let theirs = exported(Some(LOCKED + 2 * DAY), Some(&MasterKey::new(0, [9; 32])));
    assert!(
        VerifiedExport::of("d_x", &theirs, &masters).is_err(),
        "another master"
    );
    // a MAC'd row whose disk was changed afterwards
    let mut moved = exported(Some(LOCKED + 2 * DAY), Some(&master()));
    moved.disk_label = Some("AZ-COLD-08".into());
    assert!(
        VerifiedExport::of("d_x", &moved, &masters).is_err(),
        "the facts it covers"
    );
    let good = exported(Some(LOCKED + 2 * DAY), Some(&master()));
    let v = VerifiedExport::of("d_x", &good, &masters).expect("verified");
    assert_eq!(v.disk_label, "AZ-COLD-07");
    assert_eq!(v.objects, 3);
}

/// TESTREVIEW27 (archive_tests.rs:246): every fact the export's MAC covers is checked - a forged
/// row that changes any one of them (the drive, its lock time, the disk, the folder, the
/// manifest, the object or byte count, the verify time) drops no live copy.
#[test]
fn changing_any_macd_field_unverifies_the_export() {
    let masters = [master()];
    let good = exported(Some(LOCKED + 2 * DAY), Some(&master()));
    assert!(VerifiedExport::of("d_x", &good, &masters).is_ok());
    let changes: Vec<(&str, Box<dyn Fn(&mut ArchiveRow)>)> = vec![
        ("locked_at", Box::new(|r| r.locked_at += 1)),
        (
            "disk_label",
            Box::new(|r| r.disk_label = Some("AZ-COLD-08".into())),
        ),
        (
            "disk_path",
            Box::new(|r| r.disk_path = Some("/Volumes/other".into())),
        ),
        (
            "manifest_blake3",
            Box::new(|r| r.manifest_blake3 = Some("cd".repeat(32))),
        ),
        ("objects", Box::new(|r| r.objects = Some(4))),
        ("bytes", Box::new(|r| r.bytes = Some(46))),
        (
            "verified_at",
            Box::new(|r| r.verified_at = r.verified_at.map(|v| v + 1)),
        ),
    ];
    for (field, change) in changes {
        let mut forged = good.clone();
        change(&mut forged);
        assert!(
            VerifiedExport::of("d_x", &forged, &masters).is_err(),
            "{field} changed under the MAC"
        );
    }
    assert!(
        VerifiedExport::of("d_y", &good, &masters).is_err(),
        "another drive's row"
    );
}

#[test]
fn the_review_list_shows_each_drive_s_timeline_and_the_operator_s_next_step() {
    let period = LOCKED - 104 * DAY;
    let grace = review_row("d_x", "active", period, None, period + DAY);
    assert_eq!(grace.stage, "grace");
    assert_eq!(grace.read_only_at, period + 14 * DAY);
    assert_eq!(grace.locks_at, LOCKED);
    assert!(
        !grace.task && grace.next.contains("locked from"),
        "{}",
        grace.next
    );
    let ro = review_row("d_x", "read_only", period, None, period + 20 * DAY);
    assert_eq!(ro.stage, "read_only");
    assert!(
        !ro.task,
        "the app warns and rescues; nothing for the operator yet"
    );
    let mut a = exported(None, None);
    a.exported_at = None;
    let fresh = review_row("d_x", "archived", period, Some(a), LOCKED + DAY);
    assert_eq!(fresh.stage, "locked");
    assert!(
        fresh.task && fresh.next.contains("azctl archive export d_x"),
        "{}",
        fresh.next
    );
    let unread = review_row(
        "d_x",
        "archived",
        period,
        Some(exported(None, None)),
        LOCKED + DAY,
    );
    assert!(
        unread.task && unread.next.contains("azctl archive verify d_x"),
        "{}",
        unread.next
    );
    let read = exported(Some(LOCKED + 2 * DAY), Some(&master()));
    let ready = review_row(
        "d_x",
        "archived",
        period,
        Some(read.clone()),
        LOCKED + 3 * DAY,
    );
    assert!(
        ready.task && ready.next.contains("release-live d_x"),
        "{}",
        ready.next
    );
    let mut gone = read.clone();
    gone.released_at = Some(LOCKED + 3 * DAY);
    let kept = review_row(
        "d_x",
        "archived",
        period,
        Some(gone.clone()),
        LOCKED + 4 * DAY,
    );
    assert!(
        !kept.task && kept.next.contains("AZ-COLD-07"),
        "{}",
        kept.next
    );
    // its owner proved it and paid: the operator's task names the disk
    let mut pending = gone.clone();
    pending.state = "restore_pending".into();
    let task = review_row(
        "d_x",
        "restore_pending",
        period,
        Some(pending),
        LOCKED + 400 * DAY,
    );
    assert_eq!(task.stage, "restore_pending");
    assert!(task.task, "a task");
    assert!(
        task.next.contains("AZ-COLD-07") && task.next.contains("azctl archive import d_x"),
        "{}",
        task.next
    );
    // years later: no date ends an archive, so nothing becomes the operator's task, and
    // nothing deletes it
    let old = review_row("d_x", "archived", period, Some(gone), LOCKED + 3651 * DAY);
    assert!(!old.task, "{}", old.next);
    assert!(old.next.contains("AZ-COLD-07"), "{}", old.next);
    assert!(
        !old.next.contains("until") && !old.next.contains("delete "),
        "{}",
        old.next
    );
}

#[test]
fn the_review_list_claims_no_contact_azlin_does_not_have() {
    assert!(CONTACT.starts_with("none on file"));
    assert!(CONTACT.contains("never links a payment"));
    let doc = ReviewDoc {
        drives: vec![],
        to_erase: vec![],
        contact: CONTACT.to_string(),
    };
    assert!(review_text(&doc).contains("contact: none on file"));
}

#[test]
fn the_disk_label_comes_from_where_the_disk_is_mounted() {
    assert_eq!(
        disk_label_of(Path::new("/Volumes/AZ-COLD-07/archives")).as_deref(),
        Some("AZ-COLD-07")
    );
    assert_eq!(
        disk_label_of(Path::new("/media/op/AZCOLD8")).as_deref(),
        Some("AZCOLD8")
    );
    assert_eq!(
        disk_label_of(Path::new("/run/media/op/AZCOLD9/x")).as_deref(),
        Some("AZCOLD9")
    );
    assert_eq!(
        disk_label_of(Path::new("/mnt/cold1")).as_deref(),
        Some("cold1")
    );
    assert_eq!(
        disk_label_of(Path::new("/home/op/archives")),
        None,
        "say --label"
    );
}

/// The account policy (V7) for the archive: nothing here deletes a customer's data. The only
/// path that drops a live copy is `release_live`, and it takes a [`VerifiedExport`]: a move to
/// the offline disk, which holds every object, never a deletion.
#[test]
fn nothing_in_the_archive_deletes_data_and_a_live_copy_goes_only_after_a_verified_export() {
    let source = include_str!("archive.rs");
    // test items and comments left out by the lexer (the shared source gate's reading); SQL in
    // any case (TESTREVIEW27 archive_tests.rs:461: `DELETE FROM` in capitals passed)
    let code: String = azlin_proto::pins::gate::code(source);
    let lower = code.to_lowercase();
    for sign in [
        "bucket_delete",
        "deleted_at = ",
        "delete_objects(",
        "delete_object(",
        "delete_all(",
        "delete from drives",
        "delete from buckets",
        "delete from drive_archives",
        "delete from access_keys",
        "remove_file",
        "remove_dir",
        "bucketpurge",
        "purgebucketpage",
    ] {
        assert!(!lower.contains(sign), "archive.rs: {sign}");
    }
    // the only `delete from` is the knob's own row
    for (at, _) in lower.match_indices("delete from ") {
        assert!(
            lower[at..].starts_with("delete from node_config where key = ?"),
            "archive.rs: {}",
            &code[at..(at + 60).min(code.len())]
        );
    }
    let purges: Vec<usize> = code
        .match_indices("/admin/purge-archived")
        .map(|(i, _)| i)
        .collect();
    assert_eq!(purges.len(), 1, "one purge call");
    let release = code
        .find("pub async fn release_live_at")
        .expect("release_live_at");
    let after = code[release..]
        .find("\npub async fn ")
        .map_or(code.len(), |n| release + n);
    assert!(
        purges[0] > release && purges[0] < after,
        "the purge call is in release_live"
    );
    let body = &code[release..after];
    let checked = body.find("VerifiedExport::of").expect("a verified export");
    assert!(checked < purges[0] - release, "checked before the purge");
    // the export is kept and the knob is made of it: one made and dropped (`let _ =`) before the
    // purge would not give the value the leader checks
    assert!(
        body.contains("let moved = VerifiedExport::of("),
        "release_live keeps its verified export"
    );
    let value = body
        .find("bucket_archive_value(moved.verified_at.get(), &moved.manifest_blake3)")
        .expect("the knob's value is the verified export's");
    assert!(value < purges[0] - release, "made before the purge");
}

/// ARCH27 K2-21, on Turso's SQL: release-live claims the drop of a live copy in the archive row
/// before anything is dropped, and only while the drive is still locked. A restore of its owner
/// that came first (the drive open again) refuses the claim, so its files stay live; one that
/// comes after the claim does not open the drive at once (its files may be going).
#[test]
fn k2_21_a_live_copy_is_claimed_for_its_drop_only_while_the_drive_stays_locked() {
    let dir = tempfile::tempdir().unwrap();
    let vars = [("AZLIN_SECRET_TRIAL_TOKEN_MASTER", master().entry())];
    super::super::schema::tests::with_db_vars(dir.path(), "trial", &vars, |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let (block, _) = ctl
            .block_create("b1", "http://b1.test", 2, 1, "local")
            .await
            .unwrap();
        for (id, bucket) in [("d_x", "d-x"), ("d_y", "d-y")] {
            ctl.bucket_create(
                bucket,
                &block,
                azlin_proto::units::ByteSize::gib(1),
                false,
                azlin_proto::units::Days::new(14),
            )
            .await
            .unwrap();
            let lock = |_: &mut azlin_proto::control::Bucket,
                        h: &mut azlin_proto::control::Holds| {
                h.hold(azlin_proto::control::ReadOnlyWhy::Archived)
            };
            azlin_proto::rowsig::update_bucket(&ctl.client, &master(), bucket, lock)
                .await
                .unwrap();
            for sql in [
                format!("insert into drives(id, bucket, block_id, tier, quota_bytes, status, period_until, created_at) values('{id}', '{bucket}', {}, 'personal', 1, 'archived', 100, 1)", block.id),
                format!("insert into drive_archives(drive, bucket, locked_at, period_until, state, verified_at, mac) values('{id}', '{bucket}', 500, 100, 'locked', 600, 'g0:m')"),
            ] {
                ctl.client.execute(&sql, vec![]).await.unwrap();
            }
        }
        sign_drives(&ctl).await;
        let reopening = |drive: &'static str, bucket: &'static str| azlin_token::archive::Reopen {
            drive,
            bucket,
            period_until: 100,
            pay_through: 50,
            locked_at: 500,
            live: true,
        };
        let released = |drive: &'static str| {
            let c = ctl.client.clone();
            async move {
                let sql = "select released_at from drive_archives where drive = ?";
                let r = c.query(sql, args![drive]).await.unwrap();
                r.first().and_then(|r| r.opt_i64("released_at"))
            }
        };
        // d_x: its owner's restore first, then release-live
        let opened = azlin_token::archive::reopen(
            &ctl.client,
            &ctl.client,
            &master(),
            azlin_proto::rowsig::DriveMacs::knob_only(&[master()]),
            &reopening("d_x", "d-x"),
            "policy",
            1_000,
        )
        .await
        .unwrap();
        assert!(opened, "the files never left: it opens at once");
        let refused = claim_release(&ctl, "d_x", 500, (600, "g0:m"), 1_100).await;
        assert!(refused.is_err(), "the owner got it back: no drop");
        assert_eq!(released("d_x").await, None, "its files stay live");
        // d_y: release-live's claim first, then the restore
        claim_release(&ctl, "d_y", 500, (600, "g0:m"), 1_100)
            .await
            .unwrap();
        assert!(released("d_y").await.is_some());
        let opened = azlin_token::archive::reopen(
            &ctl.client,
            &ctl.client,
            &master(),
            azlin_proto::rowsig::DriveMacs::knob_only(&[master()]),
            &reopening("d_y", "d-y"),
            "policy",
            1_200,
        )
        .await
        .unwrap();
        assert!(!opened, "its live copy is going: no open at once");
        let status = ctl
            .client
            .query("select status from drives where id = 'd_y'", vec![])
            .await
            .unwrap();
        assert_eq!(status.first().unwrap().str("status"), "archived");
        let row = azlin_proto::rowsig::read_bucket(&ctl.client, "d-y")
            .await
            .unwrap()
            .unwrap();
        assert!(row.bucket.is_archived(), "still locked: {row:?}");
    });
}

/// TESTREVIEW27 (e2e_archive.rs:215), on Turso's SQL: the latest verify decides. After a verify
/// that passed, a byte of the offline copy flips and the next verify fails: the row is no longer
/// verified, its MAC is gone, the drive's log names the failed read-back, and release-live refuses
/// to drop the live copy (nothing claimed, no knob for the leader). Before, the failed verify left
/// the earlier pass in place and release-live dropped the one good copy.
#[test]
fn a_failed_verify_after_a_good_one_blocks_release_live() {
    let dir = tempfile::tempdir().unwrap();
    let disk = tempfile::tempdir().unwrap();
    let summary = write(disk.path(), OBJECTS);
    let path = disk.path().display().to_string();
    let vars = [("AZLIN_SECRET_TRIAL_TOKEN_MASTER", master().entry())];
    super::super::schema::tests::with_db_vars(dir.path(), "trial", &vars, |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let (block, _) = ctl
            .block_create("b1", "http://b1.test", 2, 1, "local")
            .await
            .unwrap();
        ctl.bucket_create(
            "d-x",
            &block,
            azlin_proto::units::ByteSize::gib(1),
            false,
            azlin_proto::units::Days::new(14),
        )
        .await
        .unwrap();
        let lock = |_: &mut azlin_proto::control::Bucket, h: &mut azlin_proto::control::Holds| {
            h.hold(azlin_proto::control::ReadOnlyWhy::Archived)
        };
        azlin_proto::rowsig::update_bucket(&ctl.client, &master(), "d-x", lock)
            .await
            .unwrap();
        // the row as a verify that read the whole copy back leaves it
        let verified_day = LOCKED + 2 * DAY;
        let (objects, bytes) = (summary.objects as i64, summary.bytes as i64);
        let mac = rowsig::row_mac(
            &master(),
            &export_msg(
                "d_x",
                LOCKED,
                "AZ-COLD-07",
                &path,
                &summary.manifest_blake3,
                objects,
                bytes,
                verified_day,
            ),
        );
        ctl.client
            .execute(
                &format!("insert into drives(id, bucket, block_id, tier, quota_bytes, status, period_until, created_at) values('d_x', 'd-x', {}, 'personal', 1, 'archived', 100, 1)", block.id),
                vec![],
            )
            .await
            .unwrap();
        ctl.client
            .execute(
                "insert into drive_archives(drive, bucket, locked_at, period_until, state, disk_label, disk_path, exported_at, exported_by, objects, bytes, manifest_blake3, verified_at, mac) values('d_x', 'd-x', ?, 100, 'locked', 'AZ-COLD-07', ?, ?, 'ctl:op', ?, ?, ?, ?, ?)",
                args![LOCKED, path.clone(), LOCKED + DAY, objects, bytes, summary.manifest_blake3.clone(), verified_day, mac],
            )
            .await
            .unwrap();
        sign_drives(&ctl).await;
        let before = facts(&ctl, "d_x").await.unwrap();
        VerifiedExport::of("d_x", before.archive.as_ref().unwrap(), &[master()])
            .expect("the good verify would drop the live copy");
        // a byte of an object flips on the offline disk: the next verify fails
        let file = std::path::Path::new(&path).join(object_file(2));
        let mut damaged = std::fs::read(&file).unwrap();
        damaged[0] ^= 0xff;
        std::fs::write(&file, &damaged).unwrap();
        let failed = verify(&ctl, "d_x", None).await;
        let e = failed.expect_err("a damaged copy verified");
        assert!(format!("{e:#}").contains("not whole"), "{e:#}");
        let after = facts(&ctl, "d_x").await.unwrap();
        let a = after.archive.clone().unwrap();
        assert_eq!(
            a.verified_at, None,
            "the earlier pass outlived the failed verify: {a:?}"
        );
        assert_eq!(a.mac, None, "{a:?}");
        let log = ctl
            .client
            .query(
                "select detail from lockdown_log where drive = 'd_x' and action = 'archive_verify_failed'",
                vec![],
            )
            .await
            .unwrap();
        assert_eq!(log.len(), 1, "the drive's log names the failed read-back");
        // release-live refuses: nothing claimed, no knob set for the block's leader
        let ops = super::super::ops::Ops {
            ctl,
            env: "trial".into(),
            cfg: Default::default(),
            http: azinit::util::http::build_client(std::time::Duration::from_secs(30)),
            down_secs: azlin_proto::units::Secs::new(120),
            orders: Default::default(),
        };
        let refused = release_live(&ops, "d_x", true, false)
            .await
            .expect_err("release-live dropped the live copy on a failed verify");
        assert!(
            format!("{refused:#}").contains("not read back"),
            "{refused:#}"
        );
        let row = ops
            .ctl
            .client
            .query(
                "select released_at from drive_archives where drive = 'd_x'",
                vec![],
            )
            .await
            .unwrap();
        assert_eq!(
            row.first().unwrap().opt_i64("released_at"),
            None,
            "a drop was claimed"
        );
        let knob = ops
            .ctl
            .client
            .query(
                "select 1 from node_config where key = ?",
                args![azlin_proto::control::bucket_archive_key("d-x")],
            )
            .await
            .unwrap();
        assert!(knob.is_empty(), "the purge knob was set");
        // a claim made on the stale pass is refused as well: it is no longer the latest verify
        let stale = claim_release(
            &ops.ctl,
            "d_x",
            LOCKED,
            (verified_day, mac_of(&before)),
            1_100,
        )
        .await;
        assert!(
            stale.is_err(),
            "a claim on a verify that is no longer the latest"
        );
    });
}

fn mac_of(f: &Facts) -> &str {
    f.archive
        .as_ref()
        .and_then(|a| a.mac.as_deref())
        .unwrap_or_default()
}

/// TESTREVIEW27 archive_tests.rs:418: the guard against dropping a live copy too early was a
/// source-text grep. Run against a stand-in database: `release-live` with an export that is not
/// MAC'd by us, with a bucket that is not locked, or for a drive that is not locked is refused,
/// and writes no purge knob, the one thing that lets a leader drop the live copy.
#[test]
fn release_live_without_a_verified_export_sends_no_purge() {
    let dir = tempfile::tempdir().unwrap();
    let vars = [("AZLIN_SECRET_TRIAL_TOKEN_MASTER", master().entry())];
    super::super::schema::tests::with_db_vars(dir.path(), "trial", &vars, |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let ops = super::super::ops::Ops {
            ctl,
            env: "trial".into(),
            cfg: Default::default(),
            http: crate::ctl::http::shared(),
            down_secs: azlin_proto::units::Secs::new(60),
            orders: Default::default(),
        };
        let db = &ops.ctl.client;
        db.execute(
            "insert into blocks(id, name, endpoint, box_pubkey, created_at) values(1, 'b1', 'http://127.0.0.1:1', 'k', 1)",
            vec![],
        )
        .await
        .unwrap();
        crate::ctl::faulty_db_tests::sign_rows(&ops.ctl).await;
        db.execute(
            "insert into drives(id, bucket, block_id, tier, quota_bytes, created_at, status, period_until) values('d_x', 'd-x', 1, '1TB', 1, 1, 'archived', ?)",
            azlin_proto::args![LOCKED - 104 * DAY],
        )
        .await
        .unwrap();
        db.execute(
            "insert into buckets(name, block_id, quota_bytes, created_at, read_only, read_only_reason) values('d-x', 1, 1, 1, 1, 'archived')",
            vec![],
        )
        .await
        .unwrap();
        // exported and read back, but no MAC of ours
        let row = exported(Some(LOCKED + 2 * DAY), None);
        db.execute(
            "insert into drive_archives(drive, bucket, locked_at, state, disk_label, disk_path, exported_at, exported_by, objects, bytes, manifest_blake3, verified_at, mac) values('d_x', 'd-x', ?, 'locked', ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            azlin_proto::args![
                row.locked_at,
                row.disk_label.clone(),
                row.disk_path.clone(),
                row.exported_at,
                row.exported_by.clone(),
                row.objects,
                row.bytes,
                row.manifest_blake3.clone(),
                row.verified_at,
                row.mac.clone()
            ],
        )
        .await
        .unwrap();
        let knob = azlin_proto::control::bucket_archive_key("d-x");
        let knobs = || async {
            db.query(
                "select count(*) as n from node_config where key = ?",
                azlin_proto::args![knob.clone()],
            )
            .await
            .unwrap()
            .first()
            .map(|r| r.i64("n"))
        };
        let refused = |r: anyhow::Result<Action>, what: &str| match r {
            Ok(a) => panic!("{what}: released: {a:?}"),
            Err(e) => assert_eq!(out::kind_of(&e), out::REFUSED, "{what}: {e:#}"),
        };
        refused(
            release_live_at(&ops, "d_x", true, false, AFTER_VERIFY).await,
            "an export not MAC'd by us",
        );
        assert_eq!(
            knobs().await,
            Some(0),
            "a purge knob without a verified export"
        );
        // MAC'd by us, but the bucket is not locked yet
        let good = exported(Some(LOCKED + 2 * DAY), Some(&master()));
        db.execute(
            "update drive_archives set mac = ? where drive = 'd_x'",
            azlin_proto::args![good.mac.clone()],
        )
        .await
        .unwrap();
        db.execute(
            "update buckets set read_only = 0 where name = 'd-x'",
            vec![],
        )
        .await
        .unwrap();
        refused(
            release_live_at(&ops, "d_x", true, false, AFTER_VERIFY).await,
            "a bucket not locked",
        );
        assert_eq!(
            knobs().await,
            Some(0),
            "a purge knob for a bucket not locked"
        );
        // a drive that is not locked
        db.execute(
            "update drives set status = 'active' where id = 'd_x'",
            vec![],
        )
        .await
        .unwrap();
        db.execute(
            "update buckets set read_only = 1 where name = 'd-x'",
            vec![],
        )
        .await
        .unwrap();
        refused(
            release_live_at(&ops, "d_x", true, false, AFTER_VERIFY).await,
            "a drive not locked",
        );
        assert_eq!(
            knobs().await,
            Some(0),
            "a purge knob for a drive not locked"
        );
        // TESTREVIEW27 archive_tests.rs:461 (lane update): a live copy dropped already - its
        // drop claimed and logged - is not dropped again: no knob
        db.execute(
            "update drives set status = 'archived' where id = 'd_x'",
            vec![],
        )
        .await
        .unwrap();
        db.execute(
            "update drive_archives set released_at = ? where drive = 'd_x'",
            azlin_proto::args![LOCKED + 3 * DAY],
        )
        .await
        .unwrap();
        db.execute(
            "insert into lockdown_log(drive, at, action, authorized_by) values('d_x', ?, 'archive_released', 'operator')",
            azlin_proto::args![LOCKED + 3 * DAY],
        )
        .await
        .unwrap();
        refused(
            release_live_at(&ops, "d_x", true, false, AFTER_VERIFY).await,
            "a live copy dropped already",
        );
        assert_eq!(
            knobs().await,
            Some(0),
            "a purge knob for a live copy dropped already"
        );
        // the positive control: with the drop's log row gone (a run that stopped after its
        // claim), the same row gets past every refusal and dry-runs the drop
        db.execute("delete from lockdown_log where drive = 'd_x'", vec![])
            .await
            .unwrap();
        let dry = release_live_at(&ops, "d_x", true, true, AFTER_VERIFY)
            .await
            .expect("a claimed drop that did not finish is finished");
        assert!(dry.is_destructive(), "{dry:?}");
        // X-DELTA-OPS-CMD-32: the drop names the live copy it drops (the old flag was set by hand)
        assert_eq!(dry.targets().len(), 1, "{:?}", dry.targets());
        assert_eq!(dry.targets()[0].kind, TargetKind::Drive);
        assert!(
            dry.targets()[0].words.contains("d_x"),
            "{:?}",
            dry.targets()
        );
        assert_eq!(knobs().await, Some(0), "a dry run sets no knob");
    });
}

/// A locked drive `d_x` in `ops`' database whose export was read back at `verified` and MAC'd by
/// our master: everything `release_live` asks for but the age of the read-back.
async fn locked_with_a_verified_export(ops: &super::super::ops::Ops, verified: i64) {
    let db = &ops.ctl.client;
    db.execute(
        "insert into blocks(id, name, endpoint, box_pubkey, created_at) values(1, 'b1', 'http://127.0.0.1:1', 'k', 1)",
        vec![],
    )
    .await
    .unwrap();
    crate::ctl::faulty_db_tests::sign_rows(&ops.ctl).await;
    db.execute(
        "insert into drives(id, bucket, block_id, tier, quota_bytes, created_at, status, period_until) values('d_x', 'd-x', 1, '1TB', 1, 1, 'archived', ?)",
        azlin_proto::args![LOCKED - 104 * DAY],
    )
    .await
    .unwrap();
    db.execute(
        "insert into buckets(name, block_id, quota_bytes, created_at, read_only, read_only_reason) values('d-x', 1, 1, 1, 1, 'archived')",
        vec![],
    )
    .await
    .unwrap();
    let row = exported(Some(verified), Some(&master()));
    db.execute(
        "insert into drive_archives(drive, bucket, locked_at, state, disk_label, disk_path, exported_at, exported_by, objects, bytes, manifest_blake3, verified_at, mac) values('d_x', 'd-x', ?, 'locked', ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        azlin_proto::args![
            row.locked_at,
            row.disk_label.clone(),
            row.disk_path.clone(),
            row.exported_at,
            row.exported_by.clone(),
            row.objects,
            row.bytes,
            row.manifest_blake3.clone(),
            row.verified_at,
            row.mac.clone()
        ],
    )
    .await
    .unwrap();
}

/// B4-16: `release-live` accepted a verification of any age: Monday's read-back, the disk moved,
/// Friday's `--yes` - and a disk damaged in between left no copy anywhere, the off-site one
/// following the purge within hours. A verification is good for 48 hours; older, the plan itself
/// is refused (also under `--dry-run`), nothing is claimed and no knob is set.
#[test]
fn b4_16_release_live_refuses_a_verification_older_than_the_knob_lasts() {
    let dir = tempfile::tempdir().unwrap();
    let vars = [("AZLIN_SECRET_TRIAL_TOKEN_MASTER", master().entry())];
    super::super::schema::tests::with_db_vars(dir.path(), "trial", &vars, |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let ops = super::super::ops::Ops {
            ctl,
            env: "trial".into(),
            cfg: Default::default(),
            http: crate::ctl::http::shared(),
            down_secs: azlin_proto::units::Secs::new(60),
            orders: Default::default(),
        };
        let verified = LOCKED + 2 * DAY;
        locked_with_a_verified_export(&ops, verified).await;
        let at = |secs: i64| UnixSecs::<OperatorClock>::new(verified + secs);
        let hour = 3_600;
        let dry = release_live_at(&ops, "d_x", true, true, at(47 * hour))
            .await
            .expect("47 hours after the read-back");
        let knob_step = dry
            .steps
            .iter()
            .find(|s| s.contains("signed knob"))
            .expect("the plan names the knob");
        assert!(knob_step.contains("48 hours"), "{knob_step}");
        for dry_run in [true, false] {
            let e = release_live_at(&ops, "d_x", true, dry_run, at(49 * hour))
                .await
                .expect_err("49 hours after the read-back");
            assert_eq!(out::kind_of(&e), out::REFUSED, "{e:#}");
            let text = format!("{e:#}");
            assert!(
                text.contains("archive verify d_x") && text.contains("more than 48 hours"),
                "{text}"
            );
        }
        let after = ops
            .ctl
            .client
            .query(
                "select released_at from drive_archives where drive = 'd_x'",
                vec![],
            )
            .await
            .unwrap();
        assert_eq!(
            after.first().unwrap().opt_i64("released_at"),
            None,
            "a drop was claimed on an old verification"
        );
        let knob = ops
            .ctl
            .client
            .query(
                "select 1 from node_config where key = ?",
                azlin_proto::args![azlin_proto::control::bucket_archive_key("d-x")],
            )
            .await
            .unwrap();
        assert!(knob.is_empty(), "a purge knob on an old verification");
        // a verification stamped ahead of this computer's clock is refused as well
        let e = release_live_at(&ops, "d_x", true, true, at(-2 * hour))
            .await
            .expect_err("a read-back from the future");
        assert!(
            format!("{e:#}").contains("ahead of this computer's clock"),
            "{e:#}"
        );
    });
}

/// B4-16: the age rule itself, to the second.
#[test]
fn b4_16_a_verification_is_good_for_48_hours_and_not_from_the_future() {
    let verified = UnixSecs::<OperatorClock>::new(LOCKED);
    let at = |secs: i64| UnixSecs::<OperatorClock>::new(LOCKED + secs);
    let hour = 3_600;
    assert!(verification_current("d_x", verified, at(0)).is_ok());
    assert!(verification_current("d_x", verified, at(48 * hour)).is_ok());
    let old = verification_current("d_x", verified, at(48 * hour + 1)).unwrap_err();
    assert!(old.contains("archive verify d_x"), "{old}");
    // a clock a little behind is no future; more than an hour is
    assert!(verification_current("d_x", verified, at(-hour)).is_ok());
    let ahead = verification_current("d_x", verified, at(-hour - 1)).unwrap_err();
    assert!(ahead.contains("ahead of this computer's clock"), "{ahead}");
}

/// REVIEW28 X-AR1-19: `VerifiedExport` is the proof `release_live` drops a live copy with, and its
/// fields were public and it derived `Deserialize`: a document, a window or a test could build one
/// from words. Its fields are private and it cannot be read from a document; `of` makes it.
#[test]
fn x_ar1_19_a_verified_export_cannot_be_built_from_words() {
    use azlin_proto::pins::source::{lex, Tok};
    let t = lex(include_str!("archive.rs"));
    let at = t
        .windows(3)
        .position(|w| {
            w[0].is_ident("pub") && w[1].is_ident("struct") && w[2].is_ident("VerifiedExport")
        })
        .expect("pub struct VerifiedExport");
    // its derives: the attribute right before the struct
    let attr_start = (0..at)
        .rev()
        .find(|&i| t[i].is_punct('#'))
        .expect("an attribute before the struct");
    let derives: Vec<&str> = t[attr_start..at].iter().filter_map(Tok::ident).collect();
    assert!(derives.contains(&"derive"), "{derives:?}");
    assert!(
        !derives.contains(&"Deserialize"),
        "X-AR1-19: the proof derives Deserialize: {derives:?}"
    );
    // its fields: no `pub` between the braces
    let open = (at..t.len()).find(|&i| t[i].is_punct('{')).unwrap();
    let mut depth = 0;
    let mut end = open;
    for (i, tok) in t.iter().enumerate().skip(open) {
        if tok.is_punct('{') {
            depth += 1;
        } else if tok.is_punct('}') {
            depth -= 1;
            if depth == 0 {
                end = i;
                break;
            }
        }
    }
    assert!(end > open + 8, "the struct has its fields");
    assert!(
        !t[open..end].iter().any(|x| x.is_ident("pub")),
        "X-AR1-19: a field of the proof is public"
    );
}

// ---- X-AR1-14, X-DELTA-MONEY-APPS-11: an archive's state and its log line are one transaction ------

/// A database with an archive row of drive `d_x` (locked at 100) and the root of the test folder's
/// summary. The row's parent, the drive, is there first: `drive_archives.drive` references
/// `drives(id)`, and the stand-in enforces it.
async fn an_archive_row(ctl: &Ctl) {
    ctl.apply_schema().await.unwrap();
    ctl.client
        .execute(
            "insert into drives(id, bucket, block_id, tier, quota_bytes, status, created_at) values('d_x', 'b-x', 1, 'personal', 1, 'archived', 1)",
            vec![],
        )
        .await
        .unwrap();
    ctl.client
        .execute(
            "insert into drive_archives(drive, bucket, locked_at, period_until, state, manifest_blake3) values('d_x', 'b-x', 100, 50, 'locked', 'the-manifest')",
            vec![],
        )
        .await
        .unwrap();
}

async fn count_log(ctl: &Ctl, action: &str) -> String {
    ctl.rows(
        "select count(*) as n from lockdown_log where action = ?",
        args![action],
    )
    .await
    .unwrap()[0]["n"]
        .clone()
}

/// The export's index row and its log line were two statements: a run that ended between them (a
/// database that refused the second) left the index naming a copy with no log line. One
/// transaction now; and a row that moved writes nothing.
#[test]
fn x_ar1_14_the_exports_index_row_and_its_log_line_are_one_transaction() {
    let dir = tempfile::tempdir().unwrap();
    let vars = [("AZLIN_SECRET_TRIAL_TOKEN_MASTER", master().entry())];
    super::super::schema::tests::with_db_vars(dir.path(), "trial", &vars, |ctl| async move {
        an_archive_row(&ctl).await;
        let root = tempfile::tempdir().unwrap();
        let summary = write(root.path(), &[("a.txt", b"hello")]);
        let record = ExportRecord {
            label: "AZCOLD1",
            path: "/mnt/cold1/d_x",
            day: DAY,
            by: "ctl:test",
            summary: &summary,
            at: UnixSecs::new(200),
            detail: "1 objects",
        };
        let label = |ctl: &Ctl| {
            let c = ctl.client.clone();
            async move {
                c.query(
                    "select disk_label from drive_archives where drive = 'd_x'",
                    vec![],
                )
                .await
                .unwrap()
                .first()
                .and_then(|r| r.opt_str("disk_label"))
            }
        };
        // a database that refuses the log line
        ctl.client
            .execute(
                "create trigger refuse_log before insert on lockdown_log begin select raise(abort, 'refused by the test'); end",
                vec![],
            )
            .await
            .unwrap();
        let e = record_export(&ctl, "d_x", UnixSecs::new(100), &record)
            .await
            .expect_err("the log line is refused");
        assert!(format!("{e:#}").contains("refused by the test"), "{e:#}");
        assert_eq!(
            label(&ctl).await,
            None,
            "X-AR1-14: the index names a copy whose log line was refused"
        );
        ctl.client
            .execute("drop trigger refuse_log", vec![])
            .await
            .unwrap();
        // an archive row that moved (another locked_at): nothing is written, nothing is logged
        let e = record_export(&ctl, "d_x", UnixSecs::new(999), &record)
            .await
            .expect_err("the row is not there");
        assert_eq!(
            crate::ctl::out::kind_of(&e),
            crate::ctl::out::REFUSED,
            "{e:#}"
        );
        assert_eq!(
            count_log(&ctl, "archive_exported").await,
            "0",
            "a lie was logged"
        );
        // both land
        record_export(&ctl, "d_x", UnixSecs::new(100), &record)
            .await
            .expect("recorded");
        assert_eq!(label(&ctl).await.as_deref(), Some("AZCOLD1"));
        assert_eq!(count_log(&ctl, "archive_exported").await, "1");
    });
}

/// The same for the verification: the index row's MAC and the log line stand together or not at
/// all, and only for the manifest that was read back.
#[test]
fn x_ar1_14_the_verifications_mac_and_its_log_line_are_one_transaction() {
    let dir = tempfile::tempdir().unwrap();
    let vars = [("AZLIN_SECRET_TRIAL_TOKEN_MASTER", master().entry())];
    super::super::schema::tests::with_db_vars(dir.path(), "trial", &vars, |ctl| async move {
        an_archive_row(&ctl).await;
        let record = |manifest: &'static str| VerifiedRecord {
            path: "/mnt/cold1/d_x",
            day: DAY,
            mac: "the-mac",
            manifest_blake3: manifest,
            by: "ctl:test",
            at: UnixSecs::new(300),
            detail: "1 objects read back whole",
        };
        let verified = |ctl: &Ctl| {
            let c = ctl.client.clone();
            async move {
                c.query(
                    "select verified_at from drive_archives where drive = 'd_x'",
                    vec![],
                )
                .await
                .unwrap()
                .first()
                .and_then(|r| r.opt_i64("verified_at"))
            }
        };
        ctl.client
            .execute(
                "create trigger refuse_log before insert on lockdown_log begin select raise(abort, 'refused by the test'); end",
                vec![],
            )
            .await
            .unwrap();
        record_verified(&ctl, "d_x", UnixSecs::new(100), &record("the-manifest"))
            .await
            .expect_err("the log line is refused");
        assert_eq!(
            verified(&ctl).await,
            None,
            "X-AR1-14: the row was verified though its log line was refused"
        );
        ctl.client
            .execute("drop trigger refuse_log", vec![])
            .await
            .unwrap();
        // another manifest than the one that was read back: nothing
        record_verified(&ctl, "d_x", UnixSecs::new(100), &record("another-manifest"))
            .await
            .expect_err("not the manifest read back");
        assert_eq!(count_log(&ctl, "archive_verified").await, "0");
        record_verified(&ctl, "d_x", UnixSecs::new(100), &record("the-manifest"))
            .await
            .expect("recorded");
        assert_eq!(verified(&ctl).await, Some(DAY));
        assert_eq!(count_log(&ctl, "archive_verified").await, "1");
    });
}

// ---- C1-18: the read-back is from the medium, not the page cache -----------------------------------

/// REVIEW28 C1-18: the verify's read-back went through the operating system's file cache, so it
/// could pass although the offline disk held other bytes than were written. `hash_file` and the
/// reads of the summary and the manifest open the file with the cache bypassed where the platform
/// can (macOS `F_NOCACHE`, Linux `POSIX_FADV_DONTNEED`), and an archive that read back whole says
/// whether it did. Behaviour unchanged: the same size and BLAKE3.
#[test]
fn c1_18_the_read_back_gives_the_same_bytes_and_says_whether_it_came_from_the_medium() {
    let dir = tempfile::tempdir().unwrap();
    let bytes: Vec<u8> = (0..3_000_000u32).map(|i| (i % 251) as u8).collect();
    let path = dir.path().join("object");
    std::fs::write(&path, &bytes).unwrap();
    let (size, hash, bypassed) = hash_file(&path).expect("read");
    assert_eq!(size, bytes.len() as u64);
    assert_eq!(hash, blake3::hash(&bytes).to_hex().to_string());
    // the platforms that can bypass the cache did
    assert_eq!(
        bypassed,
        cfg!(any(target_os = "macos", target_os = "linux")),
        "the cache was bypassed exactly where the platform can"
    );
    // a missing file is the error it was
    assert!(hash_file(&dir.path().join("absent")).is_err());
    // an archive that reads back whole says where its bytes came from
    write(dir.path(), &[("a", b"alpha"), ("b", b"beta")]);
    let checked = check_archive(dir.path(), &trusted()).expect("whole");
    assert_eq!(checked.from_the_medium, bypassed);
}

/// REVIEW28 C1-TS9: the no-delete test above reads archive.rs as text (a lexer scan with an
/// allow-list). This is its oracle in behaviour: every table that holds a customer's data refuses a
/// DELETE (a trigger), and the archive's writers - the export's and the verification's records, the
/// unverify, the claim of the drop - run and delete nothing. A writer that deleted a row of the
/// drive, its bucket, its archive index or its long-lived keys would be refused by the database and
/// fail here.
#[test]
fn c1_ts9_the_archive_writers_delete_nothing_of_the_customers() {
    let dir = tempfile::tempdir().unwrap();
    let vars = [("AZLIN_SECRET_TRIAL_TOKEN_MASTER", master().entry())];
    super::super::schema::tests::with_db_vars(dir.path(), "trial", &vars, |ctl| async move {
        an_archive_row(&ctl).await;
        for table in [
            "drives",
            "buckets",
            "drive_archives",
            "access_keys",
            "drive_tokens",
        ] {
            ctl.client
                .execute(
                    &format!("create trigger no_delete_{table} before delete on {table} begin select raise(abort, 'the archive deleted a customer row'); end"),
                    vec![],
                )
                .await
                .unwrap();
        }
        let root = tempfile::tempdir().unwrap();
        let summary = write(root.path(), &[("a.txt", b"hello")]);
        record_export(
            &ctl,
            "d_x",
            UnixSecs::new(100),
            &ExportRecord {
                label: "AZCOLD1",
                path: "/mnt/cold1/d_x",
                day: DAY,
                by: "ctl:test",
                summary: &summary,
                at: UnixSecs::new(200),
                detail: "1 objects",
            },
        )
        .await
        .expect("the export is recorded without a delete");
        unverify(&ctl, "d_x", 100)
            .await
            .expect("unverify deletes nothing");
        record_verified(
            &ctl,
            "d_x",
            UnixSecs::new(100),
            &VerifiedRecord {
                path: "/mnt/cold1/d_x",
                day: DAY,
                mac: "the-mac",
                manifest_blake3: &summary.manifest_blake3,
                by: "ctl:test",
                at: UnixSecs::new(300),
                detail: "read back whole",
            },
        )
        .await
        .expect("the verification is recorded without a delete");
        claim_release(&ctl, "d_x", 100, (DAY, "the-mac"), 400)
            .await
            .expect("the claim of the drop deletes nothing");
        let kept = ctl
            .rows("select count(*) as n from drive_archives", vec![])
            .await
            .unwrap();
        assert_eq!(kept[0]["n"], "1");
    });
}

// ---- X-DELTA-STRUCT-KIT-1: a Stop ends an archive command between two objects ---------------------------------

use super::super::fleet::stop_tests::{fill_with, stand_in, stop_at};

/// A run for the test's thread: its own cancel flag, the file keychain and the token master the test
/// database's own run has.
fn stoppable_run(dir: &Path) -> (crate::Io, std::sync::Arc<std::sync::atomic::AtomicBool>) {
    let io = crate::Io::new(std::io::sink(), std::io::sink())
        .with_var("AZLIN_CONFIG_DIR", dir.join("config"))
        .with_var("AZLIN_KEYCHAIN", "file")
        .with_var("AZLIN_KEYCHAIN_PASSPHRASE", "a passphrase of the test")
        .with_var("AZLIN_DEV_STATE", dir)
        .with_var("AZLIN_SECRET_TRIAL_TOKEN_MASTER", master().entry());
    let cancel = io.cancel.clone();
    (io, cancel)
}

/// Drive `d_x` with its bucket `d-x` on block `b1` (served at `endpoint`), locked, in the state
/// `status` ('archived': before an export; 'restore_pending': before an import), and its index row
/// (`disk_path`: where its export is, when it has one).
async fn locked_drive(ctl: &Ctl, endpoint: &str, status: &str, disk_path: Option<&str>) {
    let (block, _) = ctl
        .block_create("b1", endpoint, 2, 1, "local")
        .await
        .unwrap();
    ctl.bucket_create(
        "d-x",
        &block,
        azlin_proto::units::ByteSize::gib(1),
        false,
        azlin_proto::units::Days::new(14),
    )
    .await
    .unwrap();
    let lock = |_: &mut azlin_proto::control::Bucket, h: &mut azlin_proto::control::Holds| {
        h.hold(azlin_proto::control::ReadOnlyWhy::Archived)
    };
    azlin_proto::rowsig::update_bucket(&ctl.client, &master(), "d-x", lock)
        .await
        .unwrap();
    ctl.client
        .execute(
            &format!("insert into drives(id, bucket, block_id, tier, quota_bytes, status, period_until, created_at) values('d_x', 'd-x', {}, 'personal', 1, '{status}', 100, 1)", block.id),
            vec![],
        )
        .await
        .unwrap();
    ctl.client
        .execute(
            "insert into drive_archives(drive, bucket, locked_at, period_until, state, disk_label, disk_path) values('d_x', 'd-x', ?, 100, 'locked', 'AZ-COLD-07', ?)",
            args![LOCKED, disk_path.map(String::from)],
        )
        .await
        .unwrap();
    sign_drives(ctl).await;
}

/// `check_archive` is run in a loop over every object file of a drive: a Stop ends it between two of
/// them and says so ([`NotChecked::Stopped`]), where it read every file to the end first.
#[test]
fn x_delta_struct_kit_1_check_archive_ends_between_two_object_files_when_the_run_is_stopped() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), OBJECTS);
    let io = crate::Io::new(std::io::sink(), std::io::sink());
    io.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
    let (_run, entered) = crate::ctx::begin(io);
    let stopped = check_archive(dir.path(), &trusted());
    drop(entered);
    assert_eq!(
        stopped.expect_err("a stopped run read on"),
        NotChecked::Stopped
    );
    // a run that goes on reads it whole
    let (_run, _entered) = crate::ctx::begin(crate::Io::new(std::io::sink(), std::io::sink()));
    check_archive(dir.path(), &trusted()).expect("whole");
}

/// `archive verify` through the function the command calls: a stop while the archive is read back
/// is the typed stop, not a failed read-back - the drive's log has no `archive_verify_failed`, the
/// row stays unverified (`verify` unverifies it before it reads), and the old code read the whole
/// disk and went on to the live bucket.
#[test]
fn x_delta_struct_kit_1_a_stopped_verify_is_a_stop_and_not_a_failed_read_back() {
    let dir = tempfile::tempdir().unwrap();
    let state = dir.path().to_path_buf();
    let disk = tempfile::tempdir().unwrap();
    write(disk.path(), OBJECTS);
    let path = disk.path().display().to_string();
    let vars = [("AZLIN_SECRET_TRIAL_TOKEN_MASTER", master().entry())];
    super::super::schema::tests::with_db_vars(dir.path(), "trial", &vars, |ctl| async move {
        ctl.apply_schema().await.unwrap();
        locked_drive(&ctl, "http://b1.test", "archived", Some(&path)).await;
        let (io, cancel) = stoppable_run(&state);
        cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        let (_run, _entered) = crate::ctx::begin(io);
        let e = verify(&ctl, "d_x", None)
            .await
            .expect_err("a stopped verify went on");
        assert!(crate::ctx::was_cancelled(&e), "{e:#}");
        assert!(format!("{e:#}").contains("stays unverified"), "{e:#}");
        assert_eq!(count_log(&ctl, "archive_verify_failed").await, "0");
        let row = facts(&ctl, "d_x").await.unwrap().archive.unwrap();
        assert_eq!(
            (row.verified_at, row.mac.as_deref()),
            (None, None),
            "{row:?}"
        );
    });
}

/// `archive export` through the function the command calls, over a stand-in block that holds five
/// objects: the Stop comes when the second is read, and the third is never asked for. The export is
/// not recorded, no manifest is written, the folder holds the two files copied and the error says
/// to delete it (`export` never writes over a folder).
#[test]
fn x_delta_struct_kit_1_a_stopped_export_ends_between_two_objects_and_names_its_folder() {
    let dir = tempfile::tempdir().unwrap();
    let state = dir.path().to_path_buf();
    let to = tempfile::tempdir().unwrap();
    let vars = [("AZLIN_SECRET_TRIAL_TOKEN_MASTER", master().entry())];
    super::super::schema::tests::with_db_vars(dir.path(), "trial", &vars, |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let (url, s3) = stand_in().await;
        fill_with(&s3, "d-x", 5, b"x");
        locked_drive(&ctl, &url, "archived", None).await;
        let (io, cancel) = stoppable_run(&state);
        let (_run, _entered) = crate::ctx::begin(io);
        stop_at(&s3, "GET /d-x/k", 2, &cancel);
        let e = export(&ctl, "d_x", to.path(), Some("AZ-COLD-07"), true, false)
            .await
            .expect_err("a stopped export went on");
        assert!(crate::ctx::was_cancelled(&e), "{e:#}");
        let said = format!("{e:#}");
        assert!(said.contains("delete it before exporting again"), "{said}");
        assert_eq!(
            s3.lock().unwrap().asked("GET /d-x/k"),
            2,
            "no third object was read"
        );
        let row = facts(&ctl, "d_x").await.unwrap().archive.unwrap();
        assert_eq!(
            row.exported_at, None,
            "a stopped export is not recorded: {row:?}"
        );
        let folder = std::fs::read_dir(to.path())
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        assert!(
            !folder.join(MANIFEST).exists(),
            "no manifest for a partial copy"
        );
        assert!(folder.join(object_file(2)).exists() && !folder.join(object_file(3)).exists());
    });
}

/// `archive import` through the function the command calls: the Stop comes when the second object is
/// written (between two uploads), then, in another run, when the first is read back (between two
/// read-backs). Both leave the drive locked and the files written, and say to run it again; neither
/// reaches the step that opens the drive.
#[test]
fn x_delta_struct_kit_1_a_stopped_import_ends_between_two_objects_in_both_loops() {
    let dir = tempfile::tempdir().unwrap();
    let state = dir.path().to_path_buf();
    let disk = tempfile::tempdir().unwrap();
    write(disk.path(), OBJECTS);
    let vars = [("AZLIN_SECRET_TRIAL_TOKEN_MASTER", master().entry())];
    super::super::schema::tests::with_db_vars(dir.path(), "trial", &vars, |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let (url, s3) = stand_in().await;
        locked_drive(&ctl, &url, "restore_pending", None).await;
        for (when, asked, held) in [
            ("a stop between two uploads", ("PUT /d-x/", 2), (2, 0)),
            ("a stop between two read-backs", ("GET /d-x/", 1), (3, 1)),
        ] {
            {
                let mut s = s3.lock().unwrap();
                s.objects.clear();
                s.log.clear();
                s.matched = 0;
            }
            let (io, cancel) = stoppable_run(&state);
            let (_run, entered) = crate::ctx::begin(io);
            stop_at(&s3, asked.0, asked.1, &cancel);
            let e = import(&ctl, "d_x", disk.path(), true, false)
                .await
                .expect_err("a stopped import went on");
            drop(entered);
            assert!(crate::ctx::was_cancelled(&e), "{when}: {e:#}");
            assert!(
                format!("{e:#}").contains("run the import again"),
                "{when}: {e:#}"
            );
            {
                let s = s3.lock().unwrap();
                assert_eq!(
                    (s.asked("PUT /d-x/"), s.asked("GET /d-x/")),
                    held,
                    "{when}: {:?}",
                    s.log
                );
            }
            let status = ctl
                .client
                .query("select status from drives where id = 'd_x'", vec![])
                .await
                .unwrap();
            assert_eq!(
                status.first().map(|r| r.str("status")).as_deref(),
                Some("restore_pending"),
                "{when}: the drive was opened"
            );
        }
    });
}

/// The loops over a drive's files of this file ask for the stop, each in its own loop: `check_archive`
/// and the per-object loops of `export` and `import` run in the tests above; the range loops of
/// `download`, `upload` and `read_back` need an object over 64 MiB (`PART`), which no stand-in here
/// holds, so their questions are read through the lexer (tests and comments out), with the proof
/// that the reader finds a loop that does not ask.
#[test]
fn x_delta_struct_kit_1_every_loop_over_a_drives_files_asks_for_the_stop() {
    use azlin_proto::pins::source::{items, lex, without_tests, Tok};

    /// The functions of `src` named `names` that hold a loop whose body asks no question
    /// (`checkpoint` or `cancelled`), as `function: n-th loop`.
    fn unasked(src: &str, names: &[&str]) -> Vec<String> {
        let toks = without_tests(&lex(src));
        let mut out = Vec::new();
        for name in names {
            let item = items(&toks)
                .into_iter()
                .find(|i| i.owner.is_none() && i.name == *name)
                .unwrap_or_else(|| panic!("no function {name}"));
            let t: &[Tok] = &item.toks;
            let mut n = 0;
            for i in 0..t.len() {
                if !(t[i].is_ident("for") || t[i].is_ident("while")) {
                    continue;
                }
                // the loop's body: the first block after the keyword, to its closing brace
                let Some(open) = (i..t.len()).find(|&j| t[j].is_punct('{')) else {
                    continue;
                };
                let mut depth = 0;
                let mut close = open;
                for (j, tok) in t.iter().enumerate().skip(open) {
                    if tok.is_punct('{') {
                        depth += 1;
                    } else if tok.is_punct('}') {
                        depth -= 1;
                        if depth == 0 {
                            close = j;
                            break;
                        }
                    }
                }
                n += 1;
                if !t[open..close]
                    .iter()
                    .any(|x| x.is_ident("checkpoint") || x.is_ident("cancelled"))
                {
                    out.push(format!("{name}: loop {n}"));
                }
            }
            assert!(
                n > 0,
                "{name} holds no loop any more: drop it from the list"
            );
        }
        out
    }

    let names = [
        "check_archive",
        "download",
        "upload",
        "read_back",
        "export",
        "import",
    ];
    let silent = unasked(include_str!("archive.rs"), &names);
    assert!(
        silent.is_empty(),
        "loops that never ask for the stop: {silent:?}"
    );
    // the reader finds a loop that does not ask, and one that does
    let planted = "fn a() { for x in y { work(x); } while z { ctx::checkpoint()?; } }";
    assert_eq!(unasked(planted, &["a"]), ["a: loop 1"]);
}
