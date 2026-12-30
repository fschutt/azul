use super::*;
use crate::testkit::Scratch;

#[test]
fn an_app_reads_the_code_of_the_store_and_changes_only_what_is_its_own() {
    let scratch = Scratch::new("compiled");
    let (store, one, two) = (scratch.path().join("store"), scratch.path().join("one"), scratch.path().join("two"));
    let kind = store.join("compiled/cranelift-v26");
    fs::create_dir_all(&kind).unwrap();
    fs::write(kind.join("AB.bin"), "the runtime").unwrap();
    fs::write(kind.join(".tmpX1"), "half").unwrap();
    link(&store, &one).unwrap();
    link(&store, &two).unwrap();
    let kind_of = |run: &Path| engine::code_folder(run).join("compiled/cranelift-v26");
    let of = |run: &Path| kind_of(run).join("AB.bin");
    assert_eq!(fs::read_to_string(of(&one)).unwrap(), "the runtime");
    assert_eq!(fs::read_dir(kind_of(&one)).unwrap().count(), 1, "nothing that is not whole");
    // The engine writes beside the name and then takes it, as it does for a package that says it has the same hash.
    let fresh = kind_of(&one).join(".tmpY2");
    fs::write(&fresh, "of the app").unwrap();
    fs::rename(&fresh, of(&one)).unwrap();
    assert_eq!([&one, &two].map(|own| fs::read_to_string(of(own)).unwrap()), ["of the app", "the runtime"]);
    assert_eq!(fs::read_to_string(kind.join("AB.bin")).unwrap(), "the runtime");
}

/// The app of a version writes in the folder for compiled code. It can put a link there before the next start of the same version.
#[test]
fn a_link_in_the_folder_for_compiled_code_leads_the_runner_nowhere() {
    let scratch = Scratch::new("compiled");
    let (store, run, other) = (scratch.path().join("store"), scratch.path().join("run"), scratch.path().join("other-site"));
    fs::create_dir_all(store.join("compiled/kind")).unwrap();
    fs::write(store.join("compiled/kind/AB.bin"), "the runtime").unwrap();
    fs::create_dir_all(&other).unwrap();
    fs::create_dir_all(mounts::own(&run)).unwrap();
    std::os::unix::fs::symlink(&other, engine::code_folder(&run)).unwrap();
    assert!(link(&store, &run).is_err());
    assert_eq!(fs::read_dir(&other).unwrap().count(), 0);
}

fn named(package: &str) -> Vec<String> {
    vec![package.to_string()]
}

#[test]
fn a_package_that_failed_is_tried_again_after_a_while_and_one_that_is_compiled_never() {
    let compiled = Compiled::default();
    let start = Instant::now();
    let after = |seconds: u64, code: Code| {
        let mut tries = 0;
        let found = compiled.once(&named("php"), &|| start + Duration::from_secs(seconds), &|| false, || {
            tries += 1;
            code
        });
        (found, tries)
    };
    assert_eq!(after(0, Code::ForNone), (Code::ForNone, 1));
    assert_eq!(after(10, Code::ForAll), (Code::ForNone, 0), "the versions that start now compile for themselves");
    assert_eq!(after(NEXT_TRY.as_secs(), Code::ForAll), (Code::ForAll, 1));
    assert_eq!(after(NEXT_TRY.as_secs() * 9, Code::ForNone), (Code::ForAll, 0));
}

/// After a start of the server: two sites, two runtimes, and none is compiled.
#[test]
fn packages_are_compiled_one_after_the_other_and_a_version_that_stops_waits_for_none() {
    let compiled = Compiled::default();
    let (began, wait) = std::sync::mpsc::channel();
    let (go_on, held) = std::sync::mpsc::channel::<()>();
    std::thread::scope(|scope| {
        let compiled = &compiled;
        let first = scope.spawn(move || {
            compiled.once(&named("php"), &Instant::now, &|| false, || {
                began.send(()).unwrap();
                held.recv().unwrap();
                Code::ForAll
            })
        });
        wait.recv().unwrap();
        for package in ["php", "node"] {
            assert_eq!(compiled.once(&named(package), &Instant::now, &|| true, || panic!("two at a time")), Code::Stopped);
        }
        go_on.send(()).unwrap();
        assert_eq!(first.join().unwrap(), Code::ForAll);
    });
    assert_eq!(compiled.once(&named("node"), &Instant::now, &|| false, || Code::ForAll), Code::ForAll);
}

#[test]
fn a_package_whose_version_stopped_is_compiled_for_the_next_one() {
    let compiled = Compiled::default();
    assert_eq!(compiled.once(&named("php"), &Instant::now, &|| false, || Code::Stopped), Code::Stopped);
    assert_eq!(compiled.once(&named("php"), &Instant::now, &|| false, || Code::ForAll), Code::ForAll);
}

#[test]
fn the_process_that_compiles_has_a_memory_cap_and_ends_with_the_version_that_asked_for_it() {
    let mut rig = crate::testkit::rig(crate::testkit::test_limits());
    let groups = crate::testkit::with_caps(&mut rig);
    let plan = crate::testkit::plan(&rig, 1, "memory_mb = 64", "");
    let (store, run) = (rig.scratch.path().join("store"), rig.scratch.path().join("run"));
    let line = Line { argv: crate::testkit::fake_job_command("sleep"), env: vec![("AZRUN_FAKE_JOB_DIR".to_string(), rig.scratch.path().display().to_string())], cwd: None, panic_tag: None, walls: None };
    let its_groups = || fs::read_dir(&groups).unwrap().flatten().map(|entry| entry.path()).collect::<Vec<_>>();
    let caps = std::cell::RefCell::new(Vec::new());
    let began = Instant::now();
    // It stops as soon as the process has a group.
    let is_stopping = || {
        caps.borrow_mut().extend(its_groups().iter().filter_map(|group| fs::read_to_string(group.join("memory.max")).ok()));
        !caps.borrow().is_empty()
    };
    let allowance = rig.ctx.caps.allowance(&plan.run.limits);
    rig.ctx.compiled.give(&rig.ctx, &line, &store, &run, &rig.site.logs, &allowance, &is_stopping);
    assert!(began.elapsed() < Duration::from_secs(20), "it did not wait for the process, which sleeps for half a minute");
    assert_eq!(caps.borrow().first(), Some(&(allowance.start_cap << 20).to_string()));
    assert_eq!(rig.ctx.compiled.once(&line.argv, &Instant::now, &|| false, || Code::ForAll), Code::ForAll, "the next version begins anew");
}
