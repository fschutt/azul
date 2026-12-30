//! Who installed a copy of an app, and so who brings it a new version.
//!
//! A copy of a package manager is never replaced by us. The person is told its name and the command: "Update through dnf". A wrong name is worse
//! than none, so a copy whose manager is not known gets no command.
//!
//! No azul types here: tested without a window.

use std::path::{Path, PathBuf};

use super::{audience_for, Audience, InstallKind};
use crate::azlin_config::Channel;

/// The name of a package that can stand in a line which the person copies into a terminal: with `a; reboot` in it the line would do more than it says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackageName(String);

impl PackageName {
    /// `None`: a sign that is no letter, digit or one of `.+-_/`, or a `-` in front, which would be an option.
    #[must_use]
    pub fn checked(name: &str) -> Option<PackageName> {
        let is_plain = |c: char| c.is_ascii_alphanumeric() || ".+-_/".contains(c);
        let is_good = !name.is_empty() && !name.starts_with('-') && name.chars().all(is_plain);
        is_good.then(|| PackageName(name.to_string()))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// What an app is called at the package managers. A name that is not plain is missing, and then there is no command with it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Packages {
    /// At Homebrew, apt, dnf, pacman and Snap: `azlin-writer`.
    pub plain: Option<PackageName>,
    /// The one id of the app on every system: `io.azlin.docs`.
    pub flatpak: Option<PackageName>,
    /// `Azlin.Docs`.
    pub winget: Option<PackageName>,
}

impl Packages {
    /// The names of the app `name` (`AzWriter`) with the id `id` (`io.azlin.docs`).
    #[must_use]
    pub fn of(name: &str, id: &str) -> Packages {
        let short = name.strip_prefix("Az").unwrap_or(name);
        let slug = id.rsplit('.').next().unwrap_or_default();
        let mut letters = slug.chars();
        let first = letters.next();
        Packages {
            plain: PackageName::checked(&format!("azlin-{}", short.to_ascii_lowercase())),
            flatpak: PackageName::checked(id),
            winget: first.and_then(|first| {
                PackageName::checked(&format!(
                    "Azlin.{}{}",
                    first.to_ascii_uppercase(),
                    letters.as_str()
                ))
            }),
        }
    }
}

/// Who owns an installed copy of an app.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Owner {
    /// AzWorkspace installed it: Update, Revert and Uninstall are its.
    Manager,
    Homebrew,
    Apt,
    Dnf,
    Pacman,
    Flatpak,
    Snap,
    Winget,
    /// An MSIX package, from the Microsoft Store or from winget.
    WindowsStore,
    /// It lies in a folder of the system, and it is not known who put it there.
    System,
    /// A copy the person can write to that AzWorkspace did not install: a download, a developer's build.
    Elsewhere,
    /// A copy that the person cannot write to.
    ReadOnly,
}

/// The computer that is looked at: `/`, or a folder in a test.
#[derive(Clone, Debug)]
pub struct Computer {
    root: PathBuf,
}

impl Computer {
    #[must_use]
    pub fn this() -> Computer {
        Computer::at(Path::new("/"))
    }

    #[must_use]
    pub fn at(root: &Path) -> Computer {
        Computer {
            root: root.to_path_buf(),
        }
    }

    /// The owner of the program at `program` that `kind` describes. `is_managed`: AzWorkspace's registration says that it installed it.
    #[must_use]
    pub fn owner(
        &self,
        kind: InstallKind,
        program: &Path,
        is_managed: bool,
        packages: &Packages,
    ) -> Owner {
        match kind {
            InstallKind::Snap => Owner::Snap,
            InstallKind::Flatpak => Owner::Flatpak,
            InstallKind::WindowsStore => Owner::WindowsStore,
            InstallKind::SystemPackageManager if is_of_homebrew(program) => Owner::Homebrew,
            InstallKind::SystemPackageManager => self.package_manager(),
            InstallKind::UserWritable if is_managed => Owner::Manager,
            InstallKind::UserWritable | InstallKind::ReadOnly if is_of_winget(program) => {
                Owner::Winget
            }
            InstallKind::UserWritable | InstallKind::ReadOnly
                if self.is_of_a_cask(program, packages) =>
            {
                Owner::Homebrew
            }
            InstallKind::UserWritable => Owner::Elsewhere,
            InstallKind::ReadOnly => Owner::ReadOnly,
        }
    }

    /// The package manager of this Linux, by the name that it gives itself. The program files say less: Debian has a package `rpm`, and Fedora
    /// has one `dpkg`.
    fn package_manager(&self) -> Owner {
        let text = ["etc/os-release", "usr/lib/os-release"]
            .iter()
            .find_map(|file| super::read_small_text(&self.root.join(file), 64 * 1024))
            .unwrap_or_default();
        let words = |key: &str| {
            text.lines()
                .find_map(|line| line.strip_prefix(key)?.strip_prefix('='))
                .map(|value| value.trim().trim_matches(['"', '\'']))
                .unwrap_or_default()
                .split_whitespace()
        };
        words("ID")
            .chain(words("ID_LIKE"))
            .find_map(|system| match system {
                "debian" | "ubuntu" => Some(Owner::Apt),
                "fedora" | "rhel" | "centos" => Some(Owner::Dnf),
                "arch" => Some(Owner::Pacman),
                // openSUSE has zypper, Alpine apk: there is no package of ours for them.
                _ => None,
            })
            .unwrap_or(Owner::System)
    }

    /// Homebrew puts the app of a cask into the folder for apps, like one that was downloaded by hand, and keeps a folder for the cask.
    fn is_of_a_cask(&self, program: &Path, packages: &Packages) -> bool {
        let Some(cask) = &packages.plain else {
            return false;
        };
        let is_an_app = program
            .components()
            .any(|part| part.as_os_str() == "Applications");
        is_an_app
            && ["opt/homebrew/Caskroom", "usr/local/Caskroom"]
                .iter()
                .any(|casks| self.root.join(casks).join(cask.as_str()).is_dir())
    }
}

fn is_of_homebrew(program: &Path) -> bool {
    program.components().any(|part| {
        ["homebrew", "Cellar", "Caskroom"]
            .iter()
            .any(|name| part.as_os_str() == *name)
    })
}

/// winget unpacks a program into `…\WinGet\Packages\<id>_<source>\`, for one person in a folder of that person, and may start it through a link in
/// `…\WinGet\Links\`. Read as text: the tests run on systems where `\` divides nothing.
fn is_of_winget(program: &Path) -> bool {
    let text = program
        .to_string_lossy()
        .replace('\\', "/")
        .to_ascii_lowercase();
    ["/winget/packages/", "/winget/links/"]
        .iter()
        .any(|folder| text.contains(folder))
}

impl Owner {
    /// Who is asked for in the list. Only AzWorkspace's own copies take part in a slow rollout: the others hear of a version when everybody gets it.
    #[must_use]
    pub fn audience(self, channel: Channel) -> Audience {
        let kind = match self {
            Owner::Manager => InstallKind::UserWritable,
            Owner::Homebrew
            | Owner::Apt
            | Owner::Dnf
            | Owner::Pacman
            | Owner::Flatpak
            | Owner::Snap
            | Owner::Winget
            | Owner::WindowsStore
            | Owner::System
            | Owner::Elsewhere
            | Owner::ReadOnly => InstallKind::ReadOnly,
        };
        audience_for(kind, channel)
    }

    /// Whether the person can put the new version in place, with AzWorkspace or with a download. Everybody else is only told of it.
    #[must_use]
    pub const fn is_of_the_person(self) -> bool {
        match self {
            Owner::Manager | Owner::Elsewhere => true,
            Owner::Homebrew
            | Owner::Apt
            | Owner::Dnf
            | Owner::Pacman
            | Owner::Flatpak
            | Owner::Snap
            | Owner::Winget
            | Owner::WindowsStore
            | Owner::System
            | Owner::ReadOnly => false,
        }
    }

    /// The line that brings an app its new version through its owner, for the person to copy. It is never run by us. Empty: there is none to show, or
    /// the name of the package is not plain.
    ///
    /// A value goes into a line for a shell here, and `shell_text_gate` does not see it: the beginning and the name are put together by a format that
    /// has no mark of a shell. The check of the name makes this place safe, not the gate: `PackageName` lets no sign through that a shell reads. So
    /// nothing but a `PackageName` may ever get into this line.
    #[must_use]
    pub fn update_command(self, packages: &Packages) -> String {
        let (beginning, name) = match self {
            Owner::Homebrew => ("brew upgrade --cask", &packages.plain),
            // one line: of two lines that are pasted, the second can get lost while sudo asks for the password
            Owner::Apt => (
                "sudo apt update && sudo apt install --only-upgrade",
                &packages.plain,
            ),
            Owner::Dnf => ("sudo dnf upgrade", &packages.plain),
            // pacman supports no update of one package alone
            Owner::Pacman => ("sudo pacman -Syu", &packages.plain),
            Owner::Snap => ("sudo snap refresh", &packages.plain),
            Owner::Flatpak => ("flatpak update", &packages.flatpak),
            Owner::Winget => ("winget upgrade -e --id", &packages.winget),
            Owner::Manager
            | Owner::WindowsStore
            | Owner::System
            | Owner::Elsewhere
            | Owner::ReadOnly => return String::new(),
        };
        name.as_ref()
            .map(|name| format!("{beginning} {}", name.as_str()))
            .unwrap_or_default()
    }

    /// The owner's name for "Update through ..."; `None` when there is no name to say.
    #[must_use]
    pub const fn name(self) -> Option<&'static str> {
        match self {
            Owner::Homebrew => Some("Homebrew"),
            Owner::Apt => Some("apt"),
            Owner::Dnf => Some("dnf"),
            Owner::Pacman => Some("pacman"),
            Owner::Flatpak => Some("Flatpak"),
            Owner::Snap => Some("Snap"),
            Owner::Winget => Some("winget"),
            // winget installs an MSIX package into the same folder, and the path does not tell the two apart
            Owner::WindowsStore => Some("Microsoft Store / winget"),
            Owner::Manager | Owner::System | Owner::Elsewhere | Owner::ReadOnly => None,
        }
    }
}

#[cfg(test)]
#[path = "owner_test.rs"]
mod tests;
