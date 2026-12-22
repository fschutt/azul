//! iOS accessibility bridge between UIKit `UIAccessibility` and Azul.
//!
//! Because `accesskit` has no UIKit adapter, this module converts
//! [`azul_layout::managers::a11y_snapshot::A11ySnapshot`] into retained `AzulA11yElement`
//! (`UIAccessibilityElement`) instances vended by `AzulView` as a `UIAccessibilityContainer`.
//!
//! UIKit callbacks (`accessibilityActivate`, `accessibilityIncrement`/`Decrement`,
//! `accessibilityScroll:`, focus changes) push [`azul_core::dom::AccessibilityAction`]s onto
//! [`A11yActionQueue`], drained from the `CADisplayLink` tick to avoid re-entering layout during
//! UIKit traversal. [`IOSAccessibilityAdapter`] retains elements (UIKit does not retain container
//! elements), keeps the object of an element that is on the page still, so that VoiceOver keeps its
//! place (`ios_logic::elements_that_go_on`), posts `UIAccessibilityLayoutChangedNotification` when
//! elements came or went, and safely ignores stale element indices. The escape gesture (two fingers,
//! a "Z") is Back.

#[cfg(feature = "a11y")]
use std::ffi::CString;

#[cfg(feature = "a11y")]
use azul_core::dom::{AccessibilityAction, AccessibilityRole, DomId, NodeId};
#[cfg(feature = "a11y")]
use azul_layout::managers::a11y_snapshot::A11ySnapshot;
#[cfg(feature = "a11y")]
use objc::declare::ClassDecl;
#[cfg(feature = "a11y")]
use objc::runtime::{Class, Object, Sel};
#[cfg(feature = "a11y")]
use objc::{class, msg_send, sel, sel_impl};

#[cfg(feature = "a11y")]
use crate::desktop::shell2::common::{accessibility::A11yActionQueue, ios_logic};
#[cfg(feature = "a11y")]
use crate::desktop::shell2::common::debug_server::LogCategory;
#[cfg(feature = "a11y")]
use crate::log_error;

// UIKit constants: linked rather than hardcoded so mismatched symbols fail at link time.

#[cfg(feature = "a11y")]
#[link(name = "UIKit", kind = "framework")]
extern "C" {
    static UIAccessibilityTraitNone: u64;
    static UIAccessibilityTraitButton: u64;
    static UIAccessibilityTraitLink: u64;
    static UIAccessibilityTraitImage: u64;
    static UIAccessibilityTraitStaticText: u64;
    static UIAccessibilityTraitHeader: u64;
    static UIAccessibilityTraitNotEnabled: u64;
    static UIAccessibilityTraitSelected: u64;
    static UIAccessibilityTraitAdjustable: u64;

    /// `UIAccessibilityNotifications` is `uint32_t`.
    static UIAccessibilityLayoutChangedNotification: u32;

    fn UIAccessibilityPostNotification(notification: u32, argument: *mut Object);
    fn UIAccessibilityIsVoiceOverRunning() -> bool;
}

/// `UIAccessibilityScrollDirection`. These ARE spelled out in the header as an
/// `NS_ENUM` with explicit values, so they are safe to name here.
#[cfg(feature = "a11y")]
mod scroll_direction {
    pub const RIGHT: i64 = 1;
    pub const LEFT: i64 = 2;
    pub const UP: i64 = 3;
    pub const DOWN: i64 = 4;
}

/// `NSNotFound`, i.e. `NSIntegerMax`. What
/// `indexOfAccessibilityElement:` must return for an element it does not own.
#[cfg(feature = "a11y")]
const NS_NOT_FOUND: i64 = i64::MAX;

/// Name of the ivar on `AzulA11yElement` holding the snapshot index.
#[cfg(feature = "a11y")]
const INDEX_IVAR: &str = "azulSnapshotIndex";

// Adapter

/// Owns the UIKit element list and the inbound action queue.
#[cfg(feature = "a11y")]
pub struct IOSAccessibilityAdapter {
    /// Actions VoiceOver requested, drained by the frame loop.
    queue: A11yActionQueue,
    /// The tree UIKit is currently being shown.
    snapshot: A11ySnapshot,
    /// Retained `AzulA11yElement`s, index-aligned with `snapshot.elements`.
    /// UIKit does not retain what a container vends, so these are ours to keep
    /// alive and ours to release.
    elements: Vec<*mut Object>,
    /// The person made the escape gesture; the next display tick goes back.
    escape: core::cell::Cell<bool>,
}

#[cfg(feature = "a11y")]
impl IOSAccessibilityAdapter {
    #[must_use]
    pub fn new() -> Self {
        Self {
            queue: A11yActionQueue::new(),
            snapshot: A11ySnapshot::default(),
            elements: Vec::new(),
            escape: core::cell::Cell::new(false),
        }
    }

    /// The escape gesture since the last call.
    pub fn take_escape(&self) -> bool {
        self.escape.take()
    }

    /// Pop one queued action, decoded into Azul types. Same signature as the
    /// desktop adapters' `poll_action`, so the frame pumps are identical.
    #[must_use]
    pub fn poll_action(&self) -> Option<(DomId, NodeId, AccessibilityAction)> {
        self.queue.poll_action()
    }

    /// Queues `action` for `index`, returning `false` if the index is stale or unsupported.
    pub fn queue_action_for(&self, index: usize, action: &AccessibilityAction) -> bool {
        let Some(element) = self.snapshot.element(index) else {
            return false;
        };
        if !element.supports(action) {
            return false;
        }
        self.queue
            .push(element.dom_id, element.node_id, action.clone());
        true
    }

    /// Number of elements the container vends.
    #[must_use]
    pub fn element_count(&self) -> usize {
        self.elements.len()
    }

    /// The retained element at `index`, or null when out of range.
    #[must_use]
    pub fn element_at(&self, index: usize) -> *mut Object {
        self.elements
            .get(index)
            .copied()
            .unwrap_or(core::ptr::null_mut())
    }

    /// Position of a vended element, or `None` if it is not one of ours.
    #[must_use]
    pub fn index_of(&self, element: *mut Object) -> Option<usize> {
        self.elements.iter().position(|e| *e == element)
    }

    /// Makes the UIKit elements say what `snapshot` says: the object of an element that is there still goes on, new ones are made, and
    /// the ones that are gone are released afterwards, so the container never holds dangling pointers. UIKit hears of it when there is
    /// something to look at again (`ios_logic::elements_changed`).
    pub fn update_snapshot(&mut self, snapshot: A11ySnapshot, container: *mut Object) {
        let goes_on = ios_logic::elements_that_go_on(&self.snapshot.elements, &snapshot.elements);
        let mut old = core::mem::take(&mut self.elements);
        let changed = ios_logic::elements_changed(&self.snapshot.elements, &snapshot.elements, &goes_on);

        self.elements = Vec::with_capacity(snapshot.elements.len());
        for (index, (element, before)) in snapshot.elements.iter().zip(&goes_on).enumerate() {
            let kept = before
                .and_then(|before| old.get_mut(before))
                .map_or(core::ptr::null_mut(), |obj| core::mem::replace(obj, core::ptr::null_mut()));
            let obj = unsafe {
                let obj = if kept.is_null() { make_element(container) } else { kept };
                if !obj.is_null() {
                    describe_element(obj, index, element, &snapshot.language);
                }
                obj
            };
            if obj.is_null() {
                // Keep vector indices aligned with the snapshot by pushing null on creation failure.
                log_error!(
                    LogCategory::General,
                    "[iOS a11y] could not create UIAccessibilityElement for snapshot index {}",
                    index
                );
            }
            self.elements.push(obj);
        }
        self.snapshot = snapshot;

        for obj in old {
            if !obj.is_null() {
                unsafe {
                    let _: () = msg_send![obj, release];
                }
            }
        }

        if changed {
            Self::post_layout_changed();
        }
    }

    /// Tell UIKit the element list changed. Without an element: VoiceOver stays where it is, or finds the nearest one itself.
    fn post_layout_changed() {
        unsafe {
            UIAccessibilityPostNotification(
                UIAccessibilityLayoutChangedNotification,
                core::ptr::null_mut(),
            );
        }
    }

    /// Returns whether VoiceOver is active (informational; elements are still built for Switch
    /// Control and Voice Control).
    #[must_use]
    pub fn voiceover_running(&self) -> bool {
        unsafe { UIAccessibilityIsVoiceOverRunning() }
    }
}

#[cfg(feature = "a11y")]
impl Default for IOSAccessibilityAdapter {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(feature = "a11y")]
impl Drop for IOSAccessibilityAdapter {
    fn drop(&mut self) {
        for obj in self.elements.drain(..) {
            if !obj.is_null() {
                unsafe {
                    let _: () = msg_send![obj, release];
                }
            }
        }
    }
}

// Element construction

/// Converts UTF-8 to an autoreleased `NSString*`, returning null if `s` contains interior NUL bytes.
#[cfg(feature = "a11y")]
unsafe fn ns_string(s: &str) -> *mut Object {
    let Ok(c) = CString::new(s) else {
        return core::ptr::null_mut();
    };
    msg_send![class!(NSString), stringWithUTF8String: c.as_ptr()]
}

/// Makes one retained `AzulA11yElement` that says nothing yet.
#[cfg(feature = "a11y")]
unsafe fn make_element(container: *mut Object) -> *mut Object {
    let Some(cls) = get_or_create_a11y_element_class() else {
        return core::ptr::null_mut();
    };
    let alloc: *mut Object = msg_send![cls, alloc];
    if alloc.is_null() {
        return core::ptr::null_mut();
    }
    msg_send![alloc, initWithAccessibilityContainer: container]
}

/// Writes what `element` is into `obj`, which may have been another state of it before: what it has no more is taken away.
#[cfg(feature = "a11y")]
unsafe fn describe_element(
    obj: *mut Object,
    index: usize,
    element: &azul_layout::managers::a11y_snapshot::A11yElement,
    language: &str,
) {
    use super::{CGPoint, CGRect, CGSize};

    // Snapshot index — the only state the element carries. Everything else is
    // pushed into UIKit's own properties so a VoiceOver read never re-enters
    // Rust (it happens on the main thread, mid-traversal).
    {
        let obj_ref: &mut Object = &mut *obj;
        obj_ref.set_ivar::<i64>(INDEX_IVAR, index as i64);
    }

    // `nil` takes a property away.
    let text = |s: Option<&str>| s.map_or(core::ptr::null_mut(), |s| ns_string(s));
    let _: () = msg_send![obj, setAccessibilityLabel: text(Some(element.label.as_str()))];
    let _: () = msg_send![obj, setAccessibilityValue: text(ios_logic::element_value(element).as_deref())];
    // The description, read after a pause (a tooltip's text, a title).
    let _: () = msg_send![obj, setAccessibilityHint: text(element.description.as_deref())];

    let _: () = msg_send![obj, setAccessibilityTraits: traits_for(element)];

    // The app's language: VoiceOver reads the label with that language's voice.
    let _: () = msg_send![obj, setAccessibilityLanguage: text(Some(language).filter(|l| !l.is_empty()))];

    // Use `accessibilityFrameInContainerSpace` (iOS 10+) since snapshot bounds are already in points.
    let frame = CGRect {
        origin: CGPoint {
            x: f64::from(element.bounds.origin.x),
            y: f64::from(element.bounds.origin.y),
        },
        size: CGSize {
            width: f64::from(element.bounds.size.width),
            height: f64::from(element.bounds.size.height),
        },
    };
    let _: () = msg_send![obj, setAccessibilityFrameInContainerSpace: frame];
}

/// Maps an Azul role and state to `UIAccessibilityTraits` (setting `Adjustable` only when
/// increment/decrement actions are supported).
#[cfg(feature = "a11y")]
fn traits_for(element: &azul_layout::managers::a11y_snapshot::A11yElement) -> u64 {
    unsafe {
        let mut traits = UIAccessibilityTraitNone;

        traits |= match element.role {
            AccessibilityRole::PushButton
            | AccessibilityRole::CheckButton
            | AccessibilityRole::Switch
            | AccessibilityRole::RadioButton
            | AccessibilityRole::SplitButton
            | AccessibilityRole::ButtonDropdown
            | AccessibilityRole::ButtonMenu => UIAccessibilityTraitButton,
            AccessibilityRole::Link => UIAccessibilityTraitLink,
            AccessibilityRole::Graphic | AccessibilityRole::Diagram => UIAccessibilityTraitImage,
            AccessibilityRole::StaticText => UIAccessibilityTraitStaticText,
            AccessibilityRole::Slider | AccessibilityRole::SpinButton | AccessibilityRole::Dial => {
                UIAccessibilityTraitAdjustable
            }
            _ => UIAccessibilityTraitNone,
        };

        // The engine's own capability is the authority for Adjustable: the
        // Increment/Decrement gestures must appear exactly when the engine will
        // act on them, not when the role happens to look slider-ish.
        if element.supports(&AccessibilityAction::Increment)
            || element.supports(&AccessibilityAction::Decrement)
        {
            traits |= UIAccessibilityTraitAdjustable;
        }
        if element.disabled {
            traits |= UIAccessibilityTraitNotEnabled;
        }
        if ios_logic::selected_trait(element) {
            traits |= UIAccessibilityTraitSelected;
        }

        // Gap: AccessibilityRole lacks Heading, so h1-h6 arrive as StaticText
        // (see a11y_snapshot::node_type_to_role; adding Heading is an FFI-visible change).
        let _ = UIAccessibilityTraitHeader;

        traits
    }
}

// AzulA11yElement class

#[cfg(feature = "a11y")]
fn get_or_create_a11y_element_class() -> Option<&'static Class> {
    use std::sync::Once;
    static ONCE: Once = Once::new();
    static mut CLS: *const Class = core::ptr::null();
    ONCE.call_once(|| unsafe {
        // `None` is a refused name even after `declare_class` tried the free ones: no element
        // objects then (the screen reader sees an empty container), not a panic.
        let Some(mut decl) = super::declare_class("AzulA11yElement", class!(UIAccessibilityElement))
        else {
            return;
        };
        decl.add_ivar::<i64>(INDEX_IVAR);

        decl.add_method(
            sel!(accessibilityActivate),
            a11y_activate as extern "C" fn(&Object, Sel) -> bool,
        );
        decl.add_method(
            sel!(accessibilityIncrement),
            a11y_increment as extern "C" fn(&Object, Sel),
        );
        decl.add_method(
            sel!(accessibilityDecrement),
            a11y_decrement as extern "C" fn(&Object, Sel),
        );
        decl.add_method(
            sel!(accessibilityScroll:),
            a11y_scroll as extern "C" fn(&Object, Sel, i64) -> bool,
        );
        decl.add_method(
            sel!(accessibilityElementDidBecomeFocused),
            a11y_did_become_focused as extern "C" fn(&Object, Sel),
        );
        decl.add_method(
            sel!(accessibilityElementDidLoseFocus),
            a11y_did_lose_focus as extern "C" fn(&Object, Sel),
        );

        decl.add_method(
            sel!(accessibilityPerformEscape),
            a11y_escape as extern "C" fn(&Object, Sel) -> bool,
        );

        CLS = decl.register();
    });
    // SAFETY: a registered class is never freed; null when it could not be declared.
    unsafe { CLS.as_ref() }
}

/// Snapshot index stored on an element.
#[cfg(feature = "a11y")]
fn element_index(this: &Object) -> usize {
    let raw: i64 = unsafe { *this.get_ivar::<i64>(INDEX_IVAR) };
    usize::try_from(raw).unwrap_or(usize::MAX)
}

/// Queues `action` for `this`'s element and returns whether it was accepted (UIKit plays an error
/// sound on `NO`).
#[cfg(feature = "a11y")]
fn queue_from_element(this: &Object, action: AccessibilityAction) -> bool {
    let index = element_index(this);
    let Some(window) = (unsafe { super::azul_ios_window() }) else {
        return false;
    };
    window
        .accessibility_adapter
        .queue_action_for(index, &action)
}

#[cfg(feature = "a11y")]
extern "C" fn a11y_activate(this: &Object, _cmd: Sel) -> bool {
    queue_from_element(this, AccessibilityAction::Default)
}

#[cfg(feature = "a11y")]
extern "C" fn a11y_increment(this: &Object, _cmd: Sel) {
    let _ = queue_from_element(this, AccessibilityAction::Increment);
}

#[cfg(feature = "a11y")]
extern "C" fn a11y_decrement(this: &Object, _cmd: Sel) {
    let _ = queue_from_element(this, AccessibilityAction::Decrement);
}

#[cfg(feature = "a11y")]
extern "C" fn a11y_scroll(this: &Object, _cmd: Sel, direction: i64) -> bool {
    // UIKit scroll direction names where content moves (matching viewport ScrollUp/Down/Left/Right).
    let action = match direction {
        scroll_direction::UP => AccessibilityAction::ScrollUp,
        scroll_direction::DOWN => AccessibilityAction::ScrollDown,
        scroll_direction::LEFT => AccessibilityAction::ScrollLeft,
        scroll_direction::RIGHT => AccessibilityAction::ScrollRight,
        // Next/Previous (page navigation) has no engine equivalent; answering
        // NO lets UIKit fall back to its own paging instead of pretending.
        _ => return false,
    };
    queue_from_element(this, action)
}

/// The escape gesture, on an element or on the view: Back. YES, because what it does is known a tick later.
#[cfg(feature = "a11y")]
extern "C" fn a11y_escape(_this: &Object, _cmd: Sel) -> bool {
    let Some(window) = (unsafe { super::azul_ios_window() }) else {
        return false;
    };
    window.accessibility_adapter.escape.set(true);
    true
}

#[cfg(feature = "a11y")]
extern "C" fn a11y_did_become_focused(this: &Object, _cmd: Sel) {
    let _ = queue_from_element(this, AccessibilityAction::Focus);
}

#[cfg(feature = "a11y")]
extern "C" fn a11y_did_lose_focus(this: &Object, _cmd: Sel) {
    let _ = queue_from_element(this, AccessibilityAction::Blur);
}

// UIAccessibilityContainer methods installed on AzulView (informal protocol; do not call add_protocol).

/// A container is not itself an element; returning `YES` here would collapse
/// the entire UI into one unreadable blob.
#[cfg(feature = "a11y")]
pub extern "C" fn view_is_accessibility_element(_this: &Object, _cmd: Sel) -> bool {
    false
}

#[cfg(feature = "a11y")]
pub extern "C" fn view_accessibility_element_count(_this: &Object, _cmd: Sel) -> i64 {
    unsafe { super::azul_ios_window() }
        .map_or(0, |w| w.accessibility_adapter.element_count() as i64)
}

#[cfg(feature = "a11y")]
pub extern "C" fn view_accessibility_element_at_index(
    _this: &Object,
    _cmd: Sel,
    index: i64,
) -> *mut Object {
    let Ok(index) = usize::try_from(index) else {
        return core::ptr::null_mut();
    };
    unsafe { super::azul_ios_window() }.map_or(core::ptr::null_mut(), |w| {
        w.accessibility_adapter.element_at(index)
    })
}

#[cfg(feature = "a11y")]
pub extern "C" fn view_index_of_accessibility_element(
    _this: &Object,
    _cmd: Sel,
    element: *mut Object,
) -> i64 {
    unsafe { super::azul_ios_window() }
        .and_then(|w| w.accessibility_adapter.index_of(element))
        .map_or(NS_NOT_FOUND, |i| i as i64)
}

/// Register the four container methods and the escape gesture on the `AzulView` class being declared.
///
/// Called from `get_or_create_view_class` while the class is still mutable.
#[cfg(feature = "a11y")]
pub fn install_container_methods(decl: &mut ClassDecl) {
    unsafe {
        decl.add_method(
            sel!(isAccessibilityElement),
            view_is_accessibility_element as extern "C" fn(&Object, Sel) -> bool,
        );
        decl.add_method(
            sel!(accessibilityElementCount),
            view_accessibility_element_count as extern "C" fn(&Object, Sel) -> i64,
        );
        decl.add_method(
            sel!(accessibilityElementAtIndex:),
            view_accessibility_element_at_index as extern "C" fn(&Object, Sel, i64) -> *mut Object,
        );
        decl.add_method(
            sel!(indexOfAccessibilityElement:),
            view_index_of_accessibility_element as extern "C" fn(&Object, Sel, *mut Object) -> i64,
        );
        decl.add_method(
            sel!(accessibilityPerformEscape),
            a11y_escape as extern "C" fn(&Object, Sel) -> bool,
        );
    }
}

// Stub when the `a11y` feature is disabled (no-op matching linux/x11/accessibility.rs).

#[cfg(not(feature = "a11y"))]
#[derive(Debug, Default, Clone, Copy)]
pub struct IOSAccessibilityAdapter;

#[cfg(not(feature = "a11y"))]
impl IOSAccessibilityAdapter {
    #[must_use]
    pub const fn new() -> Self {
        Self
    }
    #[must_use]
    pub const fn element_count(&self) -> usize {
        0
    }
}
