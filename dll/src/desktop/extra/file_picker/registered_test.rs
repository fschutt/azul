//! The talk with a registered picker. The picker is a shell script here.

use std::time::{Duration, Instant};

use azul_layout::desktop::file_picker::PickOp;

use super::*;

fn picker(script: &str) -> Registration {
    Registration {
        provider: "Test".to_string(),
        exec: "/bin/sh".into(),
        args: vec!["-c".to_string(), script.to_string()],
        modes: vec!["open".to_string()],
    }
}

fn request() -> PickRequest {
    PickRequest {
        op: PickOp::Open,
        title: "Insert \"picture\"".to_string(),
        default_location: None,
        filters: Vec::new(),
    }
}

fn answer_of(script: &str) -> PickAnswer {
    let pending = ask(&picker(script), &request());
    let until = Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(answer) = pending.poll() {
            return answer;
        }
        assert!(Instant::now() < until, "no answer in 20 s");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn the_picker_reads_the_request_and_its_answer_is_found_among_its_other_lines() {
    // the script answers with a path only when the title came in whole
    let script = r#"read line
echo AZDRIVE_READY
case "$line" in
  *'"title":"Insert \"picture\""'*) echo 'AZPICK {"v":1,"status":"selected","items":[{"path":"/p/a.png"}]}';;
  *) echo 'AZPICK {"v":1,"status":"cancelled"}';;
esac"#;
    assert_eq!(answer_of(script), PickAnswer::Selected(vec!["/p/a.png".to_string()]));
}

#[test]
fn a_picker_that_ends_or_is_not_there_gives_no_usable_answer() {
    assert!(matches!(answer_of("echo starting; exit 1"), PickAnswer::Unusable(_)));
    let missing = Registration {
        exec: "/azul-no-such-picker".into(),
        ..picker("")
    };
    assert!(matches!(ask(&missing, &request()).poll(), Some(PickAnswer::Unusable(_))));
}

#[test]
fn a_request_that_is_gone_ends_its_picker() {
    let began = Instant::now();
    drop(ask(&picker("exec sleep 60"), &request()));
    assert!(began.elapsed() < Duration::from_secs(20), "{:?}", began.elapsed());
}
