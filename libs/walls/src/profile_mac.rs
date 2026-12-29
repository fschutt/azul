//! The beginning of each sandbox profile on a Mac: what a program needs before its first line, and no more. The engine of a job, a native job and the
//! engine of an app all begin with [`START`] and add their own lines, so a line that is too wide is mended once.
//!
//! A profile is a text for `/usr/bin/sandbox-exec`. Two habits of such texts opened more than we knew (read in the library of macOS 15.5, 29 December
//! 2026):
//!
//! - `(import "system.sb")` takes over whatever Apple writes into that file, now or with the next macOS. Example: all services whose name an app gave
//!   itself, and every number that `sysctl` tells. So there is no import here, and each line names what it opens.
//! - `(version 1)` loads a list of 31 `allow` lines for old profiles, which `(deny default)` does not take back. Example: with it a program asks about
//!   every process of the machine (`process-info*`). Version 3, the newest that Apple's own files use, has six of them, and they are closed here.
//!
//! What a macOS that is newer than these lines needs more is refused, so a program then does not start. That is meant: the try before each job says so.

/// The common beginning. The last rule that fits counts, so what a profile adds goes after it.
pub static START: &str = r#"(version 3)
(deny default)
; what version 3 opens by itself
(deny file-lock mach-task-exception-port-set mach-task-special-port* process-info-sandbox-container sandbox-check syscall-mig)

; the libraries of macOS. They lie in one big file, which is under /System/Volumes/Preboot and is called /System/Cryptexes/OS
(allow file-read* file-test-existence file-map-executable
  (subpath "/usr/lib") (subpath "/System/Library/Frameworks") (subpath "/System/Library/PrivateFrameworks")
  (subpath "/System/Cryptexes/OS") (subpath "/System/Volumes/Preboot/Cryptexes/OS"))
(allow file-read* file-test-existence (literal "/"))
(allow file-read-metadata file-test-existence
  (path-ancestors "/System/Library/Frameworks") (path-ancestors "/System/Cryptexes/OS") (path-ancestors "/System/Volumes/Preboot/Cryptexes/OS") (path-ancestors "/usr/lib"))
; these three are links into /private
(allow file-read-metadata file-test-existence (literal "/etc") (literal "/tmp") (literal "/var"))
; the loader asks whether the signature of a library is good, and whether it is in a sandbox
(allow system-fcntl (fcntl-command F_ADDFILESIGS_RETURN F_CHECK_LV F_GETPATH F_GETFD F_SETFD F_GETPROTECTIONCLASS F_GETSIGSINFO F_NOCACHE F_SPECULATIVE_READ))
(allow system-mac-syscall (mac-policy-name "AMFI" "vnguard"))
(allow system-mac-syscall (require-all (mac-policy-name "Sandbox") (require-any (mac-syscall-number 2) (mac-syscall-number 67))))
; Apple notes that programs crash at their start without this one. It names no service: those are closed until a profile names them
(allow mach-bootstrap)

(allow file-read* file-test-existence (literal "/dev/random") (literal "/dev/urandom"))
(allow file-read* file-write-data file-test-existence (literal "/dev/null") (literal "/dev/zero"))

; about itself only
(allow process-info* (target self))
(allow signal (target self))
; numbers of the machine: its processor, its memory, the version of macOS. No list of processes
(allow sysctl-read
  (sysctl-name-prefix "hw.") (sysctl-name-prefix "machdep.cpu.")
  (sysctl-name "kern.argmax" "kern.hostname" "kern.maxfilesperproc" "kern.ngroups" "kern.osproductversion" "kern.osproductversioncompat"
    "kern.osrelease" "kern.ostype" "kern.osversion" "kern.secure_kernel" "kern.usrstack64" "kern.version" "machdep.ptrauth_enabled"
    "security.mac.lockdown_mode_state" "sysctl.proc_translated" "vm.loadavg" "vm.pagesize"))

; the calls of the kernel by their numbers: all open. A list of names takes the place of these three lines when it has run on a Mac
(allow syscall-unix)
(allow syscall-mach)
(allow syscall-mig)
"#;

/// The settings of a socket, for a profile that opens a port or a socket file. The names are all that a profile can say: on which level of the network a
/// number is meant, it does not ask. Example: number 1 is `SO_DEBUG` and `TCP_NODELAY`.
pub static SOCKETS: &str = r#"(allow socket-option-get socket-option-set
  (socket-option-name SO_BROADCAST SO_DEBUG SO_ERROR SO_KEEPALIVE SO_LINGER SO_NOSIGPIPE SO_NREAD SO_RCVBUF SO_RCVTIMEO SO_REUSEADDR SO_REUSEPORT
    SO_SNDBUF SO_SNDTIMEO SO_TYPE))
"#;

/// The rules of a profile that open something as a whole, without a path, a name or a number. For the tests of each profile: what stands in this list is
/// decided by a person, one by one. Example: `(allow process-fork)` is in it, and `(allow file-read* (literal "/"))` is not.
#[must_use]
pub fn open_as_a_whole(profile: &str) -> Vec<&str> {
    let rules = profile.split("(allow ").skip(1);
    rules.filter_map(|rule| rule.split_once(')').map(|(names, _)| names)).filter(|names| !names.contains('(')).map(str::trim).collect()
}

/// What is wrong with a profile as a text: a bracket or a quotation mark that has no partner, or an import.
///
/// # Errors
///
/// A sentence that says it.
pub fn checked(profile: &str) -> Result<(), String> {
    let rules: String = profile.lines().filter(|line| !line.trim_start().starts_with(';')).map(|line| format!("{line}\n")).collect();
    let mut open = 0u32;
    for (number, piece) in rules.split('"').enumerate() {
        // every second piece is the text between two marks
        for letter in piece.chars().filter(|_| number % 2 == 0) {
            open = match letter {
                '(' => open + 1,
                ')' => open.checked_sub(1).ok_or("a bracket is closed that was never opened")?,
                _ => open,
            };
        }
    }
    if open > 0 {
        return Err(format!("{open} brackets are not closed"));
    }
    if rules.matches('"').count() % 2 != 0 {
        return Err("a quotation mark has no partner".to_string());
    }
    if rules.contains("(import") {
        return Err("an import opens what another file says".to_string());
    }
    Ok(())
}

#[cfg(test)]
#[path = "profile_mac_test.rs"]
mod tests;
