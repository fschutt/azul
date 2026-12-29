use std::collections::BTreeMap;

use super::*;
#[cfg(unix)]
use crate::own_box_access::tests::Keeps;
use crate::{own_box_access::tests::Table, own_box_program::Signature, scratch::Scratch};

/// A folder that stands for `/` of a machine, with the access lists of its files.
struct Bed {
    root: Scratch,
    lists: Table,
}

impl std::ops::Deref for Bed {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.root
    }
}

/// A machine on which every folder of the system belongs to root.
fn of_root(path: &Path) -> io::Result<Stood> {
    Ok(Stood { entry: if path == Path::new(PROGRAM) { Entry::File } else { Entry::Folder }, owner: 0, mode: 0o755 })
}

/// A program for this processor that says `version` of itself.
fn azci(version: &str) -> Vec<u8> {
    let mut bytes = b"\x7fELF\x02\x01".to_vec();
    bytes.resize(20, 0);
    bytes[18] = if cfg!(target_arch = "x86_64") { 0x3e } else { 0xb7 };
    bytes.extend_from_slice(version.as_bytes());
    bytes
}

fn home(root: &Path, user: &str) -> PathBuf {
    root.join("home").join(user).join("azci")
}

/// A folder that stands for `/` of an Ubuntu where a program needs a profile to make namespaces and users may give out no processors. Ada and Bob have the
/// azci of one release.
fn ubuntu(name: &str) -> Bed {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("azci-box-setup-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let root = Scratch::new(root);
    for uid in [1000, 1001] {
        put(&root.join(format!("sys/fs/cgroup/user.slice/user-{uid}.slice/user@{uid}.service/cgroup.controllers")), "memory pids\n").unwrap();
    }
    put(&root.join("proc/sys/kernel/apparmor_restrict_unprivileged_userns"), "1\n").unwrap();
    put(&root.join("etc/apparmor.d/1password"), "profile 1password {}\n").unwrap();
    for folder in ["etc/systemd/system", "var/lib/systemd/linger", "usr/lib", "home/ada", "home/bob"] {
        fs::create_dir_all(root.join(folder)).unwrap();
    }
    for user in ["ada", "bob"] {
        fs::write(home(&root, user), azci("1.0.0")).unwrap();
    }
    Bed { root, lists: Table::default() }
}

fn account(name: &str, uid: u32) -> Account {
    Account::new(name, uid).unwrap()
}

/// Which of the two accounts can start the copy.
fn who(root: &Bed) -> Vec<&'static str> {
    let access = own_box_access::of(&root.join(COPY), &root.lists).unwrap();
    [("ada", 1000), ("bob", 1001)].into_iter().filter(|(_, uid)| access.lets(*uid, &[*uid])).map(|(name, _)| name).collect()
}

/// Every file below a folder with its text, and every folder.
fn tree(folder: &Path) -> BTreeMap<PathBuf, Option<String>> {
    let mut all = BTreeMap::new();
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            all.extend(tree(&path));
            all.insert(path, None);
        } else {
            all.insert(path.clone(), Some(String::from_utf8_lossy(&fs::read(&path).unwrap()).into_owned()));
        }
    }
    all
}

fn make() -> Way {
    Way::Make { whom: Whom::WhoAsks, program: Which::This, open: Open::ToTheNamed, unsigned: Unsigned::Refused }
}

fn back() -> Way {
    Way::TakeBack { whom: Whom::WhoAsks }
}

/// Goes one way for `user` on a machine where the release key signed every version without the word `own` in it: what it came to, the first two words of the commands, and what it said. `loginctl` does its work, and the command that
/// begins with `broken` fails.
fn goes(root: &Bed, user: &str, uid: u32, way: Way, broken: &str) -> (Result<Vec<(Change, Taken)>, String>, Vec<String>, String) {
    let (mut commands, mut said) = (Vec::new(), String::new());
    let mut run = |words: &[String]| {
        let words: Vec<&str> = words.iter().map(String::as_str).collect();
        commands.push(words[..2].join(" "));
        if !broken.is_empty() && words[0] == broken {
            return Err(format!("{broken}: it broke"));
        }
        match words[..] {
            ["loginctl", "enable-linger", name] => fs::write(root.join("var/lib/systemd/linger").join(name), "").unwrap(),
            ["loginctl", "disable-linger", name] => fs::remove_file(root.join("var/lib/systemd/linger").join(name)).unwrap(),
            _ => {}
        }
        Ok(())
    };
    let mut say = |line: &str| said.push_str(&format!("{line}\n"));
    let end = with(root, user, uid, &of_root, way, &mut run, &mut say);
    (end, commands, said)
}

/// The same with a machine whose folders belong to somebody.
fn with(root: &Bed, user: &str, uid: u32, look: &dyn Fn(&Path) -> io::Result<Stood>, way: Way, run: &mut dyn FnMut(&[String]) -> Result<(), String>, say: &mut dyn FnMut(&str)) -> Result<Vec<(Change, Taken)>, String> {
    let says = |program: &Path| String::from_utf8_lossy(&fs::read(program).unwrap()[20..]).into_owned();
    let version = |program: &Path| -> Result<String, String> { Ok(says(program)) };
    let signature = |_: &Path, program: &crate::update::Program| if says(&program.file).contains("own") { Signature::NotShown("no release has it".to_string()) } else { Signature::Good };
    let accounts = [account(user, uid)];
    let mut machine = Machine { root, user, uid, look, lists: &root.lists, patience: Duration::ZERO, run, say };
    match way {
        Way::Make { whom: _, program: _, open, unsigned } => {
            let path = home(root, user);
            let original = Original { file: fs::File::open(&path).unwrap(), path };
            machine.make_for(&accounts, &Taking { original, unsigned, open, ask: Questions { signature: &signature, version: &version } }).map(|()| Vec::new())
        }
        Way::TakeBack { whom: _ } => machine.take_back(),
    }
}

fn made(root: &Bed, user: &str, uid: u32) {
    let (end, _, said) = goes(root, user, uid, make(), "");
    assert_eq!(end, Ok(Vec::new()), "{said}");
}

fn taken(root: &Bed, user: &str, uid: u32) -> Vec<Taken> {
    goes(root, user, uid, back(), "").0.unwrap().into_iter().map(|(_, taken)| taken).collect()
}

const DROP_IN: &str = "etc/systemd/system/user@.service.d/azci.conf";
const LINGER: &str = "var/lib/systemd/linger/ada";
const PROFILE_FILE: &str = "etc/apparmor.d/azci-box";
const OLD_PROFILE: &str = "etc/apparmor.d/azci-box-1000";
const COPY: &str = "usr/lib/azci/azci";

#[test]
fn the_way_back_leaves_the_machine_as_it_was() {
    let root = ubuntu("both-ways");
    let before = tree(&root);
    let (end, commands, said) = goes(&root, "ada", 1000, make(), "");
    assert_eq!((end, commands), (Ok(Vec::new()), ["apparmor_parser --replace", "loginctl enable-linger", "systemctl daemon-reload"].map(str::to_string).to_vec()));
    // the version, the sha384 and the signature stand before everything else
    let sha384 = own_box_program::digest(&home(&root, "ada")).unwrap().unwrap();
    assert!(said.lines().next().is_some_and(|line| line.ends_with(&format!("azci: azci 1.0.0, sha384 {sha384}, signed by the release key"))), "{said}");
    // and who can start the copy after the copy
    assert!(said.contains("azci/azci: ada can start it, and no account can that you did not name\n"), "{said}");
    assert_eq!(said.lines().count(), 2 + CHANGES.len(), "{said}");
    assert!([DROP_IN, LINGER, PROFILE_FILE, COPY].iter().all(|file| root.join(file).is_file()));
    assert_eq!(fs::read(root.join(COPY)).unwrap(), azci("1.0.0"));
    // a second time changes nothing, and the note still says that azci made it
    let after = tree(&root);
    made(&root, "ada", 1000);
    assert_eq!(tree(&root), after);
    let (end, commands, said) = goes(&root, "ada", 1000, back(), "");
    let all = [Change::Processors, Change::Lingering, Change::Namespaces, Change::Program].map(|change| (change, Taken::Back)).to_vec();
    assert_eq!(exit_of(&all), 0);
    assert_eq!((end, commands), (Ok(all), ["systemctl daemon-reload", "loginctl disable-linger", "apparmor_parser --remove"].map(str::to_string).to_vec()));
    assert_eq!(said.lines().count(), CHANGES.len(), "{said}");
    assert_eq!(tree(&root), before);
    // there is nothing left to take
    assert_eq!(taken(&root, "ada", 1000), [Taken::NeverMade, Taken::NeverMade, Taken::NeverMade, Taken::NeverMade]);
    assert_eq!(tree(&root), before);
}

/// A profile gives its right to whatever lies at the path. Where somebody else than root can put a program there, nothing is copied and nothing is changed.
#[test]
fn a_program_that_somebody_else_than_root_can_write_or_swap_gets_no_profile() {
    let root = ubuntu("whose-program");
    fs::create_dir(root.join("usr/lib/azci")).unwrap();
    let before = tree(&root);
    let make = |look: &dyn Fn(&Path) -> io::Result<Stood>| {
        let mut run = |words: &[String]| -> Result<(), String> { panic!("{words:?} ran") };
        with(&root, "ada", 1000, look, make(), &mut run, &mut |_| {}).unwrap_err()
    };
    let but = |at: &'static str, stood: Stood| move |path: &Path| if path == Path::new(at) { Ok(stood) } else { of_root(path) };
    let (file, folder) = (Stood { entry: Entry::File, owner: 0, mode: 0o755 }, Stood { entry: Entry::Folder, owner: 0, mode: 0o755 });
    // the folder of the copy, and one further up: each alone is enough
    for (at, stood, says) in [
        ("/usr/lib/azci", Stood { mode: 0o777, ..folder }, "0777"),
        ("/usr/lib/azci", Stood { mode: 0o1777, ..folder }, "1777"),
        ("/usr/lib/azci", Stood { entry: Entry::Other, ..folder }, "is no folder"),
        ("/usr/lib", Stood { mode: 0o775, ..folder }, "0775"),
        ("/usr", Stood { owner: 1001, ..folder }, "belongs to the user 1001"),
    ] {
        let why = make(&but(at, stood));
        assert!(why.contains(&format!("{at} ")) && why.contains(says), "{at}: {why}");
        assert_eq!(tree(&root), before, "{at}");
    }
    let why = make(&|_| Err(io::Error::from(io::ErrorKind::PermissionDenied)));
    assert!(why.contains("cannot be read"), "{why}");
    assert_eq!(tree(&root), before);
    // the copy itself, looked at once more before it gets the right
    for (stood, says) in [(Stood { owner: 1000, ..file }, "belongs to the user 1000"), (Stood { mode: 0o775, ..file }, "0775"), (Stood { entry: Entry::Other, ..file }, "is no file")] {
        let why = make(&but(PROGRAM, stood));
        assert!(why.contains(says) && !root.join(PROFILE_FILE).exists(), "{why}");
    }
}

/// Each program that can start the copy can make namespaces through it, whoever wrote that program. So the copy is for the accounts that the administrator
/// named, and a newer one in its place is for the same ones.
#[test]
fn only_the_accounts_that_were_named_can_start_the_copy_and_an_update_keeps_them() {
    let root = ubuntu("who");
    made(&root, "ada", 1000);
    assert_eq!(who(&root), ["ada"]);
    #[cfg(unix)]
    assert_eq!(stood(&root.join(COPY)).unwrap().mode, 0o750);
    // the administrator names Bob too, with the same program, and then brings a newer one for Bob alone
    made(&root, "bob", 1001);
    assert_eq!(who(&root), ["ada", "bob"]);
    fs::write(home(&root, "bob"), azci("1.1.0")).unwrap();
    made(&root, "bob", 1001);
    assert_eq!((fs::read(root.join(COPY)).unwrap(), who(&root)), (azci("1.1.0"), vec!["ada", "bob"]));
    // what is taken back is taken from that account, and the copy stays for the other one
    assert_eq!(taken(&root, "ada", 1000)[3], Taken::NeededBy("bob".to_string()));
    assert_eq!(who(&root), ["bob"]);
    // a line that the administrator wrote by hand stays too
    let group = Access::Named(Named { users: [(1001, May::Start), (1002, May::Nothing)].into(), groups: [(27, May::Start)].into() });
    own_box_access::give(&root.join(COPY), &group, &root.lists).unwrap();
    fs::write(home(&root, "bob"), azci("1.2.0")).unwrap();
    made(&root, "bob", 1001);
    assert_eq!(own_box_access::of(&root.join(COPY), &root.lists), Ok(group.clone()));
    // the line that shuts Eve out is no right of hers to take back: she is in the group that can start the copy
    taken(&root, "eve", 1002);
    assert_eq!(own_box_access::of(&root.join(COPY), &root.lists), Ok(group));
}

#[cfg(unix)]
#[test]
fn the_copy_is_open_to_everybody_only_for_as_long_as_the_administrator_says_so() {
    let everyone = || Way::Make { whom: Whom::WhoAsks, program: Which::This, open: Open::ToEveryone, unsigned: Unsigned::Refused };
    let root = ubuntu("everyone");
    made(&root, "ada", 1000);
    let (end, _, said) = goes(&root, "bob", 1001, everyone(), "");
    assert!(end.is_ok() && said.contains("every account of this machine can start it"), "{said}");
    assert_eq!((who(&root), stood(&root.join(COPY)).unwrap().mode), (vec!["ada", "bob"], 0o755));
    // the next time without the word: it is for those again for whom azci made the machine ready
    let (end, _, said) = goes(&root, "bob", 1001, make(), "");
    assert!(end.is_ok() && said.contains("From now on only these can: ada, bob"), "{said}");
    assert_eq!((who(&root), stood(&root.join(COPY)).unwrap().mode), (vec!["ada", "bob"], 0o750));
}

/// Nothing is changed on such a machine, and the copy is not opened to everybody without a word.
#[cfg(unix)]
#[test]
fn a_file_system_without_access_lists_is_said_and_only_everyone_opens_the_copy() {
    let mut root = ubuntu("no-lists");
    root.lists = Table::that(Keeps::None);
    let before = tree(&root);
    let (end, commands, _) = goes(&root, "ada", 1000, make(), "");
    let why = end.unwrap_err();
    assert!(why.contains("no access lists") && why.contains("--everyone"), "{why}");
    assert_eq!((tree(&root), commands), (before, Vec::new()));
    let everyone = Way::Make { whom: Whom::WhoAsks, program: Which::This, open: Open::ToEveryone, unsigned: Unsigned::Refused };
    assert_eq!(goes(&root, "ada", 1000, everyone, "").0, Ok(Vec::new()));
    assert_eq!(stood(&root.join(COPY)).unwrap().mode, 0o755);
}

#[test]
fn several_accounts_are_named_in_one_line_and_the_program_is_looked_at_once() {
    let root = ubuntu("several");
    let accounts = [account("ada", 1000), account("bob", 1001)];
    let asked = std::cell::Cell::new(0);
    let signature = |_: &Path, _: &crate::update::Program| {
        asked.set(asked.get() + 1);
        Signature::Good
    };
    let (path, mut said) = (home(&root, "ada"), String::new());
    let original = Original { file: fs::File::open(&path).unwrap(), path };
    let (mut run, mut say) = (|_: &[String]| -> Result<(), String> { Ok(()) }, |line: &str| said.push_str(&format!("{line}\n")));
    let mut machine = Machine { root: &root, user: "ada", uid: 1000, look: &of_root, lists: &root.lists, patience: Duration::ZERO, run: &mut run, say: &mut say };
    let ask = Questions { signature: &signature, version: &|_| Ok("1.0.0".to_string()) };
    machine.make_for(&accounts, &Taking { original, unsigned: Unsigned::Refused, open: Open::ToTheNamed, ask }).unwrap();
    assert_eq!((who(&root), asked.get()), (vec!["ada", "bob"], 1));
    assert!(["1000", "1001"].iter().all(|uid| root.join("var/lib/azci-native-box").join(uid).is_file()), "{said}");
}

/// What an account sees that types `azci native box` without sudo.
#[test]
fn an_account_sees_who_can_start_the_copy_and_what_the_administrator_types_for_it() {
    let name_of = |uid: u32| (uid == 1000).then(|| "ada".to_string());
    let access = Access::Named(Named { users: [(1000, May::Start), (1003, May::Start), (1004, May::Nothing)].into(), groups: [(27, May::Start)].into() });
    let sudo = "sudo /usr/lib/azci/azci native box --for bob";
    let said = who_may(Some(&access), true, &name_of, sudo);
    assert_eq!(said, "/usr/lib/azci/azci makes the boxes of native jobs here. Who can start it: root, ada, the account 1003, the members of the group 27");
    assert_eq!(who_may(Some(&access), false, &name_of, sudo), format!("{said}\nThis account cannot. The administrator of the machine changes that: {sudo}"));
    assert!(who_may(Some(&Access::Everyone), true, &name_of, sudo).ends_with("every account of this machine can start it"));
    assert!(who_may(None, false, &name_of, sudo).ends_with(sudo));
}

/// Where the system asks for no profile, azci makes its boxes itself: there is no copy, and nobody is asked for a signature.
#[test]
fn a_machine_that_asks_for_no_profile_gets_no_copy() {
    let root = ubuntu("no-profile");
    fs::write(root.join("proc/sys/kernel/apparmor_restrict_unprivileged_userns"), "0\n").unwrap();
    fs::write(home(&root, "ada"), azci("1.0.0-own")).unwrap();
    let (end, commands, said) = goes(&root, "ada", 1000, make(), "");
    assert_eq!((end, commands), (Ok(Vec::new()), ["loginctl enable-linger", "systemctl daemon-reload"].map(str::to_string).to_vec()));
    assert!(!said.contains("namespaces") && !root.join(PROFILE_FILE).exists() && !root.join("usr/lib/azci").exists(), "{said}");
}

#[test]
fn a_program_that_no_release_names_is_taken_only_when_the_administrator_says_so() {
    let root = ubuntu("unsigned");
    fs::write(home(&root, "ada"), azci("1.0.0-own")).unwrap();
    let before = tree(&root);
    let (end, commands, _) = goes(&root, "ada", 1000, make(), "");
    let why = end.unwrap_err();
    let sha384 = own_box_program::digest(&home(&root, "ada")).unwrap().unwrap();
    assert!(why.contains(&sha384) && why.contains("no release has it") && why.contains("--unsigned"), "{why}");
    assert_eq!((tree(&root), commands), (before, Vec::new()), "nothing was changed");
    let (end, _, said) = goes(&root, "ada", 1000, Way::Make { whom: Whom::WhoAsks, program: Which::This, open: Open::ToTheNamed, unsigned: Unsigned::Taken }, "");
    assert_eq!(end, Ok(Vec::new()));
    assert!(said.lines().next().is_some_and(|line| line.contains("azci 1.0.0-own") && line.contains("NOT signed") && line.contains("no release has it")), "{said}");
    // the same program again: root took it already
    made(&root, "ada", 1000);
    // and another one of the same kind is a new question
    fs::write(home(&root, "ada"), azci("1.0.1-own")).unwrap();
    assert!(goes(&root, "ada", 1000, make(), "").0.is_err());
    assert_eq!(fs::read(root.join(COPY)).unwrap(), azci("1.0.0-own"));
}

#[test]
fn a_newer_program_takes_the_place_of_the_copy_and_goes_with_the_last_user() {
    let root = ubuntu("newer");
    let before = tree(&root);
    made(&root, "ada", 1000);
    fs::write(home(&root, "bob"), azci("1.1.0")).unwrap();
    made(&root, "bob", 1001);
    assert_eq!(fs::read(root.join(COPY)).unwrap(), azci("1.1.0"));
    let needed = || Taken::NeededBy("bob".to_string());
    assert_eq!(taken(&root, "ada", 1000), [needed(), Taken::Back, needed(), needed()]);
    assert_eq!(fs::read(root.join(COPY)).unwrap(), azci("1.1.0"));
    assert_eq!(taken(&root, "bob", 1001), [Taken::Back, Taken::Back, Taken::Back, Taken::Back]);
    fs::write(home(&root, "bob"), azci("1.0.0")).unwrap();
    assert_eq!(tree(&root), before);
    // a program that azci did not put there stays
    put(&root.join(COPY), "of somebody else").unwrap();
    assert!(goes(&root, "ada", 1000, make(), "").0.unwrap_err().contains("holds what azci did not write"));
    assert_eq!(fs::read(root.join(COPY)).unwrap(), b"of somebody else");
}

/// azci 0.2 gave the right to the azci in the home folder of the user, where every program of the user can put another one.
#[test]
fn the_profile_for_a_program_in_the_home_of_a_user_goes() {
    let old = "profile azci-box-1000 /home/ada/.local/bin/azci flags=(unconfined) {\n  userns,\n}\n";
    for way in [make(), back()] {
        let root = ubuntu("old-profile");
        put(&root.join(OLD_PROFILE), old).unwrap();
        put(&root.join("var/lib/azci-native-box/1000"), &Note { user: "ada".to_string(), changes: vec![(Change::Namespaces, Noted::Made(old.to_string()))] }.text()).unwrap();
        let (end, commands, said) = goes(&root, "ada", 1000, way.clone(), "");
        assert!(end.is_ok() && commands[0] == "apparmor_parser --remove" && said.contains("azci-box-1000 goes"), "{commands:?} {said}");
        assert!(!root.join(OLD_PROFILE).exists());
        assert_eq!(root.join(PROFILE_FILE).exists(), way != back());
    }
    // one that azci did not note is only named
    let root = ubuntu("old-profile-unknown");
    put(&root.join(OLD_PROFILE), old).unwrap();
    let (end, _, said) = goes(&root, "ada", 1000, make(), "");
    assert!(end.is_ok() && said.contains("azci-box-1000 stays") && root.join(OLD_PROFILE).is_file(), "{said}");
    // Bob runs the command, and the profile of Ada is hers: he hears of it
    let root = ubuntu("old-profile-other");
    put(&root.join(OLD_PROFILE), old).unwrap();
    let (end, _, said) = goes(&root, "bob", 1001, make(), "");
    assert!(end.is_ok() && said.contains("azci-box-1000 is still there") && !said.contains("1password") && root.join(OLD_PROFILE).is_file(), "{said}");
}

#[test]
fn what_was_there_before_stays() {
    let root = ubuntu("before");
    fs::write(root.join(LINGER), "").unwrap();
    let before = tree(&root);
    made(&root, "ada", 1000);
    assert_eq!(taken(&root, "ada", 1000), [Taken::Back, Taken::WasBefore, Taken::Back, Taken::Back]);
    assert_eq!(tree(&root), before);
}

#[test]
fn what_somebody_changed_or_took_away_since_is_left_alone() {
    let root = ubuntu("since");
    made(&root, "ada", 1000);
    fs::write(root.join(DROP_IN), "[Service]\nDelegate=yes\n").unwrap();
    fs::remove_file(root.join(LINGER)).unwrap();
    let (end, commands, said) = goes(&root, "ada", 1000, back(), "");
    let all = end.unwrap();
    assert_eq!(all, [(Change::Processors, Taken::ChangedSince), (Change::Lingering, Taken::Gone), (Change::Namespaces, Taken::Back), (Change::Program, Taken::Back)]);
    assert_eq!((exit_of(&all), commands), (crate::end::LEFT_OUT_EXIT, vec!["apparmor_parser --remove".to_string()]));
    assert!(said.contains("stays: somebody changed it since azci wrote it"), "{said}");
    assert_eq!(fs::read_to_string(root.join(DROP_IN)).unwrap(), "[Service]\nDelegate=yes\n");
    // the installer does not write over it either
    let (end, _, _) = goes(&root, "ada", 1000, make(), "");
    assert!(end.unwrap_err().contains("holds what azci did not write"));
    assert_eq!(fs::read_to_string(root.join(DROP_IN)).unwrap(), "[Service]\nDelegate=yes\n");
}

#[test]
fn a_file_without_a_note_stays_and_the_exit_says_so() {
    let root = ubuntu("no-note");
    put(&root.join(PROFILE_FILE), "profile azci-box {}\n").unwrap();
    let all = goes(&root, "ada", 1000, back(), "").0.unwrap();
    assert_eq!((all[2].clone(), exit_of(&all)), ((Change::Namespaces, Taken::NotNoted), crate::end::LEFT_OUT_EXIT));
    assert!(root.join(PROFILE_FILE).is_file() && !root.join("var/lib/azci-native-box").exists());
}

#[test]
fn what_two_users_need_goes_with_the_last_one() {
    let root = ubuntu("two-users");
    let before = tree(&root);
    made(&root, "ada", 1000);
    made(&root, "bob", 1001);
    let needed = || Taken::NeededBy("bob".to_string());
    assert_eq!(taken(&root, "ada", 1000), [needed(), Taken::Back, needed(), needed()]);
    assert!([DROP_IN, PROFILE_FILE, COPY].iter().all(|file| root.join(file).is_file()));
    assert_eq!(taken(&root, "bob", 1001), [Taken::Back, Taken::Back, Taken::Back, Taken::Back]);
    assert_eq!(tree(&root), before);
}

#[test]
fn a_line_that_broke_off_can_be_taken_back() {
    for (broken, back) in [
        ("apparmor_parser", [Taken::NeverMade, Taken::NeverMade, Taken::Back, Taken::Back]),
        ("loginctl", [Taken::NeverMade, Taken::Gone, Taken::Back, Taken::Back]),
        ("systemctl", [Taken::Back, Taken::Back, Taken::Back, Taken::Back]),
    ] {
        let root = ubuntu(broken);
        let before = tree(&root);
        assert_eq!(goes(&root, "ada", 1000, make(), broken).0, Err(format!("{broken}: it broke")));
        assert_eq!(taken(&root, "ada", 1000), back, "{broken}");
        assert_eq!(tree(&root), before, "{broken}");
    }
}

#[test]
fn a_profile_that_apparmor_does_not_hold_is_not_taken_out_of_it() {
    let root = ubuntu("not-loaded");
    made(&root, "ada", 1000);
    put(&root.join("sys/kernel/security/apparmor/profiles"), "azci-box-10001 (unconfined)\n1password (unconfined)\n").unwrap();
    let (_, commands, _) = goes(&root, "ada", 1000, back(), "");
    assert_eq!(commands, ["systemctl daemon-reload", "loginctl disable-linger"]);
    assert!(!root.join(PROFILE_FILE).exists());
}

#[test]
fn a_note_that_nobody_can_read_stops_both_ways() {
    let root = ubuntu("bad-note");
    for text in ["", "{}", r#"{"user": "ada", "changes": {"kernel": null}}"#, r#"{"user": "ada", "changes": {"lingering": true}}"#] {
        put(&root.join("var/lib/azci-native-box/1000"), text).unwrap();
        let before = tree(&root);
        for way in [make(), back()] {
            let (end, commands, _) = goes(&root, "ada", 1000, way, "");
            assert!(end.unwrap_err().contains("cannot be read") && commands.is_empty(), "{text}");
        }
        assert_eq!(tree(&root), before, "{text}");
    }
}

#[test]
fn a_note_reads_back_as_it_was_written() {
    let of = |changes: Vec<(Change, Noted)>| Note { user: "ada".to_string(), changes };
    let all = || [(Change::Program, Noted::Made("ab".repeat(48))), (Change::Namespaces, Noted::Made(profile())), (Change::Lingering, Noted::Before)];
    assert_eq!(Note::read(&of(all().into()).text()), Some(of(all().into())));
    // it does not matter in which order they came
    let [program, namespaces, lingering] = all();
    assert_eq!(Note::read(&of(vec![lingering, program, namespaces]).text()), Some(of(all().into())));
}

#[test]
fn the_profile_names_one_program_and_lets_it_make_namespaces() {
    let text = profile();
    assert!(text.contains("\nprofile azci-box /usr/lib/azci/azci flags=(unconfined) {\n  userns,\n}\n"), "{text}");
    assert_eq!(text.matches("userns").count(), 1);
}

#[test]
fn only_these_words_ask_for_it() {
    let words = |text: &str| asked(&text.split(' ').map(str::to_string).collect::<Vec<_>>());
    let newer = Which::At(PathBuf::from("/home/ada/.local/bin/azci"));
    let these = |names: &[&str]| Whom::These(names.iter().map(|name| name.to_string()).collect());
    assert_eq!((words("native box"), words("native box --undo")), (Some(make()), Some(back())));
    assert_eq!(make().flags(), "", "without a word more an account sees who can start the copy");
    let all = Way::Make { whom: these(&["ada", "bob"]), program: newer, open: Open::ToEveryone, unsigned: Unsigned::Taken };
    for line in ["native box --from /home/ada/.local/bin/azci --for ada --for bob --everyone --unsigned", "native box --unsigned --for ada --everyone --from /home/ada/.local/bin/azci --for bob"] {
        let way = words(line).unwrap();
        assert_eq!(way, all);
        assert_eq!(format!("native box{}", way.flags()), "native box --from /home/ada/.local/bin/azci --for ada --for bob --everyone --unsigned");
    }
    assert_eq!(words("native box --for ada --undo"), Some(Way::TakeBack { whom: these(&["ada"]) }));
    for other in ["native box more", "native box --for", "native box --from", "native", "box native", "native box --undo now", "native --undo box", "native box --unsigned --unsigned", "native box --undo --unsigned", "native box --everyone --undo", "native box --undo --undo"] {
        assert_eq!(words(other), None, "{other}");
    }
}
