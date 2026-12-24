use super::*;

/// A folder of its own for each test.
fn folder(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("azrun-kept-{}-{name}", std::process::id()));
    fs::create_dir_all(&folder).expect("a folder");
    folder
}

fn write(kept: &Kept) {
    kept.write(|part| fs::write(part, b"program").map_err(|error| error.to_string())).expect("it is written");
}

#[test]
fn a_program_is_read_as_often_as_it_is_needed() {
    let folder = folder("often");
    let kept = Kept::new(&folder, "abc-engine");
    assert_eq!(kept.is_there(), Ok(false));
    write(&kept);
    for _ in 0..3 {
        assert_eq!(kept.is_there(), Ok(true));
        assert_eq!(kept.read(|file| fs::read(file).map_err(|error| error.to_string())), Ok(b"program".to_vec()));
    }
    assert_eq!(fs::read_dir(&folder).expect("the folder").count(), 1, "nothing but the program");
    let _ = fs::remove_dir_all(folder);
}

#[test]
fn a_program_that_ended_its_host_is_compiled_again() {
    let folder = folder("ended");
    let kept = Kept::new(&folder, "abc-engine");
    write(&kept);
    // The host ends in the middle: nothing after the mark is done.
    let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| kept.read(|_| -> Result<(), String> { panic!("a wrong address") })));
    assert!(ended.is_err());
    assert_eq!(kept.is_there(), Ok(false), "it is not read a second time");
    write(&kept);
    assert_eq!(kept.is_there(), Ok(true), "and the new one is");
    let _ = fs::remove_dir_all(folder);
}

#[test]
fn a_program_that_the_engine_refuses_is_compiled_again() {
    let folder = folder("refused");
    let kept = Kept::new(&folder, "abc-engine");
    write(&kept);
    assert!(kept.read(|_| Err::<(), _>("no magic number".to_string())).is_err());
    assert_eq!(kept.is_there(), Ok(false));
    let _ = fs::remove_dir_all(folder);
}

#[test]
fn what_an_ended_host_left_goes_and_the_work_of_another_stays() {
    let folder = folder("left");
    let kept = Kept::new(&folder, "abc-engine");
    // No process has the highest number, and this test itself lives.
    let (left, other, live) = (kept.part(i32::MAX as u32), folder.join("def-engine.2147483647.part"), kept.part(std::process::id()));
    for file in [&left, &other, &live] {
        fs::write(file, b"half").expect("a file");
    }
    kept.sweep();
    assert_eq!((left.exists(), other.exists(), live.exists()), (false, true, true));
    let _ = fs::remove_dir_all(folder);
}
