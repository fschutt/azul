use std::{
    fs,
    io::Read,
    os::unix::fs::{symlink, MetadataExt, PermissionsExt},
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, SystemTime},
};

use azul_testroom::Room as TempDir;

use super::{Copied, Copying, Foreign, LeftOut, Modes, NotWalked, Over, Time, Walked, Who};
use crate::{
    rel::{Rel, WhyGit, WhyNot},
    theirs::{Cleared, Refused},
    Kind,
};

const MODES: Modes = Modes { file: 0o644, folders: 0o755 };
const HOW: Copying = Copying { over: Over::Goes, time: Time::Now, folders: 0o755, most: 1 << 20 };

fn rel(path: &str) -> Rel {
    Rel::parse(path).unwrap()
}

/// `job`, the folder of a job, and `person`, a folder of the person with the file `own`.
fn world(what: &str) -> TempDir {
    let dir = TempDir::new(what);
    fs::create_dir(dir.path().join("job")).unwrap();
    fs::create_dir(dir.path().join("person")).unwrap();
    fs::write(dir.path().join("person/own"), "of the person").unwrap();
    dir
}

fn job(dir: &TempDir) -> Foreign {
    Foreign::open(&dir.path().join("job"), Who::Job).unwrap()
}

fn text(folder: &Foreign, at: &str) -> String {
    let mut text = String::new();
    folder.read(&rel(at)).unwrap().0.read_to_string(&mut text).unwrap();
    text
}

fn names(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(folder).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
    names.sort();
    names
}

#[test]
fn a_link_on_the_way_ends_every_step() {
    let dir = world("way");
    symlink(dir.path().join("person"), dir.path().join("job/out")).unwrap();
    let job = job(&dir);
    let own = rel("out/own");
    assert!(matches!(job.read(&own).unwrap_err().why, Refused::Another));
    assert!(matches!(job.look(&own).unwrap_err().why, Refused::Another));
    assert!(matches!(job.write(&own, &mut "x".as_bytes(), MODES).unwrap_err().why, Refused::Another));
    assert!(matches!(job.new_file(&rel("out/new"), MODES).unwrap_err().why, Refused::Another));
    assert!(matches!(job.folder_made(&rel("out/new"), 0o755).unwrap_err().why, Refused::Another));
    assert!(matches!(job.remove(&own).unwrap_err().why, Refused::Another));
    assert!(matches!(job.clear(&own, 9).unwrap_err().why, Refused::Another));
    job.write(&rel("a"), &mut "x".as_bytes(), MODES).unwrap();
    assert!(matches!(job.rename(&rel("a"), &job, &own).unwrap_err().why, Refused::Another));
    let why = job.copy_to(&rel("a"), &job, &rel("out/a"), HOW).unwrap_err();
    assert_eq!(why.to_string(), "\"out\" in the folder of a job: it is a link, or no plain file or folder");
    assert_eq!(names(&dir.path().join("person")), ["own"]);
    assert_eq!(fs::read_to_string(dir.path().join("person/own")).unwrap(), "of the person");
}

#[test]
fn a_link_in_the_place_is_replaced_or_removed_and_what_it_names_stays() {
    let dir = world("place");
    let own = dir.path().join("person/own");
    for name in ["written", "copied", "removed", "cleared"] {
        symlink(&own, dir.path().join("job").join(name)).unwrap();
    }
    symlink(dir.path().join("person"), dir.path().join("job/folder")).unwrap();
    let job = job(&dir);
    assert!(matches!(job.read(&rel("written")).unwrap_err().why, Refused::Another));
    job.write(&rel("written"), &mut "new".as_bytes(), MODES).unwrap();
    job.copy_to(&rel("written"), &job, &rel("copied"), HOW).unwrap();
    job.remove(&rel("removed")).unwrap();
    assert_eq!(job.clear(&rel("cleared"), 9).unwrap(), Cleared::All);
    assert_eq!((text(&job, "written"), text(&job, "copied")), ("new".to_string(), "new".to_string()));
    // a folder comes where a link was: with `Stays` the step ends, with `Goes` the link goes
    fs::create_dir(dir.path().join("job/real")).unwrap();
    let stays = Copying { over: Over::Stays, ..HOW };
    assert!(matches!(job.copy_to(&rel("real"), &job, &rel("folder"), stays).unwrap_err().why, Refused::Another));
    assert_eq!(job.copy_to(&rel("real"), &job, &rel("folder"), HOW).unwrap(), Copied::Folder);
    assert_eq!(job.look(&rel("folder")).unwrap().kind, Kind::Dir);
    assert_eq!(names(&dir.path().join("person")), ["own"]);
    assert_eq!(fs::read_to_string(own).unwrap(), "of the person");
}

#[test]
fn the_folder_itself_is_no_link_unless_a_person_named_it() {
    let dir = world("itself");
    let link = dir.path().join("link");
    symlink(dir.path().join("person"), &link).unwrap();
    assert!(matches!(Foreign::open(&link, Who::Job).unwrap_err().why, Refused::Another));
    assert_eq!(text(&Foreign::open_chosen(&link, Who::Stranger).unwrap(), "own"), "of the person");
}

#[test]
fn a_folder_that_is_swapped_for_a_link_while_files_are_written_sends_none_of_them_out() {
    let dir = world("swap");
    let (at, ended) = (dir.path().join("job"), AtomicBool::new(false));
    let job = job(&dir);
    fs::create_dir(at.join("d")).unwrap();
    let (written, refused) = thread::scope(|threads| {
        // the job: `d` is a folder, then a link to the folder of the person, and so on
        threads.spawn(|| {
            while !ended.load(Ordering::Relaxed) {
                fs::rename(at.join("d"), at.join("kept")).unwrap();
                symlink(dir.path().join("person"), at.join("d")).unwrap();
                fs::remove_file(at.join("d")).unwrap();
                fs::rename(at.join("kept"), at.join("d")).unwrap();
            }
        });
        let (mut written, mut refused) = (0, 0);
        let end = SystemTime::now() + Duration::from_secs(20);
        // until both happened often: a run in which the folder was never swapped at the right moment proves nothing
        while (written < 200 || refused < 200) && SystemTime::now() < end {
            // the folder is not made here, so that the swap of the other thread always finds its names free
            let done = job.folder(&rel("d")).and_then(|folder| folder.write(&rel("new"), &mut "x".as_bytes(), MODES));
            match done {
                Ok(_) => written += 1,
                Err(stopped) if matches!(stopped.why, Refused::Another | Refused::Missing) => refused += 1,
                Err(stopped) => panic!("{stopped}"),
            }
            // reading and removing go the same way
            if let Ok((mut file, _)) = job.read(&rel("d/own")) {
                let mut text = String::new();
                file.read_to_string(&mut text).unwrap();
                panic!("a file outside of the folder was read: {text}");
            }
            assert!(job.remove(&rel("d/own")).is_err());
        }
        ended.store(true, Ordering::Relaxed);
        (written, refused)
    });
    assert!(written >= 200 && refused >= 200, "{written} written, {refused} refused");
    assert_eq!(names(&dir.path().join("person")), ["own"]);
}

#[test]
fn a_git_folder_is_found_by_what_it_is_and_not_by_its_name() {
    let dir = world("git");
    let person = dir.path().join("person");
    fs::create_dir(person.join(".git")).unwrap();
    fs::write(person.join(".git/config"), "of the person").unwrap();
    // A second name for the same thing, as a Mac or Windows has for a folder. Linux gives one only to a file: the `.git` of a worktree is one.
    fs::create_dir(person.join("tree")).unwrap();
    fs::write(person.join("tree/.git"), "gitdir: elsewhere").unwrap();
    fs::hard_link(person.join("tree/.git"), person.join("tree/other")).unwrap();
    let person = Foreign::open(&person, Who::Stranger).unwrap();
    assert!(matches!(person.read(&rel("tree/other")).unwrap_err().why, Refused::Git));
    assert!(matches!(person.write(&rel("tree/other"), &mut "x".as_bytes(), MODES).unwrap_err().why, Refused::Git));
    assert!(matches!(person.remove(&rel("tree/other")).unwrap_err().why, Refused::Git));
    let config = Rel::parse_with_git(".git/config", WhyGit::RepositoryOfTheJob).unwrap();
    assert_eq!(person.read(&config).unwrap().1.size, 13);

    let walked = |git| {
        let (mut found, mut left_out) = (Vec::new(), Vec::new());
        for step in person.walk(100, git).unwrap() {
            match step {
                Walked::Entry(at, _) => found.push(at.to_string()),
                Walked::LeftOut(NotWalked { at, why: LeftOut::Name(WhyNot::Git) }) => left_out.push(at),
                other => panic!("{other:?}"),
            }
        }
        found.sort();
        left_out.sort();
        (found, left_out)
    };
    let strings = |names: &[&str]| names.iter().map(ToString::to_string).collect::<Vec<_>>();
    assert_eq!(walked(None), (strings(&["own", "tree"]), strings(&[".git", "tree/.git", "tree/other"])));
    let all = strings(&[".git", ".git/config", "own", "tree", "tree/.git", "tree/other"]);
    assert_eq!(walked(Some(WhyGit::RepositoryOfTheJob)), (all, Vec::new()));
}

#[test]
fn what_is_left_out_is_one_line_whatever_the_name_holds() {
    let dir = world("line");
    fs::create_dir_all(dir.path().join("job/x\n\u{1b}[31my/.git")).unwrap();
    let job = Foreign::open(&dir.path().join("job"), Who::Job).unwrap();
    let lines: Vec<String> = job.walk(100, None).unwrap().filter_map(|step| if let Walked::LeftOut(left) = step { Some(left.to_string()) } else { None }).collect();
    assert_eq!(lines, [r#""x\n\u{1b}[31my/.git" is left out: it leads into the .git of a repository, whose settings can name programs"#]);
}

#[test]
fn a_copy_keeps_the_rights_and_the_time_and_takes_no_more_than_it_may() {
    let dir = world("copy");
    let at = dir.path().join("job");
    fs::write(at.join("tool"), "12345").unwrap();
    fs::set_permissions(at.join("tool"), fs::Permissions::from_mode(0o4755)).unwrap();
    let old = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
    fs::File::options().write(true).open(at.join("tool")).unwrap().set_modified(old).unwrap();
    symlink("tool", at.join("link")).unwrap();
    let person = Foreign::open_chosen(&dir.path().join("person"), Who::Stranger).unwrap();
    let job = job(&dir);
    let how = Copying { time: Time::OfSource, ..HOW };
    assert_eq!(job.copy_to(&rel("tool"), &person, &rel("bin/tool"), how).unwrap(), Copied::File { bytes: 5 });
    let copied = fs::metadata(dir.path().join("person/bin/tool")).unwrap();
    assert_eq!((copied.mode() & 0o7777, copied.modified().unwrap()), (0o755, old));
    assert_eq!(job.copy_to(&rel("link"), &person, &rel("link"), HOW).unwrap(), Copied::Link);
    assert_eq!(person.link_text(&rel("link")).unwrap(), "tool");
    let small = Copying { most: 4, ..HOW };
    assert!(matches!(job.copy_to(&rel("tool"), &person, &rel("big"), small).unwrap_err().why, Refused::Io(_)));
    assert_eq!(names(&dir.path().join("person")), ["bin", "link", "own"]);
}

/// The trick of a job: its folder becomes a link to a folder of the person, or another folder.
#[test]
fn a_folder_that_was_replaced_is_said_and_the_open_one_is_still_the_first() {
    let dir = world("replaced");
    let at = dir.path().join("job");
    fs::write(at.join("own"), "of the job").unwrap();
    let job = job(&dir);
    job.still_there().unwrap();
    fs::rename(&at, dir.path().join("kept")).unwrap();
    assert!(matches!(job.still_there().unwrap_err().why, Refused::Missing));
    symlink(dir.path().join("person"), &at).unwrap();
    assert!(matches!(job.still_there().unwrap_err().why, Refused::Another));
    assert_eq!(text(&job, "own"), "of the job");
    job.write(&rel("new"), &mut "x".as_bytes(), MODES).unwrap();
    assert_eq!(names(&dir.path().join("person")), ["own"]);
    fs::remove_file(&at).unwrap();
    fs::create_dir(&at).unwrap();
    assert!(matches!(job.still_there().unwrap_err().why, Refused::Changed));
}

#[test]
fn only_the_file_that_was_looked_at_is_copied() {
    let dir = world("same");
    let at = dir.path().join("job");
    for name in ["same", "written", "anew", "linked"] {
        fs::write(at.join(name), "1").unwrap();
    }
    fs::create_dir(at.join("folder")).unwrap();
    let job = job(&dir);
    let was = |name: &str| job.look(&rel(name)).unwrap();
    let (same, written, anew, linked, folder) = (was("same"), was("written"), was("anew"), was("linked"), was("folder"));
    fs::write(at.join("written"), "longer").unwrap();
    fs::remove_file(at.join("anew")).unwrap();
    fs::hard_link(dir.path().join("person/own"), at.join("anew")).unwrap();
    fs::remove_file(at.join("linked")).unwrap();
    symlink(dir.path().join("person/own"), at.join("linked")).unwrap();
    fs::write(at.join("folder/new"), "x").unwrap();
    let copy = |name: &str, was| job.copy_same(&rel(name), was, &job, &rel(&format!("copy-of-{name}")), HOW).map_err(|stopped| stopped.why);
    assert_eq!(copy("same", &same).unwrap(), Copied::File { bytes: 1 });
    assert_eq!(copy("folder", &folder).unwrap(), Copied::Folder, "a new file in it makes it no other folder");
    for (name, was) in [("written", &written), ("anew", &anew), ("linked", &linked)] {
        assert!(matches!(copy(name, was).unwrap_err(), Refused::Changed), "{name}");
    }
    assert!(!names(&at).iter().any(|name| ["copy-of-written", "copy-of-anew", "copy-of-linked"].contains(&name.as_str())));
}

#[test]
fn rights_are_given_to_a_file_or_a_folder_and_through_no_link() {
    let dir = world("rights");
    let at = dir.path().join("job");
    fs::write(at.join("tool"), "x").unwrap();
    fs::create_dir(at.join("folder")).unwrap();
    symlink(dir.path().join("person/own"), at.join("link")).unwrap();
    let before = fs::metadata(dir.path().join("person/own")).unwrap().mode();
    let job = job(&dir);
    for name in ["tool", "folder"] {
        job.set_rights(&rel(name), 0o770).unwrap();
        assert_eq!(fs::metadata(at.join(name)).unwrap().mode() & 0o7777, 0o770, "{name}");
    }
    assert!(matches!(job.set_rights(&rel("link"), 0o777).unwrap_err().why, Refused::Another));
    assert_eq!(fs::metadata(dir.path().join("person/own")).unwrap().mode(), before);
}

#[test]
fn a_folder_in_the_place_of_a_file_stays_or_goes_as_the_caller_says() {
    let dir = world("over");
    fs::create_dir_all(dir.path().join("job/place/deep")).unwrap();
    fs::write(dir.path().join("job/place/deep/file"), "x").unwrap();
    symlink(dir.path().join("person"), dir.path().join("job/place/out")).unwrap();
    let job = job(&dir);
    job.write(&rel("file"), &mut "new".as_bytes(), MODES).unwrap();
    assert!(matches!(job.write(&rel("place"), &mut "x".as_bytes(), MODES).unwrap_err().why, Refused::Taken));
    let stays = Copying { over: Over::Stays, ..HOW };
    assert!(matches!(job.copy_to(&rel("file"), &job, &rel("place"), stays).unwrap_err().why, Refused::Taken));
    assert!(matches!(job.remove(&rel("place")).unwrap_err().why, Refused::Taken));
    job.copy_to(&rel("file"), &job, &rel("place"), HOW).unwrap();
    assert_eq!(text(&job, "place"), "new");
    assert_eq!(names(&dir.path().join("person")), ["own"]);
}

#[test]
fn a_file_of_ours_is_moved_in_and_not_through_a_link() {
    let dir = world("move");
    let made = dir.path().join("made");
    symlink(dir.path().join("person"), dir.path().join("job/out")).unwrap();
    let job = job(&dir);
    fs::write(&made, "1").unwrap();
    assert!(job.move_in(&made, &rel("out/new"), 0o755).is_err());
    job.move_in(&made, &rel("sub/new"), 0o755).unwrap();
    assert_eq!(text(&job, "sub/new"), "1");
    assert!(!made.exists());
    assert_eq!(names(&dir.path().join("person")), ["own"]);
}

#[test]
fn the_path_is_in_no_message() {
    let dir = world("shown");
    let shown = dir.path().to_string_lossy().into_owned();
    let job = job(&dir);
    assert_eq!(format!("{job:?}"), "Foreign { who: Job, .. }");
    let missing = Foreign::open(&dir.path().join("none"), Who::Site).unwrap_err();
    assert_eq!(missing.to_string(), "the folder of a site: there is no such file or folder");
    for text in [format!("{:?}", job.read(&rel("none"))), format!("{missing:?}")] {
        assert!(!text.contains(&shown), "{text}");
    }
}
