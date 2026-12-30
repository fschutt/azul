use super::*;

#[test]
fn a_reader_that_panics_is_a_refusal_and_the_next_file_is_read() {
    let cut = read(vec![1, 2, 3], 3, |bytes| bytes[5]);
    assert_eq!(cut, Err(Refusal::Unreadable(STOPPED.to_string())));
    assert_eq!(read(vec![1, 2, 3], 3, |bytes| bytes.len()), Ok(3));
}

#[test]
fn a_reader_does_not_run_on_the_thread_of_the_caller() {
    // in a shipped build the thread of a reader that panics sleeps for ever: it must not be the one of the window
    let caller = std::thread::current().id();
    assert_ne!(read(Vec::new(), 0, |_| std::thread::current().id()), Ok(caller));
}
