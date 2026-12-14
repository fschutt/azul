//! Android accessibility bridge (`AccessibilityNodeProvider` <-> Azul).
//!
//! Android lacks an `accesskit` adapter and uses a virtual view hierarchy where a single `View`
//! implements `getAccessibilityNodeProvider()` and exposes virtual children by `i32` ID.
//!
//! - Threading: JNI upcalls run on the Java UI/accessibility thread while `android_main` drives
//!   `LayoutWindow`. Reads use a mutex-protected [`A11ySnapshot`] and inbound actions push to
//!   [`A11yActionQueue`] for the loop thread, avoiding data races with layout.
//! - Wire format: `nativeDescribeNode` packs one `\u{1}`-separated `String` per node to avoid
//!   multiple JNI round trips (`label|value|className|left|top|right|bottom|actions|flags|childIds`).
//!   Bounds are view-local physical pixels (Java adds screen offsets). `actions` and `flags` use
//!   Azul bitmasks translated by Java so Android constant changes cannot silently shift them.

#[cfg(feature = "a11y")]
use std::sync::Mutex;

use azul_core::dom::{AccessibilityAction, DomId, NodeId};
#[cfg(feature = "a11y")]
use azul_layout::managers::a11y_snapshot::A11ySnapshot;

use crate::desktop::shell2::common::accessibility::A11yActionQueue;

/// Field separator in the `nativeDescribeNode` wire format.
pub const FIELD_SEP: char = '\u{1}';

/// The virtual view id Android uses for "the host View itself".
/// (`AccessibilityNodeProvider.HOST_VIEW_ID`, which is `-1`.)
pub const HOST_VIEW_ID: i32 = -1;

// Action bitmask (Rust -> Java), mapped by `AzulAccessibilityBridge.java` to `ACTION_*`.

pub const ACT_CLICK: i32 = 1 << 0;
pub const ACT_FOCUS: i32 = 1 << 1;
pub const ACT_CLEAR_FOCUS: i32 = 1 << 2;
pub const ACT_SCROLL_FORWARD: i32 = 1 << 3;
pub const ACT_SCROLL_BACKWARD: i32 = 1 << 4;

// Node flags (Rust -> Java)

pub const FLAG_FOCUSABLE: i32 = 1 << 0;
pub const FLAG_FOCUSED: i32 = 1 << 1;
pub const FLAG_ENABLED: i32 = 1 << 2;
pub const FLAG_CHECKABLE: i32 = 1 << 3;
pub const FLAG_CHECKED: i32 = 1 << 4;
pub const FLAG_EDITABLE: i32 = 1 << 5;
pub const FLAG_CLICKABLE: i32 = 1 << 6;
pub const FLAG_SCROLLABLE: i32 = 1 << 7;
pub const FLAG_SELECTED: i32 = 1 << 8;

// Verb IDs (Java -> Rust), already translated from Android constants by Java.

pub const VERB_CLICK: i32 = 0;
pub const VERB_FOCUS: i32 = 1;
pub const VERB_CLEAR_FOCUS: i32 = 2;
pub const VERB_SCROLL_FORWARD: i32 = 3;
pub const VERB_SCROLL_BACKWARD: i32 = 4;
pub const VERB_A11Y_FOCUS: i32 = 5;
pub const VERB_CLEAR_A11Y_FOCUS: i32 = 6;

/// Android accessibility bridge shared with JNI upcalls via a `Mutex` over the shown snapshot.
#[cfg(feature = "a11y")]
pub struct AndroidAccessibilityAdapter {
    /// Actions TalkBack requested, drained by the frame loop.
    queue: A11yActionQueue,
    /// Active snapshot and logical-to-physical scale, paired under one `Mutex` so UI-thread reads
    /// and loop-thread updates stay synchronized.
    state: Mutex<Shown>,
}

/// The tree TalkBack is shown.
#[cfg(feature = "a11y")]
struct Shown {
    snapshot: A11ySnapshot,
    /// Logical -> physical scale (`density / 160`, which equals `dpi / 96` given how `android_main`
    /// derives the framework dpi). Android wants physical pixels; the snapshot carries logical units.
    scale: f32,
}

#[cfg(feature = "a11y")]
impl AndroidAccessibilityAdapter {
    #[must_use]
    pub fn new() -> Self {
        Self {
            queue: A11yActionQueue::new(),
            state: Mutex::new(Shown {
                snapshot: A11ySnapshot::default(),
                scale: 1.0,
            }),
        }
    }

    /// Pop one queued action. Same signature as the desktop adapters'
    /// `poll_action`, so the frame pumps are identical.
    #[must_use]
    pub fn poll_action(&self) -> Option<(DomId, NodeId, AccessibilityAction)> {
        self.queue.poll_action()
    }

    /// Replace the tree the Java side reads. Called after every layout, on the loop thread.
    pub fn update_snapshot(&self, snapshot: A11ySnapshot, scale: f32) {
        let scale = if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            1.0
        };
        if let Ok(mut shown) = self.state.lock() {
            shown.snapshot = snapshot;
            shown.scale = scale;
        }
    }

    /// Number of virtual views, i.e. exposed DOM nodes.
    #[must_use]
    pub fn node_count(&self) -> i32 {
        self.state
            .lock()
            .map_or(0, |s| i32::try_from(s.snapshot.len()).unwrap_or(i32::MAX))
    }

    /// Serialize one node for `createAccessibilityNodeInfo`.
    ///
    /// `HOST_VIEW_ID` describes the host `View` with the snapshot roots as children (required for
    /// TalkBack to reach the subtree). Returns `None` for stale IDs absent from the current snapshot
    /// so Java returns `null`.
    #[must_use]
    pub fn describe_node(&self, virtual_view_id: i32) -> Option<String> {
        let shown = self.state.lock().ok()?;
        let guard = &shown.snapshot;
        let scale = shown.scale;

        if virtual_view_id == HOST_VIEW_ID {
            let children = guard
                .roots
                .iter()
                .map(std::string::ToString::to_string)
                .collect::<Vec<_>>()
                .join(",");
            let w = (guard.window_size.width * scale).round() as i32;
            let h = (guard.window_size.height * scale).round() as i32;
            return Some(join_fields(&[
                guard.title.clone(),
                String::new(),
                "android.view.View".to_string(),
                "0".to_string(),
                "0".to_string(),
                w.to_string(),
                h.to_string(),
                "0".to_string(),
                FLAG_ENABLED.to_string(),
                children,
            ]));
        }

        let index = usize::try_from(virtual_view_id).ok()?;
        let element = guard.element(index)?;

        let px = |v: f32| (v * scale).round() as i32;
        let left = px(element.bounds.origin.x);
        let top = px(element.bounds.origin.y);
        let right = px(element.bounds.origin.x + element.bounds.size.width);
        let bottom = px(element.bounds.origin.y + element.bounds.size.height);

        let mut actions = 0;
        if element.supports(&AccessibilityAction::Default) {
            actions |= ACT_CLICK;
        }
        if element.supports(&AccessibilityAction::Focus) {
            actions |= ACT_FOCUS;
        }
        if element.supports(&AccessibilityAction::Blur) {
            actions |= ACT_CLEAR_FOCUS;
        }
        if element.supports(&AccessibilityAction::ScrollDown)
            || element.supports(&AccessibilityAction::ScrollRight)
        {
            actions |= ACT_SCROLL_FORWARD;
        }
        if element.supports(&AccessibilityAction::ScrollUp)
            || element.supports(&AccessibilityAction::ScrollLeft)
        {
            actions |= ACT_SCROLL_BACKWARD;
        }

        let mut flags = 0;
        if element.focusable {
            flags |= FLAG_FOCUSABLE;
        }
        if element.focused {
            flags |= FLAG_FOCUSED;
        }
        if !element.disabled {
            flags |= FLAG_ENABLED;
        }
        if element.checked.is_some() {
            flags |= FLAG_CHECKABLE;
        }
        if element.checked == Some(true) {
            flags |= FLAG_CHECKED;
        }
        if element.editable {
            flags |= FLAG_EDITABLE;
        }
        if element.selected {
            flags |= FLAG_SELECTED;
        }
        if actions & ACT_CLICK != 0 {
            flags |= FLAG_CLICKABLE;
        }
        if actions & (ACT_SCROLL_FORWARD | ACT_SCROLL_BACKWARD) != 0 {
            flags |= FLAG_SCROLLABLE;
        }

        let children = element
            .children
            .iter()
            .map(std::string::ToString::to_string)
            .collect::<Vec<_>>()
            .join(",");

        Some(join_fields(&[
            sanitize(&element.label),
            element.value.as_deref().map(sanitize).unwrap_or_default(),
            class_name_for(element).to_string(),
            left.to_string(),
            top.to_string(),
            right.to_string(),
            bottom.to_string(),
            actions.to_string(),
            flags.to_string(),
            children,
        ]))
    }

    /// Translate a `performAction` verb into an Azul action and queue it, returning whether it was
    /// accepted so TalkBack only hears success for supported actions. Direction-agnostic scroll
    /// verbs (`SCROLL_FORWARD`/`SCROLL_BACKWARD`) resolve against the node's scrollable axis.
    pub fn perform_action(&self, virtual_view_id: i32, verb: i32) -> bool {
        let Ok(shown) = self.state.lock() else {
            return false;
        };
        let guard = &shown.snapshot;
        let Ok(index) = usize::try_from(virtual_view_id) else {
            // HOST_VIEW_ID or garbage: no DOM node stands behind it.
            return false;
        };
        let Some(element) = guard.element(index) else {
            return false;
        };

        let action = match verb {
            VERB_CLICK => AccessibilityAction::Default,
            // Map both input focus and TalkBack's accessibility focus to Azul's unified Focus model.
            VERB_FOCUS | VERB_A11Y_FOCUS => AccessibilityAction::Focus,
            VERB_CLEAR_FOCUS | VERB_CLEAR_A11Y_FOCUS => AccessibilityAction::Blur,
            VERB_SCROLL_FORWARD => {
                if element.supports(&AccessibilityAction::ScrollDown) {
                    AccessibilityAction::ScrollDown
                } else {
                    AccessibilityAction::ScrollRight
                }
            }
            VERB_SCROLL_BACKWARD => {
                if element.supports(&AccessibilityAction::ScrollUp) {
                    AccessibilityAction::ScrollUp
                } else {
                    AccessibilityAction::ScrollLeft
                }
            }
            _ => return false,
        };

        if !element.supports(&action) {
            return false;
        }
        self.queue.push(element.dom_id, element.node_id, action);
        true
    }
}

#[cfg(feature = "a11y")]
impl Default for AndroidAccessibilityAdapter {
    fn default() -> Self {
        Self::new()
    }
}

/// Android widget class name reported to TalkBack (e.g., `android.widget.Button`), which
/// determines spoken hints like "double-tap to activate".
#[cfg(feature = "a11y")]
fn class_name_for(element: &azul_layout::managers::a11y_snapshot::A11yElement) -> &'static str {
    use azul_core::dom::AccessibilityRole;
    match element.role {
        AccessibilityRole::PushButton
        | AccessibilityRole::SplitButton
        | AccessibilityRole::ButtonDropdown
        | AccessibilityRole::ButtonMenu => "android.widget.Button",
        AccessibilityRole::CheckButton => "android.widget.CheckBox",
        AccessibilityRole::Switch => "android.widget.Switch",
        AccessibilityRole::RadioButton => "android.widget.RadioButton",
        AccessibilityRole::Link | AccessibilityRole::StaticText => "android.widget.TextView",
        AccessibilityRole::Text => "android.widget.EditText",
        AccessibilityRole::Graphic | AccessibilityRole::Diagram => "android.widget.ImageView",
        AccessibilityRole::Slider => "android.widget.SeekBar",
        AccessibilityRole::List => "android.widget.ListView",
        AccessibilityRole::ProgressBar => "android.widget.ProgressBar",
        _ => "android.view.View",
    }
}

/// Replace control characters (including the `\u{1}` field separator) in user text with spaces
/// so app labels cannot split fields in the wire record.
#[cfg(feature = "a11y")]
fn sanitize(s: &str) -> String {
    s.chars()
        .map(|c| if (c as u32) < 0x20 { ' ' } else { c })
        .collect()
}

#[cfg(feature = "a11y")]
fn join_fields(fields: &[String]) -> String {
    fields.join(&FIELD_SEP.to_string())
}

// Stub when the `a11y` feature is disabled

#[cfg(not(feature = "a11y"))]
pub struct AndroidAccessibilityAdapter {
    queue: A11yActionQueue,
}

#[cfg(not(feature = "a11y"))]
impl AndroidAccessibilityAdapter {
    #[must_use]
    pub fn new() -> Self {
        Self {
            queue: A11yActionQueue::new(),
        }
    }
    #[must_use]
    pub fn poll_action(&self) -> Option<(DomId, NodeId, AccessibilityAction)> {
        self.queue.poll_action()
    }
    #[must_use]
    pub fn node_count(&self) -> i32 {
        0
    }
    #[must_use]
    pub fn describe_node(&self, _virtual_view_id: i32) -> Option<String> {
        None
    }
    pub fn perform_action(&self, _virtual_view_id: i32, _verb: i32) -> bool {
        false
    }
}

#[cfg(not(feature = "a11y"))]
impl Default for AndroidAccessibilityAdapter {
    fn default() -> Self {
        Self::new()
    }
}

// JNI bridge (AzulAccessibilityBridge.java -> Rust): Java passes the `AndroidWindow*` cookie as a
// `jlong` on every call so neither side holds static state.

#[cfg(all(target_os = "android", feature = "android-activity"))]
mod jni_bridge {
    use super::HOST_VIEW_ID;

    /// Access the accessibility adapter behind Java's `UiBridge` cookie (`android/bridge.rs`).
    /// Runs on the Java UI/accessibility thread; state is mutex-guarded and the leaked bridge
    /// outlives `android_main` (closed adapters expose an empty tree).
    unsafe fn with_adapter<R>(
        native_ptr: i64,
        default: R,
        f: impl FnOnce(&super::AndroidAccessibilityAdapter) -> R,
    ) -> R {
        match super::super::bridge::from_cookie(native_ptr) {
            Some(bridge) if !bridge.queues.is_closed() => f(&bridge.accessibility),
            _ => default,
        }
    }

    /// How many virtual views the provider should expose.
    #[no_mangle]
    pub unsafe extern "system" fn Java_com_azul_a11y_AzulAccessibilityBridge_nativeGetNodeCount(
        _env: *mut jni::sys::JNIEnv,
        _class: jni::sys::jclass,
        native_ptr: i64,
    ) -> jni::sys::jint {
        with_adapter(
            native_ptr,
            0,
            super::AndroidAccessibilityAdapter::node_count,
        )
    }

    /// One node, packed. See the module docs for the field layout.
    /// Returns `null` for an id the current snapshot does not contain.
    #[no_mangle]
    pub unsafe extern "system" fn Java_com_azul_a11y_AzulAccessibilityBridge_nativeDescribeNode(
        env: *mut jni::sys::JNIEnv,
        _class: jni::sys::jclass,
        native_ptr: i64,
        virtual_view_id: jni::sys::jint,
    ) -> jni::sys::jstring {
        let null = core::ptr::null_mut();
        let described = with_adapter(native_ptr, None, |a| a.describe_node(virtual_view_id));
        let Some(text) = described else {
            return null;
        };
        let Ok(mut env) = jni::JNIEnv::from_raw(env) else {
            return null;
        };
        match env.new_string(text) {
            Ok(s) => s.into_raw(),
            Err(_) => null,
        }
    }

    /// Perform an action on a virtual view. The verb is already translated out
    /// of `AccessibilityNodeInfo.ACTION_*` by the Java side.
    #[no_mangle]
    pub unsafe extern "system" fn Java_com_azul_a11y_AzulAccessibilityBridge_nativePerformAction(
        _env: *mut jni::sys::JNIEnv,
        _class: jni::sys::jclass,
        native_ptr: i64,
        virtual_view_id: jni::sys::jint,
        verb: jni::sys::jint,
    ) -> jni::sys::jboolean {
        // HOST_VIEW_ID carries no DOM node; let the framework handle it.
        if virtual_view_id == HOST_VIEW_ID {
            return 0;
        }
        let ok = with_adapter(native_ptr, false, |a| {
            a.perform_action(virtual_view_id, verb)
        });
        if ok {
            // The action waits in the queue for the loop to apply it: a loop that is parked (background,
            // or idle once it stops polling) must hear about it.
            super::super::bridge::wake_event_loop();
        }
        u8::from(ok)
    }
}

#[cfg(test)]
#[cfg(feature = "a11y")]
mod tests {
    use super::*;

    #[test]
    fn sanitize_removes_the_field_separator() {
        let dirty = format!("a{FIELD_SEP}b\nc");
        let clean = sanitize(&dirty);
        assert!(!clean.contains(FIELD_SEP));
        assert_eq!(clean, "a b c");
    }

    #[test]
    fn host_node_lists_the_roots_and_never_fails() {
        let adapter = AndroidAccessibilityAdapter::new();
        // Empty snapshot: the host node must still exist, or TalkBack has no
        // entry point into the tree at all.
        let host = adapter
            .describe_node(HOST_VIEW_ID)
            .expect("the host node must always be describable");
        assert_eq!(host.split(FIELD_SEP).count(), 10);
        // Unknown virtual ids answer None (Java -> null), never a wrong node.
        assert!(adapter.describe_node(7).is_none());
        assert!(!adapter.perform_action(7, VERB_CLICK));
    }
}
