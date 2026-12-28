use azul_storage::testing::TempDir;

use super::*;

const SITE: &str = "shop.example.org";

fn server(digit: char, name: &str) -> Server {
    Server { id: digit.to_string().repeat(FINGERPRINT_DIGITS), name: name.to_string() }
}

#[test]
fn a_note_is_read_as_it_was_written_and_a_damaged_one_is_no_open_site() {
    let dir = TempDir::new("known");
    let home = Home::new(dir.path());
    assert_eq!(of(&home, SITE).unwrap(), None);
    for known in [Known::Closed(Mode::Team), Known::Out, Known::Waits(vec![server('a', "one"), server('b', "two")])] {
        note(&home, SITE, &known).unwrap();
        assert_eq!(of(&home, SITE).unwrap(), Some(known));
    }
    for damaged in ["", "closed\n", "closed nobody\n", "out", "out\nmore\n", "waits\nzz one\n", "waits\n", "open\n"] {
        std::fs::write(file(&home, SITE), damaged).unwrap();
        assert_eq!(of(&home, SITE).unwrap_err().code, "access-note", "{damaged:?}");
        assert!(went_out(&home, SITE).is_err(), "{damaged:?}");
    }
}

#[test]
fn a_version_that_goes_out_never_opens_what_is_known_to_be_closed() {
    let dir = TempDir::new("known");
    let home = Home::new(dir.path());
    went_out(&home, SITE).unwrap();
    assert_eq!(of(&home, SITE).unwrap(), Some(Known::Out));
    note(&home, SITE, &Known::Closed(Mode::Idp)).unwrap();
    went_out(&home, SITE).unwrap();
    assert_eq!(of(&home, SITE).unwrap(), Some(Known::Closed(Mode::Idp)));
}

/// What a server says when it is taken out is noted; one that says nothing is remembered as that.
#[test]
fn a_server_that_leaves_takes_no_knowledge_with_it() {
    let dir = TempDir::new("known");
    let home = Home::new(dir.path());
    let (one, two) = (server('a', "one"), server('b', "two"));
    let sites = ["waits.example.org", "both.example.org", "team.example.org", "broken.example.org", "idp.example.org"];
    note(&home, sites[0], &Known::Waits(vec![one.clone()])).unwrap();
    note(&home, sites[1], &Known::Waits(vec![one.clone(), two.clone()])).unwrap();
    note(&home, sites[4], &Known::Closed(Mode::Idp)).unwrap();
    let said = [(sites[2].to_string(), Some(Mode::Team)), (sites[3].to_string(), None), (sites[4].to_string(), Some(Mode::Team))];
    leaves(&home, &one, Some(&said)).unwrap();
    let known = sites.map(|site| of(&home, site).unwrap().unwrap());
    assert_eq!(known, [Known::Out, Known::Waits(vec![two.clone()]), Known::Closed(Mode::Team), Known::Waits(vec![one.clone()]), Known::Closed(Mode::Idp)]);
    assert_eq!(unheard(&home).unwrap(), []);
    leaves(&home, &two, None).unwrap();
    assert_eq!(unheard(&home).unwrap(), std::slice::from_ref(&two));
    assert_eq!(of(&home, sites[1]).unwrap().unwrap(), known[1], "it was not heard: a deploy waits for it still");
    // It is back before it is taken out, and answers.
    leaves(&home, &two, Some(&[])).unwrap();
    assert_eq!((unheard(&home).unwrap(), of(&home, sites[1]).unwrap().unwrap()), (Vec::new(), Known::Out));
}

#[test]
fn the_newest_settings_are_noted_for_each_family_and_a_damaged_note_is_no_zero() {
    let dir = TempDir::new("known");
    let home = Home::new(dir.path());
    assert_eq!(newest(&home, SITE, "aa").unwrap(), 0);
    note_newest(&home, SITE, "aa", 1_797_944_700).unwrap();
    note_newest(&home, SITE, "bb", 7).unwrap();
    assert_eq!((newest(&home, SITE, "aa").unwrap(), newest(&home, SITE, "bb").unwrap(), of(&home, SITE).unwrap()), (1_797_944_700, 7, None), "two sites of one name have nothing to do with each other");
    for at in 0..20 {
        note_newest(&home, SITE, &format!("c{at}"), 1).unwrap();
    }
    assert_eq!(families(&home, SITE).unwrap().len(), MOST_FAMILIES);
    for damaged in ["", "\n", "aa many\n", "aa 12"] {
        std::fs::write(newest_file(&home, SITE), damaged).unwrap();
        assert_eq!(newest(&home, SITE, "aa").unwrap_err().code, "access-note", "{damaged:?}");
    }
}
