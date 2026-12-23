//! `azci native box`: what a machine needs once, by its administrator, before azci can make the boxes of native jobs without a right on it.
//!
//! Ubuntu lets a program without rights make namespaces only when AppArmor has a profile for it: the profile names this azci, for the user who
//! called sudo, and nothing else. Whatever lies at that path has the right, and what it starts can have it too: programs of the user that may write
//! there could make namespaces, as on any machine without this rule of Ubuntu. The other two are settings of systemd: the services of the user go on when nobody is logged in, and the user may
//! give out the processors. Each change is said before it is made, and what is there already is left alone.

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

const RESTRICTED: &str = "/proc/sys/kernel/apparmor_restrict_unprivileged_userns";
const DELEGATED: &str = "/etc/systemd/system/user@.service.d/azci.conf";

/// The profile: everything that this program may do already, and namespaces.
fn profile(name: &str, program: &str) -> String {
    format!(
        "# Written by `sudo azci native box`. The boxes of native jobs are made by this program without root: it needs namespaces of its own.\nabi <abi/4.0>,\ninclude <tunables/global>\n\nprofile {name} {program} flags=(unconfined) {{\n  userns,\n}}\n"
    )
}

/// A path that means the same in the language of AppArmor.
fn plain(program: &Path) -> Result<&str, String> {
    program
        .to_str()
        .filter(|path| path.starts_with('/') && path.bytes().all(|b| b.is_ascii_alphanumeric() || b"/._+-".contains(&b)))
        .ok_or_else(|| format!("{}: AppArmor has a meaning of its own for a sign in this path; put azci into another folder", program.display()))
}

fn run(program: &str, args: &[&str]) -> Result<(), String> {
    let out = Command::new(program).args(args).stdin(Stdio::null()).output().map_err(|e| format!("{program}: {e}"))?;
    if out.status.success() { Ok(()) } else { Err(format!("{program} {}: {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim())) }
}

fn put(path: &Path, text: &str) -> Result<(), String> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder).map_err(|e| crate::fsio::io_error(folder, &e))?;
    }
    fs::write(path, text).map_err(|e| crate::fsio::io_error(path, &e))
}

/// Whether the arguments ask for it: this command opens no folder of azci, since it runs as root for somebody else.
pub fn is_asked(args: &[String]) -> bool {
    matches!(args, [native, word] if native == "native" && word == "box")
}

pub fn command() -> Result<u8, String> {
    let own = std::env::current_exe().and_then(fs::canonicalize).map_err(|e| format!("where this program is: {e}"))?;
    if !cfg!(target_os = "linux") {
        return Err("only Linux makes these boxes".to_string());
    }
    if crate::native_linux::current_uid() != 0 {
        return Err(format!("this is for the administrator of the machine: sudo {} native box", own.display()));
    }
    let user = std::env::var("SUDO_USER").ok().filter(|user| !user.is_empty() && user != "root" && user.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)));
    let uid = std::env::var("SUDO_UID").ok().and_then(|uid| uid.parse::<u32>().ok()).filter(|uid| *uid != 0);
    let (Some(user), Some(uid)) = (user, uid) else { return Err("start it with sudo as the user whose jobs run here: it is for that user".to_string()) };

    if fs::read_to_string(RESTRICTED).is_ok_and(|text| text.trim() == "1") {
        let name = format!("azci-box-{uid}");
        let file = PathBuf::from("/etc/apparmor.d").join(&name);
        let text = profile(&name, plain(&own)?);
        if fs::read_to_string(&file).is_ok_and(|there| there == text) {
            crate::say(&format!("{} is there", file.display()));
        } else {
            crate::say(&format!("{}: the program at {} may make namespaces, and what it starts", file.display(), own.display()));
            put(&file, &text)?;
        }
        run("apparmor_parser", &["--replace", &file.display().to_string()])?;
    }
    crate::say(&format!("the services of {user} go on when nobody is logged in"));
    run("loginctl", &["enable-linger", &user])?;
    let given = format!("/sys/fs/cgroup/user.slice/user-{uid}.slice/user@{uid}.service/cgroup.controllers");
    // the systemd of a user who was not logged in starts with the line above, and takes a moment
    let until = Instant::now() + Duration::from_secs(20);
    let given = loop {
        match fs::read_to_string(&given) {
            Ok(text) => break text,
            Err(e) if Instant::now() > until => return Err(format!("{given}: {e}")),
            Err(_) => std::thread::sleep(Duration::from_millis(200)),
        }
    };
    if !given.split_whitespace().any(|name| name == "cpu") {
        crate::say(&format!("{DELEGATED}: users give out processors to their services; it counts after the next start of the machine"));
        put(Path::new(DELEGATED), "# Written by `sudo azci native box`.\n[Service]\nDelegate=cpu cpuset io memory pids\n")?;
        run("systemctl", &["daemon-reload"])?;
    }
    crate::say("this machine is ready for the boxes of native jobs");
    Ok(0)
}

#[cfg(test)]
#[path = "own_box_setup_test.rs"]
mod tests;
