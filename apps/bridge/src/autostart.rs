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

/// The LaunchAgent's label.
pub const LABEL: &str = "io.azlin.bridge";

/// The systems the bridge knows how to start at login.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum System {
    MacOs,
    Linux,
    Windows,
}

impl System {
    /// This computer's.
    #[must_use]
    pub fn current() -> Option<System> {
        if cfg!(target_os = "macos") {
            Some(System::MacOs)
        } else if cfg!(target_os = "windows") {
            Some(System::Windows)
        } else if cfg!(any(target_os = "linux", target_os = "freebsd", target_os = "openbsd")) {
            Some(System::Linux)
        } else {
            None
        }
    }
}

fn xml(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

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
        let file = std::env::current_exe().map_err(|e| format!("where this program is: {e}"))?;
        Ok(Program { file: lasting(file, std::env::var_os("APPIMAGE")), before: before.to_vec(), quiet })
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

/// The path of a program that is there at the next login: of an AppImage its own file, not the folder it is unpacked to;
/// after an update Linux says " (deleted)" behind the path that the new one has.
fn lasting(file: PathBuf, app_image: Option<std::ffi::OsString>) -> PathBuf {
    if let Some(image) = app_image.map(PathBuf::from).filter(|image| image.is_file()) {
        return image;
    }
    match file.to_str().and_then(|text| text.strip_suffix(" (deleted)")) {
        Some(there) => PathBuf::from(there),
        None => file,
    }
}

impl From<&Path> for Program {
    fn from(file: &Path) -> Program {
        Program { file: file.to_path_buf(), before: Vec::new(), quiet: false }
    }
}

/// The LaunchAgent for `program` serving the state folder `state`.
#[must_use]
pub fn launch_agent(program: &Program, state: &Path) -> String {
    let words: String = std::iter::once(program.file.display().to_string())
        .chain(program.args(state))
        .map(|word| format!("\t\t<string>{}</string>\n", xml(&word)))
        .collect();
    let log = xml(&state.join("bridge.log").display().to_string());
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n\
         <dict>\n\
         \t<key>Label</key>\n\t<string>{LABEL}</string>\n\
         \t<key>ProgramArguments</key>\n\t<array>\n\
         {words}\t</array>\n\
         \t<key>RunAtLoad</key>\n\t<true/>\n\
         \t<key>KeepAlive</key>\n\t<dict>\n\t\t<key>SuccessfulExit</key>\n\t\t<false/>\n\t</dict>\n\
         \t<key>ProcessType</key>\n\t<string>Background</string>\n\
         \t<key>StandardErrorPath</key>\n\t<string>{log}</string>\n\
         </dict>\n\
         </plist>\n"
    )
}

/// One argument of a desktop entry's `Exec` (quoted, `" ` $ \` escaped inside the quotes).
fn exec_arg(arg: &str) -> String {
    let mut out = String::from("\"");
    for c in arg.chars() {
        if matches!(c, '"' | '`' | '$' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('"');
    out
}

/// The XDG autostart entry for `program` serving `state`.
#[must_use]
pub fn desktop_entry(program: &Program, state: &Path) -> String {
    // The bridge's own words are plain; a path is quoted.
    let words: Vec<String> = program
        .args(state)
        .iter()
        .map(|word| if word.bytes().all(|b| b.is_ascii_lowercase() || b == b'-') { word.clone() } else { exec_arg(word) })
        .collect();
    format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=Azlin Bridge\n\
         Comment=The Azlin drive's mail and files for other programs, on 127.0.0.1\n\
         Exec={} {}\n\
         Terminal=false\n\
         NoDisplay=true\n\
         X-GNOME-Autostart-enabled=true\n",
        exec_arg(&program.file.display().to_string()),
        words.join(" ")
    )
}

/// The Startup script for `program` serving `state`: the bridge without a console window.
#[must_use]
pub fn startup_script(program: &Program, state: &Path) -> String {
    // In a VBScript string a quote is written twice.
    let quoted = |word: &str| format!("\"\"{}\"\"", word.replace('"', ""));
    let words: Vec<String> = program
        .args(state)
        .iter()
        .map(|word| if word.bytes().all(|b| b.is_ascii_lowercase() || b == b'-') { word.clone() } else { quoted(word) })
        .collect();
    format!(
        "' Starts the Azlin Bridge at login without a window (azul-bridge autostart).\r\n\
         Set shell = CreateObject(\"WScript.Shell\")\r\n\
         shell.Run \"{} {}\", 0, False\r\n",
        quoted(&program.file.display().to_string()),
        words.join(" ")
    )
}

/// Where the login item of `system` goes: `home` is the user's home folder, `config` the OS
/// config folder (`~/.config` on Linux, the roaming app data on Windows).
#[must_use]
pub fn item_path(system: System, home: &Path, config: &Path) -> PathBuf {
    match system {
        System::MacOs => home
            .join("Library")
            .join("LaunchAgents")
            .join(format!("{LABEL}.plist")),
        System::Linux => config.join("autostart").join("azul-bridge.desktop"),
        System::Windows => config
            .join("Microsoft")
            .join("Windows")
            .join("Start Menu")
            .join("Programs")
            .join("Startup")
            .join("AzlinBridge.vbs"),
    }
}

/// The login item's text for `system`.
#[must_use]
pub fn item_text(system: System, program: &Program, state: &Path) -> String {
    match system {
        System::MacOs => launch_agent(program, state),
        System::Linux => desktop_entry(program, state),
        System::Windows => startup_script(program, state),
    }
}

/// The bytes of the item. Windows reads a script without this mark as the old code page of the computer, and a folder with an
/// umlaut is not found then.
fn item_bytes(system: System, text: &str) -> Vec<u8> {
    match system {
        System::Windows => std::iter::once(0xFEFF).chain(text.encode_utf16()).flat_map(u16::to_le_bytes).collect(),
        _ => text.as_bytes().to_vec(),
    }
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
    let quiet = word(&there).windows(7).any(|w| w == b"--quiet");
    // a disk image is gone at the next login, and so is the folder macOS shows a downloaded app in
    let passing = program.file.starts_with("/Volumes") || program.file.components().any(|part| part.as_os_str() == "AppTranslocation");
    if !quiet || passing || there == item_bytes(system, &item_text(system, program, state)) {
        return Ok(false);
    }
    enable(system, home, config, program, state).map(|_| true)
}

/// Writes the login item; returns where it is.
///
/// # Errors
///
/// When it cannot be written.
pub fn enable(system: System, home: &Path, config: &Path, program: &Program, state: &Path) -> std::io::Result<PathBuf> {
    let path = item_path(system, home, config);
    // Put in place whole (staged, synced, renamed): a login item a power cut left empty is a script
    // that does nothing and a plist that makes the system complain at every login. The folder is
    // made when it is missing.
    azul_storage::durable::replace(
        &path,
        &item_bytes(system, &item_text(system, program, state)),
        azul_storage::durable::Mode::Shared,
    )?;
    Ok(path)
}

/// Removes the login item (none there is no error); whether there was one.
///
/// # Errors
///
/// When it cannot be removed.
pub fn disable(system: System, home: &Path, config: &Path) -> std::io::Result<bool> {
    match std::fs::remove_file(item_path(system, home, config)) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

/// Whether the login item is there.
#[must_use]
pub fn is_enabled(system: System, home: &Path, config: &Path) -> bool {
    item_path(system, home, config).is_file()
}

#[cfg(test)]
mod tests {
    use azul_storage::testing::TempDir;

    use super::*;

    #[test]
    fn the_launch_agent_runs_serve_at_login_and_escapes_its_paths() {
        let text = launch_agent(&Path::new("/Apps/A & B/azul-bridge").into(), Path::new("/Users/x/.bridge"));
        assert!(text.contains("<string>io.azlin.bridge</string>"), "{text}");
        assert!(text.contains("<string>/Apps/A &amp; B/azul-bridge</string>"), "{text}");
        assert!(text.contains("<string>--state-dir</string>\n\t\t<string>/Users/x/.bridge</string>"), "{text}");
        assert!(text.contains("<key>RunAtLoad</key>\n\t<true/>"), "{text}");
        assert!(text.contains("<string>/Users/x/.bridge/bridge.log</string>"), "{text}");
    }

    #[test]
    fn the_desktop_entry_quotes_its_arguments() {
        let text = desktop_entry(&Path::new("/opt/my apps/azul-bridge").into(), Path::new("/home/x/$state"));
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
        assert!(desktop_entry(&program, state)
            .contains("Exec=\"/opt/AzDrive\" bridge --state-dir \"/home/x/.config/azul-bridge\" --quiet serve\n"));
        assert!(launch_agent(&program, state)
            .contains("<string>/opt/AzDrive</string>\n\t\t<string>bridge</string>\n\t\t<string>--state-dir</string>"));
        assert!(startup_script(&program, state)
            .contains("\"\"/opt/AzDrive\"\" bridge --state-dir \"\"/home/x/.config/azul-bridge\"\" --quiet serve\""));
    }

    #[test]
    fn the_startup_script_runs_the_bridge_without_a_window() {
        let text = startup_script(
            &Path::new("C:\\Program Files\\Azlin\\azul-bridge.exe").into(),
            Path::new("C:\\Users\\x\\AppData\\Roaming\\azul-bridge"),
        );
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
            assert_eq!(std::fs::read(&path).unwrap(), item_bytes(system, &item_text(system, &new, state)));
            enable(system, &home, &config, &Path::new("/bin/azul-bridge").into(), state).unwrap();
            assert!(!refresh(system, &home, &config, &new, state).unwrap(), "the item of azul-bridge stays");
        }
        assert_eq!(&item_bytes(System::Windows, "\u{fc}"), &[0xFF, 0xFE, 0xFC, 0x00]);
        assert_eq!(lasting(PathBuf::from("/opt/AzDrive (deleted)"), None), PathBuf::from("/opt/AzDrive"));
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
