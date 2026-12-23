use super::*;
use crate::kept::Id;

#[test]
fn a_question_for_a_page_is_read_as_it_was_written() {
    let class = Class { door: Door { secure: true, port: 8443 }, phone: true, language: languages_of("de-DE,de;q=0.9,en;q=0.5") };
    for (class, how) in [(class, How::Make), (Class::default(), How::Has)] {
        let id = Id { root: [7; 32], text: Arc::from("/a%20b?x=1&y=2"), door: class.door };
        let text = question("shop.example.org", &Wanted { id: &id, class, how, is_here: false, most: 1 });
        let (first, rest) = text.split_once('\n').expect("two lines");
        let words: Vec<&str> = first.split(' ').collect();
        assert_eq!(words[..2], ["page", "shop.example.org"]);
        assert_eq!(parse(&words[2..], rest), Some(Question { root: id.root, class, how, text: id.text.to_string() }), "{text}");
    }
    let root = "07".repeat(32);
    let good = [root.as_str(), "has", "plain", "0", "computer", ""];
    assert!(parse(&good, "/").is_some());
    for (at, bad) in [(0, "07"), (1, "take"), (2, "http"), (3, "-1"), (3, "70000"), (4, "tablet"), (5, "DE"), (5, "de,de"), (5, "de;q=1")] {
        let mut words = good;
        words[at] = bad;
        assert_eq!(parse(&words, "/"), None, "{words:?}");
    }
    assert_eq!(parse(&good[..5], "/"), None);
}

#[test]
fn only_the_words_of_an_answer_count_and_everything_else_is_none() {
    for said in [Said::HasIt(b"x".to_vec()), Said::Older, Said::None, Said::NotAllowed] {
        let (word, body) = words(said.clone());
        assert_eq!(read(Ok((word.to_string(), body))), Asked::Said(said));
    }
    assert_eq!(read(Ok(("unknown".to_string(), b"x".to_vec()))), Asked::NoAnswer);
    assert_eq!(read(Err(Failed::NoAnswer(azlin_mesh::fault::Fault::Late))), Asked::NoAnswer);
}
