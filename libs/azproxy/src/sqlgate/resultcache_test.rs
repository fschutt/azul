use super::*;

const KEY: &[u8] = b"the statement key of a test site";

fn tags(names: &[&str]) -> Tables {
    Tables::Known(names.iter().map(|name| table_tag(KEY, name).unwrap()).collect())
}

#[test]
fn a_read_is_kept_by_handle_and_values_until_its_ttl() {
    let mut cache = Cache::new(Settings { ttl_ms: 1_000, ..Settings::default() });
    let key = key_of("0a1b2c3d4e5f", &[b"42", b"de"]).unwrap();
    assert_eq!(cache.get(&key, 0), Lookup::Miss);
    assert!(cache.put(&key, b"rows", &tags(&["posts"]), 0));
    assert_eq!(cache.get(&key, 999), Lookup::Hit(b"rows"));
    assert_eq!(cache.get(&key_of("0a1b2c3d4e5f", &[b"42", b"en"]).unwrap(), 999), Lookup::Miss, "other values, another key");
    assert_eq!(cache.get(&key, 1_000), Lookup::Miss, "the TTL is over");
    assert!(cache.is_empty());
    assert_eq!((cache.counts.hits, cache.counts.expired), (1, 1));
}

#[test]
fn two_lists_of_values_never_share_a_key() {
    assert_ne!(key_of("h", &[b"ab", b"c"]), key_of("h", &[b"a", b"bc"]));
    assert_ne!(key_of("h", &[b""]), key_of("h", &[]));
    assert_eq!(key_of("h", &[&vec![0u8; MAX_KEY_BYTES]]), None, "a key over the cap is no key");
}

#[test]
fn a_write_drops_the_answers_of_its_tables_and_an_unknown_write_drops_all() {
    let mut cache = Cache::new(Settings::default());
    let posts = key_of("p", &[b"1"]).unwrap();
    let users = key_of("u", &[b"1"]).unwrap();
    let both = key_of("j", &[b"1"]).unwrap();
    cache.put(&posts, b"p", &tags(&["posts"]), 0);
    cache.put(&users, b"u", &tags(&["users"]), 0);
    cache.put(&both, b"j", &tags(&["posts", "users"]), 0);
    assert_eq!(cache.write(&tags(&["Posts"])), 2, "a table name is compared without case");
    assert_eq!(cache.get(&users, 1), Lookup::Hit(b"u"));
    assert_eq!(cache.get(&posts, 1), Lookup::Miss);
    assert_eq!(cache.write(&Tables::Unknown), 1);
    assert!(cache.is_empty());
    assert!(!cache.put(&posts, b"p", &Tables::Unknown, 0), "a read of unknown tables is not kept");
}

#[test]
fn another_visitor_finds_an_empty_cache() {
    let mut cache = Cache::new(Settings::default());
    cache.set_scope(&scope_of(b"token of anna"));
    let key = key_of("h", &[]).unwrap();
    cache.put(&key, b"anna's rows", &tags(&["orders"]), 0);
    cache.set_scope(&scope_of(b"token of anna"));
    assert_eq!(cache.get(&key, 1), Lookup::Hit(b"anna's rows"));
    cache.set_scope(&scope_of(b"token of ben"));
    assert_eq!(cache.get(&key, 1), Lookup::Miss);
    assert_ne!(scope_of(b"token of anna"), b"token of anna".to_vec(), "the cache never holds the token");
}

#[test]
fn the_caps_hold_and_the_oldest_answer_goes_first() {
    let mut cache = Cache::new(Settings { max_entries: 3, max_bytes: 1_000, max_entry_bytes: 100, ..Settings::default() });
    for number in 0..10u8 {
        assert!(cache.put(&key_of("h", &[&[number]]).unwrap(), &[number; 50], &tags(&["t"]), u64::from(number)));
        assert!(cache.len() <= 3 && cache.bytes() <= 1_000);
    }
    assert_eq!(cache.get(&key_of("h", &[&[9]]).unwrap(), 10), Lookup::Hit(&[9; 50]));
    assert_eq!(cache.get(&key_of("h", &[&[6]]).unwrap(), 10), Lookup::Miss, "evicted");
    assert_eq!(cache.counts.evicted, 7);
    assert!(!cache.put(b"big", &[0; 101], &tags(&["t"]), 0), "an answer over the cap of one entry");
    let mut small = Cache::new(Settings { max_entries: 100, max_bytes: 120, max_entry_bytes: 100, ..Settings::default() });
    for number in 0..5u8 {
        small.put(&[number], &[number; 50], &tags(&["t"]), 0);
        assert!(small.bytes() <= 120);
    }
    assert_eq!(small.len(), 2);
    let hard = Settings { ttl_ms: u64::MAX, max_entries: usize::MAX, max_bytes: usize::MAX, max_entry_bytes: usize::MAX, enabled: true }.capped();
    assert_eq!(hard, Settings::HARD);
}

#[test]
fn the_cache_can_be_switched_off() {
    let mut cache = Cache::new(Settings { enabled: false, ..Settings::default() });
    assert!(!cache.put(b"k", b"v", &tags(&["t"]), 0));
    assert_eq!(cache.get(b"k", 0), Lookup::Miss);
}

#[test]
fn the_tables_of_a_template_are_read_or_unknown() {
    let known = |text: &str, names: &[&str]| assert_eq!(tables_of(text), Tables::Known(names.iter().map(|name| (*name).to_string()).collect()), "{text}");
    known("SELECT * FROM wp_posts WHERE ID = ?", &["wp_posts"]);
    known("SELECT p.* FROM `wp_posts` p JOIN wp_users u ON u.ID = p.post_author WHERE u.ID = ?", &["wp_posts", "wp_users"]);
    known("UPDATE wp_options SET option_value = ? WHERE option_name = ?", &["wp_options"]);
    known("INSERT INTO shop.orders (a, b) VALUES (?, ?)", &["orders"]);
    known("DELETE FROM sessions WHERE id = ?", &["sessions"]);
    known("SELECT * FROM (SELECT a FROM u) x, (b, c) WHERE x.a = b.a", &["u", "b", "c"]);
    // Review of 5b4944d2ad, row 16: a table that is missed gives stale answers.
    known("SELECT * FROM a USE INDEX (i, j), b", &["a", "b"]);
    known("SELECT * FROM a USE INDEX FOR JOIN (i), b", &["a", "i", "b"]);
    known("SELECT * FROM a PARTITION (p0, p1) AS x, b", &["a", "b"]);
    known("SELECT * FROM a STRAIGHT_JOIN b", &["a", "b"]);
    known("SELECT STRAIGHT_JOIN a.x, y FROM a", &["a"]);
    known("SELECT * FROM a JOIN b ON a.x = b.x AND b.y IN (?, ?), c", &["a", "b", "c"]);
    known("SELECT * FROM a UNION SELECT x, y FROM `d`.`b`", &["a", "b"]);
    known("SELECT TRIM(? FROM x) FROM a", &["x", "a"]);
    known("INSERT a SELECT * FROM b", &["a", "b"]);
    known("INSERT IGNORE INTO a (x, y) VALUES (?, ?) ON DUPLICATE KEY UPDATE x = ?", &["a"]);
    known("INSERT OR REPLACE INTO a VALUES (?)", &["a"]);
    known("REPLACE a SET x = REPLACE(y, ?, ?)", &["a"]);
    known("UPDATE a, b SET a.x = b.x, a.y = ? WHERE a.id = b.id", &["a", "b"]);
    known("UPDATE a JOIN b ON a.id = b.id SET a.x = ?", &["a", "b"]);
    known("DELETE x FROM a AS x JOIN b USING (id) WHERE b.y = ?", &["a", "b"]);
    known("DELETE FROM a USING a JOIN b ON a.id = b.id", &["a", "b"]);
    known("WITH q AS (SELECT * FROM c) UPDATE a SET x = (SELECT MAX(x) FROM q)", &["c", "a", "q"]);
    for unknown in ["TRUNCATE a", "CREATE TABLE a (b INT)", "CALL p(?)", "SELECT * FROM JSON_TABLE(?, ?) x", "SHOW TABLES", "SELECT * FROM a,", "SELECT * FROM a JOIN"] {
        assert_eq!(tables_of(unknown), Tables::Unknown, "{unknown}");
    }
    assert_eq!(tables_of("SELECT NOW()"), Tables::Unknown, "no table");
    known("UPDATE LOW_PRIORITY t SET a = ?", &["t"]);
    known("SELECT * FROM t WHERE a IN (SELECT b FROM u)", &["t", "u"]);
    assert_eq!(tables_of("SELECT * FROM"), Tables::Unknown);
    assert_ne!(table_tag(KEY, "wp_posts").unwrap(), table_tag(b"another key", "wp_posts").unwrap());
    assert_eq!(table_tag(KEY, "`WP_Posts`").unwrap(), table_tag(KEY, "wp_posts").unwrap());
    assert!(matches!(tags_of(KEY, "SELECT * FROM a JOIN b"), Ok(Tables::Known(found)) if found.len() == 2 && !found.contains(&"a".to_string())));
}

#[test]
fn hostile_keys_and_answers_never_panic() {
    let mut cache = Cache::new(Settings { max_entries: 8, max_bytes: 4_096, max_entry_bytes: 512, ..Settings::default() });
    let mut state = 0x2545_f491_4f6c_dd1du64;
    for round in 0..5_000u64 {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let key = state.to_le_bytes()[..(state % 8) as usize].to_vec();
        let answer = vec![0u8; (state % 700) as usize];
        match state % 4 {
            0 => {
                cache.put(&key, &answer, &tags(&["a"]), round);
            }
            1 => {
                let _ = cache.get(&key, round);
            }
            2 => {
                cache.write(&tags(&["a"]));
            }
            _ => {
                cache.write(&Tables::Unknown);
            }
        }
        assert!(cache.len() <= 8 && cache.bytes() <= 4_096);
    }
}
