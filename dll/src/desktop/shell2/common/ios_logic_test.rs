use azul_core::events::ProcessEventResult;
use azul_css::{
    props::basic::pixel::{OptionPixelValue, PixelValue},
    system::SafeAreaInsets,
};

use super::*;

fn px(v: f32) -> OptionPixelValue {
    OptionPixelValue::Some(PixelValue::px(v))
}

/// Reproduces prior `layout_subviews` behavior that cleared `keyboard` on every pass.
fn the_shell_before_the_fix(top: f64, left: f64, bottom: f64, right: f64) -> SafeAreaInsets {
    SafeAreaInsets {
        top: edge_inset(top),
        bottom: edge_inset(bottom),
        left: edge_inset(left),
        right: edge_inset(right),
        keyboard: OptionPixelValue::None,
    }
}

/// The keyboard's inset is written by the keyboard notification and read by the app; a layout pass
/// (UIKit runs one at every `setNeedsLayout`, and the keyboard coming up causes several) must not
/// erase it.
#[test]
fn a_layout_pass_keeps_the_keyboard_inset_the_keyboard_notification_wrote() {
    let with_keyboard = SafeAreaInsets {
        keyboard: px(291.0),
        ..SafeAreaInsets::default()
    };

    let old = the_shell_before_the_fix(59.0, 0.0, 34.0, 0.0);
    assert_eq!(
        old.keyboard,
        OptionPixelValue::None,
        "the old pass wiped the keyboard inset (this is the bug)"
    );

    let new = safe_area_after_layout(&with_keyboard, 59.0, 0.0, 34.0, 0.0);
    assert_eq!(new.keyboard, px(291.0), "the keyboard's inset survives the pass");
    assert_eq!(new.top, px(59.0), "the notch / Dynamic Island");
    assert_eq!(new.bottom, px(34.0), "the home indicator");
    assert_eq!(new.left, OptionPixelValue::None);
    assert_eq!(new.right, OptionPixelValue::None);
}

/// Landscape-left and landscape-right have the same bounds and opposite insets (the notch side),
/// so "the size did not change" cannot decide whether the layout is stale: the insets themselves
/// are compared.
#[test]
fn turning_a_phone_from_one_landscape_to_the_other_changes_the_insets_and_nothing_else() {
    let none = SafeAreaInsets::default();
    let left_notch = safe_area_after_layout(&none, 0.0, 59.0, 21.0, 0.0);
    let right_notch = safe_area_after_layout(&left_notch, 0.0, 0.0, 21.0, 59.0);
    assert_ne!(
        left_notch, right_notch,
        "the notch moved to the other side: the layout has to be asked again"
    );
    let same_again = safe_area_after_layout(&right_notch, 0.0, 0.0, 21.0, 59.0);
    assert_eq!(
        right_notch, same_again,
        "the same numbers twice are not a change: no relayout for a layout pass that moved nothing"
    );
}

/// Sub-half-point UIKit insets (including 0.0 and non-finite values) normalize to `None`.
#[test]
fn an_inset_of_half_a_point_or_less_is_no_inset() {
    assert_eq!(edge_inset(0.0), OptionPixelValue::None);
    assert_eq!(edge_inset(0.5), OptionPixelValue::None);
    assert_eq!(edge_inset(-3.0), OptionPixelValue::None);
    assert_eq!(edge_inset(f64::NAN), OptionPixelValue::None);
    assert_eq!(edge_inset(f64::INFINITY), OptionPixelValue::None);
    assert_eq!(edge_inset(0.75), px(0.75));
    assert_eq!(edge_inset(47.0), px(47.0));
}

/// A phone in portrait, 852 points high; the keyboard's end frame comes in as the view's own
/// coordinates after the shell converted it.
#[test]
fn the_keyboard_covers_the_part_of_the_view_below_its_top_edge() {
    assert_eq!(keyboard_cover(852.0, 561.0, 852.0), 291.0, "a keyboard up");
    assert_eq!(
        keyboard_cover(852.0, 852.0, 852.0),
        0.0,
        "its top at the view's bottom edge covers nothing"
    );
    assert_eq!(
        keyboard_cover(852.0, 900.0, 852.0),
        0.0,
        "a DISMISSED keyboard is reported as a frame below the view, which is negative overlap"
    );
    assert_eq!(
        keyboard_cover(852.0, -40.0, 852.0),
        852.0,
        "a keyboard taller than the view covers the view, not more"
    );
}

/// Invalid or NaN keyboard frames normalize to zero overlap so `f64::clamp` never panics or yields negative insets.
#[test]
fn a_keyboard_frame_that_is_not_a_number_covers_nothing() {
    assert_eq!(keyboard_cover(f64::NAN, 100.0, 852.0), 0.0);
    assert_eq!(keyboard_cover(852.0, f64::NAN, 852.0), 0.0);
    assert_eq!(keyboard_cover(852.0, 100.0, f64::NAN), 0.0);
    assert_eq!(keyboard_cover(852.0, 100.0, -5.0), 0.0);
}

/// Zero-height keyboard overlap maps to `None` rather than `Some(0)` to indicate no visible keyboard.
#[test]
fn a_keyboard_that_covers_nothing_is_no_inset() {
    assert_eq!(keyboard_inset(0.0), OptionPixelValue::None);
    assert_eq!(keyboard_inset(0.4), OptionPixelValue::None);
    assert_eq!(keyboard_inset(291.0), px(291.0));
}

/// A name the runtime already has (a second copy of the library in the process) is not an error:
/// the next free one is used, in order, and the plain name stays the first choice.
#[test]
fn a_class_name_that_is_taken_gives_way_to_the_next_free_one() {
    assert_eq!(class_name_attempt("AzulView", 0), "AzulView");
    assert_eq!(class_name_attempt("AzulView", 1), "AzulView_1");
    assert_eq!(class_name_attempt("AzulView", 2), "AzulView_2");

    let taken = ["AppDelegate", "AppDelegate_1"];
    let free = (0..8)
        .map(|n| class_name_attempt("AppDelegate", n))
        .find(|name| !taken.contains(&name.as_str()));
    assert_eq!(free.as_deref(), Some("AppDelegate_2"));
}

/// Splits long messages on UTF-8 char boundaries within the ~1 KiB unified-log limit so panic backtraces arrive intact.
#[test]
fn a_long_message_reaches_the_system_log_in_pieces_that_fit_and_lose_nothing() {
    let text = "first line\n\nsecond line is a little longer\nthird";
    assert_eq!(
        log_pieces(text, 800),
        ["first line", "second line is a little longer", "third"],
        "lines stay whole when they fit; empty lines are dropped"
    );

    let long = "x".repeat(2000);
    let pieces = log_pieces(&long, 800);
    assert_eq!(pieces.len(), 3);
    assert!(pieces.iter().all(|p| p.len() <= 800 && !p.is_empty()));
    assert_eq!(pieces.concat(), long, "nothing lost");

    // A line made of 3-byte characters, cut at a limit that is not a multiple of 3.
    let wide = "\u{20AC}".repeat(500); // the euro sign, 3 bytes each
    let pieces = log_pieces(&wide, 800);
    assert!(pieces.iter().all(|p| p.len() <= 800));
    assert_eq!(pieces.concat(), wide, "nothing lost, no character cut in two");

    // A limit smaller than one character still makes progress.
    let pieces = log_pieces("\u{1F600}\u{1F600}", 1);
    assert_eq!(pieces.concat(), "\u{1F600}\u{1F600}");

    assert!(log_pieces("", 800).is_empty());
}

/// What `settle` and the end of `handle_touch` did before: any result but `DoNothing` became a
/// rebuild of the DOM.
fn the_step_before_the_fix(result: ProcessEventResult) -> FrameStep {
    if matches!(result, ProcessEventResult::DoNothing) {
        FrameStep::Nothing
    } else {
        FrameStep::Regenerate
    }
}

/// A finger dragging a list produces `ShouldReRenderCurrentWindow` at the touch rate; a typed or
/// dictated string produces `ShouldIncrementalRelayout`. Neither may re-run the app's `layout()`.
#[test]
fn a_scroll_or_a_text_edit_is_not_a_rebuild_of_the_dom() {
    use ProcessEventResult as R;

    assert_eq!(
        the_step_before_the_fix(R::ShouldReRenderCurrentWindow),
        FrameStep::Regenerate,
        "the old shell rebuilt the DOM for a repaint (this is the bug)"
    );
    assert_eq!(
        the_step_before_the_fix(R::ShouldIncrementalRelayout),
        FrameStep::Regenerate,
        "and for a text edit, which the app's unchanged model then overwrote"
    );

    assert_eq!(frame_step(R::DoNothing), FrameStep::Nothing);
    assert_eq!(frame_step(R::ShouldReRenderCurrentWindow), FrameStep::Repaint);
    assert_eq!(
        frame_step(R::ShouldUpdateDisplayListCurrentWindow),
        FrameStep::Repaint
    );
    assert_eq!(frame_step(R::UpdateHitTesterAndProcessAgain), FrameStep::Repaint);
    assert_eq!(
        frame_step(R::ShouldIncrementalRelayout),
        FrameStep::IncrementalRelayout
    );
    assert_eq!(
        frame_step(R::ShouldRegenerateDomCurrentWindow),
        FrameStep::Regenerate
    );
    assert_eq!(
        frame_step(R::ShouldRegenerateDomAllWindows),
        FrameStep::Regenerate
    );
}

/// The ladder is monotonic: a heavier result never calls for a lighter step than a lighter one.
#[test]
fn a_heavier_result_never_asks_for_less_than_a_lighter_one() {
    use ProcessEventResult as R;
    let ladder = [
        R::DoNothing,
        R::ShouldReRenderCurrentWindow,
        R::ShouldUpdateDisplayListCurrentWindow,
        R::UpdateHitTesterAndProcessAgain,
        R::ShouldIncrementalRelayout,
        R::ShouldRegenerateDomCurrentWindow,
        R::ShouldRegenerateDomAllWindows,
    ];
    let weight = |step: FrameStep| match step {
        FrameStep::Nothing => 0,
        FrameStep::Repaint => 1,
        FrameStep::IncrementalRelayout => 2,
        FrameStep::Regenerate => 3,
    };
    for pair in ladder.windows(2) {
        assert!(
            weight(frame_step(pair[0])) <= weight(frame_step(pair[1])),
            "{:?} -> {:?} but {:?} -> {:?}",
            pair[0],
            frame_step(pair[0]),
            pair[1],
            frame_step(pair[1])
        );
    }
}

/// Maps extension/MIME descriptors to UTI queries instead of `performSelector:` lookups (since Objective-C `UTType` constants are globals, not class methods).
#[test]
fn a_file_filter_descriptor_becomes_a_uti_query_the_runtime_answers() {
    use UtiQuery::{Extension, Identifier, MimeType};

    assert_eq!(uti_query_for_descriptor("*.png"), Some(Identifier("public.png")));
    assert_eq!(uti_query_for_descriptor(".PNG"), Some(Identifier("public.png")));
    assert_eq!(uti_query_for_descriptor("jpg"), Some(Identifier("public.jpeg")));
    assert_eq!(uti_query_for_descriptor("jpeg"), Some(Identifier("public.jpeg")));
    assert_eq!(uti_query_for_descriptor("pdf"), Some(Identifier("com.adobe.pdf")));
    assert_eq!(uti_query_for_descriptor("mp4"), Some(Identifier("public.mpeg-4")));
    assert_eq!(uti_query_for_descriptor("svg"), Some(Identifier("public.svg-image")));
    assert_eq!(
        uti_query_for_descriptor("  *.Markdown "),
        Some(Extension("markdown".to_string())),
        "an extension without a well-known type is asked for by its extension"
    );
    assert_eq!(
        uti_query_for_descriptor("image/png"),
        Some(MimeType("image/png".to_string()))
    );
    assert_eq!(uti_query_for_descriptor(""), None);
    assert_eq!(uti_query_for_descriptor("*."), None);
    assert_eq!(UTI_DATA, "public.data");
    assert_eq!(UTI_FOLDER, "public.folder");
}

/// Ensures UTI identifiers contain no NUL bytes or spaces (preventing `CString` panics).
#[test]
fn no_uti_identifier_carries_a_nul_or_a_space() {
    for ext in [
        "png", "jpg", "pdf", "gif", "txt", "json", "html", "xml", "zip", "mov", "mp4", "mp3",
        "wav", "svg",
    ] {
        let Some(UtiQuery::Identifier(id)) = uti_query_for_descriptor(ext) else {
            panic!("{ext} must be a well-known type");
        };
        assert!(!id.contains('\0') && !id.contains(' ') && id.contains('.'), "{id}");
    }
}

/// In iPad multitasking all visible apps receive keyboard notifications; only the active app applies the inset.
#[test]
fn another_apps_keyboard_does_not_inset_this_apps_layout() {
    assert!(keyboard_event_is_ours(Some(true)));
    assert!(!keyboard_event_is_ours(Some(false)));
    assert!(
        keyboard_event_is_ours(None),
        "no key (an older system) is the old behaviour: the keyboard is ours"
    );
}

/// Reproduces prior byte-offset slicing on UTF-8 strings.
fn the_slice_before_the_fix(text: &str, base: usize) -> std::thread::Result<(usize, usize)> {
    std::panic::catch_unwind(|| {
        let start = text[..base.min(text.len())]
            .char_indices()
            .next_back()
            .map_or(0, |(i, _)| i);
        (start, base)
    })
}

/// A position UIKit hands back after the text changed can sit inside a multi-byte character; the
/// slice there is a panic (an abort in a callback).
#[test]
fn extending_a_position_that_sits_inside_a_character_does_not_panic_and_never_inverts() {
    let text = "a\u{fc}\u{20ac}\u{1f600}b"; // 1 + 2 + 3 + 4 + 1 bytes: boundaries 0 1 3 6 10 11
    // byte 2 is inside the u-umlaut (bytes 1..3)
    assert!(
        the_slice_before_the_fix(text, 2).is_err(),
        "the old slice panicked at a byte inside a character (this is the bug)"
    );

    // Towards the start: from inside the u-umlaut the position snaps down to its start (1), and
    // the one character before that is 'a'.
    assert_eq!(one_character_around(text, 2, true), (0, 1));
    // Towards the end: from inside the u-umlaut the position snaps to 1 and the character after
    // it is the u-umlaut itself.
    assert_eq!(one_character_around(text, 2, false), (1, 3));
    // Whole characters, every width.
    assert_eq!(one_character_around(text, 3, true), (1, 3), "u-umlaut");
    assert_eq!(one_character_around(text, 6, true), (3, 6), "euro sign");
    assert_eq!(one_character_around(text, 10, true), (6, 10), "emoji");
    assert_eq!(one_character_around(text, 6, false), (6, 10), "emoji after the euro sign");
    // The ends: empty, never inverted, and an offset past the end is the end.
    assert_eq!(one_character_around(text, 0, true), (0, 0));
    assert_eq!(one_character_around(text, text.len(), false), (text.len(), text.len()));
    assert_eq!(
        one_character_around(text, text.len() + 50, false),
        (text.len(), text.len())
    );
    assert_eq!(one_character_around("", 7, true), (0, 0));
}

/// 'a', u-umlaut (1 unit, 2 bytes), euro sign (1 unit, 3 bytes), an emoji (2 units, 4 bytes), 'b':
/// six UTF-16 units, boundaries at 0 1 2 3 5 6.
const MIXED: &str = "a\u{fc}\u{20ac}\u{1f600}b";

/// Reproduces prior byte-based cursor stepping that stalled inside multi-byte UTF-8 characters.
fn the_byte_step_before_the_fix(text: &str, base_byte: usize) -> usize {
    let target = base_byte + 1;
    let mut offset = target.min(text.len());
    while offset > 0 && !text.is_char_boundary(offset) {
        offset -= 1;
    }
    offset
}

/// UIKit walks a document one unit at a time (`positionFromPosition:offset:1`, then the tokenizer
/// builds words from that): the walk has to visit every character boundary exactly once and then
/// answer nil at the end.
#[test]
fn stepping_through_a_document_with_wide_characters_visits_every_boundary_once() {
    assert_eq!(utf16_len(MIXED), 6);

    let mut stuck = 1usize; // after 'a'
    for _ in 0..3 {
        stuck = the_byte_step_before_the_fix(MIXED, stuck);
    }
    assert!(
        stuck < MIXED.len(),
        "the byte model could not leave the umlaut (this is the bug): it stalls inside the text"
    );

    let mut at = 0usize;
    let mut forward = vec![at];
    while let Some(next) = position_from_offset(MIXED, at, 1) {
        forward.push(next);
        at = next;
    }
    assert_eq!(forward, [0, 1, 2, 3, 5, 6], "every boundary once, the emoji's two units in one step");
    assert_eq!(position_from_offset(MIXED, 6, 1), None, "past the end is nil");

    let mut at = 6usize;
    let mut backward = vec![at];
    while let Some(next) = position_from_offset(MIXED, at, -1) {
        backward.push(next);
        at = next;
    }
    assert_eq!(backward, [6, 5, 3, 2, 1, 0], "and back again");
    assert_eq!(position_from_offset(MIXED, 0, -1), None, "before the start is nil");
}

#[test]
fn an_offset_of_several_units_lands_on_a_boundary_in_the_direction_of_travel() {
    // 2 -> +2 = 4, inside the emoji (units 3..5): forward moves on to its end.
    assert_eq!(position_from_offset(MIXED, 2, 2), Some(5));
    // 5 -> -1 = 4, inside the emoji: backward moves to its start.
    assert_eq!(position_from_offset(MIXED, 5, -1), Some(3));
    // Zero is where it started (on a boundary).
    assert_eq!(position_from_offset(MIXED, 3, 0), Some(3));
    // The far ends and the overflow cases.
    assert_eq!(position_from_offset(MIXED, 0, 6), Some(6));
    assert_eq!(position_from_offset(MIXED, 0, 7), None);
    assert_eq!(position_from_offset(MIXED, 6, i64::MIN), None);
    assert_eq!(position_from_offset(MIXED, usize::MAX, 1), None);
    assert_eq!(position_from_offset("", 0, 0), Some(0));
    assert_eq!(position_from_offset("", 0, 1), None);
}

#[test]
fn a_unit_offset_inside_a_surrogate_pair_snaps_by_direction() {
    assert_eq!(snap_utf16_offset(MIXED, 4, true), 5);
    assert_eq!(snap_utf16_offset(MIXED, 4, false), 3);
    assert_eq!(snap_utf16_offset(MIXED, 3, true), 3, "already a boundary");
    assert_eq!(snap_utf16_offset(MIXED, 99, true), 6, "past the end is the end");
}

/// What the touch handler did before: any landing finger became primary when there was no primary.
fn the_primary_before_the_fix(current: Option<u64>, began: &[u64]) -> Option<u64> {
    if current.is_none() {
        began.first().copied()
    } else {
        current
    }
}

/// Two fingers down, the first (primary) lifts and the second stays; a third lands. The mouse
/// must not jump to the third finger.
#[test]
fn a_finger_landing_while_another_is_still_down_is_never_primary() {
    const B: u64 = 0xB;
    const C: u64 = 0xC;
    // The state after the primary lifted: no primary, one finger (B) still down; C lands.
    assert_eq!(
        the_primary_before_the_fix(None, &[C]),
        Some(C),
        "the old handler gave the mouse to the third finger (this is the bug)"
    );
    assert_eq!(primary_after_began(None, 1, &[C]), None, "the mouse stays where it was left");

    // The first finger of a group is primary, and a later one never takes over.
    assert_eq!(primary_after_began(None, 0, &[B]), Some(B));
    assert_eq!(primary_after_began(Some(B), 1, &[C]), Some(B));
    // Two fingers landing in one event: the first of them.
    assert_eq!(primary_after_began(None, 0, &[B, C]), Some(B));
    // Once every finger has lifted, the next one starts a new group.
    assert_eq!(primary_after_began(None, 0, &[C]), Some(C));
    // No fingers landed.
    assert_eq!(primary_after_began(None, 0, &[]), None);
}

// Touch phase to mirrored mouse plan (slop and cancellation)

use crate::desktop::shell2::android_core::slop::{Lift, Move};

const LANDED: (f32, f32) = (40.0, 120.0);

/// Keeps the cursor anchored at the touchdown point inside touch slop to prevent finger jitter from scrolling or dropping taps.
#[test]
fn a_move_inside_the_slop_leaves_the_pointer_where_the_finger_landed() {
    let plan = mouse_plan(TouchPhase::Moved, true, Some(Move::Hold), None);
    assert_eq!(plan.cursor, CursorPlan::Stay, "the pointer stays at the landing point");
    assert_eq!(plan.left_down, None);
    assert_eq!(plan.hit, HitPlan::Keep, "the hit test of the landing point stands");
}

#[test]
fn the_move_that_crosses_the_slop_and_every_move_after_it_carry_the_pointer() {
    for slop in [Some(Move::Start { delta: (3.0, 0.0) }), Some(Move::Follow), None] {
        let plan = mouse_plan(TouchPhase::Moved, true, slop, None);
        assert_eq!(plan.cursor, CursorPlan::Follow, "{slop:?}");
        assert_eq!(plan.hit, HitPlan::AtCursor, "{slop:?}");
    }
}

#[test]
fn a_tap_lifts_as_a_click_where_the_finger_landed_not_where_the_jitter_left_it() {
    let plan = mouse_plan(TouchPhase::Ended, true, None, Some(Lift::Click { at: Some(LANDED) }));
    assert_eq!(plan.left_down, Some(false));
    assert_eq!(plan.cursor, CursorPlan::At(LANDED));
    assert_eq!(plan.hit, HitPlan::AtCursor);
}

/// Touch has no hover: a finger that tapped is gone, and the control it tapped must not keep its hover face (the
/// phone showed the hovered face on the tapped button until another touch landed elsewhere). The click is delivered
/// first, then the pointer leaves. A pan, a cancelled gesture (the pointer leaves with them) and a contact the slop
/// does not apply to (a stylus still points where it is) do not ask for it.
///
/// Mutation: `leaves_after` true for every lift (a stylus lost its hover under the pen after each click).
#[test]
fn a_finger_that_tapped_leaves_no_hover_behind_it() {
    let tap = mouse_plan(TouchPhase::Ended, true, None, Some(Lift::Click { at: Some(LANDED) }));
    assert!(tap.leaves_after, "the tapped control is not hovered after the click");
    for lift in [Some(Lift::Pan), Some(Lift::Click { at: None }), None] {
        assert!(!mouse_plan(TouchPhase::Ended, true, None, lift).leaves_after, "{lift:?}");
    }
    for phase in [TouchPhase::Began, TouchPhase::Moved, TouchPhase::Cancelled] {
        assert!(!mouse_plan(phase, true, None, None).leaves_after, "{phase:?}");
    }
}

#[test]
fn a_contact_the_slop_does_not_apply_to_lifts_where_it_is() {
    let plan = mouse_plan(TouchPhase::Ended, true, None, Some(Lift::Click { at: None }));
    assert_eq!(plan.left_down, Some(false));
    assert_eq!(plan.cursor, CursorPlan::Follow);
    assert_eq!(plan.hit, HitPlan::AtCursor);
}

/// Lifting after a pan releases the mouse off-target (`HitTest::Nowhere`) without triggering a click.
#[test]
fn the_lift_of_a_pan_is_no_click() {
    let plan = mouse_plan(TouchPhase::Ended, true, None, Some(Lift::Pan));
    assert_eq!(plan.left_down, Some(false));
    assert_eq!(plan.cursor, CursorPlan::Leave);
    assert_eq!(plan.hit, HitPlan::Nowhere);
}

/// `touchesCancelled:` releases the button off-target (`HitPlan::Nowhere`) so system-aborted gestures never click.
#[test]
fn a_cancelled_gesture_releases_the_button_over_nothing() {
    let plan = mouse_plan(TouchPhase::Cancelled, true, None, None);
    assert_eq!(plan.left_down, Some(false));
    assert_eq!(plan.cursor, CursorPlan::Leave);
    assert_eq!(plan.hit, HitPlan::Nowhere);
}

#[test]
fn the_first_finger_presses_and_a_second_finger_is_nothing_to_the_mouse() {
    let first = mouse_plan(TouchPhase::Began, true, None, None);
    assert_eq!(
        first,
        MousePlan { left_down: Some(true), cursor: CursorPlan::Follow, hit: HitPlan::AtCursor, leaves_after: false }
    );
    for phase in [TouchPhase::Began, TouchPhase::Moved, TouchPhase::Ended, TouchPhase::Cancelled] {
        let other = mouse_plan(phase, false, None, None);
        assert_eq!(
            other,
            MousePlan { left_down: None, cursor: CursorPlan::Stay, hit: HitPlan::Keep, leaves_after: false },
            "{phase:?} of a finger that is not the primary"
        );
    }
}


// System UI font family and candidate paths

/// Family name for iOS `system-ui`; CoreText's `AvailableFonts` omits hidden `.SFUI-*` faces, so the shell registers it explicitly.
#[test]
fn the_family_the_system_ui_chain_asks_for_is_system_font() {
    assert_eq!(SYSTEM_FONT_FAMILY, "System Font");
}

#[test]
fn the_first_candidate_that_can_be_read_is_the_font_file() {
    let candidates = ["/a/one.ttf", "/b/two.ttf", "/c/three.ttf"];
    assert_eq!(first_readable(&candidates, |p| p == "/b/two.ttf" || p == "/c/three.ttf"), Some("/b/two.ttf"));
    assert_eq!(first_readable(&candidates, |_| false), None, "no file: no font, and no panic");
    assert_eq!(first_readable(&[], |_| true), None);
}

#[test]
fn the_known_system_font_files_are_absolute_and_ttf() {
    assert!(!SYSTEM_UI_FONT_FILES.is_empty());
    for path in SYSTEM_UI_FONT_FILES {
        assert!(path.starts_with("/System/Library/Fonts/"), "{path}");
        assert!(path.ends_with(".ttf"), "{path}");
    }
}

/// `CFURLGetFileSystemRepresentation` fills a buffer with the path and a NUL: the path is what comes before it.
#[test]
fn a_path_is_what_comes_before_the_nul_of_the_buffer() {
    let mut buffer = [0_u8; 32];
    buffer[..14].copy_from_slice(b"/System/Fonts/");
    assert_eq!(path_from_c_buffer(&buffer).as_deref(), Some("/System/Fonts/"));
    assert_eq!(path_from_c_buffer(&[0_u8; 8]), None, "an empty answer is no path");
    assert_eq!(path_from_c_buffer(b"no nul at all"), Some(String::from("no nul at all")));
    assert_eq!(path_from_c_buffer(&[0xff, 0xfe, 0]), None, "not UTF-8: no path (the file cannot be named to the registry)");
}

// UIKit gesture recognizer thresholds

/// Shares one UIKit gesture-threshold table across shell touch slop, engine drag threshold, and long-press timeouts.
#[test]
fn the_gesture_numbers_are_those_uikit_uses_and_live_in_one_table() {
    assert_eq!(UIKIT_GESTURES.pan_threshold_points, 10.0);
    assert_eq!(UIKIT_GESTURES.long_press_ms, 500, "UILongPressGestureRecognizer.minimumPressDuration defaults to 0.5 s");
    assert_eq!(UIKIT_GESTURES.long_press_movement_points, 10.0, "allowableMovement defaults to 10 points");
    assert!(
        (UIKIT_GESTURES.deceleration_normal - 0.998).abs() < f32::EPSILON && (UIKIT_GESTURES.deceleration_fast - 0.99).abs() < f32::EPSILON,
        "UIScrollViewDecelerationRateNormal / Fast"
    );
    assert!(UIKIT_GESTURES.deceleration_fast < UIKIT_GESTURES.deceleration_normal, "fast decelerates sooner");
}

/// The engine's own iOS scroll physics (the preset a phone's window gets) and the table are one number, not two that
/// can drift: `ScrollPhysics::ios()` decelerates at UIKit's normal rate.
#[test]
fn the_ios_scroll_physics_of_the_engine_decelerates_at_the_rate_of_the_table() {
    let physics = azul_css::props::style::scrollbar::ScrollPhysics::ios();
    assert!(
        (physics.deceleration_rate - UIKIT_GESTURES.deceleration_normal).abs() < f32::EPSILON,
        "ScrollPhysics::ios() = {}, UIKIT_GESTURES.deceleration_normal = {}",
        physics.deceleration_rate,
        UIKIT_GESTURES.deceleration_normal
    );
}

/// An app writes the same "open my settings page" on every platform; iOS's own address is `app-settings:`.
#[test]
fn the_cross_platform_settings_address_opens_the_ios_settings_page_and_nothing_else_is_rewritten() {
    assert_eq!(resolve_open_alias("azul-settings:app"), "app-settings:");
    assert_eq!(resolve_open_alias("  azul-settings:app "), "app-settings:");
    assert_eq!(resolve_open_alias("app-settings:"), "app-settings:");
    assert_eq!(resolve_open_alias("https://example.com/a?b=c"), "https://example.com/a?b=c");
    assert_eq!(resolve_open_alias("azul-settings:other"), "azul-settings:other", "only the app's own page has an alias");
}

// ---- what VoiceOver is told of a box ----

#[cfg(feature = "a11y")]
mod element_state {
    use azul_core::{
        dom::{AccessibilityRole, DomId, NodeId},
        geom::LogicalRect,
    };
    use azul_layout::managers::a11y_snapshot::{A11yChecked, A11yElement};

    use super::super::{element_value, selected_trait};

    fn a_box(checked: Option<A11yChecked>, value: Option<&str>, state_word: Option<&str>) -> A11yElement {
        A11yElement {
            dom_id: DomId::ROOT_ID,
            node_id: NodeId::new(1),
            parent: None,
            children: Vec::new(),
            label: "Select all rows".to_string(),
            description: None,
            value: value.map(str::to_string),
            role: AccessibilityRole::CheckButton,
            bounds: LogicalRect::default(),
            actions: Vec::new(),
            focusable: true,
            focused: false,
            editable: false,
            protected: false,
            checked,
            selected: false,
            state_word: state_word.map(str::to_string),
            disabled: false,
        }
    }

    #[test]
    fn a_ticked_box_is_selected_and_has_no_value() {
        let ticked = a_box(Some(A11yChecked::Checked), None, None);
        assert!(selected_trait(&ticked));
        assert_eq!(element_value(&ticked).as_deref(), None);
    }

    #[test]
    fn an_unticked_box_is_not_selected_and_has_no_value() {
        let unticked = a_box(Some(A11yChecked::Unchecked), None, None);
        assert!(!selected_trait(&unticked));
        assert_eq!(element_value(&unticked).as_deref(), None);
    }

    #[test]
    fn a_selected_row_is_selected_whether_or_not_it_is_a_box() {
        let mut row = a_box(None, None, None);
        assert!(!selected_trait(&row));
        row.selected = true;
        assert!(selected_trait(&row));
    }

    #[test]
    fn a_mixed_box_is_not_selected_and_says_its_word_as_its_value() {
        let mixed = a_box(Some(A11yChecked::Mixed), None, Some("Partially checked"));
        assert!(!selected_trait(&mixed), "mixed is not ticked");
        assert_eq!(element_value(&mixed).as_deref(), Some("Partially checked"));
    }

    #[test]
    fn what_an_element_holds_is_its_value_and_the_phrase_of_its_states_comes_after_it() {
        let held = a_box(Some(A11yChecked::Mixed), Some("3 of 7"), Some("Partially checked"));
        assert_eq!(element_value(&held).as_deref(), Some("3 of 7, Partially checked"));
        let field = a_box(None, Some("jan@example.com"), Some("Read only"));
        assert_eq!(element_value(&field).as_deref(), Some("jan@example.com, Read only"), "a read only field says both");
    }

    #[test]
    fn an_element_with_a_value_and_no_states_says_the_value_alone() {
        assert_eq!(element_value(&a_box(None, Some("42"), None)).as_deref(), Some("42"));
    }
}

// ---- VoiceOver keeps its place ----

#[cfg(feature = "a11y")]
mod elements_go_on {
    use azul_core::{
        dom::{AccessibilityRole, DomId, NodeId},
        geom::LogicalRect,
    };
    use azul_layout::managers::a11y_snapshot::{A11yChecked, A11yElement};

    use super::super::{elements_changed, elements_that_go_on};

    fn element(node: usize, role: AccessibilityRole, label: &str) -> A11yElement {
        A11yElement {
            dom_id: DomId::ROOT_ID,
            node_id: NodeId::new(node),
            parent: None,
            children: Vec::new(),
            label: label.to_string(),
            description: None,
            value: None,
            role,
            bounds: LogicalRect::default(),
            actions: Vec::new(),
            focusable: true,
            focused: false,
            editable: false,
            protected: false,
            checked: None,
            selected: false,
            state_word: None,
            disabled: false,
        }
    }

    fn row(node: usize, label: &str) -> A11yElement {
        element(node, AccessibilityRole::PushButton, label)
    }

    fn text(node: usize, label: &str) -> A11yElement {
        element(node, AccessibilityRole::StaticText, label)
    }

    /// The reader is on "Reply" while the page is built again fifty times, each time with a line more above it: every number moves, and
    /// the reader stays.
    #[test]
    fn the_reader_stays_on_its_button_through_fifty_rebuilds() {
        let page = |lines: usize| -> Vec<A11yElement> {
            let mut page: Vec<_> = (0..lines).map(|i| text(i, &format!("line {i}"))).collect();
            page.extend(["Back", "Reply", "Delete"].iter().enumerate().map(|(i, name)| row(lines + i, name)));
            page
        };
        for lines in 0..50 {
            let (before, now) = (page(lines), page(lines + 1));
            let goes_on = elements_that_go_on(&before, &now);
            for (j, element) in now.iter().enumerate() {
                let was = goes_on[j].map(|i| before[i].label.as_str());
                assert_eq!(was, (element.label != format!("line {lines}")).then_some(element.label.as_str()), "with {lines} lines");
            }
        }
    }

    /// The attachments of a mail: a file name and a "Remove" each. The reader stands on the "Remove" of a file that goes: it must not
    /// stand on the one of the next file afterwards, where a second double tap would remove that too.
    #[test]
    fn a_button_that_every_row_has_goes_on_in_its_own_row_only() {
        let page = |files: &[&str]| -> Vec<A11yElement> {
            let mut page = vec![row(0, "Attach")];
            for file in files {
                let node = page.len();
                page.extend([text(node, file), row(node + 1, "Remove")]);
            }
            page
        };
        let of = |goes_on: &[Option<usize>]| -> Vec<Option<usize>> { goes_on.iter().skip(2).step_by(2).copied().collect() };

        let before = page(&["a.pdf", "b.pdf", "c.pdf"]);
        assert_eq!(of(&elements_that_go_on(&before, &before)), [Some(2), Some(4), Some(6)]);
        assert_eq!(of(&elements_that_go_on(&before, &page(&["b.pdf", "c.pdf"]))), [Some(4), Some(6)], "the first one is gone");
        assert_eq!(of(&elements_that_go_on(&before, &page(&["a.pdf", "c.pdf"]))), [Some(2), Some(6)], "one in the middle is gone");
        let one_more = page(&["new.pdf", "a.pdf", "b.pdf", "c.pdf"]);
        assert_eq!(of(&elements_that_go_on(&before, &one_more)), [None, Some(2), Some(4), Some(6)], "one came before them");

        let another = elements_that_go_on(&page(&["a.pdf", "b.pdf"]), &page(&["a.pdf", "z.pdf"]));
        assert_eq!(of(&another), [Some(2), None], "another file in its place");
        let numbered = |files: &[&str]| elements_that_go_on(&page(&["scan 1", "scan 2"]), &page(files));
        assert_eq!(of(&numbered(&["scan 2"])), [Some(4)], "a number tells them apart while both pages have it");

        // the same file twice: nobody can tell the two rows apart
        let twice = page(&["a.pdf", "a.pdf", "b.pdf"]);
        assert_eq!(of(&elements_that_go_on(&twice, &page(&["a.pdf", "b.pdf"]))), [None, Some(6)]);
    }

    /// A list whose rows say how old they are: the minute passes, and the reader stays on the "More" of its row.
    #[test]
    fn a_number_that_goes_up_between_the_rows_name_and_its_button_changes_nothing() {
        let page = |age: usize| {
            vec![
                text(1, "Meeting"),
                text(2, &format!("{age} minutes ago")),
                row(3, "More"),
                text(4, "Shopping"),
                text(5, &format!("{} minutes ago", age + 4)),
                row(6, "More"),
            ]
        };
        assert_eq!(elements_that_go_on(&page(3), &page(4)), [Some(0), Some(1), Some(2), Some(3), Some(4), Some(5)]);
    }

    #[test]
    fn elements_nobody_can_tell_apart_go_on_only_when_none_came_or_went() {
        let opens = |first: usize, n: usize| -> Vec<A11yElement> { (first..first + n).map(|node| row(node, "Open")).collect() };
        assert_eq!(elements_that_go_on(&opens(1, 3), &opens(7, 3)), [Some(0), Some(1), Some(2)]);
        assert_eq!(elements_that_go_on(&opens(1, 3), &opens(7, 4)), [None; 4]);
        assert_eq!(elements_that_go_on(&opens(1, 3), &opens(1, 2)), [None; 2], "the same nodes are no proof");
    }

    #[test]
    fn a_button_whose_name_counts_goes_on() {
        let page = |count: &str| vec![row(1, "Refresh"), row(2, count), row(3, "Compose")];
        assert_eq!(elements_that_go_on(&page("2 new messages"), &page("3 new messages")), [Some(0), Some(1), Some(2)]);
        assert_eq!(elements_that_go_on(&[row(4, "9 new")], &[row(5, "10 new")]), [Some(0)], "the only one of the page");
        assert_eq!(elements_that_go_on(&[row(4, "2 new")], &[text(4, "3 new")]), [None], "another kind of thing is another thing");
        assert_eq!(elements_that_go_on(&page("Reply"), &page("Delete")), [Some(0), None, Some(2)], "another button in its place");
        // its neighbours are not there any more: another page
        let other = [row(1, "Back"), row(2, "3 new messages"), row(3, "Save")];
        assert_eq!(elements_that_go_on(&page("2 new messages"), &other), [None; 3]);
        // the row with the other number is still there, somewhere else
        let before = [row(1, "Top"), row(2, "Room 1"), row(3, "Bottom")];
        let now = [row(1, "Top"), row(2, "Room 2"), row(3, "Bottom"), row(4, "Room 1")];
        assert_eq!(elements_that_go_on(&before, &now), [Some(0), None, Some(2), Some(1)]);
    }

    #[test]
    fn a_nameless_element_goes_on_by_its_node_only() {
        assert_eq!(elements_that_go_on(&[row(4, "")], &[row(5, "")]), [None]);
        assert_eq!(elements_that_go_on(&[row(4, "")], &[row(4, "")]), [Some(0)]);
    }

    #[test]
    fn voiceover_is_told_of_everything_it_has_to_look_at_again() {
        let told = |before: &[A11yElement], now: &[A11yElement]| elements_changed(before, now, &elements_that_go_on(before, now));
        let page = [row(1, "Back"), element(2, AccessibilityRole::Slider, "Volume")];
        assert!(!told(&page, &page), "nothing changed");
        assert!(!told(&[], &[]));
        assert!(!told(&page, &[row(7, "Back"), element(8, AccessibilityRole::Slider, "Volume")]), "other numbers are nobody's business");
        assert!(told(&page, &[page[1].clone(), page[0].clone()]), "another order");
        assert!(told(&page, &page[..1]), "one is gone");
        assert!(told(&page[..1], &page), "one is new");
        let changes: [(&str, fn(&mut A11yElement)); 6] = [
            ("the value of a slider", |e| e.value = Some("60 %".into())),
            ("a tick", |e| e.checked = Some(A11yChecked::Checked)),
            ("a word of its state", |e| e.state_word = Some("Expanded".into())),
            ("disabled", |e| e.disabled = true),
            ("scrolled", |e| e.bounds.origin.y = 40.0),
            ("a tooltip", |e| e.description = Some("How loud".into())),
        ];
        for (what, change) in changes {
            let mut now = page.clone();
            change(&mut now[1]);
            assert!(told(&page, &now), "{what}");
        }
        assert!(told(&[row(4, "2 new")], &[row(4, "3 new")]), "a name that counts");
    }
}

// ---- the keyboard ----

#[test]
fn a_field_gets_the_keys_it_needs() {
    use azul_layout::form::InputPurpose as P;
    let note = keyboard_traits(P::Text, true);
    assert_eq!((note.keyboard, note.return_key, note.capitals), (0, 0, 2), "a note: a return key and capitals at a sentence");
    let line = keyboard_traits(P::Text, false);
    assert_eq!((line.return_key, line.capitals), (9, 0), "Done");
    assert_eq!(keyboard_traits(P::Search, false).return_key, 6);
    assert_eq!(keyboard_traits(P::Email, false).keyboard, 7);
    assert_eq!(keyboard_traits(P::Phone, false).keyboard, 5);
    assert_eq!(keyboard_traits(P::Url, false).keyboard, 3);
    let secret = keyboard_traits(P::Password, false);
    assert!(secret.secure && secret.correction == 1, "no keyboard learns a password");
    assert!([P::Text, P::Search, P::Email, P::Number].iter().all(|p| !keyboard_traits(*p, false).secure));
}

#[test]
fn the_keyboard_knows_the_text_it_wrote() {
    assert_eq!(text_with("Hallo Wlt", (6, 9), "Welt").as_deref(), Some("Hallo Welt"));
    assert_eq!(text_with("", (0, 0), "ä").as_deref(), Some("ä"));
    assert_eq!(text_with("ä", (1, 1), "x"), None, "inside of a character");
    assert_eq!(text_with("ab", (5, 5), "x"), None);
}

// ---- the back swipe ----

#[test]
fn a_pan_from_the_edge_goes_back_when_it_was_meant() {
    for (moved, speed, meant, what) in [
        (200.0, 0.0, true, "half of the way, then let go"),
        (60.0, 900.0, true, "a flick"),
        (60.0, 20.0, false, "a short pull"),
        (0.0, 0.0, false, "back at the edge"),
        (5.0, 800.0, false, "a touch of the edge"),
        (200.0, -700.0, false, "pushed back"),
        (-20.0, 900.0, false, "no way at all"),
        (f64::NAN, f64::NAN, false, "nothing that can be read"),
    ] {
        assert_eq!(edge_pan_goes_back(moved, speed, 390.0), meant, "{what}");
    }
}
