use super::*;
use crate::{
    fixtures::{page, world, CLOSED, NOW, PROGRAM, WIDER},
    request::Request,
};

fn signed(version: u64) -> SignedRequest {
    let request = Request { id: [1; 16], to: "ab".repeat(16), host: "shop.example.org".to_string(), version, build: [0; 32], file: [0; 32], size: 1, statements: None, name: "Sam".to_string(), note: String::new(), issued: NOW, until: NOW + 60 };
    SignedRequest { request, publisher: [0; 32] }
}

#[test]
fn the_review_says_what_is_new_what_is_gone_and_which_files_differ() {
    let world = world();
    let lock = |version: &str| format!("{{\"packages\":{{\"node_modules/left-pad\":{{\"version\":\"{version}\"}}}}}}").into_bytes();
    let (old_lock, new_lock) = (lock("1.0.0"), lock("1.0.1"));
    let one = world.file("one.sdt", &page(&world.sender, 1, WIDER, &[("index.html", b"one"), ("old.txt", b"x"), ("same.txt", b"s"), ("package-lock.json", &old_lock)]));
    let two = world.file("two.sdt", &page(&world.sender, 2, CLOSED, &[("index.html", b"two"), ("new.txt", b"x"), ("same.txt", b"s"), ("package-lock.json", &new_lock)]));
    let (one, two) = (open_file(&one, None, PROGRAM).unwrap(), open_file(&two, None, PROGRAM).unwrap());
    let review = Review::of(&signed(2), &two, Some((&one, NOW)));
    assert_eq!(review.differ, Some(Files { added: 1, changed: 2, removed: 1 }));
    assert_eq!(review.dropped.iter().map(ToString::to_string).collect::<Vec<_>>(), ["outgoing load api.example.net"]);
    assert!(review.nothing_new() && review.base == Some(Base { version: 1, at: NOW }));
    assert_eq!(review.package_changes.len(), 1);
    let back = Review::of(&signed(1), &one, Some((&two, NOW)));
    assert!(!back.nothing_new());
    let first = Review::of(&signed(1), &one, None);
    assert!(first.rows.iter().all(|row| !row.new) && !first.nothing_new() && first.differ.is_none());
}
