use std::fs;

use azul_testroom::Room;

use super::*;

/// A new folder with these files, each of them a program.
fn folder(name: &str, files: &[&str]) -> Room {
    let folder = Room::new(name);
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
    let folders = [PathBuf::new(), PathBuf::from("."), PathBuf::from("bin"), first.to_path_buf(), second.to_path_buf()];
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
    assert_eq!(among("tool", &[folder.to_path_buf()], &|| true), Err(NotFound::Nowhere));
}

#[test]
#[cfg(windows)]
fn the_shell_script_beside_a_cmd_file_is_not_taken() {
    let folder = folder("npm", &["claude", "claude.cmd"]);
    assert_eq!(among("claude", &[folder.to_path_buf()], &|| true), Ok(folder.join("claude.cmd")));
}

#[test]
#[cfg(target_os = "macos")]
fn apples_placeholder_is_no_git() {
    assert_eq!(among("git", &["/usr/bin".into()], &|| false), Err(NotFound::NeedsDeveloperTools));
    assert_eq!(among("git", &["/usr/bin".into()], &|| true), Ok("/usr/bin/git".into()));
    // `true` is a program of its own there
    assert_eq!(among("true", &["/usr/bin".into()], &|| false), Ok("/usr/bin/true".into()));
}

/// git started the helper of a new version, and the helper started the `azdrive` of an old one that `PATH` named first.
#[test]
fn the_program_beside_our_own_wins_over_the_one_on_path() {
    let (helper, drive) = (format!("helper{ENDING}"), format!("drive{ENDING}"));
    let both = folder("both", &[&helper, &drive]);
    assert_eq!(installed_with(&both.join(&helper), "drive"), Program::File(both.join(&drive)));
    let alone = folder("alone", &[&helper]);
    assert_eq!(installed_with(&alone.join(&helper), "drive"), Program::on_path("drive"));
    #[cfg(unix)]
    {
        let link = alone.join("link");
        std::os::unix::fs::symlink(both.join(&helper), &link).unwrap();
        let there = fs::canonicalize(both.join(&drive)).unwrap();
        assert_eq!(installed_with(&link, "drive"), Program::File(there), "a link leads to the folder with both");
    }
}

/// Every Unix has `/bin/sh`. A file `sh` in a folder of `PATH` is not taken for it.
#[cfg(unix)]
#[test]
fn a_program_of_the_system_is_not_looked_for_on_path() {
    let own = folder("own", &["sh", "sudo-of-somebody"]);
    let path = Some(own.as_os_str());
    assert_eq!(find_in("sh", path, Places::Path), Ok(own.join("sh")));
    let found = find_in("sh", path, Places::OfTheSystem).unwrap();
    assert!(found == Path::new("/usr/bin/sh") || found == Path::new("/bin/sh"), "{found:?}");
    assert_eq!(find_in("sudo-of-somebody", path, Places::OfTheSystem), Err(NotFound::Nowhere));
}
