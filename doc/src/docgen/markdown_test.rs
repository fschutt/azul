use super::*;

fn html(markdown: &str) -> String {
    comrak::markdown_to_html_with_plugins(markdown, &base_options(), &plugins())
}

#[test]
fn the_base_options_turn_on_every_extension_the_authors_write_with() {
    assert!(html("~~gone~~").contains("<del>gone</del>"));
    assert!(html("| a |\n|---|\n| b |\n").contains("<table>"));
    assert!(html("- [x] done\n").contains("type=\"checkbox\""));
    assert!(html("a^up^").contains("<sup>up</sup>"));
    assert!(html("a[^1]\n\n[^1]: note\n").contains("footnote"));
    assert!(html("Term\n\n: Explanation\n").contains("<dl>"));
    assert!(html("> [!NOTE]\n> text\n").contains("markdown-alert"));
    assert!(html("__under__").contains("<u>under</u>"));
    assert!(html("H~2~O").contains("<sub>2</sub>"));
    assert!(html("<https://azul.rs>").contains("<a href=\"https://azul.rs\">"));
}

#[test]
fn the_base_options_keep_the_raw_html_out_and_give_the_headings_no_ids() {
    let options = base_options();
    assert!(!options.render.r#unsafe);
    assert_eq!(options.extension.header_ids, None);
    assert!(html("<script>x</script>\n\n# Title\n").contains("<h1>Title</h1>"));
    assert!(!html("<script>x</script>\n").contains("<script>"));
}

#[test]
fn a_mermaid_block_is_skipped_with_its_two_fences_and_the_other_lines_are_not() {
    let text = "before\n```mermaid\ngraph TD\n  A --> B\n```\nafter\n```rust\nlet x = 1;\n```\n";
    let mut inside = false;
    let kept: Vec<&str> = text.lines().filter(|line| !skips_mermaid(&mut inside, line)).collect();
    assert_eq!(kept, ["before", "after", "```rust", "let x = 1;", "```"]);
    assert!(!inside);
}

#[test]
fn a_fence_that_is_indented_still_opens_and_closes_a_mermaid_block() {
    let mut inside = false;
    assert!(skips_mermaid(&mut inside, "  ```mermaid"));
    assert!(inside);
    assert!(skips_mermaid(&mut inside, "text of the diagram"));
    assert!(skips_mermaid(&mut inside, "  ```  "));
    assert!(!inside);
    assert!(!skips_mermaid(&mut inside, "text of the page"));
}
