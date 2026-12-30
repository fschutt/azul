//! A driver that ends the app is asked once, and later again; one that works leaves nothing.

use azul_testroom::Room;

use super::*;

/// The place of a mark in the folder of this test, with nothing there.
fn mark(room: &Room) -> std::path::PathBuf {
    room.join("gpu-start").join("app")
}

fn start(mark: &Path) -> GpuTrial {
    GpuTrial::with_mark(Some(mark.to_path_buf()))
}

/// A start whose process is gone in the middle: nothing of it runs any more, no drop either.
fn crash(trial: GpuTrial) {
    std::mem::forget(trial);
}

#[test]
fn after_a_start_that_ended_before_its_picture_the_cpu_draws() {
    let room = Room::new("gpu-trial-crash");
    let mark = mark(&room);
    let first = start(&mark);
    assert_eq!(first.begin(), Verdict::TryTheGpu);
    crash(first);

    let second = start(&mark);
    assert_eq!(second.begin(), Verdict::DrawOnTheCpu);
    assert_eq!(second.begin(), Verdict::DrawOnTheCpu, "its next window too");
    // The pictures of the CPU say nothing about the driver.
    second.passed();
    drop(second);
    assert_eq!(start(&mark).begin(), Verdict::DrawOnTheCpu);
}

#[test]
fn a_driver_that_works_leaves_no_mark() {
    let room = Room::new("gpu-trial-works");
    let mark = mark(&room);
    let first = start(&mark);
    assert_eq!(first.begin(), Verdict::TryTheGpu);
    assert!(mark.exists(), "while it is tried");
    first.passed();
    assert!(!mark.exists());
    assert_eq!(first.begin(), Verdict::TryTheGpu, "a second window");
    assert!(!mark.exists(), "is no second trial");
    crash(first);
    assert_eq!(start(&mark).begin(), Verdict::TryTheGpu);
}

#[test]
fn an_app_that_ends_before_its_picture_by_itself_did_not_crash() {
    let room = Room::new("gpu-trial-quit");
    let mark = mark(&room);
    let first = start(&mark);
    assert_eq!(first.begin(), Verdict::TryTheGpu);
    drop(first);
    assert!(!mark.exists());
}

/// After 8 starts the GPU is asked again, after its next crash only after 64.
#[test]
fn the_gpu_is_tried_again_later() {
    let room = Room::new("gpu-trial-again");
    let mark = mark(&room);
    let trial = start(&mark);
    assert_eq!(trial.begin(), Verdict::TryTheGpu);
    crash(trial);
    for expected in [8, 64] {
        let mut on_the_cpu = 0;
        loop {
            let trial = start(&mark);
            let verdict = trial.begin();
            crash(trial);
            match verdict {
                Verdict::DrawOnTheCpu => on_the_cpu += 1,
                Verdict::TryTheGpu => break,
            }
        }
        assert_eq!(on_the_cpu, expected);
    }
    // It works now: all of it is forgotten.
    std::fs::write(&mark, "2 64\n").expect("the mark");
    let trial = start(&mark);
    assert_eq!(trial.begin(), Verdict::TryTheGpu);
    trial.passed();
    assert!(!mark.exists());
}

#[test]
fn a_mark_nobody_can_read_counts_as_a_crash() {
    for text in ["", "x", "0 0", "1", "-1 4", "99999999999 1"] {
        let room = Room::new("gpu-trial-odd");
        let mark = mark(&room);
        std::fs::create_dir_all(mark.parent().expect("a folder")).expect("the folder");
        std::fs::write(&mark, text).expect("the mark");
        assert_eq!(start(&mark).begin(), Verdict::DrawOnTheCpu, "{text:?}");
    }
}

#[test]
fn without_a_place_for_the_mark_the_gpu_is_tried() {
    let nowhere = GpuTrial::that_remembers_nothing();
    assert_eq!(nowhere.begin(), Verdict::TryTheGpu);
    nowhere.passed();

    // The folder is a file: neither read nor written.
    let room = Room::new("gpu-trial-file");
    let mark = mark(&room);
    let folder = mark.parent().expect("a folder");
    std::fs::create_dir_all(folder.parent().expect("above it")).expect("above it");
    std::fs::write(folder, "a file").expect("a file");
    assert_eq!(start(&mark).begin(), Verdict::TryTheGpu);
}

#[test]
fn two_programs_of_one_name_have_two_marks() {
    let (a, b) = (
        mark_name(Path::new("/a/My App.exe")),
        mark_name(Path::new("/b/My App.exe")),
    );
    assert!(a.starts_with("My-App-"), "{a}");
    assert_ne!(a, b);
}
