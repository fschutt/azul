use super::*;
use std::path::Path;

fn made(name: &str) -> PathBuf {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("azci-scratch-{name}-{}", std::process::id()));
    fs::create_dir_all(path.join("inner")).unwrap();
    fs::write(path.join("inner/file"), "text").unwrap();
    path
}

#[test]
fn a_folder_goes_when_the_test_ends_green_and_stays_when_the_test_fails() {
    let green = made("green");
    let scratch = Scratch::new(green.clone());
    assert_eq!(scratch.join("inner"), green.join("inner"));
    assert!(green.join("inner/file").exists());
    drop(scratch);
    assert!(!green.exists());

    let red = made("red");
    let held = red.clone();
    let result = std::panic::catch_unwind(move || {
        let _scratch = Scratch::new(held);
        panic!("the test fails with its folder in use");
    });
    assert!(result.is_err());
    assert!(red.join("inner/file").exists());
    fs::remove_dir_all(&red).unwrap();
}
