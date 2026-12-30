use azul_crypto::rng::OsRng;
use azul_storage::testing::TempDir;

use super::*;
use crate::{
    account::{self, ACCOUNT_KEY_NAME},
    admin_model,
    key_store::{KeyStore, MemoryKeyStore},
    limits::Limits,
    signed_doc::keys_of_text,
};

const ACCOUNT: (&str, &str) = ("azlin", ACCOUNT_KEY_NAME);

/// The folder of a workspace with a code: the folder, the code, and what marks its copies.
fn lab() -> (TempDir, String, CopyKey) {
    let dir = TempDir::new("copy-from");
    let store = MemoryKeyStore::new();
    let made = account::create_now(&store, 1).unwrap();
    let text = store.get(ACCOUNT_KEY_NAME).unwrap().unwrap();
    account::save_file(dir.path(), &made.file, &Limits::default()).unwrap();
    admin_model::save(dir.path(), &admin_model::sample(), &Limits::default()).unwrap();
    std::fs::write(dir.path().join("signed-in.json"), "a sign-in").unwrap();
    std::fs::write(dir.path().join("known_hosts"), "a confirmed key").unwrap();
    std::fs::write(dir.path().join("recovery-until-3.json"), "an older code").unwrap();
    std::fs::write(dir.path().join("move-example.org.json"), "a domain that moves").unwrap();
    std::fs::create_dir(dir.path().join("ci")).unwrap();
    std::fs::write(dir.path().join("ci/stores.json"), format!("{{\"address\":\"{}/ci/local.db\"}}", dir.path().display())).unwrap();
    std::fs::write(dir.path().join("ci/local.db"), "sealed secrets").unwrap();
    let (code, copies) = (recovery::new_code(&mut OsRng).unwrap().to_string(), CopyKey::of(&text).unwrap());
    let mut file = RecoveryFile::new(&code, &made.key_id, &keys_of_text(&text).unwrap(), &mut OsRng, 7).unwrap();
    file.keep(ACCOUNT.0, ACCOUNT.1, text.expose(), &copies, &mut OsRng).unwrap();
    recovery::save(dir.path(), &file).unwrap();
    (dir, code, copies)
}

fn copy_of(dir: &TempDir, copies: &CopyKey) -> CopyFile {
    made_of(dir, copies).copy
}

fn made_of(dir: &TempDir, copies: &CopyKey) -> Made {
    CopyFile::make(dir.path(), recovery::load(dir.path()).unwrap().unwrap(), copies, &["local.db".to_string()], &mut OsRng, 9).unwrap()
}

#[test]
fn one_file_and_the_code_bring_the_whole_folder_back() {
    let (from, code, copies) = lab();
    let place = TempDir::new("copy-file");
    let path = place.path().join("Example.azworkspace");
    copy_of(&from, &copies).write(&path).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(!text.contains("example.org") && !text.contains(&code) && !text.contains(ACCOUNT_KEY_NAME));
    let to = TempDir::new("copy-to");
    let copy = CopyFile::read(&path).unwrap();
    let other = recovery::new_code(&mut OsRng).unwrap();
    assert_eq!(copy.unpack(&other, ACCOUNT, to.path(), 11, &|| true).unwrap_err().key, "azworkspace-recovery-other-code");
    assert!(std::fs::read_dir(to.path()).unwrap().next().is_none(), "nothing is written for a wrong code");
    // Create Account, then a look around: there is an account and an empty workspace
    let mut looked_around = admin_model::Workspace::made_by("another");
    looked_around.access.day = 20_000;
    admin_model::save(to.path(), &looked_around, &Limits::default()).unwrap();
    std::fs::write(to.path().join("known_hosts"), "a key of this computer").unwrap();
    assert_eq!(copy.unpack(&code, ACCOUNT, to.path(), 11, &|| true), Ok(Unpacked::There(Back { stays: Vec::new(), aside: vec!["kept-until-11-known_hosts".to_string(), "kept-until-11-workspace.json".to_string()] })));
    assert!(to.path().join("kept-until-11-workspace.json").exists());
    assert_eq!(std::fs::read_to_string(to.path().join("kept-until-11-known_hosts")).unwrap(), "a key of this computer");
    assert_eq!(std::fs::read_to_string(to.path().join("ci/stores.json")).unwrap(), format!("{{\"address\":\"{}/ci/local.db\"}}", to.path().display()));
    for name in ["workspace.json", "account.json", "recovery.json", "known_hosts", "recovery-until-3.json", "move-example.org.json", "ci/local.db"] {
        assert_eq!(std::fs::read(to.path().join(name)).unwrap(), std::fs::read(from.path().join(name)).unwrap(), "{name}");
    }
    assert!(!to.path().join("signed-in.json").exists(), "the sign-in of the other computer stays there");
    // a workspace that is there is not written over
    assert_eq!(copy.unpack(&code, ACCOUNT, to.path(), 11, &|| true).unwrap_err().key, "azworkspace-copy-not-empty");
    assert_eq!(admin_model::load(to.path(), &Limits::default()).unwrap().workspace, admin_model::load(from.path(), &Limits::default()).unwrap().workspace);
}

/// Somebody who has the copy changes it, or makes one of his own with the public half that is in it.
#[test]
fn a_copy_that_was_changed_is_refused() {
    let (from, code, copies) = lab();
    let copy = copy_of(&from, &copies);
    let store = MemoryKeyStore::new();
    account::create_now(&store, 1).unwrap();
    let mallory = CopyKey::of(&store.get(ACCOUNT_KEY_NAME).unwrap().unwrap()).unwrap();
    let forged = copy_of(&from, &mallory);
    for (what, changed) in [("forged", forged), ("the day", CopyFile { made: 10, ..copy.clone() }), ("the mark", CopyFile { mark: String::new(), ..copy.clone() })] {
        let to = TempDir::new("copy-changed");
        assert!(changed.unpack(&code, ACCOUNT, to.path(), 11, &|| true).is_err(), "{what}");
        assert!(std::fs::read_dir(to.path()).unwrap().next().is_none(), "{what}");
    }
}

/// The program ended, or the disk was full, before the workspace was written: the same press goes on.
#[test]
fn what_stopped_in_the_middle_goes_on() {
    let (from, code, copies) = lab();
    let copy = copy_of(&from, &copies);
    let to = TempDir::new("copy-middle");
    assert_eq!(copy.unpack(&code, ACCOUNT, to.path(), 11, &|| true), Ok(Unpacked::There(Back::default())));
    std::fs::remove_file(to.path().join("workspace.json")).unwrap();
    // a key that came to the file since then stays in it
    let mut file = recovery::load(to.path()).unwrap().unwrap();
    file.keep("azlin", "ssh-new", "a new login", &copies, &mut OsRng).unwrap();
    recovery::save(to.path(), &file).unwrap();
    assert_eq!(copy.unpack(&code, ACCOUNT, to.path(), 12, &|| true), Ok(Unpacked::There(Back::default())));
    assert!(to.path().join("workspace.json").exists());
    assert!(recovery::load(to.path()).unwrap().unwrap().has("azlin", "ssh-new"));
    // the recovery file of another workspace is not written over
    let (other, _, _) = lab();
    std::fs::remove_file(to.path().join("workspace.json")).unwrap();
    std::fs::copy(other.path().join("recovery.json"), to.path().join("recovery.json")).unwrap();
    assert_eq!(copy.unpack(&code, ACCOUNT, to.path(), 12, &|| true).unwrap_err().key, "azworkspace-copy-not-empty");
}

/// The person pressed "Cancel", or his workspace is here in a folder of its own: nothing is written.
#[test]
fn a_copy_that_nobody_waits_for_and_one_of_an_account_that_is_here_change_nothing() {
    let (from, code, copies) = lab();
    let copy = copy_of(&from, &copies);
    let to = TempDir::new("copy-not");
    assert_eq!(copy.unpack(&code, ACCOUNT, to.path(), 11, &|| false), Ok(Unpacked::NotWanted));
    assert!(std::fs::read_dir(to.path()).unwrap().next().is_none());
    let file = account::load_file(from.path()).unwrap();
    let mut here = AccountsHere::default();
    here.know(&file, &account::own_entry(file.key_id()), false, true);
    here.save(to.path(), &Limits::default()).unwrap();
    let refused = copy.unpack(&code, ACCOUNT, to.path(), 11, &|| true).unwrap_err();
    assert_eq!(refused.key, "azworkspace-copy-not-empty");
    assert!(!to.path().join("workspace.json").exists() && !to.path().join("recovery.json").exists());
}

/// AzCI ran on that computer before and has secrets of its own there.
#[test]
fn the_secrets_that_are_there_are_not_written_over() {
    let (from, code, copies) = lab();
    let copy = copy_of(&from, &copies);
    for there in ["stores.json", "local.db", "local.db-wal", "secrets.sqlite.db"] {
        let to = TempDir::new("copy-ci");
        std::fs::create_dir(to.path().join("ci")).unwrap();
        std::fs::write(to.path().join("ci").join(there), "of AzCI").unwrap();
        let back = Back { stays: vec!["ci/local.db".to_string(), "ci/stores.json".to_string()], aside: Vec::new() };
        assert_eq!(copy.unpack(&code, ACCOUNT, to.path(), 11, &|| true), Ok(Unpacked::There(back)), "{there}");
        assert_eq!(std::fs::read_dir(to.path().join("ci")).unwrap().count(), 1);
        assert_eq!(std::fs::read_to_string(to.path().join("ci").join(there)).unwrap(), "of AzCI");
        assert!(to.path().join("workspace.json").exists());
    }
    // the tools that AzCI fetched have no secrets in them
    let to = TempDir::new("copy-ci-tools");
    std::fs::create_dir(to.path().join("ci")).unwrap();
    std::fs::write(to.path().join("ci/tools.sqlite.db"), "tools").unwrap();
    assert_eq!(copy.unpack(&code, ACCOUNT, to.path(), 11, &|| true), Ok(Unpacked::There(Back::default())));
    assert_eq!(std::fs::read_to_string(to.path().join("ci/local.db")).unwrap(), "sealed secrets");
    assert_eq!(std::fs::read_to_string(to.path().join("ci/tools.sqlite.db")).unwrap(), "tools");
}

/// A key that was moved out of `~/.ssh` is named in the workspace only, and an order is paid for.
#[test]
fn a_workspace_with_one_key_and_an_order_that_runs_are_not_taken_for_nothing() {
    let (from, code, copies) = lab();
    let copy = copy_of(&from, &copies);
    let mut one_key = admin_model::Workspace::made_by("another");
    one_key.ssh.agent_at_login = true;
    assert!(one_key.is_empty() && !one_key.has_nothing() && admin_model::Workspace::made_by("another").has_nothing());
    let to = TempDir::new("copy-key");
    admin_model::save(to.path(), &one_key, &Limits::default()).unwrap();
    assert_eq!(copy.unpack(&code, ACCOUNT, to.path(), 11, &|| true).unwrap_err().key, "azworkspace-copy-not-empty");
    for order in STAYS {
        let to = TempDir::new("copy-order");
        std::fs::write(to.path().join(order), "an order").unwrap();
        let key = match order {
            "team.json" => "azworkspace-copy-not-empty",
            KEY_THAT_WAITS => "azworkspace-copy-key-here",
            _ => "azworkspace-copy-order-here",
        };
        assert_eq!(copy.unpack(&code, ACCOUNT, to.path(), 11, &|| true).unwrap_err().key, key, "{order}");
        assert_eq!(std::fs::read_dir(to.path()).unwrap().count(), 1, "{order}");
    }
}

/// Somebody ordered a server here a year ago and deleted it, and looked at the guide for a server and left it. Nobody waits for either of them.
#[test]
fn an_order_that_is_over_holds_no_copy_up() {
    use crate::{registrar, vm::{model::ProviderId, ordered::{VmIntent, VmJournalFile, VmState}}};

    let (from, code, copies) = lab();
    let copy = copy_of(&from, &copies);
    let server = |state| {
        let order = VmIntent { seq: 1, provider: ProviderId::Hetzner, name: "azlin-1".to_string(), region: "fsn1".to_string(), size: "cx22".to_string(), price: registrar::Money::from_units(4), currency: "EUR".to_string(), at: 5, state, server_id: Some("7".to_string()), key_id: None, ipv4: None, delete_lost: false };
        serde_json::to_vec(&VmJournalFile { intents: vec![order], ..VmJournalFile::new() }).unwrap()
    };
    for (state, is_needed) in [(VmState::Deleted, false), (VmState::Failed, false), (VmState::Dismissed, false), (VmState::Ready, true), (VmState::Deleting, true), (VmState::Unknown, true)] {
        let to = TempDir::new("copy-over");
        std::fs::write(to.path().join("vm-orders.json"), server(state)).unwrap();
        std::fs::write(to.path().join("registrar-epik.json"), serde_json::to_vec(&registrar::JournalFile::new()).unwrap()).unwrap();
        std::fs::write(to.path().join(KEY_THAT_WAITS), br#"{"key":{},"role":"any","at":"nowhere"}"#).unwrap();
        let came = copy.unpack(&code, ACCOUNT, to.path(), 11, &|| true);
        if is_needed {
            assert_eq!(came.unwrap_err().key, "azworkspace-copy-order-here", "{state:?}");
        } else {
            let aside = ["registrar-epik.json", "vm-orders.json", KEY_THAT_WAITS].map(|name| format!("kept-until-11-{name}")).to_vec();
            assert_eq!(came, Ok(Unpacked::There(Back { stays: Vec::new(), aside })), "{state:?}");
        }
    }
    assert_eq!(needed(KEY_THAT_WAITS, br#"{"at":{"vendor":"buyvm"}}"#), Needed::Key);
}

/// The first try put a file aside, and then the disk was full. The second one finds it done and names it all the same.
#[test]
fn what_an_earlier_try_put_aside_is_named_too() {
    let (from, code, copies) = lab();
    let copy = copy_of(&from, &copies);
    let to = TempDir::new("copy-again");
    std::fs::write(to.path().join("kept-until-10-known_hosts"), "a key of this computer").unwrap();
    assert_eq!(copy.unpack(&code, ACCOUNT, to.path(), 11, &|| true), Ok(Unpacked::There(Back { stays: Vec::new(), aside: vec!["kept-until-10-known_hosts".to_string()] })));
}

/// AzCI moves a secret out of the file beside its database while the backup is read.
#[test]
fn files_that_change_while_they_are_read_are_read_again() {
    use std::cell::Cell;

    let (time, reads) = (Cell::new(0), Cell::new(0));
    let read_until = |quiet_at: usize| {
        time.set(0);
        reads.set(0);
        unmoved(MOST_READS, &|| Ok(time.get()), &|| {
            reads.set(reads.get() + 1);
            if reads.get() < quiet_at {
                time.set(time.get() + 1);
            }
            Ok(reads.get())
        })
    };
    assert_eq!(read_until(1), Ok(1));
    assert_eq!(read_until(3), Ok(3));
    assert_eq!(read_until(MOST_READS + 1).unwrap_err().key, "azworkspace-copy-moves");
}

/// Somebody read the copy and puts one of his own in its place: his account, sealed to the public half that is in it.
#[test]
fn a_copy_of_another_account_is_refused_by_the_code() {
    let (from, code, copies) = lab();
    let found = copy_of(&from, &copies);
    let (his, _, his_copies) = lab();
    let his_key = {
        let store = MemoryKeyStore::new();
        let made = account::create_now(&store, 1).unwrap();
        (made.key_id, store.get(ACCOUNT_KEY_NAME).unwrap().unwrap())
    };
    let owner = recovery::load(from.path()).unwrap().unwrap();
    // with the mark of the code over the true account, and with his own account named
    for account in [owner.account.clone(), his_key.0.clone()] {
        let mut file = RecoveryFile { account, kept: Vec::new(), ..owner.clone() };
        assert_eq!(file.key, found.key);
        file.keep(ACCOUNT.0, ACCOUNT.1, his_key.1.expose(), &his_copies, &mut OsRng).unwrap();
        let forged = CopyFile::make(his.path(), file, &CopyKey::of(&his_key.1).unwrap(), &["local.db".to_string()], &mut OsRng, 9).unwrap().copy;
        let to = TempDir::new("copy-his");
        let refused = forged.unpack(&code, ACCOUNT, to.path(), 11, &|| true).unwrap_err();
        assert!(["azworkspace-recovery-foreign", "azworkspace-recovery-failed"].contains(&refused.key.as_str()), "{}", refused.key);
        assert!(std::fs::read_dir(to.path()).unwrap().next().is_none());
    }
}

/// The list names the stores: nothing else of AzCI goes into a copy or comes out of one.
#[test]
fn a_copy_has_only_the_stores_that_its_list_names() {
    let (from, code, copies) = lab();
    std::fs::write(from.path().join("ci/node.key"), "a key of AzCI").unwrap();
    let recovery = recovery::load(from.path()).unwrap().unwrap();
    let made = CopyFile::make(from.path(), recovery.clone(), &copies, &["node.key".to_string(), "local.db".to_string()], &mut OsRng, 9).unwrap();
    assert_eq!(made.without, ["ci/node.key"]);
    let files = [("ci/node.key".to_string(), STANDARD.encode("a key of somebody else"))].into_iter().collect();
    let copy = CopyFile::sealed(&Files { dir: from.path().display().to_string(), recovery, files }, &copies, &mut OsRng, 9).unwrap();
    let to = TempDir::new("copy-node");
    assert_eq!(copy.unpack(&code, ACCOUNT, to.path(), 11, &|| true).unwrap_err().key, "azworkspace-copy-failed");
    assert!(std::fs::read_dir(to.path()).unwrap().next().is_none());
    let list = br#"{"a":["C:\\Users\\anna\\.azlin\\ci\\x.db"],"b":"/ci/y.db"}"#;
    assert_eq!(stores_of(list, r"C:\Users\anna\.azlin"), ["x.db"]);
}

/// The account was being removed from this computer when the program ended: the next start would remove what the copy brought.
#[test]
fn a_removal_that_was_cut_off_does_not_go_on_in_the_files_of_the_copy() {
    let (from, code, copies) = lab();
    let copy = copy_of(&from, &copies);
    let file = account::load_file(from.path()).unwrap();
    for is_apart in [false, true] {
        let to = TempDir::new("copy-going");
        let mut here = AccountsHere::default();
        here.know(&file, &account::own_entry(file.key_id()), false, is_apart);
        here.removes(file.key_id());
        here.save(to.path(), &Limits::default()).unwrap();
        assert_eq!(copy.unpack(&code, ACCOUNT, to.path(), 11, &|| true), Ok(Unpacked::There(Back::default())));
        crate::account_remove::go_on(to.path());
        assert!(to.path().join("workspace.json").exists());
        let here = AccountsHere::load(to.path());
        assert!(here.get(file.key_id()).is_some_and(|known| !known.is_apart));
    }
}

/// The file was damaged, and the start put it aside: a copy is what he needs then.
#[test]
fn a_copy_comes_back_where_the_workspace_was_damaged() {
    let (from, code, copies) = lab();
    let copy = copy_of(&from, &copies);
    let to = TempDir::new("copy-damaged");
    std::fs::write(to.path().join("workspace.json"), "{\"people\":").unwrap();
    assert!(admin_model::load(to.path(), &Limits::default()).unwrap().notice.is_some() && !to.path().join("workspace.json").exists());
    assert_eq!(copy.unpack(&code, ACCOUNT, to.path(), 11, &|| true), Ok(Unpacked::There(Back::default())));
    assert_eq!(admin_model::look(to.path(), &Limits::default()), admin_model::look(from.path(), &Limits::default()));
}

/// On the second computer of a person only the list says who he is: the workspace names the account of the first one.
#[test]
fn a_copy_of_a_shared_workspace_is_the_one_of_the_person_who_made_it() {
    use crate::team_file::{Place, Standing, TeamFile};

    let (from, code, copies) = lab();
    let account = recovery::load(from.path()).unwrap().unwrap().account;
    let mut workspace = admin_model::sample();
    assert!(workspace.people.len() > 1, "the sample has more than one person");
    for (person, member) in workspace.people.iter_mut().zip(["aa", "bb"]) {
        (person.member, person.account) = (Some(member.repeat(16)), Some("of the first computer".to_string()));
    }
    // Anna is no owner of the shared workspace, and Ben used her computer and her account before.
    workspace.people[0].role = admin_model::Role::Member;
    workspace.people[1].account = Some(account.clone());
    let anna = workspace.people[0].id.clone();
    admin_model::save(from.path(), &workspace, &Limits::default()).unwrap();
    let mut team = TeamFile::new(Place::Folder("/srv/space".to_string()), &"aa".repeat(16), &account);
    // whoever made the space is its owner by the list
    team.state.founder = "aa".repeat(16);
    let write = |team: &TeamFile| std::fs::write(from.path().join("team.json"), serde_json::to_vec(team).unwrap()).unwrap();
    let make = || CopyFile::make(from.path(), recovery::load(from.path()).unwrap().unwrap(), &copies, &[], &mut OsRng, 9);
    write(&team);
    let made = make().unwrap();
    assert_eq!(made.shared, Shared::Yes);
    let to = TempDir::new("copy-of-shared");
    assert!(matches!(made.copy.unpack(&code, ACCOUNT, to.path(), 11, &|| true), Ok(Unpacked::There(_))));
    let back = admin_model::look(to.path(), &Limits::default()).unwrap();
    assert!(back.people.iter().all(|person| person.member.is_none()) && !to.path().join("team.json").exists());
    assert_eq!(back.people.iter().filter(|person| person.account.as_ref() == Some(&account)).map(|person| person.id.clone()).collect::<Vec<_>>(), [anna.clone()]);
    assert!(back.people.iter().any(|person| person.id == anna && person.role == admin_model::Role::Owner), "nobody else can sign in there");
    let refused = |team: TeamFile| {
        write(&team);
        make().map(|made| made.shared).unwrap_err().key
    };
    for standing in [Standing::Closed, Standing::Out] {
        assert_eq!(refused(TeamFile { standing, ..team.clone() }), "azworkspace-team-ended");
    }
    assert_eq!(refused(TeamFile { account: "another".to_string(), ..team.clone() }), "azworkspace-team-other-account");
    assert_eq!(refused(TeamFile { member: "cc".repeat(16), ..team }), "azworkspace-copy-not-in-yet");
}
