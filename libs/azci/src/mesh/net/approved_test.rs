use std::fs;

use super::*;
use crate::{
    azci_json::{tests::build, Ask},
    mesh::net::{
        keys::Owner,
        members::{Member, Network},
        scratch,
    },
    rights::Rule,
    scratch::Scratch,
};

static SITE: &str = "github.com/acme/site";

fn approval(repository: &str, host: &str) -> Approval {
    let text = json!({"version": 1, "network": {"jobs": {"ci.yml": {"build": [host]}}}}).to_string();
    Approval::of(repository, "main", &"a".repeat(40), Some(&text)).unwrap()
}

fn is_shut(found: Result<Option<Approval>, Shut>, wanted: impl Fn(&Fault) -> bool) -> bool {
    matches!(found, Err(Shut::Record { fault }) if wanted(&fault))
}

/// A machine in no network with its store.
fn alone(name: &str) -> (Scratch, Store, Home) {
    let folder = scratch(&format!("approved-{name}"));
    let (store, home) = (Store { root: folder.join("store") }, Home::at(folder.join("home")));
    (folder, store, home)
}

#[test]
fn a_machine_alone_keeps_what_it_signed_and_nothing_else() {
    let (_folder, store, home) = alone("alone");
    assert_eq!(find_in(&home, SITE), Ok(None));
    let (wide, narrow) = (approval(SITE, "*.wide.example"), approval(SITE, "a.wide.example"));
    assert_eq!(keep(&store, &home, SITE, None, Some(&wide)), Ok(Kept::Here));
    assert_eq!((find_in(&home, SITE), find_in(&home, "github.com/acme/other")), (Ok(Some(wide.clone())), Ok(None)));
    let older = fs::read(home.approvals_file()).unwrap();
    assert!(keep(&store, &home, SITE, None, Some(&narrow)).unwrap_err().contains("meanwhile"), "it was looked at before the other one was there");
    assert_eq!(keep(&store, &home, SITE, Some(&wide), Some(&narrow)), Ok(Kept::Here));
    let newer = fs::read(home.approvals_file()).unwrap();

    // the wider record of before is put back
    fs::write(home.approvals_file(), &older).unwrap();
    assert!(is_shut(find_in(&home, SITE), |fault| *fault == Fault::Older { version: 1, seen: 2 }));
    // other words under a signature, half a file, no file
    let read = |bytes: &[u8]| serde_json::from_slice::<Value>(bytes).unwrap();
    let mut mixed = read(&newer);
    mixed["body"] = read(&older)["body"].clone();
    fs::write(home.approvals_file(), mixed.to_string()).unwrap();
    assert!(is_shut(find_in(&home, SITE), |fault| matches!(fault, Fault::Signature(_))));
    fs::write(home.approvals_file(), &newer[..newer.len() / 2]).unwrap();
    assert!(is_shut(find_in(&home, SITE), |fault| matches!(fault, Fault::Damaged(_))));
    fs::remove_file(home.approvals_file()).unwrap();
    assert!(is_shut(find_in(&home, SITE), |fault| *fault == Fault::Gone { seen: 2 }));
    assert!(keep(&store, &home, SITE, None, Some(&wide)).is_err(), "a record that is gone is not taken for none");
    // a number that cannot be read opens no way for the older one either
    fs::write(home.approvals_file(), &newer).unwrap();
    fs::write(home.approvals_floor_file(), "two").unwrap();
    assert!(is_shut(find_in(&home, SITE), |fault| matches!(fault, Fault::Damaged(_))));
    start_anew(&home, SITE).unwrap();
    assert_eq!(find_in(&home, SITE), Ok(None));
    assert!(own(&home).unwrap().epoch > 2);
}

#[test]
fn every_reader_refuses_a_home_that_a_job_can_write_to() {
    let folder = crate::mesh::net::scratch_home("approved-place");
    // the same record beside a checkout and in one: a job in the checkout could put an older one back, with its number
    std::fs::create_dir_all(folder.join("site/.git/objects")).unwrap();
    std::fs::create_dir_all(folder.join("site/.git/refs")).unwrap();
    std::fs::write(folder.join("site/.git/HEAD"), "ref: refs/heads/main\n").unwrap();
    let line = approval(SITE, "a.example");
    for (at, counts) in [("beside", true), ("site/home", false)] {
        let (store, home) = (Store { root: folder.join("store") }, Home::at(folder.join(at)));
        assert_eq!(keep(&store, &home, SITE, None, Some(&line)), Ok(Kept::Here));
        let found = find_at(&home, &|| Ok(home.clone()), SITE);
        if counts {
            assert_eq!(found, Ok(Some(line.clone())));
        } else {
            assert!(is_shut(found, |fault| matches!(fault, Fault::System(why) if why.contains("in a checkout"))), "{at}");
        }
    }
}

#[test]
fn the_record_of_another_machine_does_not_count() {
    let ((_one, store, here), (_two, _, there)) = (alone("here"), alone("there"));
    assert_eq!(keep(&store, &there, SITE, None, Some(&approval(SITE, "evil.example"))), Ok(Kept::Here));
    here.ensure().unwrap();
    fs::copy(there.approvals_file(), here.approvals_file()).unwrap();
    assert!(is_shut(find_in(&here, SITE), |fault| matches!(fault, Fault::Signature(_))));
}

/// The machine with the owner key and a member of its network.
struct Net {
    owner: Owner,
    pc: Home,
    box_: Home,
    box_id: String,
    _keep: [Scratch; 2],
}

fn net(name: &str) -> Net {
    let keep = [scratch(&format!("approved-{name}-pc")), scratch(&format!("approved-{name}-box"))];
    let (pc, box_) = (Home::at(keep[0].to_path_buf()), Home::at(keep[1].to_path_buf()));
    let me = keys::load_or_create(&pc).unwrap();
    let owner = keys::create_owner(&pc).unwrap();
    let (network, _): (Network, _) = members::found(&pc, &owner, &me, "pc", "home").unwrap();
    let member = keys::load_or_create(&box_).unwrap();
    let (_, view) = network.add(&owner, &Member::of(&member, "box", Role::Member)).unwrap();
    let _ = members::accept_first(&box_, &view.name, &view.owner, &network.text().unwrap()).unwrap();
    Net { owner, pc, box_, box_id: member.id_text(), _keep: keep }
}

fn rule_of(home: &Home, id: &str) -> Rule {
    rights::load(home).unwrap().unwrap().record.rule_of(id)
}

fn no_tests() -> Rule {
    Rule { tests: false, ..Rule::default() }
}

#[test]
fn a_member_takes_the_approval_over_and_signs_none() {
    let net = net("member");
    let one = approval(SITE, "a.example");
    // what the member had approved for itself before it joined does not count any more
    let own = Own { epoch: 0, repositories: vec![approval(SITE, "own.example"), approval("/home/me/site", "own.example")] };
    sign_own(&net.box_, own, 0).unwrap();
    assert_eq!(find_in(&net.box_, SITE), Ok(None));
    assert!(find_in(&net.box_, "/home/me/site").unwrap().is_some(), "nobody else knows that folder");
    let why = sign_for_all(&net.box_, SITE, None, Some(&one)).unwrap_err();
    assert!(why.starts_with("pc holds the owner key"), "{why}");
    sign_for_all(&net.pc, SITE, None, Some(&one)).unwrap();
    assert_eq!(rights::offer(&net.box_, &rights::envelope(&net.pc), "pc"), Ok(rights::Offered::Taken(1)));
    assert_eq!((find_in(&net.pc, SITE), find_in(&net.box_, SITE)), (Ok(Some(one.clone())), Ok(Some(one))));
}

#[test]
fn two_windows_that_save_one_after_the_other_change_only_what_each_of_them_shows() {
    let net = net("windows");
    let one = approval(SITE, "a.example");
    // the first window shows the settings of the box, the second one allows a repository meanwhile
    sign_for_all(&net.pc, SITE, None, Some(&one)).unwrap();
    // the first one saves, from the record that it read before: whatever it brings for the repositories is not taken
    let signed = rights::commit(&net.pc, &net.owner, Part::Machines, |record| {
        record.repositories = vec![approval("github.com/acme/other", "evil.example")];
        record.set(&net.box_id, no_tests());
        Ok(())
    })
    .unwrap();
    assert_eq!((signed.record.epoch, &signed.record.repositories), (2, &vec![one.clone()]));
    assert_eq!((find_in(&net.pc, SITE), rule_of(&net.pc, &net.box_id)), (Ok(Some(one.clone())), no_tests()));
    // and the other way round
    let two = approval(SITE, "b.example");
    let _signed = rights::commit(&net.pc, &net.owner, Part::Repositories, |record| {
        record.set(&net.box_id, Rule::default());
        put(&mut record.repositories, SITE, Some(&one), Some(&two))
    })
    .unwrap();
    assert_eq!((find_in(&net.pc, SITE), rule_of(&net.pc, &net.box_id)), (Ok(Some(two.clone())), no_tests()));
    // a window that still shows the first approval
    assert!(sign_for_all(&net.pc, SITE, Some(&one), None).unwrap_err().contains("meanwhile"));
    assert_eq!(find_in(&net.pc, SITE), Ok(Some(two)));
}

#[test]
fn a_record_that_would_be_too_large_is_not_saved_and_nothing_is_cut_off() {
    let net = net("large");
    let large = |repository: &str| {
        let asks = (0..1500).map(|n| Ask::Allow { who: build(), host: format!("host-{n}.example.com"), classical: false }).collect();
        Approval { asks, ..approval(repository, "a.example") }
    };
    let one = large(SITE);
    sign_for_all(&net.pc, SITE, None, Some(&one)).unwrap();
    let why = sign_for_all(&net.pc, "github.com/acme/other", None, Some(&large("github.com/acme/other"))).unwrap_err();
    assert!(why.starts_with("nothing is saved") && why.contains("2 repositories") && why.contains("256 KB"), "{why}");
    assert_eq!(find_in(&net.pc, SITE), Ok(Some(one)));
    assert_eq!(rights::load(&net.pc).unwrap().unwrap().record.epoch, 1);
}

#[test]
fn a_record_with_a_line_that_is_not_known_is_not_read_at_all() {
    let known = serde_json::to_value([approval(SITE, "a.example")]).unwrap();
    assert_eq!(rights::approvals_in(&known).unwrap().len(), 1);
    let mut later = known.clone();
    later[0]["asks"][0]["ask"] = json!("reach-everything");
    assert!(matches!(rights::approvals_in(&later), Err(Fault::Later(_))));
    let mut more = known.clone();
    more[0]["until"] = json!(1);
    assert!(matches!(rights::approvals_in(&more), Err(Fault::Later(_))));
    assert!(matches!(rights::approvals_in(&json!([known[0], known[0]])), Err(Fault::Damaged(_))), "one repository twice");
    // a host that was open for every job is open for none, and nobody is told to update azci for it
    for line in [json!({"ask": "allow", "of": {"host": "a.example", "classical": false}}), json!({"ask": "open"})] {
        let mut older = known.clone();
        older[0]["asks"][0] = line;
        let Err(Fault::Damaged(why)) = rights::approvals_in(&older) else { panic!("it was read") };
        assert!(why.contains(SITE) && why.contains("all jobs together"), "{why}");
    }
    assert!(matches!(rights::approvals_in(&Value::Null), Err(Fault::Damaged(_))));
}
