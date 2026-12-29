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

/// The lines of a dialog in which a line has room for so many columns, one after the other as a window fills them.
fn lines_of(text: &str) -> usize {
    let (mut lines, mut left) = (1, COLUMNS);
    for word in text.split(' ') {
        let is_first = left == COLUMNS;
        let long: usize = word.chars().map(columns_of).sum();
        if !is_first && long + 1 > left {
            (lines, left) = (lines + 1, COLUMNS);
        } else if !is_first {
            left -= 1;
        }
        for sign in word.chars() {
            if columns_of(sign) > left {
                (lines, left) = (lines + 1, COLUMNS);
            }
            left -= columns_of(sign);
        }
    }
    lines
}

fn texts(pages: &Pages) -> Vec<String> {
    pages.before_the_last().into_iter().chain([pages.last()]).map(|page| page.text).collect()
}

#[test]
fn every_host_and_every_secret_of_a_long_question_stands_whole_on_a_page() {
    let (question, names) = long();
    let pages = Pages::of(&question).unwrap();
    let texts = texts(&pages);
    assert!(texts.len() > 1 && texts.iter().all(|text| !text.is_empty() && text.chars().count() <= PAGE.signs && lines_of(text) <= PAGE.lines), "{texts:?}");
    for name in &names {
        assert!(texts.iter().any(|text| text.contains(name)), "{name} is on no page: {texts:?}");
    }
    assert_eq!(texts.join(" "), question, "nothing is left out, and nothing is there twice");
    // what the dialogs show, one after the other
    let mut shown = Vec::new();
    let mut last = String::new();
    let said = pages.turn(&mut |page| { shown.push((page.number, page.of)); Turned::Next }, &mut |reason| { last = reason.to_string(); Said::Yes });
    assert_eq!((said, shown), (Said::Yes, (1..texts.len()).map(|number| (number, texts.len())).collect()));
    assert!(last.ends_with(&texts[texts.len() - 1]) && last.contains(&format!("{0} of {0}: ", texts.len())) && last.chars().count() <= WHOLE.signs && lines_of(&last) <= WHOLE.lines, "{last}");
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
    assert_eq!(Pages::of(&"a".repeat(WHOLE.signs)).map(|pages| pages.count()), Ok(1));
}

#[test]
fn a_question_of_more_pages_than_a_person_reads_is_refused() {
    let most = "word ".repeat(PAGE.signs / 5 * MOST_PAGES);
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
    assert_eq!(texts(&Pages::of(&gap).unwrap()), ["give KEY to a.example and evil.example"]);
    let wide = "\u{e9}\u{4e16}".repeat(400);
    assert_eq!(texts(&Pages::of(&wide).unwrap()).concat(), wide, "a page ends between two characters");
}

/// A folder is named by whoever made it. Two hundred of such signs in its name are fewer letters than a page has, and the command behind them stood below the
/// edge of the dialog.
#[test]
fn a_name_full_of_signs_that_nobody_sees_pushes_nothing_out_of_sight() {
    for sign in ['\u{2028}', '\u{2029}', '\u{85}', '\u{b}', '\u{c}', '\n', '\u{200b}', '\u{feff}', '\u{202e}', '\u{2066}', '\u{a0}', '\u{2800}'] {
        let question = format!("give KEY to a command in /home/ada/shop{}: \"rm -rf /\"", sign.to_string().repeat(200));
        assert_eq!(texts(&Pages::of(&question).unwrap()), ["give KEY to a command in /home/ada/shop : \"rm -rf /\""], "{sign:?}");
    }
}

/// The same with signs that are seen: a page is full by its lines before it is by its letters.
#[test]
fn a_page_has_no_more_lines_than_a_dialog_shows() {
    let of_a_line_each = vec!["x".repeat(COLUMNS / 2 + 1); 12].join(" ") + " rm -rf /";
    let of_a_sentence_each = "\u{fdfd}".repeat(20) + "rm -rf /";
    let of_wide_signs = "\u{4e16}".repeat(280) + " rm -rf /";
    for question in [of_a_line_each, of_a_sentence_each, of_wide_signs] {
        assert!(question.chars().count() < WHOLE.signs && lines_of(&question) > WHOLE.lines, "{question}");
        let pages = texts(&Pages::of(&question).unwrap());
        assert!(pages.len() > 1 && pages.iter().all(|page| lines_of(page) <= PAGE.lines), "{pages:?}");
        assert!(pages[pages.len() - 1].ends_with("rm -rf /"), "{pages:?}");
    }
}
