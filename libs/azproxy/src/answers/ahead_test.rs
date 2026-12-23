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
    let running = Ahead::begin(answers, id.to_string(), Who { name: key(who), from: [192, 0, 2, 1].into() }, key(page), key(path), false).unwrap();
    let visit = answers.ahead.visit(running.id()).unwrap();
    running.answered(Page::Made, Names::Same);
    (running, visit)
}

/// A page that asks one question, for a name from an address; how many were asked ahead.
fn open(answers: &Arc<Answers>, (who, from): (&str, IpAddr), page: Page, names: Names) -> usize {
    let running = Ahead::begin(answers, format!("page of {who}"), Who { name: key(who), from }, key("/list"), key("/list"), false).unwrap();
    let visit = answers.ahead.visit(running.id()).unwrap();
    let waiting = visit.waiting();
    visit.saw(plain("options", "options"));
    running.answered(page, names);
    waiting
}

/// How many persons there are, and how many names.
fn size(answers: &Answers) -> (usize, usize) {
    let inner = answers.ahead.lock();
    (inner.persons.len(), inner.names.len())
}

fn place(answers: &Answers, who: &str) -> Option<Place> {
    let inner = answers.ahead.lock();
    inner.person(&key(who))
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
    assert!(answers.ahead.connect("second").is_none() && visit.next().is_none() && visit.take(&key("options")).is_none(), "it ends with the request");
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
    ["post", "after"].iter().for_each(|text| visit.saw(plain(text, "posts")));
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
    for person in 0..150 {
        let texts: Vec<String> = (0..20).map(|at| format!("{at}{}", &long[4..])).collect();
        see(&answers, &format!("person {person}"), "/list", &texts.iter().map(|text| (text.as_str(), "t")).collect::<Vec<_>>());
    }
    let inner = answers.ahead.lock();
    let new: Vec<&Person> = inner.persons.values().filter(|person| person.standing() == Standing::New).collect();
    let (most, most_bytes) = Standing::New.most();
    assert!((1..=most).contains(&new.len()) && new.iter().map(|person| person.bytes()).sum::<usize>() <= most_bytes, "{}", new.len());
    assert!(inner.person(&key("ann")).is_some(), "she is known");
    assert_eq!(inner.names.len(), inner.persons.len());
}

/// Somebody sends one cookie after the other that he made up, and the app makes a page for each.
#[test]
fn names_that_somebody_makes_up_take_no_place_from_the_others() {
    let answers = Arc::new(Answers::new(1 << 20));
    let (office, home, stranger): (IpAddr, IpAddr, IpAddr) = ([192, 0, 2, 1].into(), [198, 51, 100, 1].into(), [203, 0, 113, 1].into());
    for _ in 0..KNOWN_FROM {
        let _ = open(&answers, ("ann", office), Page::Made, Names::Same);
    }
    let _ = open(&answers, ("bob", home), Page::Made, Names::Same);
    for at in 0..200 {
        let _ = open(&answers, (&format!("x{at}"), stranger), Page::Made, Names::Same);
    }
    assert_eq!((open(&answers, ("ann", office), Page::Made, Names::Same), open(&answers, ("bob", home), Page::Made, Names::Same)), (1, 1), "also the one who came once before");
    // He comes back with each of them until they are known.
    for at in 0..200 {
        for _ in 0..KNOWN_FROM {
            let _ = open(&answers, (&format!("y{at}"), stranger), Page::Made, Names::Same);
        }
    }
    assert_eq!((open(&answers, ("ann", office), Page::Made, Names::Same), open(&answers, ("bob", home), Page::Made, Names::Same)), (1, 1));
    let inner = answers.ahead.lock();
    assert!(inner.persons.len() <= Standing::New.most().0 + Standing::Known.most().0, "{}", inner.persons.len());
}

/// All places are taken by real persons, each at a line of his own, when somebody comes with made-up names from three lines.
#[test]
fn made_up_names_from_a_few_lines_take_a_place_or_two_of_a_full_site() {
    let answers = Arc::new(Answers::new(1 << 20));
    let (most, _) = Standing::Known.most();
    let visit = |who: &str, from: [u8; 4]| {
        for _ in 0..KNOWN_FROM {
            open(&answers, (who, from.into()), Page::Made, Names::Same);
        }
    };
    let persons: Vec<(String, [u8; 4])> = (0..most).map(|at| (format!("person {at}"), [10, 0, u8::try_from(at).unwrap(), 1])).collect();
    persons.iter().for_each(|(who, from)| visit(who, *from));
    for at in 0..60u8 {
        (1..=3).for_each(|line| visit(&format!("made up {at} at {line}"), [203, 0, line, at]));
    }
    let there = persons.iter().filter(|(who, _)| place(&answers, who).is_some()).count();
    assert!(there + 6 >= most, "{there} of {most}");
}

#[test]
fn all_addresses_of_a_line_are_one() {
    let line = |text: &str| line_of(text.parse().unwrap());
    assert_eq!(line("2001:db8:1:2::1"), line("2001:db8:1:ffff::9"));
    assert_ne!(line("2001:db8:1:2::1"), line("2001:db8:2:2::1"));
    assert_eq!((line("::ffff:192.0.2.1"), line("192.0.2.200")), (line("192.0.2.2"), line("192.0.2.2")));
    assert_ne!(line("192.0.2.1"), line("192.0.3.1"));
}

/// Slow requests from one line leave places for the others.
#[test]
fn one_line_has_only_a_part_of_the_requests_that_run() {
    let answers = Arc::new(Answers::new(1 << 20));
    let begins = |at: usize, from: [u8; 4]| Ahead::begin(&answers, format!("{from:?} {at}"), Who { name: key("x"), from: from.into() }, key("/"), key("/"), false);
    let running: Vec<Option<Running>> = (0..MOST_RUNNING).map(|at| begins(at, [203, 0, 113, 1])).collect();
    assert_eq!(running.iter().flatten().count(), MOST_OF_A_LINE);
    assert!(begins(0, [192, 0, 2, 1]).is_some());
}

/// One request, and what its connections do: how many the script closes before the answer is over; the rest is given back.
fn request<'a>(answers: &'a Arc<Answers>, id: &str, all: usize, closes: usize) -> Vec<Connected<'a>> {
    let running = Ahead::begin_guest(answers, id.to_string(), Guest::Visitor).unwrap();
    let mut open: Vec<Connected<'_>> = (0..all).map(|_| answers.ahead.connect(id).unwrap()).collect();
    open.drain(..closes).for_each(|one| one.ends(Ending::ByTheApp));
    assert!(open.iter().all(|one| !one.has_ended()));
    drop(running);
    assert!(open.iter().all(Connected::has_ended) && answers.ahead.connect(id).is_none(), "the name is nobody's now");
    open
}

#[test]
fn an_app_that_closes_its_connections_gets_names_for_all_its_requests() {
    let answers = Arc::new(Answers::new(1 << 20));
    let ahead = &answers.ahead;
    assert!(ahead.may_name());
    let running = Ahead::begin_guest(&answers, "first".to_string(), Guest::Everybody).unwrap();
    assert!(!ahead.may_name(), "one at a time while nobody knows what the app does");
    drop(running);
    (0..5).for_each(|_| assert!(request(&answers, "no question", 0, 0).is_empty()));
    drop(request(&answers, "its database failed", 1, 0));
    assert_eq!(ahead.lock().habit, Habit::Tried { good: 0 }, "a page without a connection says nothing, and one that lost it neither");
    // The last connection of the second one is closed a moment after the answer.
    assert!(request(&answers, "a", 1, 1).is_empty());
    request(&answers, "b", 2, 1).iter().for_each(|one| one.ends(Ending::ByTheApp));
    assert_eq!(ahead.lock().habit, Habit::Tried { good: 2 });
    assert!(request(&answers, "c", 3, 3).is_empty());
    let _running: Vec<Option<Running>> = ["d", "e"].iter().map(|id| Ahead::begin_guest(&answers, (*id).to_string(), Guest::Visitor)).collect();
    assert!(ahead.may_name());
}

/// Each connection that stays holds a place at the database, whatever else the request closed.
#[test]
fn an_app_that_keeps_a_connection_of_each_request_leaves_one_and_gets_no_more_names() {
    let answers = Arc::new(Answers::new(1 << 20));
    let ahead = &answers.ahead;
    let open = request(&answers, "a", 2, 1);
    assert!(!ahead.may_name());
    // Nobody used it again until the relay closed it.
    open.iter().for_each(|one| one.ends(Ending::Silent));
    drop(open);
    assert!(!ahead.may_name() && matches!(ahead.lock().habit, Habit::Keeps { .. }));
    ahead.lock().habit = Habit::Keeps { until: Instant::now() };
    assert!(!ahead.may_name() && ahead.may_name(), "it is tried anew after a day");
}

/// A script that goes on without its visitor is no sign that an app keeps its connections, however often it pauses.
#[test]
fn a_few_scripts_that_go_on_take_no_names_from_the_others() {
    let answers = Arc::new(Answers::new(1 << 20));
    let ahead = &answers.ahead;
    let first = request(&answers, "first", 1, 0);
    assert!(!ahead.may_name());
    drop(first);
    assert!(ahead.may_name());
    (0..CLOSES_FROM).for_each(|_| assert!(request(&answers, "a", 1, 1).is_empty()));
    let mut open: Vec<Vec<Connected<'_>>> = (0..MOST_LEFT - 1).map(|at| request(&answers, &format!("on {at}"), 1, 0)).collect();
    assert!(ahead.may_name());
    open.push(request(&answers, "one more", 1, 0));
    assert!(!ahead.may_name(), "so many hold a place each");
    open.pop();
    assert!(ahead.may_name());
    drop(open);
    let now = || {
        let inner = ahead.lock();
        (inner.left, inner.habit)
    };
    assert_eq!(now(), (0, Habit::Closes));
    // One that asked nothing for so long that it was closed is no more than a doubt, and the next one is the answer to it.
    request(&answers, "a long silence", 1, 0).iter().for_each(|one| one.ends(Ending::Silent));
    assert_eq!(now(), (0, Habit::Tried { good: 0 }));
    request(&answers, "and another", 1, 0).iter().for_each(|one| one.ends(Ending::Silent));
    assert!(matches!(now(), (0, Habit::Keeps { .. })));
}

/// While nobody knows what the app does, a request without an end, as one that waits for news, keeps the others from a name for a while only.
#[test]
fn a_request_without_an_end_does_not_keep_the_others_from_a_name() {
    let answers = Arc::new(Answers::new(1 << 20));
    let _news = Ahead::begin_guest(&answers, "news".to_string(), Guest::Visitor).unwrap();
    assert!(!answers.ahead.may_name());
    if let Some(named) = answers.ahead.lock().running.get_mut("news") {
        named.begun = named.begun.checked_sub(TRIED_FOR).unwrap();
    }
    assert!(answers.ahead.may_name());
}

#[test]
fn a_name_has_a_place_only_when_the_app_made_a_page_for_it() {
    let answers = Arc::new(Answers::new(1 << 20));
    let from = [192, 0, 2, 1].into();
    let _ = open(&answers, ("eve", from), Page::NotMade, Names::Same);
    let _ = open(&answers, ("eve", from), Page::NotMade, Names::Also(key("eve 2")));
    // One whose answer never came, and one that the app answered without its database.
    drop(Ahead::begin(&answers, "cut off".to_string(), Who { name: key("eve"), from }, key("/list"), key("/list"), false).unwrap());
    begin(&answers, "a picture", "eve", "/list").0.answered(Page::Made, Names::Same);
    assert_eq!(size(&answers), (0, 0));
    assert_eq!(open(&answers, ("eve", from), Page::Made, Names::Same), 0);
    assert_eq!(open(&answers, ("eve", from), Page::NotMade, Names::Same), 1);
}

#[test]
fn a_new_name_is_the_one_of_the_same_person_until_he_signs_out() {
    let answers = Arc::new(Answers::new(1 << 20));
    let from = [192, 0, 2, 1].into();
    let next = |at: usize| Names::Also(key(&format!("ann {at}")));
    for at in 0..100 {
        assert_eq!(open(&answers, (&format!("ann {at}"), from), Page::Made, next(at + 1)), usize::from(at > 0), "{at}");
    }
    assert_eq!(size(&answers), (1, MOST_NAMES), "the first ones are forgotten");
    assert_eq!(open(&answers, ("ann 95", from), Page::NotMade, next(101)), 1, "a request that was on its way");
    // Bob gets a name that is hers: it stays hers.
    assert_eq!((open(&answers, ("bob", from), Page::Made, next(101)), open(&answers, ("bob", from), Page::Made, Names::Same)), (0, 1));
    let hers = place(&answers, "ann 101");
    assert!(hers.is_some() && hers == place(&answers, "ann 100") && hers != place(&answers, "bob"));
    // She signs out while another page of hers is made.
    let (late, visit) = begin(&answers, "late", "ann 101", "/list");
    visit.saw(plain("options", "options"));
    assert_eq!(open(&answers, ("ann 100", from), Page::Made, Names::Ended), 1);
    drop(late);
    assert_eq!((size(&answers), place(&answers, "ann 101")), ((1, 1), None), "bob alone");
}

/// The page is not over yet when the browser asks for the next one with the cookie that it got.
#[test]
fn a_new_name_counts_before_the_request_ends_that_brought_it() {
    let answers = Arc::new(Answers::new(1 << 20));
    see(&answers, "ann 1", "/list", &[("options", "options")]);
    let (running, _visit) = begin(&answers, "first", "ann 1", "/list");
    running.answered(Page::Made, Names::Also(key("ann 2")));
    let (_next, visit) = begin(&answers, "second", "ann 2", "/list");
    assert_eq!(visit.waiting(), 1);
    // Two first requests at the same time: the name that the second one brought is found when both are over.
    let (one, asks) = begin(&answers, "one", "bob 1", "/list");
    let (two, asks_too) = begin(&answers, "two", "bob 1", "/list");
    [&asks, &asks_too].iter().for_each(|visit| visit.saw(plain("options", "options")));
    one.answered(Page::Made, Names::Also(key("bob 2")));
    two.answered(Page::Made, Names::Also(key("bob 3")));
    drop((one, two));
    let his = place(&answers, "bob 1");
    assert!(his.is_some() && his == place(&answers, "bob 2") && his == place(&answers, "bob 3"));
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
