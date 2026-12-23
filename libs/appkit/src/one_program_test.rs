use azul_storage::testing::TempDir;

use super::*;

const SOON: Duration = Duration::from_millis(200);

#[test]
fn a_second_program_asks_the_first_and_does_not_get_the_folder() {
    let dir = TempDir::new("one-program");
    let Start::First(first) = begin(&dir.0, "chat") else { panic!("nobody has it") };
    assert!(!first.is_asked());
    std::thread::scope(|scope| {
        let second = scope.spawn(|| begin(&dir.0, "chat"));
        while !first.is_asked() {
            std::thread::sleep(LOOK);
        }
        assert!(matches!(second.join().unwrap(), Start::IsOpen));
    });
    assert!(!first.is_asked(), "it is asked once");
}

#[test]
fn a_program_that_does_not_answer_is_told_and_the_question_is_taken_back() {
    let dir = TempDir::new("one-program-hangs");
    let Start::First(first) = begin(&dir.0, "chat") else { panic!("nobody has it") };
    assert!(matches!(begin_within(&dir.0, "chat", SOON), Start::Hangs));
    assert!(!first.is_asked());
}

#[test]
fn another_app_and_the_next_start_get_the_folder() {
    let dir = TempDir::new("one-program-next");
    let Start::First(first) = begin(&dir.0, "chat") else { panic!("nobody has it") };
    assert!(matches!(begin_within(&dir.0, "meet", SOON), Start::First(_)), "each app has its own files there");
    // the program is ended while it is asked
    std::fs::write(&first.question, "").unwrap();
    drop(first);
    let Start::First(next) = begin(&dir.0, "chat") else { panic!("it is free again") };
    assert!(!next.is_asked(), "the question went to the one before");
}

#[test]
fn a_program_that_ends_while_it_is_asked_leaves_the_folder() {
    let dir = TempDir::new("one-program-ends");
    let Start::First(first) = begin(&dir.0, "chat") else { panic!("nobody has it") };
    std::thread::scope(|scope| {
        let second = scope.spawn(|| begin(&dir.0, "chat"));
        while !first.question.exists() {
            std::thread::sleep(LOOK);
        }
        drop(first);
        assert!(matches!(second.join().unwrap(), Start::First(_)));
    });
}
