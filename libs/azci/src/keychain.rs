//! The system keyring, behind the gate of azlin-storage, and the check that the user is at the
//! machine, both through azul. A build without the window (a node's) has neither.
//!
//! Every call into the system keyring stands behind a `KeyringGate`, which stays closed until the
//! person acts. The command line is one explicit action of the person, so its gate is open
//! before the first call. The keyring of a command (`user`) may show the system's dialog. The
//! keyring of a job (`background`) never does, and never opens the gate: on a closed gate it
//! answers [`KeyringError::Deferred`] and the system is not asked at all. The window will build its keyrings
//! closed ([`Keyrings::closed`]) and open them with the first thing the person does that needs
//! a secret; no window action reads a secret yet.

use std::io::IsTerminal;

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

/// What runs once the user has shown they are here.
pub type Then = Box<dyn FnOnce() -> Result<(), String>>;

/// Runs `then` after the system's check that the user is here (Touch ID or the password).
/// Where the system cannot ask, only for an interactive terminal.
///
/// When the check runs, the process ends with its outcome and this does not return.
pub fn for_the_user(reason: String, then: Then) -> Result<(), String> {
    #[cfg(feature = "gui")]
    if presence::can_ask() {
        return presence::ask(reason, then);
    }
    let _ = reason;
    only_in_a_terminal(then)
}

fn only_in_a_terminal(then: Then) -> Result<(), String> {
    if std::io::stdout().is_terminal() {
        then()
    } else {
        Err("this system cannot check that you are here, so this works only in a terminal".to_string())
    }
}

/// azul asks from a window, so a small one opens for the question.
#[cfg(feature = "gui")]
mod presence {
    use std::{io::Write, time::Instant};

    use azul::{
        biometric::{BiometricPrompt, BiometricResult},
        prelude::*,
        str::String as AzString,
        time::SystemTimeDiff,
    };

    use super::{only_in_a_terminal, Then};

    /// The question waits this long.
    const PATIENCE_SECONDS: u64 = 120;

    pub fn can_ask() -> bool {
        // a Linux session without a display cannot open the window that asks
        !cfg!(target_os = "linux")
            || ["DISPLAY", "WAYLAND_DISPLAY"]
                .iter()
                .any(|v| std::env::var_os(v).is_some_and(|v| !v.is_empty()))
    }

    struct Asking {
        reason: String,
        since: Instant,
        then: Option<Then>,
    }

    pub fn ask(reason: String, then: Then) -> Result<(), String> {
        let asking = Asking { reason, since: Instant::now(), then: Some(then) };
        let app = App::create(RefAny::new(asking), AppConfig::create().with_theme("flora"));
        let mut window = WindowCreateOptions::create(layout);
        window.window_state.title = "AzCI".into();
        window.window_state.size.dimensions = LogicalSize::create(460.0, 140.0);
        window.create_callback = Some(Callback::create(on_open)).into();
        app.run(window);
        // the window was closed without an answer
        Err("not confirmed".to_string())
    }

    /// The command is over: ends the process with its outcome.
    fn end(done: Result<(), String>) -> ! {
        let code = match done {
            Ok(()) => 0,
            Err(why) => {
                eprintln!("AzCI: {why}");
                2
            }
        };
        let _ = std::io::stdout().flush();
        std::process::exit(code)
    }

    extern "C" fn layout(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
        let reason = data
            .downcast_ref::<Asking>()
            .map(|a| a.reason.clone())
            .unwrap_or_default();
        Dom::create_body()
            .with_css("padding: 24px;")
            .with_child(Dom::create_p_with_text(format!("AzCI wants to {reason}.").as_str()))
            .with_callback(
                EventFilter::Window(WindowEventFilter::BiometricResult),
                data.clone(),
                on_answer,
            )
            .with_callback(
                EventFilter::Window(WindowEventFilter::CloseRequested),
                data,
                on_close,
            )
    }

    extern "C" fn on_open(mut data: RefAny, mut info: CallbackInfo) -> Update {
        let reason = data.downcast_ref::<Asking>().map(|a| a.reason.clone());
        let Some(reason) = reason else {
            return Update::DoNothing;
        };
        info.request_biometric_auth(BiometricPrompt {
            reason: AzString::from(reason.as_str()),
            cancel_label: AzString::from(""),
            allow_device_credential: true,
        });
        let get_time = info.get_system_time_fn();
        info.add_timer(
            TimerId::unique(),
            Timer::create(data, on_wait, get_time)
                .with_interval(Duration::System(SystemTimeDiff::from_millis(500))),
        );
        Update::RefreshDom
    }

    extern "C" fn on_answer(mut data: RefAny, info: CallbackInfo) -> Update {
        let Some(result) = info.get_biometric_result().into_option() else {
            return Update::DoNothing;
        };
        let then = data.downcast_mut::<Asking>().and_then(|mut a| a.then.take());
        let Some(then) = then else {
            return Update::DoNothing;
        };
        end(match result {
            BiometricResult::Authenticated | BiometricResult::FellBackToPasscode => then(),
            BiometricResult::Unavailable | BiometricResult::NotEnrolled => only_in_a_terminal(then),
            BiometricResult::Cancelled => Err("cancelled".to_string()),
            _ => Err("the check failed".to_string()),
        })
    }

    extern "C" fn on_close(_: RefAny, _: CallbackInfo) -> Update {
        end(Err("cancelled".to_string()))
    }

    extern "C" fn on_wait(mut data: RefAny, _: TimerCallbackInfo) -> TimerCallbackReturn {
        let waited = data
            .downcast_ref::<Asking>()
            .is_some_and(|a| a.since.elapsed().as_secs() >= PATIENCE_SECONDS);
        if waited {
            end(Err("no answer".to_string()));
        }
        TimerCallbackReturn::continue_unchanged()
    }
}

#[cfg(all(test, feature = "gui"))]
#[path = "keychain_test.rs"]
mod tests;
