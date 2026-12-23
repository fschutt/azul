use azworkspace_core::{admin_model::sample, limits::Limits};

use super::*;
use crate::{
    ws::Services,
    ws_actions::{work, Effect},
    ws_jobs::releases_job,
    ws_login::Stop,
    ws_sshagent::RunningAgent,
};

fn window() -> Ws {
    Ws::with(std::path::PathBuf::from("/azworkspace-test-nothing-is-written-here"), sample(), Limits::default(), Services::sample(), None)
}

/// A press of a button: the job is counted, and it goes to its thread with a claim.
fn pressed(ws: &mut Ws) -> Claim {
    let job = releases_job(ws);
    let mut out: Vec<Effect> = Vec::new();
    work(ws, "azworkspace-busy-versions", job, &mut out);
    let Some(Effect::Job(job)) = out.pop() else { panic!("a job") };
    ws.claim_for(&job).expect("the window waits for it")
}

#[test]
fn the_window_is_busy_as_long_as_a_job_lives() {
    let mut ws = window();
    let (first, second) = (pressed(&mut ws), pressed(&mut ws));
    assert_eq!((ws.running, ws.busy.is_some()), (2, true));
    drop(first);
    ws.one_less();
    assert_eq!((ws.recount(&[]), ws.running), (Counted::Right, 1));
    drop(second);
    ws.one_less();
    assert_eq!((ws.recount(&[]), ws.running, ws.busy.is_none()), (Counted::Right, 0, true));
}

/// A thread that ended without its last word left the window busy for ever: no button worked, and it did not close by itself.
#[test]
fn work_that_ends_without_a_word_is_told_and_the_buttons_work_again() {
    let mut ws = window();
    let lost = pressed(&mut ws);
    ws.holds = true;
    assert_eq!(ws.miss_lost_work(1), Counted::Right, "it still runs");
    drop(lost);
    assert_eq!(ws.miss_lost_work(2), Counted::Lost);
    assert_eq!((ws.running, ws.holds, ws.busy.is_none()), (0, false, true));
    assert_eq!(ws.notice.as_ref().map(|words| words.key.as_str()), Some("azworkspace-work-lost"));
    ws.notice = None;
    assert_eq!((ws.miss_lost_work(3), ws.notice.is_none()), (Counted::Right, true), "once");
}

/// "Cancel" on the sign-in page: the thread may wait for the system for minutes, and the page is free at once.
#[test]
fn nobody_waits_for_work_that_was_stopped() {
    let mut ws = window();
    let stop = Stop::default();
    let claim = ws.claims.give(Some(stop.clone()));
    ws.running = 1;
    assert_eq!(ws.recount(&[]), Counted::Right);
    stop.now();
    ws.one_less();
    assert_eq!((ws.recount(&[]), ws.running), (Counted::Right, 0));
    drop(claim);
    assert_eq!((ws.recount(&[]), ws.running), (Counted::Right, 0));
}

/// "Restart", then the look at the server: the buttons were grey, and the foot said nothing.
#[test]
fn the_foot_keeps_its_words_until_nothing_follows() {
    let mut ws = window();
    let look = releases_job(&ws);
    ws.busy = Some(crate::ws::Busy { words: Words::new("azworkspace-busy-versions") });
    ws.waits_for(&look, None);
    // the restart would stop in the middle, the look after it would not
    ws.holds = true;
    ws.last_word();
    ws.waits_for_all(std::slice::from_ref(&look));
    assert_eq!((ws.running, ws.busy.is_some(), ws.holds), (1, true, false));
    ws.last_word();
    ws.waits_for_all(&[]);
    assert_eq!((ws.running, ws.busy.is_some()), (0, false));
}

/// The timer looks at the domains: "Work is still running" stood over the window that somebody closed.
#[test]
fn a_look_of_the_timer_does_not_hold_the_window() {
    let mut ws = window();
    let env = crate::ws_buy::env(&ws);
    ws.waits_for(&WsJob::Buy(Box::new(crate::ws_buy_jobs::Job::Look { env })), None);
    assert_eq!((ws.running, ws.holds), (1, false));
}

/// The agent of the keys lives as long as the window: the window waits until it has started, and one that could not start ends its job too.
#[test]
fn the_agent_is_waited_for_until_it_has_started() {
    let agent = |answer| WsResult::Ssh(Box::new(SshAnswer::Agent(answer)));
    let started = agent(AgentAnswer::Started(RunningAgent { socket: std::path::PathBuf::from("s"), keys: 1, #[cfg(unix)] control: None }));
    let mut claim = Some(Claim::default());
    assert!(matches!(on_the_way(&started, &mut claim), Word::Last(_)) && claim.is_none());
    assert!(matches!(at_the_end(claim), Word::Quiet), "its end is no end of work");
    let mut claim = Some(Claim::default());
    assert!(matches!(on_the_way(&WsResult::Saved(Ok(())), &mut claim), Word::Step));
    assert!(matches!(at_the_end(claim), Word::Last(_)));
}

/// What a screen starts while an answer is put in is counted by the one that starts it, not twice.
#[test]
fn work_that_follows_an_answer_is_counted_once() {
    let mut ws = window();
    ws.running = 1;
    let jobs = ws.uncounted(|ws| {
        let job = releases_job(ws);
        let mut out = Vec::new();
        work(ws, "azworkspace-busy-versions", job, &mut out);
        out.into_iter().filter_map(|effect| if let Effect::Job(job) = effect { Some(*job) } else { None }).collect::<Vec<_>>()
    });
    assert_eq!((jobs.len(), ws.running), (1, 1));
    ws.waits_for_all(&jobs);
    assert_eq!(ws.running, 2);
    // a save runs beside the window
    ws.waits_for_all(&[WsJob::Save { dir: std::path::PathBuf::from("/x"), workspace: Box::new(sample()), team: crate::ws_jobs::TeamSave::Leave }]);
    assert_eq!(ws.running, 2);
}
