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
    while let Some(plain) = visit.next() {
        visit.came(&plain.key, Some(Arc::from(plain.question.text.as_bytes())));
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
    let (options, post) = (visit.next().unwrap(), visit.next().unwrap());
    visit.came(&options.key, Some(Arc::from(&b"o"[..])));
    visit.wrote(&Tables::Known(vec!["posts".to_string()]));
    // The answer to this one was on its way when the request wrote.
    visit.came(&post.key, Some(Arc::from(&b"before the write"[..])));
    assert_eq!((visit.take(&post.key), visit.take(&options.key).is_some()), (None, true));
    assert_eq!(ask_all(&visit), ["terms"], "nothing of the table that was written is asked ahead any more");
    visit.wrote(&Tables::Unknown);
    assert_eq!((visit.take(&options.key), visit.take(&key("terms"))), (None, None));
}

#[test]
fn an_answer_on_its_way_is_waited_for() {
    let answers = Arc::new(Answers::new(1 << 20));
    see(&answers, "ann", "/list", &[("options", "options"), ("posts", "posts")]);
    let (_running, visit) = begin(&answers, "second", "ann", "/list");
    let (first, second) = (visit.next().unwrap(), visit.next().unwrap());
    std::thread::scope(|scope| {
        let (one, two) = (scope.spawn(|| visit.take(&key("options"))), scope.spawn(|| visit.take(&key("posts"))));
        std::thread::sleep(Duration::from_millis(30));
        visit.came(&first.key, Some(Arc::from(&b"yes"[..])));
        visit.came(&second.key, None);
        assert_eq!((one.join().unwrap().as_deref(), two.join().unwrap()), (Some(&b"yes"[..]), None), "one without an answer is asked by the app");
    });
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
    assert!(inner.persons.len() <= MOST_PERSONS && inner.bytes <= MOST_BYTES, "{} {}", inner.persons.len(), inner.bytes);
    assert_eq!(inner.bytes, inner.persons.values().flat_map(|person| person.pages.values()).map(|page| page.bytes).sum::<usize>());
}
