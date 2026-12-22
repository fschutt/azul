use super::*;
use crate::answers::{key_of, Answers};

fn key(text: &str) -> Key {
    key_of([text.as_bytes()].into_iter())
}

fn plain(text: &str, table: &str) -> Plain {
    Plain { key: key(text), question: Question { flags: 0, charset: 45, sets: Vec::new(), text: text.to_string(), counts: false }, tables: vec![table.to_string()] }
}

fn begin(answers: &Arc<Answers>, id: &str, who: &str, page: &str) -> (Running, Arc<Visit>) {
    let path = page.split('?').next().unwrap();
    let running = Ahead::begin(answers, id.to_string(), key(who), key(page), key(path)).unwrap();
    let visit = answers.ahead.find(running.id()).unwrap();
    (running, visit)
}

/// Asks everything that waits, and says each text back.
fn ask_all(visit: &Visit) -> Vec<String> {
    let mut asked = Vec::new();
    while let Some((ticket, plain)) = visit.next() {
        visit.came(ticket, &plain.key, Some(Arc::from(plain.question.text.as_bytes())));
        asked.push(plain.question.text.clone());
    }
    asked
}

fn see(answers: &Arc<Answers>, who: &str, page: &str, texts: &[(&str, &str)]) {
    let (running, visit) = begin(answers, "first", who, page);
    texts.iter().for_each(|(text, table)| visit.saw(plain(text, table)));
    drop(running);
}

#[test]
fn a_page_that_is_opened_again_has_its_answers_and_nobody_else_gets_them() {
    let answers = Arc::new(Answers::new(1 << 20));
    see(&answers, "ann", "/list", &[("options", "options"), ("posts", "posts")]);
    let (running, visit) = begin(&answers, "second", "ann", "/list");
    assert_eq!(ask_all(&visit), ["options", "posts"]);
    assert_eq!(visit.take(&key("options")).as_deref(), Some(&b"options"[..]));
    assert_eq!(visit.take(&key("other")), None);
    let (other, bobs) = begin(&answers, "third", "bob", "/list");
    assert_eq!((bobs.waiting(), bobs.take(&key("options"))), (0, None));
    drop(running);
    assert!(answers.ahead.find("second").is_none() && visit.next().is_none() && visit.take(&key("options")).is_none(), "it ends with the request");
    drop(other);
    assert_eq!(answers.ahead.counts(), (2, 1));
    // What the page did not ask this time is not asked for the next time.
    let (_running, visit) = begin(&answers, "fourth", "ann", "/list");
    assert_eq!(ask_all(&visit), ["options"]);
}

#[test]
fn what_a_request_writes_is_asked_of_the_database_after_that() {
    let answers = Arc::new(Answers::new(1 << 20));
    see(&answers, "ann", "/save", &[("options", "options"), ("post", "posts"), ("posts", "posts"), ("terms", "terms")]);
    let (_running, visit) = begin(&answers, "second", "ann", "/save");
    let ((one, options), (two, post)) = (visit.next().unwrap(), visit.next().unwrap());
    visit.came(one, &options.key, Some(Arc::from(&b"o"[..])));
    visit.writes(&Tables::Known(vec!["posts".to_string()]));
    // The answer to this one was on its way when the request wrote.
    visit.came(two, &post.key, Some(Arc::from(&b"before the write"[..])));
    assert_eq!((visit.take(&post.key), visit.take(&options.key).is_some()), (None, true));
    assert_eq!(ask_all(&visit), ["terms"], "nothing of the table that was written is asked ahead any more");
    visit.writes(&Tables::Unknown);
    assert_eq!((visit.take(&options.key), visit.take(&key("terms"))), (None, None));
}

/// Where every connection sees a write at once, what the page asks after it is asked again.
#[test]
fn what_a_request_wrote_is_asked_again_when_the_page_wants_it_after_the_write() {
    let answers = Arc::new(Answers::new(1 << 20));
    let posts = Tables::Known(vec!["posts".to_string()]);
    let (running, visit) = begin(&answers, "first", "ann", "/save");
    ["post", "before", "options"].iter().for_each(|text| visit.saw(plain(text, if *text == "options" { "options" } else { "posts" })));
    visit.writes(&posts);
    visit.wrote(&posts);
    ["post", "after", "options"].iter().for_each(|text| visit.saw(plain(text, if *text == "options" { "options" } else { "posts" })));
    drop(running);
    let (_running, visit) = begin(&answers, "second", "ann", "/save");
    let (late, post) = visit.next().unwrap();
    assert_eq!(ask_all(&visit), ["before", "options", "after"]);
    assert!(visit.take(&key("before")).is_some() && visit.take(&key("options")).is_some());
    visit.writes(&posts);
    assert_eq!((visit.next().is_none(), visit.take(&key("after"))), (true, None), "nothing is asked while the write runs");
    visit.saw(plain("after", "posts"));
    visit.wrote(&posts);
    let (ticket, again) = visit.next().unwrap();
    assert_eq!((&again.key, visit.next().is_none()), (&post.key, true), "\"before\" is over, and the app asked for \"after\" itself");
    // The answer from before the write comes last, and is not taken for the one after it.
    visit.came(ticket, &post.key, Some(Arc::from(&b"new"[..])));
    visit.came(late, &post.key, Some(Arc::from(&b"old"[..])));
    assert_eq!(visit.take(&post.key).as_deref(), Some(&b"new"[..]));
    visit.wrote(&Tables::Unknown);
    assert_eq!((visit.take(&post.key), visit.next().is_none()), (None, true));
    // A page that writes the same table again and again does not ask without an end.
    let (_running, visit) = begin(&answers, "third", "ann", "/save");
    let mut asked = 0;
    for _ in 0..10 {
        asked += ask_all(&visit).iter().filter(|text| *text == "post").count();
        visit.wrote(&posts);
    }
    assert_eq!(asked, usize::from(MOST_TIMES));
}

#[test]
fn an_answer_on_its_way_is_waited_for() {
    let answers = Arc::new(Answers::new(1 << 20));
    see(&answers, "ann", "/list", &[("options", "options"), ("posts", "posts")]);
    let (_running, visit) = begin(&answers, "second", "ann", "/list");
    let ((one, first), (two, second)) = (visit.next().unwrap(), visit.next().unwrap());
    std::thread::scope(|scope| {
        let (options, posts) = (scope.spawn(|| visit.take(&key("options"))), scope.spawn(|| visit.take(&key("posts"))));
        std::thread::sleep(Duration::from_millis(30));
        visit.came(one, &first.key, Some(Arc::from(&b"yes"[..])));
        visit.came(two, &second.key, None);
        assert_eq!((options.join().unwrap().as_deref(), posts.join().unwrap()), (Some(&b"yes"[..]), None), "one without an answer is asked by the app");
    });
}

/// WordPress empties its own memory when it saves, and asks some of it once more.
#[test]
fn what_a_page_asks_twice_is_asked_again_after_the_first_answer_was_taken() {
    let answers = Arc::new(Answers::new(1 << 20));
    see(&answers, "ann", "/save", &[("terms", "terms"), ("terms", "terms"), ("options", "options")]);
    let (_running, visit) = begin(&answers, "second", "ann", "/save");
    assert_eq!(ask_all(&visit), ["terms", "options"]);
    assert!(visit.take(&key("options")).is_some() && !visit.has_more());
    assert!(visit.take(&key("terms")).is_some() && visit.has_more());
    assert_eq!(ask_all(&visit), ["terms"]);
    assert!(visit.take(&key("terms")).is_some() && !visit.has_more());
    assert_eq!((visit.waiting(), visit.take(&key("terms"))), (0, None), "the third time the app asks itself");
}

#[test]
fn a_question_without_a_connection_waits_for_the_next_one_or_the_app_asks_it() {
    let answers = Arc::new(Answers::new(1 << 20));
    see(&answers, "ann", "/list", &[("options", "options"), ("posts", "posts")]);
    let (running, visit) = begin(&answers, "second", "ann", "/list");
    let (ticket, first) = visit.next().unwrap();
    visit.leave(ticket, &first.key);
    assert_eq!(ask_all(&visit), ["options", "posts"]);
    visit.leave(ticket, &first.key);
    assert!(visit.next().is_none() && visit.take(&first.key).is_some(), "it was asked under another number since");
    drop(running);
    assert_eq!(answers.ahead.counts(), (2, 1));
}

#[test]
fn a_new_page_has_the_questions_of_its_path_or_the_ones_that_every_page_asks() {
    let answers = Arc::new(Answers::new(1 << 20));
    see(&answers, "ann", "/post?id=1", &[("options", "options"), ("post 1", "posts")]);
    see(&answers, "ann", "/list", &[("options", "options"), ("all posts", "posts")]);
    let (a, visit) = begin(&answers, "a", "ann", "/post?id=2");
    assert_eq!(ask_all(&visit), ["options", "post 1"]);
    let (b, visit) = begin(&answers, "b", "ann", "/plugins");
    assert_eq!(ask_all(&visit), ["options"]);
    drop((a, b));
}

#[test]
fn a_page_whose_answers_nobody_uses_is_left_alone_and_the_lists_have_a_cap() {
    let answers = Arc::new(Answers::new(1 << 20));
    let texts: Vec<String> = (0..10).map(|at| format!("question {at}")).collect();
    let all: Vec<(&str, &str)> = texts.iter().map(|text| (text.as_str(), "posts")).collect();
    see(&answers, "ann", "/list", &all);
    for at in 0..2 {
        let (_running, visit) = begin(&answers, &format!("r{at}"), "ann", "/list");
        assert_eq!(ask_all(&visit).len(), 10);
    }
    let (running, visit) = begin(&answers, "last", "ann", "/list");
    assert_eq!(visit.waiting(), 0, "the database is paid by its questions");
    drop(running);
    let long = "x".repeat(MOST_TEXT);
    for person in 0..MOST_PERSONS + 20 {
        let texts: Vec<String> = (0..20).map(|at| format!("{at}{}", &long[4..])).collect();
        see(&answers, &format!("person {person}"), "/list", &texts.iter().map(|text| (text.as_str(), "t")).collect::<Vec<_>>());
    }
    let inner = answers.ahead.lock();
    let bytes: usize = inner.persons.values().map(Person::bytes).sum();
    assert!(inner.persons.len() <= MOST_PERSONS && bytes <= MOST_BYTES, "{} {bytes}", inner.persons.len());
}

#[test]
fn what_nobody_uses_is_not_asked_again_and_again() {
    let answers = Arc::new(Answers::new(1 << 20));
    let run = |number: usize, page: &str, name: &str| {
        let (running, visit) = begin(&answers, &format!("{page} {number}"), "ann", page);
        let asked = ask_all(&visit).len();
        for at in 0..10 {
            let text = format!("{name} {at}");
            if visit.take(&key(&text)).is_none() {
                visit.saw(plain(&text, "t"));
            }
        }
        drop(running);
        asked
    };
    let same: Vec<usize> = (0..14).map(|n| run(n, "/ajax", if n % 2 == 0 { "a" } else { "b" })).collect();
    let other: Vec<usize> = (0..14).map(|n| run(n, &format!("/list?x={n}"), &format!("q{n}"))).collect();
    let (asked, used) = answers.ahead.counts();
    assert!(same.iter().sum::<usize>() <= 20 && other.iter().sum::<usize>() <= 20, "one page: {same:?}; one path with another query each time: {other:?}; asked {asked}, used {used}");
}

#[test]
fn a_request_waits_once_for_a_database_that_is_silent() {
    let answers = Arc::new(Answers::new(1 << 20));
    see(&answers, "ann", "/list", &[("a", "a"), ("b", "b"), ("c", "c"), ("d", "d")]);
    let (_running, visit) = begin(&answers, "second", "ann", "/list");
    while visit.next().is_some() {}
    let started = Instant::now();
    ["a", "b", "c", "d"].iter().for_each(|text| assert!(visit.take(&key(text)).is_none()));
    assert!(started.elapsed() < Duration::from_secs(5), "{:?}", started.elapsed());
}
