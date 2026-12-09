use super::*;

fn span(start: u32, end: u32, kind: TokenKind) -> CodeSpan {
    CodeSpan { start, end, kind }
}

#[test]
fn a_line_without_comments_stays_as_it_is() {
    let spans = vec![span(0, 2, TokenKind::Keyword)];
    assert_eq!(mark("fn TODO()", spans.clone()), spans);
}

#[test]
fn a_comment_without_a_marker_stays_as_it_is() {
    let spans = vec![span(0, 12, TokenKind::Comment)];
    assert_eq!(mark("// nothing  ", spans.clone()), spans);
}

#[test]
fn a_marker_is_cut_out_of_its_comment() {
    let text = "// TODO: later";
    let got = mark(text, vec![span(0, 14, TokenKind::Comment)]);
    assert_eq!(
        got,
        vec![span(0, 3, TokenKind::Comment), span(3, 7, TokenKind::Invalid), span(7, 14, TokenKind::Comment)]
    );
}

#[test]
fn a_marker_at_the_start_or_the_end_leaves_no_empty_span() {
    let got = mark("TODO", vec![span(0, 4, TokenKind::Comment)]);
    assert_eq!(got, vec![span(0, 4, TokenKind::Invalid)]);
    let got = mark("# NOTE", vec![span(0, 6, TokenKind::Comment)]);
    assert_eq!(got, vec![span(0, 2, TokenKind::Comment), span(2, 6, TokenKind::Heading)]);
}

#[test]
fn two_markers_in_one_comment_are_both_cut() {
    let text = "// FIXME or TODO";
    let got = mark(text, vec![span(0, 16, TokenKind::Comment)]);
    assert_eq!(
        got,
        vec![
            span(0, 3, TokenKind::Comment),
            span(3, 8, TokenKind::Invalid),
            span(8, 12, TokenKind::Comment),
            span(12, 16, TokenKind::Invalid),
        ]
    );
}

#[test]
fn a_marker_is_a_whole_word() {
    let spans = vec![span(0, 24, TokenKind::Comment)];
    assert_eq!(mark("// DEBUG TODOS NOTES BUGS", spans.clone()), spans);
    let text = "// TODO(felix): x";
    let got = mark(text, vec![span(0, 17, TokenKind::Comment)]);
    assert_eq!(got[1], span(3, 7, TokenKind::Invalid), "a name in brackets after it is fine");
}

#[test]
fn a_marker_outside_a_comment_is_not_cut() {
    let text = "let TODO = 1; // x";
    let spans = vec![span(14, 18, TokenKind::Comment)];
    assert_eq!(mark(text, spans.clone()), spans);
}

#[test]
fn only_the_comment_runs_are_cut() {
    let text = "a(); // NOTE: b";
    let got = mark(text, vec![span(0, 1, TokenKind::Function), span(5, 15, TokenKind::Comment)]);
    assert_eq!(
        got,
        vec![
            span(0, 1, TokenKind::Function),
            span(5, 8, TokenKind::Comment),
            span(8, 12, TokenKind::Heading),
            span(12, 15, TokenKind::Comment),
        ]
    );
}

#[test]
fn spans_past_the_text_are_left_alone() {
    let spans = vec![span(0, 99, TokenKind::Comment)];
    assert_eq!(mark("// TODO", spans.clone()), spans);
}
