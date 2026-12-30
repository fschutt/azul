use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;

/// Runs `lasts` steps and is gone after that.
struct Fake {
    name: &'static str,
    lasts: usize,
    ran: AtomicUsize,
}

fn fake(name: &'static str, lasts: usize) -> Fake {
    Fake { name, lasts, ran: AtomicUsize::new(0) }
}

impl Runner for Fake {
    fn name(&self) -> &str {
        self.name
    }

    fn run(&self, _step: usize, command: &str) -> Result<Outcome, Gone> {
        if self.ran.fetch_add(1, Ordering::SeqCst) >= self.lasts {
            return Err(Gone { what: "unplugged".to_string(), job: None });
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
        Ok(Outcome { job: None, passed: true, millis: 5, ending: command.to_string() })
    }

    fn why(&self, gone: &Gone) -> Option<String> {
        Some(format!("{} was {}", self.name, gone.what))
    }
}

fn steps(count: usize) -> Vec<String> {
    (0..count).map(|n| format!("step {n}")).collect()
}

#[test]
fn every_step_runs_once_and_comes_back_in_order() {
    let runners = [fake("a", 100), fake("b", 100)];
    let steps = steps(7);
    let outcomes = spread(&runners, 1, &steps, |_| {});
    let endings: Vec<&str> = outcomes.iter().map(|o| o.ending.as_str()).collect();
    assert_eq!(endings, steps);
    let ran: usize = runners.iter().map(|r| r.ran.load(Ordering::SeqCst)).sum();
    assert_eq!(ran, 7);
}

#[test]
fn the_step_of_a_runner_that_drops_out_runs_elsewhere() {
    let runners = [fake("drops", 1), fake("stays", 100)];
    let mut lost = Vec::new();
    let outcomes = spread(&runners, 1, &steps(6), |event| {
        if let Event::Lost { runner, .. } = event {
            lost.push(runner.to_string());
        }
    });
    assert!(outcomes.iter().all(|o| o.passed));
    assert!(lost.len() <= 1 && lost.iter().all(|r| r == "drops"), "{lost:?}");
}

#[test]
fn a_lost_runner_is_asked_why_once() {
    let runners = [fake("drops", 0), fake("stays", 100)];
    let mut why = Vec::new();
    // two slots each: both slots of the lost runner may fail
    let outcomes = spread(&runners, 2, &steps(8), |event| {
        if let Event::Why { why: reason, .. } = event {
            why.push(reason.clone());
        }
    });
    assert!(outcomes.iter().all(|o| o.passed));
    assert!(why.len() <= 1 && why.iter().all(|w| w == "drops was unplugged"), "{why:?}");
}

#[test]
fn with_no_runner_left_the_rest_fails() {
    let runners = [fake("a", 2)];
    let outcomes = spread(&runners, 1, &steps(4), |_| {});
    assert_eq!(outcomes.iter().filter(|o| o.passed).count(), 2);
    assert_eq!(outcomes[3].ending, "no node left");
}

/// A runner with a list of programs: it takes a `@linux` step whose program is on it, and every other step.
struct Listing {
    name: &'static str,
    list: BTreeSet<String>,
    kvm: bool,
    ran: Mutex<Vec<String>>,
}

fn listing(name: &'static str, programs: &[&str]) -> Listing {
    Listing { name, list: programs.iter().map(|p| p.to_string()).collect(), kvm: false, ran: Mutex::new(Vec::new()) }
}

fn with_kvm(name: &'static str, programs: &[&str]) -> Listing {
    Listing { kvm: true, ..listing(name, programs) }
}

impl Runner for Listing {
    fn name(&self) -> &str {
        self.name
    }

    fn run(&self, _step: usize, command: &str) -> Result<Outcome, Gone> {
        self.ran.lock().unwrap().push(command.to_string());
        std::thread::sleep(std::time::Duration::from_millis(5));
        Ok(Outcome { job: None, passed: true, millis: 5, ending: command.to_string() })
    }

    fn takes(&self, line: &str) -> bool {
        !unlisted(&self.list, line) && !lacks_device(self.kvm, line)
    }
}

#[test]
fn a_linux_step_runs_on_the_runner_that_lists_its_program_and_the_other_steps_run_anywhere() {
    let runners = [listing("plain", &[]), listing("lists", &["qemu-img"])];
    let steps: Vec<String> = ["@linux qemu-img info a", "echo 1", "@linux --timeout 9 qemu-img info b", "echo 2", "echo 3"].iter().map(|s| s.to_string()).collect();
    let outcomes = spread(&runners, 2, &steps, |_| {});
    assert!(outcomes.iter().all(|o| o.passed), "{outcomes:?}");
    let endings: Vec<&str> = outcomes.iter().map(|o| o.ending.as_str()).collect();
    assert_eq!(endings, steps);
    let on_plain = runners[0].ran.lock().unwrap().clone();
    assert!(on_plain.iter().all(|s| !s.starts_with("@linux")), "{on_plain:?}");
    let on_lists = runners[1].ran.lock().unwrap().clone();
    assert_eq!(on_lists.iter().filter(|s| s.starts_with("@linux")).count(), 2, "{on_lists:?}");
}

#[test]
fn a_linux_step_whose_program_every_runner_leaves_off_its_list_ends_with_the_line_to_type_and_the_other_steps_still_run() {
    let runners = [listing("plain", &[]), listing("other", &["qemu-nbd"])];
    let steps: Vec<String> = ["echo 1", "@linux qemu-img info a", "echo 2"].iter().map(|s| s.to_string()).collect();
    let outcomes = spread(&runners, 1, &steps, |_| {});
    assert_eq!(outcomes.iter().map(|o| o.passed).collect::<Vec<_>>(), [true, false, true]);
    assert_eq!(outcomes[1].ending, crate::native_linux::split_note("qemu-img"));
    assert!(outcomes[1].ending.ends_with("azci native allow linux qemu-img --repo OWNER/NAME"), "{}", outcomes[1].ending);
}

#[test]
fn a_step_counts_as_unlisted_when_it_is_a_linux_step_of_a_program_off_the_list() {
    let list: BTreeSet<String> = ["qemu-img".to_string()].into();
    assert!(!unlisted(&list, "@linux qemu-img info x"));
    assert!(!unlisted(&list, "@linux --until-line ok --timeout 5 qemu-img info x"));
    assert!(unlisted(&list, "@linux qemu-nbd -c x"));
    assert!(!unlisted(&list, "echo @linux qemu-nbd"));
    assert!(!unlisted(&list, "cargo test"));
    // a step that fails to parse is left to the node, which says what is wrong with it
    assert!(!unlisted(&list, "@linux $PROGRAM x"));
    assert!(unlisted(&BTreeSet::new(), "@linux qemu-img info x"));
}

#[test]
fn a_step_that_starts_a_guest_runs_on_the_runner_with_the_device_and_the_other_steps_run_anywhere() {
    let runners = [listing("vps", &["qemu-system-x86_64"]), with_kvm("box", &["qemu-system-x86_64"])];
    let steps: Vec<String> = ["echo 1", "@linux qemu-system-x86_64 -cdrom azci.iso -m 1G", "echo 2", "echo 3"].iter().map(|s| s.to_string()).collect();
    let outcomes = spread(&runners, 2, &steps, |_| {});
    assert!(outcomes.iter().all(|o| o.passed), "{outcomes:?}");
    assert!(runners[0].ran.lock().unwrap().iter().all(|s| !s.contains("-cdrom")), "the vps took the guest");
    assert_eq!(runners[1].ran.lock().unwrap().iter().filter(|s| s.contains("-cdrom")).count(), 1);
}

#[test]
fn a_guest_step_that_no_runner_can_take_ends_with_the_device_and_the_line_to_type() {
    let runners = [listing("vps1", &["qemu-system-x86_64"]), listing("vps2", &[])];
    let steps: Vec<String> = ["@linux qemu-system-x86_64 -cdrom azci.iso", "echo 1"].iter().map(|s| s.to_string()).collect();
    let outcomes = spread(&runners, 1, &steps, |_| {});
    assert_eq!(outcomes.iter().map(|o| o.passed).collect::<Vec<_>>(), [false, true]);
    let ending = &outcomes[0].ending;
    assert!(ending.starts_with("no runner has /dev/kvm"), "{ending}");
    assert!(ending.contains("azci kvm test"), "{ending}");
    assert!(ending.ends_with("azci native allow linux qemu-system-x86_64 --repo OWNER/NAME"), "{ending}");
}

#[test]
fn a_runner_lacks_the_device_for_a_line_that_starts_a_guest_only() {
    assert!(lacks_device(false, "qemu-system-x86_64 -enable-kvm -m 1G disk.img"));
    assert!(lacks_device(false, "@linux qemu-system-x86_64 -cdrom azci.iso"));
    assert!(!lacks_device(true, "@linux qemu-system-x86_64 -cdrom azci.iso"));
    assert!(!lacks_device(false, "@linux qemu-img info a"));
    assert!(!lacks_device(false, "cargo test"));
}

