use super::*;

fn seen(tick: u64, of: &[(&str, &str)]) -> Seen {
    Seen { tick, times: of.iter().map(|(name, time)| ((*name).to_string(), (*time).to_string())).collect() }
}

#[test]
fn a_time_that_moved_without_a_known_write_is_a_write_of_somebody_else() {
    let before = seen(7, &[("wp_options", "10:00:00"), ("wp_posts", "09:00:00"), ("wp_gone", "-"), ("wp_users", "08:00:00")]);
    let now = times(["10:00:31|wp_options", "10:00:12|WP_Posts", "08:00:00|wp_users", "-|wp_new"].iter().map(|line| (*line).to_string()).collect());
    assert_eq!(foreign(&before, &now, |name| name == "wp_options"), ["wp_gone", "wp_new", "wp_posts"]);
    assert_eq!(foreign(&seen(8, &[("wp_users", "08:00:00")]), &times(vec!["-|wp_users".to_string()]), |_| false), Vec::<String>::new(), "the server was started again");
    assert_eq!(foreign(&seen(8, &[("wp_users", "08:00:00")]), &times(vec!["08:00:00|wp_users".to_string()]), |_| false), Vec::<String>::new());
}

#[test]
fn the_word_of_it_names_the_table_for_everybody_who_listens() {
    use crate::sqlgate::resultcache::{tables_of, Tables};
    let words = word_of(&["wp_posts".to_string(), "a`b".to_string()]);
    assert_eq!(words.len(), 1);
    assert_eq!(tables_of(&words[0]), Tables::Known(vec!["wp_posts".to_string()]));
    assert_eq!(crate::sqlgate::effect::effect(crate::refresh::SOMETHING), crate::sqlgate::effect::Effect::Writes(Tables::Unknown));
}

/// MySQL 8 keeps the times for a day: they count only when it took the word to give the ones of now.
#[test]
fn only_mysql_from_8_on_keeps_the_times() {
    for (version, keeps) in [("8.4.6", true), ("9.1.0", true), ("5.7.44-log", false), ("5.5.5-10.11.6-MariaDB-1", false), ("11.4.2-MariaDB", false), ("gateway", true)] {
        assert_eq!(keeps_times(version), keeps, "{version}");
    }
}
