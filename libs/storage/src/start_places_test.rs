use super::*;
use crate::testing::TempDir;

fn names(path: &str) -> Vec<String> {
    path.split(['/', '\\']).filter(|name| !name.is_empty()).map(String::from).collect()
}

/// The answer for `folder` of a person whose home folder is `home`, in one word.
fn asked(system: System, home: &str, folder: &str) -> String {
    match judge(system, &names(folder), Some(&names(home))) {
        Ok(()) => String::from("ok"),
        Err(StartPlace::Home) => String::from("home"),
        Err(StartPlace::Reads(place)) => place,
        Err(StartPlace::Unknown(e)) => panic!("{e}"),
    }
}

/// S0031: a member's `.zshrc` or `Library/LaunchAgents/x.plist` came down into the synced home folder and ran at the next login.
#[test]
fn a_folder_that_starts_programs_at_a_login_is_refused_on_every_system() {
    for (folder, answer) in [
        ("/Users/me", "home"),
        ("/users/ME", "home"),
        ("/Users", "home"),
        ("/", "home"),
        ("/Users/me/Library", "/Users/me/Library"),
        ("/Users/me/library/LaunchAgents", "/Users/me/Library"),
        ("/Users/me/.ssh", "/Users/me/.ssh"),
        ("/Users/me/.config/fish", "/Users/me/.config"),
        ("/Library/LaunchDaemons", "/Library"),
        ("/private", "/private/etc"),
        ("/opt/homebrew/bin", "/opt"),
        ("/Users/me/AzDrive/Photos", "ok"),
        ("/Users/me/Documents", "ok"),
        ("/Users/meadow", "ok"),
        ("/Volumes/Disk/Photos", "ok"),
        ("/private/var/folders/ab/T/x", "ok"),
    ] {
        assert_eq!(asked(System::Macos, "/Users/me", folder), answer, "{folder}");
    }
    for (folder, answer) in [
        ("/home/me", "home"),
        ("/home", "home"),
        ("/home/me/.bashrc.d", "/home/me/.bashrc.d"),
        ("/home/me/bin", "/home/me/bin"),
        ("/etc/profile.d", "/etc"),
        ("/var", "/var/spool"),
        ("/home/me/AzDrive/.photos", "ok"),
        ("/home/ME", "ok"),
        ("/srv/data", "ok"),
        ("/tmp/x", "ok"),
    ] {
        assert_eq!(asked(System::Linux, "/home/me", folder), answer, "{folder}");
    }
    for (folder, answer) in [
        ("C:\\Users\\me", "home"),
        ("c:\\users\\Me", "home"),
        ("C:", "home"),
        ("C:\\Users\\me\\AppData\\Roaming\\Microsoft\\Windows\\Start Menu\\Programs\\Startup", "C:\\Users\\me\\AppData"),
        ("C:\\Users\\me\\Documents\\WindowsPowerShell", "C:\\Users\\me\\Documents\\WindowsPowerShell"),
        ("C:\\ProgramData\\x", "C:\\ProgramData"),
        ("D:\\Windows", "D:\\Windows"),
        ("C:\\Users\\me\\Documents", "ok"),
        ("D:", "ok"),
        ("D:\\Photos", "ok"),
    ] {
        assert_eq!(asked(System::Windows, "C:\\Users\\me", folder), answer, "{folder}");
    }
}

/// A person with no home folder is a phone, or a service: the folders of the system still count.
#[test]
fn without_a_home_folder_the_folders_of_the_system_are_refused() {
    assert!(matches!(judge(System::Linux, &names("/etc/cron.d"), None), Err(StartPlace::Reads(place)) if place == "/etc"));
    assert!(matches!(judge(System::Linux, &[], None), Err(StartPlace::Reads(place)) if place == "/"));
    assert!(judge(System::Linux, &names("/data/user/0/app/files"), None).is_ok());
}

/// The hostile way round the names: a folder that is a link to the home folder, or below one, and one that is not there yet.
#[cfg(unix)]
#[test]
fn a_link_to_the_home_folder_counts_as_the_home_folder() {
    let disk = TempDir::new("start-places");
    let home = disk.path().join("me");
    fs::create_dir_all(home.join("Photos")).unwrap();
    let link = disk.path().join("harmless");
    std::os::unix::fs::symlink(&home, &link).unwrap();
    assert!(matches!(check(&link, Some(&home)), Err(StartPlace::Home)));
    assert!(matches!(check(&link.join(".ssh"), Some(&home)), Err(StartPlace::Reads(place)) if place.ends_with("me/.ssh")));
    assert!(matches!(check(&home.join(".config/autostart"), Some(&link)), Err(StartPlace::Reads(_))));
    check(&home.join("Photos"), Some(&home)).unwrap();
    check(&home.join("AzDrive/new"), Some(&home)).unwrap();
    // A link to nothing: whoever makes its target chooses the folder.
    let nothing = home.join("later");
    std::os::unix::fs::symlink(disk.path().join("gone"), &nothing).unwrap();
    assert!(matches!(check(&nothing, Some(&home)), Err(StartPlace::Unknown(_))));
}
