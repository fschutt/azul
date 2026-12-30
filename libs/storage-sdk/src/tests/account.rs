//! Two and three clients of one account in a folder: devices, members, roles, versions, links, logs
//! and synced folders. Each client has a state folder of its own; the service folder is all they share.

use std::{fs, path::Path, thread, time::Duration};

use azul_core::json::OptionI64;
use azul_css::{corety::OptionString, AzString, StringVec};
use azul_storage::testing::TempDir;

use crate::{
    Seams, StorageHeldReason, StorageLinkAccess, StorageLinkAudience, StorageLinkOptions, StorageSharedLink, StorageSpace, StorageSpaceRole,
    SyncClient, SyncErrorKind, SyncFolder, SyncFolderState, SyncMode, SyncResolution,
};

fn az(text: &str) -> AzString {
    AzString::from(text.to_string())
}

fn kind<T: std::fmt::Debug>(result: Result<T, crate::SyncError>) -> SyncErrorKind {
    result.unwrap_err().kind
}

fn service(root: &Path) -> String {
    format!("folder:{}", root.join("service").display())
}

fn seams(root: &Path, device: &str) -> Seams {
    Seams::new(root.join("state").join(device))
        .with_key_file(root.join("keys").join(device).join("keys.json"))
        .with_device(device)
        .with_poll(Duration::from_millis(40))
}

fn owner(root: &Path) -> SyncClient {
    SyncClient::connect_with(seams(root, "laptop"), &service(root), "me").unwrap()
}

fn join(root: &Path, device: &str, code: &AzString) -> SyncClient {
    SyncClient::join_with(seams(root, device), &service(root), code.as_str()).unwrap()
}

fn put(space: &StorageSpace, path: &str, text: &str) {
    space.put(az(path), text.as_bytes().to_vec().into()).unwrap();
}

fn get(space: &StorageSpace, path: &str) -> Result<String, crate::SyncError> {
    space.get(az(path)).map(|b| String::from_utf8(b.data.as_ref().to_vec()).unwrap())
}

fn paths(space: &StorageSpace) -> Vec<String> {
    let list = space.list(az("")).unwrap();
    list.as_ref().iter().filter(|o| !o.is_folder).map(|o| o.path.as_str().to_string()).collect()
}

fn pair(space: &StorageSpace, root: &Path, name: &str, mode: SyncMode) -> (SyncFolder, std::path::PathBuf) {
    let local = root.join(name);
    fs::create_dir_all(&local).unwrap();
    (space.add_sync_folder(az(local.to_str().unwrap()), az("sync"), mode).unwrap(), local)
}

#[test]
fn a_device_without_a_code_is_locked_and_one_with_a_code_is_in() {
    let root = TempDir::new("sdk-join");
    let me = owner(root.path());
    put(&me.create_space(az("docs")).unwrap(), "a.txt", "one");
    let refused = SyncClient::connect_with(seams(root.path(), "phone"), &service(root.path()), "me");
    assert_eq!(kind(refused), SyncErrorKind::Locked);
    let code = me.invite().unwrap();
    let phone = join(root.path(), "phone", &code);
    assert_eq!(get(&phone.open_space(az("docs")).unwrap(), "a.txt").unwrap(), "one");
    let again = SyncClient::join_with(seams(root.path(), "tablet"), &service(root.path()), code.as_str());
    assert_eq!(kind(again), SyncErrorKind::Denied);
    assert_eq!(phone.info().unwrap().member.as_str(), "me");
    let text = "not a code";
    assert_eq!(
        kind(SyncClient::join_with(seams(root.path(), "x"), &service(root.path()), text)),
        SyncErrorKind::InvalidConfig
    );
}

#[test]
fn an_account_needs_a_place_for_its_keys() {
    let root = TempDir::new("sdk-no-keyring");
    let bare = Seams::new(root.path().join("state"));
    let error = SyncClient::connect_with(bare, &service(root.path()), "me").unwrap_err();
    assert_eq!(error.kind, SyncErrorKind::InvalidConfig);
    assert!(error.message.as_str().contains("AZLIN_KEY_FILE"));
    assert_eq!(fs::read_dir(root.path().join("service")).unwrap().count(), 0, "no account was made");
}

#[test]
fn nothing_of_a_space_is_readable_in_the_service_folder() {
    let root = TempDir::new("sdk-sealed");
    let space = owner(root.path()).create_space(az("customer-4711")).unwrap();
    put(&space, "reports/quarter.csv", "a very secret number");
    fn holds(dir: &Path, needle: &str) -> bool {
        fs::read_dir(dir).unwrap().any(|e| {
            let path = e.unwrap().path();
            path.file_name().unwrap().to_string_lossy().contains(needle)
                || if path.is_dir() {
                    holds(&path, needle)
                } else {
                    String::from_utf8_lossy(&fs::read(&path).unwrap()).contains(needle)
                }
        })
    }
    for needle in ["customer-4711", "quarter", "secret number"] {
        assert!(!holds(&root.path().join("service"), needle), "{needle}");
    }
}

#[test]
fn a_space_of_an_earlier_version_is_not_passed_over() {
    let root = TempDir::new("sdk-plain");
    fs::create_dir_all(root.path().join("service/docs")).unwrap();
    let error = owner(root.path()).create_space(az("docs")).unwrap_err();
    assert_eq!(error.kind, SyncErrorKind::InvalidConfig);
    assert!(error.message.as_str().contains("earlier version"));
}

#[test]
fn a_member_gets_a_role_and_loses_it_with_the_key() {
    let root = TempDir::new("sdk-roles");
    let me = owner(root.path());
    let space = me.create_space(az("books")).unwrap();
    put(&space, "a.txt", "one");
    let anna = join(root.path(), "anna-pc", &me.invite_member(az("anna")).unwrap());
    let ben = join(root.path(), "ben-pc", &me.invite_member(az("ben")).unwrap());
    assert_eq!(kind(anna.open_space(az("books"))), SyncErrorKind::NotFound);
    assert_eq!(kind(space.grant(az("nobody"), StorageSpaceRole::Viewer)), SyncErrorKind::NotFound);

    space.grant(az("anna"), StorageSpaceRole::Viewer).unwrap();
    space.grant(az("ben"), StorageSpaceRole::Uploader).unwrap();
    let hers = anna.open_space(az("books")).unwrap();
    assert_eq!(get(&hers, "a.txt").unwrap(), "one");
    assert_eq!(kind(hers.put(az("b.txt"), b"x".to_vec().into())), SyncErrorKind::Denied);
    let his = ben.open_space(az("books")).unwrap();
    put(&his, "from ben.txt", "scan");
    assert_eq!(kind(his.get(az("a.txt"))), SyncErrorKind::Denied);
    assert_eq!(kind(his.list(az(""))), SyncErrorKind::Denied);
    assert_eq!(paths(&space), ["a.txt", "from ben.txt"]);
    let members = space.members().unwrap();
    let mut members: Vec<_> = members.as_ref().iter().map(|m| (m.name.as_str().to_string(), m.role)).collect();
    members.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(
        members,
        [
            ("anna".to_string(), StorageSpaceRole::Viewer),
            ("ben".to_string(), StorageSpaceRole::Uploader),
            ("me".to_string(), StorageSpaceRole::Manager)
        ]
    );

    space.revoke(az("anna")).unwrap();
    put(&space, "after.txt", "two");
    assert_eq!(kind(get(&hers, "after.txt")), SyncErrorKind::Denied);
    assert_eq!(kind(get(&hers, "a.txt")), SyncErrorKind::Denied);
    assert_eq!(anna.list_spaces().unwrap().as_ref().len(), 0);
    assert_eq!(kind(space.revoke(az("anna"))), SyncErrorKind::NotFound);

    // Out of the account: she has to join again.
    assert_eq!(me.remove_member(az("anna"), false).unwrap().as_ref().len(), 0, "no space waits");
    assert_eq!(kind(anna.list_spaces()), SyncErrorKind::SignInAgain);
    let log = space.open_log(az("audit")).unwrap().read(1, 100).unwrap();
    let texts: Vec<_> = log.as_ref().iter().map(|l| l.text.as_str().to_string()).collect();
    assert_eq!(texts[0], "made the space");
    assert!(texts.contains(&"removed anna".to_string()) && texts.contains(&"changed the key (key 2)".to_string()));
}

#[test]
fn a_lockdown_stops_the_other_devices_until_the_code_cancels_it() {
    let root = TempDir::new("sdk-lockdown");
    let me = owner(root.path());
    let space = me.create_space(az("docs")).unwrap();
    put(&space, "a.txt", "one");
    assert_eq!(kind(me.lockdown()), SyncErrorKind::Denied, "nobody could cancel it");
    let code = me.create_recovery_code().unwrap();
    assert_eq!(kind(me.lockdown()), SyncErrorKind::Denied, "a code nobody confirmed is none");
    me.confirm_recovery_code(code.clone(), OptionString::None).unwrap();
    let other = me.create_recovery_code().unwrap();
    assert_eq!(kind(me.confirm_recovery_code(other, OptionString::None)), SyncErrorKind::Conflict);
    let phone = join(root.path(), "phone", &me.invite().unwrap());
    let there = phone.open_space(az("docs")).unwrap();
    assert_eq!(me.lockdown().unwrap().as_ref().len(), 0);
    assert!(me.info().unwrap().locked_down && phone.info().unwrap().locked_down);
    put(&space, "b.txt", "two");
    assert_eq!(kind(get(&there, "a.txt")), SyncErrorKind::Denied);
    assert_eq!(kind(phone.invite()), SyncErrorKind::Denied);
    assert_eq!(kind(phone.lockdown_cancel(az("AAAA"))), SyncErrorKind::InvalidConfig);
    phone.lockdown_cancel(code).unwrap();
    assert!(!me.info().unwrap().locked_down);
    assert_eq!(get(&there, "b.txt").unwrap(), "two");
}

#[test]
fn a_lost_device_is_taken_out_and_the_others_go_on() {
    let root = TempDir::new("sdk-devices");
    let me = owner(root.path());
    let space = me.create_space(az("docs")).unwrap();
    let phone = join(root.path(), "phone", &me.invite().unwrap());
    let there = phone.open_space(az("docs")).unwrap();
    put(&there, "a.txt", "one");
    let devices = me.devices().unwrap();
    assert_eq!(devices.as_ref().iter().map(|d| (d.member.as_str(), d.this_device)).filter(|d| d.1).count(), 1);
    let lost = devices.as_ref().iter().find(|d| !d.this_device).unwrap().id.clone();
    assert_eq!(kind(me.remove_device(az(&"0".repeat(32)), false)), SyncErrorKind::NotFound);
    assert_eq!(me.remove_device(lost, false).unwrap().as_ref().len(), 0);
    let left = me.devices().unwrap();
    assert_eq!(left.as_ref().len(), 1);
    assert_eq!(kind(me.remove_device(left.as_ref()[0].id.clone(), true)), SyncErrorKind::Denied, "the only one stays");
    assert_eq!(kind(get(&there, "a.txt")), SyncErrorKind::SignInAgain);
    assert_eq!(get(&space, "a.txt").unwrap(), "one");
}

#[test]
fn a_join_code_is_listed_and_taken_back() {
    let root = TempDir::new("sdk-invitations");
    let me = owner(root.path());
    let code = me.invite_member(az("anna")).unwrap();
    let open = me.invitations().unwrap();
    let [one] = open.as_ref() else { panic!("{open:?}") };
    assert_eq!((one.member.as_str(), one.created_by.as_str(), one.expires - one.created), ("anna", "me", 7 * 86_400));
    assert_eq!(me.withdraw_invitation(one.id.clone()).unwrap().as_ref().len(), 0);
    assert_eq!(me.invitations().unwrap().as_ref().len(), 0);
    assert_eq!(kind(me.withdraw_invitation(one.id.clone())), SyncErrorKind::Conflict);
    assert_eq!(kind(me.withdraw_invitation(az("x"))), SyncErrorKind::InvalidConfig);
    let late = SyncClient::join_with(seams(root.path(), "anna-pc"), &service(root.path()), code.as_str());
    assert_eq!(kind(late), SyncErrorKind::Denied);
}

#[test]
fn versions_come_back_one_by_one_and_as_of_a_time() {
    let root = TempDir::new("sdk-versions");
    let space = owner(root.path()).create_space(az("docs")).unwrap();
    put(&space, "notes/plan.txt", "one");
    thread::sleep(Duration::from_millis(1100));
    put(&space, "notes/plan.txt", "three");
    let versions = space.versions(az("notes/plan.txt")).unwrap();
    let versions = versions.as_ref();
    assert_eq!(versions.iter().map(|v| v.size).collect::<Vec<_>>(), [5, 3], "newest first");
    let then = versions[1].time;
    let info = space.restore_version(az("notes/plan.txt"), versions[1].version_id.clone()).unwrap();
    assert_eq!((info.size, get(&space, "notes/plan.txt").unwrap().as_str()), (3, "one"));
    thread::sleep(Duration::from_millis(1100));
    space.delete_file(az("notes/plan.txt")).unwrap();
    put(&space, "notes/late.txt", "late");
    assert!(space.restore_as_of(az("notes/"), then).unwrap().is_folder);
    assert_eq!(paths(&space), ["notes/plan.txt"]);
    assert!(space.versions(az("notes/plan.txt")).unwrap().as_ref().iter().any(|v| v.deleted));
    assert_eq!(kind(space.restore_as_of(az("notes/plan.txt"), 1)), SyncErrorKind::NotFound);
    assert_eq!(kind(space.versions(az("none"))), SyncErrorKind::NotFound);
}

#[test]
fn a_file_of_somebody_who_is_out_waits_for_a_manager() {
    let root = TempDir::new("sdk-held");
    let me = owner(root.path());
    let space = me.create_space(az("docs")).unwrap();
    put(&space, "in/a.txt", "mine");
    let anna = join(root.path(), "anna-pc", &me.invite_member(az("anna")).unwrap());
    space.grant(az("anna"), StorageSpaceRole::Uploader).unwrap();
    // Not through `put`, which looks at the file afterwards: a member with this role reads none.
    let _ = anna.open_space(az("docs")).unwrap().put(az("in/a.txt"), b"hers".to_vec().into());
    let _ = anna.open_space(az("docs")).unwrap().put(az("in/b.txt"), b"rubbish".to_vec().into());
    me.remove_member(az("anna"), true).unwrap();

    assert_eq!(paths(&space), ["in/a.txt"]);
    let held = space.held_files().unwrap();
    let [first, second] = held.as_ref() else { panic!("{held:?}") };
    assert_eq!((first.path.as_str(), first.member.as_str(), first.size, &first.link_id), ("in/a.txt", "anna", 4, &OptionString::None));
    assert_eq!((first.why, second.why), (StorageHeldReason::SenderMayNotSend, StorageHeldReason::SenderMayNotSend));
    assert_eq!(space.take_held_file(first.id.clone()).unwrap().path.as_str(), "in/a (2).txt");
    space.refuse_held_file(second.id.clone()).unwrap();
    assert_eq!(kind(space.refuse_held_file(second.id.clone())), SyncErrorKind::NotFound);
    assert_eq!((get(&space, "in/a.txt").unwrap(), get(&space, "in/a (2).txt").unwrap()), ("mine".into(), "hers".into()));
    assert!(space.held_files().unwrap().as_ref().is_empty());
}

#[test]
fn a_link_is_made_listed_opened_and_ended() {
    let root = TempDir::new("sdk-links");
    let me = owner(root.path());
    let space = me.create_space(az("docs")).unwrap();
    put(&space, "out/a.txt", "for you");
    put(&space, "private.txt", "for me");
    let visitor = || seams(root.path(), "visitor");
    let none = OptionString::None;

    let link = space.create_link(az("out/a.txt"), StorageLinkAccess::ReadOnly).unwrap();
    let open = StorageSharedLink::open_with(visitor(), link.url.clone(), none.clone(), false).unwrap();
    assert_eq!(open.files().as_ref()[0].path.as_str(), "a.txt");
    let to = root.path().join("downloads");
    fs::create_dir_all(&to).unwrap();
    let got = open.get_file(az("a.txt"), az(to.to_str().unwrap())).unwrap();
    assert_eq!(fs::read(got.local_path.as_str()).unwrap(), b"for you");
    assert_eq!(kind(open.get_file(az("a.txt"), az(to.to_str().unwrap()))), SyncErrorKind::Conflict);
    assert_eq!(kind(open.get(az("private.txt"))), SyncErrorKind::NotFound);
    let listed = space.links().unwrap();
    assert_eq!((listed.as_ref().len(), listed.as_ref()[0].downloads), (1, 1));
    space.revoke_link(link.id.clone()).unwrap();
    assert_eq!(space.links().unwrap().as_ref().len(), 0);
    assert_eq!(kind(open.get(az("a.txt"))), SyncErrorKind::Denied);
    assert_eq!(kind(StorageSharedLink::open_with(visitor(), link.url, none.clone(), false)), SyncErrorKind::Denied);

    // With options, for one member, who may add files.
    let anna = join(root.path(), "anna-pc", &me.invite_member(az("anna")).unwrap());
    let people: StringVec = vec![az("anna")].into();
    let options = StorageLinkOptions::default().with_people(people).with_access(StorageLinkAccess::ReadWrite);
    let link = space.create_link_with(az("out/"), options).unwrap();
    assert_eq!(link.access, StorageLinkAccess::ReadWrite);
    assert_eq!(kind(StorageSharedLink::open_with(visitor(), link.url.clone(), none.clone(), false)), SyncErrorKind::Denied);
    let open = anna.open_link(link.url, none.clone(), false).unwrap();
    fs::write(root.path().join("mine.txt"), "from anna").unwrap();
    open.put_file(az(root.path().join("mine.txt").to_str().unwrap()), az("b.txt")).unwrap();
    assert_eq!(get(&space, "out/b.txt").unwrap(), "from anna");

    // By approval.
    let options = StorageLinkOptions::default().with_audience(StorageLinkAudience::Approval);
    let link = space.create_link_with(az("private.txt"), options).unwrap();
    assert_eq!(kind(anna.open_link(link.url.clone(), none.clone(), false)), SyncErrorKind::Denied);
    anna.ask_for_link(link.url.clone()).unwrap();
    let waiting = space.links().unwrap().as_ref().iter().find(|l| l.id == link.id).unwrap().waiting.clone();
    assert_eq!(waiting.as_ref()[0].as_str(), "anna");
    space.approve_link(link.id, az("anna")).unwrap();
    assert_eq!(anna.open_link(link.url, none.clone(), false).unwrap().get(az("private.txt")).unwrap().size, 6);

    // What does not go together says what.
    let ended = StorageLinkOptions::default().with_expires(5);
    assert_eq!(kind(space.create_link_with(az("private.txt"), ended)), SyncErrorKind::InvalidConfig);
    let before = StorageLinkOptions { not_before: OptionI64::Some(-1), ..StorageLinkOptions::default() };
    assert_eq!(kind(space.create_link_with(az("private.txt"), before)), SyncErrorKind::InvalidConfig);
    let short = StorageLinkOptions::default().with_password(az("abc"));
    assert_eq!(kind(space.create_link_with(az("private.txt"), short)), SyncErrorKind::InvalidConfig);
    assert_eq!(kind(StorageSharedLink::open_with(visitor(), az("https://example.org/x"), none, false)), SyncErrorKind::InvalidConfig);
}

#[test]
fn a_log_keeps_one_order_for_two_devices() {
    let root = TempDir::new("sdk-log");
    let me = owner(root.path());
    let space = me.create_space(az("services")).unwrap();
    let phone = join(root.path(), "phone", &me.invite().unwrap());
    let (here, there) = (
        space.open_log(az("web")).unwrap(),
        phone.open_space(az("services")).unwrap().open_log(az("web")).unwrap(),
    );
    here.append(az("one")).unwrap();
    there.append(az("two")).unwrap();
    here.append(az("three")).unwrap();
    for log in [&here, &there] {
        let lines = log.read(1, 10).unwrap();
        let texts: Vec<_> = lines.as_ref().iter().map(|l| (l.number, l.text.as_str().to_string())).collect();
        assert_eq!(texts, [(1, "one".to_string()), (2, "two".to_string()), (3, "three".to_string())]);
    }
    assert_eq!(kind(here.append(az(&"x".repeat(70_000)))), SyncErrorKind::LimitExceeded);
    assert_eq!(kind(here.read(1, u32::MAX)), SyncErrorKind::LimitExceeded);
    assert_eq!(kind(space.open_log(az("audit")).unwrap().append(az("x"))), SyncErrorKind::Denied);
}

#[test]
fn synced_files_have_their_names_and_three_devices_agree() {
    let root = TempDir::new("sdk-three");
    let me = owner(root.path());
    let space = me.create_space(az("docs")).unwrap();
    let phone = join(root.path(), "phone", &me.invite().unwrap()).open_space(az("docs")).unwrap();
    let anna = join(root.path(), "anna-pc", &me.invite_member(az("anna")).unwrap());
    space.grant(az("anna"), StorageSpaceRole::Editor).unwrap();
    let anna_space = anna.open_space(az("docs")).unwrap();
    let (a, a_dir) = pair(&space, root.path(), "a", SyncMode::TwoWay);
    let (b, b_dir) = pair(&phone, root.path(), "b", SyncMode::TwoWay);
    let (c, c_dir) = pair(&anna_space, root.path(), "c", SyncMode::TwoWay);
    fs::write(a_dir.join("a.txt"), "one").unwrap();
    a.sync_now().unwrap();
    assert_eq!(get(&space, "sync/a.txt").unwrap(), "one", "the file has its name in the space");
    put(&phone, "sync/put.txt", "put by hand");
    b.sync_now().unwrap();
    c.sync_now().unwrap();
    for dir in [&b_dir, &c_dir] {
        assert_eq!(fs::read_to_string(dir.join("a.txt")).unwrap(), "one");
        assert_eq!(fs::read_to_string(dir.join("put.txt")).unwrap(), "put by hand");
    }

    // Two devices change one file while neither has seen the other's change.
    fs::write(a_dir.join("a.txt"), "from the laptop").unwrap();
    fs::write(b_dir.join("a.txt"), "from the phone!").unwrap();
    a.sync_now().unwrap();
    b.sync_now().unwrap();
    assert_eq!(b.status().state, SyncFolderState::NeedsAttention);
    assert_eq!(b.conflicts().as_ref()[0].path.as_str(), "a.txt");
    assert_eq!(fs::read_to_string(b_dir.join("a.txt")).unwrap(), "from the phone!", "nothing is written over");
    assert_eq!(get(&space, "sync/a.txt").unwrap(), "from the laptop");
    b.resolve(az("a.txt"), SyncResolution::KeepMine).unwrap();
    b.sync_now().unwrap();
    a.sync_now().unwrap();
    assert_eq!(fs::read_to_string(a_dir.join("a.txt")).unwrap(), "from the phone!");

    // Anna goes. Her folder gets no more, what she has stays, and the others go on with the new key.
    space.revoke(az("anna")).unwrap();
    fs::write(a_dir.join("secret.txt"), "new").unwrap();
    a.sync_now().unwrap();
    b.sync_now().unwrap();
    assert_eq!(fs::read_to_string(b_dir.join("secret.txt")).unwrap(), "new");
    fs::write(c_dir.join("hers.txt"), "hers").unwrap();
    assert_eq!(kind(c.sync_now()), SyncErrorKind::Denied);
    assert!(!c_dir.join("secret.txt").exists() && c_dir.join("a.txt").exists());
    a.sync_now().unwrap();
    assert!(!a_dir.join("hers.txt").exists());
}

#[test]
fn a_device_that_was_offline_catches_up_even_when_the_key_changed() {
    let root = TempDir::new("sdk-offline");
    let me = owner(root.path());
    let space = me.create_space(az("docs")).unwrap();
    let phone = join(root.path(), "phone", &me.invite().unwrap());
    let there = phone.open_space(az("docs")).unwrap();
    let (b, b_dir) = pair(&there, root.path(), "b", SyncMode::TwoWay);
    put(&space, "sync/a.txt", "one");
    b.sync_now().unwrap();

    // The service is out of reach: the phone goes on with what it has, and says so.
    let (service, away) = (root.path().join("service"), root.path().join("away"));
    fs::rename(&service, &away).unwrap();
    fs::write(b_dir.join("offline.txt"), "written offline").unwrap();
    assert!(b.sync_now().is_err());
    assert_eq!(fs::read_to_string(b_dir.join("a.txt")).unwrap(), "one");
    let _ = fs::remove_dir_all(&service);
    fs::rename(&away, &service).unwrap();

    // Meanwhile a member came and went: the space has another key.
    join(root.path(), "anna-pc", &me.invite_member(az("anna")).unwrap());
    space.grant(az("anna"), StorageSpaceRole::Viewer).unwrap();
    space.revoke(az("anna")).unwrap();
    put(&space, "sync/a.txt", "two");
    b.sync_now().unwrap();
    assert_eq!(fs::read_to_string(b_dir.join("a.txt")).unwrap(), "two");
    assert_eq!(get(&space, "sync/offline.txt").unwrap(), "written offline");
    // The next start of the program finds its keys.
    drop((b, there, phone));
    let phone = SyncClient::connect_with(seams(root.path(), "phone"), &format!("folder:{}", service.display()), "x").unwrap();
    assert_eq!(get(&phone.open_space(az("docs")).unwrap(), "sync/a.txt").unwrap(), "two");
}

#[test]
fn a_viewer_receives_and_an_uploader_syncs_nothing() {
    let root = TempDir::new("sdk-viewer");
    let me = owner(root.path());
    let space = me.create_space(az("docs")).unwrap();
    put(&space, "sync/a.txt", "one");
    let anna = join(root.path(), "anna-pc", &me.invite_member(az("anna")).unwrap());
    space.grant(az("anna"), StorageSpaceRole::Viewer).unwrap();
    let (folder, dir) = pair(&anna.open_space(az("docs")).unwrap(), root.path(), "c", SyncMode::TwoWay);
    folder.sync_now().unwrap();
    assert_eq!(fs::read_to_string(dir.join("a.txt")).unwrap(), "one");
    fs::write(dir.join("mine.txt"), "x").unwrap();
    let _ = folder.sync_now();
    assert_eq!(paths(&space), ["sync/a.txt"], "a viewer's files stay here");
    space.grant(az("anna"), StorageSpaceRole::Uploader).unwrap();
    assert_eq!(kind(folder.sync_now()), SyncErrorKind::Denied);
}
