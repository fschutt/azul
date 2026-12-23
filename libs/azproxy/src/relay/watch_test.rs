use super::*;

fn seen(tick: u64, of: &[(&str, &str)]) -> Seen {
    Seen { tick, times: of.iter().map(|(name, time)| ((*name).to_string(), (*time).to_string())).collect() }
}

#[test]
fn a_time_that_moved_without_a_known_write_is_a_write_of_somebody_else() {
    let before = seen(7, &[("wp_options", "10:00:00"), ("wp_posts", "09:00:00"), ("wp_gone", "-"), ("wp_users", "08:00:00")]);
    let now = times(["10:00:31|wp_options", "10:00:12|WP_Posts", "08:00:00|wp_users", "-|wp_new"].iter().map(|line| (*line).to_string()).collect());
    assert_eq!(foreign(&before, &now, |name| name == "wp_options"), ["wp_gone", "wp_new", "wp_posts"]);
    assert_eq!(foreign(&seen(8, &[("wp_users", "08:00:00")]), &times(vec!["08:00:00|wp_users".to_string()]), |_| false), Vec::<String>::new());
}

#[test]
fn the_word_of_it_names_the_table_for_everybody_who_listens() {
    use crate::sqlgate::resultcache::{tables_of, Tables};
    let words = word_of(&["wp_posts".to_string(), "a`b".to_string()]);
    assert_eq!(words.len(), 1);
    assert_eq!(tables_of(&words[0]), Tables::Known(vec!["wp_posts".to_string()]));
    assert_eq!(crate::kept::marks::effect("CALL written_past_the_proxy()"), crate::kept::marks::Effect::Writes(Tables::Unknown));
}
