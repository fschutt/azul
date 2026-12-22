use super::*;
use crate::{
    job::Spec,
    scratch::{Held, Scratch},
};

fn store_in(name: &str) -> Held<Store> {
    let root = Scratch::new(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-weave-{name}-{}", std::process::id())));
    fs::create_dir_all(&*root).unwrap();
    Held::new(Store { root: root.to_path_buf() }, root)
}

fn begin(job: &Job, step: &Job) {
    fs::write(job.dir.join("current"), step.code.to_string()).unwrap();
}

#[test]
fn the_log_of_the_job_grows_with_the_step_and_has_every_step_once() {
    let store = store_in("grow");
    let job = store.create(&Spec::default()).unwrap();
    let first = store.create(&Spec::default()).unwrap();
    {
        let _weave = Weave::with(&store, &job, false);
        begin(&job, &first);
        fs::write(first.log_path(), "one\n").unwrap();
        let began = std::time::Instant::now();
        while job.log_bytes() == 0 {
            assert!(began.elapsed() < Duration::from_secs(10), "the log grows while the step runs");
            thread::sleep(Duration::from_millis(20));
        }
        crate::private::append(&first.log_path()).unwrap().write_all(b"two\n").unwrap();
    }
    // the next step: the guest of the first one is still noted when it starts, and its log is not copied again
    let second = store.create(&Spec::default()).unwrap();
    {
        let _weave = Weave::with(&store, &job, false);
        thread::sleep(Duration::from_millis(300));
        begin(&job, &second);
        fs::write(second.log_path(), "three").unwrap();
    }
    line(&job, "step 2 passed");
    assert_eq!(fs::read_to_string(job.log_path()).unwrap(), "one\ntwo\nthree== step 2 passed\n");
}

#[test]
fn a_step_that_ends_at_once_is_in_the_log_whole() {
    let store = store_in("short");
    let (job, step) = (store.create(&Spec::default()).unwrap(), store.create(&Spec::default()).unwrap());
    let long = "x".repeat(3 << 20);
    {
        let _weave = Weave::with(&store, &job, false);
        begin(&job, &step);
        fs::write(step.log_path(), &long).unwrap();
    }
    assert_eq!(job.log_bytes(), long.len() as u64);
}
