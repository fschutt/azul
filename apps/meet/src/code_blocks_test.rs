//! The blocks of a safety code and of safety words, and the layout model: no block is cut and no
//! block runs over the edge of the narrowest phone window.

use super::*;

/// A code of version 2 as `azlin-room-core` shows it: 13 groups of four.
const CODE_V2: &str = "000g 40r4 0m30 e209 185g r38e 1w81 24gk 2gah c5rr 34d1 p70x 3rfg";
/// A code of version 1: four groups of five digits.
const CODE_V1: &str = "05881 39114 50072 66310";
/// The widths of the phone windows of the e2e presets, in dp: the narrowest is 411.
const PHONES: [f32; 3] = [360.0, 411.0, 412.0];
/// The padding of a page on each side, in dp.
const PAGE_SIDE: f32 = 16.0;
/// What a member's row keeps for the avatar, its margin and the button at its end, in dp.
const ROW_FIXED: f32 = 32.0 + 8.0 + 112.0;

fn widths_of(blocks: &[String], rem: f32) -> Vec<f32> {
    blocks.iter().map(|b| mono_px(b.chars().count(), rem)).collect()
}

#[test]
fn a_code_of_version_2_is_13_blocks_of_four_and_one_of_version_1_is_4_of_five() {
    let v2 = blocks_of_code(CODE_V2);
    assert_eq!(v2.len(), 13);
    assert!(v2.iter().all(|b| b.chars().count() == 4), "{v2:?}");
    assert_eq!(v2.concat().len(), 52, "256 bits in five-bit characters");
    let v1 = blocks_of_code(CODE_V1);
    assert_eq!(v1.len(), 4);
    assert!(v1.iter().all(|b| b.chars().count() == 5), "{v1:?}");
    assert!(blocks_of_code("").is_empty());
}

#[test]
fn the_code_an_identity_shows_is_the_blocks_of_its_groups() {
    let me = crate::crypto::Identity::generate().expect("an identity");
    let code = me.safety_code();
    let blocks = blocks_of_code(&code);
    assert_eq!(blocks.len(), 13, "{code}");
    assert_eq!(blocks.join(" "), code, "the blocks give the code back");
}

#[test]
fn blocks_wrap_between_groups_and_a_line_never_runs_over() {
    // Thirteen blocks of 100 px in a line of 350 px: three to a line, the last line holds one.
    assert_eq!(rows(&[100.0; 13], 350.0), vec![3, 3, 3, 3, 1]);
    // A block as wide as the line stands alone.
    assert_eq!(rows(&[300.0, 300.0], 300.0), vec![1, 1]);
    // A block wider than the line is the one overflow.
    assert!(overflows(&[500.0, 10.0], 100.0));
    assert_eq!(rows(&[500.0, 10.0], 100.0), vec![1, 1]);
    assert!(!overflows(&[100.0; 13], 100.0));
    assert!(rows(&[], 100.0).is_empty());
}

#[test]
fn every_line_of_a_code_fits_at_the_phone_widths_of_the_presets() {
    for window in PHONES {
        // The page of this device's own code: a column of at most 360 dp inside the page padding.
        let own_line = (window - 2.0 * PAGE_SIDE).min(360.0);
        // A member's row: the name column is what is left of the window.
        let row_line = window - 2.0 * PAGE_SIDE - ROW_FIXED;
        for (code, rem, line) in [
            (CODE_V2, OWN_REM, own_line),
            (CODE_V2, ROW_REM, row_line),
            (CODE_V1, OWN_REM, own_line),
            (CODE_V1, ROW_REM, row_line),
        ] {
            let widths = widths_of(&blocks_of_code(code), rem);
            assert!(!overflows(&widths, line), "{window} dp, {rem} rem, a line of {line} dp");
            let per_line = rows(&widths, line);
            assert_eq!(per_line.iter().sum::<usize>(), widths.len(), "every block has a line");
            let mut at = 0usize;
            for count in per_line {
                let used: f32 = widths[at..at + count].iter().sum::<f32>() + GAP_PX * (count as f32 - 1.0);
                assert!(used <= line, "{window} dp: a line of {count} blocks is {used} dp in {line} dp");
                at += count;
            }
        }
    }
}

#[test]
fn the_code_of_a_row_takes_few_lines_at_411_dp() {
    let line = 411.0 - 2.0 * PAGE_SIDE - ROW_FIXED;
    let widths = widths_of(&blocks_of_code(CODE_V2), ROW_REM);
    let lines = rows(&widths, line).len();
    assert!((2..=4).contains(&lines), "{lines} lines in {line} dp");
}

#[test]
fn the_style_is_the_one_the_model_measures() {
    let container = container_css();
    assert!(container.contains("flex-wrap: wrap"), "{container}");
    assert!(container.contains(&format!("gap: {GAP_PX}px")), "{container}");
    assert!(container.contains("user-select: text"), "{container}");
    let block = block_css(ROW_REM, false);
    assert!(block.contains("font-family: monospace"), "{block}");
    assert!(block.contains("white-space: nowrap"), "{block}");
    assert!(block.contains("user-select: text"), "{block}");
    assert!(block.contains(&format!("font-size: {ROW_REM}rem")), "{block}");
    assert!(!block.contains("bold"), "{block}");
    assert!(block_css(OWN_REM, true).contains("font-weight: bold"));
}

#[test]
fn safety_words_are_blocks_of_four_that_part_between_blocks_only() {
    let words = "maple orbit quill salmon acorn actor adobe agent alarm album alder alpha amber anchor angle apple";
    let blocks = blocks_of_words(words);
    assert_eq!(blocks.len(), 4);
    for block in &blocks {
        assert_eq!(block.matches(NO_BREAK).count(), 3, "{block:?}");
        assert!(!block.contains(' '), "{block:?}");
    }
    let text = words_text(words);
    assert_eq!(text.split(' ').count(), 4, "plain spaces between the blocks only");
    assert_eq!(text.replace(NO_BREAK, " "), words, "the words are the same");
    // Four words, as a version 1 peer shows them: one block.
    assert_eq!(blocks_of_words("maple orbit quill salmon").len(), 1);
    assert!(blocks_of_words("").is_empty());
}

#[test]
fn the_widest_block_of_four_words_fits_a_phone() {
    let mut longest: Vec<usize> = crate::direct::WORDS.iter().map(|w| w.len()).collect();
    longest.sort_unstable();
    let chars: usize = longest.iter().rev().take(WORDS_PER_BLOCK).sum::<usize>() + (WORDS_PER_BLOCK - 1);
    for window in PHONES {
        let widest = word_px(chars, 0.875);
        assert!(widest <= window - 2.0 * PAGE_SIDE, "{chars} characters are {widest} dp in a window of {window} dp");
    }
}
