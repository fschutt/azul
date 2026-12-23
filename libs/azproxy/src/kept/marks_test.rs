use super::*;

fn known(names: &[&str]) -> Tables {
    Tables::Known(names.iter().map(|name| (*name).to_string()).collect())
}

#[test]
fn a_page_is_out_of_date_when_a_table_it_read_was_written_after_its_render_began() {
    let marks = Marks::default();
    marks.ran("SELECT * FROM wp_users", 1);
    let began = marks.now();
    marks.ran("SELECT * FROM wp_posts WHERE ID = 1", 2);
    marks.ran("/* a comment */ SELECT option_value FROM wp_options", 2);
    let reads = marks.read_since(began);
    assert_eq!(marks.names(reads), ["wp_options", "wp_posts"], "what was read before the render is not in it");
    assert_eq!(marks.written_since(reads, began), 0);
    marks.ran("UPDATE wp_users SET user_nicename = 'x'", 3);
    assert_eq!(marks.written_since(reads, began), 0, "a table the page does not read");
    marks.ran("INSERT INTO wp_posts (post_title) VALUES ('x')", 3);
    let bits = marks.written_since(reads, began);
    assert_eq!(marks.names(Reads { bits, all: false }), ["wp_posts"]);
    assert_eq!(marks.written_since(reads, marks.now()), 0, "a page that is made now has the row");
}

#[test]
fn a_write_that_ends_before_the_render_and_one_during_it_are_told_apart() {
    let marks = Marks::default();
    marks.ran("UPDATE a SET x = 1", 1);
    let began = marks.now();
    marks.ran("SELECT x FROM a", 1);
    assert_eq!(marks.written_since(marks.read_since(began), began), 0);
    // The app says a write before and after it ran: the render that saw the old row began between the two.
    marks.ran("UPDATE a SET x = 2", 2);
    let between = marks.now();
    marks.ran("SELECT x FROM a", 2);
    marks.ran("UPDATE a SET x = 2", 3);
    assert_ne!(marks.written_since(marks.read_since(between), between), 0);
}

#[test]
fn a_commit_makes_the_writes_of_its_time_visible_again() {
    let marks = Marks::default();
    marks.ran("START TRANSACTION", 1_000);
    marks.ran("INSERT INTO orders (a) VALUES (1)", 1_000);
    let began = marks.now();
    marks.ran("SELECT a FROM orders", 1_100);
    let reads = marks.read_since(began);
    assert_eq!(marks.written_since(reads, began), 0, "not committed yet");
    marks.ran("COMMIT", 1_200);
    assert_ne!(marks.written_since(reads, began), 0, "the page was made without the row");
    let later = marks.now();
    marks.ran("COMMIT", 1_000 + TRANSACTION_MS + 1);
    assert_eq!(marks.written_since(reads, later), 0, "an old write is no part of a new transaction");
}

#[test]
fn a_statement_ends_or_adds_to_what_was_written_before() {
    for text in ["COMMIT", "commit work", "START TRANSACTION READ ONLY", "/* a */ begin;", "ANALYZE TABLE t", "OPTIMIZE TABLE t", "CHECK TABLE t", "SET autocommit = 1"] {
        assert_eq!(before(text), Before::Ends, "{text}");
    }
    for text in ["UPDATE t SET a = 1", "ANALYZE DELETE FROM t", "BEGIN NOT ATOMIC UPDATE t SET a = 1; END", "DROP TABLE t", ""] {
        assert_eq!(before(text), Before::Grows, "{text}");
    }
    for text in ["SELECT a FROM t FOR UPDATE", "ROLLBACK", "SET NAMES utf8mb4"] {
        assert_eq!(before(text), Before::Stays, "{text}");
    }
    assert_eq!((end_of(Duration::from_secs(1)), end_of(Duration::from_secs(60))), ("COMMIT", ""));
}

#[test]
fn what_cannot_be_read_counts_for_every_table() {
    let marks = Marks::default();
    let began = marks.now();
    marks.ran("SELECT a FROM t", 1);
    let reads = marks.read_since(began);
    for text in ["ALTER TABLE t ADD b INT", "CALL something()", "TRUNCATE TABLE x", "LOAD DATA INFILE 'x' INTO TABLE y", "WITH old AS (SELECT 1) DELETE FROM t"] {
        let before = marks.now();
        marks.ran(text, 2);
        assert_eq!(marks.written_since(reads, before), u64::MAX, "{text}");
    }
    let before = marks.now();
    marks.all_changed();
    assert_eq!(marks.written_since(Reads::default(), before), u64::MAX, "a page whose tables nobody knows as well");
    // A read that cannot be followed: any write may have changed the page.
    let began = marks.now();
    marks.read(&Tables::Unknown);
    let reads = marks.read_since(began);
    assert!(reads.all);
    marks.ran("INSERT INTO other (a) VALUES (1)", 3);
    assert_ne!(marks.written_since(reads, began), 0);
}

#[test]
fn a_statement_without_a_table_says_nothing() {
    let marks = Marks::default();
    let began = marks.now();
    for text in ["SET NAMES utf8mb4", "SELECT FOUND_ROWS()", "SELECT @@SESSION.sql_mode", "SHOW TABLES LIKE 'wp_%'", "ROLLBACK", "BEGIN", "DESCRIBE wp_posts", "-- nothing\nSELECT 1", "/* open"] {
        marks.ran(text, 1);
        if text != "/* open" {
            assert!(marks.read_since(began).is_none(), "{text}");
            assert_eq!(marks.written_since(Reads { bits: 0, all: true }, began), 0, "{text}");
        }
    }
}

#[test]
fn sessions_caches_and_the_clock_of_wordpress_make_no_page_old() {
    let marks = Marks::default();
    let began = marks.now();
    for text in [
        "INSERT INTO `wp_options` (`option_name`, `option_value`) VALUES ('_transient_doing_cron', '1')",
        "UPDATE `wp_options` SET `option_value` = 'a' WHERE `option_name` = 'cron'",
        "UPDATE sessions SET payload = 'x' WHERE id = 'y'",
        "REPLACE INTO wp_woocommerce_sessions (a) VALUES (1)",
        "DELETE FROM cache WHERE expiration < 5",
    ] {
        marks.ran(text, 1);
        assert_eq!(marks.written_since(Reads { bits: u64::MAX, all: true }, began), 0, "{text}");
    }
    marks.ran("UPDATE `wp_options` SET `option_value` = 'My blog' WHERE `option_name` = 'blogname'", 1);
    marks.ran("UPDATE obsessions SET a = 1", 1);
    let bits = marks.written_since(Reads { bits: u64::MAX, all: true }, began);
    assert_eq!(marks.names(Reads { bits, all: false }), ["obsessions", "wp_options"], "the name of the blog is on every page, and obsessions are no sessions");
}

#[test]
fn more_tables_than_bits_share_the_last_one() {
    let marks = Marks::default();
    for n in 0..200 {
        marks.read(&known(&[&format!("t{n}")]));
    }
    let began = marks.now();
    marks.read(&known(&["t150"]));
    let reads = marks.read_since(began);
    assert_eq!(reads.bits, 1 << LAST);
    marks.write(&known(&["t199"]), 1);
    assert_eq!(marks.written_since(reads, began), 1 << LAST, "one render too many, never one too few");
    let after = marks.now();
    marks.write(&known(&["t3"]), 1);
    assert_eq!(marks.written_since(reads, after), 0);
}

#[test]
fn a_table_that_changes_nothing_is_waited_for_longer_until_it_changes_something() {
    let marks = Marks::default();
    marks.write(&known(&["noise", "posts"]), 1);
    let (noise, posts) = (1 << marks.bit("noise"), 1 << marks.bit("posts"));
    assert_eq!(marks.wait_ms(noise, 30_000), 30_000);
    for _ in 0..QUIET_AFTER {
        marks.learn(noise, false);
    }
    assert_eq!(marks.wait_ms(noise, 30_000), 60_000);
    assert_eq!(marks.wait_ms(noise | posts, 30_000), 30_000, "a loud table beside it");
    for _ in 0..QUIET_AFTER * 40 {
        marks.learn(noise, false);
    }
    assert_eq!(marks.wait_ms(noise, 30_000), LONGEST_WAIT_MS);
    assert_eq!(marks.wait_ms(u64::MAX, 30_000), 30_000);
    marks.learn(noise, true);
    assert_eq!(marks.wait_ms(noise, 30_000), 30_000);
}
