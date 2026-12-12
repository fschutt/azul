//! The category chips: counts, which message is in which chip, and the click.

use super::*;

fn entry(uid: u32, flags: &[&str]) -> IndexEntry {
    IndexEntry {
        uid,
        path: format!("mail/inbox/{uid}.eml"),
        flags: flags.iter().map(|f| f.to_string()).collect(),
        ..IndexEntry::default()
    }
}

fn cache(of: &[(u32, Category)]) -> Cache {
    let mut cache = Cache::default();
    cache.of.extend(of.iter().copied());
    cache
}

#[test]
fn a_chip_counts_its_messages_and_those_not_read_in_the_order_of_the_categories() {
    let entries = vec![
        entry(1, &["\\Seen"]),
        entry(2, &[]),
        entry(3, &[]),
        entry(4, &["\\Seen"]),
        entry(5, &[]),
    ];
    let cache = cache(&[(1, Category::Primary), (2, Category::Promotions), (3, Category::Promotions), (4, Category::Promotions)]);
    let chips = chips(&entries, &LocalFlags::create(), &cache);
    let words: Vec<&str> = chips.iter().map(|c| c.category.word()).collect();
    assert_eq!(words, vec!["primary", "social", "promotions", "updates", "forums"]);
    let counts: Vec<(usize, usize)> = chips.iter().map(|c| (c.total, c.unread)).collect();
    // Message 5 is in no cache and has no keyword: Primary.
    assert_eq!(counts, vec![(2, 1), (0, 0), (3, 2), (0, 0), (0, 0)]);
}

#[test]
fn the_cache_decides_then_the_keyword_then_primary() {
    let cache = cache(&[(1, Category::Updates)]);
    assert_eq!(category_of(&entry(1, &["azlin.cat.forums"]), &cache), Category::Updates);
    assert_eq!(category_of(&entry(2, &["azlin.cat.forums"]), &cache), Category::Forums);
    assert_eq!(category_of(&entry(3, &["\\Seen"]), &cache), Category::Primary);
}

#[test]
fn a_mark_made_here_counts_as_read_before_the_server_says_so() {
    let entries = vec![entry(1, &[]), entry(2, &[])];
    let mut marks = LocalFlags::create();
    marks.read.insert(1, true);
    let chips = chips(&entries, &marks, &Cache::default());
    assert_eq!((chips[0].total, chips[0].unread), (2, 1));
}

#[test]
fn a_second_click_on_the_chip_lets_every_message_through() {
    assert_eq!(after_click(None, Category::Social), Some(Category::Social));
    assert_eq!(after_click(Some(Category::Social), Category::Forums), Some(Category::Forums));
    assert_eq!(after_click(Some(Category::Social), Category::Social), None);
}
