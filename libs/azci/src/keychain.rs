//! The system keyring, behind the gate of azlin-storage, and the window that asks the person on Windows
//! (`person.rs`), both through azul. A build without the window (a node's) has neither.
//!
//! Every call into the system keyring stands behind a `KeyringGate`, which stays closed until the
//! person acts. The command line is one explicit action of the person, so its gate is open
//! before the first call. The keyring of a command (`user`) may show the system's dialog. The
//! keyring of a job (`background`) never does, and never opens the gate: on a closed gate it
//! answers [`KeyringError::Deferred`] and the system is not asked at all. The window will build its keyrings
//! closed ([`Keyrings::closed`]) and open them with the first thing the person does that needs
//! a secret; no window action reads a secret yet.

use azlin_secrets::Keyring;
#[cfg(feature = "gui")]
use azlin_secrets::{KeyringError, Zeroizing, KEYRING_SERVICE};

/// What a keyring call may show. A job must never stop at a dialog; a command the user
/// typed may.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dialogs {
    Never,
    Allowed,
}

/// The keyring a caller of this kind gets, for a command of this program: its gate is open.
pub fn keyring(dialogs: Dialogs) -> Box<dyn Keyring> {
    let keyrings = Keyrings::for_command("an AzCI command");
    match dialogs {
        Dialogs::Allowed => keyrings.user(),
        Dialogs::Never => keyrings.background(),
    }
}

#[cfg(feature = "gui")]
mod system {
    use std::sync::Arc;

    use azul_storage::keyring::{KeyringError as Refusal, KeyringStore};
    use azul_storage_azul::azul_keyring::AppKeyrings;

    use super::{Keyring, KeyringError, Zeroizing, KEYRING_SERVICE};

    /// What a keyring of azlin-storage answers, in the words of the library.
    fn failure(refusal: Refusal) -> KeyringError {
        match refusal {
            Refusal::Deferred => KeyringError::Deferred,
            Refusal::Denied | Refusal::NotAsked | Refusal::Closed | Refusal::WrongPassword | Refusal::LockedOut => KeyringError::Denied,
            Refusal::Unavailable => KeyringError::Unavailable,
            Refusal::Failed(why) => KeyringError::Failed(why),
        }
    }

    /// A keyring of azlin-storage as the keyring of the secrets library. Items are text.
    struct Stored(Arc<dyn KeyringStore>);

    impl Keyring for Stored {
        fn put(&self, id: &str, value: &[u8]) -> Result<(), KeyringError> {
            let value = std::str::from_utf8(value)
                .map_err(|_| KeyringError::Failed("not text".to_string()))?;
            self.0.set(id, value).map_err(failure)
        }

        fn get(&self, id: &str) -> Result<Option<Zeroizing<Vec<u8>>>, KeyringError> {
            let found = self.0.get(id).map_err(failure)?;
            Ok(found.map(|text| Zeroizing::new(text.into_bytes())))
        }

        fn remove(&self, id: &str) -> Result<(), KeyringError> {
            self.0.delete(id).map_err(failure)
        }
    }

    /// The two keyrings of one run of the program, behind one gate.
    pub struct Keyrings {
        user: Arc<dyn KeyringStore>,
        background: Arc<dyn KeyringStore>,
    }

    impl Keyrings {
        /// A command the person typed: the whole run is one explicit action, so the gate is
        /// open before the first call. The items are in the service of azci and AzWorkspace
        /// (`io.azlin.ci`), which both read.
        pub fn for_command(why: &'static str) -> Keyrings {
            let app = AppKeyrings::opened_in(KEYRING_SERVICE, why);
            Keyrings { user: app.user(), background: app.background() }
        }

        /// The window: the gate stays closed until the person does something that reaches for
        /// a secret, and the first call of `user` opens it. No window action does yet.
        #[allow(dead_code)]
        pub fn closed(why: &'static str) -> Keyrings {
            let app = AppKeyrings::closed_in(KEYRING_SERVICE, why);
            Keyrings { user: app.user(), background: app.background() }
        }

        /// Keyrings made elsewhere: a test's, over a gate it holds.
        #[cfg(test)]
        pub fn from_stores(user: Arc<dyn KeyringStore>, background: Arc<dyn KeyringStore>) -> Keyrings {
            Keyrings { user, background }
        }

        /// For what the person does. Its first call opens the gate. It may show the system's
        /// dialog.
        pub fn user(&self) -> Box<dyn Keyring> {
            Box::new(Stored(self.user.clone()))
        }

        /// For a job. It never opens the gate and never shows a dialog; on a closed gate it
        /// answers [`KeyringError::Deferred`].
        pub fn background(&self) -> Box<dyn Keyring> {
            Box::new(Stored(self.background.clone()))
        }
    }
}

#[cfg(feature = "gui")]
pub use system::Keyrings;

/// A build without the window has no system keyring.
#[cfg(not(feature = "gui"))]
pub struct Keyrings;

#[cfg(not(feature = "gui"))]
mod absent {
    use azlin_secrets::{KeyringError, Zeroizing};

    use super::{Keyring, Keyrings};

    struct NoKeyring;

    impl Keyring for NoKeyring {
        fn put(&self, _: &str, _: &[u8]) -> Result<(), KeyringError> {
            Err(KeyringError::Unavailable)
        }

        fn get(&self, _: &str) -> Result<Option<Zeroizing<Vec<u8>>>, KeyringError> {
            Err(KeyringError::Unavailable)
        }

        fn remove(&self, _: &str) -> Result<(), KeyringError> {
            Err(KeyringError::Unavailable)
        }
    }

    impl Keyrings {
        pub fn for_command(_why: &'static str) -> Keyrings {
            Keyrings
        }

        pub fn user(&self) -> Box<dyn Keyring> {
            Box::new(NoKeyring)
        }

        pub fn background(&self) -> Box<dyn Keyring> {
            Box::new(NoKeyring)
        }
    }
}

/// Whether this build of azci reaches a keyring of the system for the keys of the machine.
#[cfg(feature = "mesh")]
pub const HAS_KEYRING: bool = cfg!(any(feature = "gui", target_os = "macos"));

/// Why the keys of the machine do not go into the keyring by themselves; `None`: they do (`mesh/net/custody.rs`).
#[cfg(feature = "mesh")]
pub fn not_by_itself() -> Option<&'static str> {
    (!cfg!(target_os = "macos")).then_some("the azci of the install script reaches no keyring on this system")
}

/// Where the keys of this machine in its network are kept, for a command the person typed ([`Dialogs::Allowed`]) or for the
/// listener and the followers of jobs ([`Dialogs::Never`]). They are entries of the keyring that the Azlin apps share, because
/// AzWorkspace takes machines out of the network with the owner key. On macOS every build of azci reaches the login keychain the same way
/// (`login_keychain.rs`), without a dialog for either. A build without the window has no keyring on another system.
#[cfg(all(feature = "mesh", target_os = "macos"))]
pub fn machine_keys(_dialogs: Dialogs) -> std::sync::Arc<dyn azul_storage::keyring::KeyringStore> {
    crate::login_keychain::machine_keys(azul_storage::keyring::KeyringNamespace::AZLIN_SHARED)
}

#[cfg(all(feature = "gui", feature = "mesh", not(target_os = "macos")))]
pub fn machine_keys(dialogs: Dialogs) -> std::sync::Arc<dyn azul_storage::keyring::KeyringStore> {
    #[cfg(feature = "test-hooks")]
    read_test_switches();
    let app = azul_storage_azul::azul_keyring::AppKeyrings::opened_for("an AzCI command");
    match dialogs {
        Dialogs::Allowed => app.user(),
        Dialogs::Never => app.background(),
    }
}

#[cfg(all(not(feature = "gui"), feature = "mesh", not(target_os = "macos")))]
pub fn machine_keys(_dialogs: Dialogs) -> std::sync::Arc<dyn azul_storage::keyring::KeyringStore> {
    std::sync::Arc::new(azul_storage::key_file::NoKeyring)
}

/// The keyring `own` of another program of ours (AzWorkspace) for reading the keys of this machine. On macOS the entries are not its own, so
/// they come the way azci gets them. The gate of `own` decides for both: a closed one asks nothing.
#[cfg(feature = "mesh")]
pub fn keys_for_another_program(own: std::sync::Arc<dyn azul_storage::keyring::KeyringStore>) -> std::sync::Arc<dyn azul_storage::keyring::KeyringStore> {
    #[cfg(target_os = "macos")]
    return std::sync::Arc::new(crate::login_keychain::OwnThenTool { own, tool: machine_keys(Dialogs::Never) });
    #[cfg(not(target_os = "macos"))]
    own
}

/// A test build reads its `AZ_*` switches, among them the keyring kept in a file, when
/// azul creates an app. The command line has no other reason to create one.
#[cfg(all(feature = "gui", feature = "test-hooks"))]
pub fn read_test_switches() {
    use azul::prelude::*;
    // kept: nothing is gained by taking it apart again
    std::mem::forget(App::create(RefAny::new(0u8), AppConfig::create()));
}

/// The dialog of the system from a small window (`person.rs`, on Windows): azul asks from one. The window ends this process with the code of the answer.
/// It shows the pages of a long question before, and the dialog opens with the last one.
#[cfg(feature = "gui")]
pub fn person_at_the_window(pages: azlin_local_account::pages::Pages) -> azlin_local_account::dialog::Said {
    presence::ask(pages)
}

#[cfg(not(feature = "gui"))]
pub fn person_at_the_window(_pages: azlin_local_account::pages::Pages) -> azlin_local_account::dialog::Said {
    azlin_local_account::dialog::Said::NotAsked
}

#[cfg(feature = "gui")]
mod presence {
    use std::time::Instant;

    use azlin_local_account::{dialog::Said, pages::{Page, Pages}};
    use azul::{
        biometric::{BiometricPrompt, BiometricResult},
        prelude::*,
        str::String as AzString,
        time::SystemTimeDiff,
        widgets::Button,
    };

    /// Each page waits this long.
    const PATIENCE_SECONDS: u64 = 120;

    struct Asking {
        /// The pages that are still to be turned, the next one first.
        before: std::collections::VecDeque<Page>,
        last: Page,
        reason: String,
        since: Instant,
    }

    pub fn ask(pages: Pages) -> Said {
        let asking = Asking { before: pages.before_the_last().into(), last: pages.last(), reason: pages.reason(), since: Instant::now() };
        let app = App::create(RefAny::new(asking), AppConfig::create().with_theme("flora"));
        let mut window = WindowCreateOptions::create(layout);
        window.window_state.title = "AzCI".into();
        window.window_state.size.dimensions = LogicalSize::create(460.0, 400.0);
        window.create_callback = Some(Callback::create(on_open)).into();
        app.run(window);
        // the window was closed without an answer
        Said::No
    }

    /// A word that is longer than a line goes on on the next one: beside the window nobody reads it.
    fn text_of(text: &str) -> Dom {
        Dom::create_p_with_text(text).with_css("word-break: break-word;")
    }

    /// The question is over: ends the process with its outcome.
    fn end(said: Said) -> ! {
        std::process::exit(i32::from(crate::person::window::code(said)))
    }

    extern "C" fn layout(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
        let shown = data.downcast_ref::<Asking>().map(|a| (a.before.front().unwrap_or(&a.last).clone(), a.before.is_empty()));
        let mut body = Dom::create_body()
            .with_css("padding: 24px;")
            .with_callback(EventFilter::Window(WindowEventFilter::BiometricResult), data.clone(), on_answer)
            .with_callback(EventFilter::Window(WindowEventFilter::CloseRequested), data.clone(), on_close);
        let Some((page, is_last)) = shown else { return body };
        if page.of == 1 {
            return body.with_child(text_of(&format!("AzCI wants to {}.", page.text)));
        }
        body.add_child(Dom::create_p_with_text(format!("AzCI asks for your yes: {} of {}", page.number, page.of).as_str()).with_css("font-weight: bold;"));
        body.add_child(text_of(&page.text));
        if !is_last {
            let mut buttons = Dom::create_div().with_css("display: flex; flex-direction: row; justify-content: flex-end; gap: 8px; margin-top: 12px;");
            let (mut no, mut next) = (Button::create("No"), Button::create("Next"));
            no.set_on_click(data.clone(), on_close);
            next.set_on_click(data, on_next);
            buttons.add_child(no.dom());
            buttons.add_child(next.dom());
            body.add_child(buttons);
        }
        body
    }

    /// Opens the dialog of the system, once there is no page before the last one any more. That one takes the yes.
    fn ask_on_the_last(data: &mut RefAny, info: &mut CallbackInfo) {
        let reason = data.downcast_ref::<Asking>().filter(|a| a.before.is_empty()).map(|a| a.reason.clone());
        if let Some(reason) = reason {
            info.request_biometric_auth(BiometricPrompt { reason: AzString::from(reason.as_str()), cancel_label: AzString::from(""), allow_device_credential: true });
        }
    }

    extern "C" fn on_next(mut data: RefAny, mut info: CallbackInfo) -> Update {
        let turned = data.downcast_mut::<Asking>().and_then(|mut a| {
            a.since = Instant::now();
            a.before.pop_front()
        });
        if turned.is_none() {
            return Update::DoNothing;
        }
        ask_on_the_last(&mut data, &mut info);
        Update::RefreshDom
    }

    extern "C" fn on_open(mut data: RefAny, mut info: CallbackInfo) -> Update {
        ask_on_the_last(&mut data, &mut info);
        let get_time = info.get_system_time_fn();
        info.add_timer(TimerId::unique(), Timer::create(data, on_wait, get_time).with_interval(Duration::System(SystemTimeDiff::from_millis(500))));
        Update::RefreshDom
    }

    extern "C" fn on_answer(_: RefAny, info: CallbackInfo) -> Update {
        let Some(result) = info.get_biometric_result().into_option() else {
            return Update::DoNothing;
        };
        end(match result {
            BiometricResult::Authenticated | BiometricResult::FellBackToPasscode => Said::Yes,
            BiometricResult::Unavailable | BiometricResult::NotEnrolled | BiometricResult::Error => Said::NotAsked,
            BiometricResult::Cancelled => Said::No,
            BiometricResult::Failed | BiometricResult::LockedOut => Said::NotHim,
        })
    }

    extern "C" fn on_close(_: RefAny, _: CallbackInfo) -> Update {
        end(Said::No)
    }

    extern "C" fn on_wait(mut data: RefAny, _: TimerCallbackInfo) -> TimerCallbackReturn {
        if data.downcast_ref::<Asking>().is_some_and(|a| a.since.elapsed().as_secs() >= PATIENCE_SECONDS) {
            end(Said::NoAnswer);
        }
        TimerCallbackReturn::continue_unchanged()
    }
}

#[cfg(all(test, feature = "gui"))]
#[path = "keychain_test.rs"]
mod tests;
