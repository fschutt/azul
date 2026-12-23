use azul_storage::testing::TempDir;

use super::*;

const SOON: Duration = Duration::from_millis(200);

fn first_of(dir: &TempDir, app: &str) -> Holder {
    match begin_within(&dir.0, app, "", SOON) {
        Start::First(holder) => holder,
        other => panic!("nobody has it: {other:?}"),
    }
}

/// Waits until somebody asks, and answers.
fn answer(first: &Holder) -> Vec<Asked> {
    loop {
        let asked = first.asked();
        if !asked.is_empty() {
            return asked;
        }
        std::thread::sleep(LOOK);
    }
}

fn wish(text: &str) -> Asked {
    Asked::Wish(text.to_string())
}

/// The question of another program, as it lies there.
fn put(dir: &TempDir, app: &str, id: u32, text: &[u8]) -> PathBuf {
    let path = dir.0.join(format!(".{app}.to-front-{id}"));
    std::fs::write(&path, text).unwrap();
    path
}

fn left(dir: &TempDir) -> Vec<std::ffi::OsString> {
    let mut names: Vec<_> = std::fs::read_dir(&dir.0).unwrap().map(|entry| entry.unwrap().file_name()).collect();
    names.sort();
    names
}

#[test]
fn a_second_program_asks_the_first_and_does_not_get_the_folder() {
    let dir = TempDir::new("one-program");
    let first = first_of(&dir, "chat");
    assert_eq!(first.asked(), []);
    std::thread::scope(|scope| {
        let second = scope.spawn(|| begin(&dir.0, "chat"));
        assert_eq!(answer(&first), [Asked::Front]);
        assert!(matches!(second.join().unwrap(), Start::IsOpen));
    });
    assert_eq!(first.asked(), [], "it is asked once");
}

#[test]
fn a_program_that_does_not_answer_is_told_and_the_question_is_taken_back() {
    let dir = TempDir::new("one-program-hangs");
    let first = first_of(&dir, "chat");
    assert!(matches!(begin_within(&dir.0, "chat", "deploy", SOON), Start::Hangs));
    assert_eq!(first.asked(), []);
    // a wish with no room is not cut: its program hears that nobody took it
    assert!(matches!(begin_within(&dir.0, "chat", &"a".repeat(WISH_MAX + 1), SOON), Start::Hangs));
    assert_eq!((first.asked(), left(&dir).len()), (Vec::new(), 1));
}

#[test]
fn another_app_has_its_own_files_there() {
    let dir = TempDir::new("one-program-next");
    let chat = first_of(&dir, "chat");
    let meet = first_of(&dir, "meet");
    put(&dir, "chat", 7, b"a");
    assert_eq!((meet.asked(), chat.asked()), (Vec::new(), vec![wish("a")]));
}

/// The program that is asked ends at that moment: whoever gets the folder next does what the others still wait for.
#[test]
fn the_next_program_answers_whoever_still_waits_and_forgets_the_rest() {
    let dir = TempDir::new("one-program-waits");
    let first = first_of(&dir, "chat");
    put(&dir, "chat", 7, b"deploy");
    let old = put(&dir, "chat", 8, b"old");
    File::options().write(true).open(&old).unwrap().set_modified(SystemTime::now() - FORGOTTEN * 2).unwrap();
    drop(first);
    assert_eq!(first_of(&dir, "chat").asked(), [wish("deploy")]);
}

#[test]
fn a_program_that_ends_while_it_is_asked_leaves_the_folder() {
    let dir = TempDir::new("one-program-ends");
    let first = first_of(&dir, "chat");
    std::thread::scope(|scope| {
        let second = scope.spawn(|| begin(&dir.0, "chat"));
        while !first.questions.own().exists() {
            std::thread::sleep(LOOK);
        }
        drop(first);
        let Start::First(next) = second.join().unwrap() else { panic!("the folder is free") };
        assert_eq!(next.asked(), [], "it does not ask itself");
    });
}

#[test]
fn the_first_program_gets_what_the_second_one_was_started_for() {
    let dir = TempDir::new("one-program-wish");
    let first = first_of(&dir, "workspace");
    let text = "deploy\n/home/ada/Caf\u{e9} ";
    std::thread::scope(|scope| {
        let second = scope.spawn(|| begin_with(&dir.0, "workspace", text));
        assert_eq!(answer(&first), [wish(text)]);
        assert!(matches!(second.join().unwrap(), Start::IsOpen));
    });
    assert_eq!(left(&dir), [".workspace.lock"], "nothing else stays in the folder");
}

/// The order that waits is not written over by a program that is started for nothing.
#[test]
fn every_program_that_asks_has_a_question_of_its_own() {
    let dir = TempDir::new("one-program-many");
    let first = first_of(&dir, "workspace");
    let order = put(&dir, "workspace", 7, b"deploy\n/a");
    File::options().write(true).open(&order).unwrap().set_modified(SystemTime::now() - Duration::from_secs(2)).unwrap();
    put(&dir, "workspace", 8, b"");
    assert_eq!(first.asked(), [wish("deploy\n/a"), Asked::Front]);
}

#[test]
fn what_is_no_question_of_a_program_is_left_alone_or_does_nothing() {
    let dir = TempDir::new("one-program-foreign");
    let first = first_of(&dir, "workspace");
    std::fs::create_dir(dir.0.join(".workspace.to-front-9")).unwrap();
    for name in [".workspace.to-front-", ".workspace.to-front-12.new", ".workspace.to-front-x"] {
        std::fs::write(dir.0.join(name), "a").unwrap();
    }
    put(&dir, "workspace", 7, &[0xff, 0xfe]);
    assert_eq!(first.asked(), []);
    assert_eq!(left(&dir).len(), 5, "the lock and the four that are none of ours");
}

/// A file that is a line of another program (a pipe) would hold up the window that reads it.
#[cfg(unix)]
#[test]
fn a_link_is_not_followed() {
    let dir = TempDir::new("one-program-link");
    let first = first_of(&dir, "workspace");
    let far = dir.0.join("far");
    std::fs::write(&far, "deploy\n/a").unwrap();
    std::os::unix::fs::symlink(&far, dir.0.join(".workspace.to-front-7")).unwrap();
    assert_eq!(first.asked(), []);
    assert!(far.exists());
}
