use super::*;

#[test]
fn the_path_is_what_lies_between_the_markers() {
    assert_eq!(
        path_between_markers("Last login: today\n__AZPATH__/usr/bin:/home/me/.cargo/bin__AZPATH__\n"),
        Some("/usr/bin:/home/me/.cargo/bin".to_string())
    );
    assert_eq!(path_between_markers("__AZPATH__ /a:/b \n__AZPATH__"), Some("/a:/b".to_string()));
}

#[test]
fn a_shell_that_says_no_path_gives_none() {
    assert_eq!(path_between_markers(""), None);
    assert_eq!(path_between_markers("__AZPATH____AZPATH__"), None);
    assert_eq!(path_between_markers("__AZPATH__/usr/bin"), None);
    assert_eq!(path_between_markers("no markers here"), None);
}

#[cfg(unix)]
#[test]
fn a_process_that_cannot_start_is_told_by_its_name() {
    let mut command = Command::new("/no/such/program-azcode");
    let error = command.spawn().unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
}
