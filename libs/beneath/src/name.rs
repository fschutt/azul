//! What one name of a path may be on each system.
//!
//! Example: on Windows `C:x` leaves its folder, `a.txt:s` is a second content of `a.txt`, and `NUL` is a device. On Linux all three are
//! ordinary names. [`NameProblem`] is the one table of such rows, and each row says on which system it counts.

/// The systems a name may have to live on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum System {
    Windows,
    Macos,
    Linux,
}

impl System {
    /// Every system.
    pub const ALL: [System; 3] = [System::Windows, System::Macos, System::Linux];

    /// The system this code runs on.
    #[must_use]
    pub const fn here() -> System {
        if cfg!(windows) {
            System::Windows
        } else if cfg!(any(target_os = "macos", target_os = "ios")) {
            System::Macos
        } else {
            System::Linux
        }
    }

    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            System::Windows => "Windows",
            System::Macos => "macOS",
            System::Linux => "Linux",
        }
    }
}

/// The longest name of one file or folder a synced folder takes, in bytes (what every common
/// file system holds).
pub const NAME_MAX_BYTES: usize = 255;

/// What one name of a path must not be: the rows of the one table every key is checked against,
/// in the order they are asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NameProblem {
    /// Nothing between two slashes.
    Empty,
    /// `.`: the folder itself.
    Dot,
    /// `..`: the folder above, out of the folder.
    DotDot,
    /// A NUL: where the system ends the name.
    Nul,
    /// A backslash: a separator on Windows, so one name would be two there.
    Backslash,
    /// A `:`: on Windows `C:x` is relative to drive C's current folder (a path built from it
    /// leaves its root) and `a.txt:s` is an alternate data stream of `a.txt`.
    Colon,
    /// `<`, `>`, `"`, `|`, `?`, `*` or `/`: Windows refuses them in a name.
    WindowsCharacter,
    /// A control character below the space: Windows refuses it, and it hides in a list.
    ControlBelowSpace,
    /// DEL or a C1 control character: a disk takes it, but it hides in a list.
    OtherControl,
    /// A Unicode noncharacter: no text may hold one.
    Noncharacter,
    /// A dot or a space at the end: Windows drops it, so two names would be one file there.
    TrailingDotOrSpace,
    /// A device name (`CON`, `AUX`, `NUL`, `COM1`, ...), alone or before a dot: Windows opens
    /// the device instead.
    DeviceName,
    /// Longer than [`NAME_MAX_BYTES`].
    TooLong,
}

impl NameProblem {
    /// Every row, in the order a name is asked: the first that holds is the one said.
    pub const ALL: [NameProblem; 13] = [
        NameProblem::Empty,
        NameProblem::Dot,
        NameProblem::DotDot,
        NameProblem::Nul,
        NameProblem::Backslash,
        NameProblem::Colon,
        NameProblem::WindowsCharacter,
        NameProblem::ControlBelowSpace,
        NameProblem::OtherControl,
        NameProblem::Noncharacter,
        NameProblem::TrailingDotOrSpace,
        NameProblem::DeviceName,
        NameProblem::TooLong,
    ];

    /// Whether `name` (one name of a path, no slash) has this problem.
    #[must_use]
    pub fn holds(self, name: &str) -> bool {
        match self {
            NameProblem::Empty => name.is_empty(),
            NameProblem::Dot => name == ".",
            NameProblem::DotDot => name == "..",
            NameProblem::Nul => name.contains('\0'),
            NameProblem::Backslash => name.contains('\\'),
            NameProblem::Colon => name.contains(':'),
            NameProblem::WindowsCharacter => name
                .chars()
                .any(|c| matches!(c, '<' | '>' | '"' | '|' | '?' | '*' | '/')),
            NameProblem::ControlBelowSpace => name.chars().any(|c| c < ' '),
            NameProblem::OtherControl => name
                .chars()
                .any(|c| c == '\u{7f}' || ('\u{80}'..='\u{9f}').contains(&c)),
            NameProblem::Noncharacter => name.chars().any(|c| {
                let o = u32::from(c);
                (0xFDD0..=0xFDEF).contains(&o) || (o & 0xFFFE) == 0xFFFE
            }),
            NameProblem::TrailingDotOrSpace => name.ends_with('.') || name.ends_with(' '),
            NameProblem::DeviceName => {
                is_windows_device_name(name.split('.').next().unwrap_or(name))
            }
            NameProblem::TooLong => name.len() > NAME_MAX_BYTES,
        }
    }

    /// Whether a disk of `system` cannot take a name with this problem as it is meant: the path
    /// would leave its folder, or name a stream, a drive, a device or another file there.
    #[must_use]
    pub fn refused_on(self, system: System) -> bool {
        match self {
            NameProblem::Empty
            | NameProblem::Dot
            | NameProblem::DotDot
            | NameProblem::Nul
            | NameProblem::Backslash => true,
            NameProblem::Colon
            | NameProblem::WindowsCharacter
            | NameProblem::ControlBelowSpace
            | NameProblem::TrailingDotOrSpace
            | NameProblem::DeviceName => system == System::Windows,
            NameProblem::OtherControl | NameProblem::Noncharacter | NameProblem::TooLong => false,
        }
    }

    /// Whether a synced name may never have it, on any system. The other rows only Windows
    /// refuses: another system keeps such a name and says Windows cannot hold it.
    #[must_use]
    pub fn refused_for_sync(self) -> bool {
        !matches!(
            self,
            NameProblem::Colon
                | NameProblem::WindowsCharacter
                | NameProblem::TrailingDotOrSpace
                | NameProblem::DeviceName
        )
    }

    /// Why, as a drive's refusal says it.
    #[must_use]
    pub fn reason(self) -> &'static str {
        match self {
            NameProblem::Empty => "it has an empty path segment",
            NameProblem::Dot => "it has a \".\" segment",
            NameProblem::DotDot => "it climbs out of its folder (\"..\")",
            NameProblem::Nul => "it contains a NUL character",
            NameProblem::Backslash => "it contains a backslash",
            NameProblem::Colon => "a \":\" in a name means a drive or a stream on Windows",
            NameProblem::WindowsCharacter | NameProblem::ControlBelowSpace => {
                "it has a character Windows does not allow in a name"
            }
            NameProblem::OtherControl => "it has a control character",
            NameProblem::Noncharacter => "it has a Unicode noncharacter",
            NameProblem::TrailingDotOrSpace => {
                "Windows drops a dot or a space at the end of a name"
            }
            NameProblem::DeviceName => "it is a device name on Windows (CON, AUX, NUL, COM1, ...)",
            NameProblem::TooLong => "a name in it is longer than 255 bytes",
        }
    }
}

/// The first row of the table that `name` breaks among those `counts` keeps.
#[must_use]
pub fn name_problem(name: &str, counts: impl Fn(NameProblem) -> bool) -> Option<NameProblem> {
    NameProblem::ALL
        .into_iter()
        .find(|problem| counts(*problem) && problem.holds(name))
}

/// Why Windows cannot take `name` as one name of a path on disk, or `None`: the first row of the
/// table Windows refuses ([`NameProblem::refused_on`]).
#[must_use]
pub fn windows_name_problem(name: &str) -> Option<&'static str> {
    name_problem(name, |problem| problem.refused_on(System::Windows)).map(NameProblem::reason)
}

/// Whether `stem` (a name up to its first dot) is a name Windows keeps for a device, in any
/// case and with spaces after it: `CON`, `PRN`, `AUX`, `NUL`, `CONIN$`, `CONOUT$`, and `COM` or
/// `LPT` with one digit (0 to 9, or a superscript 1, 2 or 3).
#[must_use]
pub fn is_windows_device_name(stem: &str) -> bool {
    let upper = stem.trim_end_matches(' ').to_uppercase();
    matches!(
        upper.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || ["COM", "LPT"].into_iter().any(|p| {
        upper.strip_prefix(p).is_some_and(|n| {
            let mut c = n.chars();
            matches!(
                (c.next(), c.next()),
                (Some('0'..='9' | '\u{b9}' | '\u{b2}' | '\u{b3}'), None)
            )
        })
    })
}

/// Whether some disk reads `name` as the hidden folder `.` and `word`, for example `.git`. The rules are those of git itself (`is_hfs_dotgit`,
/// `is_ntfs_dotgit`): upper and lower case, code points that a Mac does not see, a stream of Windows behind a colon, dots and spaces at the end,
/// and the short name `GIT~1`.
///
/// `word` is in lower case and has at most six letters: a short name of Windows keeps no more of it.
#[must_use]
pub(crate) fn reads_as(name: &str, word: &str) -> bool {
    let unseen = |c: char| matches!(u32::from(c), 0x200c..=0x200f | 0x202a..=0x202e | 0x206a..=0x206f | 0xfeff);
    let seen: String = name.chars().take_while(|c| *c != ':').filter(|c| !unseen(*c)).collect();
    let seen = seen.trim_end_matches(['.', ' ']).to_lowercase();
    let short = |rest: &str| {
        rest.strip_prefix('~')
            .is_some_and(|number| !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()))
    };
    seen.strip_prefix('.') == Some(word) || seen.strip_prefix(word).is_some_and(short)
}
