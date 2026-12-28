use super::*;

#[test]
fn this_process_is_the_same_at_every_question() {
    let here = Process::here().unwrap();
    assert_eq!(here.number, std::process::id());
    assert_eq!(here.now(), Alive::Same);
    assert_eq!(Process::parse(&here.text()), Ok(here));
}

/// What a restart does: the number is in use again, by another program.
#[test]
fn a_number_that_another_process_has_now_is_a_process_that_is_gone() {
    let here = Process::here().unwrap();
    let earlier = Process { since: format!("{}0", here.since), ..here };
    assert_eq!(earlier.now(), Alive::Gone);
}

#[test]
fn a_process_that_ended_is_gone_and_no_answer_is_its_own_answer() {
    // a program that every system has; the handle of the child is closed before the question
    let mut child = std::process::Command::new(if cfg!(windows) { "whoami" } else { "true" }).stdout(std::process::Stdio::null()).spawn().unwrap();
    let number = child.id();
    child.wait().unwrap();
    drop(child);
    let ended = Process { number, since: "1".to_string() };
    assert_eq!(ended.now(), Alive::Gone);
    assert_eq!(ended.against(Born::NoProcess), Alive::Gone);
    assert_eq!(ended.against(Born::NotKnown("denied".to_string())), Alive::NotKnown("denied".to_string()));
}

#[test]
fn a_number_without_a_start_names_nobody() {
    for text in ["", "12", "12 ", "x 1", "12 1 2", "-1 5"] {
        assert!(Process::parse(text).is_err(), "{text:?}");
    }
}

#[test]
fn a_note_that_is_missing_and_one_that_cannot_be_read_are_two_answers() {
    let folder = crate::scratch::Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-process-note-{}", std::process::id())));
    std::fs::create_dir_all(&*folder).unwrap();
    let file = folder.join("run.pid");
    assert_eq!(note_in(&file), Note::NotThere);
    std::fs::write(&file, "").unwrap();
    assert_eq!(note_in(&file), Note::NotThere, "it is being written");
    std::fs::write(&file, "77").unwrap();
    assert!(matches!(note_in(&file), Note::NotKnown(_)));
    assert!(matches!(note_in(&folder), Note::NotKnown(_)), "a folder is no note");
    let here = Process::here().unwrap();
    std::fs::write(&file, here.text()).unwrap();
    assert_eq!(note_in(&file), Note::Named(here));
}
