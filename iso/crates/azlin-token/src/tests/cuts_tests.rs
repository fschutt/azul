//! The cut matrix (RF16, ARCH28-AR1-8, `tests/cuts.rs`) over the token server's lifecycles: the
//! hand-over and the cancel of a recovery lockdown, a share's creation, accept and end. Each
//! operation is run clean, then cut at every one of its requests three ways (the database fails
//! it, its answer is lost, it never arrives) on a fresh world; after the cut, and again after
//! the redo the caller makes, what the lifecycle promises must hold - the claim on its marker,
//! its effects and its log in one piece - and the redo must leave what the clean run left.
//! REVIEW28 T1-3, T1-5, ARCH27 K2-20, ARCH28 X-AR1-12.
//!
//! A child of `repeats_sqlite_tests`, whose worlds and readers it uses.

use super::*;
use crate::cuts::every_cut;

/// A response as the matrix reads it: `Ok` for a 2xx, else what it said.
fn done(r: &Response) -> Result<(), String> {
    if r.status / 100 == 2 {
        Ok(())
    } else {
        Err(format!("{} {}", r.status, String::from_utf8_lossy(&r.body)))
    }
}

/// The error of a tick step as the matrix reads it.
fn said(e: Response) -> String {
    crate::error_code(&e)
}

// ---- the hand-over of a recovery lockdown --------------------------------------------------

/// The state of a recovery lockdown that the hand-over's transaction keeps whole: either the
/// notice's marker is still set and nothing of the hand-over is written, or the marker is gone
/// and all of it is (the pending family the owner's, the old devices cut off, the freeze lifted,
/// the delete pause started, the completion logged once). The MACs of the revoked rows may lag:
/// a revoked row grants nothing whatever its MAC says.
fn lockdown_state(db: &Sqlite, pending: &str) -> Result<(), String> {
    let member = family(db, pending).member;
    let frozen = holds(db).contains("lockdown_pending");
    let completed = logged(db, "lockdown_completed");
    let old_cut = family_revoked(db, "f_p");
    let pending_cut = family_revoked(db, pending);
    if marker(db).is_some() {
        if member != PENDING || old_cut || pending_cut || completed != 0 || !frozen {
            return Err(format!(
                "the marker is set but the hand-over is partly written: member {member}, old devices cut {old_cut}, completed lines {completed}, frozen {frozen}"
            ));
        }
    } else if member != "owner"
        || !old_cut
        || pending_cut
        || completed != 1
        || frozen
        || pause(db).is_none()
    {
        return Err(format!(
            "the marker is gone but the hand-over is not whole: member {member}, old devices cut {old_cut}, completed lines {completed}, frozen {frozen}, pause {:?}",
            pause(db)
        ));
    }
    Ok(())
}

/// What the hand-over counts, as one text.
fn lockdown_counts(db: &Sqlite) -> String {
    format!(
        "marker {} completed {} cancelled {} owners {} pause {}",
        marker(db).is_some(),
        logged(db, "lockdown_completed"),
        logged(db, "lockdown_cancelled"),
        db.count("from drive_tokens where member = 'owner' and revoked_at is null"),
        pause(db).is_some()
    )
}

#[test]
fn finish_lockdown_survives_a_cut_at_every_request() {
    let ran = every_cut(
        "finish_lockdown",
        || {
            let (svc, db, _) = lockdown_pending();
            let pending = granted(&db);
            (db, (svc, pending))
        },
        |_, (svc, _)| {
            ready(crate::drives::finish_pending_lockdowns(svc, notice_over())).map_err(said)
        },
        |_, (svc, _)| {
            ready(crate::drives::finish_pending_lockdowns(
                svc,
                notice_over() + 300,
            ))
            .map_err(said)
        },
        |db, (_, pending)| lockdown_state(db, pending),
        |db, _| lockdown_counts(db),
    );
    assert!(ran.requests >= 5, "{ran:?}");
}

// ---- the cancel of a recovery lockdown -----------------------------------------------------

/// A lockdown still pending, or cancelled whole (the marker, the pending family, the freeze and
/// the log together).
fn cancel_state(db: &Sqlite, pending: &str) -> Result<(), String> {
    let frozen = holds(db).contains("lockdown_pending");
    let cancelled = logged(db, "lockdown_cancelled");
    let revoked = family_revoked(db, pending);
    if marker(db).is_some() {
        if revoked || cancelled != 0 || !frozen {
            return Err(format!(
                "the marker is set but the cancel is partly written: pending family cut {revoked}, cancelled lines {cancelled}, frozen {frozen}"
            ));
        }
    } else if !revoked || cancelled != 1 || frozen || pause(db).is_some() {
        return Err(format!(
            "the marker is gone but the cancel is not whole: pending family cut {revoked}, cancelled lines {cancelled}, frozen {frozen}, pause {:?}",
            pause(db)
        ));
    }
    Ok(())
}

#[test]
fn lockdown_cancel_survives_a_cut_at_every_request() {
    // the owner's code signs a fresh nonce for every ask
    let cancel = |svc: &Service<Sqlite>, nonce: &str| {
        let r = ask(svc, cancel_lockdown(&key(1), nonce), T + 3600);
        // a cancel that finds the notice ended is the app's "done" too (409 no_pending_lockdown)
        if r.status == 409 && body_of(&r)["error"] == "no_pending_lockdown" {
            return Ok(());
        }
        done(&r)
    };
    let ran = every_cut(
        "lockdown_cancel",
        || {
            let (svc, db, _) = lockdown_pending();
            let pending = granted(&db);
            (db, (svc, pending))
        },
        |_, (svc, _)| cancel(svc, "cancel-nonce-0123456789a"),
        |db, (svc, _)| {
            cancel(svc, "cancel-nonce-0123456789b")?;
            match marker(db) {
                None => Ok(()),
                Some(_) => {
                    Err("the lockdown is still pending after the cancel was asked again".into())
                }
            }
        },
        |db, (_, pending)| cancel_state(db, pending),
        |db, _| lockdown_counts(db),
    );
    assert!(ran.requests >= 5, "{ran:?}");
}

// ---- shares ------------------------------------------------------------------------------------

/// The state of share `sid` that its transactions keep whole: the grant's end with the signed
/// revocation of its credentials and the log line on each drive.
fn share_end_state(db: &Sqlite, sid: &str) -> Result<(), String> {
    let revoked = one(
        db,
        &format!("select revoked_at from share_grants where id = '{sid}'"),
    )
    .is_some();
    let cut = db.count(&format!(
        "from revocations where drive = 'd_x' and member = 'share:{sid}'"
    ));
    let lines = db.count("from lockdown_log where action = 'share_revoked'");
    match (revoked, cut, lines) {
        (false, 0, 0) | (true, 1, 2) => Ok(()),
        other => Err(format!(
            "a share's end is half written: revoked {}, credentials cut {}, log lines {}",
            other.0, other.1, other.2
        )),
    }
}

#[test]
fn share_end_survives_a_cut_at_every_request() {
    let full = (1i64 << 30).to_string();
    let end = |svc: &Service<Sqlite>, sid: &str, at: i64| {
        done(&ask(
            svc,
            call("DELETE", &format!("/v1/drives/d_x/shares/{sid}"), "{}"),
            at,
        ))
    };
    let ran = every_cut(
        "share_end",
        || {
            let (svc, db) = two_drives();
            let sid = share_to_grantee(&svc, 1000);
            let r = ask(
                &svc,
                as_grantee("POST", &format!("/v1/drives/d_y/shares/{sid}/accept")),
                T + 5,
            );
            assert_eq!(r.status, 200, "{}", body_of(&r));
            (db, (svc, sid))
        },
        |_, (svc, sid)| end(svc, sid, T + 60),
        |db, (svc, sid)| {
            end(svc, sid, T + 120)?;
            // the repeat gives the cap back whole
            if grantee_quota(db) != Some(full.clone()) {
                return Err(format!("the cap is not back: {:?}", grantee_quota(db)));
            }
            Ok(())
        },
        |db, (_, sid)| share_end_state(db, sid),
        |db, (_, sid)| {
            let (state, quota) = (share_end_state(db, sid).is_ok(), grantee_quota(db));
            format!("whole {state} quota {quota:?}")
        },
    );
    assert!(ran.requests >= 5, "{ran:?}");
}

/// The state of an accept that its transaction keeps whole: the grant's `accepted_at` with the
/// log line on the grantee.
fn share_accept_state(db: &Sqlite, sid: &str) -> Result<(), String> {
    let accepted = one(
        db,
        &format!("select accepted_at from share_grants where id = '{sid}'"),
    )
    .is_some();
    let lines = db.count("from lockdown_log where action = 'share_accepted'");
    if i64::from(accepted) == lines {
        Ok(())
    } else {
        Err(format!(
            "an accept is half written: accepted {accepted}, log lines {lines}"
        ))
    }
}

#[test]
fn share_accept_survives_a_cut_at_every_request() {
    let taken = ((1i64 << 30) - 1000).to_string();
    let accept = |svc: &Service<Sqlite>, sid: &str, at: i64| {
        done(&ask(
            svc,
            as_grantee("POST", &format!("/v1/drives/d_y/shares/{sid}/accept")),
            at,
        ))
    };
    let ran = every_cut(
        "share_accept",
        || {
            let (svc, db) = two_drives();
            let sid = share_to_grantee(&svc, 1000);
            (db, (svc, sid))
        },
        |_, (svc, sid)| accept(svc, sid, T + 5),
        |db, (svc, sid)| {
            accept(svc, sid, T + 60)?;
            // the repeat reserves the cap: the grantee's quota is its own less the share's
            if grantee_quota(db) != Some(taken.clone()) {
                return Err(format!("the cap is not reserved: {:?}", grantee_quota(db)));
            }
            Ok(())
        },
        |db, (_, sid)| share_accept_state(db, sid),
        |db, (_, sid)| {
            let (state, quota) = (share_accept_state(db, sid).is_ok(), grantee_quota(db));
            format!("whole {state} quota {quota:?}")
        },
    );
    assert!(ran.requests >= 5, "{ran:?}");
}

/// Every grant has the line that says it was made, and every line a grant.
fn share_create_state(db: &Sqlite) -> Result<(), String> {
    let grants = db.count("from share_grants");
    let lines = db.count("from lockdown_log where drive = 'd_x' and action = 'share_created'");
    if grants == lines {
        Ok(())
    } else {
        Err(format!(
            "a share's creation is half written: {grants} grant(s), {lines} log line(s)"
        ))
    }
}

/// REVIEW28 X-AR1-12: the grant and its log line are one transaction. Written as two independent
/// statements, a cut at the last left a grant without its line - and a 5xx for a share that
/// existed. The owner's retry is the app's: it looks at what it gave before it gives again.
#[test]
fn share_create_survives_a_cut_at_every_request() {
    let create = |svc: &Service<Sqlite>| {
        let body = json!({"prefix": "shared/", "grantee": "d_y", "perms": "ro"});
        done(&ask(
            svc,
            call("POST", "/v1/drives/d_x/shares", &body.to_string()),
            T,
        ))
    };
    let given = |svc: &Service<Sqlite>| -> Result<usize, String> {
        let r = ask(svc, call("GET", "/v1/drives/d_x/shares", ""), T);
        done(&r)?;
        Ok(body_of(&r)["given"].as_array().map_or(0, Vec::len))
    };
    let ran = every_cut(
        "share_create",
        || {
            let (svc, db) = two_drives();
            (db, svc)
        },
        |_, svc| create(svc),
        |_, svc| {
            if given(svc)? == 0 {
                create(svc)?;
            }
            Ok(())
        },
        |db, _| share_create_state(db),
        |db, _| {
            format!(
                "grants {} lines {}",
                db.count("from share_grants"),
                db.count("from lockdown_log where action = 'share_created'")
            )
        },
    );
    assert!(ran.requests >= 5, "{ran:?}");
}
