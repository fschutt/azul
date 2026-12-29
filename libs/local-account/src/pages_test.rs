use super::*;

/// A question of 1,000 characters and more, as `azci config approve` asks it, with the hosts and the secrets in it.
fn long() -> (String, Vec<String>) {
    let secrets = (0..6).map(|at| format!("SECRET_NUMBER_{at}"));
    let hosts = (0..34).map(|at| format!("host-{at}.of-the-shop.example"));
    let names: Vec<String> = secrets.chain(hosts).collect();
    let lines: Vec<String> = names.chunks(5).enumerate().map(|(job, names)| format!("the job {job} of ci.yml: reach {}", names.join(", "))).collect();
    let question = format!("approve github.com/acme/shop: {}", lines.join("; "));
    assert!((1000..1600).contains(&question.chars().count()), "{}", question.chars().count());
    (question, names)
}

fn texts(pages: &Pages) -> Vec<String> {
    pages.before_the_last().into_iter().chain([pages.last()]).map(|page| page.text).collect()
}

#[test]
fn every_host_and_every_secret_of_a_long_question_stands_whole_on_a_page() {
    let (question, names) = long();
    let pages = Pages::of(&question).unwrap();
    let texts = texts(&pages);
    assert!(texts.len() > 1 && texts.iter().all(|text| !text.is_empty() && text.chars().count() <= PAGE_CHARS), "{texts:?}");
    for name in &names {
        assert!(texts.iter().any(|text| text.contains(name)), "{name} is on no page: {texts:?}");
    }
    assert_eq!(texts.join(" "), question, "nothing is left out, and nothing is there twice");
    // what the dialogs show, one after the other
    let mut shown = Vec::new();
    let mut last = String::new();
    let said = pages.turn(&mut |page| { shown.push((page.number, page.of)); Turned::Next }, &mut |reason| { last = reason.to_string(); Said::Yes });
    assert_eq!((said, shown), (Said::Yes, (1..texts.len()).map(|number| (number, texts.len())).collect()));
    assert!(last.ends_with(&texts[texts.len() - 1]) && last.contains(&format!("{0} of {0}: ", texts.len())) && last.chars().count() <= MOST_CHARS, "{last}");
}

#[test]
fn a_no_on_the_second_page_ends_the_question() {
    let pages = Pages::of(&long().0).unwrap();
    assert!(pages.count() > 2);
    for (turned, end) in [(Turned::No, Said::No), (Turned::NoAnswer, Said::NoAnswer), (Turned::NotShown, Said::NotAsked)] {
        let mut shown = 0;
        let said = pages.turn(
            &mut |_| {
                shown += 1;
                if shown == 2 { turned } else { Turned::Next }
            },
            &mut |_| panic!("the page that takes the yes came after {turned:?}"),
        );
        assert_eq!((said, shown), (end, 2));
    }
}

#[test]
fn a_short_question_is_one_page_and_reads_as_it_was_written() {
    let pages = Pages::of(" give NPM_TOKEN to ci:push of github.com/alice/shop\n").unwrap();
    assert_eq!((pages.count(), pages.reason()), (1, "give NPM_TOKEN to ci:push of github.com/alice/shop".to_string()));
    assert_eq!(pages.turn(&mut |_| panic!("one page needs no next one"), &mut |_| Said::Yes), Said::Yes);
    assert_eq!(Pages::of(&"a".repeat(MOST_CHARS)).map(|pages| pages.count()), Ok(1));
}

#[test]
fn a_question_of_more_pages_than_a_person_reads_is_refused() {
    let most = "word ".repeat(PAGE_CHARS / 5 * MOST_PAGES);
    assert_eq!(Pages::of(&most).map(|pages| pages.count()), Ok(MOST_PAGES));
    let more = format!("{most}evil.example");
    assert_eq!(Pages::of(&more), Err(TooLong { pages: MOST_PAGES + 1 }));
    assert!(Pages::of(&more).unwrap_err().to_string().contains("9 pages"));
}

/// Whoever writes a part of the question cannot push the rest out of sight, neither with one long word nor with a lot of nothing.
#[test]
fn a_word_without_an_end_and_a_gap_without_an_end_hide_nothing() {
    let word = format!("give KEY to {} and evil.example", "x".repeat(700));
    let pages = texts(&Pages::of(&word).unwrap());
    assert!(pages.concat().contains(&"x".repeat(700)) && pages.last().unwrap().contains("evil.example"), "{pages:?}");
    let gap = format!("give KEY to a.example{}and evil.example", " ".repeat(5000));
    assert_eq!(texts(&Pages::of(&gap).unwrap()), ["give KEY to a.example", "and evil.example"]);
    let wide = "\u{e9}\u{4e16}".repeat(400);
    assert_eq!(texts(&Pages::of(&wide).unwrap()).concat(), wide, "a page ends between two characters");
}
