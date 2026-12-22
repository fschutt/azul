//! RF30 4e: a pager that continues from a key coarser than the item it ended on repeats or skips
//! at a page boundary; `assert_pages_cover` finds it at the page size where it happens.

use crate::page::{assert_pages_cover, Cursor, Keyed, Page};

/// An upload in a listing: its object key and its upload id (the full sort key is both).
#[derive(Debug, Clone, PartialEq)]
struct Upload {
    key: &'static str,
    id: u32,
}

impl Keyed for Upload {
    type Key = (&'static str, u32);
    fn key(&self) -> Self::Key {
        (self.key, self.id)
    }
}

fn uploads() -> Vec<Upload> {
    // two uploads of one key (B6-8: a marker by key alone cannot tell them apart)
    [
        ("a", 1),
        ("a", 2),
        ("b", 1),
        ("c", 1),
        ("c", 2),
        ("c", 3),
        ("d", 9),
    ]
    .into_iter()
    .map(|(key, id)| Upload { key, id })
    .collect()
}

#[test]
fn a_pager_on_the_whole_key_covers_the_list_at_every_page_size() {
    let all = uploads();
    let lister = |after: Option<Cursor<(&'static str, u32)>>, limit: usize| {
        Page::cut(&all, after.as_ref(), limit)
    };
    assert_eq!(assert_pages_cover(lister, &all), Ok(()));
    // an empty list is one empty page
    let none: Vec<Upload> = Vec::new();
    assert_eq!(
        assert_pages_cover(
            |after: Option<Cursor<(&'static str, u32)>>, limit| Page::cut(
                &none,
                after.as_ref(),
                limit
            ),
            &none
        ),
        Ok(())
    );
    // a limit of 0 still moves on
    assert_eq!(Page::cut(&all, None, 0).items.len(), 1);
}

#[test]
fn a_cursor_that_stays_on_the_key_repeats_items_and_is_found() {
    let all = uploads();
    // the marker is the object key with the upload id 0: the second upload of "a" is the same
    // place as the first, and a page that ends between them starts over
    let repeat = |after: Option<Cursor<(&'static str, u32)>>, limit: usize| {
        let mut p = Page::cut(&all, after.as_ref(), limit);
        if let Some(last) = p.items.last() {
            if p.next.is_some() {
                p.next = Some(Cursor::after(&Upload {
                    key: last.key,
                    id: 0,
                }));
            }
        }
        p
    };
    let why = assert_pages_cover(repeat, &all).unwrap_err();
    assert!(
        why.contains("page size 1") && why.contains("before the page's last key"),
        "{why}"
    );
}

#[test]
fn a_cursor_that_jumps_past_the_key_skips_items_and_is_found() {
    let all = uploads();
    let skip = |after: Option<Cursor<(&'static str, u32)>>, limit: usize| {
        let mut p = Page::cut(&all, after.as_ref(), limit);
        if let Some(last) = p.items.last() {
            if p.next.is_some() {
                p.next = Some(Cursor::after(&Upload {
                    key: last.key,
                    id: u32::MAX,
                }));
            }
        }
        p
    };
    let why = assert_pages_cover(skip, &all).unwrap_err();
    assert!(
        why.contains("page size 1") && why.contains("first differ"),
        "{why}"
    );
}

#[test]
fn a_page_over_its_limit_a_pager_that_never_ends_and_an_unsorted_list_are_refused() {
    let all = uploads();
    let long = |after: Option<Cursor<(&'static str, u32)>>, limit: usize| {
        Page::cut(&all, after.as_ref(), limit + 1)
    };
    let why = assert_pages_cover(long, &all).unwrap_err();
    assert!(why.contains("longer than its limit"), "{why}");
    let forever = |_after: Option<Cursor<(&'static str, u32)>>, _limit: usize| Page {
        items: vec![Upload { key: "a", id: 1 }],
        next: Some(Cursor::after(&Upload { key: "a", id: 1 })),
    };
    let why = assert_pages_cover(forever, &all).unwrap_err();
    assert!(
        why.contains("does not end") || why.contains("not after its cursor"),
        "{why}"
    );
    let mut unsorted = uploads();
    unsorted.swap(0, 3);
    let why = assert_pages_cover(
        |after: Option<Cursor<(&'static str, u32)>>, limit| {
            Page::cut(&unsorted, after.as_ref(), limit)
        },
        &unsorted,
    )
    .unwrap_err();
    assert!(
        why.contains("not in strictly increasing key order"),
        "{why}"
    );
}
