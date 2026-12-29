use super::*;

/// The folder of this crate, which stands in the repository.
fn here() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

#[test]
fn the_answer_of_git_comes_and_its_complaint_is_the_error() {
    assert!(git(here(), ["--version"]).unwrap().starts_with("git version"));
    let error = git(here(), ["rev-parse", "--verify", "no-such-name"]).unwrap_err();
    assert!(error.starts_with("git ended with the code 128: fatal"), "{error}");
}

#[test]
fn a_program_that_is_not_there_is_an_error_with_its_name() {
    let error = done("a step", step(Program::on_path("no-such-program-4711"), ["build"])).unwrap_err();
    assert!(error.contains("no-such-program-4711"), "{error}");
}
