//! Source-text invariants of what the shells ask the window to rebuild (E76, 2026-11-28).
//!
//! `request_regeneration(RelayoutReason::RefreshDom)` runs the APP's whole `layout()` and a whole solve. The QA's cold-start
//! lab printed one of those a few milliseconds after the first picture of every start of AzWidgets, with the same picture:
//! 0.3 to 0.9 s of the engine's time on the emulator. A shell asks for a rebuild only for a reason: a callback answered
//! `Update::RefreshDom`, or state the DOM was built from changed (the language, the mode, a size that crosses a breakpoint).
//! A system event that merely says "wake up", "start polling" or "look again" is not one. The shells a test binary on one
//! host cannot run (X11 and Wayland need a display, iOS needs UIKit) are pinned here in their source, function by function;
//! the shared event pass is pinned by the behaviour tests of the headless shell
//! (`headless/tests/a_start_lays_the_page_out_once_and_no_unasked_event_lays_it_out_again.rs`).

const X11_MOD_RS: &str = include_str!("linux/x11/mod.rs");
const WAYLAND_MOD_RS: &str = include_str!("linux/wayland/mod.rs");
const ANDROID_MOD_RS: &str = include_str!("android/mod.rs");

/// The body of the first fn declared by `decl`, from its opening brace to the matching closing one.
fn body<'a>(source: &'a str, decl: &str) -> &'a str {
    let start = source
        .find(decl)
        .unwrap_or_else(|| panic!("`{decl}` not found - was it renamed?"));
    let open = start + source[start..].find('{').expect("a fn body");
    let mut depth = 0_usize;
    for (i, c) in source[open..].char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return &source[open..=open + i];
                }
            }
            _ => {}
        }
    }
    &source[open..]
}

/// The code of `source` without its line comments: what a ban on a call has to look at, or a comment that explains the ban
/// would trip it.
fn code_of(source: &str) -> String {
    source
        .lines()
        .map(|line| line.split("//").next().unwrap_or(""))
        .collect::<Vec<_>>()
        .join("\n")
}

/// A first thread of the window (a map's tile fetch, a camera's capture, started by the AfterMount of the page's widgets)
/// is polled from the next turn of the loop on, which polls on a 16 ms tick while `layout_window.threads` is not empty.
/// The X11 and Wayland shells used to mark the DOM for regeneration "to start checking": a whole `layout()` and solve for the
/// first thread of every start that has one, right after the first picture.
///
/// Mutation: the request back in `start_thread_poll_timer` or `add_threads` of either shell.
#[test]
fn the_linux_shells_start_polling_threads_without_rebuilding_the_dom() {
    for (shell, source) in [("X11", X11_MOD_RS), ("Wayland", WAYLAND_MOD_RS)] {
        for decl in ["fn start_thread_poll_timer", "fn add_threads"] {
            let code = code_of(body(source, decl));
            assert!(
                !code.contains("request_regeneration"),
                "{shell}: `{decl}` asks for a new DOM: the first thread of an app's life lays the page out a second time"
            );
        }
    }
}

/// The loops that make that true: while a thread exists the poll wakes every 16 ms and the writebacks are drained on every
/// wake. Without them the pinned silence above would leave a thread's result unseen until some other event.
#[test]
fn the_linux_loops_poll_on_a_tick_while_a_thread_exists() {
    for (shell, source) in [("X11", X11_MOD_RS), ("Wayland", WAYLAND_MOD_RS)] {
        assert!(
            source.contains("!lw.threads.is_empty()"),
            "{shell}: the loop no longer asks whether a thread exists - `start_thread_poll_timer` may not be silent then"
        );
        assert!(
            source.contains("{ 16 }") || source.contains("else if has_threads"),
            "{shell}: the loop no longer polls on a tick while a thread exists"
        );
    }
}

/// The text of `source` from the first `from` up to the first `until` after it.
fn between<'a>(source: &'a str, from: &str, until: &str) -> &'a str {
    let start = source
        .find(from)
        .unwrap_or_else(|| panic!("`{from}` not found - was it renamed?"));
    let end = start
        + source[start..]
            .find(until)
            .unwrap_or_else(|| panic!("`{until}` not found after `{from}` - was it renamed?"));
    &source[start..end]
}

/// A step of an IME composition, and a deletion around the caret, are edits of ONE text field: the composed glyphs are shaped
/// into the editing node and its display list follows (`apply_preedit_to_text_cache`, as every desktop shell does), the pass
/// is classified (`process_window_events`) and followed at the weight it has (`follow_ui_result`). They used to ask the window
/// for `RefreshDom`: the app's whole `layout()` and a whole solve for every keystroke of the phone's soft keyboard (E77: 0.1 to
/// 0.6 s of the emulator's time on a page of 2,700 nodes; AzWriter, AzNotes, AzMail compose).
///
/// Mutation: `request_regeneration` back in one of the three arms.
#[test]
fn the_android_ime_arms_edit_the_field_and_never_rebuild_the_dom() {
    let arms = code_of(between(
        ANDROID_MOD_RS,
        "UiEvent::SetComposing {",
        "UiEvent::SelectionAction(action) =>",
    ));
    assert!(
        !arms.contains("request_regeneration"),
        "a composing step or a deletion asks for a new DOM: the whole `layout()` runs per keystroke"
    );
    assert!(
        arms.matches("apply_preedit_to_text_cache").count() >= 2,
        "SetComposing and FinishComposing shape the preedit into the editing node, as the desktop shells do"
    );
    assert!(
        arms.matches("follow_ui_result").count() >= 3,
        "each of the three arms follows its pass at the weight it has"
    );
}

/// The pen's state is written BEFORE the pass that dispatches the sample's callbacks (written after it, a callback reading
/// pressure or tilt got the PREVIOUS sample's: iOS's note says the same), and a sample asks for a repaint: the stroke under
/// the pen. It asked for `RefreshDom` per sample: the app's whole `layout()` for each of the 60 to 240 samples a second
/// (E77: AzPaint).
///
/// Mutation: `request_regeneration` back in the pen loop.
#[test]
fn the_android_pen_samples_ask_for_a_repaint_and_not_for_a_new_dom() {
    let pen = code_of(between(
        ANDROID_MOD_RS,
        "for sample in pen_updates {",
        "// Apply collected key updates.",
    ));
    assert!(
        !pen.contains("request_regeneration"),
        "a pen sample asks for a new DOM: the whole `layout()` runs per sample"
    );
    assert!(pen.contains("needs_rerender"), "a pen sample is a repaint");
}

/// A screen reader's action runs its callbacks (which answer `RefreshDom` themselves when the app must rebuild), marks the
/// display list and the accessibility tree dirty (`dispatch_accessibility_actions`), and the screen is repainted. The shell
/// asked for `RefreshDom` after every action, whatever it did: TalkBack's focus moves and scrolls re-ran the app's `layout()`.
///
/// Mutation: the unconditional request back in `process_accessibility_actions`.
#[test]
fn the_android_accessibility_actions_repaint_and_do_not_rebuild_the_dom_unasked() {
    let actions = code_of(body(ANDROID_MOD_RS, "pub fn process_accessibility_actions"));
    assert!(
        !actions.contains("request_regeneration"),
        "an accessibility action asks for a new DOM whatever it did"
    );
    assert!(actions.contains("needs_rerender"), "the action's change is shown: a repaint");

    // The loop follows the actions with an event pass at the weight it has: a focus the action moved is restyled by it.
    let site = code_of(between(
        ANDROID_MOD_RS,
        "if window.process_accessibility_actions()",
        "drain_pending_theme(&mut window);",
    ));
    assert!(
        site.contains("process_window_events") && site.contains("follow_ui_result"),
        "the actions are followed by an event pass and its result at its weight"
    );
    assert!(!site.contains("request_regeneration"), "the loop asks for no new DOM either");
}
