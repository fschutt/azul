use super::*;

#[test]
fn a_folder_with_signs_of_the_shell_is_only_a_value() {
    let folder = "/tmp/it's $(exit 9) `exit 9`; exit 9 \"x";
    let line = export_line("SDK", &format!("{}:\"$HOME\"", shell_quote(folder)));
    let done = Command::new("sh")
        .args(["-c", &format!("{line}\nprintf %s \"$SDK\"")])
        .env("HOME", "/home/a b")
        .output()
        .unwrap();
    assert!(done.status.success());
    assert_eq!(
        String::from_utf8(done.stdout).unwrap(),
        format!("{folder}:/home/a b")
    );
    assert_eq!(
        export_line("SDK", &shell_quote("/opt/sdk")),
        "export SDK=/opt/sdk"
    );
}
