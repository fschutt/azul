use azul_crypto::rng::OsRng;
use serde_json::json;

use super::*;
use crate::visitor::testbed::{users, NOW};

const SITE: &str = "site.example.org";

fn ids() -> Vec<ForServer> {
    vec![ForServer::alone("00112233445566778899aabbccddeeff")]
}

#[test]
fn a_change_follows_what_the_servers_hold() {
    let one = next(SITE, &ids(), None, &Change::Settings(users()), NOW, &mut OsRng).unwrap();
    assert_eq!((one.serial, one.keys.len()), (NOW, 1));
    let two = next(SITE, &ids(), Some(&one), &Change::Settings(json!({"mode": "anonymous"})), NOW, &mut OsRng).unwrap();
    assert_eq!((two.serial, &two.keys, two.settings.mode), (NOW + 1, &one.keys, Mode::Anonymous));
    for change in [Change::Rotate, Change::SignOutAll] {
        assert_eq!(next(SITE, &ids(), None, &change, NOW, &mut OsRng).unwrap_err().code, "access-none");
    }
    let shown = shown(SITE, Some(&next(SITE, &ids(), Some(&two), &Change::Rotate, NOW, &mut OsRng).unwrap()), NOW);
    assert_eq!((shown["serial"].as_u64(), shown["keys"].as_u64(), shown["key_from"].as_u64()), (Some(NOW + 2), Some(2), Some(NOW + access::KEY_LEAD_SECONDS)));
    assert_eq!(super::shown(SITE, None, NOW)["settings"]["mode"], "anonymous");
}

#[test]
fn an_invitation_is_for_a_person_of_the_team_or_for_a_new_one() {
    let with = |settings| next(SITE, &ids(), None, &Change::Settings(settings), NOW, &mut OsRng).unwrap();
    let team = with(json!({"mode": "team", "team": [{"id": "anna", "email": "anna@example.org"}]}));
    assert!(invite(&team, Some("ANNA@example.org"), 7, NOW).unwrap().starts_with("https://site.example.org/_azl/auth/sign-in?invite="));
    let open = with(json!({"mode": "passkeys"}));
    assert!(invite(&open, None, 30, NOW).is_ok());
    for (held, member, days) in [(&team, None, 7), (&team, Some("zoe"), 7), (&open, Some("anna"), 7), (&open, None, 0), (&open, None, 31), (&with(users()), None, 7), (&with(json!({"mode": "team", "team": [{"id": "anna", "email": "anna@example.org"}], "idp": {"issuer": "https://id.example.org", "client_id": "x"}})), Some("anna"), 7)] {
        assert_eq!(invite(held, member, days, NOW).unwrap_err().code, "access-invite");
    }
}
