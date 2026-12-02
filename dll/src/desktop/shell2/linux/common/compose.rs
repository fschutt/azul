//! XKB compose-sequence handling (dead keys and Compose key) shared by the X11 and Wayland backends.
//!
//! Wraps `xkb_compose_state` with explicit swallow/commit/cancel rules and stores libxkbcommon
//! entry points as raw function pointers (`ComposeFns`) so tests can drive the policy without a
//! display server or Compose file.

use std::{
    any::Any,
    ffi::{c_char, CString},
    rc::Rc,
};

use super::super::{super::common::debug_server::LogCategory, x11::defines::xkb_context};
use crate::{log_debug, log_warn};

/// Opaque `struct xkb_compose_table`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct xkb_compose_table {
    _private: [u8; 0],
}

/// Opaque `struct xkb_compose_state`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct xkb_compose_state {
    _private: [u8; 0],
}

/// `XKB_COMPOSE_COMPILE_NO_FLAGS` (only compile flag defined by libxkbcommon).
pub const XKB_COMPOSE_COMPILE_NO_FLAGS: u32 = 0;
/// `XKB_COMPOSE_STATE_NO_FLAGS` (only state flag defined by libxkbcommon).
pub const XKB_COMPOSE_STATE_NO_FLAGS: u32 = 0;

/// `enum xkb_compose_feed_result`.
const FEED_IGNORED: i32 = 0;
const FEED_ACCEPTED: i32 = 1;

/// `enum xkb_compose_status`.
const STATUS_NOTHING: i32 = 0;
const STATUS_COMPOSING: i32 = 1;
const STATUS_COMPOSED: i32 = 2;
const STATUS_CANCELLED: i32 = 3;

/// Stack buffer for a composed string. Real sequences produce one character;
/// the heap retry below exists because the libxkbcommon contract allows more,
/// not because a Compose file is expected to.
const COMPOSED_STACK_BYTES: usize = 64;

/// Raw `libxkbcommon` compose entry points; the sequencer owns its `xkb_context` because a
/// compose table belongs to the locale while Wayland keymap contexts are rebuilt on layout changes.
#[derive(Clone, Copy)]
pub struct ComposeFns {
    pub context_new: unsafe extern "C" fn(u32) -> *mut xkb_context,
    pub context_unref: unsafe extern "C" fn(*mut xkb_context),
    pub table_new_from_locale:
        unsafe extern "C" fn(*mut xkb_context, *const c_char, u32) -> *mut xkb_compose_table,
    pub table_unref: unsafe extern "C" fn(*mut xkb_compose_table),
    pub state_new: unsafe extern "C" fn(*mut xkb_compose_table, u32) -> *mut xkb_compose_state,
    pub state_unref: unsafe extern "C" fn(*mut xkb_compose_state),
    pub state_feed: unsafe extern "C" fn(*mut xkb_compose_state, u32) -> i32,
    pub state_reset: unsafe extern "C" fn(*mut xkb_compose_state),
    pub state_get_status: unsafe extern "C" fn(*mut xkb_compose_state) -> i32,
    pub state_get_utf8: unsafe extern "C" fn(*mut xkb_compose_state, *mut c_char, usize) -> i32,
}

/// What the key handler must do with the keysym it just fed in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ComposeAction {
    /// Not part of any sequence: translate the key the normal way.
    Pass,
    /// Mid-sequence; swallow the key and emit no text yet.
    Composing,
    /// Sequence resolved; commit this text instead of the raw keysym's character.
    Commit(String),
    /// Sequence aborted on an invalid continuation; discard buffered keys with no text output.
    Cancelled,
}

/// Drives one `xkb_compose_state`.
///
/// One per window, like the `xkb_state` next to it: a half-typed sequence
/// belongs to the window that is typing it.
pub struct ComposeSequencer {
    fns: ComposeFns,
    context: *mut xkb_context,
    table: *mut xkb_compose_table,
    state: *mut xkb_compose_state,
    /// Keeps the `dlopen`-loaded `libxkbcommon` alive across `Drop` so `xkb_compose_state_unref`
    /// never runs after the window drops its own handle (`None` in [`Self::from_parts`]).
    library: Option<Rc<dyn Any>>,
}

impl ComposeSequencer {
    /// Compiles the Compose table for `locale` (matching `setlocale(LC_CTYPE, "")` precedence) and
    /// opens a `xkb_compose_state`.
    ///
    /// Returns `None` if `locale` has no Compose table, `libxkbcommon` lacks compose symbols, or
    /// compilation fails (leaving callers on direct keysym translation).
    pub fn new(fns: ComposeFns, library: Rc<dyn Any>, locale: &str) -> Option<Self> {
        let context = unsafe { (fns.context_new)(0) };
        if context.is_null() {
            return None;
        }
        let Ok(c_locale) = CString::new(locale) else {
            unsafe { (fns.context_unref)(context) };
            return None;
        };
        let table = unsafe {
            (fns.table_new_from_locale)(context, c_locale.as_ptr(), XKB_COMPOSE_COMPILE_NO_FLAGS)
        };
        if table.is_null() {
            log_warn!(
                LogCategory::Platform,
                "[xkb] no compose table for locale '{}' — dead keys will type their raw accent \
                 instead of composing",
                locale
            );
            unsafe { (fns.context_unref)(context) };
            return None;
        }
        let state = unsafe { (fns.state_new)(table, XKB_COMPOSE_STATE_NO_FLAGS) };
        if state.is_null() {
            unsafe {
                (fns.table_unref)(table);
                (fns.context_unref)(context);
            }
            return None;
        }
        log_debug!(
            LogCategory::Platform,
            "[xkb] compose table loaded for locale '{}'",
            locale
        );
        Some(Self {
            fns,
            context,
            table,
            state,
            library: Some(library),
        })
    }

    /// Wraps an existing compose table and state without owning an `xkb_context` or library (for tests).
    pub fn from_parts(
        fns: ComposeFns,
        table: *mut xkb_compose_table,
        state: *mut xkb_compose_state,
    ) -> Self {
        Self {
            fns,
            context: std::ptr::null_mut(),
            table,
            state,
            library: None,
        }
    }

    /// Feeds a pressed keysym into the compose state and returns the resulting action (do not call on key release).
    pub fn feed(&mut self, keysym: u32) -> ComposeAction {
        if self.state.is_null() {
            return ComposeAction::Pass;
        }
        // Modifiers and keysyms outside the table return ignored so Shift+dead_key does not cancel.
        if unsafe { (self.fns.state_feed)(self.state, keysym) } != FEED_ACCEPTED {
            return ComposeAction::Pass;
        }
        match unsafe { (self.fns.state_get_status)(self.state) } {
            STATUS_COMPOSING => ComposeAction::Composing,
            STATUS_COMPOSED => {
                let text = self.composed_text();
                // Explicitly reset because libxkbcommon stays in `STATUS_COMPOSED` until reset.
                unsafe { (self.fns.state_reset)(self.state) };
                if text.is_empty() {
                    ComposeAction::Cancelled
                } else {
                    ComposeAction::Commit(text)
                }
            }
            STATUS_CANCELLED => {
                unsafe { (self.fns.state_reset)(self.state) };
                ComposeAction::Cancelled
            }
            // STATUS_NOTHING and anything a future libxkbcommon adds.
            _ => ComposeAction::Pass,
        }
    }

    /// Resets any in-progress compose sequence (call on focus loss or IME reset).
    pub fn reset(&mut self) {
        if !self.state.is_null() {
            unsafe { (self.fns.state_reset)(self.state) };
        }
    }

    /// Reads the composed UTF-8 string, retrying with a heap buffer if it exceeds `COMPOSED_STACK_BYTES`
    /// (since `xkb_compose_state_get_utf8` returns the full required byte length even when truncated).
    fn composed_text(&self) -> String {
        let mut stack = [0 as c_char; COMPOSED_STACK_BYTES];
        let needed =
            unsafe { (self.fns.state_get_utf8)(self.state, stack.as_mut_ptr(), stack.len()) };
        if needed <= 0 {
            return String::new();
        }
        let needed = needed as usize;
        if needed < stack.len() {
            return decode(&stack[..needed]);
        }
        // +1 for the NUL libxkbcommon always writes.
        let mut heap = vec![0 as c_char; needed + 1];
        let written =
            unsafe { (self.fns.state_get_utf8)(self.state, heap.as_mut_ptr(), heap.len()) };
        if written <= 0 {
            return String::new();
        }
        let written = (written as usize).min(heap.len() - 1);
        decode(&heap[..written])
    }
}

impl Drop for ComposeSequencer {
    fn drop(&mut self) {
        unsafe {
            if !self.state.is_null() {
                (self.fns.state_unref)(self.state);
            }
            if !self.table.is_null() {
                (self.fns.table_unref)(self.table);
            }
            if !self.context.is_null() {
                (self.fns.context_unref)(self.context);
            }
        }
    }
}

fn decode(bytes: &[c_char]) -> String {
    let raw: Vec<u8> = bytes.iter().map(|b| *b as u8).collect();
    String::from_utf8_lossy(&raw).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Mock Compose table backing the unit tests via [`ComposeFns`].
    struct FakeTable {
        fed: Vec<u32>,
        resets: usize,
        /// Set by a test to make `get_utf8` return something longer than the
        /// stack buffer.
        long_result: bool,
    }

    const DEAD_ACUTE: u32 = 0xfe51;
    const MULTI_KEY: u32 = 0xff20;
    const KEY_A: u32 = 0x61;
    const KEY_C: u32 = 0x63;
    const KEY_E: u32 = 0x65;
    const KEY_O: u32 = 0x6f;
    const KEY_Q: u32 = 0x71;
    const KEY_LSHIFT: u32 = 0xffe1;

    /// The sequences the fake table knows.
    const SEQUENCES: [(&[u32], &str); 2] = [
        (&[DEAD_ACUTE, KEY_E], "é"),
        (&[MULTI_KEY, KEY_O, KEY_C], "©"),
    ];

    impl FakeTable {
        fn new() -> Box<Self> {
            Box::new(Self {
                fed: Vec::new(),
                resets: 0,
                long_result: false,
            })
        }

        /// Does the fed prefix still lead somewhere?
        fn status(&self) -> i32 {
            if self.fed.is_empty() {
                return STATUS_NOTHING;
            }
            if SEQUENCES.iter().any(|(seq, _)| *seq == self.fed.as_slice()) {
                return STATUS_COMPOSED;
            }
            if SEQUENCES
                .iter()
                .any(|(seq, _)| seq.starts_with(self.fed.as_slice()))
            {
                return STATUS_COMPOSING;
            }
            STATUS_CANCELLED
        }

        fn result(&self) -> String {
            if self.long_result {
                return "é".repeat(COMPOSED_STACK_BYTES);
            }
            SEQUENCES
                .iter()
                .find(|(seq, _)| *seq == self.fed.as_slice())
                .map(|(_, out)| (*out).to_string())
                .unwrap_or_default()
        }
    }

    unsafe extern "C" fn fake_feed(state: *mut xkb_compose_state, keysym: u32) -> i32 {
        let t = &mut *(state as *mut FakeTable);
        // Ignore modifiers (e.g., Shift) just like libxkbcommon.
        if keysym == KEY_LSHIFT {
            return FEED_IGNORED;
        }
        // Ignore keysyms that neither start nor continue a sequence.
        if t.fed.is_empty() && !SEQUENCES.iter().any(|(seq, _)| seq[0] == keysym) {
            return FEED_IGNORED;
        }
        t.fed.push(keysym);
        FEED_ACCEPTED
    }

    unsafe extern "C" fn fake_status(state: *mut xkb_compose_state) -> i32 {
        (*(state as *mut FakeTable)).status()
    }

    unsafe extern "C" fn fake_reset(state: *mut xkb_compose_state) {
        let t = &mut *(state as *mut FakeTable);
        t.fed.clear();
        t.resets += 1;
    }

    unsafe extern "C" fn fake_get_utf8(
        state: *mut xkb_compose_state,
        buf: *mut c_char,
        size: usize,
    ) -> i32 {
        let t = &*(state as *mut FakeTable);
        let out = t.result();
        let bytes = out.as_bytes();
        // Match libxkbcommon's contract: return required length, write what fits, NUL-terminate.
        if size > 0 {
            let copy = bytes.len().min(size - 1);
            for (i, b) in bytes[..copy].iter().enumerate() {
                *buf.add(i) = *b as c_char;
            }
            *buf.add(copy) = 0;
        }
        bytes.len() as i32
    }

    // Per-thread counters prevent parallel tests from racing or poisoning shared mutex state on panic.
    thread_local! {
        static UNREFS: std::cell::Cell<(usize, usize)> =
            const { std::cell::Cell::new((0, 0)) };
    }

    unsafe extern "C" fn fake_state_unref(_s: *mut xkb_compose_state) {
        UNREFS.with(|u| {
            let (s, t) = u.get();
            u.set((s + 1, t));
        });
    }
    unsafe extern "C" fn fake_table_unref(_t: *mut xkb_compose_table) {
        UNREFS.with(|u| {
            let (s, t) = u.get();
            u.set((s, t + 1));
        });
    }
    unsafe extern "C" fn unused_table_new(
        _c: *mut xkb_context,
        _l: *const c_char,
        _f: u32,
    ) -> *mut xkb_compose_table {
        std::ptr::null_mut()
    }
    unsafe extern "C" fn unused_state_new(
        _t: *mut xkb_compose_table,
        _f: u32,
    ) -> *mut xkb_compose_state {
        std::ptr::null_mut()
    }
    unsafe extern "C" fn unused_context_new(_f: u32) -> *mut xkb_context {
        std::ptr::null_mut()
    }
    unsafe extern "C" fn unused_context_unref(_c: *mut xkb_context) {}

    fn fns() -> ComposeFns {
        ComposeFns {
            context_new: unused_context_new,
            context_unref: unused_context_unref,
            table_new_from_locale: unused_table_new,
            table_unref: fake_table_unref,
            state_new: unused_state_new,
            state_unref: fake_state_unref,
            state_feed: fake_feed,
            state_reset: fake_reset,
            state_get_status: fake_status,
            state_get_utf8: fake_get_utf8,
        }
    }

    /// Creates a test sequencer alongside its boxed mock state (caller must keep the box alive).
    fn sequencer() -> (ComposeSequencer, Box<FakeTable>) {
        let mut table = FakeTable::new();
        let ptr = (&mut *table) as *mut FakeTable as *mut xkb_compose_state;
        (
            ComposeSequencer::from_parts(fns(), std::ptr::null_mut(), ptr),
            table,
        )
    }

    /// Verifies a dead key enters `Composing` without emitting text and the follow-up key commits the composed string.
    #[test]
    fn a_dead_key_arms_the_sequence_and_the_next_key_commits_the_accent() {
        let (mut compose, _backing) = sequencer();

        assert_eq!(
            compose.feed(DEAD_ACUTE),
            ComposeAction::Composing,
            "the dead key must be swallowed, not typed"
        );
        assert_eq!(
            compose.feed(KEY_E),
            ComposeAction::Commit("é".to_string()),
            "the sequence must commit the composed character, not the raw 'e'"
        );
    }

    /// A three-key Compose sequence: both middle keys swallowed, one commit.
    #[test]
    fn a_multi_key_sequence_swallows_every_key_before_the_last() {
        let (mut compose, _backing) = sequencer();

        assert_eq!(compose.feed(MULTI_KEY), ComposeAction::Composing);
        assert_eq!(compose.feed(KEY_O), ComposeAction::Composing);
        assert_eq!(compose.feed(KEY_C), ComposeAction::Commit("©".to_string()));
    }

    /// Ordinary typing must not go anywhere near the compose machinery.
    #[test]
    fn a_key_that_starts_no_sequence_passes_through() {
        let (mut compose, _backing) = sequencer();
        assert_eq!(compose.feed(KEY_A), ComposeAction::Pass);
        assert_eq!(compose.feed(KEY_LSHIFT), ComposeAction::Pass);
    }

    /// Verifies committing a sequence resets state so subsequent keys pass through normally.
    #[test]
    fn a_commit_resets_the_sequence() {
        let (mut compose, _backing) = sequencer();
        compose.feed(DEAD_ACUTE);
        assert!(matches!(compose.feed(KEY_E), ComposeAction::Commit(_)));

        assert_eq!(
            compose.feed(KEY_A),
            ComposeAction::Pass,
            "the state stayed COMPOSED and swallowed the next key"
        );
    }

    /// Verifies an undefined continuation cancels the sequence with no output and resets state.
    #[test]
    fn an_undefined_continuation_cancels_and_clears() {
        let (mut compose, _backing) = sequencer();
        compose.feed(DEAD_ACUTE);

        assert_eq!(compose.feed(KEY_Q), ComposeAction::Cancelled);
        assert_eq!(
            compose.feed(KEY_A),
            ComposeAction::Pass,
            "a cancelled sequence must not poison the next keystroke"
        );
    }

    /// Focus loss abandons a half-typed sequence.
    #[test]
    fn reset_abandons_a_half_typed_sequence() {
        let (mut compose, _backing) = sequencer();
        compose.feed(DEAD_ACUTE);
        compose.reset();

        assert_eq!(
            compose.feed(KEY_A),
            ComposeAction::Pass,
            "the sequence survived a reset into the next focus"
        );
    }

    /// Verifies composed strings exceeding `COMPOSED_STACK_BYTES` fall back to heap allocation without UTF-8 truncation.
    #[test]
    fn a_composed_string_longer_than_the_stack_buffer_survives() {
        let (mut compose, mut backing) = sequencer();
        backing.long_result = true;

        compose.feed(DEAD_ACUTE);
        let expected = "é".repeat(COMPOSED_STACK_BYTES);
        assert_eq!(compose.feed(KEY_E), ComposeAction::Commit(expected));
    }

    /// Both libxkbcommon objects are released, not just the state.
    #[test]
    fn dropping_the_sequencer_releases_the_state_and_the_table() {
        UNREFS.with(|u| u.set((0, 0)));
        {
            let mut backing = FakeTable::new();
            let ptr = (&mut *backing) as *mut FakeTable as *mut xkb_compose_state;
            let _compose = ComposeSequencer::from_parts(fns(), 1 as *mut xkb_compose_table, ptr);
        }
        assert_eq!(UNREFS.with(std::cell::Cell::get), (1, 1));
    }

    // Per-thread for the same reason as UNREFS above.
    thread_local! {
        static ORDER: std::cell::RefCell<Vec<&'static str>> =
            const { std::cell::RefCell::new(Vec::new()) };
    }

    unsafe extern "C" fn ordered_state_unref(_s: *mut xkb_compose_state) {
        ORDER.with(|o| o.borrow_mut().push("state_unref"));
    }
    unsafe extern "C" fn ordered_table_unref(_t: *mut xkb_compose_table) {
        ORDER.with(|o| o.borrow_mut().push("table_unref"));
    }

    /// Stands in for the dlopen'd libxkbcommon: dropping the last reference
    /// is the dlclose that unmaps the code the unref pointers jump into.
    struct FakeLibrary;
    impl Drop for FakeLibrary {
        fn drop(&mut self) {
            ORDER.with(|o| o.borrow_mut().push("dlclose"));
        }
    }

    /// Verifies `ComposeSequencer` keeps the dynamic library alive until after its `state_unref`/`table_unref` run on drop.
    #[test]
    fn the_library_outlives_the_unrefs_that_call_into_it() {
        ORDER.with(|o| o.borrow_mut().clear());
        let mut backing = FakeTable::new();
        let ptr = (&mut *backing) as *mut FakeTable as *mut xkb_compose_state;
        let window_ref: Rc<dyn Any> = Rc::new(FakeLibrary);
        let mut compose = ComposeSequencer::from_parts(
            ComposeFns {
                state_unref: ordered_state_unref,
                table_unref: ordered_table_unref,
                ..fns()
            },
            1 as *mut xkb_compose_table,
            ptr,
        );
        compose.library = Some(Rc::clone(&window_ref));
        // The window's field goes first, as in WaylandWindow / X11Window.
        drop(window_ref);
        assert!(
            ORDER.with(|o| o.borrow().is_empty()),
            "the library unloaded while the sequencer lived"
        );
        drop(compose);
        assert_eq!(
            ORDER.with(|o| o.borrow().clone()),
            ["state_unref", "table_unref", "dlclose"]
        );
    }
}
