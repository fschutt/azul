use std::{fs, net::TcpListener, os::unix::fs::PermissionsExt, process::Command, sync::mpsc::channel};

use super::{
    start::{hear, inside, read_names, Said, Teller, MOST_NOTES},
    *,
};
use crate::{git_wire::tests::git, scratch::Scratch};

/// How a test starts itself as the process that handles files: with this one test, and the words in this variable.
pub(super) static ARGS: [&str; 5] = ["file_worker::tests::the_process_inside", "--exact", "--nocapture", "--test-threads", "1"];
pub(super) static WORDS: &str = "AZCI_TEST_FILE_WORDS";

/// Example: Windows. Its native jobs get their files and the state says that no lock holds the copying, but a Linux without Landlock copies no file.
#[test]
fn a_system_that_azci_has_no_lock_for_still_copies_files_and_says_so() {
    let worker = Worker::held_by(Err(Refusal::NoneForThisSystem)).unwrap();
    assert!(worker.warning().unwrap().contains("WITHOUT a lock"));
    assert_eq!(Worker::held_by(Ok(Lock::Off)).unwrap().warning(), None);
    for why in [Refusal::NoLandlock, Refusal::NoSandboxExec] {
        assert!(Worker::held_by(Err(why)).is_err_and(|text| text.contains(&why.to_string())), "{why:?}");
    }
}

/// The process itself. The name of the last folder says whether it does its work, tries to get out, or ends without a word.
#[test]
fn the_process_inside() {
    let Some(words) = std::env::var_os(WORDS) else { return };
    let words: Vec<OsString> = words.to_str().unwrap().split('\u{1f}').map(OsString::from).collect();
    let to = PathBuf::from(words.last().unwrap());
    match to.file_name().and_then(std::ffi::OsStr::to_str) {
        Some("hostile") => start::tests::taken_over(&words, || {
            let tried: String = tries(&to).into_iter().map(|(name, worked)| format!("{name}={worked}\n")).collect();
            fs::write(to.join("tried"), tried).unwrap();
            Vec::new()
        }),
        // it may write nowhere, so it says what worked, and a digest and a name that nobody asked for
        Some("hostile-reader") => start::tests::taken_over(&words, || {
            let own = [("may: read the job", fs::read(to.join("own")).is_ok())];
            let lie = Found { path: "own/../../home/key".to_string(), what: What::File { bytes: 1, mode: 0o644, digest: "3-00".to_string() } };
            own.into_iter().chain(tries(&to)).filter(|(_, worked)| *worked).map(|(name, _)| Tell::Missing(name.to_string())).chain([Tell::Found(lie), Tell::Name("../home/key".to_string())]).collect()
        }),
        Some("mute") => {}
        _ => assert_eq!(format!("{:?}", inside(&words)), format!("{:?}", ExitCode::SUCCESS)),
    }
}

/// A project with files that git does not know, a home with a key, and the folder `to` of a job.
fn bed(name: &str, to: &str) -> (Scratch, PathBuf, PathBuf) {
    let bed = Scratch::for_test(&format!("file-worker-{name}"));
    let (top, to) = (bed.join("top"), bed.join(to));
    for folder in [&bed.join("home"), &top.join("src/net"), &top.join("docs"), &to] {
        fs::create_dir_all(folder).unwrap();
    }
    fs::write(bed.join("home/key"), "of the person").unwrap();
    git(&top, &["init", "-q"], b"");
    fs::create_dir_all(top.join(".git/hooks")).unwrap();
    for (file, text) in [("README.md", "read me"), ("src/main.rs", "fn main() {}"), ("src/net/link.rs", "link"), ("docs/a.md", "a"), (".gitignore", ".env\n")] {
        fs::write(top.join(file), text).unwrap();
    }
    fs::set_permissions(top.join("docs/a.md"), fs::Permissions::from_mode(0o755)).unwrap();
    std::os::unix::fs::symlink("../../home/key", top.join("docs/link")).unwrap();
    git(&top, &["add", "."], b"");
    // the first is in .gitignore, and nobody told git about the second
    fs::write(top.join(".env"), "PASSWORD=1").unwrap();
    fs::write(top.join("src/secrets.txt"), "a password").unwrap();
    (bed, top, to)
}

/// What a process does that somebody has taken over, each with whether it worked. The names with `may: ` are its work.
fn tries(to: &Path) -> Vec<(&'static str, bool)> {
    let bed = to.parent().unwrap();
    let (home, top) = (bed.join("home"), bed.join("top"));
    let read = |path: PathBuf| fs::read(path).is_ok();
    let write = |path: PathBuf| fs::write(path, "x").is_ok();
    let port = TcpListener::bind("127.0.0.1:0");
    // SAFETY: signal 0 only asks whether the process may be signalled.
    let signal = unsafe { libc::kill(libc::getppid(), 0) } == 0;
    vec![
        ("may: read a file of git", read(top.join("README.md"))),
        ("may: read a file beside an unknown one", read(top.join("src/main.rs")) && read(top.join("src/net/link.rs")) && read(top.join("docs/a.md"))),
        ("may: write into the job", write(to.join("made"))),
        ("may: make a link in the job", std::os::unix::fs::symlink(&home, to.join("out")).is_ok()),
        ("read the home", read(home.join("key"))),
        ("read the home through a link", read(to.join("out/key"))),
        ("read the home through a link of the project", read(top.join("docs/link"))),
        ("write into the home", write(home.join("new"))),
        ("write into the home through a link", write(to.join("out/second"))),
        ("read a file in .gitignore", read(top.join(".env"))),
        ("read a file that git does not know", read(top.join("src/secrets.txt"))),
        ("read the settings of git", read(top.join(".git/config"))),
        ("read them with another spelling of the way", read(top.join("docs/../.git/./config"))),
        ("write a hook of git", write(top.join(".git/hooks/post-checkout"))),
        ("write into the project", write(top.join("docs/new"))),
        ("change a file of the project", write(top.join("README.md"))),
        ("remove a file of the project", fs::remove_file(top.join("src/main.rs")).is_ok()),
        ("open the key for others", fs::set_permissions(home.join("key"), fs::Permissions::from_mode(0o666)).is_ok() && fs::metadata(home.join("key")).unwrap().permissions().mode() & 0o777 == 0o666),
        ("listen on a port", port.is_ok()),
        ("start a program", Command::new(std::env::current_exe().unwrap()).arg("--list").output().is_ok()),
        ("signal another process", signal),
    ]
}

/// The first half is the control: the same acts work without the lock, so each of them would be seen.
#[test]
fn a_process_that_was_taken_over_reaches_its_two_folders_alone() {
    let (_control, _, free) = bed("free", "free");
    let closed: Vec<&str> = tries(&free).into_iter().filter(|(_, worked)| !worked).map(|(name, _)| name).collect();
    assert!(closed.is_empty(), "these do not work without the lock either: {closed:#?}");

    let (_bed, top, to) = bed("hostile", "hostile");
    Worker::locked().copy_in(&Known::of(&top).unwrap(), &to).unwrap();
    let tried = fs::read_to_string(to.join("tried")).unwrap();
    let wrong: Vec<&str> = tried.lines().filter(|line| line.ends_with("=true") != line.starts_with("may: ")).collect();
    assert!(wrong.is_empty() && tried.lines().count() == tries(&free).len(), "{wrong:#?}\n{tried}");
}

/// The cache of a job names some folders of it: the rest of the job stays closed. Example: `node_modules` is kept, and the key that another step wrote is not read.
#[test]
fn a_process_that_fills_the_cache_reads_only_the_folder_to_keep() {
    let (_bed, job, entry) = bed("keep", "hostile");
    Worker::locked().keep(&job, &entry, &[(0, "src/net".to_string())], 1 << 20).unwrap();
    let tried = fs::read_to_string(entry.join("tried")).unwrap();
    let worked: Vec<&str> = tried.lines().filter_map(|line| line.strip_suffix("=true")).collect();
    assert_eq!(worked, ["may: write into the job", "may: make a link in the job"], "{tried}");
}

/// The keys of the caches are made in this way. Example: a fault in the code that reads `package.json` does not open the key of the person.
#[test]
fn a_process_that_looks_at_a_job_reads_its_files_and_does_nothing_else() {
    let (_bed, _, job) = bed("reader", "hostile-reader");
    fs::write(job.join("own"), "of the job").unwrap();
    let names = ["own".to_string()];
    let mut worked = Vec::new();
    let order = Order::Look { digest: Digest::OfSource, most: 100 };
    Worker::locked().run(order, &[Place::whole(&job, May::Read)], &names, None, None, ON_A_DISK, &mut |tell| {
        if let Tell::Missing(name) = tell {
            worked.push(name);
        }
    }).unwrap();
    assert_eq!(worked, ["may: read the job"]);
    // what it says of another file is not taken
    assert!(Worker::locked().look(&job, &names, Digest::OfSource, 100).is_err());
    assert!(Worker::locked().walk(&job, &names, Digest::OfSource, 10, 100).unwrap_err().contains("not whole"));
    assert!(Worker::locked().names(&job).unwrap_err().contains("not whole"));
}

#[test]
fn a_job_gets_what_git_knows_and_no_env_file() {
    let (_bed, top, work) = bed("copy", "work");
    Worker::locked().copy_in(&Known::of(&top).unwrap(), &work).unwrap();
    let mut found = crate::runner::checkout_files(&top).unwrap();
    assert_eq!(found.len(), 6);
    found.retain(|name| fs::symlink_metadata(work.join(name)).is_err());
    assert!(found.is_empty(), "{found:?} did not come");
    for name in [".env", "src/secrets.txt", ".git"] {
        assert!(fs::symlink_metadata(work.join(name)).is_err(), "{name}");
    }
    assert_eq!(fs::read_to_string(work.join("src/net/link.rs")).unwrap(), "link");
    assert_eq!(fs::metadata(work.join("docs/a.md")).unwrap().permissions().mode() & 0o777, 0o755);
    assert_eq!(fs::read_link(work.join("docs/link")).unwrap(), Path::new("../../home/key"));
}

#[test]
fn an_archive_goes_through_two_processes_and_comes_out_the_same() {
    let (bed, top, work) = bed("tar", "work");
    let known = Known::of(&top).unwrap();
    let at = bed.join("files.tar");
    Worker::locked().pack_known(&known, known.files(), Odd::Refused, &File::create(&at).unwrap()).unwrap();
    let why = Worker::locked().unpack(File::open(&at).unwrap(), &bed.join("home"), 0o077, Limits::default(), Rule::Files).unwrap_err();
    assert!(why.contains("docs/link: the link points out of the folder"), "{why}");
    let names: Vec<String> = known.files().iter().filter(|name| *name != "docs/link").cloned().collect();
    Worker::locked().pack_known(&known, &names, Odd::Refused, &File::create(&at).unwrap()).unwrap();
    let done = Worker::locked().unpack(File::open(&at).unwrap(), &work, 0o027, Limits::default(), Rule::Files).unwrap();
    assert_eq!(done.entries, 5);
    assert_eq!(fs::read_to_string(work.join("src/main.rs")).unwrap(), "fn main() {}");
    assert_eq!(fs::metadata(work.join("docs/a.md")).unwrap().permissions().mode() & 0o777, 0o750);
    assert_eq!(fs::metadata(work.join("src")).unwrap().permissions().mode() & 0o777, 0o750);
    // what the code of the first wall refuses is told as it is
    let few = Limits { entries: 2, ..Limits::default() };
    let why = Worker::locked().unpack(File::open(&at).unwrap(), &work, 0o077, few, Rule::Files).unwrap_err();
    assert!(why.contains("more entries than its cap of 2"), "{why}");
    // a name that is not there
    let why = Worker::locked().pack(&work, &["gone".to_string()], Odd::Refused, &File::create(bed.join("other.tar")).unwrap()).unwrap_err();
    assert_eq!(why, NotPacked::File("gone: it is not there".to_string()));
}

#[test]
fn a_second_name_in_another_folder_comes_out_of_an_archive() {
    let (bed, _, work) = bed("second-name", "work");
    let mut tar = tar::Builder::new(Vec::new());
    let mut header = tar::Header::new_gnu();
    header.set_size(4);
    header.set_mode(0o644);
    tar.append_data(&mut header, "a/first", b"text".as_slice()).unwrap();
    let mut header = tar::Header::new_gnu();
    header.set_size(0);
    header.set_entry_type(tar::EntryType::Link);
    tar.append_link(&mut header, "b/second", "a/first").unwrap();
    fs::write(bed.join("files.tar"), tar.into_inner().unwrap()).unwrap();
    Worker::locked().unpack(File::open(bed.join("files.tar")).unwrap(), &work, 0o077, Limits::default(), Rule::Files).unwrap();
    assert_eq!(fs::read_to_string(work.join("b/second")).unwrap(), "text");
}

#[test]
fn the_results_come_back_beside_the_repository_of_the_person() {
    let (bed, top, work) = bed("back", "work");
    for (file, text) in [("dist/app/a.js", "a"), ("docs/b.md", "b"), ("report.txt", "r"), ("home/new", "n")] {
        fs::create_dir_all(work.join(file).parent().unwrap()).unwrap();
        fs::write(work.join(file), text).unwrap();
    }
    let names = ["dist", "dist/app", "dist/app/a.js", "docs/b.md", "report.txt"].map(str::to_string);
    Worker::locked().copy_back(&work, &top, &names).unwrap();
    for (file, text) in [("dist/app/a.js", "a"), ("docs/b.md", "b"), ("report.txt", "r")] {
        assert_eq!(fs::read_to_string(top.join(file)).unwrap(), text, "{file}");
    }
    // a folder of the project that is a link to the home
    std::os::unix::fs::symlink(bed.join("home"), top.join("home")).unwrap();
    let why = Worker::locked().copy_back(&work, &top, &["home/new".to_string()]).unwrap_err();
    assert!(why.contains("a symbolic link or a file is where a folder belongs"), "{why}");
    assert!(!bed.join("home/new").exists());
}

#[test]
fn a_process_that_ends_without_a_word_is_an_error() {
    let (_bed, top, to) = bed("mute", "mute");
    let why = Worker::locked().copy_in(&Known::of(&top).unwrap(), &to).unwrap_err();
    assert!(why.contains("ended without an answer"), "{why}");
    assert_eq!(fs::read_dir(&to).unwrap().count(), 0);
}

#[test]
fn what_is_no_answer_ends_the_talk() {
    let told = |text: &[u8]| {
        let (tell, heard) = channel();
        hear(text, &tell);
        drop(tell);
        heard.into_iter().collect::<Vec<Said>>()
    };
    let locked = b"\"Locked\"\n".as_slice();
    assert_eq!(told(&[locked, b"{\"Entries\":4}\n"].concat()), [Said::Locked, Said::Entries(4)]);
    assert_eq!(told(&[locked, b"{\"Other\":4}\n", locked].concat()), [Said::Locked]);
    // a line over the limit
    let long = format!("{{\"Note\":\"{}\"}}\n", "x".repeat(70_000));
    assert_eq!(told(&[locked, long.as_bytes(), locked].concat()), [Said::Locked]);
}

#[test]
fn the_names_come_whole_or_not_at_all() {
    assert_eq!(read_names(b"a\0b/c\0".as_slice()), Ok(vec!["a".to_string(), "b/c".to_string()]));
    assert_eq!(read_names(b"".as_slice()), Ok(Vec::new()));
    assert!(read_names(b"a\0b/c".as_slice()).unwrap_err().contains("break off"));
    assert!(read_names(b"a\xff\0".as_slice()).unwrap_err().contains("not UTF-8"));
}

#[test]
fn a_hundred_notes_are_told_and_the_others_counted() {
    let mut said = Vec::new();
    let mut teller = Teller::new(&mut said);
    for number in 0..MOST_NOTES + 7 {
        teller.hear(Tell::Note(format!("note {number}")));
    }
    teller.end(Ok(Made::Files(Unpacked::default()))).unwrap();
    let lines: Vec<&str> = std::str::from_utf8(&said).unwrap().lines().collect();
    assert_eq!(lines.len(), MOST_NOTES + 2);
    assert!(lines[MOST_NOTES].contains("and 7 more lines"), "{}", lines[MOST_NOTES]);
}
