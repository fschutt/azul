//! What `build fetch` builds from source is a named version.

use super::MINIO_SOURCE;

/// Somebody pushes to the repository of a tool. With `@latest` or a branch their code runs on the computer of the next developer who
/// fetches the tools.
#[test]
fn a_push_of_today_is_not_what_go_install_takes() {
    let (_, version) = MINIO_SOURCE.rsplit_once('@').expect("module@version");
    let digits = version.strip_prefix('v').expect("a version, not a branch");
    assert!(digits.starts_with(|c: char| c.is_ascii_digit()), "{version}");
    assert!(digits.split('.').count() >= 3, "{version}: v1 or v1.2 stands for the newest of its line");
}
