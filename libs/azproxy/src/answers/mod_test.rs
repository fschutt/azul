use super::*;

fn question(text: &str) -> Question {
    Question { flags: 0, charset: 45, sets: Vec::new(), text: text.to_string(), counts: false }
}

fn said(bytes: usize) -> Said {
    Said { rows: Arc::from(vec![7u8; bytes]), count: None }
}

fn key(text: &str) -> Key {
    key_of([text.as_bytes()].into_iter())
}

fn answers(most: usize) -> Answers {
    let answers = Answers::new(most);
    assert!(!answers.may_keep(&[]), "nothing is known of the tables yet");
    let _ = answers.set_behind(Some(Behind { database: "shop".to_string(), tables: ["posts", "options", "sales", "orders", "terms"].map(str::to_string).into(), views: ["sales".to_string()].into(), more: ["orders".to_string()].into(), unique: [("options".to_string(), [("id".to_string(), false), ("name".to_string(), true)].into())].into(), rooms: [("options".to_string(), [("name".to_string(), rows::Room::Letters(10))].into())].into(), ..Behind::default() }));
    answers
}

fn is_kept(answers: &Answers, text: &str) -> bool {
    matches!(answers.get(&key(text)), Found::Kept(_))
}

/// Asks `text` twice, as two pages do.
fn keep(answers: &Answers, text: &str, bytes: usize, took_ms: u64) {
    for _ in 0..2 {
        let tick = answers.written.now();
        answers.put(key(text), question(text), said(bytes), &["posts".to_string()], tick, Duration::from_millis(took_ms));
    }
}

#[test]
fn an_answer_is_good_until_one_of_its_tables_is_written() {
    let answers = answers(1 << 20);
    let tick = answers.written.now();
    answers.put(key("a"), question("a"), said(10), &["posts".to_string()], tick, Duration::ZERO);
    assert_eq!(answers.get(&key("a")), Found::Missing, "asked once is not kept");
    keep(&answers, "a", 10, 1);
    assert_eq!(answers.get(&key("a")), Found::Kept(said(10)));
    answers.ran("UPDATE options SET a = 1");
    assert!(is_kept(&answers, "a"));
    answers.ran("UPDATE posts SET a = 1");
    assert_eq!(answers.get(&key("a")), Found::Written);
    keep(&answers, "a", 10, 1);
    answers.ran("SET autocommit = 1");
    assert_eq!(answers.get(&key("a")), Found::Written, "what a transaction wrote is seen from now on");
    // One that was asked before the write came is no answer from after it.
    let tick = answers.written.now();
    answers.ran("UPDATE posts SET a = 2");
    answers.put(key("a"), question("a"), said(11), &["posts".to_string()], tick, Duration::ZERO);
    assert_eq!(answers.get(&key("a")), Found::Written);
}

/// The thread that asks the answers again is at work when the write is told, and waits only after it.
#[test]
fn a_write_that_is_told_while_nobody_waits_ends_the_next_wait_at_once() {
    let told: [(&str, fn(&Answers)); 5] = [
        ("a write", |answers| answers.ran("UPDATE posts SET a = 1")),
        ("a write of one row", |answers| answers.ran("UPDATE options SET a = 1 WHERE name = 'x'")),
        ("the end of a transaction", |answers| answers.ran("COMMIT")),
        ("a write that the relay read", |answers| answers.wrote(&Tables::Known(vec!["posts".to_string()]))),
        ("a write on another server", |answers| answers.heard(&Tables::Unknown)),
    ];
    for (what, tell) in told {
        let answers = answers(1 << 20);
        assert!(!answers.lock().has_news, "{what}");
        tell(&answers);
        let began = Instant::now();
        answers.wait(Duration::from_secs(60));
        assert!(began.elapsed() < Duration::from_secs(30), "{what}");
        assert!(!answers.lock().has_news, "{what}: the wait after it would end at once too");
    }
}

#[test]
fn a_write_that_nobody_can_read_and_one_with_a_trigger_count_for_every_table() {
    for sql in ["CALL close_the_books()", "ALTER TABLE options ADD x INT", "DELETE FROM orders WHERE id = 1"] {
        let answers = answers(1 << 20);
        keep(&answers, "a", 10, 1);
        answers.ran(sql);
        assert_eq!(answers.get(&key("a")), Found::Written, "{sql}");
        assert_eq!(answers.take_untold(), Some(Tables::Unknown), "{sql}");
    }
    let answers = answers(1 << 20);
    assert!(!answers.may_keep(&["posts".to_string(), "sales".to_string()]), "a view");
    assert_eq!(answers.take_untold(), None);
    answers.ran("INSERT INTO posts VALUES (1)");
    assert_eq!((answers.take_untold(), answers.take_untold()), (Some(Tables::Known(vec!["posts".to_string()])), None), "said once");
    answers.heard(&Tables::Known(vec!["posts".to_string()]));
    assert_eq!(answers.take_untold(), None, "what another server said is not said back");
}

/// As the background does it: what is old, and each of it is asked now.
fn take_old(answers: &Answers) -> Vec<(Key, Arc<Question>)> {
    answers.old(10).into_iter().filter(|old| answers.begins(old).is_some()).map(|old| (old.key, old.question)).collect()
}

/// A line of old answers stands behind few connections: a page waits only for the one that is asked at this moment.
#[test]
fn nobody_waits_for_an_answer_that_is_not_asked_yet_and_what_a_page_asked_meanwhile_is_not_asked_again() {
    let answers = answers(1 << 20);
    keep(&answers, "a", 10, 900);
    answers.ran("UPDATE posts SET a = 1");
    let old = answers.old(10);
    assert_eq!(old.len(), 1);
    let began = Instant::now();
    for _ in 0..60 {
        assert_eq!(answers.get(&key("a")), Found::Written);
    }
    assert!(began.elapsed() < Duration::from_secs(60), "the page asks at once, and does not wait almost two seconds each time: {:?}", began.elapsed());
    keep(&answers, "a", 10, 1);
    assert_eq!(answers.begins(&old[0]), None, "the answer of the page is new");
    assert!(is_kept(&answers, "a"));
}

#[test]
fn an_old_answer_is_asked_again_once_and_the_page_that_waits_for_it_gets_it() {
    let answers = answers(1 << 20);
    keep(&answers, "a", 10, 500);
    assert!(take_old(&answers).is_empty());
    answers.ran("UPDATE posts SET a = 1");
    let old = take_old(&answers);
    assert_eq!(old.iter().map(|(_, question)| question.text.as_str()).collect::<Vec<_>>(), ["a"]);
    assert!(take_old(&answers).is_empty(), "it is on its way");
    let tick = answers.written.now();
    std::thread::scope(|scope| {
        let waits = scope.spawn(|| answers.get(&key("a")));
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(answers.came(&key("a"), tick, Again::Said(said(10))), Turn::Same);
        assert_eq!(waits.join().unwrap(), Found::Kept(said(10)));
    });
    answers.ran("UPDATE posts SET a = 2");
    assert!(take_old(&answers).is_empty(), "once a second");
    let counts = answers.counts();
    assert_eq!((counts.again, counts.same), (1, 1));
    // One that failed is nobody's answer, and a page does not wait for it.
    assert_eq!(answers.came(&key("a"), answers.written.now(), Again::NoAnswer), Turn::Left);
    assert_eq!(answers.get(&key("a")), Found::Written);
}

#[test]
fn the_cap_holds_and_what_saves_the_least_time_goes_first() {
    let answers = answers(20_000);
    keep(&answers, "slow", 1_000, 200);
    for at in 0..40 {
        keep(&answers, &format!("quick {at}"), 1_000, 1);
        assert!(answers.counts().bytes <= 20_000, "{:?}", answers.counts());
    }
    assert!(is_kept(&answers, "slow"));
    keep(&answers, "a whole table", MOST_ANSWER + 1, 900);
    assert_eq!(answers.get(&key("a whole table")), Found::Missing);
    assert!(is_kept(&answers, "slow"));
    assert_eq!((cap(4 << 30, 1), cap(1 << 30, 10), cap(0, 0)), (64 << 20, (1 << 30) / 100, 0));
}

#[test]
fn a_count_belongs_to_its_rows() {
    let answers = answers(1 << 20);
    let counting = Question { counts: true, ..question("a") };
    let mut tick = 0;
    for _ in 0..2 {
        tick = answers.written.now();
        answers.put(key("a"), counting.clone(), said(10), &[], tick, Duration::ZERO);
    }
    assert_eq!(answers.get(&key("a")), Found::Kept(said(10)), "nobody may ask for the count");
    let count: Arc<[u8]> = Arc::from([1u8, 2].as_slice());
    answers.put_count(&key("a"), tick - 1, Arc::clone(&count));
    assert_eq!(answers.get(&key("a")), Found::Kept(said(10)), "a count of rows of another moment");
    let before = answers.counts().bytes;
    answers.put_count(&key("a"), tick, Arc::clone(&count));
    assert_eq!((answers.get(&key("a")), answers.counts().bytes), (Found::Kept(Said { count: Some(count), ..said(10) }), before + 2));
}

#[test]
fn what_a_cascade_wrote_in_a_transaction_is_old_after_the_commit() {
    for write in ["DELETE FROM orders WHERE id = 1", "CALL close_the_books()"] {
        let answers = answers(1 << 20);
        keep(&answers, "a", 10, 1);
        for sql in ["START TRANSACTION", "START TRANSACTION", write, write] {
            answers.ran(sql);
        }
        assert_eq!(answers.get(&key("a")), Found::Written);
        // The thread of the background asks it again before the transaction ends, and sees what was there before it.
        let old = take_old(&answers);
        assert_eq!(old.len(), 1);
        let tick = answers.written.now();
        assert_eq!(answers.came(&key("a"), tick, Again::Said(said(10))), Turn::Same);
        assert!(is_kept(&answers, "a"));
        answers.ran("COMMIT");
        answers.ran("COMMIT");
        assert_eq!(answers.get(&key("a")), Found::Written, "{write}: given after the COMMIT, from before it");
    }
}

#[test]
fn an_answer_over_a_view_that_is_known_later_goes() {
    let answers = Answers::new(1 << 20);
    let _ = answers.set_behind(Some(Behind::default()));
    keep(&answers, "a", 10, 1);
    let _ = answers.set_behind(Some(Behind { views: ["posts".to_string()].into(), ..Behind::default() }));
    assert_eq!(answers.get(&key("a")), Found::Missing);
}

#[test]
fn another_reading_of_the_tables_says_which_answers_may_be_wrong() {
    let set = |names: &[&str]| names.iter().map(|name| (*name).to_string()).collect::<HashSet<String>>();
    let first = Behind { database: "shop".to_string(), tables: set(&["posts", "options", "orders"]), more: set(&["orders"]), ..Behind::default() };
    let after = |change: &dyn Fn(&mut Behind)| {
        let answers = Answers::new(1 << 20);
        let mut now = first.clone();
        change(&mut now);
        let _ = answers.set_behind(Some(first.clone()));
        answers.set_behind(Some(now))
    };
    let tables = |names: &[&str]| Changed::Tables(names.iter().map(|name| (*name).to_string()).collect());
    assert_eq!(Answers::new(1).set_behind(Some(first.clone())), Changed::Nothing, "nothing was kept before");
    assert_eq!((after(&|_| {}), after(&|now| now.more.clear())), (Changed::Nothing, Changed::Nothing));
    let new = after(&|now| {
        now.tables.insert("logs".to_string());
        now.unique.insert("logs".to_string(), [("id".to_string(), false)].into());
    });
    assert_eq!(new, Changed::Nothing, "no answer over it was kept");
    assert_eq!(after(&|now| now.more.extend(["posts".to_string()])), Changed::Everything);
    assert_eq!(after(&|now| now.database = "other".to_string()), Changed::Everything);
    assert_eq!(after(&|now| now.unique.extend([("options".to_string(), [("name".to_string(), false)].into())])), tables(&["options"]));
    assert_eq!(after(&|now| now.rooms.extend([("options".to_string(), [("name".to_string(), rows::Room::Letters(10))].into())])), tables(&["options"]));
    assert_eq!(after(&|now| now.computed.extend(["posts".to_string(), "options".to_string()])), tables(&["options", "posts"]));
    assert_eq!(after(&|now| now.views.extend(["posts".to_string()])), tables(&["posts"]));
    assert_eq!(after(&|now| now.tables.retain(|name| name != "posts")), tables(&["posts"]));
}

#[test]
fn a_change_of_the_tables_on_another_server_is_looked_at() {
    let answers = answers(1 << 20);
    assert!(answers.take_look());
    answers.heard(&Tables::Unknown);
    assert!(answers.take_look());
}

/// A page that nobody asked for in a long time, and whose post is taken away then: without the database it does not come back.
#[test]
fn what_was_written_after_an_answer_is_not_given_without_the_database_either() {
    let answers = answers(1 << 20);
    keep(&answers, "the post", 10, 1);
    // Other posts are written, and nobody wants this one meanwhile.
    for number in 0..2 {
        answers.ran(&format!("UPDATE posts SET a = {number}"));
        let old = take_old(&answers);
        assert_eq!(old.len(), 1);
        assert_eq!(answers.came(&old[0].0, answers.written.now(), Again::Said(said(10))), Turn::Same);
        std::thread::sleep(PAUSES[1] + Duration::from_millis(100));
    }
    // Now it is this one: nobody asks for the answer again.
    answers.ran("DELETE FROM posts WHERE id = 17");
    assert!(take_old(&answers).is_empty());
    assert_eq!(answers.get(&key("the post")), Found::Written);
    answers.set_down(true);
    assert_eq!(answers.get_any(&key("the post")), Found::Written, "a post that was deleted is shown again while the database is away");
}

#[test]
fn a_write_that_is_tried_without_the_database_takes_no_page_away_and_one_of_another_server_does() {
    let answers = answers(1 << 20);
    keep(&answers, "the post", 10, 1);
    answers.set_down(true);
    answers.ran("UPDATE posts SET a = 1");
    answers.wrote(&Tables::Known(vec!["posts".to_string()]));
    assert_eq!(answers.get_any(&key("the post")), Found::Kept(said(10)), "WordPress tries to write all the time");
    // The other server still reaches the database.
    answers.heard(&Tables::Known(vec!["posts".to_string()]));
    assert_eq!(answers.get_any(&key("the post")), Found::Written);
}

/// An answer that is asked again and is another one, though no app wrote its table, says that somebody writes past every proxy.
#[test]
fn an_answer_that_changed_without_a_write_says_that_somebody_else_wrote() {
    let answers = answers(1 << 20);
    let is_foreign = || answers.is_foreign_after(Duration::ZERO);
    assert_eq!(answers.watched().longest(), LONGEST);
    answers.set_watched(Watched::InTurn);
    assert_eq!(answers.watched().longest(), Duration::from_secs(600), "a change of somebody else is seen after this time at most");
    keep(&answers, "the post", 10, 1);
    let again = |bytes: usize| answers.came_again(&key("the post"), answers.written.now(), Again::Said(said(bytes)));
    again(10);
    assert!(!is_foreign());
    // An app wrote: here, or on another server whose word comes a moment later.
    answers.ran("UPDATE posts SET a = 1");
    again(11);
    assert!(!is_foreign());
    again(12);
    assert!(!answers.is_foreign(), "the word may be on its way");
    answers.heard(&Tables::Known(vec!["posts".to_string()]));
    assert!(!is_foreign());
    again(12);
    again(13);
    assert!(is_foreign());
    again(14);
    assert!(!is_foreign(), "one that changes by itself does not say it again and again");
}

#[test]
fn every_answer_is_asked_in_turn_while_the_site_has_visitors() {
    let answers = answers(1 << 20);
    answers.set_watched(Watched::InTurn);
    keep(&answers, "the post", 10, 1);
    // It is so old, and nobody asked it since.
    let old = |ago: u64| {
        let mut inner = answers.lock();
        let entry = inner.entries.get_mut(&key("the post")).unwrap();
        let at = Instant::now().checked_sub(Duration::from_secs(ago)).unwrap();
        (entry.at, entry.last_round, entry.rounds, entry.asking) = (at, Some(at), 9, None);
    };
    old(400);
    assert!(take_old(&answers).is_empty());
    old(500);
    assert_eq!(take_old(&answers).len(), 1);
    answers.set_visited(false);
    old(5_000);
    answers.lock().entries.get_mut(&key("the post")).unwrap().rounds = 0;
    assert!(take_old(&answers).is_empty(), "nobody looks at the site");
    answers.set_visited(true);
    assert_eq!(take_old(&answers).len(), 1);
}

/// No grammar decides which tables a question reads: each name in it that is a table counts.
#[test]
fn every_table_whose_name_stands_in_a_question_counts() {
    let answers = answers(1 << 20);
    let of = |text: &str, read: &[&str]| answers.tables_read(text, &read.iter().map(|name| (*name).to_string()).collect::<Vec<_>>());
    let all = |names: &[&str]| Some(names.iter().map(|name| (*name).to_string()).collect::<Vec<_>>());
    assert_eq!(of("SELECT a FROM posts WHERE b = 'options'", &["posts"]), all(&["posts"]), "a text is no name");
    // A place that the reader of the tables did not know: it still counts.
    assert_eq!(of("SELECT a FROM posts SOMETHING NEW `Options` WHERE x IN (TABLE terms)", &["posts"]), all(&["options", "posts", "terms"]));
    assert_eq!(of("SELECT a FROM posts, \"terms\"", &["posts"]), all(&["posts", "terms"]));
    assert_eq!(of("SELECT p.options FROM shop.posts AS p", &["posts"]), all(&["options", "posts"]), "one too many is no harm");
    assert_eq!((of("SELECT a FROM archive.posts", &["posts"]), of("SELECT a FROM made_now", &["made_now"])), (None, None));
    assert_eq!(answers.tables_written("INSERT INTO posts SELECT * FROM terms", Tables::Known(vec!["posts".to_string()])), Tables::Known(vec!["posts".to_string(), "terms".to_string()]));
    assert_eq!(answers.tables_written("CALL p()", Tables::Unknown), Tables::Unknown);
}

/// WordPress writes one of its settings at a time: the others are as they were.
#[test]
fn a_write_to_one_row_leaves_the_answers_about_other_rows_alone() {
    let answers = answers(1 << 20);
    let texts = ["SELECT value FROM options WHERE name = 'title'", "SELECT value FROM options WHERE name = 'cron'", "SELECT * FROM options WHERE autoload = 'yes'"];
    let ask_all = || for text in texts {
        for _ in 0..2 {
            answers.put(key(text), question(text), said(10), &["options".to_string()], answers.written.now(), Duration::ZERO);
        }
    };
    let good = || texts.map(|text| is_kept(&answers, text));
    ask_all();
    answers.ran("UPDATE options SET value = '1' WHERE name = 'cron'");
    assert_eq!(good(), [true, false, false]);
    ask_all();
    answers.ran("INSERT INTO options (name, value) VALUES ('cron', '2') ON DUPLICATE KEY UPDATE value = VALUES(value)");
    assert_eq!(good(), [true, false, false]);
    ask_all();
    answers.ran("DELETE FROM options WHERE name = 'title_and_more'");
    assert_eq!(good(), [false, false, false], "the column takes ten letters: it may be another name");
    ask_all();
    answers.ran("UPDATE options SET value = '1'");
    assert_eq!(good(), [false, false, false]);
    ask_all();
    answers.ran("UPDATE options SET value = '1' WHERE name = 'cron'");
    answers.ran("COMMIT");
    assert_eq!(good(), [false, false, false], "what a transaction wrote is seen from now on");
    ask_all();
    for number in 0..written::MOST_ROWS + 1 {
        answers.ran(&format!("UPDATE options SET value = '1' WHERE name = 'n{number}'"));
    }
    assert_eq!(good(), [false, false, false], "more than are remembered count for the table");
}

#[test]
fn a_database_that_only_we_write_to_is_not_asked_whether_somebody_else_did() {
    let answers = answers(1 << 20);
    answers.set_word(OwnersWord::OnlyOurs);
    assert!(answers.is_only_ours());
    assert_eq!(answers.oldest(OwnersWord::OnlyOurs), Duration::from_secs(86_400));
    for text in ["the post", "the menu"] {
        keep(&answers, text, 10, 1);
        assert!(is_kept(&answers, text));
    }
    assert!(take_old(&answers).is_empty());
    // One in a minute is compared, so that a wrong word of the owner is found.
    let ago = Instant::now().checked_sub(Duration::from_secs(3_600)).unwrap();
    answers.lock().entries.values_mut().for_each(|entry| entry.at = ago);
    let taken = take_old(&answers);
    let [(asked, _)] = &taken[..] else { panic!("one answer, not {}", taken.len()) };
    assert!(take_old(&answers).is_empty(), "the next one after a minute");
    answers.came_again(asked, answers.written.now(), Again::Said(said(10)));
    assert!(!answers.is_foreign_after(Duration::ZERO) && answers.is_only_ours());
    answers.came_again(asked, answers.written.now(), Again::Said(said(11)));
    assert!(answers.is_foreign_after(Duration::ZERO) && !answers.is_only_ours());
    assert_eq!(answers.counts().word, OwnersWord::Disproved);
    assert!(answers.counts().words((0, 0)).unwrap().contains("somebody else wrote"));
}

/// What the app of a server writes that does not answer, nobody here hears.
#[test]
fn while_a_server_is_silent_its_writes_are_looked_for_and_do_not_disprove_the_owner() {
    let answers = answers(1 << 20);
    answers.set_word(OwnersWord::OnlyOurs);
    answers.set_watched(Watched::InTurn);
    keep(&answers, "the post", 10, 1);
    let ago = Instant::now().checked_sub(LONGEST_IN_TURN).unwrap();
    answers.lock().entries.values_mut().for_each(|entry| entry.at = ago);
    assert!(is_kept(&answers, "the post"));
    let silent = Instant::now();
    answers.set_hears_at(Hears::NotAll, silent);
    assert!(!is_kept(&answers, "the post") && !answers.is_only_ours());
    assert!(answers.counts().words((0, 0)).unwrap().contains("a server of the network does not answer"));
    let taken = take_old(&answers);
    let [(asked, _)] = &taken[..] else { panic!("one answer, not {}", taken.len()) };
    answers.came_again(asked, answers.written.now(), Again::Said(said(11)));
    assert!(answers.is_foreign_after(Duration::ZERO));
    keep(&answers, "a list", 10, 1);
    assert!(is_kept(&answers, "a list"));
    // Nobody may ever tell what it wrote. That it is still silent does not begin its silence anew.
    answers.set_hears_at(Hears::NotAll, silent + Duration::from_secs(9));
    answers.set_hears_at(Hears::All, silent + Duration::from_secs(10));
    assert!(answers.is_only_ours() && !is_kept(&answers, "a list"));
    assert!(!answers.counts().words((0, 0)).unwrap_or_default().contains("does not answer"));
}

/// One lost answer a minute would otherwise make everything old once a minute, and the word of the owner would cost more than it saves.
#[test]
fn a_server_that_misses_one_look_makes_no_answer_old() {
    let answers = answers(1 << 20);
    answers.set_word(OwnersWord::OnlyOurs);
    answers.set_watched(Watched::InTurn);
    keep(&answers, "the post", 10, 1);
    let silent = Instant::now();
    answers.set_hears_at(Hears::NotAll, silent);
    answers.set_hears_at(Hears::All, silent + Duration::from_secs(3));
    assert!(answers.is_only_ours() && is_kept(&answers, "the post"));
}

/// The count of all rows is asked for each time an answer is asked again, also when the page never wanted it.
#[test]
fn a_count_that_nobody_had_is_no_change_and_an_answer_that_fails_waits_for_its_turn() {
    let answers = answers(1 << 20);
    answers.set_watched(Watched::InTurn);
    keep(&answers, "the post", 10, 1);
    let with_count = Said { count: Some(Arc::from(&b"3"[..])), ..said(10) };
    assert_eq!(answers.came(&key("the post"), answers.written.now(), Again::Said(with_count.clone())), Turn::Same);
    assert_eq!(answers.came(&key("the post"), answers.written.now(), Again::Said(Said { count: Some(Arc::from(&b"4"[..])), ..with_count })), Turn::Another);
    answers.lock().entries.get_mut(&key("the post")).unwrap().at = Instant::now().checked_sub(Duration::from_secs(500)).unwrap();
    assert_eq!(take_old(&answers).len(), 1);
    assert_eq!(answers.came(&key("the post"), answers.written.now(), Again::NoAnswer), Turn::Left);
    assert!(take_old(&answers).is_empty(), "not at once again");
    // An answer that is not one to keep now takes the kept one away; no answer does not.
    assert!(is_kept(&answers, "the post"));
    assert_eq!(answers.came(&key("the post"), answers.written.now(), Again::NotToKeep), Turn::Gone);
    assert_eq!((answers.get(&key("the post")), answers.counts().bytes), (Found::Missing, 0));
}

#[test]
fn an_answer_that_is_too_old_is_told_apart_from_one_that_a_write_made_old() {
    let answers = answers(1 << 20);
    keep(&answers, "the post", 10, 1);
    answers.lock().entries.get_mut(&key("the post")).unwrap().at = Instant::now().checked_sub(LONGEST).unwrap();
    assert_eq!(answers.get(&key("the post")), Found::TooOld);
    assert_eq!(answers.get_any(&key("the post")), Found::Kept(said(10)), "good enough while the database is away");
}

/// A page that is made while something is written may be from before it.
#[test]
fn the_last_write_is_known_whoever_wrote() {
    let answers = answers(1 << 20);
    let long_ago = || answers.last_write_ms.store(0, Ordering::SeqCst);
    std::thread::sleep(Duration::from_millis(30));
    let is_quiet = || answers.quiet_for() >= Duration::from_millis(20);
    assert!(is_quiet());
    let transient = "UPDATE wp_options SET option_value = '1' WHERE option_name = '_transient_doing_cron'";
    for sql in ["SELECT 1", "SET NAMES utf8mb4", "COMMIT", transient, "COMMIT"] {
        answers.ran(sql);
        assert!(is_quiet(), "{sql}");
    }
    answers.ran("UPDATE options SET value = '1' WHERE name = 'title'");
    assert!(!is_quiet());
    long_ago();
    answers.heard(&Tables::Known(vec!["posts".to_string()]));
    assert!(!is_quiet(), "another server wrote");
    long_ago();
    answers.ran("COMMIT");
    assert!(!is_quiet(), "what a transaction wrote is seen from now on");
}
