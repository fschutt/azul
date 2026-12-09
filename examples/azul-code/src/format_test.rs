use super::*;

fn lines(text: &str) -> Vec<String> {
    lines_of(text)
}

/// The lines after `edit` was applied to `old` (a model of the buffer: the text with its breaks).
fn applied(old: &[String], edit: &Edit) -> Vec<String> {
    let offset = |at: Pos| {
        let before: usize = old.iter().take(at.line).map(|l| l.len() + 1).sum();
        before + at.column
    };
    let text = old.join("\n");
    let (start, end) = (offset(edit.start), offset(edit.end));
    assert!(start <= end && end <= text.len(), "{edit:?} on {old:?}");
    let mut out = String::new();
    out.push_str(&text[..start]);
    out.push_str(&edit.text);
    out.push_str(&text[end..]);
    lines_of(&out)
}

fn all_line_lists(max: usize) -> Vec<Vec<String>> {
    let mut all: Vec<Vec<String>> = Vec::new();
    let alphabet = ["a", "b", "", "cc"];
    let mut layer: Vec<Vec<String>> = vec![Vec::new()];
    for _ in 0..max {
        let mut next = Vec::new();
        for list in &layer {
            for word in alphabet {
                let mut longer = list.clone();
                longer.push(word.to_string());
                next.push(longer);
            }
        }
        all.extend(next.iter().cloned());
        layer = next;
    }
    all
}

#[test]
fn the_edit_turns_the_old_lines_into_the_new_ones_for_every_small_pair() {
    let lists = all_line_lists(4);
    let mut checked = 0;
    for old in &lists {
        for new in &lists {
            match line_change(old, new) {
                None => assert_eq!(old, new),
                Some(change) => {
                    let edit = change.edit(old);
                    assert_eq!(&applied(old, &edit), new, "{old:?} -> {new:?} by {change:?}");
                }
            }
            checked += 1;
        }
    }
    assert!(checked > 60_000, "{checked}");
}

#[test]
fn only_the_lines_that_differ_are_in_the_change() {
    let old = lines("fn a() {\n  1\n}\n\nfn b() {}\n");
    let new = lines("fn a() {\n    1\n}\n\nfn b() {}\n");
    let change = line_change(&old, &new).expect("one line differs");
    assert_eq!((change.first, change.removed, change.added.clone()), (1, 1, vec!["    1".to_string()]));
    assert_eq!(line_change(&old, &old), None);
}

#[test]
fn a_caret_stays_with_its_line() {
    let old = lines("a\nb\nc\nd\ne");
    let new = lines("a\nb\nX\nY\nc\nd\ne");
    let change = line_change(&old, &new).expect("lines were added");
    assert_eq!(change.map(Pos::new(1, 1), &new), Pos::new(1, 1), "above the change");
    assert_eq!(change.map(Pos::new(3, 1), &new), Pos::new(5, 1), "below the change: two lines further");
    assert_eq!(change.map(Pos::new(4, 1), &new), Pos::new(6, 1));
}

#[test]
fn a_caret_in_a_changed_line_is_cut_to_the_new_line() {
    let old = lines("let x   =   1;\nrest");
    let new = lines("let x = 1;\nrest");
    let change = line_change(&old, &new).expect("one line differs");
    assert_eq!(change.map(Pos::new(0, 13), &new), Pos::new(0, 10), "the end of the old line is the end of the new");
    let multi = lines("é = 1\nz");
    let narrow = lines("e\nz");
    let change = line_change(&multi, &narrow).expect("differs");
    assert_eq!(change.map(Pos::new(0, 1), &narrow), Pos::new(0, 1));
    let old = lines("abcd\nz");
    let new = lines("éé\nz");
    let change = line_change(&old, &new).expect("differs");
    assert_eq!(change.map(Pos::new(0, 3), &new), Pos::new(0, 2), "never into the middle of a character");
}

#[test]
fn a_formatters_text_is_split_into_lines_without_the_carriage_return() {
    assert_eq!(lines_of("a\r\nb\n"), vec!["a".to_string(), "b".to_string(), String::new()]);
    assert_eq!(lines_of(""), vec![String::new()]);
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("azcode-format-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a scratch folder");
    dir
}

#[test]
fn the_edition_is_read_from_the_manifest_above_the_file() {
    let dir = scratch("edition");
    std::fs::create_dir_all(dir.join("src/deep")).expect("folders");
    std::fs::write(dir.join("Cargo.toml"), "[package]\nname = \"x\"\nedition = \"2018\" # old\n[dependencies]\nedition = \"2015\"\n").expect("manifest");
    assert_eq!(rust_edition(&dir.join("src/deep/mod.rs")), "2018");
    let _cleanup = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_package_that_inherits_takes_the_edition_of_the_workspace() {
    let dir = scratch("workspace");
    std::fs::create_dir_all(dir.join("crates/a/src")).expect("folders");
    std::fs::write(dir.join("Cargo.toml"), "[workspace]\nmembers = [\"crates/a\"]\n[workspace.package]\nedition = \"2024\"\n").expect("workspace");
    std::fs::write(dir.join("crates/a/Cargo.toml"), "[package]\nname = \"a\"\nedition.workspace = true\n").expect("member");
    assert_eq!(rust_edition(&dir.join("crates/a/src/lib.rs")), "2024");
    std::fs::write(dir.join("crates/a/Cargo.toml"), "[package]\nname = \"a\"\nedition = { workspace = true }\n").expect("member");
    assert_eq!(rust_edition(&dir.join("crates/a/src/lib.rs")), "2024");
    let _cleanup = std::fs::remove_dir_all(&dir);
}

#[test]
fn with_no_manifest_the_default_edition_is_used() {
    let dir = scratch("none");
    assert_eq!(rust_edition(&dir.join("x.rs")), DEFAULT_EDITION);
    let _cleanup = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_file_gets_the_formatter_of_its_language() {
    let rust = plan_for(Path::new("/p/src/main.rs")).expect("rustfmt");
    assert_eq!(rust.program, "rustfmt");
    assert!(rust.args.contains(&"--edition".to_string()));
    assert!(!rust.args.iter().any(|a| a == "--config-path"), "rustfmt fails on a folder without a rustfmt.toml when it is given one");
    assert_eq!(rust.folder, PathBuf::from("/p/src"));
    let go = plan_for(Path::new("/p/cmd/main.GO")).expect("gofmt");
    assert_eq!((go.program.as_str(), go.args.len()), ("gofmt", 0));
    assert_eq!(plan_for(Path::new("/p/README.md")), None);
    assert_eq!(plan_for(Path::new("/p/Makefile")), None);
}
