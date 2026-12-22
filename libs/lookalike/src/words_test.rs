use super::*;

fn pictures(host: &str) -> Vec<(String, bool)> {
    parts(&Host::parse(host).unwrap())
        .into_iter()
        .map(|p| (p.picture, p.last))
        .collect()
}

#[test]
fn a_name_falls_into_its_words() {
    let words = |host: &str| {
        pictures(host)
            .into_iter()
            .map(|(w, _)| w)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        words("www.paypal-com.evil.example"),
        ["www", "paypal", "corn", "evil"],
        "an m is an rn"
    );
    assert_eq!(words("--a--.example"), ["a"]);
    for slash in ['\u{FF0F}', '\u{2044}', '\u{2215}', 'ノ', '丿', '〳', 'ǀ'] {
        assert_eq!(
            pictures(&format!("paypal.com{slash}konto.example")),
            [
                ("paypal".into(), true),
                ("corn".into(), true),
                ("konto".into(), true)
            ],
            "{slash}"
        );
    }
    assert_eq!(
        pictures("a-b.example"),
        [("a".into(), false), ("b".into(), true)]
    );
}

#[test]
fn every_word_of_the_lists_can_match() {
    for word in ACCOUNT
        .iter()
        .chain(HELP)
        .chain(TRADE)
        .chain(FILL)
        .chain(ENTRY)
    {
        // a name falls apart at every dash and sign: a word with one would never be found
        assert!(
            !word.is_empty()
                && word
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()),
            "{word}"
        );
    }
    let lists = Lists::default();
    let all: Vec<&String> = [
        &lists.account,
        &lists.help,
        &lists.money,
        &lists.fees,
        &lists.trade,
        &lists.fill,
    ]
    .into_iter()
    .flatten()
    .collect();
    let once: HashSet<&&String> = all.iter().collect();
    assert_eq!(all.len(), once.len(), "a word stands in one list");
}
