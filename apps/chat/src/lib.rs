//! AzChat: the team chat of the Azlin apps, a Slack / Discord style window on azul's widget family (the sidebar with the
//! conversations, the ribbon whose Home band names the conversation, the message pane, the thread in the Preview, the phone's
//! drawer and bottom pane) that works the same on a phone.
//!
//! The model is plain Rust, tested without a window, in azlin-chat-core (the fold of a conversation, the limits, the sealed
//! store, the backup into a team drive, the people); the rooms, their keys and the peer records are azlin-room-core's, the ones
//! AzMeet uses. This crate is the window and the glue:
//! - `nav` (plain): what the sidebar, the rail and the ribbon hold and what their tags mean;
//! - the meeting service: `net` (plain: which conversations are kept up to date, the request each wants next, what lands in a log),
//!   `net_http` (the requests on threads), `engine` (what the answers do to the app);
//! - the frame: `ui_frame`, `ui_sidebar`, `ui_ribbon`, `ui_band`, `ui_messages`, `ui_composer`, `ui_thread`, `ui_screens`,
//!   `ui_status`; what a command does: `actions`; the debug server's ops: `e2e_ops`, the state a scenario asks for: `snapshot`;
//! - `ui`: the state, the start, the layout, the settings page, the keys.

pub use azul_chat_core::{backup, limits, log, people, record, sample, seal, space, store};

mod actions;
mod attach;
mod backup_run;
mod e2e_ops;
mod engine;
pub mod identity;
pub mod ids;
pub mod l10n;
#[cfg(test)]
mod l10n_tests;
mod nav;
mod net;
mod net_http;
mod peer_link;
mod snapshot;
mod ui_band;
mod ui_composer;
mod ui_frame;
mod ui_messages;
mod ui_ribbon;
mod ui_screens;
mod ui_sidebar;
mod ui_status;
mod ui_thread;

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
