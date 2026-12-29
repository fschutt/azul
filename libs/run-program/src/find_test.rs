use std::fs;

use super::*;

/// A new folder with these files, each of them a program.
fn folder(name: &str, files: &[&str]) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("run-program-find-{name}-{}", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    for file in files {
        let file = folder.join(file);
        fs::write(&file, "x").unwrap();
        #[cfg(unix)]
        fs::set_permissions(&file, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    }
    folder
}

static ENDING: &str = if cfg!(windows) { ".exe" } else { "" };

#[test]
fn the_first_folder_wins_and_a_relative_one_is_left_out() {
    let program = format!("tool{ENDING}");
    let (first, second) = (folder("first", &[&program]), folder("second", &[&program]));
    let folders = [PathBuf::new(), PathBuf::from("."), PathBuf::from("bin"), first.clone(), second];
    assert_eq!(among("tool", &folders, &|| true), Ok(first.join(&program)));
    assert_eq!(among("tool", &folders[..3], &|| true), Err(NotFound::Nowhere));
    for name in ["", ".", "..", "../tool", "a/tool", "/bin/sh", "tool/"] {
        assert_eq!(among(name, &folders, &|| true), Err(NotFound::Nowhere), "{name:?}");
    }
}

#[test]
#[cfg(unix)]
fn a_file_that_nobody_may_run_is_no_program() {
    let folder = folder("plain", &["tool"]);
    fs::set_permissions(folder.join("tool"), std::os::unix::fs::PermissionsExt::from_mode(0o644)).unwrap();
    assert_eq!(among("tool", &[folder], &|| true), Err(NotFound::Nowhere));
}

#[test]
#[cfg(windows)]
fn the_shell_script_beside_a_cmd_file_is_not_taken() {
    let folder = folder("npm", &["claude", "claude.cmd"]);
    assert_eq!(among("claude", &[folder.clone()], &|| true), Ok(folder.join("claude.cmd")));
}

#[test]
#[cfg(target_os = "macos")]
fn apples_placeholder_is_no_git() {
    assert_eq!(among("git", &["/usr/bin".into()], &|| false), Err(NotFound::NeedsDeveloperTools));
    assert_eq!(among("git", &["/usr/bin".into()], &|| true), Ok("/usr/bin/git".into()));
    // `true` is a program of its own there
    assert_eq!(among("true", &["/usr/bin".into()], &|| false), Ok("/usr/bin/true".into()));
}
