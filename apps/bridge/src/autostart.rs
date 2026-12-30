//! Starting the bridge at login, the way each system does it for a user's background program,
//! without an installer or administrator rights:
//!
//! - macOS: a LaunchAgent, `~/Library/LaunchAgents/io.azlin.bridge.plist` (`RunAtLoad`, restarted
//!   when it stops with an error, its errors into `<state>/bridge.log`).
//! - Linux: an XDG autostart entry, `<config>/autostart/azul-bridge.desktop` (GNOME, KDE, Xfce,
//!   ... start it with the desktop session).
//! - Windows: `AzlinBridge.vbs` in the user's Startup folder (`<roaming app data>\Microsoft\Windows\
//!   Start Menu\Programs\Startup`), which runs the bridge without a console window.
//!
//! Each runs `azul-bridge --state-dir <state> serve` from where the binary is now. `enable` writes
//! the file (it takes effect at the next login; `serve` starts it now), `disable` removes it.

use std::path::{Path, PathBuf};

use azul_appkit::login_item::{self, Kind, LoginItem, Names, Places};
pub use azul_appkit::login_item::System;

/// The LaunchAgent's label.
pub const LABEL: &str = "io.azlin.bridge";

const NAMES: Names = Names { label: LABEL, entry: "azul-bridge", script: "AzlinBridge" };

/// The program that serves: its file, and what stands before the bridge's own arguments (`bridge`, when the bridge is a
/// part of AzDrive).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Program {
    pub file: PathBuf,
    pub before: Vec<String>,
    /// Serve at login without a question of the keyring ([`crate::cli::Options::quiet`]).
    pub quiet: bool,
}

impl Program {
    /// This program, called with `before`.
    ///
    /// # Errors
    ///
    /// The system does not say where this program is.
    pub fn this(before: &[String], quiet: bool) -> Result<Program, String> {
        let file = login_item::this_program().map_err(|e| format!("where this program is: {e}"))?;
        Ok(Program { file, before: before.to_vec(), quiet })
    }

    /// The arguments that serve the state folder `state`.
    #[must_use]
    pub fn args(&self, state: &Path) -> Vec<String> {
        let mut args = self.before.clone();
        args.extend([String::from("--state-dir"), state.display().to_string()]);
        args.extend(self.quiet.then(|| String::from("--quiet")));
        args.push(String::from("serve"));
        args
    }
}

impl From<&Path> for Program {
    fn from(file: &Path) -> Program {
        Program { file: file.to_path_buf(), before: Vec::new(), quiet: false }
    }
}

/// The login item of `program` serving the state folder `state`.
fn item(program: &Program, state: &Path) -> LoginItem {
    LoginItem {
        names: NAMES,
        title: "Azlin Bridge",
        comment: "The Azlin drive's mail and files for other programs, on 127.0.0.1",
        program: program.file.clone(),
        args: program.args(state),
        kind: Kind::Service { log: state.join("bridge.log") },
    }
}

/// Where login items lie: `home` is the user's home folder, `config` the OS
/// config folder (`~/.config` on Linux, the roaming app data on Windows).
fn places(system: System, home: &Path, config: &Path) -> Places {
    Places { system, home: home.to_path_buf(), config: config.to_path_buf() }
}

/// Where the login item of `system` goes.
#[must_use]
pub fn item_path(system: System, home: &Path, config: &Path) -> PathBuf {
    places(system, home, config).file(&NAMES)
}

/// Writes an item anew that a program with a word before its arguments (AzDrive) wrote, when it names another place than
/// `program`: AzDrive was moved or updated. Answers whether it did. An item of azul-bridge itself stays.
///
/// # Errors
///
/// When it cannot be written.
pub fn refresh(system: System, home: &Path, config: &Path, program: &Program, state: &Path) -> std::io::Result<bool> {
    let Ok(there) = std::fs::read(item_path(system, home, config)) else { return Ok(false) };
    let word = |bytes: &[u8]| bytes.iter().filter(|b| **b != 0).copied().collect::<Vec<u8>>();
    if !word(&there).windows(7).any(|w| w == b"--quiet") {
        return Ok(false);
    }
    item(program, state).follow(&places(system, home, config))
}

/// Writes the login item; returns where it is.
///
/// # Errors
///
/// When it cannot be written.
pub fn enable(system: System, home: &Path, config: &Path, program: &Program, state: &Path) -> std::io::Result<PathBuf> {
    item(program, state).enable(&places(system, home, config))
}

/// Removes the login item (none there is no error); whether there was one.
///
/// # Errors
///
/// When it cannot be removed.
pub fn disable(system: System, home: &Path, config: &Path) -> std::io::Result<bool> {
    login_item::disable(&places(system, home, config), &NAMES)
}

/// Whether the login item is there.
#[must_use]
pub fn is_enabled(system: System, home: &Path, config: &Path) -> bool {
    login_item::is_enabled(&places(system, home, config), &NAMES)
}

/// Whether macOS has the login item loaded: then it starts the bridge again after a crash, also when the file of the item is gone.
#[cfg(any(target_os = "macos", test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Loaded {
    Yes,
    No,
}

/// What `launchctl list io.azlin.bridge` says with its end: the code 0 for a job that is loaded, another code for one that is not.
///
/// # Errors
///
/// It ended without a code, for example because it was over its time limit. Then the job may be loaded.
#[cfg(any(target_os = "macos", test))]
pub fn loaded(end: azlin_run_program::End) -> Result<Loaded, String> {
    use azlin_run_program::End;
    match end {
        End::Code(0) => Ok(Loaded::Yes),
        End::Code(_) => Ok(Loaded::No),
        End::Signal(_) | End::OverTime(_) | End::Quiet(_) | End::TooMuch | End::Stopped | End::NotKnown(_) => {
            Err(format!("macOS does not say whether it still starts the bridge: launchctl {end}"))
        }
    }
}

#[cfg(test)]
#[path = "autostart_test.rs"]
mod loaded_test;

#[cfg(test)]
mod tests {
    use azul_storage::testing::TempDir;

    use super::*;

    #[test]
    fn the_launch_agent_runs_serve_at_login_and_escapes_its_paths() {
        let text = item(&Path::new("/Apps/A & B/azul-bridge").into(), Path::new("/Users/x/.bridge")).launch_agent();
        assert!(text.contains("<string>io.azlin.bridge</string>"), "{text}");
        assert!(text.contains("<string>/Apps/A &amp; B/azul-bridge</string>"), "{text}");
        assert!(text.contains("<string>--state-dir</string>\n\t\t<string>/Users/x/.bridge</string>"), "{text}");
        assert!(text.contains("<key>RunAtLoad</key>\n\t<true/>"), "{text}");
        assert!(text.contains("<string>/Users/x/.bridge/bridge.log</string>"), "{text}");
    }

    #[test]
    fn the_desktop_entry_quotes_its_arguments() {
        let text = item(&Path::new("/opt/my apps/azul-bridge").into(), Path::new("/home/x/$state")).desktop_entry();
        assert!(
            text.contains("Exec=\"/opt/my apps/azul-bridge\" --state-dir \"/home/x/\\$state\" serve\n"),
            "{text}"
        );
        assert!(text.starts_with("[Desktop Entry]\n") && text.contains("NoDisplay=true"));
    }

    /// The bridge as a part of AzDrive: its word stands before the bridge's own, and a login asks the keyring nothing.
    #[test]
    fn a_program_with_a_word_before_is_called_with_it() {
        let program = Program { file: PathBuf::from("/opt/AzDrive"), before: vec![String::from("bridge")], quiet: true };
        let state = Path::new("/home/x/.config/azul-bridge");
        assert!(item(&program, state).desktop_entry()
            .contains("Exec=\"/opt/AzDrive\" bridge --state-dir \"/home/x/.config/azul-bridge\" --quiet serve\n"));
        assert!(item(&program, state).launch_agent()
            .contains("<string>/opt/AzDrive</string>\n\t\t<string>bridge</string>\n\t\t<string>--state-dir</string>"));
        assert!(item(&program, state).startup_script()
            .contains("\"\"/opt/AzDrive\"\" bridge --state-dir \"\"/home/x/.config/azul-bridge\"\" --quiet serve\""));
    }

    #[test]
    fn the_startup_script_runs_the_bridge_without_a_window() {
        let text = item(
            &Path::new("C:\\Program Files\\Azlin\\azul-bridge.exe").into(),
            Path::new("C:\\Users\\x\\AppData\\Roaming\\azul-bridge"),
        )
        .startup_script();
        assert!(
            text.contains("shell.Run \"\"\"C:\\Program Files\\Azlin\\azul-bridge.exe\"\" --state-dir \"\"C:\\Users\\x\\AppData\\Roaming\\azul-bridge\"\" serve\", 0, False"),
            "{text}"
        );
    }

    #[test]
    fn an_item_follows_a_program_that_was_moved_and_an_umlaut_is_read() {
        let dir = TempDir::new("bridge-autostart-moved");
        let (home, config, state) = (dir.0.join("home"), dir.0.join("config"), Path::new("/s"));
        let program = |file: &str, quiet| Program { file: PathBuf::from(file), before: vec![String::from("bridge")], quiet };
        let old = program("/old/AzDrive", true);
        let new = program("C:\\Users\\Sch\u{fc}tt\\AzDrive.exe", true);
        for system in [System::MacOs, System::Linux, System::Windows] {
            assert!(!refresh(system, &home, &config, &new, state).unwrap(), "no item: none is made");
            let path = enable(system, &home, &config, &old, state).unwrap();
            assert!(refresh(system, &home, &config, &new, state).unwrap());
            assert!(!refresh(system, &home, &config, &new, state).unwrap(), "it is right now");
            assert_eq!(std::fs::read(&path).unwrap(), item(&new, state).bytes(system));
            enable(system, &home, &config, &Path::new("/bin/azul-bridge").into(), state).unwrap();
            assert!(!refresh(system, &home, &config, &new, state).unwrap(), "the item of azul-bridge stays");
        }
    }

    #[test]
    fn enable_writes_the_item_where_the_system_looks_and_disable_removes_it() {
        let dir = TempDir::new("bridge-autostart");
        let home = dir.0.join("home");
        let config = dir.0.join("config");
        for system in [System::MacOs, System::Linux, System::Windows] {
            assert!(!is_enabled(system, &home, &config));
            let path = enable(system, &home, &config, &Path::new("/bin/azul-bridge").into(), Path::new("/s")).unwrap();
            assert!(path.is_file() && is_enabled(system, &home, &config), "{path:?}");
            assert!(disable(system, &home, &config).unwrap());
            assert!(!disable(system, &home, &config).unwrap());
        }
        assert_eq!(
            item_path(System::Linux, &home, &config),
            config.join("autostart").join("azul-bridge.desktop")
        );
        assert!(item_path(System::MacOs, &home, &config).ends_with("Library/LaunchAgents/io.azlin.bridge.plist"));
    }

    /// X-DELTA-AZDRIVE-FILES-35: the login item was `fs::write`: a power cut left an empty script,
    /// and a second `enable` wrote into the file a login might be reading. It is put in place whole
    /// (staged, synced, renamed): the old text or the new one, no temporary file left beside it.
    #[test]
    fn enable_puts_the_item_in_place_whole_and_replaces_an_older_one() {
        let dir = TempDir::new("bridge-autostart-whole");
        let (home, config) = (dir.0.join("home"), dir.0.join("config"));
        let first = enable(
            System::Linux,
            &home,
            &config,
            &Path::new("/old/azul-bridge").into(),
            Path::new("/s"),
        )
        .unwrap();
        assert!(std::fs::read_to_string(&first)
            .unwrap()
            .contains("/old/azul-bridge"));
        let second = enable(
            System::Linux,
            &home,
            &config,
            &Path::new("/new/azul-bridge").into(),
            Path::new("/s"),
        )
        .unwrap();
        assert_eq!(first, second);
        let text = std::fs::read_to_string(&second).unwrap();
        assert!(
            text.contains("/new/azul-bridge") && !text.contains("/old/azul-bridge"),
            "{text}"
        );
        let beside: Vec<String> = std::fs::read_dir(second.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            beside,
            vec![String::from("azul-bridge.desktop")],
            "{beside:?}"
        );
    }
}
