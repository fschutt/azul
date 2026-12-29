//! Line break opportunities (UAX 14 with CSS word-break and line-break) and the cursor that walks them.

use std::{
    cmp::Ordering,
    collections::{
        hash_map::{DefaultHasher, HashMap},
        BTreeSet, HashSet,
    },
    hash::{Hash, Hasher},
    mem::discriminant,
    num::NonZeroUsize,
    sync::{Arc, Mutex},
};
use azul_core::{
    dom::NodeId,
    geom::{LogicalPosition, LogicalRect, LogicalSize},
    resources::ImageRef,
    selection::{CursorAffinity, SelectionRange, TextCursor},
    ui_solver::GlyphInstance,
};
use azul_css::{
    corety::LayoutDebugMessage,
    props::{basic::ColorU, style::StyleBackgroundContent},
};
#[cfg(feature = "text_layout_hyphenation")]
use hyphenation::{Hyphenator, Language as HyphenationLanguage, Load, Standard};
use rust_fontconfig::{
    FcFontCache, FcPattern, FcStretch, FcWeight, FontId, PatternMatch, UnicodeRange,
};
use smallvec::{smallvec, SmallVec};
use unicode_bidi::{BidiInfo, Level, TextSource};
use unicode_segmentation::UnicodeSegmentation;
use crate::text3::script::{script_to_language, Language, Script};
#[allow(clippy::wildcard_imports)]
// the text layout cache's items, re-exported from the sibling modules by mod.rs
use super::*;

// +spec:inline-block:6e7dd9 - Non-tailorable Unicode line breaking controls take precedence over
// atomic inline rules (CSS-TEXT-3 recent changes, issue 8972)

pub(super) const fn is_break_suppressing_control(ch: char) -> bool {
    matches!(
        ch,
        '\u{200D}' | // ZERO WIDTH JOINER
        '\u{2060}' | // WORD JOINER
        '\u{FEFF}' // ZERO WIDTH NO-BREAK SPACE
    )
}

/// The no-break spaces and the no-break hyphen (UAX 14, class GL): what stands on their two sides stays on one line.
const fn is_no_break_glue(ch: char) -> bool {
    matches!(
        ch,
        '\u{00A0}' | // NO-BREAK SPACE
        '\u{2007}' | // FIGURE SPACE
        '\u{2011}' | // NON-BREAKING HYPHEN
        '\u{202F}' // NARROW NO-BREAK SPACE
    )
}

/// Whether a sign that holds a line together stands between the two letters `prev` and `next`. It holds whatever they are, a
/// Chinese one as well as a Latin one (UAX 14, LB8a, LB9, LB11, LB12 and LB12a).
///
/// A space and a forced break beside the sign keep their break: the line breakers end a unit before a space, which a line's end
/// takes away, and a line may end after one. A hyphen may end a line before a no-break space too (LB12a).
fn is_held_by_a_no_break_sign(prev: &ShapedItem, next: &ShapedItem) -> bool {
    let left = prev.as_cluster().and_then(|c| c.text().chars().next_back());
    let right = next.as_cluster().and_then(|c| c.text().chars().next());
    let (Some(left), Some(right)) = (left, right) else {
        return false;
    };
    // `is_whitespace` counts the no-break spaces in.
    let keeps_its_break =
        |ch: char| !is_no_break_glue(ch) && (ch.is_whitespace() || is_break_forcing_control(ch));
    if keeps_its_break(left) || keeps_its_break(right) {
        return false;
    }
    is_break_suppressing_control(left)
        || is_no_break_glue(left)
        || is_break_suppressing_control(right)
        || (is_no_break_glue(right) && !matches!(left, '-' | '\u{2010}' | '\u{00AD}'))
}

pub(super) const fn is_break_forcing_control(ch: char) -> bool {
    matches!(
        ch,
        '\u{200B}' | // ZERO WIDTH SPACE (already handled but included for completeness)
        '\u{2028}' | // LINE SEPARATOR
        '\u{2029}' // PARAGRAPH SEPARATOR
    )
}

// +spec:line-breaking:495247 - CJK/syllabic writing systems allow breaks between typographic letter
// units with varying strictness §5.2 word-break: determines if a character is CJK ideograph/kana
pub(super) const fn is_cjk_character(ch: char) -> bool {
    let cp = ch as u32;
    matches!(cp,
        // CJK Unified Ideographs
        0x4E00..=0x9FFF |
        // CJK Unified Ideographs Extension A
        0x3400..=0x4DBF |
        // CJK Unified Ideographs Extension B
        0x20000..=0x2A6DF |
        // CJK Compatibility Ideographs
        0xF900..=0xFAFF |
        // Hiragana
        0x3040..=0x309F |
        // Katakana
        0x30A0..=0x30FF |
        // Katakana Phonetic Extensions
        0x31F0..=0x31FF |
        // CJK Symbols and Punctuation
        0x3000..=0x303F |
        // Halfwidth and Fullwidth Forms
        0xFF00..=0xFFEF |
        // Hangul Syllables
        0xAC00..=0xD7AF
    )
}

// §5.2 word-break: checks if a cluster contains CJK characters
pub(super) const fn is_cjk_cluster(cluster: &ShapedCluster) -> bool {
    cluster.flags.has(ClusterFlags::HAS_CJK)
}

/// Whether `cluster` is a soft hyphen (U+00AD).
///
/// A soft hyphen is a place its word may break, and a word that holds one
/// breaks only at its soft hyphens: the dictionary's breaks of it are
/// ignored.
pub(super) const fn is_soft_hyphen(cluster: &ShapedCluster) -> bool {
    cluster.flags.has(ClusterFlags::SOFT_HYPHEN_START)
}

// +spec:line-breaking:e1fc9d - word-break normal/break-all/keep-all break opportunity rules
// +spec:line-breaking:73d5fe - word-break break-point determination for CJK and Latin text
// +spec:line-breaking:31ef1a - word-break property controls soft wrap opportunities between letters
// (NU/AL/AI/ID classes as letter units) +spec:line-breaking:798252 - word-break property affects
// break opportunities (normal/break-all/keep-all) +spec:line-breaking:8fed57 - word-break:
// break-all treats all clusters as break opportunities, keep-all suppresses CJK breaks
// +spec:line-breaking:e2b374 - word-break: normal (only at separators) vs break-all (between all
// letters incl. Ethiopic) +spec:overflow:53a97f - word-break (normal/break-all/keep-all) and
// line-break strictness rules +spec:line-breaking:1c830a - word-break: normal/break-all/keep-all
// break opportunity rules §5.2 word-break property: break opportunity logic
// +spec:line-breaking:a75147 - word-break property: normal (CJK breaks), break-all (every cluster),
// keep-all (suppress CJK breaks) +spec:line-breaking:65ab41 - word-break: normal/break-all/keep-all
// break opportunity rules +spec:line-breaking:7eca16 - U+200B ZERO WIDTH SPACE is always a break
// opportunity, even with keep-all
pub(crate) fn is_break_opportunity_with_word_break(
    item: &ShapedItem,
    word_break: WordBreak,
    hyphens: Hyphens,
) -> bool {
    // No-break spaces (UAX#14 class GL/WJ) are word separators for word-spacing
    // purposes but must NOT offer a soft-wrap opportunity. This is the segmentation
    // path used by BreakCursor::peek_next_unit, so it must suppress them the same way
    // the dedicated is_break_opportunity() does; otherwise "10\u{00A0}km" wrongly wraps.
    if let ShapedItem::Cluster(c) = item {
        if c.flags.has(ClusterFlags::NO_BREAK_SPACE) {
            return false;
        }
    }
    // Break after spaces or explicit break items (always, regardless of word-break).
    if is_word_separator(item) {
        return true;
    }
    if let ShapedItem::Break { .. } = item {
        return true;
    }
    // +spec:line-breaking:432d5b - hyphens property controls soft wrap opportunities via
    // hyphenation +spec:line-breaking:5a32a1 - soft hyphen (U+00AD) creates break opportunity;
    // glyph styled per surrounding text properties U+200B ZERO WIDTH SPACE is always a soft
    // wrap opportunity regardless of word-break. This allows authors to mark explicit wrap
    // points (e.g. with <wbr> or &#x200B;) even when using word-break: keep-all to suppress
    // other breaks.
    if is_zero_width_space(item) {
        return true;
    }
    // only when hyphens != none. With hyphens:none, soft hyphens do not create break points.
    if hyphens != Hyphens::None && item.as_cluster().is_some_and(is_soft_hyphen) {
        return true;
    }

    // +spec:line-breaking:05e09a - U+002D HYPHEN-MINUS / U+2010 HYPHEN always create a
    // soft-wrap opportunity AFTER them (UAX#14 class HY/BA), independent of the hyphens
    // property (they are NOT hyphenation opportunities — no extra glyph is inserted).
    // U+002F SOLIDUS (UAX#14 class SY) may offer one after it too. Whether the
    // line breaks after them, and never before, is `is_soft_wrap_between`'s.
    if let ShapedItem::Cluster(c) = item {
        if c.flags.has(ClusterFlags::ENDS_BREAKABLE) {
            return true;
        }
    }

    // +spec:line-breaking:2bbda0 - word-break does not affect soft wrap opportunities around
    // punctuation
    match word_break {
        WordBreak::Normal => {
            // CJK characters are implicit break opportunities in normal mode.
            if let ShapedItem::Cluster(c) = item {
                if is_cjk_cluster(c) {
                    return true;
                }
            }
        }
        WordBreak::BreakAll => {
            // Every typographic letter unit is a break opportunity.
            if let ShapedItem::Cluster(_) = item {
                return true;
            }
        }
        WordBreak::KeepAll => {
            // +spec:line-breaking:aa3044 - keep-all suppresses CJK (incl. Korean) inter-character
            // breaks Only break at spaces/hyphens (already handled above).
        }
    }
    false
}

/// Whether a line may break between `prev` and `next`, two items next to
/// each other in a paragraph; `before` is the item before `prev`, if any.
///
/// The one rule of soft wrap opportunities both line breakers and the
/// intrinsic sizes keep: the greedy breaker ends its units there, the
/// balanced one puts a penalty there. An item that breaks on both its sides
/// (`breaks_around`) offers a break after it, and one before it unless a
/// joiner or the `line-break` strictness keeps it with the item before. A
/// no-break space and a joiner hold before any of that
/// (`is_held_by_a_no_break_sign`), but not under `line-break: anywhere`. A
/// hyphen or a solidus offers a break after it only, by the rules of
/// `breaks_after_hyphen_or_solidus`. A soft hyphen is none here: it is a
/// break inside its word, where a hyphen ends the line, and the word's
/// hyphenation breaks hold it (`hyphenation_splits`).
pub(crate) fn is_soft_wrap_between(
    before: Option<&ShapedItem>,
    prev: &ShapedItem,
    next: &ShapedItem,
    word_break: WordBreak,
    line_break: LineBreakStrictness,
) -> bool {
    if line_break != LineBreakStrictness::Anywhere && is_held_by_a_no_break_sign(prev, next) {
        return false;
    }
    if breaks_around(prev, word_break)
        || (word_break == WordBreak::BreakAll && matches!(prev, ShapedItem::Cluster(_)))
    {
        return true;
    }
    let prev_text = prev.as_cluster().map_or("", ShapedCluster::text);
    let first = next.as_cluster().and_then(|c| c.text().chars().next());
    if prev_text
        .chars()
        .next_back()
        .is_some_and(is_break_suppressing_control)
        || first.is_some_and(is_break_suppressing_control)
    {
        return false;
    }
    if breaks_around(next, word_break)
        && first.is_none_or(|ch| is_cjk_break_allowed_by_strictness(ch, None, line_break))
    {
        return true;
    }
    prev.as_cluster()
        .is_some_and(|c| c.flags.has(ClusterFlags::ENDS_BREAKABLE))
        && breaks_after_hyphen_or_solidus(before, prev_text, first)
}

/// Whether `item` is a soft wrap opportunity on both its sides: a space, a
/// forced break, a zero width space, a CJK ideograph, any letter with
/// `word-break: break-all`.
///
/// A hyphen and a solidus are one after them only, and a soft hyphen is
/// none: `Hyphens::None` keeps it out, the one item that setting decides.
pub(super) fn breaks_around(item: &ShapedItem, word_break: WordBreak) -> bool {
    !item
        .as_cluster()
        .is_some_and(|c| c.flags.has(ClusterFlags::ENDS_BREAKABLE))
        && is_break_opportunity_with_word_break(item, word_break, Hyphens::None)
}

/// Whether a line may break after the hyphen or solidus that ends
/// `prev_text`, before the character `next_first`; `before` is the item
/// before it.
///
/// A hyphen breaks after it (UAX 14), except a minus sign: a hyphen-minus
/// before a digit with no letter or digit in front of it keeps its number
/// whole ("-12"); between two words it breaks, "ab-12" as Chrome does. A
/// solidus breaks after it only before a character outside ASCII that is
/// no digit, as in Chrome: its line breaking table for ASCII text keeps
/// "and/or", a path and a URL whole, and its ICU rules keep "1/2" whole and
/// break "Ελλάδα/Κύπρος" after the solidus.
fn breaks_after_hyphen_or_solidus(
    before: Option<&ShapedItem>,
    prev_text: &str,
    next_first: Option<char>,
) -> bool {
    let mut chars = prev_text.chars();
    match chars.next_back() {
        Some('/') => next_first.is_some_and(|ch| !ch.is_ascii() && !ch.is_numeric()),
        Some('-') if next_first.is_some_and(char::is_numeric) => chars
            .next_back()
            .or_else(|| {
                before
                    .and_then(ShapedItem::as_cluster)
                    .and_then(|c| c.text().chars().next_back())
            })
            .is_some_and(char::is_alphanumeric),
        _ => true,
    }
}

// +spec:line-breaking:db0289 - line-break strictness: anywhere allows soft wrap around every
// typographic character unit +spec:line-breaking:7d242b - line-break strictness levels:
// loose/normal/strict/anywhere with CJK punctuation rules +spec:line-breaking:67bfe8 - line-break
// strictness (auto/loose/normal/strict/anywhere) controls CSS Text Level 3 §5.3: Determines whether
// a break opportunity before a character is allowed based on the line-break strictness level. The
// spec defines:
// - strict: forbids breaks before small kana (class CJ), CJK hyphens, and certain punctuation
// - normal: allows breaks before small kana (CJ); allows CJK hyphen breaks for CJK writing systems
// - loose: additionally allows breaks before hyphens U+2010/U+2013 after ID-class chars
// - anywhere: allows soft wrap around every typographic character unit
#[allow(clippy::match_same_arms)] // enum/value mapping/dispatch table: one arm per input variant
                                  // (or cross-type bindings that can't merge)
pub(super) const fn is_cjk_break_allowed_by_strictness(
    ch: char,
    _prev_ch: Option<char>,
    strictness: LineBreakStrictness,
) -> bool {
    match strictness {
        LineBreakStrictness::Anywhere => true,
        LineBreakStrictness::Loose => {
            // Loose allows breaks before hyphens U+2010, U+2013 when preceded by ID-class chars
            // Also allows breaks before small kana (CJ class) and CJK hyphens
            true
        }
        LineBreakStrictness::Normal | LineBreakStrictness::Auto => {
            // Normal forbids breaks before hyphens U+2010/U+2013 for non-CJK text
            // but allows breaks before small kana (CJ) and CJK hyphen-like chars
            // (〜 U+301C, ゠ U+30A0) for CJK writing systems
            match ch {
                '\u{2010}' | '\u{2013}' => false, // hyphens forbidden in normal
                _ => true,
            }
        }
        LineBreakStrictness::Strict => {
            // Strict forbids breaks before:
            // - Small kana and prolonged sound mark (Unicode line break class CJ)
            // - CJK hyphen-like characters: 〜 U+301C, ゠ U+30A0
            // - Hyphens: ‐ U+2010, – U+2013
            match ch {
                '\u{301C}' | '\u{30A0}' => false, // CJK hyphen-like
                '\u{2010}' | '\u{2013}' => false, // hyphens
                c if is_small_kana(c) => false,
                _ => true,
            }
        }
    }
}

/// Returns true if the character is a Japanese small kana or Katakana-Hiragana prolonged sound mark
/// (Unicode line break class CJ). These are forbidden break points in strict line breaking.
pub(super) const fn is_small_kana(ch: char) -> bool {
    matches!(
        ch,
        '\u{3041}' | // ぁ HIRAGANA LETTER SMALL A
        '\u{3043}' | // ぃ HIRAGANA LETTER SMALL I
        '\u{3045}' | // ぅ HIRAGANA LETTER SMALL U
        '\u{3047}' | // ぇ HIRAGANA LETTER SMALL E
        '\u{3049}' | // ぉ HIRAGANA LETTER SMALL O
        '\u{3063}' | // っ HIRAGANA LETTER SMALL TU
        '\u{3083}' | // ゃ HIRAGANA LETTER SMALL YA
        '\u{3085}' | // ゅ HIRAGANA LETTER SMALL YU
        '\u{3087}' | // ょ HIRAGANA LETTER SMALL YO
        '\u{308E}' | // ゎ HIRAGANA LETTER SMALL WA
        '\u{3095}' | // ゕ HIRAGANA LETTER SMALL KA
        '\u{3096}' | // ゖ HIRAGANA LETTER SMALL KE
        '\u{30A1}' | // ァ KATAKANA LETTER SMALL A
        '\u{30A3}' | // ィ KATAKANA LETTER SMALL I
        '\u{30A5}' | // ゥ KATAKANA LETTER SMALL U
        '\u{30A7}' | // ェ KATAKANA LETTER SMALL E
        '\u{30A9}' | // ォ KATAKANA LETTER SMALL O
        '\u{30C3}' | // ッ KATAKANA LETTER SMALL TU
        '\u{30E3}' | // ャ KATAKANA LETTER SMALL YA
        '\u{30E5}' | // ュ KATAKANA LETTER SMALL YU
        '\u{30E7}' | // ョ KATAKANA LETTER SMALL YO
        '\u{30EE}' | // ヮ KATAKANA LETTER SMALL WA
        '\u{30F5}' | // ヵ KATAKANA LETTER SMALL KA
        '\u{30F6}' | // ヶ KATAKANA LETTER SMALL KE
        '\u{30FC}' // ー KATAKANA-HIRAGANA PROLONGED SOUND MARK
    )
}

// for every typographic character unit, disregarding GL/WJ/ZWJ line breaking classes
// replaced element or other atomic inline for web-compat
pub(crate) fn is_break_opportunity(item: &ShapedItem) -> bool {
    // Per CSS Text 3 §5.1: "there is a soft wrap opportunity before and
    // after each replaced element or other atomic inline"
    if matches!(
        item,
        ShapedItem::Object { .. } | ShapedItem::CombinedBlock { .. }
    ) {
        return true;
    }
    // over atomic inline rules: break-forcing controls (ZWSP, LS, PS) create break opportunities
    // even adjacent to atomic inlines, while break-suppressing controls (WJ, ZWJ, ZWNBSP)
    // prevent breaks
    if let ShapedItem::Cluster(c) = item {
        // ZW (zero-width space U+200B) is always a break opportunity
        if c.text().contains('\u{200B}') {
            return true;
        }
        // Break-forcing Unicode controls (LS, PS) create break opportunities
        if c.text().chars().any(is_break_forcing_control) {
            return true;
        }
        // WJ (word joiner U+2060), ZWJ (U+200D), and GL (NBSP U+00A0) suppress breaks
        if c.text()
            .chars()
            .any(|ch| matches!(ch, '\u{2060}' | '\u{200D}' | '\u{00A0}'))
        {
            return false;
        }
        // +spec:line-breaking:05e09a - U+002D/U+2010 always create soft wrap opportunities
        // regardless of hyphens property are always visible and create a soft wrap
        // opportunity after them, but are NOT hyphenation opportunities (no extra glyph is
        // inserted at the break).
        if c.text().ends_with('\u{002D}') || c.text().ends_with('\u{2010}') {
            return true;
        }
    }
    is_break_opportunity_with_word_break(item, WordBreak::Normal, Hyphens::Manual)
}

/// Where a [`BreakCursor`] stands in its items, owned: the next item, and
/// the word it is in when a line broke one there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BreakPosition {
    /// The index of the next item.
    pub next_item_index: usize,
    /// The word that item is in ([`BreakCursor::word`]).
    pub word: Option<WordToBreak>,
}

/// A word that does not fit its line, and where it may be hyphenated.
///
/// It is looked for once, and its letters stay where they are: every line of
/// a word that fills a thousand lines begins at the cursor's next item and
/// goes on with the word's own breaks. So the rest of a word breaks where the
/// word does, not where the dictionary would break the rest as a word of its
/// own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WordToBreak {
    /// The index of the item after the word's last one.
    pub end: usize,
    /// The index of the item each hyphenation break is before, in order:
    /// the word's soft hyphens, or the dictionary's breaks. Those already
    /// behind the cursor are in it too.
    pub breaks: Arc<[usize]>,
}

// A cursor to manage the state of the line breaking process.
// `Clone` is used to take a cheap snapshot for the multi-column balancing dry run
// (measuring total line count without consuming the real cursor).
#[derive(Debug, Clone)]
pub struct BreakCursor<'a> {
    /// A reference to the complete list of shaped items.
    pub items: &'a [ShapedItem],
    /// The index of the next item to be processed from the `items` slice.
    pub next_item_index: usize,
    /// The word the next item is in, once a line was too short for it: until
    /// its last item is consumed.
    pub word: Option<WordToBreak>,
    // §5.2 word-break property stored on cursor
    pub word_break: WordBreak,
    pub hyphens: Hyphens,
    pub line_break: LineBreakStrictness,
}

impl<'a> BreakCursor<'a> {
    #[must_use]
    pub fn new(items: &'a [ShapedItem]) -> Self {
        Self::with_word_break(items, WordBreak::Normal)
    }

    #[must_use]
    pub fn with_word_break(items: &'a [ShapedItem], word_break: WordBreak) -> Self {
        Self {
            items,
            next_item_index: 0,
            word: None,
            word_break,
            hyphens: Hyphens::default(),
            line_break: LineBreakStrictness::default(),
        }
    }

    /// A cursor over `items` that breaks them as `constraints` say, by their
    /// `word-break`, `hyphens` and `line-break`.
    ///
    /// Every line breaker of a paragraph starts here, its first layout and a
    /// relayout after an edit alike, so the lines of both follow the same
    /// style.
    #[must_use]
    pub const fn for_constraints(items: &'a [ShapedItem], constraints: &UnifiedConstraints) -> Self {
        Self {
            items,
            next_item_index: 0,
            word: None,
            word_break: constraints.word_break,
            hyphens: constraints.hyphenation,
            line_break: constraints.line_break,
        }
    }

    /// Where the cursor stands: what a line breaker restores to take back
    /// a line it broke.
    #[must_use]
    pub fn position(&self) -> BreakPosition {
        BreakPosition {
            next_item_index: self.next_item_index,
            word: self.word.clone(),
        }
    }

    /// Puts the cursor back where `position` says it stood.
    pub fn restore(&mut self, position: BreakPosition) {
        self.next_item_index = position.next_item_index;
        self.word = position.word;
    }

    /// Checks if the cursor is at the very beginning of the content stream.
    #[must_use]
    pub const fn is_at_start(&self) -> bool {
        self.next_item_index == 0
    }

    /// Consumes the cursor and returns all remaining items as a `Vec`.
    pub fn drain_remaining(&mut self) -> Vec<ShapedItem> {
        let remaining = self
            .items
            .get(self.next_item_index..)
            .unwrap_or(&[])
            .to_vec();
        self.word = None;
        self.next_item_index = self.items.len();
        remaining
    }

    /// Checks if all content has been processed.
    #[must_use]
    pub const fn is_done(&self) -> bool {
        self.next_item_index >= self.items.len()
    }

    /// Consumes a number of items from the cursor's stream.
    pub fn consume(&mut self, count: usize) {
        self.next_item_index += count;
        let next = self.next_item_index;
        self.word = self.word.take().filter(|word| next < word.end);
    }

    /// Where the next unit, `unit_len` items long, may be hyphenated (see
    /// [`WordToBreak::breaks`]). From here on it is the [`Self::word`] the
    /// cursor is in; one it is in already keeps its breaks.
    pub(super) fn word_to_break(
        &mut self,
        unit_len: usize,
        hyphenator: Option<&Standard>,
    ) -> Arc<[usize]> {
        let (items, hyphens, start) = (self.items, self.hyphens, self.next_item_index);
        let end = start + unit_len;
        let word = self.word.get_or_insert_with(|| WordToBreak {
            end,
            breaks: hyphenation_splits(&items[start..end], hyphens, hyphenator)
                .into_iter()
                .map(|split| start + split)
                .collect(),
        });
        Arc::clone(&word.breaks)
    }

    /// Looks ahead and returns the next "unbreakable" unit of content.
    /// This is typically a word (a series of non-space clusters) followed by a
    /// space, or just a single space if that's next.
    /// The definition of "unbreakable unit" depends on the word-break property.
    // a single typographic character unit (every character is a soft wrap opportunity), including
    // punctuation and preserved white spaces; currently handled via peek_next_single_item
    #[must_use]
    pub fn peek_next_unit(&self) -> Vec<ShapedItem> {
        // Only the items of the unit (one word) are cloned, never the rest of
        // the stream (that was O(N²) deep clones per paragraph once).
        self.upcoming()[..self.next_unit_len()].to_vec()
    }

    /// The items not consumed yet: the next unit is its first
    /// [`Self::next_unit_len`] items.
    #[must_use]
    pub fn upcoming(&self) -> &'a [ShapedItem] {
        let items = self.items;
        &items[self.next_item_index..]
    }

    /// How many items [`Self::peek_next_unit`] returns, without cloning one:
    /// the unit runs up to the next soft wrap opportunity, by the rule the
    /// balanced breaker keeps too (`is_soft_wrap_between`). The end of a word
    /// that a line was too short for is known ([`Self::word`]).
    #[must_use]
    pub fn next_unit_len(&self) -> usize {
        if let Some(word) = &self.word {
            return word.end - self.next_item_index;
        }
        let mut stream = self.upcoming().iter().peekable();
        let mut before = None;
        let mut len = 0;
        while let Some(item) = stream.next() {
            len += 1;
            let ends_here = stream.peek().is_none_or(|next| {
                is_soft_wrap_between(before, item, next, self.word_break, self.line_break)
            });
            if ends_here {
                break;
            }
            before = Some(item);
        }
        len
    }

    #[must_use]
    pub fn peek_next_single_item(&self) -> Vec<ShapedItem> {
        self.items
            .get(self.next_item_index)
            .cloned()
            .into_iter()
            .collect()
    }
}

/// Guards of the 2026-11-21 audit, area A8.
#[cfg(test)]
pub(super) mod audit_a8_tests {
    use azul_css::props::basic::FontRef;

    use super::*;

    /// `BreakCursor::peek_next_unit` before A8-17, kept as the reference.
    fn old_peek_next_unit(cursor: &BreakCursor<'_>) -> Vec<ShapedItem> {
        let mut unit = Vec::new();
        let mut stream = cursor.items[cursor.next_item_index..].iter().peekable();
        let mut before = None;
        while let Some(item) = stream.next() {
            unit.push(item.clone());
            let ends_here = stream.peek().is_none_or(|next| {
                is_soft_wrap_between(before, item, next, cursor.word_break, cursor.line_break)
            });
            if ends_here {
                break;
            }
            before = Some(item);
        }
        unit
    }

    /// Which words the cursor keeps the end of ([`BreakCursor::word`]).
    #[derive(Debug, Clone, Copy)]
    enum LookedAt {
        EveryWord,
        None,
    }

    /// The shaped items of `text` in the mock font (also `line_order`'s tests).
    pub(crate) fn shaped(text: &str) -> Vec<ShapedItem> {
        let fm: FontManager<FontRef> =
            FontManager::new(FcFontCache::default()).expect("a font manager");
        let selectors = vec![FontSelector {
            family: "Azul Mock Mono".to_string(),
            ..FontSelector::default()
        }];
        let key = FontChainKey::from_selectors(&selectors);
        let chain = resolve_chain_on_miss(&key, &fm.fc_cache, &fm.settings);
        let mut chains = HashMap::new();
        chains.insert(key.clone(), chain.clone());
        let mut resolved = crate::solver3::getters::ResolvedFontChains::default();
        resolved.chains.insert(FontChainKeyOrRef::Chain(key), chain);
        let loader = crate::text3::default::PathLoader::new();
        let failed = fm.load_missing_for_chains(&resolved, |bytes, index| {
            loader.load_font_shared(bytes, index)
        });
        assert!(failed.is_empty(), "premise: the mock face loads: {failed:?}");
        let content = vec![InlineContent::Text(StyledRun {
            text: Arc::from(text),
            style: Arc::new(StyleProperties {
                font_stack: FontStack::Stack(selectors),
                font_size_px: 20.0,
                ..StyleProperties::default()
            }),
            logical_start_byte: 0,
            source_node_id: None,
        })];
        let (_, items) = TextShapingCache::new()
            .shape_content(
                &content,
                &[],
                &UnifiedConstraints::default(),
                &chains,
                &fm.fc_cache,
                &fm.get_loaded_fonts(),
                &mut None,
            )
            .expect("the text shapes");
        items.as_ref().clone()
    }

    /// A8-17: at every step of a cursor walking generated paragraphs (words,
    /// spaces, hyphens, slashes, punctuation, runs of spaces), under every
    /// `word-break` and two `line-break`s, with the word's end kept and
    /// without, the unit the greedy breaker now measures and copies in place
    /// (`next_unit_len` items of `upcoming`) is the unit `peek_next_unit`
    /// cloned before.
    /// Mutation: count one item fewer in `next_unit_len` (break before the
    /// `ends_here` item) and it fails.
    #[test]
    fn the_unit_measured_in_place_is_the_unit_peeked_before() {
        let texts = [
            "Hauptstrasse",
            "Am Neckar 12",
            "well-known  street/lane, see: A.B. x",
            " leading and trailing  ",
            "a b c d e f g",
            "one-two-three four--five",
        ];
        let mut state = 0x2545_f491_4f6c_dd1d_u64;
        let mut next = |n: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state % n.max(1) as u64) as usize
        };
        for text in texts {
            let items = shaped(text);
            assert!(!items.is_empty(), "premise: {text:?} shapes");
            for word_break in [WordBreak::Normal, WordBreak::BreakAll, WordBreak::KeepAll] {
                for line_break in [LineBreakStrictness::Auto, LineBreakStrictness::Strict] {
                    for looked_at in [LookedAt::EveryWord, LookedAt::None] {
                        let mut cursor = BreakCursor::new(&items);
                        cursor.word_break = word_break;
                        cursor.line_break = line_break;
                        while !cursor.is_done() {
                            let want = old_peek_next_unit(&cursor);
                            let len = cursor.next_unit_len();
                            let got = &cursor.upcoming()[..len];
                            assert_eq!(got, &want[..], "{text:?} {word_break:?} {line_break:?}");
                            assert_eq!(cursor.peek_next_unit(), want);
                            match looked_at {
                                LookedAt::EveryWord => {
                                    let _ = cursor.word_to_break(len, None);
                                }
                                LookedAt::None => {}
                            }
                            cursor.consume(1 + next(len));
                        }
                    }
                }
            }
        }
    }
}
