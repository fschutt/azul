//! A program that starts when its person logs in, the way each system does it without an installer and without administrator rights:
//!
//! - macOS: a LaunchAgent, `~/Library/LaunchAgents/<label>.plist` (`RunAtLoad`).
//! - Linux: an XDG autostart entry, `<config>/autostart/<file>.desktop` (GNOME, KDE, Xfce, ... start it with the desktop session).
//! - Windows: a script in the user's Startup folder (`<roaming app data>\Microsoft\Windows\Start Menu\Programs\Startup`), which starts
//!   the program without a console window.
//!
//! The item is a file. [`LoginItem::enable`] writes it, [`disable`] takes it away; it counts from the next login on.

use std::path::{Path, PathBuf};

use azul_storage::durable;

use crate::this_computer::Computer;

/// The systems that have login items.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum System {
    MacOs,
    Linux,
    Windows,
}

impl System {
    /// This computer's; `None` on a phone.
    #[must_use]
    pub fn current() -> Option<System> {
        match Computer::here() {
            Computer::Mac => Some(System::MacOs),
            Computer::Pc => Some(System::Windows),
            Computer::Other if cfg!(any(target_os = "linux", target_os = "freebsd", target_os = "openbsd")) => Some(System::Linux),
            Computer::Device | Computer::Other => None,
        }
    }
}

/// How an item is called where it lies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Names {
    /// The LaunchAgent's label and file name: `io.azlin.workspace`.
    pub label: &'static str,
    /// The file name of the autostart entry, without `.desktop`.
    pub entry: &'static str,
    /// The file name of the Startup script, without `.vbs`.
    pub script: &'static str,
}

/// Where the login items of a person lie.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Places {
    pub system: System,
    /// The home folder.
    pub home: PathBuf,
    /// The system's folder for configurations (`~/.config` on Linux, the roaming app data on Windows).
    pub config: PathBuf,
}

impl Places {
    /// The file of the item called `names`.
    #[must_use]
    pub fn file(&self, names: &Names) -> PathBuf {
        match self.system {
            System::MacOs => self.home.join("Library").join("LaunchAgents").join(format!("{}.plist", names.label)),
            System::Linux => self.config.join("autostart").join(format!("{}.desktop", names.entry)),
            System::Windows => {
                let menu = self.config.join("Microsoft").join("Windows").join("Start Menu");
                menu.join("Programs").join("Startup").join(format!("{}.vbs", names.script))
            }
        }
    }
}

/// What starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    /// An app with a window.
    App,
    /// A program without one. It starts again when it stops with an error, where the system does that.
    Service {
        /// Where macOS puts what it says on its error output.
        log: PathBuf,
    },
}

/// A program that is to start at login.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginItem {
    pub names: Names,
    /// The name a person reads in the list of the desktop.
    pub title: &'static str,
    pub comment: &'static str,
    pub program: PathBuf,
    pub args: Vec<String>,
    pub kind: Kind,
}

fn xml(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// One argument of a desktop entry's `Exec`: quoted, `" ` $ \` escaped inside the quotes, a percent sign written twice.
fn exec_arg(arg: &str) -> String {
    let mut out = String::from("\"");
    for c in arg.chars() {
        match c {
            '"' | '`' | '$' | '\\' => out.extend(['\\', c]),
            '%' => out.push_str("%%"),
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Whether a word stands in a command line as it is; a path is quoted.
fn is_plain(word: &str) -> bool {
    word.bytes().all(|b| b.is_ascii_lowercase() || b == b'-')
}

impl LoginItem {
    /// The LaunchAgent.
    #[must_use]
    pub fn launch_agent(&self) -> String {
        let words: String = std::iter::once(self.program.display().to_string())
            .chain(self.args.iter().cloned())
            .map(|word| format!("\t\t<string>{}</string>\n", xml(&word)))
            .collect();
        let kind = match &self.kind {
            Kind::App => String::from("\t<key>ProcessType</key>\n\t<string>Interactive</string>\n"),
            Kind::Service { log } => format!(
                "\t<key>KeepAlive</key>\n\t<dict>\n\t\t<key>SuccessfulExit</key>\n\t\t<false/>\n\t</dict>\n\
                 \t<key>ProcessType</key>\n\t<string>Background</string>\n\
                 \t<key>StandardErrorPath</key>\n\t<string>{}</string>\n",
                xml(&log.display().to_string())
            ),
        };
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
             <plist version=\"1.0\">\n\
             <dict>\n\
             \t<key>Label</key>\n\t<string>{}</string>\n\
             \t<key>ProgramArguments</key>\n\t<array>\n\
             {words}\t</array>\n\
             \t<key>RunAtLoad</key>\n\t<true/>\n\
             {kind}</dict>\n\
             </plist>\n",
            self.names.label
        )
    }

    /// The XDG autostart entry.
    #[must_use]
    pub fn desktop_entry(&self) -> String {
        let words: Vec<String> = std::iter::once(exec_arg(&self.program.display().to_string()))
            .chain(self.args.iter().map(|word| if is_plain(word) { word.clone() } else { exec_arg(word) }))
            .collect();
        let hidden = match self.kind {
            Kind::App => "",
            Kind::Service { .. } => "NoDisplay=true\n",
        };
        format!(
            "[Desktop Entry]\n\
             Type=Application\n\
             Name={}\n\
             Comment={}\n\
             Exec={}\n\
             Terminal=false\n\
             {hidden}X-GNOME-Autostart-enabled=true\n",
            self.title,
            self.comment,
            words.join(" ")
        )
    }

    /// The Startup script: the program without a console window.
    #[must_use]
    pub fn startup_script(&self) -> String {
        // In a VBScript string a quote is written twice.
        let quoted = |word: &str| format!("\"\"{}\"\"", word.replace('"', ""));
        let words: Vec<String> = std::iter::once(quoted(&self.program.display().to_string()))
            .chain(self.args.iter().map(|word| if is_plain(word) { word.clone() } else { quoted(word) }))
            .collect();
        // 0 hides the window of a program, 1 shows it
        let shown = match self.kind {
            Kind::App => 1,
            Kind::Service { .. } => 0,
        };
        format!(
            "' Starts {} at login.\r\n\
             Set shell = CreateObject(\"WScript.Shell\")\r\n\
             shell.Run \"{}\", {shown}, False\r\n",
            self.title,
            words.join(" ")
        )
    }

    /// The text of the item for `system`.
    #[must_use]
    pub fn text(&self, system: System) -> String {
        match system {
            System::MacOs => self.launch_agent(),
            System::Linux => self.desktop_entry(),
            System::Windows => self.startup_script(),
        }
    }

    /// The bytes of the item. Windows reads a script without this mark as the old code page of the computer, and a folder with an
    /// umlaut is not found then.
    #[must_use]
    pub fn bytes(&self, system: System) -> Vec<u8> {
        match system {
            System::Windows => std::iter::once(0xFEFF).chain(self.text(system).encode_utf16()).flat_map(u16::to_le_bytes).collect(),
            System::MacOs | System::Linux => self.text(system).into_bytes(),
        }
    }

    /// Whether the program is there at the next login: a disk image is gone then, and so is the folder macOS shows a downloaded app in.
    #[must_use]
    pub fn stays(&self) -> bool {
        !self.program.starts_with("/Volumes") && !self.program.components().any(|part| part.as_os_str() == "AppTranslocation")
    }

    /// Writes the item and says where it is.
    ///
    /// # Errors
    ///
    /// When it cannot be written.
    pub fn enable(&self, places: &Places) -> std::io::Result<PathBuf> {
        let path = places.file(&self.names);
        // Put in place whole (staged, synced, renamed): an item that a power cut left empty is a script that does nothing and a plist
        // that makes the system complain at every login. The folder is made when it is missing.
        durable::replace(&path, &self.bytes(places.system), durable::Mode::Shared)?;
        Ok(path)
    }

    /// Writes an item that is there anew when it names another program or other words: the app was moved or updated. Says whether it did.
    /// One that the person switched off in the settings of the desktop stays as it is.
    ///
    /// # Errors
    ///
    /// When it cannot be read or written.
    pub fn follow(&self, places: &Places) -> std::io::Result<bool> {
        let there = match std::fs::read(places.file(&self.names)) {
            Ok(there) => there,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(e) => return Err(e),
        };
        if !self.stays() || there == self.bytes(places.system) || is_switched_off(places.system, &there) {
            return Ok(false);
        }
        self.enable(places).map(|_path| true)
    }
}

/// Takes the item called `names` away; whether there was one.
///
/// # Errors
///
/// When it cannot be removed.
pub fn disable(places: &Places, names: &Names) -> std::io::Result<bool> {
    match std::fs::remove_file(places.file(names)) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

/// Whether an item that is there starts nothing: the settings of a Linux desktop keep the entry of a program that a person switched off
/// and write into it that it is off.
fn is_switched_off(system: System, item: &[u8]) -> bool {
    match system {
        System::Linux => String::from_utf8_lossy(item).lines().filter_map(|line| line.split_once('=')).any(|(key, value)| {
            let is = |word: &str| value.trim().eq_ignore_ascii_case(word);
            match key.trim() {
                "Hidden" => is("true"),
                "X-GNOME-Autostart-enabled" => is("false"),
                _ => false,
            }
        }),
        System::MacOs | System::Windows => false,
    }
}

/// Whether the item called `names` is there and switched on.
#[must_use]
pub fn is_enabled(places: &Places, names: &Names) -> bool {
    std::fs::read(places.file(names)).is_ok_and(|item| !is_switched_off(places.system, &item))
}

/// The path of a program that is there at the next login: of an AppImage its own file (`app_image`, the variable `APPIMAGE`), not the
/// folder it is unpacked to; after an update Linux says " (deleted)" behind the path that the new one has.
#[must_use]
pub fn lasting(file: PathBuf, app_image: Option<std::ffi::OsString>) -> PathBuf {
    if let Some(image) = app_image.map(PathBuf::from).filter(|image| image.is_file()) {
        return image;
    }
    match file.to_str().and_then(|text| text.strip_suffix(" (deleted)")) {
        Some(there) => PathBuf::from(there),
        None => file,
    }
}

/// This program, as a login item names it.
///
/// # Errors
///
/// The system does not say where this program is.
pub fn this_program() -> std::io::Result<PathBuf> {
    std::env::current_exe().map(|file| lasting(file, std::env::var_os("APPIMAGE")))
}

/// Whether this program runs in a box whose configuration folder the desktop does not look into (Flatpak, Snap): an item written there
/// would do nothing.
#[must_use]
pub fn is_boxed() -> bool {
    Path::new("/.flatpak-info").exists() || std::env::var_os("SNAP").is_some()
}

#[cfg(test)]
#[path = "login_item_test.rs"]
mod login_item_test;
