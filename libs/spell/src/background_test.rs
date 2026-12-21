use super::*;
use std::time::Duration;

#[test]
fn an_answer_comes_once() {
    let (go, wait) = channel::<()>();
    let mut job = in_background(move || {
        let _ = wait.recv();
        Ok(crate::testkit::german())
    });
    assert!(job.poll().is_none(), "the job still waits");
    go.send(()).expect("the job is there");
    let dictionary = loop {
        if let Some(answer) = job.poll() {
            break answer.expect("a dictionary");
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    assert_eq!(dictionary.lang(), "de_DE");
    assert!(job.poll().is_none());
}

#[test]
fn a_job_that_fails_or_dies_is_an_error() {
    let job = in_background(|| Err::<(), _>(SpellError::NotInstalled));
    assert_eq!(job.wait(), Err(SpellError::NotInstalled));
    let job = in_background(|| -> Result<(), SpellError> { panic!("a job that dies (this line is expected)") });
    assert_eq!(job.wait(), Err(GONE));
}
