//! The four steps of the mail to the drive, for a server whose mail is set up: the order, the wait for the names of the domain, what a second run does
//! not repeat, and where a failure stops.

use std::cell::RefCell;

use crate::{
    admin_model::{Install, StepStatus},
    stalwart_flow::{run_storage, AppSteps, StorageRun, STORAGE_STEPS},
    stalwart_plan::{StepId, StepState},
    stalwart_server::Event,
    words::{Outcome, Words},
};

/// A server that writes down which orders it got.
struct Fake {
    log: RefCell<Vec<String>>,
    fail_on: Option<&'static str>,
}

impl Fake {
    fn new(fail_on: Option<&'static str>) -> Fake {
        Fake { log: RefCell::default(), fail_on }
    }

    fn calls(&self) -> Vec<String> {
        self.log.borrow().clone()
    }

    /// Whether the step may go on.
    fn note(&self, step: &'static str) -> Outcome<StepState> {
        self.log.borrow_mut().push(step.to_string());
        if self.fail_on == Some(step) { Err(Words::new("azworkspace-orders-refused")) } else { Ok(StepState::Changed) }
    }
}

struct App<'a> {
    server: &'a Fake,
    names: Outcome<Option<StepState>>,
    events: &'a RefCell<Vec<String>>,
}

impl AppSteps for App<'_> {
    fn deliver(&mut self) -> Outcome<StepState> {
        self.server.note("deliver")
    }

    fn names(&mut self) -> Outcome<Option<StepState>> {
        self.events.borrow_mut().push("names-asked".to_string());
        self.names.clone()
    }

    fn drive(&mut self) -> Outcome<StepState> {
        self.server.note("drive")
    }

    fn rules(&mut self) -> Outcome<StepState> {
        self.server.note("sync-rule")
    }
}

/// An install of a server whose seven steps are done and which has the four steps of the drive.
fn installed_with_storage() -> Install {
    let mut state = Install::default();
    for step in StepId::ALL {
        state.set(step, StepStatus::Done(StepState::Changed));
    }
    state.set_storage(true);
    state
}

/// Runs the four steps; `names` is asked for the zone.
fn run(server: &Fake, state: &mut Install, names: Outcome<Option<StepState>>) -> (Outcome<StorageRun>, Vec<String>) {
    let events = RefCell::new(Vec::new());
    let result = run_storage(state, &mut App { server, names, events: &events }, &mut |step, event| {
        let what = match event {
            Event::Started => "started",
            Event::Done(_) => "done",
            Event::Failed(_) => "failed",
        };
        events.borrow_mut().push(format!("{}:{what}", step.name()));
    });
    (result, events.into_inner())
}

#[test]
fn the_four_steps_run_in_order_and_each_is_told_before_and_after() {
    let server = Fake::new(None);
    let mut state = installed_with_storage();
    let (result, events) = run(&server, &mut state, Ok(Some(StepState::Unchanged)));
    assert_eq!(result, Ok(StorageRun::Done));
    assert_eq!(
        events,
        ["deliver:started", "deliver:done", "names:started", "names-asked", "names:done", "drive:started", "drive:done", "sync-rule:started", "sync-rule:done"]
    );
    assert_eq!(server.calls(), ["deliver", "drive", "sync-rule"], "the names are no order");
    assert!(STORAGE_STEPS.iter().all(|s| matches!(state.status(*s), StepStatus::Done(_))));
    assert_eq!(state.next_storage_step(), None);
}

#[test]
fn lines_that_are_not_all_there_stop_the_run_quietly_and_leave_the_rest_as_it_was() {
    let server = Fake::new(None);
    let mut state = installed_with_storage();
    let (result, events) = run(&server, &mut state, Ok(None));
    assert_eq!(result, Ok(StorageRun::WaitingForNames));
    assert_eq!(server.calls(), ["deliver"], "nothing of the drive was written yet");
    assert!(matches!(state.status(StepId::Deliver), StepStatus::Done(_)));
    for step in [StepId::Names, StepId::Drive, StepId::SyncRule] {
        assert_eq!(state.status(step), &StepStatus::Pending, "{step:?}");
    }
    assert_eq!(state.next_storage_step(), Some(StepId::Names));
    assert!(!events.iter().any(|e| e == "names:done" || e == "names:failed"), "{events:?}");
}

#[test]
fn a_second_run_after_the_names_are_there_does_not_repeat_the_step_that_is_done() {
    let server = Fake::new(None);
    let mut state = installed_with_storage();
    let _first = run(&server, &mut state, Ok(None));
    let (result, events) = run(&server, &mut state, Ok(Some(StepState::Changed)));
    assert_eq!(result, Ok(StorageRun::Done));
    assert_eq!(server.calls(), ["deliver", "drive", "sync-rule"], "deliver ran once, in the first run");
    assert!(!events.iter().any(|e| e.starts_with("deliver:")), "{events:?}");
    // a third run has nothing to do
    let (again, quiet) = run(&server, &mut state, Ok(None));
    assert_eq!((again, quiet.len()), (Ok(StorageRun::Done), 0));
    assert_eq!(server.calls().len(), 3);
    // asked to run them again it does all of them, so that the server gets the program of today
    state.storage_again();
    assert_eq!(state.next_storage_step(), Some(StepId::Deliver));
    let (all, _) = run(&server, &mut state, Ok(Some(StepState::Unchanged)));
    assert_eq!(all, Ok(StorageRun::Done));
    assert_eq!(server.calls()[3..], ["deliver", "drive", "sync-rule"]);
    // while one is open the others stay done, and an install without the drive gets no steps
    state.set(StepId::Drive, StepStatus::Pending);
    state.storage_again();
    assert!(matches!(state.status(StepId::Deliver), StepStatus::Done(_)));
    let mut without = Install::default();
    without.storage_again();
    assert!(!without.has_storage());
}

#[test]
fn a_step_that_fails_is_marked_with_its_words_and_the_later_ones_stay_pending() {
    let server = Fake::new(Some("drive"));
    let mut state = installed_with_storage();
    let (result, events) = run(&server, &mut state, Ok(Some(StepState::Unchanged)));
    assert!(result.is_err());
    assert!(matches!(state.status(StepId::Drive), StepStatus::Failed(_)));
    assert_eq!(state.status(StepId::SyncRule), &StepStatus::Pending);
    assert!(events.contains(&"drive:failed".to_string()), "{events:?}");
    assert_eq!(state.next_storage_step(), Some(StepId::Drive));
    // the run after the repair goes on at the failed step
    let server = Fake::new(None);
    state.reset_unfinished();
    let (result, _) = run(&server, &mut state, Ok(Some(StepState::Unchanged)));
    assert_eq!(result, Ok(StorageRun::Done));
    assert_eq!(server.calls(), ["drive", "sync-rule"]);
}

#[test]
fn a_zone_that_nobody_can_read_stops_the_run_before_the_server_hears_of_the_drive() {
    let server = Fake::new(None);
    let mut state = installed_with_storage();
    let (result, _) = run(&server, &mut state, Err(Words::new("azworkspace-dns-unreachable")));
    assert_eq!(result.unwrap_err().key, "azworkspace-dns-unreachable");
    assert!(matches!(state.status(StepId::Names), StepStatus::Failed(_)));
    assert_eq!((state.status(StepId::Drive), server.calls()), (&StepStatus::Pending, vec!["deliver".to_string()]));
    assert_eq!(&StepId::FLOW[7..], &STORAGE_STEPS);
}

#[test]
fn the_four_steps_are_part_of_an_install_only_when_the_drive_is_set() {
    let mut state = Install::default();
    assert!(!state.has_storage());
    assert_eq!(state.next_storage_step(), None);
    state.set_storage(true);
    assert!(state.has_storage());
    assert_eq!(state.steps.len(), 11);
    assert_eq!(state.next_storage_step(), Some(StepId::Deliver));
    // asking twice adds nothing
    state.set_storage(true);
    assert_eq!(state.steps.len(), 11);
    // the mail install is finished whatever the drive steps say
    for step in StepId::ALL {
        state.set(step, StepStatus::Done(StepState::Changed));
    }
    assert!(state.finished(), "the seven steps decide whether the mail is installed");
    assert_eq!(state.next_storage_step(), Some(StepId::Deliver));
    state.set_storage(false);
    assert!(!state.has_storage());
    assert_eq!(state.steps.len(), 7);
}
