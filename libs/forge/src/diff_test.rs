use super::*;

const PATCH: &str = "@@ -41,7 +41,10 @@ func (c *Client) Do() {\n-\tfor i := 0; i < maxRetries; i++ {\n+\tdelay := c.base\n+\tfor i := 0; i < maxRetries; i++ {\n+\t\tresp, err := c.send(ctx, r)\n \t\tif err == nil {\n \t\t\treturn resp, nil\n+\t\tdelay = jitter(delay)\n \t}\n";

fn kinds(p: &Parsed) -> Vec<RowKind> {
    p.rows.iter().map(|r| r.kind).collect()
}

#[test]
fn rows_get_the_numbers_of_the_old_and_the_new_file() {
    let p = parse_patch(PATCH);
    assert_eq!(
        kinds(&p),
        vec![
            RowKind::Hunk, RowKind::Delete, RowKind::Add, RowKind::Add, RowKind::Add, RowKind::Context,
            RowKind::Context, RowKind::Add, RowKind::Context,
        ]
    );
    let numbers: Vec<(Option<u32>, Option<u32>)> = p.rows.iter().map(|r| (r.old, r.new)).collect();
    assert_eq!(
        numbers,
        vec![
            (None, None), (Some(41), None), (None, Some(41)), (None, Some(42)), (None, Some(43)),
            (Some(42), Some(44)), (Some(43), Some(45)), (None, Some(46)), (Some(44), Some(47)),
        ]
    );
    assert_eq!(p.rows[1].text, "\tfor i := 0; i < maxRetries; i++ {", "the marker is dropped, the tab stays");
    assert_eq!(p.counts(), (4, 1));
    assert!(!p.cut);
}

#[test]
fn a_new_file_starts_at_one_on_the_new_side_only() {
    let p = parse_patch("@@ -0,0 +1,3 @@\n+package internal\n+\n+const maxDelay = 30\n");
    assert_eq!(p.rows.len(), 4);
    assert_eq!(p.rows[1].new, Some(1));
    assert_eq!(p.rows[3].new, Some(3));
    assert!(p.rows.iter().all(|r| r.old.is_none()));
    assert_eq!(p.counts(), (3, 0));
}

#[test]
fn several_hunks_restart_their_numbers() {
    let p = parse_patch("@@ -1,2 +1,2 @@\n a\n-b\n+c\n@@ -50,1 +60,1 @@\n-x\n+y\n");
    let second_hunk = p.rows.iter().position(|r| r.kind == RowKind::Hunk && r.text.contains("-50")).expect("second hunk");
    assert_eq!(p.rows[second_hunk + 1].old, Some(50));
    assert_eq!(p.rows[second_hunk + 2].new, Some(60));
}

#[test]
fn a_header_with_no_counts_is_read_by_its_start() {
    assert_eq!(hunk_starts("@@ -5 +7 @@ fn x"), Some((5, 7)));
    assert_eq!(hunk_starts("@@ -5,3 +7,9 @@"), Some((5, 7)));
    assert_eq!(hunk_starts("@@ -0,0 +1 @@"), Some((0, 1)));
    assert_eq!(hunk_starts("@@ nonsense @@"), None);
    assert_eq!(hunk_starts("@@ -a +b @@"), None);
    assert_eq!(hunk_starts(""), None);
}

#[test]
fn counts_in_the_header_that_do_not_match_the_lines_are_not_trusted() {
    // The header says 7 and 10 lines, the body has fewer. Numbers still run from the starts.
    let p = parse_patch("@@ -10,7 +10,10 @@\n a\n+b\n");
    assert_eq!(p.rows[1].old, Some(10));
    assert_eq!(p.rows[2].new, Some(11));
}

#[test]
fn text_before_the_first_hunk_is_ignored() {
    let p = parse_patch("diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1 +1 @@\n-a\n+b\n");
    assert_eq!(kinds(&p), vec![RowKind::Hunk, RowKind::Delete, RowKind::Add]);
}

#[test]
fn a_hunk_header_that_does_not_parse_still_starts_a_hunk_at_one() {
    let p = parse_patch("@@ weird @@\n+a\n");
    assert_eq!(p.rows[0].kind, RowKind::Hunk);
    assert_eq!(p.rows[1].new, Some(1));
}

#[test]
fn the_no_newline_note_has_no_number_and_does_not_move_the_count() {
    let p = parse_patch("@@ -1 +1 @@\n-a\n\\ No newline at end of file\n+b\n\\ No newline at end of file\n");
    assert_eq!(kinds(&p), vec![RowKind::Hunk, RowKind::Delete, RowKind::Note, RowKind::Add, RowKind::Note]);
    assert_eq!(p.rows[2].old, None);
    assert_eq!(p.rows[3].new, Some(1));
}

#[test]
fn a_blank_line_in_a_hunk_is_an_empty_context_line() {
    let p = parse_patch("@@ -1,3 +1,3 @@\n a\n\n c\n");
    assert_eq!(p.rows[2].kind, RowKind::Context);
    assert_eq!(p.rows[2].text, "");
    assert_eq!(p.rows[3].old, Some(3));
}

#[test]
fn an_empty_patch_and_odd_text_are_no_trouble() {
    assert_eq!(parse_patch(""), Parsed::default());
    assert_eq!(parse_patch("\n\n\n"), Parsed::default());
    let odd = parse_patch("@@ -1 +1 @@\n\u{e4}\u{f6}\u{fc} no marker\n+\u{1f600}\n-\u{e4}\n");
    assert_eq!(odd.rows.len(), 4);
    assert_eq!(odd.rows[2].text, "\u{1f600}");
    assert_eq!(odd.rows[3].text, "\u{e4}", "a multi-byte character after the marker");
}

#[test]
fn a_patch_past_the_cap_is_cut_and_says_so() {
    let mut text = String::from("@@ -1 +1 @@\n");
    for i in 0..MAX_ROWS + 5 {
        text.push_str(&format!("+line {i}\n"));
    }
    let p = parse_patch(&text);
    assert_eq!(p.rows.len(), MAX_ROWS);
    assert!(p.cut);
}

#[test]
fn a_very_long_line_is_cut() {
    let p = parse_patch(&format!("@@ -1 +1 @@\n+{}\n", "x".repeat(MAX_LINE_CHARS + 10)));
    assert_eq!(p.rows[1].text.chars().count(), MAX_LINE_CHARS + 1);
}

#[test]
fn line_numbers_do_not_overflow() {
    let p = parse_patch("@@ -4294967295 +4294967295 @@\n a\n b\n+c\n");
    assert_eq!(p.rows.len(), 4);
    assert_eq!(p.rows[3].new, Some(u32::MAX));
}

#[test]
fn a_thread_sits_under_its_row() {
    let p = parse_patch(PATCH);
    assert_eq!(p.row_of(Side::New, 47), Some(8), "the closing brace");
    assert_eq!(p.row_of(Side::New, 46), Some(7), "an added line");
    assert_eq!(p.row_of(Side::Old, 41), Some(1), "the deleted line");
    assert_eq!(p.row_of(Side::Old, 42), Some(5), "a context line by its old number");
}

#[test]
fn a_line_of_the_wrong_side_or_out_of_the_diff_has_no_row() {
    let p = parse_patch(PATCH);
    assert_eq!(p.row_of(Side::New, 1), None);
    assert_eq!(p.row_of(Side::Old, 46), None, "46 on the old side is not in the diff (47 is only new)");
    assert_eq!(p.row_of(Side::New, 0), None);
    // A deleted row has no number on the new side, an added row none on the old side.
    let q = parse_patch("@@ -5 +5 @@\n-a\n+b\n");
    assert_eq!(q.row_of(Side::New, 5), Some(2));
    assert_eq!(q.row_of(Side::Old, 5), Some(1));
}
