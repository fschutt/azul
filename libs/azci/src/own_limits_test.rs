use super::*;
use crate::scratch::Scratch;

fn folder(name: &str) -> Scratch {
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-limits-{name}-{}", std::process::id()));
    fs::create_dir_all(&base).unwrap();
    Scratch::new(fs::canonicalize(base).unwrap())
}

#[test]
fn a_setting_names_some_limits_and_a_machine_gives_no_more_than_it_has() {
    let small = Limits::small();
    let more = small.with("cpus=6, memory=7168 minutes=240").unwrap();
    assert_eq!((more.cpus, more.memory, more.minutes, more.disk), (6, 7168, 240, small.disk));
    assert_eq!(more.text(), "cpus=6 memory=7168 disk=10240 files=500000 processes=512 open=768 log=50 minutes=240");
    assert_eq!(small.with(&more.text()).unwrap(), more);
    let most = Limits::most(4, 8000);
    assert_eq!((more.within(most).cpus, more.within(most).memory, more.within(most).minutes), (3, 4000, 240));
    for wrong in ["cpus", "cpus=0", "cpus=x", "ram=4", "memory=-1"] {
        assert!(small.with(wrong).is_err(), "{wrong}");
    }
    let line = Limits { memory: 1, cpus: 6, ..small };
    assert_eq!((line.at_least(small).memory, line.at_least(small).cpus), (small.memory, 6));
}

#[test]
fn a_job_that_gets_less_than_it_asks_for_is_told_so_at_its_start() {
    let line = Limits::small().with("cpus=6 memory=7168 disk=14336 minutes=240").unwrap();
    let on = |cpus, memory| less_text(line, line.at_least(Limits::small()).within(Limits::most(cpus, memory)));
    assert_eq!(on(8, 16_000), None);
    assert_eq!(on(4, 16_000).unwrap(), "this machine is smaller than azci.json asks for: the job gets cpus 3 instead of 6");
    assert_eq!(on(2, 4_000).unwrap(), "this machine is smaller than azci.json asks for: the job gets cpus 1 instead of 6, memory 2000 instead of 7168 MB");
}

#[test]
fn the_slice_has_half_of_the_memory_and_gives_way() {
    let text = slice_text(16_000, 8);
    for line in ["MemoryMax=8000M", "MemorySwapMax=0", "CPUQuota=600%", "CPUWeight=20", "IOWeight=20"] {
        assert!(text.contains(&format!("{line}\n")), "{text}");
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_box_waits_for_room_and_an_azci_that_is_gone_holds_none() {
    let base = folder("room");
    let half = memory_mb().unwrap() / 2;
    let some = |part: u64| Limits { memory: half * part / 10, ..Limits::small() };
    let first = room(&base, "one", some(6), For::Person, &|| false, &mut |_| {}).unwrap();
    let second = room(&base, "two", some(4), For::Person, &|| false, &mut |_| {}).unwrap();
    let mut said = Vec::new();
    let why = room(&base, "three", some(1), For::Person, &|| true, &mut |line| said.push(line.to_string())).err().unwrap();
    assert_eq!(why, NoBox::Cancelled);
    drop(second);
    let third = room(&base, "three", some(1), For::Person, &|| true, &mut |_| {}).unwrap();
    drop((first, third));
    // a file that nobody holds, of an azci that was killed
    fs::write(base.join("gone.wants"), half.to_string()).unwrap();
    // one box alone starts also when it wants everything
    drop(room(&base, "four", some(10), For::Person, &|| true, &mut |_| {}).unwrap());
    assert!(!base.join("gone.wants").exists() && !base.join("four.wants").exists());
}

#[test]
fn a_job_of_another_member_leaves_the_last_place_and_does_not_wait_for_ever() {
    let base = folder("member-room");
    let small = Limits::small().memory;
    let member = For::Member { wait: Duration::ZERO };
    let ask = |name: &str, all: u64, whom: For| room_in(all, &base, name, small, whom, Duration::from_millis(1), &|| false, &mut |_| {});
    // one place: it is the person's, also while nobody has it
    assert_eq!(ask("sent", small, member).err(), Some(NoBox::LastIsThePersons { all: small, needs: 2 * small }));
    drop(ask("own", small, For::Person).unwrap());
    // two places: the second one stays free beside a job of a member, and is there for the person at once
    let sent = ask("sent", 2 * small, member).unwrap();
    assert_eq!(ask("more", 2 * small, member).err(), Some(NoBox::NoMemoryFor { minutes: 0 }));
    let own = ask("own", 2 * small, For::Person).unwrap();
    drop(sent);
    // the person's job has one, and the other one is still not for a member
    assert_eq!(ask("sent", 2 * small, member).err(), Some(NoBox::NoMemoryFor { minutes: 0 }));
    drop(own);
    drop(ask("sent", 2 * small, member).unwrap());
}

#[test]
fn files_and_log_over_the_limit_are_a_reason() {
    let base = folder("watch");
    let log = base.join("log");
    let files = base.join("files");
    fs::create_dir_all(files.join("deep")).unwrap();
    fs::write(files.join("deep/large"), vec![1u8; 3 << 20]).unwrap();
    fs::write(&log, vec![1u8; 2 << 20]).unwrap();
    let old = || std::time::Instant::now().checked_sub(std::time::Duration::from_secs(COUNT_S + 1)).unwrap();
    let writes = Writes { boxes: base.to_path_buf(), own: vec![files.clone()], ..Default::default() };
    let over = |limits: Limits| {
        let mut watch = Watch::new(limits, writes.clone(), log.clone());
        (watch.looked, watch.counted) = (old(), old());
        let first = watch.over();
        // the files are counted beside the looks: the next one has the answer
        while first.is_none() && watch.count.as_ref().is_some_and(|count| !count.is_finished()) {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        watch.looked = old();
        first.or_else(|| watch.over())
    };
    let small = Limits::small();
    // a machine whose own disk is nearly full says that first
    if free(&base).unwrap().0 > FLOOR_MB {
        assert_eq!(over(small), None);
        assert_eq!(over(small.with("log=1").unwrap()), Some(Limit::Log { megabytes: 1 }));
        assert_eq!(over(small.with("disk=2").unwrap()), Some(Limit::Disk { takes: 3, most: 2 }));
        assert_eq!(over(small.with("files=1").unwrap()), Some(Limit::Files { has: 2, most: 1 }));
    }
    assert!(matches!(disk_has_room(&base, small.with("disk=99999999").unwrap(), &base), Err(NoBox::Disk { needs: 99_999_999.., .. })));
}

#[test]
fn of_a_shared_folder_only_what_the_job_added_counts() {
    let base = folder("shared");
    let (own, shared) = (base.join("own"), base.join("shared"));
    fs::create_dir_all(&own).unwrap();
    fs::create_dir_all(&shared).unwrap();
    fs::write(shared.join("there"), vec![1u8; 4 << 20]).unwrap();
    let begun = taken(std::slice::from_ref(&shared), u64::MAX).unwrap();
    assert_eq!(begun, (4, 1));
    let writes = Writes { boxes: base.to_path_buf(), own: vec![own.clone()], shared: vec![shared.clone()], begun };
    assert_eq!(writes.count(u64::MAX).unwrap(), [(0, 0), (0, 0)]);
    fs::write(shared.join("new"), vec![1u8; 2 << 20]).unwrap();
    fs::write(own.join("one"), vec![1u8; 1 << 20]).unwrap();
    assert_eq!(writes.count(u64::MAX).unwrap(), [(1, 1), (2, 1)]);
    // two boxes of the repository write there, a third writes elsewhere
    assert_eq!(writes.writers(), 1);
    for (name, text) in [("one", writes.name()), ("two", writes.name()), ("three", "/elsewhere".to_string())] {
        fs::create_dir_all(base.join("run").join(name)).unwrap();
        fs::write(base.join("run").join(name).join(WRITER), text).unwrap();
    }
    assert_eq!(writes.writers(), 2);
}

#[test]
#[cfg(unix)]
fn a_closed_folder_is_never_nothing() {
    use std::os::unix::fs::PermissionsExt;
    let base = folder("closed");
    let closed = base.join("job/closed");
    fs::create_dir_all(&closed).unwrap();
    fs::write(closed.join("large"), vec![1u8; 3 << 20]).unwrap();
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o000)).unwrap();
    let found = taken(&[base.join("job")], u64::MAX);
    assert_eq!(fs::metadata(&closed).unwrap().permissions().mode() & 0o777, 0, "it is as the job left it");
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o700)).unwrap();
    // Linux opens it for the look, any other system says that it cannot
    assert!(found == Ok((3, 2)) || (cfg!(not(target_os = "linux")) && found.is_err()), "{found:?}");
}

#[test]
fn one_box_answers_for_what_grows_beside_it_only_when_it_was_alone() {
    assert_eq!((is_over(60, 40, 1, 100), is_over(60, 41, 1, 100)), (None, Some(101)));
    // the other one can have written all of it
    assert_eq!((is_over(60, 100, 2, 100), is_over(60, 200, 2, 100), is_over(0, 201, 2, 100)), (None, None, Some(201)));
    assert_eq!(is_over(101, 0, 3, 100), Some(101));
}
