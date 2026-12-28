use super::*;

#[test]
fn a_folder_that_everybody_may_read_is_named_and_a_closed_one_is_taken() {
    let folder = std::env::temp_dir().join(format!("azos-acl-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let rights = |words: &[&str]| assert!(std::process::Command::new("icacls").arg(&folder).args(words).output().unwrap().status.success());
    rights(&["/inheritance:r", "/grant:r", "*S-1-5-18:(OI)(CI)F", "*S-1-5-32-544:(OI)(CI)F"]);
    assert_eq!(closed_to_others(&folder), Ok(()));
    rights(&["/grant", "*S-1-1-0:(OI)(CI)R"]);
    let why = closed_to_others(&folder).unwrap_err();
    assert!(why.contains("S-1-1-0"), "{why}");
    std::fs::remove_dir_all(&folder).unwrap();
}
