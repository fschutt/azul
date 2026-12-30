use azul_storage::testing::TempDir;
use zeroize::Zeroizing;

use super::*;
use crate::answers::ahead::{Ahead, Guest, Names, Page, Running, Who};
use crate::relay::{
    backend::TlsMode,
    front::{tests::{db_as, App, Db, Packets, FAILS, PASSWORD}, Front, APP_USER, EVERYBODY},
    mysql::Dialer,
};

struct Bed {
    _dir: TempDir,
    front: Front,
    db: Db,
    target: Arc<Target>,
    answers: Arc<Answers>,
}

fn bed() -> Bed {
    bed_as("11.4.2-MariaDB-test")
}

fn bed_as(version: &'static str) -> Bed {
    // At a TiDB the background has connections of its own as long as the owner says nothing.
    bed_with(version, if version.contains("TiDB") { crate::relay::places::MOST } else { 4 })
}

/// With a word of the owner about the number of connections.
fn bed_with(version: &'static str, most: usize) -> Bed {
    let (dir, db, answers) = (TempDir::new("everybody"), db_as(version), Arc::new(Answers::new(1 << 20)));
    let dialer = Dialer::new("127.0.0.1", db.port, "real-user", Zeroizing::new("real password".into()), Some("wp"), &TlsMode::Disabled, Duration::from_secs(2)).unwrap();
    let told = Arc::clone(&answers);
    let target = Arc::new(Target::new(dialer, false, most, Duration::from_secs(2), Box::new(move |text| told.ran(text))).answering(Arc::clone(&answers)));
    attend(&target);
    let front = Front::open(&dir.path().join("relay").join("a.sock"), None, Zeroizing::new(PASSWORD.to_string()), Ok(Arc::clone(&target))).unwrap();
    until("what stands behind the tables is known", || answers.may_keep(&[]));
    // Without a word of the test the database answers with the number of the connection, which is another one now and then.
    db.says.lock().unwrap().extend([("SELECT @@SESSION", vec![vec!["NO_ZERO_DATE"]]), (POSTS, vec![vec!["7"], vec!["8"]]), (COUNT, vec![vec!["2"]])]);
    Bed { _dir: dir, front, db, target, answers }
}

fn until(what: &str, mut check: impl FnMut() -> bool) {
    for _ in 0..500 {
        if check() {
            return;
        }
        thread::sleep(Duration::from_millis(10));
    }
    panic!("not within five seconds: {what}");
}

const OPTIONS: &str = "SELECT option_value FROM wp_options WHERE option_name = 'blogname' LIMIT 1";
const POSTS: &str = "SELECT SQL_CALC_FOUND_ROWS ID FROM wp_posts LIMIT 0, 10";

fn signed_in(front: &Front, user: &str) -> App {
    let (app, said) = App::login(front, user, PASSWORD, Some("wp"), "mysql_native_password");
    assert_eq!(said[0], 0, "{}", String::from_utf8_lossy(&said));
    app
}

impl Bed {
    fn says(&self, start: &'static str, value: &'static str) {
        let mut says = self.db.says.lock().unwrap();
        says.retain(|(one, _)| *one != start);
        says.push((start, vec![vec![value]]));
    }

    fn app(&self, user: &str) -> App {
        signed_in(&self.front, user)
    }

    /// What a page of WordPress asks, and the answers.
    fn page(&self, user: &str) -> Vec<Packets> {
        let mut app = self.app(user);
        let all = [("SET NAMES utf8mb4", 1), ("SET SESSION sql_mode='NO_ZERO_DATE'", 1), ("SELECT @@SESSION.sql_mode", 5), (OPTIONS, 5), (POSTS, 6), (COUNT, 5)];
        let said = all.iter().map(|(text, count)| app.query(text, *count)).collect();
        app.send(COM_QUIT, b"");
        said
    }

    /// What the database was asked for a page since the last call: nothing of the background, which asks it all again.
    fn asked(&self) -> Vec<String> {
        thread::sleep(Duration::from_millis(50));
        self.db.seen.try_iter().filter(|line| line.contains(":03 ") && !line.contains("information_schema")).collect()
    }
}

#[test]
fn a_page_is_made_without_a_question_once_all_of_it_was_asked_twice() {
    let bed = bed();
    bed.says(OPTIONS, "My shop");
    let first = bed.page(EVERYBODY);
    assert_eq!((bed.answers.counts().entries, bed.page(EVERYBODY)), (0, first.clone()), "once is no reason to keep it");
    assert_eq!(bed.answers.counts().entries, 3, "the count of the rows is kept with its statement");
    bed.asked();
    assert_eq!(bed.page(EVERYBODY), first);
    assert_eq!(bed.asked(), Vec::<String>::new());
    assert_eq!(bed.answers.counts().given, 3);
    // The count of a statement that nobody said was to be counted: it is asked again behind it.
    let mut app = bed.app(EVERYBODY);
    for (text, count) in [("SET NAMES utf8mb4", 1), ("SET SESSION sql_mode='NO_ZERO_DATE'", 1), (OPTIONS, 5)] {
        app.query(text, count);
    }
    app.query(COUNT, 5);
    let texts: Vec<String> = bed.asked().iter().filter_map(|line| line.split_once(":03 ").map(|(_, text)| text.to_string())).filter(|text| text.starts_with("SELECT")).collect();
    assert_eq!(texts, [OPTIONS, COUNT]);
}

#[test]
fn a_write_of_anybody_is_seen_by_the_next_page() {
    let bed = bed();
    bed.says(OPTIONS, "My shop");
    let first = bed.page(EVERYBODY);
    bed.page(EVERYBODY);
    bed.says(OPTIONS, "Our shop");
    assert_eq!(bed.page(EVERYBODY), first, "nobody said that it was changed");
    let mut person = bed.app(APP_USER);
    person.query("UPDATE wp_options SET option_value = 'Our shop' WHERE option_name = 'blogname'", 1);
    let after = bed.page(EVERYBODY);
    assert!(String::from_utf8_lossy(&after[3].concat()).contains("Our shop"), "{after:?}");
    assert_eq!(after[4..], first[4..]);
}

#[test]
fn what_was_written_and_is_the_same_is_good_again_without_a_page_that_waits() {
    let bed = bed();
    bed.says(OPTIONS, "My shop");
    let first = bed.page(EVERYBODY);
    bed.page(EVERYBODY);
    bed.app(APP_USER).query("INSERT INTO wp_options (option_name, option_value) VALUES ('_transient_x', '1')", 1);
    until("the options were asked again", || bed.answers.counts().same >= 1);
    // The write is told before and after it, and one answer is asked again once a second.
    thread::sleep(Duration::from_millis(1_300));
    bed.asked();
    assert_eq!(bed.page(EVERYBODY), first);
    assert_eq!(bed.asked(), Vec::<String>::new());
}

/// Somebody adds a trigger in the console of the database: no proxy hears of it, and from then on a write of the posts is one of the settings too.
#[test]
fn a_trigger_that_comes_later_is_found_in_its_turn() {
    static TRIGGERS: &str = "SELECT event_object_table FROM information_schema.triggers";
    let bed = bed();
    for start in ["SELECT table_name FROM information_schema.views", TRIGGERS, "SELECT referenced_table_name FROM", "SELECT DISTINCT table_name FROM", "SELECT CONCAT("] {
        bed.says(start, "nothing");
    }
    let _ = bed.answers.set_behind(Some(behind(&bed.target).unwrap()));
    let start = Instant::now();
    let mut reading = Reading { next: start, known: Known::Since(start) };
    bed.says(OPTIONS, "My shop");
    let blogname = || String::from_utf8_lossy(&bed.page(EVERYBODY)[3].concat()).to_string();
    let write_a_post = || drop(bed.app(APP_USER).query("UPDATE wp_posts SET a = 1 WHERE ID = 7", 1));
    assert!((0..3).map(|_| blogname()).all(|name| name.contains("My shop")));
    bed.says(TRIGGERS, "wp_posts");
    bed.says(OPTIONS, "Our shop");
    reading.look(&bed.target, &bed.answers, start + LOOK_IN_TURN - Duration::from_secs(1));
    write_a_post();
    assert!(blogname().contains("My shop"), "nobody knows of it yet");
    bed.answers.set_visited(false);
    reading.look(&bed.target, &bed.answers, start + LOOK_IN_TURN);
    assert!(blogname().contains("My shop"), "without visitors nothing is asked");
    bed.answers.set_visited(true);
    reading.look(&bed.target, &bed.answers, start + LOOK_IN_TURN);
    assert!(blogname().contains("Our shop"), "what the write has left as it was is asked again");
    bed.says(OPTIONS, "Your shop");
    write_a_post();
    assert!(blogname().contains("Your shop"), "from now on each write of the posts counts for the settings");
}

/// A visitor with a cart: what the page asks of the products is the same as for everybody, and what it asks for him alone is kept for nobody.
#[test]
fn a_visitor_gets_the_kept_answers_and_leaves_none() {
    const CART: &str = "SELECT session_value FROM wp_woocommerce_sessions WHERE session_key = 't_1'";
    let bed = bed();
    bed.says(OPTIONS, "My shop");
    bed.says(CART, "two things");
    let (_running, visitor) = guest(&bed, "0a1b2c3d4e5f60718293", Guest::Visitor);
    for _ in 0..3 {
        bed.page(&visitor);
    }
    assert_eq!(bed.answers.counts().entries, 0, "asked three times, and nobody else asked");
    let first = bed.page(EVERYBODY);
    bed.page(EVERYBODY);
    let entries = bed.answers.counts().entries;
    bed.asked();
    assert_eq!(bed.page(&visitor), first);
    assert_eq!(bed.asked(), Vec::<String>::new());
    let mut app = bed.app(&visitor);
    for (text, count) in [("SET NAMES utf8mb4", 1), ("SET SESSION sql_mode='NO_ZERO_DATE'", 1), (CART, 5), (CART, 5), (CART, 5)] {
        app.query(text, count);
    }
    assert_eq!(bed.asked().iter().filter(|line| line.contains(CART)).count(), 3);
    assert_eq!(bed.answers.counts().entries, entries);
    // What he writes is seen by his next question.
    bed.says(OPTIONS, "Our shop");
    app.query("UPDATE wp_options SET option_value = 'Our shop' WHERE option_name = 'blogname'", 1);
    assert!(String::from_utf8_lossy(&app.query(OPTIONS, 5).concat()).contains("Our shop"));
}

/// A request that is no person's, and the name with which its connections sign in.
fn guest(bed: &Bed, id: &str, guest: Guest) -> (Running, String) {
    (Ahead::begin_guest(&bed.answers, id.to_string(), guest).unwrap(), format!("{APP_USER}.{id}"))
}

/// An app may write its settings down with the name of the request in them: when the request is over the name is nobody's, and gives no kept answer.
#[test]
fn a_name_is_good_for_its_request_alone() {
    let bed = bed();
    bed.says(OPTIONS, "My shop");
    bed.page(EVERYBODY);
    bed.page(EVERYBODY);
    let (running, user) = guest(&bed, "0a1b2c3d4e5f60718293", Guest::Everybody);
    bed.asked();
    bed.page(&user);
    assert_eq!(bed.asked(), Vec::<String>::new());
    drop(running);
    bed.says(OPTIONS, "Changed without a word");
    let entries = bed.answers.counts().entries;
    for user in [user.as_str(), "azl.ffffffffffffffffffff"] {
        assert!(text_of(&bed.page(user)[3]).contains("Changed without a word"), "{user}");
    }
    assert_eq!(bed.answers.counts().entries, entries);
}

/// WordPress asks `SELECT FOUND_ROWS()`, others give the count a name, and some write something down before: the list was given without the database, so
/// it is asked there first.
#[test]
fn the_rows_of_an_answer_that_was_given_are_counted_in_every_spelling_and_after_a_write() {
    const SPELLED: &str = "SELECT FOUND_ROWS() AS total";
    for (version, count, counting) in [("11.4.2-MariaDB-test", 6, SPELLED), ("8.0.11-TiDB-v8.5.4", 5, "SELECT (SELECT COUNT(*) FROM (")] {
        for between in [None, Some("INSERT INTO wp_searches (a) VALUES (1)"), Some("SET @asked = 1"), Some("START TRANSACTION")] {
            let bed = bed_as(version);
            bed.says("SELECT  ID FROM wp_posts", "7");
            let page = || {
                let mut app = bed.app(EVERYBODY);
                let all = [Some(("SET NAMES utf8mb4", 1)), Some((POSTS, count)), between.map(|text| (text, 1)), Some((SPELLED, 5))];
                all.iter().flatten().for_each(|(text, count)| drop(app.query(text, *count)));
                app.send(COM_QUIT, b"");
                bed.asked().iter().filter_map(|line| line.split_once(":03 ").map(|(_, text)| text.to_string())).filter(|text| text.starts_with("SELECT")).collect::<Vec<_>>()
            };
            page();
            page();
            let given = bed.answers.counts().given;
            let texts = page();
            assert!(bed.answers.counts().given > given, "{version}, {between:?}: the list itself was given");
            assert!(texts.len() == 2 && texts[0].ends_with("ID FROM wp_posts LIMIT 0, 10") && texts[1].starts_with(counting), "{version}, {between:?}: {texts:?}");
        }
    }
}

/// The settings are said with the next question, so a count behind them may not be the one of the list: it is asked for each page.
#[test]
fn a_count_behind_a_setting_is_kept_for_nobody() {
    for version in ["11.4.2-MariaDB-test", "8.0.11-TiDB-v8.5.4"] {
        let bed = bed_as(version);
        bed.says("SELECT  ID FROM wp_posts", "7");
        for page in 0..4 {
            let mut app = bed.app(EVERYBODY);
            for (text, count) in [(POSTS, if version.contains("TiDB") { 5 } else { 6 }), ("SET SESSION sql_mode='NO_ZERO_DATE'", 1), (COUNT, 5)] {
                app.query(text, count);
            }
            app.send(COM_QUIT, b"");
            assert!(bed.asked().iter().any(|line| line.contains("FOUND_ROWS()") || line.contains("COUNT(*)")), "{version}, page {page}");
        }
    }
}

/// The list was given, and when its count is asked the database does not have it any more: a number would be the one of something else.
#[test]
fn a_list_that_cannot_be_asked_again_has_no_count() {
    let bed = bed();
    for _ in 0..2 {
        let mut app = bed.app(EVERYBODY);
        app.query(POSTS, 6);
        app.send(COM_QUIT, b"");
        bed.asked();
    }
    bed.says(POSTS, FAILS);
    let mut app = bed.app(EVERYBODY);
    assert_eq!(app.query(POSTS, 6).len(), 6, "the list itself is kept");
    let said = text_of(&app.query(COUNT, 1));
    assert!(said.contains("could not be asked again"), "{said}");
    assert!(!bed.asked().iter().any(|line| line.contains("SELECT FOUND_ROWS()")));
    let lines = bed.target.troubles.news(Instant::now());
    assert!(lines.len() == 1 && lines[0].contains("error 1146") && lines[0].contains("wp_posts"), "{lines:?}");
}

/// The server says what the last statement did, so nothing of the relay may stand between a write and the question for it.
#[test]
fn a_question_for_what_a_write_did_comes_right_behind_it() {
    const WRITE: &str = "UPDATE wp_users SET a = 1 WHERE ID = 1";
    let bed = bed();
    bed.says(OPTIONS, "My shop");
    bed.page(EVERYBODY);
    bed.page(EVERYBODY);
    let mut app = bed.app(EVERYBODY);
    bed.asked();
    for (text, count) in [("SET NAMES utf8mb4", 1), ("SET SESSION sql_mode='NO_ZERO_DATE'", 1), (OPTIONS, 5), (WRITE, 1), ("SELECT ROW_COUNT()", 5)] {
        app.query(text, count);
    }
    let texts: Vec<String> = bed.asked().iter().filter_map(|line| line.split_once(":03 ").map(|(_, text)| text.to_string())).filter(|text| !text.starts_with("SET")).collect();
    assert_eq!(texts, [WRITE, "SELECT ROW_COUNT()"]);
}

/// A person who is signed in gets what the database says at that moment, and leaves nothing for others.
#[test]
fn a_person_gets_no_kept_answer_and_leaves_none() {
    let bed = bed();
    bed.says(OPTIONS, "My shop");
    for _ in 0..3 {
        bed.page(APP_USER);
    }
    assert_eq!((bed.answers.counts().entries, bed.answers.counts().asked), (0, 0));
    bed.page(EVERYBODY);
    bed.page(EVERYBODY);
    bed.says(OPTIONS, "Changed without a word");
    let person = bed.page(APP_USER);
    assert!(String::from_utf8_lossy(&person[3].concat()).contains("Changed without a word"));
}

#[test]
fn what_a_connection_has_for_itself_is_asked_of_the_database_in_the_settings_of_the_page() {
    let bed = bed();
    bed.says(OPTIONS, "My shop");
    bed.page(EVERYBODY);
    bed.page(EVERYBODY);
    bed.asked();
    let mut app = bed.app(EVERYBODY);
    app.query("SET NAMES utf8mb4", 1);
    app.query(OPTIONS, 5);
    app.query("START TRANSACTION", 1);
    app.query(OPTIONS, 5);
    app.query("COMMIT", 1);
    let texts: Vec<String> = bed.asked().iter().filter_map(|line| line.split_once(":03 ").map(|(_, text)| text.to_string())).collect();
    // The first settings of a page are other ones, so this statement is not the kept one.
    assert_eq!(texts.iter().filter(|text| *text == OPTIONS).count(), 2, "{texts:?}");
    assert_eq!(texts.iter().position(|text| text == "SET NAMES utf8mb4").map(|at| at < texts.iter().position(|text| text == "START TRANSACTION").unwrap()), Some(true));
}

/// The page of a person that was opened before: its questions are asked at once when the request begins, and its connection asks none of them.
#[test]
fn a_page_of_a_person_that_was_opened_before_has_its_answers_when_it_asks() {
    let bed = bed();
    bed.says(OPTIONS, "My shop");
    bed.says("SELECT * FROM wp_users", "ann");
    let person = |id: &str, write: bool| {
        let running = open_as_ann(&bed, id, "/list");
        let mut app = app_of(&bed, &running);
        let mut said = Vec::new();
        for (text, count) in [("SET NAMES utf8mb4", 1), ("SET SESSION sql_mode='NO_ZERO_DATE'", 1), (OPTIONS, 5), ("SELECT * FROM wp_users WHERE ID = 1", 5), (POSTS, 6), (COUNT, 5)] {
            said.push(app.query(text, count));
        }
        if write {
            app.query("UPDATE wp_users SET a = 1 WHERE ID = 1", 1);
            said.push(app.query("SELECT * FROM wp_users WHERE ID = 1", 5));
            said.push(app.query(OPTIONS, 5));
        }
        app.send(COM_QUIT, b"");
        said
    };
    let texts = || bed.asked().iter().filter_map(|line| line.split_once(":03 SELECT ").map(|(id, text)| (id.to_string(), text.to_string()))).collect::<Vec<_>>();
    let first = person("a1", false);
    assert_eq!(texts().len(), 4);
    assert_eq!(bed.answers.counts().entries, 0, "nothing of a person is kept for others");
    assert_eq!(person("b2", false), first);
    let asked = texts();
    assert_eq!(asked.len(), 4, "each question once: {asked:?}");
    assert_eq!(bed.answers.ahead.counts(), (2, 2), "a statement whose rows are counted is asked by the app itself");
    // What changed since is in it: it is asked after the request began.
    bed.says("SELECT * FROM wp_users", "ann, renamed");
    let third = person("c3", true);
    assert!(String::from_utf8_lossy(&third[3].concat()).contains("renamed"));
    let own: Vec<String> = texts().into_iter().map(|(_, text)| text).collect();
    assert_eq!(own.iter().filter(|text| text.starts_with("* FROM wp_users")).count(), 2, "after its own write it asks the database: {own:?}");
    assert_eq!(own.iter().filter(|text| text.starts_with("option_value")).count(), 2, "once ahead, and the second time it asks the database: {own:?}");
    // The name of a request that is over opens nothing: it is one as any other.
    let mut late = bed.app("azl.c3");
    late.query(OPTIONS, 5);
    assert_eq!(bed.answers.ahead.counts().1, 4);
}

/// A connection that stays after its request: the app keeps it, or its script goes on. It stays, and gets no answer any more that was for the request.
#[test]
fn a_connection_that_outlives_its_request_is_like_any_other() {
    let bed = bed();
    let ahead = &bed.answers.ahead;
    bed.says(OPTIONS, "My shop");
    bed.page(EVERYBODY);
    bed.page(EVERYBODY);
    let (running, user) = guest(&bed, "0a1b2c3d4e5f60718293", Guest::Visitor);
    let mut app = bed.app(&user);
    let mut other = bed.app(&user);
    app.query("SET NAMES utf8mb4", 1);
    app.query("SET SESSION sql_mode='NO_ZERO_DATE'", 1);
    bed.asked();
    assert!(text_of(&app.query(OPTIONS, 5)).contains("My shop") && bed.asked().is_empty());
    other.send(COM_QUIT, b"");
    until("the other one is closed", || other.is_closed());
    drop(running);
    bed.says(OPTIONS, "Changed without a word");
    let entries = bed.answers.counts().entries;
    for _ in 0..3 {
        assert!(!ahead.may_name(), "its place at the database is taken, whatever else the request has closed");
        thread::sleep(Duration::from_millis(100));
        assert!(text_of(&app.query(OPTIONS, 5)).contains("Changed without a word"));
        assert_eq!(app.query("UPDATE wp_users SET a = 1 WHERE ID = 1", 1)[0][0], 0, "a script that goes on without its visitor loses nothing");
    }
    assert_eq!(bed.answers.counts().entries, entries);
    app.send(COM_QUIT, b"");
    until("the names are back", || ahead.may_name());
}

/// The same with one that has something of its own, as a variable or a prepared statement.
#[test]
fn a_connection_with_something_of_its_own_counts_as_one_that_is_left() {
    let bed = bed();
    let running = open_as_ann(&bed, "a1", "/list");
    let mut app = bed.app("azl.a1");
    app.query("SET @asked = 1", 1);
    drop(running);
    assert!(!bed.answers.ahead.may_name());
    app.send(COM_QUIT, b"");
    until("the names are back", || bed.answers.ahead.may_name());
}

/// At a TiDB every connection sees a write that was answered, so what the page asks after its own write is asked again while the app goes on. Its own
/// connection has the settings of the page said when it comes again.
#[test]
fn at_a_tidb_a_page_that_writes_finds_the_answers_from_after_its_write() {
    const USERS: &str = "SELECT * FROM wp_users WHERE ID = 1";
    let bed = bed_as("8.0.11-TiDB-v8.5.4");
    bed.says(OPTIONS, "My shop");
    bed.says("SELECT * FROM wp_users", "ann");
    let save = |id: &str| {
        let running = open_as_ann(&bed, id, "/save");
        let mut app = app_of(&bed, &running);
        let all = [("SET NAMES utf8mb4", 1), ("SET SESSION sql_mode='NO_ZERO_DATE'", 1), (OPTIONS, 5), (USERS, 5), ("UPDATE wp_users SET a = 1 WHERE ID = 1", 1)];
        all.iter().for_each(|(text, count)| drop(app.query(text, *count)));
        bed.says("SELECT * FROM wp_users", "ann, renamed");
        let visit = bed.answers.ahead.visit(running.id()).unwrap();
        until("nothing waits to be asked again", || visit.waiting() == 0);
        assert!(String::from_utf8_lossy(&app.query(USERS, 5).concat()).contains("ann"));
        app.query(OPTIONS, 5);
        app.send(COM_QUIT, b"");
        thread::sleep(Duration::from_millis(100));
    };
    save("a1");
    bed.asked();
    save("b2");
    let texts: Vec<String> = bed.asked().iter().filter_map(|line| line.split_once(":03 ").map(|(_, text)| text.to_string())).collect();
    let of = |start: &str| texts.iter().filter(|text| text.starts_with(start)).count();
    assert_eq!((bed.answers.ahead.counts(), of(USERS), of(OPTIONS), of("UPDATE")), ((4, 4), 2, 2, 1), "{texts:?}");
    let written = texts.iter().position(|text| text.starts_with("UPDATE")).unwrap();
    assert!(texts[..written].iter().filter(|text| text.starts_with("SET NAMES")).count() <= 1, "one connection is new, the other one is ready: {texts:?}");
}

/// A plugin takes its jobs in a transaction: in it each question goes to that connection, and after it the page goes on as before.
#[test]
fn after_a_transaction_a_page_gets_its_answers_again() {
    const USERS: &str = "SELECT * FROM wp_users WHERE ID = 1";
    let bed = bed_as("8.0.11-TiDB-v8.5.4");
    bed.says(OPTIONS, "My shop");
    bed.says("SELECT * FROM wp_users", "ann");
    let page = |id: &str| {
        let running = open_as_ann(&bed, id, "/page");
        let mut app = app_of(&bed, &running);
        app.query("SET NAMES utf8mb4", 1);
        app.query("START TRANSACTION", 1);
        app.query("SELECT * FROM wp_jobs WHERE id = 1 FOR UPDATE", 5);
        app.query("UPDATE wp_users SET a = 1 WHERE ID = 1", 1);
        app.query(USERS, 5);
        let before = bed.answers.ahead.counts();
        app.query("COMMIT", 1);
        let visit = bed.answers.ahead.visit(running.id()).unwrap();
        until("nothing waits to be asked again", || visit.waiting() == 0);
        app.query(USERS, 5);
        app.query(OPTIONS, 5);
        app.send(COM_QUIT, b"");
        thread::sleep(Duration::from_millis(100));
        before
    };
    page("a1");
    bed.asked();
    page("b2");
    assert_eq!(bed.answers.ahead.counts(), (3, 2), "the one from before the transaction is of no use after it");
    let texts: Vec<String> = bed.asked().iter().filter_map(|line| line.split_once(":03 ").map(|(_, text)| text.to_string())).collect();
    let at = |start: &str, last: bool| if last { texts.iter().rposition(|text| text.starts_with(start)) } else { texts.iter().position(|text| text.starts_with(start)) };
    assert!(at(USERS, true) > at("COMMIT", false) && texts.iter().filter(|text| *text == USERS).count() == 3, "{texts:?}");
    // One for everybody goes on with the kept answers after it.
    let whole = || {
        let mut app = bed.app(EVERYBODY);
        ["SET NAMES utf8mb4", "START TRANSACTION", "ROLLBACK"].iter().for_each(|text| drop(app.query(text, 1)));
        app.query(OPTIONS, 5);
        app.send(COM_QUIT, b"");
    };
    (0..3).for_each(|_| whole());
    assert!(bed.answers.counts().given >= 1, "{:?}", bed.answers.counts().given);
}

/// The database is gone: what was kept is given however old it is, everything else is an error and no empty answer, and nobody asks the database.
#[test]
fn without_the_database_a_page_gets_what_is_kept_and_an_error_for_the_rest() {
    let bed = bed();
    bed.says(OPTIONS, "My shop");
    let first = bed.page(EVERYBODY);
    bed.page(EVERYBODY);
    bed.answers.set_down(true);
    bed.answers.ran("UPDATE wp_options SET option_value = 1");
    bed.asked();
    assert_eq!(bed.page(EVERYBODY), first);
    assert_eq!(bed.answers.missed(), 0);
    let mut app = bed.app(EVERYBODY);
    let code = |packets: &Packets| (packets[0][0], u16::from_le_bytes([packets[0][1], packets[0][2]]));
    assert_eq!(code(&app.query("INSERT INTO wp_options VALUES (1)", 1)), (0xFF, 1105));
    assert_eq!(code(&app.query("START TRANSACTION", 1)), (0xFF, 1105));
    assert_eq!(bed.answers.missed(), 0, "nothing of a page is missing because of these");
    assert_eq!(code(&app.query("SELECT option_value FROM wp_options WHERE option_name = 'siteurl' LIMIT 1", 1)), (0xFF, 1105));
    assert_eq!(code(&app.query("SELECT * FROM wp_users", 1)), (0xFF, 1105));
    assert_eq!(bed.answers.missed(), 2);
    assert_eq!(bed.asked(), Vec::<String>::new());
    // It has the other contents before it is back, for from then on the background asks it too.
    bed.says(OPTIONS, "Restored");
    bed.answers.set_down(false);
    assert!(String::from_utf8_lossy(&bed.page(EVERYBODY)[3].concat()).contains("Restored"), "nobody knows what happened to it meanwhile");
}

#[test]
fn an_error_a_part_and_an_open_transaction_are_no_answer_to_keep() {
    let packets = |all: &[&[u8]]| all.iter().enumerate().flat_map(|(at, packet)| frame(at as u8 + 1, packet)).collect::<Vec<u8>>();
    let (count, column, row, end) = (&[1u8][..], &b"\x03defx"[..], &b"\x01a"[..], &[0xFE, 0, 0, 2, 0][..]);
    assert!(is_whole(&packets(&[count, column, end, row, end])));
    for (what, bytes) in [
        ("nothing", Vec::new()),
        ("an OK", packets(&[&ok_packet()])),
        ("an error", packets(&[&error_packet(1146, "42S02", "no such table")])),
        ("an error behind rows", packets(&[count, column, end, row, &error_packet(1317, "70100", "interrupted")])),
        ("a part", packets(&[count, column, end, row])),
        ("a transaction", packets(&[count, column, end, row, &[0xFE, 0, 0, 3, 0]])),
        ("more to come", packets(&[count, column, end, row, &[0xFE, 0, 0, 0x0A, 0]])),
    ] {
        assert!(!is_whole(&bytes), "{what}");
    }
    let mut cut = packets(&[count, column, end, row, end]);
    cut.pop();
    assert!(!is_whole(&cut));
}

#[test]
fn a_question_without_an_answer_is_missed_however_it_begins() {
    let bed = bed();
    bed.answers.set_down(true);
    let mut app = bed.app(EVERYBODY);
    let mut lost = Vec::new();
    for text in ["/* of a plugin */ SELECT * FROM wp_users", "WITH a AS (SELECT ID FROM wp_posts) SELECT * FROM a", "-- x\nSELECT * FROM wp_users", "SHOW TABLES LIKE 'wp_options'", "DESCRIBE wp_options"] {
        let before = bed.answers.missed();
        assert_eq!(app.query(text, 1)[0][0], 0xFF);
        if bed.answers.missed() == before {
            lost.push(text);
        }
    }
    assert!(lost.is_empty(), "an error, and the page counts as whole: {lost:?}");
    let before = bed.answers.missed();
    assert_eq!(app.query("SHOW FULL COLUMNS FROM `wp_options`", 1)[0][0], 0xFF);
    assert_eq!(bed.answers.missed(), before, "WordPress asks this before it writes");
}

#[test]
fn a_connection_that_is_dialled_again_has_the_settings_of_the_page() {
    use std::sync::atomic::Ordering::SeqCst;
    let bed = bed();
    bed.page(EVERYBODY);
    bed.page(EVERYBODY);
    bed.asked();
    let mut app = bed.app(EVERYBODY);
    app.query("SET NAMES utf8mb4", 1);
    app.query("SET SESSION sql_mode='NO_ZERO_DATE'", 1);
    app.query("SHOW TABLES", 1);
    let seen = bed.asked();
    let id: usize = seen.iter().find(|line| line.contains("SHOW TABLES")).and_then(|line| line.split(':').next()?.parse().ok()).unwrap();
    bed.db.gone.store(id, SeqCst);
    let said = app.query("SELECT GET_LOCK('a', 1)", 1);
    let seen = bed.asked();
    let last = seen.iter().filter(|line| line.contains("GET_LOCK")).last().cloned().unwrap_or_default();
    let of = last.split(':').next().unwrap().to_string();
    let of_it: Vec<&String> = seen.iter().filter(|line| line.split(':').next() == Some(of.as_str())).collect();
    assert!(said[0][0] == 0xFF || of_it.iter().any(|line| line.contains("SET SESSION sql_mode")), "connection {id} was lost, and {of} got only {of_it:?}; the app was told {:?}", said[0]);
}

#[test]
fn a_question_of_the_app_under_its_own_name_that_is_lost_is_missed() {
    use std::sync::atomic::Ordering::SeqCst;
    let bed = bed();
    let mut app = bed.app(APP_USER);
    app.query("SHOW TABLES", 1);
    let id: usize = bed.asked().iter().find(|line| line.contains("SHOW TABLES")).and_then(|line| line.split(':').next()?.parse().ok()).unwrap();
    bed.db.gone.store(id, SeqCst);
    assert_eq!(app.query("SELECT option_value FROM settings", 1)[0][0], 0xFF);
    assert!(bed.answers.missed() > 0, "the page of an app that is no WordPress counts as whole");
}

fn text_of(packets: &Packets) -> String {
    String::from_utf8_lossy(&packets.concat()).into_owned()
}

#[test]
fn the_connections_that_rest_and_the_ones_in_use_stay_under_the_limit_of_the_owner() {
    use std::sync::atomic::Ordering::SeqCst;
    let bed = bed();
    let open = || bed.db.open.load(SeqCst);
    let mut apps: Vec<App> = (0..4).map(|_| bed.app(EVERYBODY)).collect();
    for (at, app) in apps.iter_mut().enumerate() {
        app.query("SET NAMES utf8mb4", 1);
        app.query(&format!("SELECT a FROM wp_x WHERE id = {at}"), 5);
    }
    let first = open();
    apps.iter_mut().for_each(|app| app.send(COM_QUIT, b""));
    drop(apps);
    thread::sleep(Duration::from_millis(400));
    let rest = open();
    let mut people: Vec<App> = (0..4).map(|_| bed.app(APP_USER)).collect();
    people.iter_mut().for_each(|app| drop(app.query("SELECT a FROM wp_x WHERE id = 9", 5)));
    assert!(open() <= 4, "pool_max is 4; open: {first} in use, {rest} at rest, {} with four of the app in use", open());
}

#[test]
fn a_connection_that_ended_while_it_rested_is_no_error_for_the_page() {
    use std::sync::atomic::Ordering::SeqCst;
    let bed = bed();
    let mut app = bed.app(EVERYBODY);
    app.query("SET NAMES utf8mb4", 1);
    let said = app.query("SELECT a FROM wp_x WHERE id = 1", 5);
    let id: usize = String::from_utf8_lossy(&said[3][4..]).parse().unwrap();
    app.send(COM_QUIT, b"");
    drop(app);
    thread::sleep(Duration::from_millis(300));
    bed.db.gone.store(id, SeqCst);
    let mut next = bed.app(EVERYBODY);
    next.query("SET NAMES utf8mb4", 1);
    let said = next.query("SELECT a FROM wp_x WHERE id = 2", 1);
    assert_ne!(said[0][0], 0xFF, "{}", text_of(&said));
}

/// A request of the same person each time, whose page the app makes.
fn open_as_ann(bed: &Bed, id: &str, page: &str) -> Running {
    let who = Who { name: key_of([&b"ann"[..]].into_iter()), from: [192, 0, 2, 1].into() };
    let running = Ahead::begin(&bed.answers, id.to_string(), who, key_of([page.as_bytes()].into_iter()), key_of([&b"/"[..]].into_iter()), false).unwrap();
    running.answered(Page::Made, Names::Same);
    running
}

/// The app of the request `running`, when all that is asked ahead for it is on its way: from then on it waits for that, however late the threads began.
fn app_of(bed: &Bed, running: &Running) -> App {
    let app = bed.app(&format!("azl.{}", running.id()));
    let visit = bed.answers.ahead.visit(running.id()).unwrap();
    until("everything is asked ahead", || visit.waiting() == 0);
    app
}

#[test]
fn a_view_is_new_after_the_write_of_the_request() {
    const VIEW: &str = "SELECT total FROM wp_order_view WHERE id = 1";
    let mut all = Vec::new();
    for version in ["11.4.2-MariaDB-test", "8.0.11-TiDB-v8.5.4"] {
        let bed = bed_as(version);
        let _ = bed.answers.set_behind(Some(Behind { tables: ["wp_order_view", "wp_orders"].map(str::to_string).into(), views: HashSet::from(["wp_order_view".to_string()]), ..Behind::default() }));
        for id in ["a1", "b2"] {
            bed.says("SELECT total", "value-before");
            let running = open_as_ann(&bed, id, "/page");
            let mut app = bed.app(&format!("azl.{id}"));
            app.query("SET NAMES utf8mb4", 1);
            app.query(VIEW, 5);
            bed.says("SELECT total", "value-after");
            app.query("UPDATE wp_orders SET total = 2 WHERE id = 1", 1);
            all.push((version, id, text_of(&app.query(VIEW, 5)).contains("value-after")));
            app.send(COM_QUIT, b"");
            thread::sleep(Duration::from_millis(150));
            drop(running);
        }
    }
    assert!(all.iter().all(|(_, _, is_new)| *is_new), "{all:?}");
}

#[test]
fn a_page_that_waits_for_another_request_sees_it_done() {
    const JOB: &str = "SELECT option_value FROM wp_options WHERE option_name = 'job'";
    let mut all = Vec::new();
    for version in ["11.4.2-MariaDB-test", "8.0.11-TiDB-v8.5.4"] {
        let bed = bed_as(version);
        for id in ["a1", "b2"] {
            bed.says(JOB, "job-running");
            let running = open_as_ann(&bed, id, "/page");
            let mut app = bed.app(&format!("azl.{id}"));
            app.query("SET NAMES utf8mb4", 1);
            app.query(JOB, 5);
            bed.says(JOB, "job-done");
            bed.app(APP_USER).query("UPDATE wp_options SET option_value = 'job-done' WHERE option_name = 'job'", 1);
            let mut polls = 0;
            while polls < 60 && !text_of(&app.query(JOB, 5)).contains("job-done") {
                polls += 1;
                thread::sleep(Duration::from_millis(100));
            }
            all.push((version, id, polls));
            app.send(COM_QUIT, b"");
            thread::sleep(Duration::from_millis(150));
            drop(running);
        }
    }
    assert!(all.iter().all(|(_, _, polls)| *polls < 60), "polls until it was seen, 60 is never: {all:?}");
}

#[test]
fn a_visitor_gets_a_connection_while_a_person_opens_a_page() {
    use std::sync::atomic::Ordering::SeqCst;
    let bed = bed();
    let slow: Vec<String> = (0..6).map(|n| format!("SELECT SLOW FROM wp_x WHERE id = {n}")).collect();
    let running = open_as_ann(&bed, "a1", "/page");
    let mut app = bed.app("azl.a1");
    app.query("SET NAMES utf8mb4", 1);
    slow.iter().for_each(|text| drop(app.query(text, 5)));
    app.send(COM_QUIT, b"");
    thread::sleep(Duration::from_millis(150));
    drop(running);
    bed.db.slow.store(4_000, SeqCst);
    let _running = open_as_ann(&bed, "b2", "/page");
    let mut own = bed.app("azl.b2");
    own.query("SET NAMES utf8mb4", 1);
    own.query("SELECT a FROM wp_y", 5);
    let (_visitor, said) = App::login(&bed.front, APP_USER, PASSWORD, Some("wp"), "mysql_native_password");
    assert_eq!(said[0], 0, "{}", String::from_utf8_lossy(&said));
}

#[test]
fn a_round_that_gave_way_is_tried_again_soon_and_then_ever_later() {
    let waits: Vec<u128> = (0..8).map(|rounds| wait_after(rounds).as_millis()).collect();
    assert_eq!(waits, [500, 20, 40, 80, 160, 320, 500, 500]);
    assert_eq!(wait_after(u32::MAX), LOOK_FOR_OLD);
}

/// There is more to ask again than there are connections, and somebody comes.
#[test]
fn a_page_waits_no_longer_than_one_question_while_the_kept_answers_are_asked_again() {
    use std::sync::atomic::Ordering::SeqCst;
    let bed = bed_with("11.4.2-MariaDB-test", 3);
    let slow: Vec<String> = (0..12).map(|n| format!("SELECT SLOW FROM wp_x WHERE id = {n}")).collect();
    for _ in 0..2 {
        let mut app = bed.app(EVERYBODY);
        slow.iter().for_each(|text| drop(app.query(text, 5)));
        app.send(COM_QUIT, b"");
    }
    // The last one is kept a moment after the page has it.
    until("all are kept", || bed.answers.counts().entries == 12);
    bed.db.slow.store(600, SeqCst);
    let again = bed.answers.counts().again;
    bed.answers.ran("UPDATE wp_x SET a = 1");
    // One of the three connections belongs to that question now, so the third page has to wait for its end.
    until("the kept answers are asked again", || bed.db.busy.load(SeqCst) > 0);
    let front = &bed.front;
    let waits: Vec<Duration> = thread::scope(|scope| {
        let pages: Vec<_> = (0..3)
            .map(|_| {
                scope.spawn(move || {
                    let began = Instant::now();
                    let _app = signed_in(front, APP_USER);
                    let waited = began.elapsed();
                    thread::sleep(Duration::from_millis(1_500));
                    waited
                })
            })
            .collect();
        pages.into_iter().map(|page| page.join().unwrap()).collect()
    });
    assert!(waits.iter().all(|wait| *wait < Duration::from_millis(1_000)), "one question takes 600 ms: {waits:?}");
    bed.db.slow.store(0, SeqCst);
    until("the rest is asked again when the pages are gone", || bed.answers.counts().again >= again + 12);
    let words = bed.front.target().unwrap().places.words().unwrap();
    assert!(words.contains("a page waited") && words.contains("pool_max allows 3"), "{words}");
}

#[test]
fn a_database_that_takes_ten_connections_serves_all_pages_with_them() {
    use std::sync::atomic::Ordering::SeqCst;
    let bed = bed_with("11.4.2-MariaDB-test", 64);
    bed.db.most.store(10, SeqCst);
    let most = std::sync::atomic::AtomicUsize::new(0);
    let (front, open) = (&bed.front, &bed.db.open);
    thread::scope(|scope| {
        for _ in 0..30 {
            scope.spawn(|| {
                let mut app = signed_in(front, APP_USER);
                most.fetch_max(open.load(SeqCst), SeqCst);
                assert_eq!(app.query("WAIT 100", 1)[0][0], 0);
                app.send(COM_QUIT, b"");
            });
        }
    });
    let most = most.load(SeqCst);
    assert!((6..=10).contains(&most), "{most} at the same time");
    let words = bed.front.target().unwrap().places.words().unwrap();
    assert!(words.contains("the database refused more than"), "{words}");
    // It says nothing against the database.
    assert!(!bed.front.target().unwrap().is_in_doubt());
}

/// The background gets no place here at all: the visitor holds the only one.
#[test]
fn what_a_visitor_asks_makes_the_kept_answer_new_for_everybody() {
    let bed = bed_with("11.4.2-MariaDB-test", 1);
    bed.says("SELECT option_value", "before");
    for _ in 0..2 {
        bed.page(EVERYBODY);
    }
    let (_running, user) = guest(&bed, "0a1b2c3d4e5f60718294", Guest::Visitor);
    let mut visitor = bed.app(&user);
    visitor.query("SET NAMES utf8mb4", 1);
    visitor.query("SET SESSION sql_mode='NO_ZERO_DATE'", 1);
    visitor.query("SELECT a FROM wp_y", 5);
    bed.says("SELECT option_value", "after");
    bed.answers.ran("UPDATE wp_options SET option_value = 'after'");
    assert!(text_of(&visitor.query(OPTIONS, 5)).contains("after"));
    let mut page = bed.app(EVERYBODY);
    page.query("SET NAMES utf8mb4", 1);
    page.query("SET SESSION sql_mode='NO_ZERO_DATE'", 1);
    assert!(text_of(&page.query(OPTIONS, 5)).contains("after"), "the page has it without a connection");
    assert_eq!(bed.answers.missed(), 0);
}

/// Else a few pages could hold every connection, and none is left for the question that they all wait for.
#[test]
fn a_page_that_waits_for_an_answer_on_its_way_holds_no_connection() {
    const SLOW: &str = "SELECT SLOW FROM wp_x WHERE id = 1";
    let bed = bed_with("11.4.2-MariaDB-test", 1);
    bed.db.slow.store(500, std::sync::atomic::Ordering::SeqCst);
    for _ in 0..2 {
        let mut app = bed.app(EVERYBODY);
        app.query(SLOW, 5);
        app.send(COM_QUIT, b"");
    }
    let mut page = bed.app(EVERYBODY);
    page.query("SELECT a FROM wp_y", 5);
    bed.answers.ran("UPDATE wp_x SET a = 1");
    let old = bed.answers.old(1).remove(0);
    let tick = bed.answers.begins(&old).unwrap();
    thread::scope(|scope| {
        let waits = scope.spawn(|| page.query(SLOW, 5).len());
        drop(signed_in(&bed.front, APP_USER));
        bed.answers.came_again(&old.key, tick, Again::NoAnswer);
        assert_eq!(waits.join().unwrap(), 5, "it takes a connection again and asks itself");
    });
}

fn blog_name(bed: &Bed) -> String {
    let mut app = bed.app(EVERYBODY);
    app.query("SET NAMES utf8mb4", 1);
    let said = String::from_utf8_lossy(&app.query(OPTIONS, 5).concat()).into_owned();
    app.send(COM_QUIT, b"");
    said
}

/// The answer to a COMMIT is lost, and it was done: the pages after it show what it wrote.
#[test]
fn a_commit_whose_answer_is_lost_makes_the_kept_answers_old() {
    let bed = bed();
    bed.says(OPTIONS, "before-commit");
    (0..3).for_each(|_| drop(blog_name(&bed)));
    assert_eq!(bed.answers.counts().entries, 1);
    let mut writer = bed.app(EVERYBODY);
    writer.query("SET NAMES utf8mb4", 1);
    writer.query("START TRANSACTION", 1);
    writer.query("UPDATE wp_options SET option_value = 'x' WHERE option_name = 'blogname'", 1);
    writer.send(COM_QUERY, b"COMMIT /* LOST */");
    thread::sleep(Duration::from_millis(600));
    let during = blog_name(&bed);
    thread::sleep(Duration::from_millis(1_800));
    let after = blog_name(&bed);
    assert!(during.contains("before-commit") && after.contains("after-commit"), "during: {}, after: {}", during.contains("before-commit"), if after.contains("before-commit") { "still before-commit" } else { "new" });
}

/// The keeper notes the database as away for a moment, while the connection of a transaction is fine.
#[test]
fn a_transaction_is_done_as_a_whole_or_not_at_all() {
    let bed = bed();
    let mut app = bed.app(EVERYBODY);
    app.query("SET NAMES utf8mb4", 1);
    app.query("START TRANSACTION", 1);
    app.query("UPDATE wp_stock SET n = n - 1 WHERE id = 1", 1);
    bed.answers.set_down(true);
    let said = app.query("INSERT INTO wp_orders (id) VALUES (7)", 1);
    bed.answers.set_down(false);
    app.query("COMMIT", 1);
    let texts: Vec<String> = bed.asked().iter().filter_map(|line| line.split_once(":03 ").map(|(_, text)| text.to_string())).collect();
    let has = |start: &str| texts.iter().any(|text| text.starts_with(start));
    assert!(has("INSERT") || !has("COMMIT"), "the INSERT got {:02x} and never came to the database; it saw {texts:?}", said[0][0]);
}

/// WordPress signs in again after a question without an answer, and takes a yes for a database that is there. A shop would then take the cart that it
/// does not get for an empty one, and write that down when the database is back.
#[test]
fn an_app_that_lost_its_database_signs_in_again_only_when_it_is_back() {
    use std::sync::atomic::Ordering::SeqCst;
    static CART: &str = "SELECT session_value FROM wp_woocommerce_sessions WHERE session_key = 't_1'";
    let bed = bed();
    let person = "0a1b2c3d4e5f60718293";
    let _ann = open_as_ann(&bed, person, "/page");
    let visitor = "f0e1d2c3b4a5968778695a4b";
    let _guest = guest(&bed, visitor, Guest::Visitor);
    for name in [visitor, person] {
        let user = format!("{APP_USER}.{name}");
        let mut app = bed.app(&user);
        bed.db.away.store(true, SeqCst);
        let lost = app.query(CART, 1);
        assert_eq!((lost[0][0], u16::from_le_bytes([lost[0][1], lost[0][2]])), (0xFF, 2006), "{}", text_of(&lost));
        let again = || App::login(&bed.front, &user, PASSWORD, Some("wp"), "mysql_native_password").1;
        assert_eq!((again()[0], again()[0]), (0xFF, 0xFF), "{user}");
        // The page of everybody is thrown away when something is missing in it, so it is made as far as the kept answers go.
        bed.app(EVERYBODY);
        bed.db.away.store(false, SeqCst);
        let there = bed.app(&user).query(CART, 5);
        assert_ne!(there[0][0], 0xFF, "{}", text_of(&there));
    }
}
