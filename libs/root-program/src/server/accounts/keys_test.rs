use super::super::bed::{login, print as of, APP, BEN, CLARA};
use super::*;

fn text(text: &str) -> Text {
    Text { bytes: text.as_bytes().to_vec(), mode: 0o600, owner: Account { user: 0, group: 0 }, hand: Hand::Root }
}

fn prints(line: &str) -> Vec<Option<KeyPrint>> {
    listed(&text(line))
        .map(|key| match key {
            Key::Is { print, .. } => Some(print),
            Key::Unreadable { .. } => None,
        })
        .collect()
}

#[test]
fn a_line_is_read_as_sshd_reads_it() {
    let clara = || vec![Some(of(CLARA))];
    for line in [
        format!("ssh-ed25519 {CLARA}"),
        format!("\t ssh-ed25519\t \t{CLARA} words behind it\r"),
        // the options end at the first blank outside of quotes, and `\"` ends no quote
        format!("no-pty,command=\"echo \\\" ssh-ed25519 {BEN}\" ssh-ed25519 {CLARA}"),
        // sshd passes over white space of this kind inside of a key
        format!("ssh-ed25519 {}\u{b}{}", &CLARA[..20], &CLARA[20..]),
        // and stops at a zero
        format!("ssh-ed25519 {CLARA}\0 more"),
    ] {
        assert_eq!(prints(&line), clara(), "{line:?}");
    }
    // cut off behind the name of the type, and in the middle of the number
    for line in [format!("ssh-ed25519 {}", &CLARA[..20]), format!("ssh-ed25519 {}", &CLARA[..40]), format!("command=\"a ssh-ed25519 {CLARA}"), "ssh-ed25519".to_string(), format!("ed25519 {CLARA}")] {
        assert_eq!(prints(&line), [None], "{line:?}");
    }
    assert!(prints(&format!("\n  \n# ssh-ed25519 {CLARA}\n")).is_empty());
}

#[test]
fn a_line_goes_wherever_the_key_stands_in_it() {
    let (keys, keep) = (BTreeSet::from([of(CLARA)]), of(APP));
    let clara = format!("x\nno-pty ssh-ed25519 {CLARA}\nssh-ed25519 {BEN} {CLARA}\n# {CLARA}\nssh-ed25519 {BEN}");
    assert_eq!(without(&text(&clara), &keys, &keep), Without::Now(format!("x\n# {CLARA}\nssh-ed25519 {BEN}").into_bytes()));
    assert_eq!(without(&text(&format!("ssh-ed25519 {BEN}\n")), &keys, &keep), Without::Same);
    assert_eq!(without(&text(&format!("ssh-ed25519 {CLARA} {APP}\n")), &keys, &keep), Without::TakesOwn);
}

#[test]
fn a_new_key_gets_the_options_of_the_one_it_is_like() {
    let line = |key: &str| KeyLine::try_from(format!("ssh-ed25519 {key}")).unwrap();
    let with = |file: &str| with(&text(file), &line(BEN), &of(BEN), &of(APP));
    let now = |text: String| With::Now(text.into_bytes());
    let ours = format!("ssh-ed25519 {APP} azlin-workspace");
    let new = format!("ssh-ed25519 {BEN} azlin-workspace\n");
    // a last line without an end gets one, or the new key would become a part of it
    assert_eq!(with(&ours), now(format!("{ours}\n{new}")));
    assert_eq!(with(&format!("# a\n{ours}\nno key\n{ours}\n")), now(format!("# a\n{ours}\n{new}no key\n{ours}\n")));
    let options = "restrict,command=\"a \\\" ssh-ed25519 b\"";
    assert_eq!(with(&format!("{options}  {ours}\r\n")), now(format!("{options}  {ours}\r\n{options} {new}")));
    assert_eq!(with(&format!("{ours}\nssh-ed25519 {BEN} there\n")), With::Same);
    assert_eq!(with(&format!("ssh-ed25519 {CLARA}\n# {ours}\n")), With::NotLike);
    // the new key lets nobody in when it is cut off, says another type, or is a certificate
    assert_eq!(print_of(&line(BEN)), Some(of(BEN)));
    for bad in [format!("ssh-ed25519 {}", &BEN[..40]), format!("ssh-rsa {BEN}"), "ssh-ed25519-cert-v01@openssh.com AAAA".to_string()] {
        assert_eq!(print_of(&KeyLine::try_from(bad.clone()).unwrap()), None, "{bad}");
    }
}

#[test]
fn only_the_options_of_this_program_come_and_go() {
    let only = "restrict,command=\"x order\"";
    let opening = |file: &str, opens: Opens| opening(&text(file), &of(APP), opens, only);
    let now = |text: String| Opening::Now(text.into_bytes());
    let ours = format!("ssh-ed25519 {APP} azlin-workspace");
    let (open, shut) = (format!("# a\r\n{ours}\nssh-ed25519 {BEN}\nno key"), format!("# a\r\n{only} {ours}\nssh-ed25519 {BEN}\nno key"));
    assert_eq!(opening(&open, Opens::OnlyOrders), now(shut.clone()));
    assert_eq!(opening(&shut, Opens::Shell), now(open.clone()));
    assert_eq!(opening(&open, Opens::Shell), Opening::Same);
    assert_eq!(opening(&shut, Opens::OnlyOrders), Opening::Same);
    // the key opens a shell while one of its lines does
    assert_eq!(opening(&format!("{only} {ours}\n{ours}"), Opens::OnlyOrders), now(format!("{only} {ours}\n{only} {ours}\n")));
    for other in ["restrict", "restrict,command=\"x order; sh\"", "from=\"*\",restrict,command=\"x order\"", "RESTRICT,command=\"x order\""] {
        for opens in [Opens::Shell, Opens::OnlyOrders] {
            assert_eq!(opening(&format!("{ours}\n{other} {ours}\n"), opens), Opening::OtherOptions, "{other}");
        }
    }
    assert_eq!(opening(&format!("# {ours}\nssh-ed25519 {BEN} {APP}\n"), Opens::OnlyOrders), Opening::NotThere);
}

#[test]
fn the_signs_in_a_path_are_the_ones_of_sshd() {
    let person = Person { login: login("clara"), account: Account { user: 1001, group: 1001 }, home: "/home/clara".to_string() };
    let path = |pattern: &str| path(pattern, &person).map(|path| path.to_string_lossy().into_owned());
    assert_eq!(path(".ssh/authorized_keys").unwrap(), "/home/clara/.ssh/authorized_keys");
    assert_eq!(path("%h/keys").unwrap(), "/home/clara/keys");
    assert_eq!(path("/etc/ssh/keys/%u-%U%%").unwrap(), "/etc/ssh/keys/clara-1001%");
    for pattern in ["%x", "keys%"] {
        assert_eq!(path(pattern), Err(SshdNo::Broken));
    }
}

/// A link that leads nowhere today can lead to a file tomorrow, so it is no file without keys.
#[test]
fn a_link_that_leads_nowhere_is_not_an_account_without_keys() {
    let room = azul_testroom::Room::new("accounts-keys-link");
    let link = |to: &str, name: &str| std::os::unix::fs::symlink(room.join(to), room.join(name)).unwrap();
    link("nowhere", "file");
    link("nowhere", "folder");
    std::os::unix::fs::symlink("/dev/null", room.join("null")).unwrap();
    assert_eq!(open(&room.join("file")), Read::NotKnown(Why::Refused));
    assert_eq!(open(&room.join("folder/authorized_keys")), Read::NotKnown(Why::Refused));
    assert_eq!(open(&room.join("other/authorized_keys")), Read::NotThere);
    assert_eq!(open(&room.join("null")), Read::NotThere);
    // a file that a link leads to is read, and written where it is
    fs::write(room.join("nowhere"), "old").unwrap();
    let Read::Known(old) = open(&room.join("file")) else { panic!("not read") };
    assert_eq!(old.bytes, b"old");
    replace(&room.join("file"), 0o640, b"new").unwrap();
    assert_eq!(fs::read(room.join("nowhere")).unwrap(), b"new");
    assert_eq!(fs::metadata(room.join("nowhere")).unwrap().mode() & 0o777, 0o640);
    assert!(fs::symlink_metadata(room.join("file")).unwrap().is_symlink());
}
