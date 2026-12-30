use super::*;

/// A Mac where the three programs end like this.
fn mac(c: Made, cxx: Made, by_hand: Made) -> Option<Fault> {
    let make = |source: Source| match source {
        Source::C => c.clone(),
        Source::Cxx => cxx.clone(),
        Source::CxxByHand => by_hand.clone(),
    };
    judge(&make, Path::new("/tools/usr/include/c++"))
}

fn no(why: &str) -> Made {
    Made::No(why.to_string())
}

#[test]
fn a_mac_that_makes_both_programs_has_no_fault() {
    assert_eq!(mac(Made::Yes, Made::Yes, no("not asked")), None);
}

#[test]
fn an_old_folder_that_hides_the_headers_is_named_with_the_command() {
    let fault = mac(Made::Yes, no("'iostream' file not found"), Made::Yes).expect("a fault");
    assert_eq!(fault, Fault::Hidden(PathBuf::from("/tools/usr/include/c++")));
    let told = fault.told(&Tools::here());
    assert!(told.ends_with("sudo mv /tools/usr/include/c++ /tools/usr/include/c++.old"), "{told}");
}

#[test]
fn a_compiler_that_fails_in_another_way_is_told_with_its_own_words() {
    assert_eq!(mac(no("no such sysroot"), Made::Yes, Made::Yes), Some(Fault::C("no such sysroot".into())));
    // also with the headers named by hand: so no folder hides them
    assert_eq!(mac(Made::Yes, no("first"), no("second")), Some(Fault::Cxx("first".into())));
    assert_eq!(mac(Made::Yes, no("first"), Made::NoAnswer("late".into())), Some(Fault::Cxx("first".into())));
    assert_eq!(mac(Made::NoCompiler, Made::NoCompiler, Made::NoCompiler), Some(Fault::NoTools));
    assert_eq!(mac(Made::NoAnswer("late".into()), Made::Yes, Made::Yes), Some(Fault::NotTried("late".into())));
}

#[test]
fn the_first_error_is_told_without_the_file_of_azci() {
    let said = "/tmp/azci-compiler-7/one.cc:1:10: fatal error: 'iostream' file not found\n    1 | #include <iostream>\n      |          ^~~~~~~~~~\n1 error generated.\n";
    assert_eq!(first_error(said), "'iostream' file not found");
    assert_eq!(first_error("clang: warning: x\nld: library not found\n"), "clang: warning: x");
    assert_eq!(first_error(""), "it says no reason");
    assert_eq!(first_error(&format!("error: {}", "x".repeat(5000))).len(), LONGEST);
}
