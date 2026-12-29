use super::*;

/// A question of 1,000 characters and more, as `azci config approve` asks it, with the hosts and the secrets in it.
fn long() -> (String, Vec<String>) {
    let secrets = (0..6).map(|at| format!("SECRET_NUMBER_{at}"));
    let hosts = (0..28).map(|at| format!("host-{at}.of-the-shop.example"));
    let names: Vec<String> = secrets.chain(hosts).collect();
    let lines: Vec<String> = names.chunks(5).enumerate().map(|(job, names)| format!("the job {job} of ci.yml: reach {}", names.join(", "))).collect();
    let question = format!("approve github.com/acme/shop: {}", lines.join("; "));
    assert!((1000..1600).contains(&question.chars().count()), "{}", question.chars().count());
    (question, names)
}

/// The lines of a dialog, one after the other as a window fills them.
fn lines_of(text: &str) -> usize {
    let (mut lines, mut left) = (1, LINE);
    for word in text.split(' ') {
        let is_first = left == LINE;
        let long: usize = word.chars().map(halves_of).sum();
        if !is_first && long + BLANK > left {
            (lines, left) = (lines + 1, LINE);
        } else if !is_first {
            left -= BLANK;
        }
        for sign in word.chars() {
            if halves_of(sign) > left {
                (lines, left) = (lines + 1, LINE);
            }
            left -= halves_of(sign);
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
    let words_of_a_page = Pages::of(&"word ".repeat(100)).unwrap().before_the_last()[0].text.split(' ').count();
    let most = "word ".repeat(words_of_a_page * MOST_PAGES);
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

/// A folder is named by whoever made it, and the command stands behind its name. No sign in it moves the command below the edge of the dialog: what has no known
/// width stands there as its number, and that is counted like every other word.
#[test]
fn no_sign_in_a_name_moves_the_command_out_of_sight() {
    let groups = [
        ("very wide", '\u{1242b}'), ("a sentence in one sign", '\u{fdfd}'), ("an accent of its own", '\u{301}'), ("a picture", '\u{1f600}'), ("from right to left", '\u{5e9}'),
        ("a new line", '\u{2028}'), ("a new line of a mainframe", '\u{85}'), ("no width", '\u{200b}'), ("the other direction", '\u{202e}'), ("a gap", '\u{a0}'),
    ];
    for (group, sign) in groups {
        let number = sign.escape_unicode().to_string();
        let question = |name: String| format!("give KEY to a command in /home/ada/shop{name}: \"rm -rf /\"");
        let few = Pages::of(&question(sign.to_string().repeat(3))).unwrap();
        assert_eq!((few.count(), few.reason()), (1, question(number.repeat(3))), "{group}");
        let pages = Pages::of(&question(sign.to_string().repeat(100))).unwrap();
        let shown = texts(&pages);
        assert!(shown.len() > 1 && shown.iter().all(|page| lines_of(page) <= PAGE.lines && page.chars().count() <= PAGE.signs), "{group}: {shown:?}");
        assert_eq!(shown.concat().replace(' ', ""), question(number.repeat(100)).replace(' ', ""), "{group}: nothing is left out");
        assert!(shown.join(" ").ends_with(": \"rm -rf /\"") && pages.reason().ends_with("/\""), "{group}: the command is the last thing before the yes: {shown:?}");
    }
    // our own line breaks are blanks
    assert_eq!(texts(&Pages::of("approve a:\n  host a.example").unwrap()), ["approve a: host a.example"]);
}

/// The same with letters that are known: a page is full by its lines before it is by its letters.
#[test]
fn a_page_has_no_more_lines_than_a_dialog_shows() {
    let of_a_line_each = vec!["x".repeat(LINE / 4 + 1); 12].join(" ") + " rm -rf /";
    let of_the_widest_letters = "W".repeat(280) + " rm -rf /";
    let of_chinese_signs = "\u{4e16}".repeat(280) + " rm -rf /";
    for question in [of_a_line_each, of_the_widest_letters, of_chinese_signs] {
        assert!(question.chars().count() < WHOLE.signs && lines_of(&question) > WHOLE.lines, "{question}");
        let pages = texts(&Pages::of(&question).unwrap());
        assert!(pages.len() > 1 && pages.iter().all(|page| lines_of(page) <= PAGE.lines), "{pages:?}");
        assert!(pages[pages.len() - 1].ends_with("rm -rf /"), "{pages:?}");
    }
}
