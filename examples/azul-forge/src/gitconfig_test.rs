//! Detecting credential helpers, proposing our block, and adding and removing it without touching
//! the rest of the file.

use super::*;

const GH_SETUP: &str = "[user]\n\tname = Mia\n[credential \"https://github.com\"]\n\thelper = \n\thelper = !/usr/bin/gh auth git-credential\n[credential \"https://gist.github.com\"]\n\thelper =\n\thelper = !/usr/bin/gh auth git-credential\n";

#[test]
fn it_reads_helpers_per_url_and_global_with_line_numbers() {
    let found = detect(GH_SETUP);
    assert_eq!(found.helpers.len(), 4);
    assert_eq!(found.helpers[0], HelperLine { url: Some(String::from("https://github.com")), value: String::new(), line: 4 });
    assert_eq!(found.helpers[1].value, "!/usr/bin/gh auth git-credential");
    assert!(!found.azlin_for("https://github.com"));
    let others = found.others_for("https://github.com");
    assert_eq!(others.len(), 1, "the empty reset is not a helper");
    assert!(others[0].value.contains("gh auth"));
    let global = detect("[credential]\n\thelper = osxkeychain\n");
    assert_eq!(global.helpers[0].url, None);
    assert_eq!(global.others_for("https://gitlab.com").len(), 1, "a global helper applies to every URL");
}

#[test]
fn comments_quotes_and_other_sections_are_handled() {
    let text = "# note\n[core]\n\thelper = not-a-credential-one\n[credential]\n\t; a comment\n\thelper = \"azlin\"  # trailing\n\tUseHttpPath = Yes\n";
    let found = detect(text);
    assert_eq!(found.helpers.len(), 1);
    assert_eq!(found.helpers[0].value, "azlin");
    assert!(found.azlin_for("https://anything.example"));
    assert_eq!(found.use_http_path, vec![(None, true)]);
}

#[test]
fn includes_are_noted_not_followed() {
    assert!(detect("[include]\n\tpath = ~/.gitconfig-work\n").has_includes);
    assert!(detect("[includeIf \"gitdir:~/work/\"]\n\tpath = x\n").has_includes);
    assert!(!detect(GH_SETUP).has_includes);
}

#[test]
fn the_proposal_has_our_lines_per_url_and_no_reset() {
    let block = proposal(&["https://github.com", "https://gitlab.com"], true);
    assert!(block.starts_with(BEGIN));
    assert!(block.trim_end().ends_with(END));
    assert!(block.contains("[credential \"https://github.com\"]\n\thelper = azlin\n\tuseHttpPath = true\n"));
    assert!(block.contains("[credential \"https://gitlab.com\"]"));
    assert!(!block.contains("helper =\n") && !block.contains("helper = \n"), "no empty reset");
    assert!(!proposal(&["https://github.com"], false).contains("useHttpPath"));
    // What we propose is read back as ours.
    let found = detect(&block);
    assert!(found.azlin_for("https://github.com"));
    assert!(found.has_our_block);
}

#[test]
fn apply_adds_at_the_end_and_leaves_the_rest_alone() {
    let block = proposal(&["https://github.com"], true);
    let out = apply(GH_SETUP, &block);
    assert!(out.starts_with(GH_SETUP), "everything before stays byte for byte");
    assert!(out.ends_with(&block));
    let found = detect(&out);
    assert!(found.azlin_for("https://github.com"));
    assert_eq!(found.others_for("https://github.com").len(), 1, "gh's helper is still there");
    // A file with no final newline gets one before the block.
    let out = apply("[user]\n\tname = Mia", &block);
    assert!(out.starts_with("[user]\n\tname = Mia\n# azlin"), "{out}");
    // An empty file.
    assert_eq!(apply("", &block), block);
}

#[test]
fn apply_twice_replaces_the_block_in_place() {
    let first = proposal(&["https://github.com"], false);
    let second = proposal(&["https://github.com", "https://gitlab.com"], true);
    let tail = "[alias]\n\tco = checkout\n";
    let once = apply(GH_SETUP, &first) + tail;
    let twice = apply(&once, &second);
    assert_eq!(twice.matches(BEGIN).count(), 1);
    assert!(twice.contains("gitlab.com"));
    assert!(twice.ends_with(tail), "what came after the block stays after it");
    assert!(twice.starts_with(GH_SETUP));
}

#[test]
fn remove_undoes_apply_exactly() {
    let block = proposal(&["https://github.com"], true);
    for original in ["", GH_SETUP, "[user]\n\tname = Mia", "[a]\n\tb = c\n\n[d]\n\te = f\n"] {
        let added = apply(original, &block);
        let back = remove(&added);
        let expect = if original.is_empty() || original.ends_with('\n') {
            original.to_string()
        } else {
            format!("{original}\n")
        };
        assert_eq!(back, expect, "{original:?}");
    }
    assert_eq!(remove(GH_SETUP), GH_SETUP, "no block: nothing changes");
}

#[test]
fn a_block_with_no_end_is_never_cut() {
    let broken = format!("[user]\n\tname = Mia\n{BEGIN}\n[credential]\n\thelper = azlin\n");
    assert_eq!(remove(&broken), broken);
    // Applying to it appends a whole block; the half one is left for the user.
    let out = apply(&broken, &proposal(&["https://github.com"], false));
    assert!(out.starts_with(&broken));
    // Removing ours later takes our block only: the half block and its lines stay.
    assert_eq!(remove(&out), broken);
}
