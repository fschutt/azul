use std::sync::mpsc;

use super::*;

#[test]
fn a_thread_that_answered_one_job_takes_the_next_and_ends_after_the_idle_time() {
    let pool = Pool::new("pool-test", Duration::from_millis(300));
    let (tell, heard) = mpsc::channel();
    let first = tell.clone();
    pool.run(Box::new(move || first.send(thread::current().id()).unwrap())).unwrap();
    let one = heard.recv_timeout(Duration::from_secs(5)).unwrap();
    // The thread waits for the next job now.
    let started = Instant::now();
    while pool.counts() != (1, 1) {
        assert!(started.elapsed() < Duration::from_secs(5), "{:?}", pool.counts());
        thread::sleep(Duration::from_millis(5));
    }
    let second = tell.clone();
    pool.run(Box::new(move || second.send(thread::current().id()).unwrap())).unwrap();
    assert_eq!(heard.recv_timeout(Duration::from_secs(5)).unwrap(), one, "the waiting thread took the job");
    while pool.counts() != (0, 0) {
        assert!(started.elapsed() < Duration::from_secs(5), "the idle thread did not end: {:?}", pool.counts());
        thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn jobs_at_the_same_moment_each_get_a_thread_and_none_is_lost() {
    let pool = Pool::new("pool-test", Duration::from_millis(50));
    let (tell, heard) = mpsc::channel();
    let gate = Arc::new(std::sync::Barrier::new(8));
    for at in 0..8 {
        let (tell, gate) = (tell.clone(), Arc::clone(&gate));
        // Every job waits for all eight: they only finish when each has a thread of its own.
        pool.run(Box::new(move || {
            gate.wait();
            tell.send(at).unwrap();
        }))
        .unwrap();
    }
    let mut got: Vec<i32> = (0..8).map(|_| heard.recv_timeout(Duration::from_secs(5)).unwrap()).collect();
    got.sort_unstable();
    assert_eq!(got, (0..8).collect::<Vec<_>>());
    // Many short jobs in a row while threads come and go: every one runs.
    for at in 0..2000 {
        let tell = tell.clone();
        pool.run(Box::new(move || tell.send(at).unwrap())).unwrap();
        if at % 100 == 0 {
            thread::sleep(Duration::from_millis(60));
        }
    }
    let mut count = 0;
    while heard.recv_timeout(Duration::from_secs(5)).is_ok() {
        count += 1;
        if count == 2000 {
            break;
        }
    }
    assert_eq!(count, 2000);
}

#[test]
fn a_job_that_panics_is_lost_and_its_thread_takes_the_next_one() {
    let pool = Pool::new("pool-test", Duration::from_secs(20));
    let (tell, heard) = mpsc::channel();
    let first = tell.clone();
    pool.run(Box::new(move || {
        first.send(thread::current().id()).unwrap();
        panic!("a fault for the test")
    }))
    .unwrap();
    let one = heard.recv_timeout(Duration::from_secs(5)).unwrap();
    let started = Instant::now();
    while pool.counts() != (1, 1) {
        assert!(started.elapsed() < Duration::from_secs(5), "the thread waits again: {:?}", pool.counts());
        thread::sleep(Duration::from_millis(5));
    }
    pool.run(Box::new(move || tell.send(thread::current().id()).unwrap())).unwrap();
    assert_eq!(heard.recv_timeout(Duration::from_secs(5)).unwrap(), one);
}
