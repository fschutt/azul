use super::*;

#[test]
fn the_first_device_makes_the_account_and_a_second_one_joins_with_a_code() {
    let dir = folder();
    let laptop = Computer::new(dir.path(), "laptop");
    let phone = Computer::new(dir.path(), "phone");
    let first = laptop.connect().unwrap();
    first.space("notes", true).unwrap().drive().unwrap().put("a.txt", b"hello").unwrap();

    // Another computer does not get in by naming a login.
    assert!(matches!(phone.connect(), Err(DriveError::Locked { .. })));

    let code = first.invite_device().unwrap();
    let second = phone.join(&code).unwrap();
    assert_eq!(second.info().unwrap().member, "laptop", "a further device is of the same member");
    assert_eq!(second.space_names().unwrap(), ["notes"]);
    let space = second.space("notes", false).unwrap();
    assert_eq!(space.drive().unwrap().get("a.txt").unwrap(), b"hello");

    // The next start needs no code.
    let again = phone.connect().unwrap();
    assert_eq!(again.info().unwrap().device, second.info().unwrap().device);
}

/// The folder of the account is a synced one, and a new computer has a part of it. A second account would lie where the first one arrives.
#[test]
fn no_second_account_is_made_where_a_part_of_one_has_arrived() {
    let dir = folder();
    let owner = Computer::new(dir.path(), "laptop").connect().unwrap();
    let space = owner.space("notes", true).unwrap();
    space.drive().unwrap().put("a.txt", b"hello").unwrap();
    space.create_link("a.txt", &LinkSettings::default()).unwrap();
    let code = owner.invite_device().unwrap();
    for part in ["people", "s", "links"] {
        let here = folder();
        copy_tree(&dir.path().join(part), &here.path().join(part));
        let first = here.path().join("people/000000000000.json");
        if first.exists() {
            std::fs::remove_file(&first).unwrap();
        }
        let phone = Computer::new(here.path(), "phone");
        for _ in 0..2 {
            assert!(matches!(phone.connect(), Err(DriveError::NotArrived { .. })), "{part}");
            assert!(matches!(phone.join(&code), Err(DriveError::NotArrived { .. })), "{part}");
        }
        assert!(!first.exists(), "{part}: nothing was made");
        copy_tree(dir.path(), here.path());
        assert!(matches!(phone.connect(), Err(DriveError::Locked { .. })), "{part}");
        assert_eq!(phone.join(&code).unwrap().space_names().unwrap(), ["notes"], "{part}");
    }
}

#[test]
fn a_code_works_once_and_a_damaged_one_not_at_all() {
    let dir = folder();
    let first = Computer::new(dir.path(), "laptop").connect().unwrap();
    let code = first.invite_device().unwrap();
    Computer::new(dir.path(), "phone").join(&code).unwrap();
    denied(Computer::new(dir.path(), "thief").join(&code));

    let other = folder();
    Computer::new(other.path(), "x").connect().unwrap();
    let code = first.invite_device().unwrap();
    denied(Computer::new(other.path(), "phone").join(&code));
    for bad in ["", "not a code", "azlin-space-join:", "azlin-space-join:AAAA", &code[..code.len() - 9]] {
        let result = Computer::new(dir.path(), "phone").join(bad);
        assert!(matches!(result, Err(DriveError::InvalidConfig(_))), "{bad}");
    }
    // The code itself is a secret that is not in the folder.
    assert!(!anywhere(dir.path(), code.trim_start_matches(JOIN_PREFIX).as_bytes()));
}

#[test]
fn a_new_member_sees_no_space_and_only_an_owner_invites_one() {
    let dir = folder();
    let owner = Computer::new(dir.path(), "owner").connect().unwrap();
    owner.space("books", true).unwrap();
    let code = owner.invite_member("anna").unwrap();
    assert!(matches!(owner.invite_member("anna"), Err(DriveError::Conflict { .. })), "a name is one member's");
    let anna = Computer::new(dir.path(), "tablet").join(&code).unwrap();
    assert_eq!(anna.info().unwrap().member, "anna");
    assert!(anna.space_names().unwrap().is_empty());
    assert!(matches!(anna.space("books", false), Err(DriveError::NotFound { .. })));
    denied(anna.space("books", true));
    denied(anna.space("new", true));
    denied(anna.invite_member("eve"));
    denied(anna.remove_member("owner", false));
    let mut members: Vec<_> = owner.members().unwrap().into_iter().map(|m| (m.name, m.owner, m.devices.len())).collect();
    members.sort();
    assert_eq!(members, [("anna".to_string(), false, 1), ("owner".to_string(), true, 1)]);
    // A member adds its own second device.
    let code = anna.invite_device().unwrap();
    assert_eq!(Computer::new(dir.path(), "annas phone").join(&code).unwrap().info().unwrap().member, "anna");
    denied(owner.remove_member("owner", false));
}

#[test]
fn the_folder_tells_no_names_and_no_contents() {
    let dir = folder();
    let owner = Computer::new(dir.path(), "secretive-owner").connect().unwrap();
    owner.invite_member("secretive-anna").unwrap();
    let space = owner.space("secretive-space", true).unwrap();
    space.drive().unwrap().put("secretive-folder/plan.txt", b"secretive-content").unwrap();
    space.log("secretive-log").unwrap().append("secretive-line").unwrap();
    let link = LinkSettings { title: Some("secretive-title".into()), ..LinkSettings::default() };
    space.create_link("secretive-folder/", &link).unwrap();
    assert!(!anywhere(dir.path(), b"secretive"));
}

#[test]
fn a_lockdown_refuses_every_other_device_until_the_recovery_code_cancels_it() {
    let dir = folder();
    let laptop = Computer::new(dir.path(), "laptop").connect().unwrap();
    let phone_pc = Computer::new(dir.path(), "phone");
    let mine = laptop.space("notes", true).unwrap();
    mine.drive().unwrap().put("before.txt", b"1").unwrap();
    denied(laptop.lockdown());
    let recovery = Service::new_recovery_code().unwrap();
    laptop.set_recovery_code(&recovery, None).unwrap();
    let phone = phone_pc.join(&laptop.invite_device().unwrap()).unwrap();
    let theirs = phone.space("notes", false).unwrap();
    assert_eq!(theirs.drive().unwrap().get("before.txt").unwrap(), b"1");
    let epoch = mine.stamp().unwrap().epoch;
    let open_code = laptop.invite_device().unwrap();

    assert!(laptop.lockdown().unwrap().is_empty(), "no space waits");
    assert!(laptop.info().unwrap().locked_down);
    // Again on the same device: it only goes on where it stopped.
    let (entries, locked) = (people_entries(dir.path()), mine.stamp().unwrap());
    laptop.lockdown().unwrap();
    assert_eq!((people_entries(dir.path()), mine.stamp().unwrap()), (entries, locked));
    assert!(mine.stamp().unwrap().epoch > epoch, "the space has a new key");
    mine.drive().unwrap().put("during.txt", b"2").unwrap();
    for refused in [denied(theirs.drive().map(|_| ())), denied(phone.invite_device()), denied(phone.space_names())] {
        assert!(refused.contains("locked down"), "{refused}");
    }
    assert!(!phone.info().unwrap().active);
    denied(phone.forget_device());
    denied(Computer::new(dir.path(), "late").join(&open_code));

    // The wrong code, then no code, then the right one, on the device that is locked out.
    denied(phone.lockdown_cancel(&Service::new_recovery_code().unwrap()));
    assert!(matches!(phone.lockdown_cancel("nonsense"), Err(DriveError::InvalidConfig(_))));
    phone.lockdown_cancel(&recovery).unwrap();
    assert!(!laptop.info().unwrap().locked_down);
    assert_eq!(theirs.drive().unwrap().get("during.txt").unwrap(), b"2");
    assert_eq!(theirs.drive().unwrap().get("before.txt").unwrap(), b"1");
    phone.lockdown_cancel(&recovery).unwrap();
    // The account goes on with both devices.
    theirs.drive().unwrap().put("after.txt", b"3").unwrap();
    assert_eq!(mine.drive().unwrap().get("after.txt").unwrap(), b"3");
}

/// A member cannot delete the own keys. After the removal it can, and joins again with a new code.
#[test]
fn a_device_that_was_taken_out_forgets_its_keys() {
    let dir = folder();
    let owner = Computer::new(dir.path(), "owner").connect().unwrap();
    let annas = Computer::new(dir.path(), "anna");
    let anna = annas.join(&owner.invite_member("anna").unwrap()).unwrap();
    denied(anna.forget_device());
    owner.remove_member("anna", true).unwrap();
    anna.forget_device().unwrap();
    anna.forget_device().unwrap();
    assert!(matches!(Service::open(annas.host()), Err(DriveError::Locked { .. })), "no key is left");
    let again = annas.join(&owner.invite_member("anna").unwrap()).unwrap();
    assert!(again.info().unwrap().active);
}

fn people_entries(root: &Path) -> usize {
    std::fs::read_dir(root.join("people")).unwrap().filter(|e| e.as_ref().unwrap().path().is_file()).count()
}

#[test]
fn a_recovery_code_is_replaced_only_with_the_old_one_and_the_old_one_opens_nothing_new() {
    let dir = folder();
    let owner = Computer::new(dir.path(), "owner").connect().unwrap();
    let space = owner.space("notes", true).unwrap();
    space.drive().unwrap().put("a.txt", b"1").unwrap();
    let (first, second) = (Service::new_recovery_code().unwrap(), Service::new_recovery_code().unwrap());
    // A code that was shown and never confirmed is none: nothing is locked behind it.
    denied(owner.lockdown());
    assert!(matches!(owner.set_recovery_code("no code", None), Err(DriveError::InvalidConfig(_))));
    owner.set_recovery_code(&first, None).unwrap();
    owner.set_recovery_code(&first, None).unwrap();
    assert!(matches!(owner.set_recovery_code(&second, None), Err(DriveError::Conflict { .. })));
    denied(owner.set_recovery_code(&second, Some(&second)));
    assert_eq!(space.stamp().unwrap().epoch, 1, "the first code changes no key");

    owner.set_recovery_code(&second, Some(&first)).unwrap();
    assert_eq!(space.stamp().unwrap().epoch, 2);
    let old = crate::service::recovery_keys(&first).unwrap();
    let new = crate::service::recovery_keys(&second).unwrap();
    let boxes: Vec<_> = azul_storage::ops::list_all(space.bucket.as_ref(), "k/").unwrap();
    let mine: Vec<_> = boxes.iter().filter(|o| o.key.ends_with("recovery.box")).collect();
    assert_eq!(mine.len(), 1);
    let sealed = space.bucket.get(&mine[0].key).unwrap();
    let ctx = format!("space/{}/epoch/2/for/recovery", crate::util::hex(space.id.as_bytes()));
    assert!(old.open("x", ctx.as_bytes(), &sealed).is_err());
    assert!(new.open("x", ctx.as_bytes(), &sealed).is_ok());

    owner.lockdown().unwrap();
    denied(owner.lockdown_cancel(&first));
    owner.lockdown_cancel(&second).unwrap();
    assert_eq!(space.drive().unwrap().get("a.txt").unwrap(), b"1");
}

#[test]
fn what_a_service_loses_is_put_back_and_another_account_is_refused() {
    let dir = folder();
    let laptop = Computer::new(dir.path(), "laptop");
    let owner = laptop.connect().unwrap();
    owner.space("notes", true).unwrap();
    owner.invite_member("anna").unwrap();
    drop(owner);
    let entry = |number| dir.path().join(format!("people/{number:012}.json"));
    // One entry says that the account needs programs of this version.
    let count = people_entries(dir.path());
    assert_eq!(count, 4);
    // Any entry goes missing, or is changed, also the first one: this device puts back what it has read.
    for number in 0..count {
        let kept = std::fs::read(entry(number)).unwrap();
        std::fs::remove_file(entry(number)).unwrap();
        assert_eq!(laptop.connect().unwrap().members().unwrap().len(), 2, "{number}");
        assert_eq!(std::fs::read(entry(number)).unwrap(), kept, "{number}");
        let mut changed = kept.clone();
        let at = changed.len() / 2;
        changed[at] = if changed[at] == b'A' { b'B' } else { b'A' };
        std::fs::write(entry(number), changed).unwrap();
        assert_eq!(laptop.connect().unwrap().members().unwrap().len(), 2, "{number}");
        assert_eq!(std::fs::read(entry(number)).unwrap(), kept, "{number}");
    }
    // The whole account goes missing: no new one is made in its place.
    std::fs::rename(dir.path().join("people"), dir.path().join("gone")).unwrap();
    assert!(matches!(laptop.connect(), Err(DriveError::Corrupt { .. })));
    assert!(!dir.path().join("people").exists());
    // Somebody who does not know the account makes none either while the space of it lies there: the list of the members can still arrive.
    let stranger = Computer::new(dir.path(), "stranger");
    assert!(matches!(stranger.connect(), Err(DriveError::NotArrived { .. })));
    assert!(!dir.path().join("people").exists());
    // Another account lies there.
    std::fs::rename(dir.path().join("s"), dir.path().join("gone/s")).unwrap();
    stranger.connect().unwrap();
    assert!(matches!(laptop.connect(), Err(DriveError::Corrupt { .. })));
}

#[test]
fn the_keyring_entry_fits_the_smallest_keyring_and_no_secret_is_in_a_file() {
    let dir = folder();
    let laptop = Computer::new(dir.path(), "laptop");
    let owner = laptop.connect().unwrap();
    for n in 0..20 {
        owner.space(&format!("space {n}"), true).unwrap();
    }
    let entry = laptop.keyring.get(&crate::service::entry_of(&laptop.host().service)).unwrap().unwrap();
    assert!(entry.len() <= 2_560, "Windows keeps no more: {} bytes", entry.len());
    let stored: serde_json::Value = serde_json::from_str(&entry).unwrap();
    for secret in [&stored["names"], &stored["keys"]["sign"], &stored["keys"]["kem"]] {
        let secret = secret.as_str().unwrap();
        assert!(secret.len() >= 40);
        assert!(!anywhere(laptop.state.path(), secret.as_bytes()) && !anywhere(dir.path(), secret.as_bytes()));
    }
}

/// A folder that stops taking writes.
struct Stops {
    below: ServiceFolder,
}

impl Drive for Stops {
    fn list(&self, request: &ListRequest) -> Result<azul_storage::ListPage> {
        self.below.list(request)
    }
    fn get(&self, key: &str) -> Result<Vec<u8>> {
        self.below.get(key)
    }
    fn get_range(&self, key: &str, range: azul_storage::ByteRange) -> Result<Vec<u8>> {
        self.below.get_range(key, range)
    }
    fn put(&self, _key: &str, _bytes: &[u8]) -> Result<()> {
        Err(DriveError::Transport("stopped".into()))
    }
    fn delete(&self, _key: &str) -> Result<()> {
        Err(DriveError::Transport("stopped".into()))
    }
    fn head(&self, key: &str) -> Result<azul_storage::ObjectInfo> {
        self.below.head(key)
    }
    fn put_if(&self, _key: &str, _bytes: &[u8], _if: &azul_storage::Precondition) -> Result<Option<String>> {
        Err(DriveError::Transport("stopped".into()))
    }
    fn conditional_writes(&self) -> bool {
        true
    }
}

#[test]
fn a_first_connection_or_a_join_that_stopped_is_tried_again() {
    let dir = folder();
    let laptop = Computer::new(dir.path(), "laptop");
    let stopped = |pc: &Computer| Host { drive: Arc::new(Stops { below: ServiceFolder::new(dir.path()) }), ..pc.host() };
    assert!(Service::connect(stopped(&laptop), "laptop").is_err());
    let owner = laptop.connect().unwrap();
    let phone = Computer::new(dir.path(), "phone");
    let code = owner.invite_device().unwrap();
    assert!(Service::join(stopped(&phone), &code).is_err());
    assert_eq!(phone.join(&code).unwrap().info().unwrap().member, "laptop", "the code was not used up");

    // The account was made and the answer was lost: the keyring holds keys without an account.
    let other = folder();
    let pc = Computer::new(other.path(), "pc");
    let made = pc.connect().unwrap().info().unwrap();
    let name = crate::service::entry_of(&pc.host().service);
    let entry = pc.keyring.get(&name).unwrap().unwrap();
    pc.keyring.set(&name, &entry.replace(&made.account, "")).unwrap();
    assert_eq!(pc.connect().unwrap().info().unwrap().device, made.device);
}
