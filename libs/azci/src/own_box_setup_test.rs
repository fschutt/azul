use std::collections::BTreeMap;

use super::*;
use crate::scratch::Scratch;

const AZCI: &str = "/usr/local/bin/azci";

/// A machine on which `/usr/local/bin/azci` belongs to root, and `/home/ada` to a user.
fn as_installed(path: &Path) -> io::Result<Stood> {
    let entry = if path.ends_with("azci") { Entry::File } else { Entry::Folder };
    Ok(Stood { entry, owner: if path.starts_with("/home/ada") { 1000 } else { 0 }, mode: 0o755 })
}

/// A folder that stands for `/` of an Ubuntu where a program needs a profile to make namespaces and users may give out no processors.
fn ubuntu(name: &str) -> Scratch {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("azci-box-setup-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let root = Scratch::new(root);
    for uid in [1000, 1001] {
        put(&root.join(format!("sys/fs/cgroup/user.slice/user-{uid}.slice/user@{uid}.service/cgroup.controllers")), "memory pids\n").unwrap();
    }
    put(&root.join("proc/sys/kernel/apparmor_restrict_unprivileged_userns"), "1\n").unwrap();
    put(&root.join("etc/apparmor.d/1password"), "profile 1password {}\n").unwrap();
    for folder in ["etc/systemd/system", "var/lib/systemd/linger"] {
        fs::create_dir_all(root.join(folder)).unwrap();
    }
    root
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
            all.insert(path.clone(), Some(fs::read_to_string(&path).unwrap()));
        }
    }
    all
}

/// Goes one way for `user`: what it came to, the first two words of the commands, and what it said. `loginctl` does its work, and the command that
/// begins with `broken` fails.
fn goes(root: &Path, user: &str, uid: u32, way: Way, broken: &str) -> (Result<Vec<(Change, Taken)>, String>, Vec<String>, String) {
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
    let mut machine = Machine { root, user, uid, program: AZCI, look: &as_installed, patience: Duration::ZERO, run: &mut run, say: &mut say };
    let end = match way {
        Way::Make => machine.make().map(|()| Vec::new()),
        Way::TakeBack => machine.take_back(),
    };
    (end, commands, said)
}

fn made(root: &Path, user: &str, uid: u32) {
    let (end, _, said) = goes(root, user, uid, Way::Make, "");
    assert_eq!(end, Ok(Vec::new()), "{said}");
}

fn taken(root: &Path, user: &str, uid: u32) -> Vec<Taken> {
    goes(root, user, uid, Way::TakeBack, "").0.unwrap().into_iter().map(|(_, taken)| taken).collect()
}

const DROP_IN: &str = "etc/systemd/system/user@.service.d/azci.conf";
const LINGER: &str = "var/lib/systemd/linger/ada";
const PROFILE: &str = "etc/apparmor.d/azci-box-1000";

#[test]
fn the_way_back_leaves_the_machine_as_it_was() {
    let root = ubuntu("both-ways");
    let before = tree(&root);
    let (end, commands, said) = goes(&root, "ada", 1000, Way::Make, "");
    assert_eq!((end, commands), (Ok(Vec::new()), ["apparmor_parser --replace", "loginctl enable-linger", "systemctl daemon-reload"].map(str::to_string).to_vec()));
    assert_eq!(said.lines().count(), CHANGES.len(), "{said}");
    assert!([DROP_IN, LINGER, PROFILE].iter().all(|file| root.join(file).is_file()));
    // a second time changes nothing, and the note still says that azci made it
    let after = tree(&root);
    made(&root, "ada", 1000);
    assert_eq!(tree(&root), after);
    let (end, commands, said) = goes(&root, "ada", 1000, Way::TakeBack, "");
    let all = [Change::Processors, Change::Lingering, Change::Namespaces].map(|change| (change, Taken::Back)).to_vec();
    assert_eq!(exit_of(&all), 0);
    assert_eq!((end, commands), (Ok(all), ["systemctl daemon-reload", "loginctl disable-linger", "apparmor_parser --remove"].map(str::to_string).to_vec()));
    assert_eq!(said.lines().count(), CHANGES.len(), "{said}");
    assert_eq!(tree(&root), before);
    // there is nothing left to take
    assert_eq!(taken(&root, "ada", 1000), [Taken::NeverMade, Taken::NeverMade, Taken::NeverMade]);
    assert_eq!(tree(&root), before);
}

/// A profile gives its right to whatever lies at the path: a program that the user can write or swap gets none, and the machine stays as it is.
#[test]
fn a_program_that_somebody_else_than_root_can_write_or_swap_gets_no_profile() {
    let root = ubuntu("whose-program");
    let before = tree(&root);
    let make = |program: &str, look: &dyn Fn(&Path) -> io::Result<Stood>| {
        let mut run = |words: &[String]| -> Result<(), String> { panic!("{words:?} ran") };
        let mut say = |line: &str| assert!(line.is_empty(), "{line}");
        Machine { root: &root, user: "ada", uid: 1000, program, look, patience: Duration::ZERO, run: &mut run, say: &mut say }.make().unwrap_err()
    };
    let why = make("/home/ada/.local/bin/azci", &as_installed);
    assert!(why.starts_with("/home/ada/.local/bin/azci: ") && why.contains("belongs to the user 1000") && why.contains("/usr/local/bin"), "{why}");
    let but = |at: &'static str, stood: Stood| move |path: &Path| if path == Path::new(at) { Ok(stood) } else { as_installed(path) };
    let (file, folder) = (Stood { entry: Entry::File, owner: 0, mode: 0o755 }, Stood { entry: Entry::Folder, owner: 0, mode: 0o755 });
    // the file, its folder, one further up: each alone is enough
    for (at, stood, says) in [
        (AZCI, Stood { owner: 1000, ..file }, "belongs to the user 1000"),
        (AZCI, Stood { mode: 0o775, ..file }, "0775"),
        (AZCI, Stood { entry: Entry::Other, ..file }, "is no file"),
        ("/usr/local/bin", Stood { mode: 0o777, ..folder }, "0777"),
        ("/usr/local/bin", Stood { mode: 0o1777, ..folder }, "1777"),
        ("/usr/local/bin", Stood { entry: Entry::Other, ..folder }, "is no folder"),
        ("/usr/local", Stood { owner: 1001, ..folder }, "belongs to the user 1001"),
    ] {
        let why = make(AZCI, &but(at, stood));
        assert!(why.contains(&format!("{at} ")) && why.contains(says), "{at}: {why}");
    }
    let why = make(AZCI, &|_| Err(io::Error::from(io::ErrorKind::PermissionDenied)));
    assert!(why.contains("cannot be read"), "{why}");
    assert_eq!(tree(&root), before);
    // where the system asks for no profile, the place of the program gives no right
    fs::write(root.join("proc/sys/kernel/apparmor_restrict_unprivileged_userns"), "0\n").unwrap();
    let mut said = String::new();
    let (mut run, mut say) = (|_: &[String]| Ok(()), |line: &str| said.push_str(line));
    let made = Machine { root: &root, user: "ada", uid: 1000, program: "/home/ada/.local/bin/azci", look: &as_installed, patience: Duration::ZERO, run: &mut run, say: &mut say }.make();
    assert_eq!(made, Ok(()));
    assert!(!said.contains("namespaces") && !root.join(PROFILE).exists(), "{said}");
}

#[test]
fn what_was_there_before_stays() {
    let root = ubuntu("before");
    fs::write(root.join(LINGER), "").unwrap();
    let before = tree(&root);
    made(&root, "ada", 1000);
    assert_eq!(taken(&root, "ada", 1000), [Taken::Back, Taken::WasBefore, Taken::Back]);
    assert_eq!(tree(&root), before);
}

#[test]
fn what_somebody_changed_or_took_away_since_is_left_alone() {
    let root = ubuntu("since");
    made(&root, "ada", 1000);
    fs::write(root.join(DROP_IN), "[Service]\nDelegate=yes\n").unwrap();
    fs::remove_file(root.join(LINGER)).unwrap();
    let (end, commands, said) = goes(&root, "ada", 1000, Way::TakeBack, "");
    let all = end.unwrap();
    assert_eq!(all, [(Change::Processors, Taken::ChangedSince), (Change::Lingering, Taken::Gone), (Change::Namespaces, Taken::Back)]);
    assert_eq!((exit_of(&all), commands), (crate::end::LEFT_OUT_EXIT, vec!["apparmor_parser --remove".to_string()]));
    assert!(said.contains("stays: somebody changed it since azci wrote it"), "{said}");
    assert_eq!(fs::read_to_string(root.join(DROP_IN)).unwrap(), "[Service]\nDelegate=yes\n");
    // the installer does not write over it either
    let (end, _, _) = goes(&root, "ada", 1000, Way::Make, "");
    assert!(end.unwrap_err().contains("holds what azci did not write"));
    assert_eq!(fs::read_to_string(root.join(DROP_IN)).unwrap(), "[Service]\nDelegate=yes\n");
}

#[test]
fn a_file_without_a_note_stays_and_the_exit_says_so() {
    let root = ubuntu("no-note");
    put(&root.join(PROFILE), "profile azci-box-1000 {}\n").unwrap();
    let all = goes(&root, "ada", 1000, Way::TakeBack, "").0.unwrap();
    assert_eq!((all[2].clone(), exit_of(&all)), ((Change::Namespaces, Taken::NotNoted), crate::end::LEFT_OUT_EXIT));
    assert!(root.join(PROFILE).is_file() && !root.join("var/lib/azci-native-box").exists());
}

#[test]
fn what_two_users_need_goes_with_the_last_one() {
    let root = ubuntu("two-users");
    let before = tree(&root);
    made(&root, "ada", 1000);
    made(&root, "bob", 1001);
    assert_eq!(taken(&root, "ada", 1000), [Taken::NeededBy("bob".to_string()), Taken::Back, Taken::Back]);
    assert!(root.join(DROP_IN).is_file());
    assert_eq!(taken(&root, "bob", 1001), [Taken::Back, Taken::Back, Taken::Back]);
    assert_eq!(tree(&root), before);
}

#[test]
fn a_line_that_broke_off_can_be_taken_back() {
    for (broken, back) in [("apparmor_parser", [Taken::NeverMade, Taken::NeverMade, Taken::Back]), ("loginctl", [Taken::NeverMade, Taken::Gone, Taken::Back]), ("systemctl", [Taken::Back, Taken::Back, Taken::Back])] {
        let root = ubuntu(broken);
        let before = tree(&root);
        assert_eq!(goes(&root, "ada", 1000, Way::Make, broken).0, Err(format!("{broken}: it broke")));
        assert_eq!(taken(&root, "ada", 1000), back, "{broken}");
        assert_eq!(tree(&root), before, "{broken}");
    }
}

#[test]
fn a_profile_that_apparmor_does_not_hold_is_not_taken_out_of_it() {
    let root = ubuntu("not-loaded");
    made(&root, "ada", 1000);
    put(&root.join("sys/kernel/security/apparmor/profiles"), "azci-box-10001 (unconfined)\n1password (unconfined)\n").unwrap();
    let (_, commands, _) = goes(&root, "ada", 1000, Way::TakeBack, "");
    assert_eq!(commands, ["systemctl daemon-reload", "loginctl disable-linger"]);
    assert!(!root.join(PROFILE).exists());
}

#[test]
fn a_note_that_nobody_can_read_stops_both_ways() {
    let root = ubuntu("bad-note");
    for text in ["", "{}", r#"{"user": "ada", "changes": {"kernel": null}}"#, r#"{"user": "ada", "changes": {"lingering": true}}"#] {
        put(&root.join("var/lib/azci-native-box/1000"), text).unwrap();
        let before = tree(&root);
        for way in [Way::Make, Way::TakeBack] {
            let (end, commands, _) = goes(&root, "ada", 1000, way, "");
            assert!(end.unwrap_err().contains("cannot be read") && commands.is_empty(), "{text}");
        }
        assert_eq!(tree(&root), before, "{text}");
    }
}

#[test]
fn a_note_reads_back_as_it_was_written() {
    let note = Note { user: "ada".to_string(), changes: vec![(Change::Lingering, Noted::Before), (Change::Namespaces, Noted::Made(profile("azci-box-1000", AZCI)))] };
    assert_eq!(Note::read(&note.text()), Some(note));
}

#[test]
fn the_profile_names_one_program_and_lets_it_make_namespaces() {
    let text = profile("azci-box-1000", "/home/ada/.local/bin/azci");
    assert!(text.contains("\nprofile azci-box-1000 /home/ada/.local/bin/azci flags=(unconfined) {\n  userns,\n}\n"), "{text}");
    assert_eq!(text.matches("userns").count(), 1);
}

#[test]
fn a_path_that_means_more_to_apparmor_is_refused() {
    assert_eq!(plain(Path::new("/home/ada/.local/bin/azci")).unwrap(), "/home/ada/.local/bin/azci");
    for wrong in ["/home/*/azci", "/home/{a,b}/azci", "/home/a b/azci", "azci", "/home/@{HOME}/azci", "/home/a/azci {\n capability,\n"] {
        assert!(plain(Path::new(wrong)).is_err(), "{wrong}");
    }
}

#[test]
fn only_these_words_ask_for_it() {
    let words = |text: &str| asked(&text.split(' ').map(str::to_string).collect::<Vec<_>>());
    assert_eq!((words("native box"), words("native box --undo")), (Some((Way::Make, For::This)), Some((Way::TakeBack, For::This))));
    assert_eq!(words("native box --for /home/azci/.local/bin/azci"), Some((Way::Make, For::At(PathBuf::from("/home/azci/.local/bin/azci")))));
    for other in ["native box more", "native box --for", "native", "box native", "native box --undo now", "native --undo box"] {
        assert_eq!(words(other), None, "{other}");
    }
}
