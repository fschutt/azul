//! Hands a link or a file to the system, for `azul_core::opener`. That module checks the text; here is one function for each system
//! that asks for the program: `NSWorkspace` on a Mac, `ShellExecuteW` on Windows, `xdg-open` on Linux, the shell of a phone.

use azul_core::opener::Target;

#[cfg(any(
    target_os = "linux",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "netbsd",
    target_os = "dragonfly"
))]
#[path = "linux.rs"]
mod system;
#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod system;
#[cfg(target_os = "windows")]
#[path = "windows.rs"]
mod system;

/// Installs the opener of this system in `azul-core`, once.
pub fn ensure_opener_backend() {
    let _first = azul_core::opener::install(open);
}

#[cfg(any(
    target_os = "macos",
    target_os = "windows",
    target_os = "linux",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "netbsd",
    target_os = "dragonfly"
))]
fn open(target: Target<'_>) -> bool {
    system::open(target)
}

/// A phone has no file manager that shows a path.
#[cfg(target_os = "ios")]
fn open(target: Target<'_>) -> bool {
    match target {
        Target::Address(address) => crate::desktop::shell2::ios::open_url::open(address),
        Target::Path(_) => false,
    }
}

/// A phone has no file manager that shows a path.
#[cfg(target_os = "android")]
fn open(target: Target<'_>) -> bool {
    match target {
        Target::Address(address) => super::url_opener::open(address),
        Target::Path(_) => false,
    }
}

#[cfg(not(any(
    target_os = "macos",
    target_os = "windows",
    target_os = "linux",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "netbsd",
    target_os = "dragonfly",
    target_os = "ios",
    target_os = "android"
)))]
fn open(_target: Target<'_>) -> bool {
    false
}

/// Asks the system on a thread of its own: finding the program can take seconds, and the window goes on painting. After two seconds
/// without an answer the target counts as opened.
#[cfg(any(target_os = "macos", target_os = "windows"))]
fn on_its_own_thread(ask: impl FnOnce() -> bool + Send + 'static) -> bool {
    let (sent, answer) = std::sync::mpsc::channel();
    let asks = std::thread::Builder::new()
        .name("azul-opener".to_string())
        .spawn(move || {
            let _nobody_waits = sent.send(ask());
        });
    asks.is_ok() && answer.recv_timeout(std::time::Duration::from_secs(2)).unwrap_or(true)
}

/// An address in the letters that `NSURL` takes on every version of macOS. Example: `https://a.example/ü?q=100%` becomes
/// `https://a.example/%C3%BC?q=100%25`. A letter that is written as a number already stays as it is.
#[cfg(any(test, target_os = "macos"))]
fn escaped(address: &str) -> String {
    use core::fmt::Write as _;
    let bytes = address.as_bytes();
    let is_number = |at: usize| {
        bytes
            .get(at + 1..at + 3)
            .is_some_and(|two| two.iter().all(u8::is_ascii_hexdigit))
    };
    let mut text = String::with_capacity(address.len());
    for (at, byte) in bytes.iter().enumerate() {
        let stays = match byte {
            b'%' => is_number(at),
            b'"' | b'<' | b'>' | b'\\' | b'^' | b'`' | b'{' | b'|' | b'}' => false,
            other => other.is_ascii_graphic(),
        };
        if stays {
            text.push(char::from(*byte));
        } else {
            let _always = write!(text, "%{byte:02X}");
        }
    }
    text
}

#[cfg(test)]
#[path = "mod_test.rs"]
mod tests;
