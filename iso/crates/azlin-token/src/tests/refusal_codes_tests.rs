//! What the token server's refusals say, as the app reads them (REVIEW28 T1-7): the status and
//! the code tell the app what to do, and a refusal with the status of another meaning sends the
//! user the wrong way. A child of `repeats_sqlite_tests`, whose worlds it uses.

use super::*;

/// REVIEW28 T1-7: a recovery signature that is not the drive's, on a call the drive token
/// already authenticated (adding a recovery key), is a refusal of the call: 403
/// `bad_recovery_signature`. The app reads a 401 to a call with a drive token as "the token is
/// gone" and sends the user to sign in to the drive again, which a mistyped recovery code needs
/// nothing of. The lockdown by a recovery key has no token behind it and keeps its 401.
#[test]
fn t1_7_a_wrong_recovery_signature_on_a_call_with_a_drive_token_is_a_403_not_a_401() {
    let (kit, other, new) = (key(1), key(2), key(3));
    let (svc, db) = with_keys(&[("rk_kit", &kit)]);
    let r = ask(&svc, add_key(&other, &new, "a new key"), T);
    assert_eq!(r.status, 403, "{}", body_of(&r));
    assert_eq!(body_of(&r)["error"], "bad_recovery_signature");
    assert_eq!(db.count("from recovery_keys"), 1, "nothing was added");
    // no token vouches for a lockdown: the same wrong signature is still unauthorized there
    let r = ask(&svc, recovery_lockdown(&other, "nonce-0123456789abcdef"), T);
    assert_eq!(r.status, 401, "{}", body_of(&r));
    assert_eq!(body_of(&r)["error"], "unauthorized");
    // the control: the drive's own key adds it
    let r = ask(&svc, add_key(&kit, &new, "a new key"), T);
    assert_eq!(r.status, 201, "{}", body_of(&r));
    assert_eq!(db.count("from recovery_keys"), 2);
}
