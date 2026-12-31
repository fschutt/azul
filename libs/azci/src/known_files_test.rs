use super::*;

const WIDE: Room = Room { entries: 100, bytes: 10_000 };

/// The folders with something unknown in them.
fn mixed(all: &[&str]) -> BTreeSet<String> {
    all.iter().map(|name| folder_of(name.as_bytes()).to_string()).collect()
}

fn names(all: &[&str]) -> Vec<String> {
    all.iter().map(|name| (*name).to_string()).collect()
}

/// `.env` at the top is closed because no rule names it. `src` holds one too, so its entries are named one by one; `docs` has nothing unknown.
#[test]
fn a_folder_with_a_file_that_git_does_not_know_is_opened_entry_by_entry() {
    let files = names(&["README.md", "docs/a.md", "docs/b/c.md", "src/main.rs", "src/net/link.rs", "src/net/deep/x.rs"]);
    let got = opens(&files, &mixed(&[".env", "src/.env", "target/"]), 1, WIDE);
    assert_eq!(got.open, ["README.md", "docs", "src/main.rs", "src/net"]);
    assert_eq!(got.listed, ["", "src"]);
    assert!(got.too_many.is_empty());
}

#[test]
fn a_folder_that_git_does_not_know_closes_nothing_beside_it() {
    let got = opens(&names(&["a/b/c/d.rs", "a/b/e.rs"]), &mixed(&["a/b/c/node_modules/"]), 1, WIDE);
    assert_eq!(got.open, ["a/b/c/d.rs", "a/b/e.rs"]);
    assert_eq!(got.listed, ["", "a", "a/b", "a/b/c"]);
}

/// The entries of the outer folder come first. `src` has no room: it is open as a whole and is named, and `src/net` in it is no question any more.
#[test]
fn a_folder_without_room_is_opened_as_a_whole_and_named() {
    let files = names(&["one", "two", "src/a", "src/b", "src/c", "src/net/d"]);
    let got = opens(&files, &mixed(&["src/.env", "src/net/.env"]), 1, Room { entries: 5, bytes: 10_000 });
    assert_eq!(got.open, ["one", "src", "two"]);
    assert_eq!(got.listed, [""]);
    assert_eq!(got.too_many, ["src"]);
    let by_length = opens(&files, &mixed(&["src/.env"]), 1000, Room { entries: 100, bytes: 5_000 });
    assert_eq!((by_length.open, by_length.too_many), (names(&["one", "src", "two"]), names(&["src"])));
    let no_room = opens(&files, &mixed(&[]), 1, Room { entries: 2, bytes: 10_000 });
    assert_eq!((no_room.open, no_room.too_many), (names(&[""]), names(&[""])));
}

#[test]
fn a_checkout_without_a_file_opens_nothing() {
    assert_eq!(opens(&[], &mixed(&[".env"]), 1, WIDE), Opens::default());
}

#[test]
fn the_folder_of_a_name_ends_before_a_part_that_is_no_text() {
    for (name, folder) in [(b"src/.env".as_slice(), "src"), (b"src/net/", "src"), (b"target/", ""), (b".env", ""), (b"a/b\xff/c", "a"), (b"a\xff/b/c", ""), (b"a/b/\xff", "a/b"), (b"", "")] {
        assert_eq!(folder_of(name), folder, "{}", name.escape_ascii());
    }
}
