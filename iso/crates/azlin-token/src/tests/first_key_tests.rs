//! A drive takes its first recovery key on the token of a device alone, because there is no key yet
//! that could sign. So "there is no key" must not be something that a writer of the database can
//! make: he would delete the keys of a drive, and one stolen device token would then set a key of
//! his own, which no lockdown takes away again. The drive's own row says under its MAC that the
//! drive had one.
//!
//! A child of `repeats_sqlite_tests`, whose worlds it uses.

use super::*;
use crate::drives::entitlement_tests::{row_of, trust};
use crate::sqlite_db::{seeded, signed_drive_sql};
use azlin_proto::rowsig::{DriveTrust, RecoveryKeys};

const DAY: i64 = 86_400;
/// The two routes that store a recovery key: one replaces them all, one adds to them.
const ROUTES: [&str; 2] = ["/v1/drives/d_x/recovery", "/v1/drives/d_x/recovery_keys"];

/// Drive `d_x` as the token server wrote it, without a recovery key.
fn without_a_key() -> (Service<Sqlite>, Sqlite) {
    let (svc, db) = paid_drive();
    db.exec(&signed_drive_sql(&seeded("active", T + 30 * DAY), 1));
    (svc, db)
}

/// `k` as the drive's key on the owner's device token alone.
fn on_the_token(route: &str, k: &SigningKey) -> Request {
    let body = json!({"recovery_pubkey": public(k), "label": "kit"});
    call("POST", route, &body.to_string())
}

/// A drive whose first key was stored through `route`.
fn with_its_first_key(route: &str, kit: &SigningKey) -> (Service<Sqlite>, Sqlite) {
    let (svc, db) = without_a_key();
    let r = ask(&svc, on_the_token(route, kit), T);
    assert!(matches!(r.status, 200 | 201), "{route}: {}", body_of(&r));
    assert_eq!(pubkeys(&db), vec![Some(public(kit))], "{route}");
    (svc, db)
}

/// Nobody sets a key of `d_x` on the device token, by either route, and nothing is written.
fn assert_takes_none(svc: &Service<Sqlite>, db: &Sqlite, what: &str) {
    let before = (row_of_text(db), pubkeys(db));
    for route in ROUTES {
        let r = ask(svc, on_the_token(route, &key(66)), T + 60);
        assert_eq!(r.status, 500, "{what}, {route}: {}", body_of(&r));
    }
    assert_eq!((row_of_text(db), pubkeys(db)), before, "{what}");
}

/// The row of `d_x` as the database holds it.
fn row_of_text(db: &Sqlite) -> Vec<Option<String>> {
    ["had_recovery_key", "version", "mac"]
        .iter()
        .flat_map(|c| db.column(&format!("select {c} from drives where id = 'd_x'")))
        .collect()
}

/// The first key takes no signature, and the drive's row says from then on that there was one.
#[test]
fn the_first_key_of_a_drive_is_noted_in_its_signed_row() {
    for route in ROUTES {
        let (_svc, db) = with_its_first_key(route, &key(1));
        assert_eq!(
            row_of(&db).fields.recovery_keys,
            RecoveryKeys::HasHad,
            "{route}"
        );
        assert_eq!(trust(&db), DriveTrust::Signed, "{route}");
    }
}

/// S0561, the hostile act: he deletes the recovery keys of the drive and sends his own as the first
/// one, with the token of one device.
#[test]
fn a_drive_whose_recovery_keys_somebody_deleted_takes_no_first_one() {
    for route in ROUTES {
        let (svc, db) = with_its_first_key(route, &key(1));
        db.exec("delete from recovery_keys");
        assert_takes_none(&svc, &db, "the keys deleted");
    }
}

/// He also takes the note off, or leaves something there that is neither yes nor no: the MAC of the
/// row does not fit any more, and the drive is refused as a whole.
#[test]
fn the_note_of_the_first_key_does_not_come_off() {
    for written in ["0", "2", "'x'"] {
        let (svc, db) = with_its_first_key(ROUTES[0], &key(1));
        db.exec(&format!(
            "delete from recovery_keys; update drives set had_recovery_key = {written} where id = 'd_x'"
        ));
        assert_takes_none(&svc, &db, written);
    }
}

/// Two devices send a first key at the same time: one of them is the first, and the other one needs
/// its signature.
#[test]
fn of_two_first_keys_at_once_one_is_refused() {
    for route in ROUTES {
        let (svc, db) = without_a_key();
        let mut meanwhile = seeded("active", T + 30 * DAY);
        meanwhile.recovery_keys = RecoveryKeys::HasHad;
        db.interleave(
            "insert into recovery_keys",
            &format!(
                "{}; {}",
                recovery_key("rk_other", &key(2), "kit"),
                signed_drive_sql(&meanwhile, 2)
            ),
        );
        let r = ask(&svc, on_the_token(route, &key(1)), T);
        assert_eq!(r.status, 503, "{route}: {}", body_of(&r));
        assert_eq!(pubkeys(&db), vec![Some(public(&key(2)))], "{route}");
        let r = ask(&svc, on_the_token(route, &key(1)), T + 1);
        assert_eq!(r.status, 403, "{route}: {}", body_of(&r));
        assert_eq!(body_of(&r)["error"], "recovery_key_required", "{route}");
    }
}

/// A drive that had a key before the note existed gets the note when its rows are signed again, and
/// also with the next key that its owner adds.
#[test]
fn a_drive_from_before_the_note_gets_it() {
    let kit = key(1);
    // the rows are signed again
    let (svc, db) = without_a_key();
    db.exec(&recovery_key("rk_kit", &kit, "kit"));
    ready(azlin_proto::private::rows::remac_token_rows(
        &svc.db,
        &[master()],
        &master(),
        false,
    ))
    .expect("the rows are signed again");
    assert_eq!(row_of(&db).fields.recovery_keys, RecoveryKeys::HasHad);
    assert_eq!(trust(&db), DriveTrust::Signed);
    db.exec("delete from recovery_keys");
    assert_takes_none(&svc, &db, "signed again");
    // a second key, signed by the first
    let (svc, db) = without_a_key();
    db.exec(&recovery_key("rk_kit", &kit, "kit"));
    let r = ask(&svc, add_key(&kit, &key(2), "passkey"), T);
    assert_eq!(r.status, 201, "{}", body_of(&r));
    assert_eq!(row_of(&db).fields.recovery_keys, RecoveryKeys::HasHad);
    db.exec("delete from recovery_keys");
    assert_takes_none(&svc, &db, "a second key");
}

/// A key that a writer planted gives a drive no note: signing the rows again counts only keys whose
/// own MAC is right.
#[test]
fn a_planted_key_gives_no_note() {
    let (svc, db) = without_a_key();
    db.exec(&format!(
        "insert into recovery_keys(id, drive, pubkey, label, created_at, mac) values('rk_p', 'd_x', '{}', 'x', 1, 'g0:{}')",
        public(&key(66)),
        "00".repeat(32)
    ));
    ready(azlin_proto::private::rows::remac_token_rows(
        &svc.db,
        &[master()],
        &master(),
        false,
    ))
    .expect("the rows are signed again");
    assert_eq!(row_of(&db).fields.recovery_keys, RecoveryKeys::NeverHad);
    assert_eq!(trust(&db), DriveTrust::Signed);
}
