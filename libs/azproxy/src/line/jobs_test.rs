use std::{
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc, Condvar,
    },
    thread,
    time::Instant,
};

use super::*;

#[derive(Default)]
struct Gate(Mutex<bool>, Condvar);

impl Gate {
    fn wait(&self) {
        let mut open = self.0.lock().unwrap();
        while !*open {
            open = self.1.wait(open).unwrap();
        }
    }
    fn open(&self) {
        *self.0.lock().unwrap() = true;
        self.1.notify_all();
    }
}

fn until(what: &str, check: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(20);
    while !check() {
        assert!(Instant::now() < end, "{what}");
        thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn a_site_that_floods_waits_for_itself_and_the_others_get_their_turn() {
    let jobs = Jobs::new(Most { running: 4, of_site: 3, waiting: 50 });
    let (loud, quiet): (Arc<str>, Arc<str>) = ("loud".into(), "quiet".into());
    let gate = Arc::new(Gate::default());
    let done = Arc::new(AtomicUsize::new(0));
    let job = || -> Job {
        let (gate, done) = (Arc::clone(&gate), Arc::clone(&done));
        Box::new(move || {
            gate.wait();
            done.fetch_add(1, Ordering::SeqCst);
        })
    };
    let taken = (0..100).filter(|_| jobs.run(&loud, job())).count();
    assert_eq!((taken, jobs.running()), (53, 3));
    // The fourth place is free for another site.
    let (tell, told) = mpsc::channel();
    assert!(jobs.run(&quiet, Box::new(move || tell.send(()).unwrap())));
    told.recv_timeout(Duration::from_secs(20)).unwrap();
    gate.open();
    until("all done", || done.load(Ordering::SeqCst) == 53 && jobs.running() == 0);
    assert!(jobs.state().sites.is_empty());
}

#[test]
fn sites_that_wait_take_turns() {
    let jobs = Jobs::new(Most { running: 1, of_site: 1, waiting: 50 });
    let gate = Arc::new(Gate::default());
    let order = Arc::new(Mutex::new(Vec::new()));
    let names: Vec<Arc<str>> = vec!["a".into(), "b".into(), "c".into()];
    let first = Arc::clone(&gate);
    assert!(jobs.run(&names[0], Box::new(move || first.wait())));
    for name in &names {
        for _ in 0..3 {
            let (order, own) = (Arc::clone(&order), Arc::clone(name));
            assert!(jobs.run(name, Box::new(move || order.lock().unwrap().push(own))));
        }
    }
    gate.open();
    until("all ran", || order.lock().unwrap().len() == 9);
    let order: Vec<String> = order.lock().unwrap().iter().map(ToString::to_string).collect();
    assert_eq!(order.concat(), "abcabcabc");
}

#[test]
fn a_job_that_panics_gives_its_place_back() {
    let jobs = Jobs::new(Most { running: 1, of_site: 1, waiting: 5 });
    let site: Arc<str> = "a".into();
    assert!(jobs.run(&site, Box::new(|| panic!("on purpose, in a test"))));
    let (tell, told) = mpsc::channel();
    assert!(jobs.run(&site, Box::new(move || tell.send(()).unwrap())));
    told.recv_timeout(Duration::from_secs(20)).unwrap();
}
