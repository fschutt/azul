//! AzChat: the team chat of the Azlin apps: teams with text and voice channels, direct messages, threads, on a desktop and on a phone.
//!
//! The model is plain Rust, tested without a window, in azlin-chat-core (the fold of a conversation, the limits, the sealed
//! store, the backup into a team drive, the people); the rooms, their keys and the peer records are azlin-room-core's, the ones
//! AzMeet uses. This crate is the window and the glue:
//! - the plain parts: `nav` (rows, runs of a text, signs), `list_window` (which rows of a long list are built), `over` (what lies over the
//!   window), `voice` (a voice message as a file), `clock`;
//! - the meeting service: `net` (which conversations are kept up to date, the request each wants next, what lands in a log, who is here),
//!   `net_http` (the requests on threads), `engine` (what the answers do to the app);
//! - the window: `ui_frame` and the parts it is made of (`ui_rail`, `ui_channels`, `ui_head`, `ui_messages`, `ui_composer`, `ui_pane`,
//!   `ui_thread`, `ui_over`, `ui_screens`), its look: `look`; what a command does: `actions`; voice messages at work: `voice_run`; the
//!   pictures: `pictures`, `face`; the debug server's ops: `e2e_ops`, the state a scenario asks for: `snapshot`;
//! - `ui`: the state, the start, the layout, the settings page, the keys.

pub use azul_chat_core::{backup, limits, log, people, record, sample, seal, space, store};

mod actions;
mod attach;
mod backup_run;
mod clock;
mod e2e_ops;
mod sample_de;
mod engine;
mod face;
mod field;
pub mod identity;
pub mod ids;
pub mod l10n;
#[cfg(test)]
mod l10n_tests;
mod list_window;
mod look;
mod my_name;
mod nav;
mod net;
mod net_http;
mod open;
mod over;
mod peer_link;
mod pictures;
mod snapshot;
mod tool_bar;
mod ui_channels;
mod ui_composer;
mod ui_frame;
mod ui_head;
mod ui_messages;
mod ui_over;
mod ui_pane;
mod ui_rail;
mod ui_screens;
mod ui_thread;
mod voice;
mod voice_run;

/// The window (the state, the start, the layout, the settings, the keys).
pub mod ui;

/// Starts AzChat (the switches are read from the command line).
pub fn start() {
    ui::start();
}

/// The entry point of the Android build: the activity loads the library and this constructor starts the app.
#[cfg(target_os = "android")]
#[ctor::ctor(unsafe)]
fn azul_android_init() {
    start();
}
