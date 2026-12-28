use azworkspace_core::{limits::Limits, networks_sample::sample_with_networks, words::Words};

use super::*;
use crate::{
    ws::Services,
    ws_jobs::{self, WsResult},
    ws_requests_work::Did,
};

/// Takes `answer` as the window does, and then every answer of what follows from it.
fn to_the_end(ws: &mut Ws, answer: Answer) {
    ws.running = 1;
    let mut answers = vec![WsResult::Requests(Box::new(answer))];
    while let Some(answer) = answers.pop() {
        ws.running -= 1;
        let next = ws_jobs::settle(ws, answer);
        ws.running += next.jobs.len();
        let limits = ws.limits.clone();
        answers.extend(next.jobs.into_iter().map(|job| ws_jobs::run(job, &limits)));
        assert_eq!(ws.running, answers.len(), "what is counted is what still answers");
    }
}

/// An approval looks at the servers and at the folder again. Both were counted twice, and the window never believed that they were over.
#[test]
fn what_follows_an_answer_is_counted_once() {
    let _words = crate::l10n::in_english();
    let approved = Did { host: "new.example.org".to_string(), hosts: vec!["new.example.org".to_string()], site: "New".to_string(), version: 1, approved: true, delivery: Some(azworkspace_core::pages_backend_fake::answered(&["a"], &[], &[])), network: Some("main".to_string()), sender: None, unsaid: false, ended: false, trouble: None };
    for result in [Ok(Box::new(approved)), Err(Words::new("azworkspace-requests-err-other").arg("why", "x"))] {
        let mut ws = Ws::with(std::path::PathBuf::from("/azworkspace-test-nothing-is-written-here"), sample_with_networks(), Limits::default(), Services::sample(), None);
        to_the_end(&mut ws, Answer::Did { id: None, result });
        assert_eq!(ws.running, 0);
    }
}
