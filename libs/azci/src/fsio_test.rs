use super::*;

fn folder(name: &str) -> std::path::PathBuf {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("azci-fsio-{name}-{}", std::process::id()));
    fs::create_dir_all(&path).unwrap();
    path
}

#[test]
fn processes_that_take_turns_on_a_lock_count_every_change_once() {
    let dir = folder("turns");
    let file = dir.join("count");
    write_whole(&file, "0").unwrap();
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                for _ in 0..100 {
                    locked(&file, || {
                        let now: u32 = fs::read_to_string(&file).unwrap().parse().unwrap();
                        write_whole(&file, &(now + 1).to_string())
                    })
                    .unwrap();
                }
            });
        }
    });
    assert_eq!(fs::read_to_string(&file).unwrap(), "400");
    let names: Vec<String> = fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    assert!(names.iter().all(|n| !n.ends_with(".part")), "{names:?}");
    assert!(names.contains(&"count.lock".to_string()), "{names:?}");
}

#[test]
fn the_lock_is_free_after_the_work_also_after_a_failed_one_and_the_answer_is_returned() {
    let dir = folder("answer");
    let file = dir.join("value");
    assert_eq!(locked(&file, || Ok::<u32, String>(7)), Ok(7));
    assert_eq!(locked(&file, || Err::<u32, String>("the work failed".to_string())), Err("the work failed".to_string()));
    // the lock is free again after the work, also after a failed one
    assert_eq!(locked(&file, || Ok::<u32, String>(8)), Ok(8));
}

#[test]
fn a_whole_write_names_the_file_when_the_folder_is_missing() {
    let why = write_whole(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/azci-fsio-missing-folder/x/y"), "text").unwrap_err();
    assert!(why.contains("azci-fsio-missing-folder"), "{why}");
}

#[test]
fn the_error_of_a_file_call_names_the_path() {
    let missing = Path::new("/this/folder/is/missing/at/all/file.txt");
    let error = fs::read_to_string(missing).unwrap_err();
    let text = io_error(missing, &error);
    assert!(text.starts_with("/this/folder/is/missing/at/all/file.txt: ") && text.contains("os error"), "{text}");
}
