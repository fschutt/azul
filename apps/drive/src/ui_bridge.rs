//! Options > Drives' "Use with other programs": the Azlin Bridge's WebDAV address for Finder,
//! Explorer and the Linux file managers, and its mail and calendar addresses, read from the
//! bridge's own settings file (azlin-cloud-kit's `bridge`), each with a Copy button. Copy password
//! reads the bridge's password - its secrets file, or the system keyring through AzDrive's keyring
//! queue ([`crate::keyring`]) - straight into the clipboard, never onto the screen.

use std::path::PathBuf;

use azcloud_kit::bridge::{self, BridgeSettings, PasswordSource, Row};
use azul::{
    callbacks::{ButtonOnClickCallbackType, DropDownOnChoiceChangeCallbackType, TextInputOnTextInputCallbackType},
    file::FilePath,
    prelude::*,
    str::String as AzString,
    vec::StringVec,
    widgets::{DropDown, OnTextInputReturn, TextInputState, TextInputValid},
};

use azul_appkit::l10n::{label, Phrase, Text};
// The one place a secret goes to the clipboard is the kit's (X-DELTA-AZDRIVE-KEYS-24): the recovery
// sheet, "Copy password" here, AzMail's and the bridge tray's.
pub(crate) use azul_appkit::secret_clipboard::{clipboard_forget, clipboard_secret};
use azul_appkit::secret_clipboard::{content_of, SecretClipboard};

use crate::{ids, keyring, with_state, DriveState, KeyringCall, KeyringOp};

const TEXT: &str = "font-size: 13px; margin-top: 4px;";
const HEADING: &str = "font-size: 12px; margin-top: 12px; margin-bottom: 4px; font-weight: bold;";

/// The word before the bridge's own arguments: `AzDrive bridge serve`.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub(crate) const WORD: &str = "bridge";

/// What "Use with other programs" shows.
#[derive(Debug, Clone, Default)]
pub(crate) struct BridgeView {
    /// The bridge's settings; `None` when it is not set up on this computer.
    pub(crate) settings: Option<BridgeSettings>,
    /// Whether it answered when the Options opened.
    pub(crate) running: bool,
    /// A login starts it.
    at_login: bool,
    /// The form is open again for a bridge that is set up: another address, another drive.
    editing: bool,
    /// The form of "Set up": the address typed, and the drive chosen among [`drives`].
    address: String,
    drive: usize,
    /// It is being set up, started or stopped.
    busy: bool,
    error: Text,
}

impl BridgeView {
    /// The bridge as it is now; what is typed and what is under way stay.
    pub(crate) fn reload(&mut self) {
        let BridgeView { settings, running, at_login, .. } = BridgeView::load();
        (self.settings, self.running, self.at_login) = (settings, running, at_login);
    }

    /// The bridge of this user as it is now: its settings file, and whether it answers.
    pub(crate) fn load() -> BridgeView {
        let config_dir = FilePath::get_config_dir()
            .into_option()
            .map(|dir| PathBuf::from(dir.inner.as_str()))
            .filter(|dir| !dir.as_os_str().is_empty());
        let settings = BridgeSettings::find(std::env::var(bridge::HOME_VAR).ok(), config_dir);
        let running = settings.as_ref().is_some_and(|s| s.running());
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        let at_login = azul_bridge::cli::at_login();
        #[cfg(any(target_os = "android", target_os = "ios"))]
        let at_login = false;
        BridgeView { settings, running, at_login, ..BridgeView::default() }
    }
}

/// A Copy button's data: the app, what it copies, what the notice calls it.
struct CopyRef {
    app: RefAny,
    text: String,
    what: String,
}

/// Copy password's data.
struct PasswordRef {
    app: RefAny,
}

fn line(text: &str) -> Dom {
    Dom::create_span_with_text(label(text)).with_css(TEXT)
}

/// An address or a name on the clipboard (nothing secret).
pub(crate) fn clipboard(info: &mut CallbackInfo, text: &str) {
    info.set_clipboard_content(content_of(text, false));
}

fn copy_button(app: &RefAny, words: &str, text: &str, what: &str) -> Dom {
    Button::create(label(words))
        .with_on_click(
            RefAny::new(CopyRef {
                app: app.clone(),
                text: text.to_string(),
                what: what.to_string(),
            }),
            on_copy as ButtonOnClickCallbackType,
        )
        .dom()
}

fn row_of(app: &RefAny, row: &Row) -> Dom {
    Dom::create_div()
        .with_css("display: flex; flex-direction: row; align-items: center; padding: 2px 0px;")
        .with_child(
            // The kit's words by their ids (azlin-cloud-kit's bridge resource).
            Dom::create_span_with_text(label(row.label_id))
                .with_css("width: 220px; flex-shrink: 0; font-size: 13px;"),
        )
        .with_child(
            Dom::create_span_with_text(label(row.value_id.unwrap_or(&row.value)))
                .with_css("flex-grow: 1; font-size: 13px; font-family: monospace;"),
        )
        .with_child(copy_button(app, "azdrive-bridge-copy", &row.value, row.label_id))
}

/// The encrypted Azlin drives that are open here, by AzDrive's id: a bridge serves one of them.
fn drives(s: &DriveState) -> Vec<String> {
    s.slots
        .iter()
        .filter(|slot| crate::names_from_drive_index(slot))
        // The bridge is a program of its own that asks Azlin's token server only.
        .filter(|slot| slot.entry.operator().is_none())
        .map(|slot| slot.entry.id.clone())
        .collect()
}

/// "Use with other programs": the bridge's addresses, each with Copy; else the form that sets it up.
pub(crate) fn section(s: &DriveState, app: &RefAny) -> Dom {
    let view = &s.bridge;
    let mut page = Dom::create_div().with_css("display: flex; flex-direction: column;");
    if cfg!(any(target_os = "android", target_os = "ios", not(feature = "encryption"))) {
        page.add_child(line("azdrive-bridge-computer"));
        return page;
    }
    let settings = match &view.settings {
        Some(settings) if !view.editing => settings,
        _ => {
            page.add_child(line("azdrive-bridge-not-set-up"));
            page.add_child(line("azdrive-bridge-what-more"));
            form(&mut page, s, app);
            state_rows(&mut page, view, "azdrive-bridge-setting-up");
            return page;
        }
    };
    page.add_child(line(if view.running {
        "azdrive-bridge-running"
    } else {
        "azdrive-bridge-not-running"
    }));
    if view.busy {
        state_rows(&mut page, view, "azdrive-bridge-working");
    } else {
        let mut row = Dom::create_div().with_css("display: flex; flex-direction: row; flex-wrap: wrap; gap: 8px; margin-top: 8px;");
        let mut add = |words: &str, id: AzString, press: ButtonOnClickCallbackType| {
            row.add_child(Button::create(label(words)).with_on_click(app.clone(), press).dom().with_id(id));
        };
        if !view.running {
            add("azdrive-bridge-start", ids::BRIDGE_START, on_start as ButtonOnClickCallbackType);
        }
        // Also when it does not run: then a login starts it.
        if view.running || view.at_login {
            add("azdrive-bridge-off", ids::BRIDGE_OFF, on_off as ButtonOnClickCallbackType);
        }
        add("azdrive-bridge-change", ids::BRIDGE_CHANGE, on_change as ButtonOnClickCallbackType);
        add("azdrive-bridge-new-password", ids::BRIDGE_PASSWORD, on_new_password as ButtonOnClickCallbackType);
        page.add_child(row);
        state_rows(&mut page, view, "");
    }
    if !settings.sends_as_azmail {
        page.add_child(line("azdrive-bridge-no-sending"));
    }
    for (heading, rows) in [
        ("azdrive-bridge-files", settings.files_rows()),
        ("azdrive-bridge-mail", settings.mail_rows()),
        ("azdrive-bridge-calendars", settings.calendar_rows()),
    ] {
        page.add_child(Dom::create_span_with_text(label(heading)).with_css(HEADING));
        for row in &rows {
            page.add_child(row_of(app, row));
        }
    }
    page.add_child(
        Dom::create_div()
            .with_css("display: flex; flex-direction: row; margin-top: 12px;")
            .with_child(copy_button(
                app,
                "azdrive-bridge-copy-all",
                &settings.summary(),
                "azdrive-bridge-every-setting",
            ))
            .with_child(
                Dom::create_div().with_css("margin-left: 8px;").with_child(
                    Button::create(label("azdrive-bridge-copy-password"))
                        .with_on_click(
                            RefAny::new(PasswordRef { app: app.clone() }),
                            on_copy_password as ButtonOnClickCallbackType,
                        )
                        .dom(),
                ),
            ),
    );
    page
}

/// The drive, the address and "Set up".
fn form(page: &mut Dom, s: &DriveState, app: &RefAny) {
    let drives = drives(s);
    if drives.is_empty() {
        page.add_child(line("azdrive-bridge-needs-drive"));
        return;
    }
    if drives.len() > 1 {
        let names: Vec<AzString> =
            drives.iter().map(|id| AzString::from(s.drive_name(&crate::browse::Place::folder(id, "")))).collect();
        page.add_child(line("azdrive-bridge-drive"));
        page.add_child(
            DropDown::create(StringVec::from(names))
                .with_selected(s.bridge.drive.min(drives.len() - 1))
                .with_accessibility_name(label("azdrive-bridge-drive"))
                .with_on_choice_change(app.clone(), on_drive as DropDownOnChoiceChangeCallbackType)
                .dom()
                .with_id(ids::BRIDGE_DRIVE),
        );
    }
    page.add_child(line("azdrive-bridge-address"));
    page.add_child(
        TextInput::create()
            .with_text(AzString::from(s.bridge.address.as_str()))
            .with_accessibility_name(label("azdrive-bridge-address"))
            .with_on_text_input(app.clone(), on_address as TextInputOnTextInputCallbackType)
            .dom()
            .with_css("max-width: 360px;")
            .with_id(ids::BRIDGE_ADDRESS),
    );
    if !s.bridge.busy {
        let mut row = Dom::create_div().with_css("display: flex; flex-direction: row; gap: 8px; margin-top: 8px;");
        row.add_child(
            Button::create(label("azdrive-bridge-set-up"))
                .with_on_click(app.clone(), on_set_up as ButtonOnClickCallbackType)
                .dom()
                .with_id(ids::BRIDGE_SET_UP),
        );
        if s.bridge.settings.is_some() {
            row.add_child(
                Button::create(label("kit-button-cancel")).with_on_click(app.clone(), on_keep as ButtonOnClickCallbackType).dom(),
            );
        }
        page.add_child(row);
    }
}

/// What is under way, and what went wrong.
fn state_rows(page: &mut Dom, view: &BridgeView, busy: &str) {
    if view.busy {
        page.add_child(line(busy));
    }
    if !view.error.is_empty() {
        page.add_child(
            crate::ui_dialogs::text_line(&view.error).with_css("color: system:danger;").with_id(ids::BRIDGE_ERROR),
        );
    }
}

extern "C" fn on_address(mut data: RefAny, _info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    if let Some(mut s) = data.downcast_mut::<DriveState>() {
        s.bridge.address = state.get_text().as_str().trim().to_string();
        s.bridge.error = Text::default();
    }
    OnTextInputReturn { update: Update::DoNothing, valid: TextInputValid::Yes }
}

extern "C" fn on_drive(mut data: RefAny, mut info: CallbackInfo, index: usize) -> Update {
    with_state(&mut data, &mut info, |_info, _app, s| s.bridge.drive = index)
}

extern "C" fn on_set_up(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_state(&mut data, &mut info, |info, app, s| {
        if let Err(why) = set_up(info, app, s) {
            s.bridge.error = why;
        }
    })
}

extern "C" fn on_start(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_state(&mut data, &mut info, |info, app, s| press(info, app, s, Press::Start))
}

extern "C" fn on_off(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_state(&mut data, &mut info, |info, app, s| press(info, app, s, Press::Off))
}

extern "C" fn on_new_password(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_state(&mut data, &mut info, |info, app, s| press(info, app, s, Press::NewPassword))
}

/// "Change": the form again, with the address there is.
extern "C" fn on_change(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_state(&mut data, &mut info, |_info, _app, s| {
        s.bridge.editing = true;
        let there = s.bridge.settings.clone();
        s.bridge.address = there.as_ref().map(|there| there.address.clone()).unwrap_or_default();
        let served = there.and_then(|there| there.drive);
        s.bridge.drive = drives(s).iter().position(|id| Some(id) == served.as_ref()).unwrap_or(0);
    })
}

extern "C" fn on_keep(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_state(&mut data, &mut info, |_info, _app, s| (s.bridge.editing, s.bridge.error) = (false, Text::default()))
}

/// A button of a bridge that is set up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Press {
    Start,
    Off,
    NewPassword,
}

#[cfg(any(target_os = "android", target_os = "ios", not(feature = "encryption")))]
fn set_up(_info: &mut CallbackInfo, _app: &RefAny, _s: &mut DriveState) -> Result<(), Text> {
    Ok(())
}

#[cfg(any(target_os = "android", target_os = "ios", not(feature = "encryption")))]
fn press(_info: &mut CallbackInfo, _app: &RefAny, _s: &mut DriveState, _press: Press) {}

#[cfg(all(feature = "encryption", not(any(target_os = "android", target_os = "ios"))))]
pub(crate) use on_computer::{finished, run, Work};
#[cfg(all(feature = "encryption", not(any(target_os = "android", target_os = "ios"))))]
use on_computer::{press, set_up};

/// The work behind the buttons. The bridge is a device of the drive of its own: it joins with a code, as another computer does.
#[cfg(all(feature = "encryption", not(any(target_os = "android", target_os = "ios"))))]
mod on_computer {
    use std::{path::PathBuf, sync::Arc};

    use azcloud_kit::{JoinCode, SharedKeyring, TokenServer};
    use azul::prelude::*;
    use azul_appkit::l10n::{t, Text};
    use azul_storage::AutoEncrypted;
    use azul_storage_azul::azul_transport::AzulTransport;

    use super::{drives, Press, WORD};
    use crate::{jobs::Job, spawn, DriveState};

    pub(crate) enum Work {
        SetUp { drive_id: String, auto: Arc<AutoEncrypted>, token_url: String, keyring: SharedKeyring, name: String, address: String, mail_folder: (PathBuf, PathBuf) },
        Button(Press),
    }

    pub(super) fn set_up(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) -> Result<(), Text> {
        if s.bridge.busy {
            return Ok(());
        }
        let address = s.bridge.address.clone();
        // One @ with something on both sides: it is a user name here, no mail goes to it.
        if address.split('@').filter(|part| !part.is_empty()).count() != 2 || address.contains(char::is_whitespace) {
            return Err(Text::key("azdrive-bridge-needs-address"));
        }
        let drives = drives(s);
        let drive_id = drives.get(s.bridge.drive).or(drives.first()).cloned();
        let drive_id = drive_id.ok_or_else(|| Text::key("azdrive-bridge-needs-drive"))?;
        let token_url =
            crate::encryption::token_url_of(s, &drive_id).ok_or_else(|| Text::key("azdrive-no-token-server"))?;
        let auto = crate::encryption::auto_of(s, &drive_id).ok_or_else(|| Text::key("azdrive-restore-open-first"))?;
        let (keyring, name) = (s.keyrings.user().clone(), t("azdrive-bridge-device"));
        let data_root = s.kit.clone().downcast_ref::<azul_appkit::ui::Kit>().map(|kit| kit.data_root.clone()).unwrap_or_default();
        let mail_folder = (azul_appkit::data::local_path(&data_root, "AzMail"), data_root);
        begin(info, app, s, Work::SetUp { drive_id, auto, token_url, keyring, name, address, mail_folder });
        Ok(())
    }

    pub(super) fn press(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, press: Press) {
        if !s.bridge.busy {
            begin(info, app, s, Work::Button(press));
        }
    }

    fn begin(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, work: Work) {
        s.bridge.busy = true;
        s.bridge.error = Text::default();
        spawn(info, app, s, Job::Bridge(work));
    }

    /// Does the work, on a worker thread.
    pub(crate) fn run(work: Work) -> Result<(), Text> {
        let options = azul_bridge::cli::Options { before: vec![WORD.to_string()], ..Default::default() };
        let done = match work {
            Work::Button(Press::Start) => azul_bridge::cli::turn_on(&options),
            Work::Button(Press::Off) => azul_bridge::cli::turn_off(&options),
            Work::Button(Press::NewPassword) => azul_bridge::cli::renew_password(&options),
            Work::SetUp { drive_id, auto, token_url, keyring, name, address, mail_folder } => {
                let options = azul_bridge::cli::Options {
                    address: Some(address),
                    token_url: Some(token_url.clone()),
                    mail_folder: Some(mail_folder),
                    ..options
                };
                if azul_bridge::cli::serves_drive(&options, &drive_id) {
                    azul_bridge::cli::set_up(&options, None)
                } else {
                    join(&options, &drive_id, &auto, &token_url, &keyring, &name)
                }
            }
        };
        done.map_err(|why| crate::l10n::said(&why))
    }

    /// Set up with a new device of the drive. When it does not come to one, the device is taken out of the drive again.
    fn join(
        options: &azul_bridge::cli::Options,
        drive_id: &str,
        auto: &AutoEncrypted,
        token_url: &str,
        keyring: &SharedKeyring,
        name: &str,
    ) -> Result<(), String> {
        let transport = AzulTransport::azlin(crate::USER_AGENT);
        let server = TokenServer::new(token_url, &transport).map_err(|e| e.to_string())?;
        let code = crate::encryption::invite_job(auto, auto.keyring().as_ref(), &|| {
            keyring.invite(&server, drive_id, name, None).map_err(|e| e.to_string())
        })?;
        let code = JoinCode::decode(code.as_str()).map_err(|e| e.to_string())?;
        let done = azul_bridge::cli::set_up(options, Some(&code));
        if done.is_err() && !azul_bridge::cli::serves_drive(options, drive_id) {
            if let Err(why) = keyring.remove_member(&server, drive_id, &code.member) {
                eprintln!("AZDRIVE_BRIDGE_DEVICE_LEFT {drive_id}: {why}");
            }
        }
        done
    }

    /// What it came to: the page as the bridge is now.
    pub(crate) fn finished(s: &mut DriveState, result: Result<(), Text>) {
        s.bridge.busy = false;
        s.bridge.reload();
        println!("AZDRIVE_BRIDGE {}", if s.bridge.running { "runs" } else { "off" });
        match result {
            Ok(()) => s.bridge.editing = false,
            Err(why) => s.bridge.error = Text::key("azdrive-bridge-failed").then(" ").then(why),
        }
    }
}

extern "C" fn on_copy(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, text, what)) = data
        .downcast_ref::<CopyRef>()
        .map(|c| (c.app.clone(), c.text.clone(), c.what.clone()))
    else {
        return Update::DoNothing;
    };
    clipboard(&mut info, &text);
    with_state(&mut app, &mut info, |_info, _app, s| {
        let what = azul_appkit::l10n::t_label(&what);
        s.info(Phrase::new("azdrive-bridge-copied").arg("what", what));
    })
}

extern "C" fn on_copy_password(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(mut app) = data.downcast_ref::<PasswordRef>().map(|p| p.app.clone()) else {
        return Update::DoNothing;
    };
    with_state(&mut app, &mut info, |info, app, s| {
        let source = s.bridge.settings.as_ref().map(BridgeSettings::password_source);
        match source {
            Some(PasswordSource::File(path)) => match bridge::file_password(&path) {
                Some(password) => copy_password(info, s, &password),
                None => s.error(Text::key("azdrive-bridge-no-password")),
            },
            Some(PasswordSource::Keyring(entry)) => {
                keyring(info, app, s, KeyringOp::BridgePassword, KeyringCall::Get(entry));
            }
            None => {}
        }
    })
}

/// The bridge's password, read: into the clipboard, never onto the screen.
pub(crate) fn copy_password(info: &mut CallbackInfo, s: &mut DriveState, password: &str) {
    password_copied(info, password);
    s.success(Text::key("azdrive-bridge-password-copied"));
}

/// The bridge's password on the clipboard as a secret ([`clipboard_secret`]); what "Copy
/// password" does to the window.
fn password_copied(window: &mut dyn SecretClipboard, password: &str) {
    clipboard_secret(
        window,
        password,
        "AZDRIVE_BRIDGE_PASSWORD_CLIPBOARD_CLEARED",
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A window that records what a copy asked of it.
    #[derive(Default)]
    struct Recorded {
        put: Vec<azul::dom::ClipboardContent>,
        timers: Vec<(String, u64)>,
    }

    impl SecretClipboard for Recorded {
        fn put(&mut self, content: azul::dom::ClipboardContent) {
            self.put.push(content);
        }

        fn clear_later(
            &mut self,
            secret: azul_appkit::secret_clipboard::CopiedSecret,
            delay_ms: u64,
        ) {
            self.timers.push((secret.text().to_string(), delay_ms));
        }
    }

    /// AZ-K14: "Copy password" put the bridge's password on the clipboard with `concealed: false`
    /// and never took it off, while the recovery code was concealed and cleared. Through the
    /// function "Copy password" calls: one copy, concealed, and one clear timer for that very text
    /// after a minute.
    #[test]
    fn az_k14_the_bridge_password_goes_to_the_clipboard_concealed_and_is_cleared_after_a_minute() {
        let mut window = Recorded::default();
        password_copied(&mut window, "k7m2p-9qxat-4bfw8");
        assert_eq!(window.put.len(), 1);
        assert!(window.put[0].concealed, "clipboard managers leave it alone");
        assert_eq!(window.put[0].plain_text.as_str(), "k7m2p-9qxat-4bfw8");
        assert_eq!(
            window.timers,
            [(String::from("k7m2p-9qxat-4bfw8"), 60_000)],
            "taken off again, once"
        );
    }

    /// AZ-K14: an address is no secret (not concealed, no timer), and the clear timer takes a
    /// secret off only while it is still what the clipboard holds: a later copy of the user's
    /// stays.
    #[test]
    fn az_k14_an_address_is_not_concealed_and_a_later_copy_is_not_cleared() {
        assert!(!content_of("http://127.0.0.1:1180/", false).concealed);
        assert!(content_of("k7m2p-9qxat-4bfw8", true).concealed);
        assert!(
            azul_appkit::secret_clipboard::still_ours(
                Some("k7m2p-9qxat-4bfw8"),
                "k7m2p-9qxat-4bfw8"
            ),
            "the secret: clear it"
        );
        assert!(
            azul_appkit::secret_clipboard::still_ours(None, "k7m2p-9qxat-4bfw8"),
            "nothing readable: clear it"
        );
        assert!(
            !azul_appkit::secret_clipboard::still_ours(
                Some("something the user copied since"),
                "k7m2p-9qxat-4bfw8"
            ),
            "another copy stays"
        );
    }
}
