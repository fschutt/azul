//! Linux accessibility integration bridging Azul's accessibility tree to AT-SPI
//! via `accesskit_unix`.

use std::sync::{Arc, Mutex};

#[cfg(feature = "a11y")]
use accesskit::{ActionHandler, ActionRequest, ActivationHandler, DeactivationHandler, TreeUpdate};
#[cfg(feature = "a11y")]
use accesskit_unix::Adapter;
#[cfg(feature = "a11y")]
use azul_core::dom::{AccessibilityAction, DomId, NodeId};

#[cfg(feature = "a11y")]
use crate::desktop::shell2::common::accessibility::A11yTreeFeed;

/// Linux accessibility adapter that bridges Azul and AT-SPI
#[cfg(feature = "a11y")]
pub struct LinuxAccessibilityAdapter {
    /// accesskit adapter for Linux
    adapter: Arc<Mutex<Option<Adapter>>>,
    /// Pending actions from assistive technology
    pending_actions: Arc<Mutex<Vec<ActionRequest>>>,
    /// The complete current tree, shared with the ActivationHandler so a screen reader that connects
    /// late gets a full tree rather than whatever incremental update came last.
    feed: Arc<A11yTreeFeed>,
}

#[cfg(feature = "a11y")]
impl LinuxAccessibilityAdapter {
    /// Create a new Linux accessibility adapter
    pub fn new() -> Self {
        Self {
            adapter: Arc::new(Mutex::new(None)),
            pending_actions: Arc::new(Mutex::new(Vec::new())),
            feed: A11yTreeFeed::new(),
        }
    }

    /// Initializes the `accesskit_unix` adapter and AT-SPI connection after window creation.
    pub fn initialize(&mut self, _window_name: &str) -> Result<(), String> {
        let pending_actions = Arc::clone(&self.pending_actions);

        // Create handlers
        let activation_handler = AccessibilityActionHandler {
            pending_actions: Arc::clone(&pending_actions),
            feed: Arc::clone(&self.feed),
        };
        let action_handler = AccessibilityActionHandler {
            pending_actions: Arc::clone(&pending_actions),
            feed: Arc::clone(&self.feed),
        };
        let deactivation_handler = AccessibilityDeactivationHandler;

        // Create the accesskit adapter - wrap in catch_unwind for safety
        // DBus connection can fail in various ways
        let adapter_result = crate::desktop::recoverable_panic::catch(|| {
            Adapter::new(activation_handler, action_handler, deactivation_handler)
        });

        match adapter_result {
            Ok(adapter) => {
                if let Ok(mut guard) = self.adapter.try_lock() {
                    *guard = Some(adapter);
                }
                Ok(())
            }
            Err(_) => {
                // Accessibility initialization failed - not critical, continue without it
                Ok(())
            }
        }
    }

    /// Updates the accessibility tree after layout; uses `try_lock` and skips if
    /// contended to avoid blocking the UI thread.
    pub fn update_tree(&self, tree_update: TreeUpdate) {
        let Some(tree_update) = self.feed.next_update(tree_update) else {
            return;
        };
        let had_tree = tree_update.tree.is_some();
        // Use try_lock to avoid blocking the UI thread
        let Ok(mut guard) = self.adapter.try_lock() else {
            // Skip the update if the lock is not available - and hand the
            // adapter the complete tree next time, not a patch against the
            // one it missed.
            self.feed.missed();
            return;
        };

        if let Some(adapter) = guard.as_mut() {
            // Catch panics; `accesskit_unix` emits AT-SPI events internally and returns `()`.
            let applied = crate::desktop::recoverable_panic::catch(|| {
                adapter.update_if_active(|| tree_update);
            });
            if applied.is_ok() {
                self.feed.delivered(had_tree);
            } else {
                self.feed.missed();
            }
        }
    }

    /// Notifies `accesskit_unix` of window focus changes (`FocusIn`/`FocusOut` on X11,
    /// `wl_keyboard` enter/leave on Wayland), as the adapter does not observe focus itself.
    pub fn set_focus(&self, has_focus: bool) {
        let Ok(mut guard) = self.adapter.try_lock() else {
            return;
        };
        if let Some(adapter) = guard.as_mut() {
            let _ = crate::desktop::recoverable_panic::catch(|| {
                adapter.update_window_focus_state(has_focus);
            });
        }
    }

    /// Sets the root window bounds in physical root coordinates for AT-SPI
    /// screen-coordinate queries (X11 `ConfigureNotify` only; Wayland omits global
    /// coordinates, and outer/inner bounds coincide due to client-side decorations).
    pub fn set_root_window_bounds(&self, x: f64, y: f64, width: f64, height: f64) {
        let rect = accesskit::Rect {
            x0: x,
            y0: y,
            x1: x + width,
            y1: y + height,
        };
        let Ok(mut guard) = self.adapter.try_lock() else {
            return;
        };
        if let Some(adapter) = guard.as_mut() {
            let _ = crate::desktop::recoverable_panic::catch(|| {
                adapter.set_root_window_bounds(rect, rect);
            });
        }
    }

    /// Drains pending assistive-technology action requests without blocking.
    pub fn take_pending_actions(&self) -> Vec<ActionRequest> {
        // Use try_lock to avoid blocking
        if let Ok(mut pending) = self.pending_actions.try_lock() {
            std::mem::take(&mut *pending)
        } else {
            Vec::new()
        }
    }

    /// Poll for a single accessibility action, decoded into Azul types
    pub fn poll_action(&self) -> Option<(DomId, NodeId, AccessibilityAction)> {
        let actions = self.take_pending_actions();
        if actions.is_empty() {
            return None;
        }

        // Process first action, re-queue the rest
        let mut iter = actions.into_iter();
        let request = iter.next()?;

        // Re-queue remaining actions
        let remaining: Vec<_> = iter.collect();
        if !remaining.is_empty() {
            if let Ok(mut pending) = self.pending_actions.try_lock() {
                pending.extend(remaining);
            }
        }

        let (dom_id, node_id) =
            azul_layout::managers::a11y::decode_a11y_node_id(request.target_node);
        let action = azul_layout::managers::a11y::map_accesskit_action(request)?;
        Some((dom_id, node_id, action))
    }
}

#[cfg(feature = "a11y")]
struct AccessibilityActionHandler {
    pending_actions: Arc<Mutex<Vec<ActionRequest>>>,
    /// Shared with LinuxAccessibilityAdapter::update_tree.
    feed: Arc<A11yTreeFeed>,
}

#[cfg(feature = "a11y")]
impl ActivationHandler for AccessibilityActionHandler {
    fn request_initial_tree(&mut self) -> Option<TreeUpdate> {
        self.feed.initial_tree()
    }
}

#[cfg(feature = "a11y")]
impl ActionHandler for AccessibilityActionHandler {
    fn do_action(&mut self, request: ActionRequest) {
        // Queue the action for processing by the main event loop
        // Use try_lock to avoid blocking - drop action if lock unavailable
        if let Ok(mut pending) = self.pending_actions.try_lock() {
            pending.push(request);
        }
    }
}

#[cfg(feature = "a11y")]
struct AccessibilityDeactivationHandler;

#[cfg(feature = "a11y")]
impl DeactivationHandler for AccessibilityDeactivationHandler {
    fn deactivate_accessibility(&mut self) {
        // Called when accessibility is deactivated
        // No cleanup needed for now
    }
}

/// Stub implementation when accessibility feature is disabled
#[cfg(not(feature = "a11y"))]
#[derive(Debug, Clone, Copy)]
pub struct LinuxAccessibilityAdapter;

#[cfg(not(feature = "a11y"))]
impl LinuxAccessibilityAdapter {
    pub fn new() -> Self {
        Self
    }

    pub fn initialize(&mut self, _window_name: &str) -> Result<(), String> {
        Ok(())
    }

    pub fn update_tree(&self, _tree_update: ()) {}

    pub fn set_focus(&self, _has_focus: bool) {}

    pub fn set_root_window_bounds(&self, _x: f64, _y: f64, _width: f64, _height: f64) {}

    pub fn take_pending_actions(&self) -> Vec<()> {
        Vec::new()
    }
}
