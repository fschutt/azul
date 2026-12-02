//! Lazy `libgtk-3` input method fallback context for X11 and Wayland.
//!
//! Used to report the focused caret rectangle (`gtk_im_context_set_cursor_location`) when
//! XIM or text-input-v3 is unavailable. Loaded lazily via `OnceCell` on first caret update to
//! avoid pulling in GTK/GDK/Pango/Cairo at window creation, and recorded under `gtk_im_loaded`.

use std::rc::Rc;

use super::x11::dlopen::{Gtk3Im, GtkIMContext};
use crate::desktop::startup_timeline::StartupTimeline;

/// libgtk-3 and the input method context made from it.
pub struct GtkImFallback {
    pub gtk: Rc<Gtk3Im>,
    pub context: *mut GtkIMContext,
}

/// Lazily loads `libgtk-3` and creates an IM context, returning `None` if unavailable.
///
/// Called at most once per window on the first caret position update; `shell` identifies the
/// caller in logs and the startup timeline.
pub fn load(startup: &StartupTimeline, shell: &str) -> Option<GtkImFallback> {
    let loaded = match Gtk3Im::new() {
        Ok(gtk) => {
            let context = unsafe { (gtk.gtk_im_context_simple_new)() };
            if context.is_null() {
                crate::plog_warn!("[{}] Failed to create GTK IM context instance", shell);
                None
            } else {
                crate::plog_info!("[{}] GTK3 IM context loaded for IME support", shell);
                Some(GtkImFallback { gtk, context })
            }
        }
        Err(e) => {
            crate::plog_debug!(
                "[{}] GTK3 IM not available (IME positioning disabled): {:?}",
                shell,
                e
            );
            None
        }
    };
    startup.mark_with("gtk_im_loaded", || {
        format!("{shell} loaded={}", loaded.is_some())
    });
    loaded
}

#[cfg(test)]
#[path = "gtk_im_test.rs"]
mod gtk_im_test;
