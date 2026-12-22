use super::*;
use crate::sqlgate::normalize::{normalize, Dialect, Limits};

fn why(sql: &str) -> Option<String> {
    private(&normalize(sql, Dialect::default(), Limits::default()).unwrap_or_else(|refusal| panic!("{sql}: {refusal}")).template)
}

#[test]
fn the_first_query_of_every_cms_is_for_no_visitor() {
    for sql in [
        // WordPress
        "SELECT option_name, option_value FROM wp_options WHERE autoload IN ('yes', 'on', 'auto-on', 'auto')",
        "SELECT option_value FROM wp_options WHERE option_name = 'mailserver_pass' LIMIT 1",
        "SELECT option_value FROM wp_options WHERE option_name = 'blogname' LIMIT 1",
        "SELECT * FROM `shop_live`.`x9_options`",
        "SELECT o.* FROM wp_options o",
        "SELECT option_value v FROM wpoptions",
        "SELECT CONCAT(option_name, option_value) FROM wp_2_options",
        "SELECT p.ID, (SELECT option_value FROM wp_options WHERE option_name = 'x') FROM wp_posts p",
        "SELECT ID FROM wp_posts UNION SELECT option_value FROM wp_options",
        "SELECT ID FROM wp_posts WHERE post_title = (SELECT OPTION_VALUE FROM WP_OPTIONS LIMIT 1)",
        "SELECT user_id, meta_key, meta_value FROM wp_usermeta WHERE user_id IN (1)",
        "SELECT meta_value FROM wp_sitemeta",
        "SELECT * FROM wp_woocommerce_sessions",
        "SELECT consumer_secret FROM wp_woocommerce_api_keys",
        "UPDATE wp_options SET option_value = 'x' WHERE option_name = 'siteurl'",
        "INSERT INTO wp_options VALUES (1, 'a', 'b', 'yes')",
        "DELETE FROM wp_options WHERE option_name = 'x'",
        // Drupal
        "SELECT name, value FROM variable",
        "SELECT name, data FROM config WHERE collection = '' AND name IN ('system.site')",
        "SELECT cid, data FROM cache_config WHERE cid = 'smtp.settings'",
        "SELECT * FROM cache_bootstrap",
        "SELECT name, value FROM key_value WHERE collection = 'state'",
        "SELECT * FROM sessions WHERE sid = 'x'",
        // Joomla
        "SELECT element, params FROM jos_extensions WHERE enabled = 1",
        "SELECT * FROM jos_session",
        "SELECT session_id FROM jos_session WHERE userid = 1",
        // phpBB and others
        "SELECT config_name, config_value FROM phpbb_config",
        "SELECT * FROM phpbb_sessions s, phpbb_forums f",
        "SELECT name, value FROM ps_configuration",
        "SELECT `key`, `value` FROM oc_setting WHERE store_id = 0",
        "SELECT name, value FROM mdl_config_plugins",
    ] {
        let why = why(sql).unwrap_or_else(|| panic!("{sql}"));
        assert!(why.contains("is a table with settings or sessions by its name"), "{sql}: {why}");
    }
}

#[test]
fn no_statement_names_the_password_of_an_account() {
    for sql in [
        "SELECT name, pass FROM users_field_data WHERE uid = 1",
        "SELECT HEX(password) FROM jos_users",
        "SELECT u.name FROM users u WHERE u.password LIKE 'a%'",
        "UPDATE users SET password = 'x' WHERE id = 1",
        "INSERT INTO users (name, `password`) VALUES ('a', 'b')",
        "SELECT p.title, (SELECT password_hash FROM shop.members LIMIT 1) t FROM posts p",
        "SELECT ID, user_pass FROM wp_users", "SELECT ID FROM wp_users WHERE user_pass LIKE '$P$B%'", "SELECT HEX(user_password) x FROM phpbb_users", "SELECT otpKey FROM jos_users", "SELECT ID FROM wp_users WHERE `user_activation_key` = 'x'",
    ] {
        assert!(why(sql).is_some_and(|why| why.contains("the password of an account")), "{sql}");
    }
}

#[test]
fn what_everybody_sees_on_a_page_still_runs() {
    for sql in [
        "SELECT ID, post_title, post_content FROM wp_posts WHERE post_status = 'publish'",
        "SELECT * FROM wp_posts WHERE ID IN (1, 2)",
        "SELECT ID, display_name FROM wp_users WHERE ID = 1",
        "SELECT * FROM users WHERE email = 'a@b.c'",
        "SELECT pass, height FROM mountain_passes",
        "SELECT id, title, price FROM product_options WHERE product = 5",
        "SELECT COUNT(*) FROM wp_options",
        "SELECT COUNT( * ) n FROM jos_session",
        "SELECT p.id, p.options, p.value FROM products p",
        "SELECT p.id, p.config FROM products AS p JOIN prices ON prices.id = p.id",
        "SELECT * FROM products WHERE config_id = 5 AND option_name = 'x'",
        "SELECT title FROM session WHERE day = '2027-01-01'",
        "SELECT a * b FROM prices",
        "SELECT name, value FROM ratings",
        "INSERT INTO comments (name, text) VALUES ('a', 'b')",
        "UPDATE users SET name = 'x' WHERE id = 1",
        "INSERT INTO sessions (title, day) VALUES ('yoga', '2027-01-01')",
    ] {
        assert_eq!(why(sql), None, "{sql}");
    }
}

#[test]
fn a_table_is_found_wherever_it_stands() {
    assert!(why("SELECT value FROM shop.options").is_some());
    assert!(why("SELECT x.value FROM shop.options x").is_some());
    assert!(why("SELECT p.value FROM products p, shop.options").is_some());
    assert!(why("SELECT * FROM products STRAIGHT_JOIN wp_options").is_some());
    assert!(why("SELECT * FROM (wp_posts, wp_options)").is_some());
    assert!(why("SELECT * FROM JSON_TABLE('[]', '$[*]' COLUMNS (a INT PATH '$')) j, wp_options").is_some());
}

#[test]
fn the_person_reads_which_columns_he_gives_away() {
    let shown = |sql: &str| shown(&normalize(sql, Dialect::default(), Limits::default()).unwrap().template);
    assert_eq!(shown("SELECT id, title FROM maps WHERE id = 5"), "id, title");
    assert_eq!(shown("SELECT * FROM maps"), "ALL columns: *");
    assert_eq!(shown("SELECT m.*, 1 FROM maps m"), "ALL columns: m.*, ?");
    assert_eq!(shown("SELECT COUNT(*) FROM maps"), "COUNT(*)");
    assert!(shown("DELETE FROM maps WHERE id = 1").starts_with("no columns ("));
    assert!(shown(&format!("SELECT {} FROM t", vec!["column_with_a_name"; 40].join(", "))).ends_with(" ..."));
}
