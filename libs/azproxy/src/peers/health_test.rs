use super::{super::seat::Said, *};

fn report() -> Report {
    Report {
        version: "0.2.0".to_string(),
        runner: Some("0.1.0".to_string()),
        boot: 7,
        cores: 8,
        running: 5,
        lists: vec![("main".to_string(), 9)],
        seats: BTreeMap::from([("blog.example.org".to_string(), Seat { number: 3, server: "ab".repeat(16), said: Said::Alone })]),
        odd_seats: std::collections::BTreeSet::new(),
        cut: false,
        tells: Tells::Counts,
        sites: vec![
            SiteLine { host: "blog.example.org".to_string(), version: 12, root: [1; 8], app: App::Ready, places: 4, running: 3, need: Need::Files, writes: 6, secrets: vec![Told { name: "A".to_string(), made: Some((50, [3; 16])) }, Told { name: "B".to_string(), made: None }], odd_secrets: Vec::new() },
            SiteLine { host: "www.example.org".to_string(), version: 1, ..SiteLine::default() },
        ],
    }
}

#[test]
fn a_report_reads_back_as_it_was_written_and_a_newer_one_may_say_more() {
    let text = report().to_text();
    assert_eq!(Report::parse(&text), Some(report()));
    assert_eq!(Report::parse(&text.replace("boot 7\n", "boot 7\nweather sunny\n")), Some(report()));
    assert_eq!(report().site("www.example.org").map(|site| site.version), Some(1));
}

#[test]
fn a_text_that_is_no_report_is_refused() {
    for text in ["", "hello", "azproxy-health 1\n", &report().to_text().replace("site blog", "site ../blog"), &report().to_text().replace("cores 8", "cores many"), &"x".repeat(MOST_BYTES + 1)] {
        assert_eq!(Report::parse(text), None, "{}", &text[..text.len().min(80)]);
    }
}

#[test]
fn a_report_of_very_many_sites_stays_under_its_cap() {
    let mut big = report();
    big.sites = (0..5000).map(|n| SiteLine { host: format!("site-{n}.example.org"), ..SiteLine::default() }).collect();
    let text = big.to_text();
    assert!(text.len() <= MOST_BYTES);
    let read = Report::parse(&text).unwrap();
    assert!(read.cut && !report().cut, "whoever reads it knows that it is not all");
    assert_eq!(read.seats, big.seats);
}

#[test]
fn a_server_is_up_at_the_first_answer_down_after_three_failures_and_back_after_three_answers() {
    let mut standing = Standing::default();
    assert!(!standing.is_known());
    assert_eq!(standing.note(true, 0), Some(true));
    assert_eq!([standing.note(false, 1), standing.note(false, 2)], [None, None]);
    assert!(standing.is_up() && standing.is_turning(2), "two failures are a hiccup");
    assert_eq!(standing.note(false, 3), Some(false));
    assert!(!standing.is_turning(3), "it is down, and asked at the usual pace");
    assert_eq!([standing.note(true, 4), standing.note(true, 5)], [None, None]);
    assert!(standing.is_turning(5));
    assert_eq!(standing.note(true, 6), Some(true));
    assert!(!standing.is_turning(6));
    assert_eq!([standing.note(false, 7), standing.note(true, 8), standing.note(false, 9), standing.note(false, 10)], [None; 4], "failures count in a row");
}

#[test]
fn a_server_that_goes_down_again_and_again_has_to_answer_longer() {
    let mut standing = Standing::default();
    standing.note(true, 0);
    let mut now = 0;
    for _ in 0..FLAPS {
        for _ in 0..DOWN_AFTER {
            now += 1;
            standing.note(false, now);
        }
        assert!(!standing.is_up());
        let mut answers = 0;
        while !standing.is_up() {
            now += 1;
            answers += 1;
            standing.note(true, now);
            assert!(!standing.is_turning(now) || standing.drops.len() < FLAPS);
        }
        assert_eq!(answers, if standing.drops.len() < FLAPS { UP_AFTER } else { UP_AFTER_FLAPS });
    }
    now += FLAP_SECONDS;
    for _ in 0..DOWN_AFTER {
        standing.note(false, now);
    }
    assert_eq!([standing.note(true, now), standing.note(true, now)], [None, None]);
    // The oldest of the last three drops is long ago by now.
    assert_eq!(standing.note(true, now), Some(true));
}

#[test]
fn a_server_that_never_answered_is_known_to_be_down_after_three_failures() {
    let mut standing = Standing::default();
    for at in 0..u64::from(DOWN_AFTER) {
        assert!(!standing.is_known());
        assert_eq!(standing.note(false, at), None);
    }
    assert!(standing.is_known() && !standing.is_up());
}

/// A newer azproxy may say more about a seat. The rest of its report counts, and nobody gives a seat to that app meanwhile.
#[test]
fn a_seat_that_cannot_be_read_costs_this_seat_and_not_the_report() {
    for text in [report().to_text().replace("seat blog.example.org 3:", "seat blog.example.org 0:"), report().to_text().replace(":alone\n", ":rule\n"), report().to_text().replace(":alone\n", ":alone more\n")] {
        assert_ne!(text, report().to_text());
        let read = Report::parse(&text).unwrap();
        assert!(read.seats.is_empty() && read.odd_seats.contains("blog.example.org"));
        assert_eq!((read.sites, read.lists), (report().sites, report().lists));
    }
}

/// A report of a server with a later azproxy, as it comes over the link: each place that has fixed words holds one that this version does not know,
/// each line has more words at its end, and there are lines of a kind that is new.
static LATER: &str = "azproxy-health 1
version 0.9.0
runner 0.9.0
boot 7
cores 8
running 5
weather sunny
list main 9 since-noon
seat blog.example.org 3:abababababababababababababababab:rota
site blog.example.org 12 0101010101010101 asleep 4 3 some 6 A:50:03030303030303030303030303030303,B,C:sealed:9,D:50:xyz,?! later words
site www.example.org 2 0000000000000000 ready 1 0 - 0 -
";

#[test]
fn an_unknown_word_costs_its_own_place_and_not_the_report() {
    let report = Report::parse(LATER).unwrap();
    assert_eq!((report.version.as_str(), report.boot, report.cores, report.running, report.cut), ("0.9.0", 7, 8, 5, false));
    assert!(report.seats.is_empty() && report.odd_seats.contains("blog.example.org"));
    let blog = report.site("blog.example.org").unwrap();
    assert_eq!((blog.version, blog.root, blog.places, blog.running, blog.writes), (12, [1; 8], 4, 3, 6));
    assert_eq!((blog.app, blog.need), (App::Starting, Need::Unknown), "it is not ready, and nobody says that it has no files");
    assert_eq!(blog.secrets, [Told { name: "A".to_string(), made: Some((50, [3; 16])) }, Told { name: "B".to_string(), made: None }]);
    assert_eq!(blog.odd_secrets, ["C", "D", ""]);
    let www = report.site("www.example.org").unwrap();
    assert_eq!((www.app, www.need, www.is_unclear("A")), (App::Ready, Need::None, false));
}

#[test]
fn a_word_about_a_secret_that_cannot_be_read_makes_that_one_unclear_and_one_without_a_name_makes_all() {
    let line = |told: &str| Report::parse(&LATER.replace("A:50:03030303030303030303030303030303,B,C:sealed:9,D:50:xyz,?!", told)).unwrap().site("blog.example.org").unwrap().clone();
    let one = line("A,C:sealed:9");
    assert_eq!((one.is_unclear("A"), one.is_unclear("C"), one.is_unclear("D")), (false, true, false));
    let any = line("A,?!");
    assert!(any.is_unclear("A") && any.is_unclear("D"));
    assert!(!line("-").is_unclear("A"));
}

/// The questions as they are written on the link: by this version, by later ones, and words that are none.
#[test]
fn a_question_for_a_later_form_gets_the_highest_one_that_both_know() {
    let form = |question: &str| form_for(&question.split(' ').skip(1).collect::<Vec<_>>());
    for question in ["health", "health 1", "health 2", "health 7 zstd brief"] {
        assert_eq!(form(question), Some(1), "{question}");
    }
    for question in ["health 0", "health -1", "health two", "health  2"] {
        assert_eq!(form(question), None, "{question}");
    }
}

#[test]
fn a_report_says_how_its_server_tells_of_changes() {
    let counts = Report { boot: 7, ..Report::default() };
    assert!(!counts.to_text().contains("changes"), "as a server says it that knows no numbers");
    assert_eq!(Report::parse(&counts.to_text()).unwrap().tells, Tells::Counts);
    let numbers = Report { boot: 7, tells: Tells::Numbers(12), ..Report::default() };
    assert_eq!(Report::parse(&numbers.to_text()).unwrap().tells, Tells::Numbers(12));
    assert!(Report::parse(&numbers.to_text().replace("changes 12", "changes twelve")).is_none());
}
