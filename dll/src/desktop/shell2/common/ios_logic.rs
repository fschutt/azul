//! Pure-Rust logic helpers for the iOS shell (`shell2/ios` only builds for iOS targets).
//!
//! Converts UIKit point measurements (safe-area insets, keyboard frame, view bounds), UTF-16
//! text offsets, touch-pointer phases, and UTI descriptors into engine types for host testing.

use azul_core::events::ProcessEventResult;
use azul_css::{
    props::basic::pixel::{OptionPixelValue, PixelValue},
    system::SafeAreaInsets,
};

/// An inset of this many points or less reads as "no inset". UIKit answers 0.0 on a screen without
/// a notch or a home indicator and sub-point fractions on a few scaled displays; neither is a
/// region content must keep out of.
pub const INSET_THRESHOLD_POINTS: f64 = 0.5;

/// The longest piece of one line handed to the system log. The unified log cuts a message at about
/// 1024 bytes ("<Mixed Content>" past it), and a panic's backtrace is far longer.
pub const SYSTEM_LOG_PIECE_BYTES: usize = 800;

/// One edge of a `UIEdgeInsets` as the engine's optional inset: `None` for no inset (and for a
/// number that is not one), the value in CSS pixels (= points on iOS) otherwise.
#[must_use]
pub fn edge_inset(points: f64) -> OptionPixelValue {
    if points.is_finite() && points > INSET_THRESHOLD_POINTS {
        OptionPixelValue::Some(PixelValue::px(points as f32))
    } else {
        OptionPixelValue::None
    }
}

/// Builds safe-area insets after `layoutSubviews` while preserving `previous.keyboard`.
///
/// The keyboard inset is updated separately by `UIKeyboardWillChangeFrameNotification` and must
/// not be overwritten by view layout passes.
#[must_use]
pub fn safe_area_after_layout(
    previous: &SafeAreaInsets,
    top: f64,
    left: f64,
    bottom: f64,
    right: f64,
) -> SafeAreaInsets {
    SafeAreaInsets {
        top: edge_inset(top),
        bottom: edge_inset(bottom),
        left: edge_inset(left),
        right: edge_inset(right),
        keyboard: previous.keyboard,
    }
}

/// Computes how many points of a view the keyboard overlaps from its bottom edge (clamped to `0.0..=view_height`).
///
/// `view_bottom` and `keyboard_top` must share a coordinate space; dismissed keyboards below the
/// view return `0.0` (never negative or NaN).
#[must_use]
pub fn keyboard_cover(view_bottom: f64, keyboard_top: f64, view_height: f64) -> f64 {
    let overlap = view_bottom - keyboard_top;
    if !overlap.is_finite() || !view_height.is_finite() {
        return 0.0;
    }
    overlap.max(0.0).min(view_height.max(0.0))
}

/// Converts a keyboard overlap height into an inset (`None` when `<= INSET_THRESHOLD_POINTS` so a
/// hidden keyboard does not reserve a `Some(0)` row).
#[must_use]
pub fn keyboard_inset(cover: f64) -> OptionPixelValue {
    edge_inset(cover)
}

/// Returns whether a `UIKeyboardWillChangeFrameNotification` applies to this app.
///
/// Uses `UIKeyboardIsLocalUserInfoKey` to ignore keyboards raised by sibling apps in iPadOS
/// multitasking; missing keys (older OS versions) default to `true`.
#[must_use]
pub const fn keyboard_event_is_ours(is_local: Option<bool>) -> bool {
    !matches!(is_local, Some(false))
}

/// A text's length in UTF-16 code units (`NSString.length`).
#[must_use]
pub fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

/// Snaps `utf16_offset` to a scalar boundary (moving to the character end if `forward`, or start
/// otherwise, when inside a surrogate pair; clamped to text length).
#[must_use]
pub fn snap_utf16_offset(text: &str, utf16_offset: usize, forward: bool) -> usize {
    let mut units = 0usize;
    for ch in text.chars() {
        let next = units + ch.len_utf16();
        if utf16_offset < next {
            return if utf16_offset == units || !forward { units } else { next };
        }
        units = next;
    }
    units
}

/// Computes `-positionFromPosition:offset:` in UTF-16 code units (`UITextInput` units, vs UTF-8 bytes).
///
/// Returns `None` (`nil`) when out of `[0, utf16_len(text)]` so UIKit can detect document bounds,
/// and snaps offsets inside surrogate pairs in the direction of `offset`.
#[must_use]
pub fn position_from_offset(text: &str, base: usize, offset: i64) -> Option<usize> {
    let base = i64::try_from(base).ok()?;
    let target = usize::try_from(base.checked_add(offset)?).ok()?;
    if target > utf16_len(text) {
        return None;
    }
    Some(snap_utf16_offset(text, target, offset >= 0))
}

/// Returns the `(start, end)` UTF-8 byte range of one character before (`toward_start`) or after
/// `base` for `characterRangeByExtendingPosition:inDirection:`.
///
/// Clamps and snaps `base` to a UTF-8 char boundary first to avoid slicing panics in `extern "C"`
/// callbacks after text edits; returns an empty range at document ends.
#[must_use]
pub fn one_character_around(text: &str, base: usize, toward_start: bool) -> (usize, usize) {
    let mut base = base.min(text.len());
    while base > 0 && !text.is_char_boundary(base) {
        base -= 1;
    }
    if toward_start {
        let start = text[..base]
            .char_indices()
            .next_back()
            .map_or(base, |(index, _)| index);
        (start, base)
    } else {
        let end = text[base..]
            .chars()
            .next()
            .map_or(base, |c| base + c.len_utf8());
        (base, end)
    }
}

/// Generates Objective-C class name candidates (`name`, `<name>_1`, `<name>_2`, ...) to avoid
/// `objc_allocateClassPair` collisions when multiple copies of `libazul` exist in one process.
#[must_use]
pub fn class_name_attempt(name: &str, attempt: u32) -> String {
    if attempt == 0 {
        name.to_string()
    } else {
        format!("{name}_{attempt}")
    }
}

/// Splits `text` into non-empty chunks of at most `max_bytes` along line and `char` boundaries so
/// unified logging (~1 KiB limit) preserves full panic messages and backtraces.
#[must_use]
pub fn log_pieces(text: &str, max_bytes: usize) -> Vec<&str> {
    let max_bytes = max_bytes.max(4);
    let mut pieces = Vec::new();
    for line in text.lines() {
        let mut rest = line;
        while !rest.is_empty() {
            if rest.len() <= max_bytes {
                pieces.push(rest);
                break;
            }
            let mut cut = max_bytes;
            while !rest.is_char_boundary(cut) {
                cut -= 1;
            }
            let (piece, tail) = rest.split_at(cut);
            pieces.push(piece);
            rest = tail;
        }
    }
    pieces
}

/// How to ask `UTType` for the type a file-picker filter descriptor names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UtiQuery {
    /// `+[UTType typeWithIdentifier:]`, with this uniform type identifier.
    Identifier(&'static str),
    /// `+[UTType typeWithFilenameExtension:]`, with this extension (lower case, no dot).
    Extension(String),
    /// `+[UTType typeWithMIMEType:]`, with this MIME type.
    MimeType(String),
}

/// `public.data`: what a picker with no usable filter offers (`UTTypeData`).
pub const UTI_DATA: &str = "public.data";
/// `public.folder`: what the directory picker opens (`UTTypeFolder`).
pub const UTI_FOLDER: &str = "public.folder";

/// Parses a file-picker filter descriptor (`"*.png"`, `".png"`, `"png"`, `"image/png"`) into a [`UtiQuery`].
///
/// Predefined `UTType` constants (`UTTypePNG`, `UTTypeData`, etc.) are Objective-C globals rather
/// than class methods, so well-known extensions map to identifiers passed to `typeWithIdentifier:`.
#[must_use]
pub fn uti_query_for_descriptor(descriptor: &str) -> Option<UtiQuery> {
    let trimmed = descriptor
        .trim()
        .trim_start_matches('*')
        .trim_start_matches('.')
        .to_ascii_lowercase();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.contains('/') {
        return Some(UtiQuery::MimeType(trimmed));
    }
    let identifier = match trimmed.as_str() {
        "png" => "public.png",
        "jpg" | "jpeg" => "public.jpeg",
        "pdf" => "com.adobe.pdf",
        "gif" => "com.compuserve.gif",
        "txt" | "text" => "public.plain-text",
        "json" => "public.json",
        "html" | "htm" => "public.html",
        "xml" => "public.xml",
        "zip" => "public.zip-archive",
        "mov" => "public.movie",
        "mp4" => "public.mpeg-4",
        "mp3" => "public.mp3",
        "wav" => "com.microsoft.waveform-audio",
        "svg" => "public.svg-image",
        _ => return Some(UtiQuery::Extension(trimmed)),
    };
    Some(UtiQuery::Identifier(identifier))
}

/// Selects the primary pointer ID after `touchesBegan:`.
///
/// Follows W3C pointer semantics: the first finger becomes primary, later fingers do not take over
/// if it lifts while others remain down, and a new primary is picked only when all fingers lift.
#[must_use]
pub fn primary_after_began(current: Option<u64>, fingers_before: usize, began: &[u64]) -> Option<u64> {
    match current {
        Some(_) => current,
        None if fingers_before == 0 => began.first().copied(),
        None => None,
    }
}

/// What the frame path owes after a pass of `process_window_events`, at the weight the pass
/// classified it (`ProcessEventResult`'s own ladder, lightest first).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameStep {
    /// No frame update required.
    Nothing,
    /// Pixels changed (scroll offset, hover restyle, new display list) without layout changes: re-rasterize only.
    Repaint,
    /// Restyle or runtime edit changed layout inputs: re-run layout on the existing `StyledDom`
    /// without invoking app `layout()` (preserving uncommitted edits such as IME composition).
    IncrementalRelayout,
    /// Rebuild the DOM by calling `layout()`.
    Regenerate,
}

/// Maps `ProcessEventResult` to the minimal frame step matching desktop/Android shells (avoiding DOM rebuilds on scroll or IME edits).
#[must_use]
pub const fn frame_step(result: ProcessEventResult) -> FrameStep {
    match result {
        ProcessEventResult::DoNothing => FrameStep::Nothing,
        ProcessEventResult::ShouldReRenderCurrentWindow
        | ProcessEventResult::ShouldUpdateDisplayListCurrentWindow
        | ProcessEventResult::UpdateHitTesterAndProcessAgain => FrameStep::Repaint,
        ProcessEventResult::ShouldIncrementalRelayout => FrameStep::IncrementalRelayout,
        ProcessEventResult::ShouldRegenerateDomCurrentWindow
        | ProcessEventResult::ShouldRegenerateDomAllWindows => FrameStep::Regenerate,
    }
}

// Touch phase to mirrored mouse plan

use crate::desktop::shell2::android_core::slop::{Lift, Move};

/// UIKit gesture recognizer and scroll view thresholds (points/milliseconds) used by the shell.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UiKitGestures {
    /// Touch-slop movement threshold in points before a pan begins (~10 pt in `UIPanGestureRecognizer`,
    /// which keeps its exact constant private; 1 iOS point == 1 Azul logical pixel).
    pub pan_threshold_points: f32,
    /// `UILongPressGestureRecognizer.minimumPressDuration`'s default, milliseconds (0.5 s). The user's Touch
    /// Accommodations "Hold Duration" (Settings > Accessibility) is not readable through any public API.
    pub long_press_ms: u64,
    /// `UILongPressGestureRecognizer.allowableMovement`'s default, points.
    pub long_press_movement_points: f32,
    /// The longest gap between two taps of a double tap, milliseconds. UIKit exposes none: the recognizers decide
    /// inside (about 0.3 s); the engine's own default of 0.5 s is kept for a double click made with a pointer.
    pub double_tap_ms: u64,
    /// `UIScrollView.DecelerationRate.normal` (`UIScrollViewDecelerationRateNormal`): per millisecond.
    pub deceleration_normal: f32,
    /// `UIScrollView.DecelerationRate.fast` (`UIScrollViewDecelerationRateFast`): per millisecond.
    pub deceleration_fast: f32,
}

/// The numbers above. A static: a table, not a scalar.
pub static UIKIT_GESTURES: UiKitGestures = UiKitGestures {
    pan_threshold_points: 10.0,
    long_press_ms: 500,
    long_press_movement_points: 10.0,
    double_tap_ms: 500,
    deceleration_normal: 0.998,
    deceleration_fast: 0.99,
};

/// The page of the app in the system's Settings app (`UIApplicationOpenSettingsURLString`): where a person changes a
/// permission they refused.
pub const SETTINGS_URL: &str = "app-settings:";

/// The ONE address of "the settings page of this app" that an app writes the same on every platform (Android opens
/// `ACTION_APPLICATION_DETAILS_SETTINGS` for the package): the iOS opener turns it into [`SETTINGS_URL`].
pub const SETTINGS_ALIAS: &str = "azul-settings:app";

/// The URL the system is asked to open for what the app asked: the cross-platform alias of the settings page becomes
/// iOS's own address, every other URL is its own.
#[must_use]
pub fn resolve_open_alias(url: &str) -> &str {
    if url.trim() == SETTINGS_ALIAS {
        SETTINGS_URL
    } else {
        url
    }
}

/// The phase of a `UITouch` event, as `handle_touch` reads it (`touchesBegan:` ... `touchesCancelled:`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TouchPhase {
    /// `touchesBegan:withEvent:`
    Began,
    /// `touchesMoved:withEvent:`
    Moved,
    /// `touchesEnded:withEvent:`
    Ended,
    /// `touchesCancelled:withEvent:`: the system took the gesture over (a system alert, the notification
    /// centre, an incoming call). UIResponder: "clean up any state"; it is no tap.
    Cancelled,
}

/// Where the mirrored mouse's cursor goes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CursorPlan {
    /// To the primary finger's position in this event.
    Follow,
    /// Where it is: a finger that is not the primary moved, or the primary is still inside the touch slop.
    Stay,
    /// Tap landing point (ignoring finger jitter before lift).
    At((f32, f32)),
    /// Out of the window at its last position: the gesture ended without a click.
    Leave,
}

/// Where the engine's hit test is taken for the event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HitPlan {
    /// At the cursor as this plan leaves it.
    AtCursor,
    /// Nowhere: the pointer left, no node is under it and the hover chain is cleared (what a mouse leaving the
    /// window does on every desktop shell).
    Nowhere,
    /// The previous hit test stands (the pointer did not move).
    Keep,
}

/// What a phase does to the mirrored mouse.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MousePlan {
    /// The left button: `Some(down)` to set it, `None` to leave it.
    pub left_down: Option<bool>,
    /// The cursor.
    pub cursor: CursorPlan,
    /// The hit test.
    pub hit: HitPlan,
    /// The pointer leaves once this event has been delivered: a finger that tapped is gone and leaves nothing
    /// under it (touch has no hover), so the control it tapped must not keep its hover face. A pass of its own
    /// follows the click: the leave and its restyle.
    pub leaves_after: bool,
}

/// Computes the mirrored mouse update for a touch phase on the primary finger (`primary_in_set`).
///
/// Uses `TapSlop` decisions (`slop_move`, `lift`) so small finger jitter stays a tap at the
/// landing point, pans do not trigger clicks, and cancelled touches leave the window cleanly.
#[must_use]
pub fn mouse_plan(
    phase: TouchPhase,
    primary_in_set: bool,
    slop_move: Option<Move>,
    lift: Option<Lift>,
) -> MousePlan {
    const NOTHING: MousePlan = MousePlan {
        left_down: None,
        cursor: CursorPlan::Stay,
        hit: HitPlan::Keep,
        leaves_after: false,
    };
    if !primary_in_set {
        return NOTHING;
    }
    match phase {
        TouchPhase::Began => MousePlan {
            left_down: Some(true),
            cursor: CursorPlan::Follow,
            hit: HitPlan::AtCursor,
            leaves_after: false,
        },
        TouchPhase::Moved => match slop_move {
            Some(Move::Hold) => NOTHING,
            _ => MousePlan {
                left_down: None,
                cursor: CursorPlan::Follow,
                hit: HitPlan::AtCursor,
                leaves_after: false,
            },
        },
        TouchPhase::Ended => match lift {
            Some(Lift::Pan) => MousePlan {
                left_down: Some(false),
                cursor: CursorPlan::Leave,
                hit: HitPlan::Nowhere,
                leaves_after: false,
            },
            Some(lift @ Lift::Click { at: Some(landed) }) => MousePlan {
                left_down: Some(false),
                cursor: CursorPlan::At(landed),
                hit: HitPlan::AtCursor,
                leaves_after: lift.is_a_finger_tap(),
            },
            Some(Lift::Click { at: None }) | None => MousePlan {
                left_down: Some(false),
                cursor: CursorPlan::Follow,
                hit: HitPlan::AtCursor,
                leaves_after: false,
            },
        },
        TouchPhase::Cancelled => MousePlan {
            left_down: Some(false),
            cursor: CursorPlan::Leave,
            hit: HitPlan::Nowhere,
            leaves_after: false,
        },
    }
}

// System UI font (San Francisco)

/// Leading `system-ui` family name for iOS (resolved via system font paths since CoreText's
/// `AvailableFonts` omits hidden `.SFUI-*` faces).
pub const SYSTEM_FONT_FAMILY: &str = "System Font";

/// Where the system UI font's file has been, when CoreText does not name it: an iPhone's own font directory and the
/// Mac's (a Simulator process reads the host's `/System`). The exact path is read from CoreText first.
pub static SYSTEM_UI_FONT_FILES: &[&str] = &[
    "/System/Library/Fonts/Core/SFUI.ttf",
    "/System/Library/Fonts/SFNS.ttf",
];

/// The first of `candidates` that `readable` accepts.
#[must_use]
pub fn first_readable<'a>(candidates: &[&'a str], readable: impl Fn(&str) -> bool) -> Option<&'a str> {
    candidates.iter().copied().find(|path| readable(path))
}

/// The path in the buffer `CFURLGetFileSystemRepresentation` filled: what comes before the NUL, when it is text.
#[must_use]
pub fn path_from_c_buffer(buffer: &[u8]) -> Option<String> {
    let end = buffer.iter().position(|b| *b == 0).unwrap_or(buffer.len());
    if end == 0 {
        return None;
    }
    String::from_utf8(buffer[..end].to_vec()).ok()
}

/// The value VoiceOver reads for `element` (`accessibilityValue`): what it holds, then the phrase of its states
/// (`A11yElement::state_word`). UIKit has no checked flag, only the `Selected` trait ([`selected_trait`]), and no third state at all:
/// a box with some of what it covers checked, an expanded row, a read only field say their words in the value, after what the
/// element holds.
#[cfg(feature = "a11y")]
#[must_use]
pub fn element_value(element: &azul_layout::managers::a11y_snapshot::A11yElement) -> Option<std::borrow::Cow<'_, str>> {
    match (element.value.as_deref(), element.state_word.as_deref()) {
        (Some(held), Some(states)) => Some(std::borrow::Cow::Owned(format!("{held}, {states}"))),
        (Some(only), None) | (None, Some(only)) => Some(std::borrow::Cow::Borrowed(only)),
        (None, None) => None,
    }
}

/// Whether `element` takes the `Selected` trait: a row, a tab or an option that is selected, and the one trait UIKit has for a checked
/// box. A mixed box is not selected: its value says what it is ([`element_value`]).
#[cfg(feature = "a11y")]
#[must_use]
pub fn selected_trait(element: &azul_layout::managers::a11y_snapshot::A11yElement) -> bool {
    element.is_checked() || element.selected
}

/// Which of the elements VoiceOver knows goes on as each element of the page as it is now: for each one of `now` its place in `before`.
///
/// VoiceOver keeps its place on an object, not on a description: a page that made all its elements new threw the reader back to the top
/// after every tick of a clock. An element goes on where it is certainly the same thing, else VoiceOver looks for its place anew: the
/// next double tap must never press the button of another row.
///
/// - A name that only one element of its kind has, in both pages: that element.
/// - A name that several have ("Remove" in every row): the one after the same landmark (the nearest name before it that only one element
///   has: the file of the row), when as many of them stand there as before. An element without a name also keeps its node.
/// - A name whose numbers changed ("2 new messages"): the element between the same two neighbours.
#[cfg(feature = "a11y")]
#[must_use]
pub fn elements_that_go_on(
    before: &[azul_layout::managers::a11y_snapshot::A11yElement],
    now: &[azul_layout::managers::a11y_snapshot::A11yElement],
) -> Vec<Option<usize>> {
    use std::collections::HashMap;

    use azul_core::dom::AccessibilityRole;
    use azul_layout::managers::a11y_snapshot::A11yElement;

    type Name<'a> = (AccessibilityRole, &'a str);

    fn name(e: &A11yElement) -> Name<'_> {
        (e.role, e.label.as_str())
    }
    fn count(elements: &[A11yElement]) -> HashMap<Name<'_>, usize> {
        let mut names = HashMap::new();
        for element in elements {
            *names.entry(name(element)).or_default() += 1;
        }
        names
    }
    /// The elements of each name, `own` being how many each name has; the ones of a name that is not the only one in both pages by their
    /// landmark. A name with a number that is not in the other page ("3 minutes ago") is no landmark: it may be the same thing later.
    fn groups<'a>(
        elements: &'a [A11yElement],
        own: &HashMap<Name<'_>, usize>,
        other: &HashMap<Name<'_>, usize>,
    ) -> HashMap<(Name<'a>, Option<Name<'a>>), Vec<usize>> {
        let mut groups: HashMap<_, Vec<usize>> = HashMap::new();
        let mut landmark = None;
        for (i, name) in elements.iter().map(name).enumerate() {
            let only_one = !name.1.is_empty() && own.get(&name) == Some(&1);
            let in_both = only_one && other.get(&name) == Some(&1);
            groups.entry((name, if in_both { None } else { landmark })).or_default().push(i);
            if in_both || only_one && !name.1.contains(|c: char| c.is_ascii_digit()) {
                landmark = Some(name);
            }
        }
        groups
    }

    let (names_before, names_now) = (count(before), count(now));
    let groups_before = groups(before, &names_before, &names_now);
    // the ones found by their names
    let mut found: Vec<Option<usize>> = vec![None; now.len()];
    for (key, new) in groups(now, &names_now, &names_before) {
        let Some(old) = groups_before.get(&key).filter(|old| old.len() == new.len()) else {
            continue;
        };
        for (i, j) in old.iter().copied().zip(new) {
            let same_node = (before[i].dom_id, before[i].node_id) == (now[j].dom_id, now[j].node_id);
            if same_node || !now[j].label.is_empty() {
                found[j] = Some(i);
            }
        }
    }

    // the ones between two of those
    let mut goes_on = found.clone();
    let mut free = vec![true; before.len()];
    found.iter().flatten().for_each(|i| free[*i] = false);
    for j in (0..now.len()).filter(|j| found[*j].is_none()) {
        let after_the_previous = j.checked_sub(1).map_or(Some(0), |previous| found[previous].map(|i| i + 1));
        let between = after_the_previous.filter(|i| match found.get(j + 1) {
            Some(next) => *next == Some(i + 1),
            None => i + 1 == before.len(),
        });
        goes_on[j] = between
            .filter(|i| free[*i] && before[*i].role == now[j].role && same_but_for_numbers(&before[*i].label, &now[j].label));
    }
    goes_on
}

/// Whether two names say the same with other numbers.
#[cfg(feature = "a11y")]
fn same_but_for_numbers(a: &str, b: &str) -> bool {
    let words = |s: &str| s.chars().filter(|c| !c.is_ascii_digit()).collect::<String>();
    a != b && words(a) == words(b)
}

/// Whether VoiceOver has to look again: other elements than before, another order, or one that goes on says something else or is
/// somewhere else (a slider's new value, a scrolled row).
#[cfg(feature = "a11y")]
#[must_use]
pub fn elements_changed(
    before: &[azul_layout::managers::a11y_snapshot::A11yElement],
    now: &[azul_layout::managers::a11y_snapshot::A11yElement],
    goes_on: &[Option<usize>],
) -> bool {
    let same = |j: usize| {
        let (old, new) = (&before[j], &now[j]);
        old.label == new.label
            && old.description == new.description
            && element_value(old) == element_value(new)
            && selected_trait(old) == selected_trait(new)
            && old.disabled == new.disabled
            && old.role == new.role
            && old.bounds == new.bounds
    };
    now.len() != before.len() || (0..now.len()).any(|j| goes_on.get(j) != Some(&Some(j)) || !same(j))
}

/// What UIKit asks a text field about its keyboard (`UITextInputTraits`), as the numbers of its enums.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyboardTraits {
    /// `UIKeyboardType`.
    pub keyboard: i64,
    /// `UIReturnKeyType`.
    pub return_key: i64,
    /// `isSecureTextEntry`.
    pub secure: bool,
    /// `UITextAutocapitalizationType`.
    pub capitals: i64,
    /// `UITextAutocorrectionType`, and the spelling check with it.
    pub correction: i64,
}

/// The keyboard of a field for `purpose`; `many_lines`: Enter is a new line in it.
#[must_use]
pub const fn keyboard_traits(purpose: azul_layout::form::InputPurpose, many_lines: bool) -> KeyboardTraits {
    use azul_layout::form::InputPurpose as P;

    const DEFAULT: i64 = 0;
    const NO: i64 = 1;
    const SENTENCES: i64 = 2;
    let (keyboard, return_key) = match purpose {
        P::Text | P::Password => (0, 9),
        // NumbersAndPunctuation, as Safari: the pad has neither a minus nor a return key
        P::Number => (2, 9),
        P::Decimal => (8, 9),
        P::Phone => (5, 9),
        P::Email => (7, 4),
        P::Url => (3, 1),
        P::Search => (0, 6),
    };
    let text = matches!(purpose, P::Text);
    KeyboardTraits {
        keyboard,
        return_key: if many_lines { DEFAULT } else { return_key },
        secure: matches!(purpose, P::Password),
        capitals: if text && many_lines { SENTENCES } else { DEFAULT },
        correction: if matches!(purpose, P::Text | P::Search) { DEFAULT } else { NO },
    }
}

/// `text` after `typed` took the place of the bytes `from..to`: what the keyboard believes the field holds.
#[must_use]
pub fn text_with(text: &str, (from, to): (usize, usize), typed: &str) -> Option<String> {
    let (head, tail) = (text.get(..from)?, text.get(to..)?);
    Some([head, typed, tail].concat())
}

/// Whether a pan from the left edge, let go `moved` points to the right of where it began with `speed` points a second on a view
/// `width` points wide, is the back swipe: a flick, or a third of the way without a push back. A finger that returns to the edge has
/// changed its mind.
#[must_use]
pub fn edge_pan_goes_back(moved: f64, speed: f64, width: f64) -> bool {
    const FLICK: f64 = 300.0;
    let far = moved >= width / 3.0 && speed > -FLICK;
    moved > 10.0 && (far || speed >= FLICK)
}

#[cfg(test)]
#[path = "ios_logic_test.rs"]
mod ios_logic_test;
