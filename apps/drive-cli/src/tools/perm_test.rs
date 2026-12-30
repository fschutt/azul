//! What the access list of Windows means here. The list itself is read by libs/beneath; the decision is the same on every system, so it is tested on all.

use azul_storage::beneath::win::Others;

use super::*;

const USERS: &str = "S-1-5-32-545";
const COLLEAGUE: &str = "S-1-5-21-1-2-3-1007";

fn these(sid: &str) -> Others {
    Others::These(vec![sid.to_string()])
}

#[test]
fn a_file_that_others_can_read_is_refused() {
    let key = Path::new(r"C:\keys\backup.key");
    let judged = |others| judged_file(key, Right::ReadOrChange, Ok(others), "it holds the secret key");
    assert!(judged(Others::Nobody).is_ok());
    for others in [these(USERS), these(COLLEAGUE), Others::Everybody] {
        let failure = judged(others.clone()).unwrap_err();
        assert_eq!((failure.exit, failure.code.as_str()), (78, "file-too-open"), "{others:?}");
        assert!(failure.message.contains("it holds the secret key"), "{}", failure.message);
    }
}

/// "I could not look" is not "nobody else can read it".
#[test]
fn a_list_that_cannot_be_read_is_no_yes() {
    let of = |kind: std::io::ErrorKind| judged_file(Path::new("no-such-key"), Right::ReadOrChange, Err(kind.into()), "x");
    assert_eq!(of(std::io::ErrorKind::PermissionDenied).unwrap_err().exit, 74);
    assert!(of(std::io::ErrorKind::NotFound).is_ok(), "who reads it next says that it is not there");
    let folder = judged_folder(Path::new("keys"), 0o600, Err(std::io::ErrorKind::PermissionDenied.into()));
    assert_eq!(folder.unwrap_err().exit, 74);
}

/// Example: a relative name in a folder so deep that both together are longer than Windows takes without help. The question for the access list
/// finds nothing then, and the reading right after it finds the file.
#[test]
fn a_file_that_only_the_question_for_its_list_does_not_find_is_no_yes() {
    let room = azul_storage::testing::TempDir::new("perm-there");
    let key = room.path().join("key");
    fs::write(&key, b"secret").unwrap();
    let judged = judged_file(&key, Right::ReadOrChange, Err(std::io::ErrorKind::NotFound.into()), "it holds the secret key");
    assert_eq!(judged.unwrap_err().exit, 74);
}

/// On a USB stick there is no list to set, and the message must not send a person to a command that cannot work.
#[test]
fn the_message_names_a_way_that_works() {
    let said = |others| judged_file(Path::new("key"), Right::ReadOrChange, Ok(others), "x").unwrap_err().message;
    assert!(said(these(USERS)).contains("icacls") && said(these(USERS)).contains("\"*S-1-5-18:F\""), "the system keeps its right");
    assert!(said(these(USERS)).contains("/reset"), "what somebody was given by hand goes too");
    assert!(!said(Others::Everybody).contains("icacls") && said(Others::Everybody).contains("Copy it"));
}

/// Anna's files are private, and a task of hers that runs as the system refuses them. A command for the list would not help her.
#[test]
fn a_task_of_the_system_hears_whose_task_it_has_to_be() {
    let refused = || judged_file(Path::new("key"), Right::ReadOrChange, Ok(these(COLLEAGUE)), "x").unwrap_err();
    assert!(for_a_task(refused(), true).message.contains("Let the task run as the user"));
    assert_eq!(for_a_task(refused(), false).message, refused().message);
}

/// Example: the folder of the numbers for a monitoring program may be open to the user of that program, whom a person has named.
#[test]
fn a_folder_for_a_secret_is_open_to_nobody_and_one_for_a_public_file_not_to_everybody() {
    let judged = |mode, others| judged_folder(Path::new("made"), mode, Ok(others)).map_err(|failure| failure.code);
    assert_eq!(judged(0o644, these(COLLEAGUE)), Ok(()));
    assert_eq!(judged(0o600, Others::Nobody), Ok(()));
    for (mode, others) in [(0o600, these(COLLEAGUE)), (0o644, these(USERS)), (0o644, Others::Everybody)] {
        assert_eq!(judged(mode, others), Err(String::from("dir-too-open")));
    }
}

/// Whoever can put a key of his own in the place of the public key reads every backup from then on.
#[cfg(unix)]
#[test]
fn a_public_key_that_others_can_change_is_refused_before_it_is_read() {
    use std::os::unix::fs::PermissionsExt;
    let room = azul_storage::testing::TempDir::new("perm-recipient");
    let key = room.path().join("backup.pub");
    fs::write(&key, b"no key at all").unwrap();
    for (mode, code) in [(0o666, "file-too-open"), (0o664, "file-too-open"), (0o644, "drop-file-bad:json")] {
        fs::set_permissions(&key, fs::Permissions::from_mode(mode)).unwrap();
        let failure = crate::tools::keys::load_recipient(&key).map(|_| ()).unwrap_err();
        assert_eq!((failure.exit, failure.code.as_str()), (78, code), "mode {mode:03o}");
    }
}

/// The real list: what `write_file` made is for this user alone, and the same file with every user in its list is refused.
#[cfg(windows)]
#[test]
fn what_is_made_here_passes_and_what_everybody_can_read_does_not() {
    let room = azul_storage::testing::TempDir::new("perm-windows");
    let key = room.path().join("made").join("key");
    write_file(&key, b"secret", 0o600, false).unwrap();
    check_private(&key, "it holds the secret key").unwrap();
    check_not_writable(&key, "it holds the secret key").unwrap();
    let mut icacls = std::process::Command::new(r"C:\Windows\System32\icacls.exe");
    assert!(icacls.arg(&key).args(["/grant", "*S-1-1-0:R"]).output().unwrap().status.success());
    assert_eq!(check_private(&key, "it holds the secret key").unwrap_err().code, "file-too-open");
    check_not_writable(&key, "everybody may only read it").unwrap();
}

// ---- The folder of the computer ----

const FOLDER: &str = r"C:\ProgramData\azdrive";
const ADMINISTRATORS: &str = "S-1-5-32-544";

/// A file or folder of `owner` that the system, the administrators and `others` may change.
fn of(owner: &str, others: &[&str]) -> Option<win::Listed> {
    let grants = ["S-1-5-18", ADMINISTRATORS].iter().chain(others).map(|sid| win::Grant { sid: (*sid).to_string(), mask: 0x001F_01FF });
    Some(win::Listed { owner: owner.to_string(), grants: Some(grants.collect()) })
}

/// The answer for the way down to `path`, where `there` says what is at each place.
fn judged(path: &str, there: &dyn Fn(&str) -> Found) -> Result<(), Failure> {
    let look = |place: &Path| Ok(there(place.to_str().unwrap()));
    let name_of = |sid: &str| (sid == COLLEAGUE).then(|| String::from(r"DESK\bob"));
    judged_way(&way_down(FOLDER, path).unwrap(), &look, &name_of)
}

#[test]
fn the_way_leads_from_the_folder_of_the_computer_down_to_the_file() {
    assert_eq!(way_down(FOLDER, FOLDER), Some(vec![FOLDER]));
    let job = r"C:\ProgramData\azdrive\jobs\nightly.job";
    assert_eq!(way_down(FOLDER, job), Some(vec![FOLDER, r"C:\ProgramData\azdrive\jobs", job]));
    // Windows does not tell the two apart
    let small = r"c:\programdata\AZDRIVE\config";
    assert_eq!(way_down(FOLDER, small), Some(vec![r"c:\programdata\AZDRIVE", small]));
    for somewhere_else in [r"C:\Users\anna\azdrive\config", r"C:\ProgramData\azdrive2\config", r"C:\ProgramData"] {
        assert_eq!(way_down(FOLDER, somewhere_else), None);
    }
}

/// Bob has made the folder, or he has put one file into a folder that was open to everybody. Nobody takes it: no argument here says who runs the
/// program, so Anna and a task of the system hear the same.
#[test]
fn what_somebody_else_has_put_into_the_folder_of_the_computer_is_refused_with_its_name_and_his() {
    let bobs = [
        (r"C:\ProgramData\azdrive", r"C:\ProgramData\azdrive\config"),
        (r"C:\ProgramData\azdrive\config", r"C:\ProgramData\azdrive\config"),
        (r"C:\ProgramData\azdrive\recipient.pub", r"C:\ProgramData\azdrive\recipient.pub"),
        (r"C:\ProgramData\azdrive\jobs", r"C:\ProgramData\azdrive\jobs\nightly.job"),
        (r"C:\ProgramData\azdrive\jobs\nightly.job", r"C:\ProgramData\azdrive\jobs\nightly.job"),
        (r"C:\ProgramData\azdrive\state", r"C:\ProgramData\azdrive\state"),
    ];
    for (his, wanted) in bobs {
        let there = |place: &str| {
            let listed = of(if place == his { COLLEAGUE } else { ADMINISTRATORS }, &[]);
            if place.contains('.') || place.ends_with("config") { Found::File(listed) } else { Found::Folder(listed) }
        };
        let failure = judged(wanted, &there).unwrap_err();
        assert_eq!((failure.exit, failure.code.as_str()), (78, "other-owner"), "{his}");
        assert!(failure.message.starts_with(&format!(r"{his} belongs to DESK\bob ({COLLEAGUE})")), "{}", failure.message);
        assert!(failure.message.contains("azdrive login --system"), "{}", failure.message);
    }
}

#[test]
fn the_folder_of_the_computer_is_judged_before_a_name_in_it() {
    let config = r"C:\ProgramData\azdrive\config";
    let closed = |_: &str| Found::Folder(of(ADMINISTRATORS, &[]));
    assert!(judged(FOLDER, &closed).is_ok());
    assert!(judged(FOLDER, &|_| Found::Nothing).is_ok(), "nobody has made it, and nothing is read from it");
    // every user may add a file: what is not there now can be there when it is read
    let open = |place: &str| if place == FOLDER { Found::Folder(of(ADMINISTRATORS, &[USERS])) } else { Found::Nothing };
    assert_eq!(judged(config, &open).unwrap_err().code, "dir-too-open");
    let changed = |place: &str| if place == FOLDER { closed(place) } else { Found::File(of(ADMINISTRATORS, &[COLLEAGUE])) };
    assert_eq!(judged(config, &changed).unwrap_err().code, "file-too-open");
    // Bob needs no right in the folder that his link leads to
    assert_eq!(judged(config, &|_| Found::Link).unwrap_err().code, "is-link");
    // a disk without access lists
    assert_eq!(judged(FOLDER, &|_| Found::Folder(None)).unwrap_err().code, "dir-too-open");
}

/// "I may not look" is no yes, and it says who may.
#[test]
fn a_folder_of_the_computer_that_cannot_be_judged_is_no_yes() {
    let judged = |kind: std::io::ErrorKind| judged_way(&[FOLDER], &|_| Err(kind.into()), &|_| None).unwrap_err();
    let closed = judged(std::io::ErrorKind::PermissionDenied);
    assert_eq!((closed.exit, closed.code.as_str()), (77, "need-root"));
    assert!(closed.message.contains(FOLDER) && closed.message.contains("administrator"), "{}", closed.message);
    assert_eq!(judged(std::io::ErrorKind::Other).exit, 74);
}

/// Anna gives the login of the computer a credentials file from her own folder. The task at night would refuse it, so the login says it now.
#[test]
fn the_login_of_the_computer_takes_no_credentials_file_of_a_person() {
    let room = azul_storage::testing::TempDir::new("perm-credentials");
    let file = room.path().join("creds.json");
    fs::write(&file, b"{}").unwrap();
    let said = |others| judged_credentials(Path::new(FOLDER), &file, others);
    assert!(said(Ok(Others::Nobody)).is_ok());
    let refused = said(Ok(these(COLLEAGUE))).unwrap_err();
    assert_eq!((refused.exit, refused.code.as_str()), (78, "file-too-open"));
    assert!(refused.message.contains("creds.json") && refused.message.contains(FOLDER) && refused.message.contains(COLLEAGUE), "{}", refused.message);
    assert_eq!(said(Err(std::io::ErrorKind::NotFound.into())).unwrap_err().exit, 74, "the file is there");
}

/// The same with real access lists: every command that a person starts, and a run after `azdrive login --system`.
#[cfg(windows)]
mod on_windows {
    use super::*;
    use crate::{
        tools::{config, platform::Account},
        tools_harness::World,
    };

    /// Makes the users of the computer the owner of `path`. A user who is no administrator may not do that, and what he makes is his own already.
    fn is_somebody_elses(path: &Path) {
        let mut icacls = std::process::Command::new(r"C:\Windows\System32\icacls.exe");
        let _ = icacls.arg(path).args(["/setowner", "*S-1-5-32-545"]).output().unwrap();
        let owner = win::listed(path).unwrap().unwrap().owner;
        assert!(!["S-1-5-18", ADMINISTRATORS].contains(&owner.as_str()), "{} belongs to {owner}", path.display());
    }

    /// A computer whose folder for programs is one of the test, and a person who has no login of her own.
    fn computer(name: &str) -> (World, std::path::PathBuf) {
        let mut world = World::new(name);
        world.parts.platform.account = Account::WithoutNumber;
        let data = world.path("ProgramData");
        fs::create_dir(&data).unwrap();
        world.set("PROGRAMDATA", data.to_str().unwrap());
        world.set("APPDATA", &world.path("home").display().to_string());
        world.parts.vars.remove("AZDRIVE_LINK");
        (world, data.join("azdrive"))
    }

    #[test]
    fn a_folder_that_somebody_else_has_made_stops_every_command_that_would_read_from_it() {
        let (mut world, folder) = computer("computer-bobs");
        fs::create_dir_all(folder.join("jobs")).unwrap();
        fs::write(folder.join("config"), "AZDRIVE_PREFIX=bob\n").unwrap();
        fs::write(folder.join("jobs").join("nightly.job"), "backup command --set shop -- whoami\n").unwrap();
        is_somebody_elses(&folder);
        let shown = folder.display().to_string();
        let with_config = world.run(&["ls"], b"");
        fs::remove_file(folder.join("config")).unwrap();
        let with_job = world.run(&["backup", "run", "nightly"], b"");
        let login = world.run(&["login", "--system", "--no-check", "--from-link", &world.path("link.json").display().to_string()], b"");
        for out in [with_config, with_job, login] {
            assert_eq!(out.code, 78, "{}", out.stderr);
            assert!(out.stderr.contains(&format!("{shown} belongs to ")), "{}", out.stderr);
        }
        assert!(!folder.join("link.json").exists(), "the login has written nothing into it");
    }

    /// Without the right of an administrator this ends at the login, which says so.
    #[test]
    fn after_a_login_of_the_computer_a_task_of_the_system_takes_every_file_and_none_of_somebody_else() {
        let (mut world, folder) = computer("computer-login");
        let (link, creds) = (world.path("link.json").display().to_string(), folder.join("creds.json"));
        let login = |world: &mut World, more: &[&str]| {
            let words = ["login", "--system", "--no-check", "--from-link", &link];
            world.run(&words.iter().chain(more).copied().collect::<Vec<_>>(), b"")
        };
        let first = login(&mut world, &[]);
        if first.code == 77 {
            assert!(first.stderr.contains("Run as administrator") && !folder.exists(), "{}", first.stderr);
            return;
        }
        // the credentials file of the test belongs to whoever runs the tests, who can be the system itself
        if win::runs_as_the_system() {
            assert_eq!(first.code, 0, "{}", first.stderr);
        } else {
            assert_eq!(first.code, 78, "{}", first.stderr);
            assert!(first.stderr.contains("Copy it into"), "{}", first.stderr);
        }
        fs::copy(world.path("creds.json"), &creds).unwrap();
        let second = login(&mut world, &["--credentials", creds.to_str().unwrap(), "--prefix", "shop"]);
        assert_eq!(second.code, 0, "{}", second.stderr);
        make_private_dir(&folder.join("state").join("resume")).unwrap();
        // what a task of the system asks before it reads
        for name in ["", "link.json", "config", "creds.json", "state", r"state\resume"] {
            let place = folder.join(name);
            assert_eq!(win::others_than_the_system(&place, Right::ReadOrChange).unwrap(), Others::Nobody, "{}", place.display());
            check_the_computers(&folder, &place).unwrap();
        }
        let run = world.run(&["whoami"], b"");
        assert_eq!(run.code, 0, "{}", run.stderr);
        assert!(run.out().contains(folder.join("link.json").to_str().unwrap()), "{}", run.out());

        let jobs = folder.join("jobs");
        make_private_dir(&jobs).unwrap();
        let job = jobs.join("nightly.job");
        fs::write(&job, "backup command --set shop -- whoami\n").unwrap();
        for (place, words) in [(job, &["backup", "run", "nightly"][..]), (folder.join("config"), &["whoami"][..])] {
            is_somebody_elses(&place);
            let refused = world.run(words, b"");
            assert_eq!(refused.code, 78, "{}", refused.stderr);
            assert!(refused.stderr.contains(&format!("{} belongs to ", place.display())), "{}", refused.stderr);
        }
        assert_eq!(config::check_place(&world.parts.vars, &folder.join("config")).unwrap_err().code, "other-owner");
    }
}
