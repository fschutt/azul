//! The operator's tax settings are read whole or not at all.

use std::collections::BTreeMap;

use azlin_proto::master::MasterKey;
use azlin_tax::{Country, Day};

use super::{read, to_book, to_sell, Reading, Settings, Trust, SEAL_KEY};
use crate::sqlite_db::{master_of_these_tests, sqlite_service, Sqlite};
use crate::tests::ready;
use crate::tiers::OPERATOR_CARD_KEY;
use crate::Service;

const T: i64 = 1_798_000_000;

fn trust() -> Trust {
    Trust::Masters(vec![master_of_these_tests()])
}

fn country(code: &str) -> Country {
    Country::parse(code).unwrap_or_else(|| panic!("{code} is a country"))
}

/// What an operator sets: the EU registration, a country that is not sold to, one with a registration of its own.
fn set_by_the_operator() -> Settings {
    let rows = [
        ("oss_since", "2027-01-01"),
        ("policy:CH", "block"),
        ("registered:NO", "250"),
    ];
    let rows = rows.map(|(key, value)| (key.to_string(), value.to_string()));
    Settings::of(BTreeMap::from(rows))
}

/// A server on whose database the operator has set his choices, sealed as `azctl finance settings` does it.
fn server() -> (Service<Sqlite>, Sqlite) {
    let (svc, db) = sqlite_service();
    let sealed = set_by_the_operator().replace(&master_of_these_tests(), Day::from_unix(T));
    ready(svc.dbs.biz.commit(&sealed)).expect("the settings are written");
    (svc, db)
}

fn reading(svc: &Service<Sqlite>, trust: &Trust) -> Reading {
    ready(read(&svc.dbs.biz, trust)).expect("the database answers")
}

/// What a server says that does not have the operator's settings whole.
const NO_SETTINGS: &str = "no_tax_settings (HTTP 503)";

/// Whether the server sells to `code`, or what it refuses with.
fn sells_to(svc: &Service<Sqlite>, code: &str) -> Result<(), String> {
    ready(crate::tax::refuse_country(
        &svc.dbs.biz,
        &trust(),
        country(code),
    ))
    .map_err(|r| crate::error_code(&r))
}

#[test]
fn what_the_operator_set_is_read_as_it_was_set() {
    let (svc, _db) = server();
    let Reading::Known(settings) = reading(&svc, &trust()) else {
        panic!("the settings carry their seal");
    };
    assert_eq!(settings, set_by_the_operator());
    assert_eq!(settings.oss_since(), Day::parse("2027-01-01"));
    assert_eq!(settings.policy(country("CH")), Some("block"));
    assert_eq!(settings.policy(country("GB")), None);
    assert_eq!(settings.registrations(), vec![(country("NO"), 250)]);
}

/// The row that blocks Switzerland is taken away. The server must not take that for "Switzerland is sold to": it sells to
/// nobody there, and it writes no sale into the books, until the operator has looked.
#[test]
fn a_missing_tax_row_sells_nothing() {
    let (svc, db) = server();
    let blocked = sells_to(&svc, "CH").expect_err("the operator blocked it");
    assert!(blocked.ends_with("(HTTP 403)"), "{blocked}");
    db.exec("delete from tax_settings where key = 'policy:CH'");
    let nothing = Err(NO_SETTINGS.to_string());
    assert_eq!(sells_to(&svc, "CH"), nothing);
    assert_eq!(sells_to(&svc, "GB"), nothing, "nor to any other country");
    assert_eq!(
        ready(to_sell(&svc.dbs.biz, &trust())).map_err(|r| r.status),
        Err(503)
    );
    assert!(ready(to_book(&svc.dbs.biz, &trust())).is_err());
}

/// Every way in which somebody who can write the table, but holds no master, could change what the rows say.
#[test]
fn a_row_that_somebody_else_wrote_is_not_a_setting() {
    for change in [
        "update tax_settings set value = 'sell' where key = 'policy:CH'",
        "update tax_settings set value = '0' where key = 'registered:NO'",
        "update tax_settings set key = 'policy:GB' where key = 'policy:CH'",
        "insert into tax_settings(key, value, day) values('policy:GB', 'sell', 1)",
        "delete from tax_settings where key = 'oss_since'",
        "delete from tax_settings where key = 'seal'",
        "update tax_settings set value = '' where key = 'seal'",
        // the rows are gone and the seal is there: that is not "nobody has set anything yet"
        "delete from tax_settings where key != 'seal'",
    ] {
        let (svc, db) = server();
        db.exec(change);
        assert_eq!(reading(&svc, &trust()), Reading::NotOurs, "{change}");
    }
}

/// `a` + `bc` and `ab` + `c` are the same letters. They are not the same settings.
#[test]
fn a_seal_does_not_fit_the_same_letters_cut_in_another_place() {
    let set = |key: &str, value: &str| {
        Settings::of(BTreeMap::from([(key.to_string(), value.to_string())]))
    };
    let master = master_of_these_tests();
    assert_ne!(
        set("policy:CH", "block").seal(&master),
        set("policy:C", "Hblock").seal(&master)
    );
}

/// The seal of another master, for example of one that was retired, is none.
#[test]
fn a_seal_of_a_master_that_is_not_held_does_not_count() {
    let (svc, _db) = server();
    let another = Trust::Masters(vec![MasterKey::new(0, [8; 32])]);
    assert_eq!(reading(&svc, &another), Reading::NotOurs);
    assert_eq!(reading(&svc, &Trust::Masters(vec![])), Reading::NotOurs);
}

/// A server that was just set up sells nothing: nobody has said yet where it may sell.
#[test]
fn a_server_on_which_nothing_is_set_sells_nothing() {
    let (svc, _db) = sqlite_service();
    assert_eq!(reading(&svc, &trust()), Reading::NotThere);
    assert_eq!(sells_to(&svc, "GB"), Err(NO_SETTINGS.to_string()));
    assert!(ready(to_book(&svc.dbs.biz, &trust())).is_err());
}

/// An operator who has no special wish seals an empty set, and that is an answer.
#[test]
fn an_empty_set_with_its_seal_is_a_choice() {
    let (svc, db) = sqlite_service();
    let sealed = Settings::default().replace(&master_of_these_tests(), Day::from_unix(T));
    ready(svc.dbs.biz.commit(&sealed)).expect("written");
    assert_eq!(db.count("from tax_settings"), 1);
    assert_eq!(reading(&svc, &trust()), Reading::Known(Settings::default()));
}

/// The operator's card lies in the same table under a signature of its own. A new card does not break the seal, and new
/// settings do not take the card away.
#[test]
fn the_card_of_the_operator_is_no_setting() {
    let (svc, db) = server();
    db.exec(&format!(
        "insert into tax_settings(key, value, day) values('{OPERATOR_CARD_KEY}', 'a card', 1)"
    ));
    assert_eq!(
        reading(&svc, &trust()),
        Reading::Known(set_by_the_operator())
    );
    let again = Settings::default().replace(&master_of_these_tests(), Day::from_unix(T));
    ready(svc.dbs.biz.commit(&again)).expect("written");
    assert_eq!(
        db.column("select key from tax_settings order by key"),
        vec![
            Some(OPERATOR_CARD_KEY.to_string()),
            Some(SEAL_KEY.to_string())
        ]
    );
}

/// The masters are changed: the settings get the seal of the new one, and settings that carried no seal of ours get none.
#[test]
fn new_masters_seal_only_what_was_ours() {
    let old = master_of_these_tests();
    let new = MasterKey::new(1, [9; 32]);
    let reseal = |svc: &Service<Sqlite>| {
        let held = [old.clone()];
        ready(crate::money_seal::reseal(
            &svc.dbs.biz,
            &svc.dbs.accounts,
            &held,
            &new,
        ))
        .expect("resealed")
    };
    let (svc, _db) = server();
    reseal(&svc);
    let only_new = Trust::Masters(vec![new.clone()]);
    assert_eq!(
        reading(&svc, &only_new),
        Reading::Known(set_by_the_operator())
    );

    let (svc, db) = server();
    db.exec("update tax_settings set value = 'sell' where key = 'policy:CH'");
    reseal(&svc);
    assert_eq!(reading(&svc, &only_new), Reading::NotOurs);
}
