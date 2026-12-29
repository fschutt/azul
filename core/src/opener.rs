//! Hands a link or a file to the program that the person uses for it: the browser, the mail program, a picture viewer.
//!
//! There are three doors, because the texts come from different hands.
//!
//! - [`open_link`] is for an address that stood in a text, which somebody else may have written. It opens web, mail and phone
//!   addresses, and `azlin:` links, which any web page can open too. `file://server/share/x.exe` in a shared note is refused:
//!   Windows would sign in to that server and start the program.
//! - [`open_file`] is for a file or folder on this computer.
//! - [`open_settings`] is for a settings page of the system. Its address is written in our source, so it is `&'static str`.
//!
//! No address passes through a shell. macOS and Linux start `open` and `xdg-open` with the target as one argument, Windows is
//! asked with `ShellExecuteW`, and a phone goes through a hook of its shell.

use alloc::string::{String, ToString};
use core::fmt;

/// What an address opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkKind {
    /// `https:` and `http:`: the browser.
    Web,
    /// `mailto:`: the mail program.
    Mail,
    /// `tel:`: the phone.
    Phone,
    /// `azlin:`: one of our own apps, such as `azlin://meet/...` for a call.
    OwnApp,
}

/// Why something did not open. [`fmt::Display`] is the sentence for the person.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotOpened {
    /// The address is of another kind than those of [`LinkKind`].
    OtherKind(String),
    /// The path is not absolute, or it names another computer or a device.
    NotOnThisComputer(String),
    /// There is no such file or folder.
    Missing(String),
    /// The system has no program for it, or the program did not start.
    NoProgram(String),
}

impl fmt::Display for NotOpened {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::OtherKind(what) => {
                write!(
                    f,
                    "\u{201c}{what}\u{201d} was not opened: only web, mail and phone links are."
                )
            }
            Self::NotOnThisComputer(what) => {
                write!(
                    f,
                    "\u{201c}{what}\u{201d} was not opened: it is not a file on this computer."
                )
            }
            Self::Missing(what) => write!(f, "\u{201c}{what}\u{201d} is not there any more."),
            Self::NoProgram(what) => write!(
                f,
                "This computer has no program that opens \u{201c}{what}\u{201d}."
            ),
        }
    }
}

#[cfg(feature = "std")]
impl std::error::Error for NotOpened {}

/// The kind of `address`, or `None` for one that [`open_link`] refuses. It is judged by the text that the system gets, so a parsed
/// address whose fields say something else cannot slip through.
///
/// A mail address with an `attach` field is refused. Some mail programs put that file into the mail: `mailto:a@b?attach=/etc/passwd`.
#[must_use]
pub fn link_kind(address: &str) -> Option<LinkKind> {
    if address.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return None;
    }
    let (scheme, rest) = address.split_once(':')?;
    if rest.is_empty() {
        return None;
    }
    let is = |name: &str| scheme.eq_ignore_ascii_case(name);
    if is("https") || is("http") {
        rest.starts_with("//").then_some(LinkKind::Web)
    } else if is("mailto") {
        let attaches = rest.split_once('?').is_some_and(|(_, fields)| {
            fields.split('&').any(|field| {
                field.to_ascii_lowercase().starts_with("attach")
                    || field.contains('%') && !plain_name(field)
            })
        });
        (!attaches).then_some(LinkKind::Mail)
    } else if is("tel") {
        Some(LinkKind::Phone)
    } else if is("azlin") {
        Some(LinkKind::OwnApp)
    } else {
        None
    }
}

/// Whether the name of a mail field is written without escapes: `%61ttach=` is `attach=`.
fn plain_name(field: &str) -> bool {
    !field.split('=').next().unwrap_or_default().contains('%')
}

/// Whether the text of `path` names a place on this computer, before the disk is asked. On Windows even the question whether
/// `\\server\share\x` exists signs in to that server.
///
/// Elsewhere that is an absolute path. On Windows it is a drive and a folder (`C:\a`, `C:/a`) without another colon, which would
/// name a hidden stream of the file.
#[must_use]
pub fn is_local_path(path: &str, windows: bool) -> bool {
    if path.contains('\0') {
        return false;
    }
    if !windows {
        return path.starts_with('/');
    }
    match path.as_bytes() {
        [letter, b':', b'\\' | b'/', ..] => {
            letter.is_ascii_alphabetic() && !path.get(2..).unwrap_or_default().contains(':')
        }
        _ => false,
    }
}

/// Opens an address that stood in a text. The answer comes as soon as the program was started; the page itself may still fail.
///
/// # Errors
/// The address is not one of [`LinkKind`], or no program takes it.
#[cfg(feature = "std")]
pub fn open_link(address: &str) -> Result<LinkKind, NotOpened> {
    let kind = link_kind(address).ok_or_else(|| NotOpened::OtherKind(shown(address)))?;
    start(
        crate::run_mode::test_hooks(),
        Target::Address(address),
        std::env::consts::OS,
        &mut run,
    )?;
    Ok(kind)
}

/// Opens a file in its program, or a folder in the file manager.
///
/// # Errors
/// The path is not on this computer or not there, or no program takes it.
#[cfg(feature = "std")]
pub fn open_file(path: &str) -> Result<(), NotOpened> {
    let hooks = crate::run_mode::test_hooks();
    if !is_local_path(path, cfg!(windows)) {
        return Err(NotOpened::NotOnThisComputer(shown(path)));
    }
    if !hooks.open_nothing && !std::path::Path::new(path).exists() {
        return Err(NotOpened::Missing(shown(path)));
    }
    start(hooks, Target::Path(path), std::env::consts::OS, &mut run)
}

/// Opens a settings page of the system, such as `ms-settings:privacy-webcam`.
///
/// # Errors
/// The system has no such page.
#[cfg(feature = "std")]
pub fn open_settings(page: &'static str) -> Result<(), NotOpened> {
    start(
        crate::run_mode::test_hooks(),
        Target::Address(page),
        std::env::consts::OS,
        &mut run,
    )
}

/// An address or a path as a sentence can hold it.
fn shown(text: &str) -> String {
    const MOST: usize = 120;
    let mut short: String = text
        .chars()
        .filter(|c| !c.is_control())
        .take(MOST)
        .collect();
    if text.chars().nth(MOST).is_some() {
        short.push('\u{2026}');
    }
    short
}

/// What is opened. It has passed its check.
#[cfg(feature = "std")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Target<'a> {
    Address(&'a str),
    Path(&'a str),
}

/// Who opens it.
#[cfg(feature = "std")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Opener {
    /// A program that takes the target as its one argument.
    Program(&'static str),
    /// `ShellExecuteW`.
    Windows,
    /// The hook that the shell of a phone defines.
    Phone,
}

#[cfg(feature = "std")]
fn opener(target: Target<'_>, system: &str) -> Option<Opener> {
    match (system, target) {
        ("macos", _) => Some(Opener::Program("open")),
        ("windows", _) => Some(Opener::Windows),
        ("linux" | "freebsd" | "openbsd" | "netbsd" | "dragonfly", _) => {
            Some(Opener::Program("xdg-open"))
        }
        // a phone has no file manager to show a path in
        ("ios" | "android", Target::Address(_)) => Some(Opener::Phone),
        _ => None,
    }
}

/// Starts the opener of `system` (a name as in [`std::env::consts::OS`]) through `run`. A run of tests starts none and counts as opened.
#[cfg(feature = "std")]
fn start(
    hooks: &crate::run_mode::TestHooks,
    target: Target<'_>,
    system: &str,
    run: &mut dyn FnMut(Opener, &str) -> bool,
) -> Result<(), NotOpened> {
    if hooks.open_nothing {
        return Ok(());
    }
    let (Target::Address(text) | Target::Path(text)) = target;
    match opener(target, system) {
        Some(opener) if run(opener, text) => Ok(()),
        _ => Err(NotOpened::NoProgram(shown(text))),
    }
}

#[cfg(feature = "std")]
fn run(opener: Opener, target: &str) -> bool {
    match opener {
        Opener::Program(program) => run_program(program, target),
        Opener::Windows => run_windows(target),
        Opener::Phone => run_phone(target),
    }
}

/// Starts `program` with its streams closed. `xdg-open` may live as long as the browser, so a thread waits for its end; that also says
/// on stderr when it ended with an error (`xdg-open` ends with 3 when no program takes the address).
#[cfg(feature = "std")]
fn run_program(program: &'static str, target: &str) -> bool {
    use std::process::{Command, Stdio};
    let mut command = Command::new(program);
    command
        .arg(target)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(why) => {
            eprintln!("[azul][opener] {program} did not start: {why}");
            return false;
        }
    };
    let waits = std::thread::Builder::new()
        .name("azul-opener".to_string())
        .spawn(move || match child.wait() {
            Ok(status) if status.success() => {}
            Ok(status) => eprintln!("[azul][opener] {program}: {status}"),
            Err(why) => eprintln!("[azul][opener] {program}: {why}"),
        });
    drop(waits);
    true
}

/// Asks Windows to open `target`, on a thread of its own: a slow program must not hold the window up. After two seconds without an
/// answer it counts as opened.
#[cfg(all(feature = "std", windows))]
fn run_windows(target: &str) -> bool {
    use core::ffi::c_void;
    #[link(name = "shell32")]
    unsafe extern "system" {
        fn ShellExecuteW(
            owner: *mut c_void,
            verb: *const u16,
            file: *const u16,
            parameters: *const u16,
            folder: *const u16,
            show: i32,
        ) -> isize;
    }
    const SHOW_NORMAL: i32 = 1;
    /// Everything up to 32 is an error code.
    const LAST_ERROR: isize = 32;

    let file: alloc::vec::Vec<u16> = target.encode_utf16().chain(Some(0)).collect();
    let (sent, answer) = std::sync::mpsc::channel();
    let started = std::thread::Builder::new()
        .name("azul-opener".to_string())
        .spawn(move || {
            let null = core::ptr::null();
            // SAFETY: `file` ends with a zero and lives until the call returns; the other pointers may be null.
            let code = unsafe {
                ShellExecuteW(
                    core::ptr::null_mut(),
                    null,
                    file.as_ptr(),
                    null,
                    null,
                    SHOW_NORMAL,
                )
            };
            if code <= LAST_ERROR {
                eprintln!("[azul][opener] ShellExecuteW: {code}");
            }
            drop(sent.send(code > LAST_ERROR));
        });
    started.is_ok()
        && answer
            .recv_timeout(std::time::Duration::from_secs(2))
            .unwrap_or(true)
}

#[cfg(all(feature = "std", not(windows)))]
const fn run_windows(_target: &str) -> bool {
    false
}

/// The opener of the iOS shell (`dll/src/desktop/shell2/ios/open_url.rs`). `true` when the system took the address.
#[cfg(all(feature = "std", target_os = "ios"))]
extern "Rust" {
    fn azul_ios_open_url(url: &str) -> bool;
}

/// The opener of the Android shell (`dll/src/desktop/extra/url_opener.rs`). `true` when an activity started.
#[cfg(all(feature = "std", target_os = "android"))]
extern "Rust" {
    fn azul_android_open_url(url: &str) -> bool;
}

#[cfg(all(feature = "std", target_os = "ios"))]
fn run_phone(target: &str) -> bool {
    // SAFETY: the shell defines the symbol as a safe `fn(&str) -> bool` of the same build.
    unsafe { azul_ios_open_url(target) }
}

#[cfg(all(feature = "std", target_os = "android"))]
fn run_phone(target: &str) -> bool {
    // SAFETY: the shell defines the symbol as a safe `fn(&str) -> bool` of the same build.
    unsafe { azul_android_open_url(target) }
}

#[cfg(all(feature = "std", not(any(target_os = "ios", target_os = "android"))))]
const fn run_phone(_target: &str) -> bool {
    false
}

#[cfg(test)]
#[path = "opener_test.rs"]
mod opener_test;
