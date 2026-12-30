//! Whose copy it is, on every system, and the command that belongs to it.

use azul_storage::testing::TempDir;

use super::*;

fn writer() -> Packages {
    Packages::of("AzWriter", "io.azlin.docs")
}

/// A computer whose `/etc/os-release` is `text`.
fn linux(text: &str) -> (TempDir, Computer) {
    let dir = TempDir::new("owner-linux");
    std::fs::create_dir_all(dir.path().join("etc")).unwrap();
    std::fs::write(dir.path().join("etc/os-release"), text).unwrap();
    let computer = Computer::at(dir.path());
    (dir, computer)
}

fn owner(computer: &Computer, kind: InstallKind, program: &str) -> Owner {
    computer.owner(kind, Path::new(program), false, &writer())
}

#[test]
fn a_linux_names_its_own_package_manager() {
    let systems = [
        ("ID=debian\n", Owner::Apt),
        (
            "NAME=\"Linux Mint\"\nID=linuxmint\nID_LIKE=\"ubuntu debian\"\n",
            Owner::Apt,
        ),
        (
            "NAME=\"Fedora Linux\"\nID=fedora\nVARIANT_ID=workstation\n",
            Owner::Dnf,
        ),
        (
            "ID=\"almalinux\"\nID_LIKE=\"rhel centos fedora\"\n",
            Owner::Dnf,
        ),
        ("ID=arch\n", Owner::Pacman),
        ("ID=manjaro\nID_LIKE=arch\n", Owner::Pacman),
        (
            "ID=\"opensuse-tumbleweed\"\nID_LIKE=\"opensuse suse\"\n",
            Owner::System,
        ),
        ("", Owner::System),
    ];
    for (text, wanted) in systems {
        let (_dir, computer) = linux(text);
        let found = owner(
            &computer,
            InstallKind::SystemPackageManager,
            "/usr/bin/AzWriter",
        );
        assert_eq!(found, wanted, "{text}");
        assert_eq!(found.name().is_some(), wanted != Owner::System, "{text}");
        assert_eq!(
            found.update_command(&writer()).is_empty(),
            wanted == Owner::System,
            "{text}"
        );
    }
}

#[test]
fn an_app_of_a_cask_lies_in_the_folder_for_apps() {
    let dir = TempDir::new("owner-cask");
    let computer = Computer::at(dir.path());
    let app = "/Applications/AzWriter.app/Contents/MacOS/AzWriter";
    assert_eq!(
        owner(&computer, InstallKind::UserWritable, app),
        Owner::Elsewhere,
        "a download"
    );
    std::fs::create_dir_all(dir.path().join("opt/homebrew/Caskroom/azlin-writer/0.3.0")).unwrap();
    assert_eq!(
        owner(&computer, InstallKind::UserWritable, app),
        Owner::Homebrew
    );
    assert_eq!(
        owner(&computer, InstallKind::UserWritable, "/Users/ann/AzWriter"),
        Owner::Elsewhere
    );
    let kept = "/opt/homebrew/Caskroom/azlin-writer/0.3.0/AzWriter.app/Contents/MacOS/AzWriter";
    assert_eq!(
        owner(&computer, InstallKind::SystemPackageManager, kept),
        Owner::Homebrew
    );
}

#[test]
fn a_copy_of_winget_is_no_download_by_hand() {
    let (_dir, computer) = linux("");
    let person = r"C:\Users\Ann\AppData\Local\Microsoft\WinGet\Packages\Azlin.Docs_Microsoft.Winget.Source_8wekyb3d8bbwe\AzWriter.exe";
    let link = r"C:\Users\Ann\AppData\Local\Microsoft\WinGet\Links\azwriter.exe";
    assert_eq!(
        owner(&computer, InstallKind::UserWritable, link),
        Owner::Winget
    );
    let everybody = r"C:\Program Files\WinGet\Packages\Azlin.Docs_Microsoft.Winget.Source_8wekyb3d8bbwe\AzWriter.exe";
    assert_eq!(
        owner(&computer, InstallKind::UserWritable, person),
        Owner::Winget
    );
    assert_eq!(
        owner(&computer, InstallKind::ReadOnly, everybody),
        Owner::Winget
    );
    assert_eq!(
        owner(
            &computer,
            InstallKind::UserWritable,
            r"C:\Users\Ann\Downloads\AzWriter.exe"
        ),
        Owner::Elsewhere
    );
    assert_eq!(
        Owner::Winget.update_command(&writer()),
        "winget upgrade -e --id Azlin.Docs"
    );
}

#[test]
fn what_azworkspace_installed_is_its_own() {
    let (_dir, computer) = linux("ID=fedora\n");
    let program = Path::new("/home/ann/.azlin/apps/azwriter/current/AzWriter");
    assert_eq!(
        computer.owner(InstallKind::UserWritable, program, true, &writer()),
        Owner::Manager
    );
    assert_eq!(
        computer.owner(InstallKind::UserWritable, program, false, &writer()),
        Owner::Elsewhere
    );
    assert_eq!(Owner::Manager.update_command(&writer()), "");
    assert_eq!(
        Owner::Homebrew.update_command(&writer()),
        "brew upgrade --cask azlin-writer"
    );
    assert_eq!(
        Owner::Flatpak.update_command(&writer()),
        "flatpak update io.azlin.docs"
    );
    assert_eq!(
        Owner::Dnf.update_command(&writer()),
        "sudo dnf upgrade azlin-writer"
    );
}

#[test]
fn only_a_copy_of_azworkspace_takes_part_in_a_slow_rollout() {
    let others = [
        Owner::Homebrew,
        Owner::Apt,
        Owner::Dnf,
        Owner::Pacman,
        Owner::Flatpak,
        Owner::Snap,
        Owner::Winget,
        Owner::WindowsStore,
        Owner::System,
        Owner::Elsewhere,
        Owner::ReadOnly,
    ];
    for owner in others {
        for channel in Channel::ALL {
            assert_eq!(owner.audience(channel), Audience::NotifyOnly, "{owner:?}");
        }
        assert_eq!(
            owner.is_of_the_person(),
            owner == Owner::Elsewhere,
            "{owner:?}"
        );
    }
    assert_eq!(Owner::Manager.audience(Channel::Stable), Audience::Gated);
    assert_eq!(Owner::Manager.audience(Channel::Beta), Audience::Tester);
    assert!(Owner::Manager.is_of_the_person());
}

/// The person copies the line into a terminal.
#[test]
fn a_name_that_is_not_plain_gets_no_command() {
    let owners = [
        Owner::Homebrew,
        Owner::Apt,
        Owner::Dnf,
        Owner::Pacman,
        Owner::Snap,
        Owner::Flatpak,
        Owner::Winget,
    ];
    for bad in [
        "a; reboot",
        "$(reboot)",
        "a b",
        "a\nreboot",
        "a`b`",
        "ä",
        "a&b",
        "a|b",
        "a'b",
        "a>b",
    ] {
        assert_eq!(PackageName::checked(bad), None, "{bad}");
        let packages = Packages::of(&format!("Az{bad}"), &format!("io.azlin.{bad}"));
        for owner in owners {
            assert_eq!(owner.update_command(&packages), "", "{owner:?} {bad}");
        }
    }
    for bad in ["", "-y", "--force"] {
        assert_eq!(PackageName::checked(bad), None, "{bad}");
    }
    for owner in owners {
        let command = owner.update_command(&writer());
        assert!(
            command.ends_with("azlin-writer")
                || command.ends_with("docs")
                || command.ends_with("Docs"),
            "{command}"
        );
    }
    let apt = "sudo apt update && sudo apt install --only-upgrade azlin-writer";
    assert_eq!(Owner::Apt.update_command(&writer()), apt);
}
