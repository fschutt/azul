use super::*;

#[test]
fn a_site_has_one_container_and_no_other_site_has_it() {
    let of = |path: &str| container(Path::new(path));
    assert_eq!(of("C:\\azrun\\run\\one\\v1"), of("C:\\azrun\\run\\one\\v2"));
    assert_ne!(of("C:\\azrun\\run\\one\\v1"), of("C:\\azrun\\run\\two\\v1"));
    assert!(of("C:\\azrun\\run\\one\\v1").len() <= 64);
}

/// This test program as the one that wants out: `prove` starts it with the name of this test, and the rest in one word.
#[test]
fn the_program_that_wants_out() {
    let Some(words) = std::env::args().find_map(|word| word.strip_prefix("--skip=azrun-try|").map(str::to_string)) else { return };
    println!();
    assert!(wants_out(&words.split('|').map(str::to_string).collect::<Vec<_>>(), &mut std::io::stdout()));
}

fn as_a_test(own: &Path, other: &Path, port: u16) -> Vec<String> {
    let me = std::env::current_exe().unwrap().display().to_string();
    vec![me, "walls_windows::tests::the_program_that_wants_out".into(), "--exact".into(), "--nocapture".into(), "--quiet".into(), format!("--skip=azrun-try|{}|{}|{port}", own.display(), other.display())]
}

/// Without the walls it gets all six things: so a line that is missing behind them was refused by them.
#[test]
fn a_program_without_walls_gets_it_all() {
    let scratch = crate::testkit::Scratch::new("walls-free");
    let (own, other) = (scratch.path().join("own"), scratch.path().join("other"));
    fs::create_dir_all(&own).and_then(|()| fs::create_dir_all(&other)).unwrap();
    fs::write(own.join("mine"), "x").and_then(|()| fs::write(other.join("secret"), "x")).unwrap();
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let mut said = Vec::new();
    assert!(wants_out(&[own.display().to_string(), other.display().to_string(), listener.local_addr().unwrap().port().to_string()], &mut said));
    assert_eq!(String::from_utf8(said).unwrap().lines().count(), 6);
    assert!(!wants_out(&["own".to_string()], &mut Vec::new()));
}

#[test]
fn the_walls_hold_on_this_machine() {
    let scratch = crate::testkit::Scratch::new("walls");
    assert_eq!(prove_with(scratch.path(), as_a_test), Ok(()));
    assert!(!scratch.path().join("run").join("a try").exists());
}
