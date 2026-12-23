//! The tray (menu-bar) item of `azul-bridge-tray` as data: what its menu says and what each entry
//! copies, decided and tested without a window. The binary (feature `tray`, `src/tray_main.rs`)
//! draws it with azul's `TrayIconData` and starts `serve` beside it when the person chooses
//! "Start serving". Until then the tray is idle: it reads no secret, so a login item that starts
//! it at every login asks the keychain for nothing.

use azcloud_kit::bridge::{BridgeSettings, Row};

/// What a menu entry does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Entry {
    /// A line that says how the bridge is (greyed).
    Status,
    /// Start `serve`: the first click that reads the keyring and opens the ports.
    StartServing,
    /// Copy what a mail program is told (IMAP and SMTP).
    CopyMail,
    /// Copy the WebDAV address.
    CopyFiles,
    /// Copy the CalDAV / CardDAV address.
    CopyCalendars,
    /// Copy every setting (no password).
    CopyAll,
    /// Copy the password (read from the keyring when the entry is chosen, never before).
    CopyPassword,
    /// Make the login item (`true`) or remove it (`false`): [`crate::autostart`].
    StartAtLogin(bool),
    Quit,
    Separator,
}

/// Whether the bridge serves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Serve<'a> {
    /// The tray started and `serve` did not: nothing has asked the keyring.
    Idle,
    /// `serve` runs.
    Serving,
    /// `serve` stopped, with why.
    Stopped(&'a str),
}

/// Whether a language name (`de`, `de_DE.UTF-8`, `de-AT`) is German.
#[must_use]
pub fn is_german(language: &str) -> bool {
    let language = language.trim().to_ascii_lowercase();
    language == "de" || language.starts_with("de_") || language.starts_with("de-") || language.starts_with("de.")
}

/// The words of the menu in one language.
struct Words {
    idle: &'static str,
    start: &'static str,
    serving: &'static str,
    serving_at: &'static str,
    stopped: &'static str,
    copy_mail: &'static str,
    copy_files: &'static str,
    copy_calendars: &'static str,
    copy_all: &'static str,
    copy_password: &'static str,
    at_login: &'static str,
    not_at_login: &'static str,
    quit: &'static str,
}

const ENGLISH: Words = Words {
    idle: "Azlin Bridge: idle until started",
    start: "Start serving",
    serving: "Azlin Bridge: serving",
    serving_at: "Azlin Bridge: serving ",
    stopped: "Azlin Bridge: not serving",
    copy_mail: "Copy mail settings (IMAP / SMTP)",
    copy_files: "Copy the WebDAV address (Finder, Explorer)",
    copy_calendars: "Copy the CalDAV / CardDAV address",
    copy_all: "Copy all settings",
    copy_password: "Copy password",
    at_login: "Start at login",
    not_at_login: "Do not start at login",
    quit: "Quit",
};

const GERMAN: Words = Words {
    idle: "Azlin Bridge: wartet auf den Start",
    start: "Bereitstellung starten",
    serving: "Azlin Bridge: läuft",
    serving_at: "Azlin Bridge: läuft unter ",
    stopped: "Azlin Bridge: läuft nicht",
    copy_mail: "Mail-Einstellungen kopieren (IMAP / SMTP)",
    copy_files: "WebDAV-Adresse kopieren (Finder, Explorer)",
    copy_calendars: "CalDAV- und CardDAV-Adresse kopieren",
    copy_all: "Alle Einstellungen kopieren",
    copy_password: "Passwort kopieren",
    at_login: "Beim Anmelden starten",
    not_at_login: "Nicht beim Anmelden starten",
    quit: "Beenden",
};

/// The menu, top to bottom: `(label, entry)`, in German when `german`. `serve` says whether the
/// bridge serves; `at_login` whether the login item is there. Nothing here reads a secret: the
/// password is offered whenever the bridge is set up, and read when it is chosen.
#[must_use]
pub fn menu(
    settings: Option<&BridgeSettings>,
    serve: Serve<'_>,
    at_login: bool,
    german: bool,
) -> Vec<(String, Entry)> {
    let words = if german { &GERMAN } else { &ENGLISH };
    let status = match (serve, settings) {
        (Serve::Idle, _) => words.idle.to_string(),
        (Serve::Stopped(why), _) => format!("{} ({why})", words.stopped),
        (Serve::Serving, Some(settings)) => format!("{}{}", words.serving_at, settings.address),
        (Serve::Serving, None) => words.serving.to_string(),
    };
    let mut out = vec![(status, Entry::Status)];
    // A bridge that could not serve (a port taken, no network) is started again from here too.
    if serve != Serve::Serving {
        out.push((words.start.to_string(), Entry::StartServing));
    }
    out.push((String::new(), Entry::Separator));
    if settings.is_some() {
        out.push((words.copy_mail.to_string(), Entry::CopyMail));
        out.push((words.copy_files.to_string(), Entry::CopyFiles));
        out.push((words.copy_calendars.to_string(), Entry::CopyCalendars));
        out.push((words.copy_all.to_string(), Entry::CopyAll));
        out.push((words.copy_password.to_string(), Entry::CopyPassword));
    }
    out.push((String::new(), Entry::Separator));
    out.push(if at_login {
        (words.not_at_login.to_string(), Entry::StartAtLogin(false))
    } else {
        (words.at_login.to_string(), Entry::StartAtLogin(true))
    });
    out.push((words.quit.to_string(), Entry::Quit));
    out
}

/// What a Copy entry puts on the clipboard; `None` for every other entry (the password is the
/// binary's to copy).
#[must_use]
pub fn text_of(entry: &Entry, settings: &BridgeSettings) -> Option<String> {
    let lines = |rows: Vec<Row>| {
        rows.iter()
            .map(|row| format!("{}: {}", row.label, row.value))
            .collect::<Vec<_>>()
            .join("\n")
    };
    Some(match entry {
        Entry::CopyMail => lines(settings.mail_rows()),
        Entry::CopyFiles => settings.files_rows().first()?.value.clone(),
        Entry::CopyCalendars => settings.calendar_rows().first()?.value.clone(),
        Entry::CopyAll => settings.summary(),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn settings() -> BridgeSettings {
        BridgeSettings {
            state: PathBuf::from("/state"),
            address: String::from("ada@example.org"),
            imap_port: 1143,
            smtp_port: 1025,
            dav_port: 1180,
            pim_port: 1181,
            keyring: String::from("os"),
            sends_as_azmail: false,
            drive: None,
        }
    }

    #[test]
    fn the_menu_says_whether_the_bridge_serves_and_offers_each_setting_and_the_login_item() {
        let s = settings();
        let menu = menu(Some(&s), Serve::Serving, false, false);
        assert_eq!(menu[0], (String::from("Azlin Bridge: serving ada@example.org"), Entry::Status));
        let entries: Vec<&Entry> = menu.iter().map(|(_, entry)| entry).collect();
        for wanted in [
            Entry::CopyMail,
            Entry::CopyFiles,
            Entry::CopyCalendars,
            Entry::CopyAll,
            Entry::CopyPassword,
            Entry::StartAtLogin(true),
            Entry::Quit,
        ] {
            assert!(entries.contains(&&wanted), "{wanted:?}: {menu:?}");
        }
        assert!(!entries.contains(&&Entry::StartServing), "a bridge that serves has nothing to start: {menu:?}");
        let stopped = super::menu(None, Serve::Stopped("port 1143 is taken"), true, false);
        assert_eq!(stopped[1].1, Entry::StartServing, "a stopped bridge can be started again");
        assert_eq!(stopped[0].0, "Azlin Bridge: not serving (port 1143 is taken)");
        assert!(stopped.iter().all(|(_, entry)| *entry != Entry::CopyMail && *entry != Entry::CopyPassword));
        assert!(stopped.iter().any(|(_, entry)| *entry == Entry::StartAtLogin(false)));
    }

    #[test]
    fn an_idle_tray_says_so_and_offers_to_start_serving_before_anything_else() {
        let s = settings();
        let idle = menu(Some(&s), Serve::Idle, true, false);
        assert_eq!(idle[0], (String::from("Azlin Bridge: idle until started"), Entry::Status));
        assert_eq!(idle[1], (String::from("Start serving"), Entry::StartServing));
        assert!(idle.iter().any(|(_, entry)| *entry == Entry::CopyMail), "the settings to copy need no secret: {idle:?}");
        let german = menu(Some(&s), Serve::Idle, false, true);
        assert_eq!(german[0].0, "Azlin Bridge: wartet auf den Start");
        assert_eq!(german[1], (String::from("Bereitstellung starten"), Entry::StartServing));
        assert_eq!(german.last().map(|(label, _)| label.as_str()), Some("Beenden"));
    }

    #[test]
    fn the_language_names_of_a_system_tell_german_from_the_rest() {
        for german in ["de", "de_DE.UTF-8", "de-AT", "DE", " de_CH "] {
            assert!(is_german(german), "{german}");
        }
        for other in ["en_US.UTF-8", "den", "fr-DE", "", "C"] {
            assert!(!is_german(other), "{other}");
        }
    }

    #[test]
    fn each_copy_entry_copies_its_setting_and_never_the_password() {
        let s = settings();
        let mail = text_of(&Entry::CopyMail, &s).unwrap();
        assert!(mail.contains("IMAP port: 1143") && mail.contains("User name: ada@example.org"), "{mail}");
        assert_eq!(text_of(&Entry::CopyFiles, &s).as_deref(), Some("http://127.0.0.1:1180/"));
        assert_eq!(text_of(&Entry::CopyCalendars, &s).as_deref(), Some("http://127.0.0.1:1181/"));
        assert!(text_of(&Entry::CopyAll, &s).unwrap().contains("http://127.0.0.1:1180/"));
        assert_eq!(text_of(&Entry::CopyPassword, &s), None);
        assert_eq!(text_of(&Entry::Quit, &s), None);
    }
}
