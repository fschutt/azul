//! The release images' tables in control.sql, applied to SQLite as `schema apply` applies them to
//! sqld (tables first, then indexes and triggers): the guard rails that keep an operator from
//! putting an unverified, unsigned or unapproved image live, reusing a slug or version, or deleting
//! what nodes may still read. `azctl test e2e --only images` runs the same statements against sqld.

use rusqlite::Connection;

use super::control::SCHEMA_SQL;

/// An empty control database with the whole schema.
pub fn database() -> Connection {
    let db = Connection::open_in_memory().unwrap();
    let (tables, rest): (Vec<String>, Vec<String>) = azlin_proto::hrana::split_sql(SCHEMA_SQL)
        .into_iter()
        .partition(|s| azlin_proto::hrana::table_of(s).is_some());
    for s in tables.iter().chain(rest.iter()) {
        db.execute_batch(s).unwrap_or_else(|e| panic!("{e}: {s}"));
    }
    db
}

/// A confirmed profile (or a draft) with the device hash `devices`.
pub fn profile(db: &Connection, slug: &str, devices: &str, confirmed: bool) {
    db.execute(
        "insert into hw_profiles(slug, arch, cpu_level, devices, devices_sha256, drivers, file_sha256, \
         source_commit, created_at, confirmed_at) values(?1, 'x86', 'v1', 'lines', ?2, '[]', 'f', 'c', 1, ?3)",
        rusqlite::params![slug, devices, confirmed.then_some(2)],
    )
    .unwrap();
}

/// An uploaded image of `channel`; its id.
pub fn image(db: &Connection, version: &str, channel: &str) -> i64 {
    let manifest = format!(
        "{{\"format\":\"azlin-image-v1\",\"channel\":\"{channel}\",\"version\":\"{version}\"}}"
    );
    db.execute(
        "insert into images(image_slug, version, arch, cpu_baseline, kernel_size, kernel_sha256, manifest, \
         manifest_sha256, uploaded_at, uploaded_by) values('generic-x86-v1', ?1, 'x86', 'v1', 10, 'k', ?2, 'm', 1, 'kid')",
        rusqlite::params![version, manifest],
    )
    .unwrap();
    db.last_insert_rowid()
}

fn sign(db: &Connection, id: i64) {
    db.execute(
        "insert into image_sigs(image_id, key_id, sig, signed_at) values(?1, 'kid', 'azlin-image-v1 kid x', 1)",
        [id],
    )
    .unwrap();
}

fn set_state(db: &Connection, id: i64, state: &str) -> Result<usize, String> {
    let sql = match state {
        "verified" => "update images set state = 'verified', verified_at = 3 where id = ?1",
        "active" => "update images set state = 'active', activated_at = 4 where id = ?1",
        "retired" => "update images set state = 'retired', retired_at = 5 where id = ?1",
        _ => "update images set state = 'uploaded' where id = ?1",
    };
    db.execute(sql, [id]).map_err(|e| e.to_string())
}

#[test]
fn a_second_image_with_the_same_slug_and_version_is_refused() {
    let db = database();
    image(&db, "v1.2.0", "release");
    let again = db.execute(
        "insert into images(image_slug, version, arch, cpu_baseline, kernel_size, kernel_sha256, manifest, \
         manifest_sha256, uploaded_at, uploaded_by) values('generic-x86-v1', 'v1.2.0', 'x86', 'v1', 1, 'k', '{}', 'm', 1, 'k')",
        [],
    );
    assert!(again.is_err());
}

#[test]
fn an_image_without_a_signature_cannot_be_verified() {
    let db = database();
    let id = image(&db, "v1.2.0", "dev");
    let why = set_state(&db, id, "verified").unwrap_err();
    assert!(why.contains("only with a signature"), "{why}");
    sign(&db, id);
    assert_eq!(set_state(&db, id, "verified"), Ok(1));
}

#[test]
fn an_unverified_image_cannot_become_active() {
    let db = database();
    let id = image(&db, "v1.2.0", "dev");
    sign(&db, id);
    assert!(set_state(&db, id, "active").is_err(), "uploaded -> active");
    // a writer that skips the state machine still meets the check
    let direct = db.execute("update images set state = 'active' where id = ?1", [id]);
    assert!(direct.is_err());
    set_state(&db, id, "verified").unwrap();
    assert_eq!(
        set_state(&db, id, "active"),
        Ok(1),
        "a dev image needs no approval"
    );
}

#[test]
fn image_states_only_move_forward() {
    let db = database();
    let id = image(&db, "v1.2.0", "dev");
    sign(&db, id);
    set_state(&db, id, "verified").unwrap();
    assert!(set_state(&db, id, "uploaded").is_err());
    set_state(&db, id, "active").unwrap();
    assert!(set_state(&db, id, "verified").is_err());
    set_state(&db, id, "retired").unwrap();
    assert!(set_state(&db, id, "active").is_err());
    assert!(
        db.execute("delete from images where id = ?1", [id])
            .is_err(),
        "never deleted"
    );
    let bytes = db.execute("update images set manifest = '{}' where id = ?1", [id]);
    assert!(bytes.is_err(), "the bytes never change");
}

#[test]
fn a_release_image_becomes_active_only_with_a_phone_approval() {
    let db = database();
    let id = image(&db, "v1.2.0", "release");
    sign(&db, id);
    set_state(&db, id, "verified").unwrap();
    let why = set_state(&db, id, "active").unwrap_err();
    assert!(why.contains("phone approval"), "{why}");
    db.execute(
        "insert into image_approvals(image_id, approval_text) values(?1, 'azlin-activate-v1 ...')",
        [id],
    )
    .unwrap();
    assert_eq!(set_state(&db, id, "active"), Ok(1));
    assert!(
        db.execute("delete from image_approvals", []).is_err(),
        "approvals are never deleted"
    );
}

#[test]
fn the_chunks_of_an_active_image_cannot_be_deleted() {
    let db = database();
    let id = image(&db, "v1.2.0", "dev");
    db.execute(
        "insert into release_blobs(version, target, seq, bytes) values('v1.2.0', 'generic-x86-v1/kernel', 0, x'00')",
        [],
    )
    .unwrap();
    db.execute(
        "insert into release_blobs(version, target, seq, bytes) values('v1.1.0', 'generic-x86-v1/kernel', 0, x'00')",
        [],
    )
    .unwrap();
    sign(&db, id);
    set_state(&db, id, "verified").unwrap();
    set_state(&db, id, "active").unwrap();
    let why = db
        .execute("delete from release_blobs where version = 'v1.2.0'", [])
        .unwrap_err()
        .to_string();
    assert!(why.contains("retire it first"), "{why}");
    assert_eq!(
        db.execute("delete from release_blobs where version = 'v1.1.0'", [])
            .map_err(|e| e.to_string()),
        Ok(1),
        "chunks of no verified image go"
    );
    set_state(&db, id, "retired").unwrap();
    assert_eq!(
        db.execute("delete from release_blobs where version = 'v1.2.0'", [])
            .map_err(|e| e.to_string()),
        Ok(1)
    );
}

#[test]
fn a_manifest_naming_another_device_set_is_refused() {
    let db = database();
    profile(&db, "qemu-x86-v1-virtio", "aa", true);
    let id = image(&db, "v1.2.0", "dev");
    let wrong = db.execute(
        "insert into image_profiles(image_id, slug, devices_sha256) values(?1, 'qemu-x86-v1-virtio', 'bb')",
        [id],
    );
    assert!(wrong
        .unwrap_err()
        .to_string()
        .contains("another device set"));
    let unknown = db.execute(
        "insert into image_profiles(image_id, slug, devices_sha256) values(?1, 't999-x86-disk', 'aa')",
        [id],
    );
    assert!(unknown.is_err(), "a profile that is not registered");
    db.execute(
        "insert into image_profiles(image_id, slug, devices_sha256) values(?1, 'qemu-x86-v1-virtio', 'aa')",
        [id],
    )
    .unwrap();
}

#[test]
fn an_image_covering_a_draft_profile_is_not_uploaded() {
    let db = database();
    profile(&db, "t640-x86-v4-xfs12disk", "aa", false);
    let id = image(&db, "v1.2.0", "dev");
    let why = db
        .execute(
            "insert into image_profiles(image_id, slug, devices_sha256) values(?1, 't640-x86-v4-xfs12disk', 'aa')",
            [id],
        )
        .unwrap_err()
        .to_string();
    assert!(why.contains("draft profile"), "{why}");
}

#[test]
fn a_profile_is_never_deleted_and_a_covered_one_never_changes_its_devices() {
    let db = database();
    profile(&db, "qemu-x86-v1-virtio", "aa", true);
    assert!(db.execute("delete from hw_profiles", []).is_err());
    // not covered yet: a capture may still correct it
    db.execute(
        "update hw_profiles set devices_sha256 = 'cc' where slug = 'qemu-x86-v1-virtio'",
        [],
    )
    .unwrap();
    let id = image(&db, "v1.2.0", "dev");
    db.execute(
        "insert into image_profiles(image_id, slug, devices_sha256) values(?1, 'qemu-x86-v1-virtio', 'cc')",
        [id],
    )
    .unwrap();
    let why = db
        .execute(
            "update hw_profiles set devices_sha256 = 'dd' where slug = 'qemu-x86-v1-virtio'",
            [],
        )
        .unwrap_err()
        .to_string();
    assert!(why.contains("new slug"), "{why}");
    assert_eq!(
        db.execute(
            "update hw_profiles set retired_at = 9 where slug = 'qemu-x86-v1-virtio'",
            []
        )
        .map_err(|e| e.to_string()),
        Ok(1),
        "retiring is fine"
    );
    let bad_slug = db.execute(
        "insert into hw_profiles(slug, arch, cpu_level, devices, devices_sha256, drivers, file_sha256, source_commit, \
         created_at) values('T640_x86', 'x86', 'v1', '', 'a', '[]', 'f', 'c', 1)",
        [],
    );
    assert!(bad_slug.is_err());
}

#[test]
fn an_approver_list_is_appended_never_changed() {
    let db = database();
    db.execute(
        "insert into approver_sets(seq, doc, sigs) values(1, 'azlin-approvers-v1', 's')",
        [],
    )
    .unwrap();
    assert!(db
        .execute("update approver_sets set doc = 'x'", [])
        .is_err());
    assert!(db.execute("delete from approver_sets", []).is_err());
    assert!(db
        .execute(
            "insert into approver_sets(seq, doc, sigs) values(1, 'other', 's')",
            []
        )
        .is_err());
}
