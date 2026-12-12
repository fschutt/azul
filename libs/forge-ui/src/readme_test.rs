use super::*;

fn paragraph(text: &str) -> Block {
    Block::Paragraph(text.to_string())
}

#[test]
fn the_readme_of_the_picture() {
    let text = "# payments-api\n\nThe HTTP and gRPC front of the payment service. It talks to ledger and the refund worker.\n\n```\nmake run  # needs a kubeconfig and LEDGER_ADDR\nmake test\n```\n";
    assert_eq!(
        blocks(text),
        vec![
            Block::Heading { level: 1, text: String::from("payments-api") },
            paragraph("The HTTP and gRPC front of the payment service. It talks to ledger and the refund worker."),
            Block::Code(vec![String::from("make run  # needs a kubeconfig and LEDGER_ADDR"), String::from("make test")]),
        ]
    );
}

#[test]
fn lines_of_a_paragraph_join_and_an_empty_line_ends_it() {
    assert_eq!(blocks("one\ntwo\n\nthree"), vec![paragraph("one two"), paragraph("three")]);
    assert_eq!(blocks("   \n\n"), Vec::<Block>::new());
    assert_eq!(blocks(""), Vec::<Block>::new());
}

#[test]
fn headings_need_a_space_and_stop_at_six_hashes() {
    assert_eq!(blocks("## Two"), vec![Block::Heading { level: 2, text: String::from("Two") }]);
    assert_eq!(blocks("###### Six"), vec![Block::Heading { level: 6, text: String::from("Six") }]);
    assert_eq!(blocks("####### Seven"), vec![paragraph("####### Seven")]);
    assert_eq!(blocks("#hashtag"), vec![paragraph("#hashtag")]);
}

#[test]
fn bullets_end_a_paragraph() {
    assert_eq!(
        blocks("Intro\n- one\n* two\n+ three\nafter"),
        vec![
            paragraph("Intro"),
            Block::Bullet(String::from("one")),
            Block::Bullet(String::from("two")),
            Block::Bullet(String::from("three")),
            paragraph("after"),
        ]
    );
}

#[test]
fn a_fence_keeps_its_lines_and_one_that_never_closes_still_shows() {
    assert_eq!(
        blocks("```rust\nfn main() {}\n\n  indented\n```\nafter"),
        vec![
            Block::Code(vec![String::from("fn main() {}"), String::new(), String::from("  indented")]),
            paragraph("after"),
        ]
    );
    assert_eq!(blocks("```\nopen"), vec![Block::Code(vec![String::from("open")])]);
    assert_eq!(blocks("text\n```\ncode\n```"), vec![paragraph("text"), Block::Code(vec![String::from("code")])]);
}

#[test]
fn the_number_of_blocks_is_capped() {
    let long = "- x\n".repeat(MAX_BLOCKS + 50);
    assert_eq!(blocks(&long).len(), MAX_BLOCKS);
}

#[test]
fn text_with_windows_line_ends_reads_the_same() {
    assert_eq!(blocks("# T\r\n\r\nbody\r\n"), blocks("# T\n\nbody\n"));
}
