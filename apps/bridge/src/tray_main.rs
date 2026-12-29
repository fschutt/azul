//! `azul-bridge-tray`: the bridge with an item in the menu bar (macOS), the notification area
//! (Windows) or the status notifier (Linux): how the bridge is, its settings to copy into other
//! programs, its password, the login item, Quit. Built with the `tray` feature, which links
//! libazul (`AZ_LINK_PATH`):
//!
//! ```text
//! cargo build --release -p azlin-bridge --features tray --bin azul-bridge-tray
//! azul-bridge-tray [--state-dir DIR] [--keyring os|file] [serve's options]
//! ```
//!
//! It takes `serve`'s command line, so "Start at login" (the login item of `autostart`, made with
//! this program) starts the tray at every login. The tray starts IDLE: it reads no secret and
//! opens no port, so a login does not ask the keychain for anything. "Start serving" starts the
//! bridge: the tray starts again with `serve` running (the menu of a tray item is made once, and
//! the new menu says how the bridge is), and `serve` reads the keyring as it did before. The
//! password is read from the keyring when "Copy password" is chosen, not before. The menu is
//! `azul_bridge::tray`'s.

use std::{
    path::{Path, PathBuf},
    sync::mpsc,
    time::Duration,
};

use azcloud_kit::bridge::BridgeSettings;
use azlin_run_program::{Env, Program, Run, Time};
use azul::{
    menu::{Menu, MenuItem, MenuItemState, StringMenuItem},
    prelude::*,
    str::String as AzString,
    tray::TrayIconData,
};
use azul_appkit::secret_clipboard::{clipboard_secret, content_of, forget_copied};
use azul_bridge::{
    autostart, cli, config,
    secrets::{KeyringStore, PASSWORD_ENTRY},
    tray::{self, Entry, Serve},
};

/// Set by the tray on the copy of itself that "Start serving" starts: that copy starts `serve`.
const SERVE_NOW: &str = "AZUL_BRIDGE_TRAY_SERVE";

/// What the menu's entries reach.
struct Tray {
    state: PathBuf,
    /// The command line of this run: "Copy password" opens the same keyring `serve` would.
    options: cli::Options,
    settings: Option<BridgeSettings>,
}

/// One entry's data.
struct EntryRef {
    tray: RefAny,
    entry: Entry,
}

/// An address or a setting on the clipboard (nothing secret).
fn clipboard(info: &mut CallbackInfo, text: &str) {
    info.set_clipboard_content(content_of(text, false));
}

/// Makes the login item (`on`) or removes it; what happened, as a line.
fn login_item(on: bool, state: &Path) -> String {
    let Some(system) = autostart::System::current() else {
        return String::from("this system has no login items the bridge knows");
    };
    let (Some(home), Some(config)) = (dirs::home_dir(), dirs::config_dir()) else {
        return String::from("no home or config folder");
    };
    if on {
        let made = autostart::Program::this(&[], false)
            .and_then(|program| autostart::enable(system, &home, &config, &program, state).map_err(|e| e.to_string()));
        match made {
            Ok(path) => format!("AZUL_BRIDGE_AUTOSTART on {}", path.display()),
            Err(e) => format!("the login item could not be made: {e}"),
        }
    } else {
        match autostart::disable(system, &home, &config) {
            Ok(_) => String::from("AZUL_BRIDGE_AUTOSTART off"),
            Err(e) => format!("the login item could not be removed: {e}"),
        }
    }
}

/// The bridge's password, read from the keyring now: the person chose "Copy password".
fn password_of(options: &cli::Options) -> Result<Option<String>, String> {
    let opened = cli::open_state(options)?;
    opened.secrets.get(PASSWORD_ENTRY).map_err(|e| e.to_string())
}

/// How long the new tray is watched: one that ends within this time did not start.
const LOOK_AFTER: Duration = Duration::from_millis(400);

/// "Start serving": this program again, with the same command line and `serve` running.
fn start_serving() -> Result<(), String> {
    let binary = std::env::current_exe().map_err(|e| e.to_string())?;
    let env = Env::WholeOfThePerson { because: "it is this program again" };
    let (say, ended) = mpsc::channel();
    Run::new(Program::File(binary), std::env::args_os().skip(1), env, Time::NoLimit { because: "the person ends it" })
        .variable(SERVE_NOW, "1")
        // drop: nobody listens any more when it has started
        .leave(move |end| drop(say.send(end)))
        .map_err(|not| not.to_string())?;
    match ended.recv_timeout(LOOK_AFTER) {
        Ok(end) => Err(format!("the bridge did not start: it {end}")),
        Err(_) => Ok(()),
    }
}

/// The language of the system as far as the environment says (`AZ_SYSTEM_LANGUAGE`, `LC_ALL`,
/// `LC_MESSAGES`, `LANG`), else the system's own setting.
fn system_language() -> Option<String> {
    ["AZ_SYSTEM_LANGUAGE", "LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .find_map(|name| std::env::var(name).ok().filter(|value| !value.is_empty()))
        .or_else(os_language)
}

/// The first of the languages macOS lists (`defaults read -g AppleLanguages`: `("de-DE", "en-DE")`).
#[cfg(target_os = "macos")]
fn os_language() -> Option<String> {
    let time = Time::AtMost(azlin_run_program::window_thread::MOST);
    let ran = Run::new(Program::file("/usr/bin/defaults"), ["read", "-g", "AppleLanguages"], Env::ours(&[azlin_run_program::SYSTEM]), time).run().ok()?;
    ran.out.text().split('"').nth(1).map(str::to_string)
}

#[cfg(not(target_os = "macos"))]
fn os_language() -> Option<String> {
    None
}

extern "C" fn on_entry(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut tray_ref, entry)) = data
        .downcast_ref::<EntryRef>()
        .map(|e| (e.tray.clone(), e.entry.clone()))
    else {
        return Update::DoNothing;
    };
    if entry == Entry::Quit {
        // The password this tray put on the clipboard does not outlive it: the clear timer would
        // never fire (X-DELTA-AZDRIVE-KEYS-24).
        forget_copied(&mut info);
        std::process::exit(0);
    }
    let Some(t) = tray_ref.downcast_ref::<Tray>() else {
        return Update::DoNothing;
    };
    match &entry {
        Entry::StartServing => match start_serving() {
            // The copy has the tray now: this one goes (nothing was copied here).
            Ok(()) => {
                forget_copied(&mut info);
                std::process::exit(0);
            }
            Err(why) => eprintln!("azul-bridge-tray: {why}"),
        },
        Entry::CopyPassword => match password_of(&t.options) {
            // A secret: concealed from clipboard managers, taken off again after a minute
            // (X-DELTA-AZDRIVE-KEYS-24: it went there plain and stayed for ever).
            Ok(Some(password)) => clipboard_secret(
                &mut info,
                &password,
                "AZUL_BRIDGE_PASSWORD_CLIPBOARD_CLEARED",
            ),
            Ok(None) => eprintln!("azul-bridge-tray: the bridge has no password yet: run `azul-bridge init`"),
            Err(why) => eprintln!("azul-bridge-tray: {why}"),
        },
        Entry::StartAtLogin(on) => println!("{}", login_item(*on, &t.state)),
        other => {
            if let Some(text) = t.settings.as_ref().and_then(|s| tray::text_of(other, s)) {
                clipboard(&mut info, &text);
            }
        }
    }
    Update::DoNothing
}

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    if !args.iter().any(|arg| arg == "serve") {
        args.push(String::from("serve"));
    }
    let options = match cli::parse_args(&args) {
        Ok(options) if options.command == "serve" => options,
        Ok(_) => {
            eprintln!("azul-bridge-tray serves; the other commands are azul-bridge's");
            std::process::exit(2);
        }
        Err(text) => {
            eprintln!("{text}\n{}", cli::USAGE);
            std::process::exit(2);
        }
    };
    // No keyring here: the tray starts idle, and the state folder is only looked at.
    let Some(state) = config::state_dir(
        options.state_dir.clone(),
        std::env::var(config::HOME_VAR).ok(),
        dirs::config_dir(),
    ) else {
        eprintln!("azul-bridge-tray: no state folder: pass --state-dir or set AZUL_BRIDGE_HOME");
        std::process::exit(1);
    };
    let settings = BridgeSettings::load(&state);

    // `serve` beside the tray, only in the copy that "Start serving" made: a start that fails (a
    // port taken, no drive) says so in the menu.
    let serve_now = std::env::var_os(SERVE_NOW).is_some();
    let failure: Option<String> = if serve_now {
        let (sender, receiver) = mpsc::channel();
        let serve_options = options.clone();
        std::thread::spawn(move || {
            let ended = match cli::run(&serve_options) {
                Ok(()) => String::from("it stopped"),
                Err(why) => why.to_string(),
            };
            eprintln!("azul-bridge-tray: {ended}");
            // drop: the menu waits two seconds and goes on without the answer
            let _ = sender.send(ended);
        });
        match receiver.recv_timeout(Duration::from_secs(2)) {
            Ok(why) => Some(why),
            Err(mpsc::RecvTimeoutError::Timeout) => None,
            Err(mpsc::RecvTimeoutError::Disconnected) => Some(String::from("it stopped")),
        }
    } else {
        println!("AZUL_BRIDGE_TRAY_IDLE");
        None
    };
    let serve = match (serve_now, failure.as_deref()) {
        (false, _) => Serve::Idle,
        (true, None) => Serve::Serving,
        (true, Some(why)) => Serve::Stopped(why),
    };
    let at_login = match (autostart::System::current(), dirs::home_dir(), dirs::config_dir()) {
        (Some(system), Some(home), Some(config)) => autostart::is_enabled(system, &home, &config),
        _ => false,
    };

    let data = RefAny::new(Tray {
        state,
        options: options.clone(),
        settings: settings.clone(),
    });
    let german = system_language().is_some_and(|language| tray::is_german(&language));
    let entries = tray::menu(settings.as_ref(), serve, at_login, german);
    // The tooltip says what the menu's first line says, in the same language.
    let tooltip = entries
        .first()
        .map_or_else(|| String::from("Azlin Bridge"), |(status, _)| status.clone());
    let items: Vec<MenuItem> = entries
        .into_iter()
        .map(|(label, entry)| match entry {
            Entry::Separator => MenuItem::Separator,
            Entry::Status => {
                let mut item = StringMenuItem::create(AzString::from(label));
                item.menu_item_state = MenuItemState::Greyed;
                MenuItem::String(item)
            }
            entry => MenuItem::String(StringMenuItem::create(AzString::from(label)).with_callback(
                RefAny::new(EntryRef {
                    tray: data.clone(),
                    entry,
                }),
                on_entry,
            )),
        })
        .collect();
    let tray = TrayIconData::create(AzString::from("io.azlin.bridge"), AzString::from("Azlin Bridge"))
        .with_named_icon(AzString::from("cloud"))
        .with_tooltip(AzString::from(tooltip))
        .with_menu(Menu::create(items));
    let mut app = App::create(data, azlin_app_identity::with_shared_trust(AppConfig::create()));
    if !app.is_tray_available() {
        eprintln!("azul-bridge-tray: this desktop shows no tray items; the bridge serves on without one");
    }
    app.set_tray(tray);
    app.run_tray_only();
}
