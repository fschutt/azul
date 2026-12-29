use std::{collections::BTreeSet, path::Path};

use azlin_orders::{Ended, Unsure};

use super::*;
use crate::{
    mail::{DriveCopy, Order},
    server::{
        bed::Bed,
        mail::{
            fake::{bed, Fails, ADMIN},
            SECRETS,
        },
    },
    No as RootNo, Order as RootOrder,
};

const ANNA: &str = "/etc/azlin/mailboxes/anna@one.example.secret";

fn renew(bed: &Bed, others: Others) -> Ended<crate::Done, RootNo> {
    bed.owned.own(RootOrder::Mail(Order::NewPassword { address: "anna@one.example".to_string().try_into().unwrap(), others }))
}

fn renewed(bed: &Bed, others: Others) -> Renewed {
    match renew(bed, others) {
        Ended::Done(crate::Done::Mail(Done::Renewed(renewed))) => renewed,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_new_password_ends_everything_that_was_signed_in() {
    let (bed, stalwart) = bed("mail-renew", Fails::Nothing);
    let new = renewed(&bed, Others::End);
    let password = new.password.clone();
    assert_eq!(
        new,
        Renewed {
            password: password.clone(),
            ways_in: Seen::Known(WaysIn { app_passwords: 2, api_keys: 1, passkeys: 0, kept: 0 }),
            programs: Seen::Known(2),
            notices: Seen::Known(3),
            rules: Seen::Known(0),
            copy: DriveCopy::Written,
        }
    );
    assert_eq!(bed.owned.bed.text(ANNA), password.expose());
    // the mailbox at the other domain is not touched, and all other ways in go with the same change
    assert_eq!(*stalwart.changes.borrow(), [json!({ "credentials": { "0": { "@type": "Password", "secret": password.expose() } } })]);
}

#[test]
fn the_other_ways_in_stay_when_the_admin_wants_it() {
    let (bed, stalwart) = bed("mail-renew-keep", Fails::Nothing);
    let new = renewed(&bed, Others::Keep);
    assert_eq!(new.ways_in, Seen::Known(WaysIn { app_passwords: 0, api_keys: 0, passkeys: 0, kept: 3 }));
    // an account that had only an app password gets its password at a free number
    *stalwart.ways.borrow_mut() = vec!["AppPassword", "ApiKey"];
    let free = renewed(&bed, Others::Keep);
    assert_eq!(
        *stalwart.changes.borrow(),
        [
            json!({ "credentials/0/secret": new.password.expose(), "credentials/0/expiresAt": null }),
            json!({ "credentials/2": { "@type": "Password", "secret": free.password.expose() } }),
        ]
    );
}

#[test]
fn a_program_that_stays_signed_in_is_ended_by_its_name() {
    let (bed, stalwart) = bed("mail-renew-programs", Fails::Nothing);
    stalwart.ends_programs.set(false);
    assert_eq!(renewed(&bed, Others::End).programs, Seen::Known(2));
    assert!(stalwart.programs.borrow().is_empty());
}

#[test]
fn what_could_not_be_ended_is_said_beside_the_password() {
    for (at, fails) in [Fails::WaysIn, Fails::Programs, Fails::ProgramList, Fails::Notices, Fails::Rules].into_iter().enumerate() {
        let (bed, stalwart) = bed("mail-renew-part", fails);
        stalwart.ends_programs.set(fails != Fails::Programs);
        if fails == Fails::Rules {
            *stalwart.sends.borrow_mut() = BTreeSet::from(["r1", "r3", "script", "vacation"]);
        }
        let new = renewed(&bed, Others::End);
        // the password is in force and is told in each of these cases
        assert_eq!((new.password.expose().len(), new.copy), (48, DriveCopy::Written), "{at}");
        assert_eq!(new.ways_in == Seen::NotKnown, fails == Fails::WaysIn, "{at}");
        assert_eq!(new.programs == Seen::NotKnown, [Fails::Programs, Fails::ProgramList].contains(&fails), "{at}");
        assert_eq!(new.notices == Seen::NotKnown, fails == Fails::Notices, "{at}");
        assert_eq!(new.rules, Seen::Known(if fails == Fails::Rules { 3 } else { 0 }), "{at}");
    }
    // the folder of the passwords is not only root's, so nothing is written there
    let (bed, _) = self::bed("mail-renew-folder", Fails::Nothing);
    let place = bed.owned.bed.home.place();
    place.make_folder(Path::new("/etc/azlin"), 0o755).unwrap();
    place.make_folder(Path::new(SECRETS), 0o777).unwrap();
    assert_eq!(renewed(&bed, Others::End).copy, DriveCopy::NotWritten);
}

#[test]
fn without_a_change_the_old_password_stays() {
    for (fails, ended) in [
        (Fails::Group, Ended::No(RootNo::Mail(No::NotAMailbox))),
        (Fails::Change, Ended::No(RootNo::Mail(No::Refused))),
        (Fails::Line, Ended::NotKnown(Unsure::NotSeen)),
    ] {
        let (bed, stalwart) = bed("mail-renew-refused", fails);
        assert_eq!(renew(&bed, Others::End), ended);
        assert!(!bed.has(ANNA));
        // no sign-in with a password that is not in force
        assert!(stalwart.calls.borrow().iter().all(|(login, _)| login.starts_with(ADMIN)));
    }
    let (bed, stalwart) = self::bed("mail-renew-nobody", Fails::Nothing);
    let order = Order::NewPassword { address: "bob@one.example".to_string().try_into().unwrap(), others: Others::End };
    assert_eq!(bed.owned.own(RootOrder::Mail(order)), Ended::No(RootNo::Mail(No::NoMailbox)));
    assert!(stalwart.changes.borrow().is_empty());
}

#[test]
fn a_name_from_the_mail_server_that_is_no_plain_word_goes_into_no_request() {
    for id in ["", "a/b", "a\"b", "../a", "a b", "ä", &"a".repeat(129)] {
        assert!(!plain(id), "{id:?}");
    }
    assert!(plain("Az09-_."));
}
