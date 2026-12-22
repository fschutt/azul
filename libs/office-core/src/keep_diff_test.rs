use super::*;

fn chars(texts: &[&str]) -> Vec<Vec<char>> {
    texts.iter().map(|t| t.chars().collect()).collect()
}

/// The text of the new blocks with a dot for every character that is new.
fn drawn(old: &[&str], new: &[&str]) -> Vec<String> {
    let (a, b) = (chars(old), chars(new));
    let found = origins(&a, &b);
    found
        .iter()
        .zip(&b)
        .map(|(list, text)| {
            list.iter()
                .zip(text)
                .map(|(o, c)| match o {
                    Origin::Kept(t, i) => {
                        assert_eq!(a[*t][*i], *c, "a kept character is the same character");
                        *c
                    }
                    Origin::New(_) => '.',
                })
                .collect()
        })
        .collect()
}

#[test]
fn characters_are_followed_through_typing_splitting_and_joining() {
    assert_eq!(drawn(&["The old text"], &["The new old text"]), ["The ....old text"]);
    assert_eq!(drawn(&["One sentence. Two sentences."], &["One sentence.", "Two sentences."]), ["One sentence.", "Two sentences."]);
    assert_eq!(drawn(&["First part", "second part"], &["First part second part"]), ["First part.second part"]);
    assert_eq!(drawn(&["Rechnung"], &["Rechnungen"]), ["Rechnung.."], "the start of a changed word stays");
    assert_eq!(drawn(&["abc"], &[]), Vec::<String>::new());
}

#[test]
fn a_few_equal_letters_between_two_changes_are_chance() {
    assert_eq!(drawn(&["alpha a beta"], &["gamma a delta"]), ["...........ta"], "one change, with the end of its last word");
}

#[test]
fn a_typed_character_knows_what_it_replaces() {
    let (a, b) = (chars(&["pay 12 euro"]), chars(&["pay 95 euro"]));
    let found = origins(&a, &b);
    assert_eq!(found[0][4], Origin::New(Some((0, 4))));
    let found = origins(&chars(&["pay euro"]), &chars(&["pay 95 euro"]));
    assert_eq!(found[0][4], Origin::New(None));
}

fn text(t: &str) -> Face {
    Face { all: format!("t|{t}"), text: t.into(), class: "t".into() }
}

#[test]
fn blocks_that_were_moved_are_found() {
    let old = [text("one"), text("two"), text("three"), text("four")];
    let new = [text("two"), text("three"), text("one"), text("four")];
    let fate = fate(&old, &new);
    assert_eq!(fate.same, [Some(1), Some(2), Some(0), Some(3)]);
    assert_eq!(fate.moved, [false, false, true, false]);
    assert!(fate.stretches.is_empty());
}

#[test]
fn a_paragraph_that_was_moved_and_changed_is_the_same_one() {
    let long = "this is a long paragraph that a person moves to the end";
    let changed = "this is a long paragraph that a person moves to the very end";
    let old = [text(long), text("two is here"), text("three is here")];
    let new = [text("two is here"), text("three is here"), text(changed)];
    let fate = fate(&old, &new);
    assert_eq!(fate.stretches, [(vec![0], vec![2])]);
    assert!(fate.moved[2]);
}

#[test]
fn what_is_there_once_holds_the_places_however_much_changed() {
    // 40 old paragraphs, 200 new ones behind each
    let a: Vec<u32> = (0..40).collect();
    let b: Vec<u32> = (0..40).flat_map(|n| std::iter::once(n).chain((0..200).map(move |x| 1_000 + n * 200 + x))).collect();
    let kept: Vec<(usize, usize)> = script(&a, &b).into_iter().filter_map(|o| if let Op::Keep(i, k) = o { Some((i, k)) } else { None }).collect();
    assert_eq!(kept, (0..40).map(|n| (n, n * 201)).collect::<Vec<_>>());
    assert_eq!(in_order(&[(0, 5), (1, 1), (2, 2), (3, 0), (4, 4)]), [1, 2, 4]);
}

#[test]
fn far_too_many_changes_are_one_change() {
    let a: Vec<u32> = (0..5_000).collect();
    let b: Vec<u32> = (10_000..15_000).collect();
    let ops = script(&a, &b);
    assert_eq!(ops.len(), 10_000);
    assert!(ops.iter().all(|o| !matches!(o, Op::Keep(..))));
}
