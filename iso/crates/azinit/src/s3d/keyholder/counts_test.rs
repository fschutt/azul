use super::*;

/// A busy morning is no fault, so everybody gets a signature. The operator hears of it, once in an hour.
#[test]
fn many_signatures_in_an_hour_are_told_once() {
    let mut all = All::new();
    let begin = all.since;
    let told = |all: &mut All, now| {
        let much = (0..MANY_IN_AN_HOUR + 10).map(|_| all.one_more(now));
        much.filter(|much| *much == Much::MoreThanUsual).count()
    };
    assert_eq!(told(&mut all, begin), 1);
    assert_eq!(told(&mut all, begin), 0);
    assert_eq!(told(&mut all, begin + Duration::from_secs(60 * 60)), 1);
}

#[test]
fn one_account_gets_so_many_papers_in_an_hour_and_the_others_get_theirs() {
    let mut papers = Papers::new(PAPERS_IN_AN_HOUR);
    let begin = papers.since;
    let (greedy, other) = (
        AccountId::from_bytes([1; 16]),
        AccountId::from_bytes([2; 16]),
    );
    for _ in 0..PAPERS_IN_AN_HOUR {
        papers.one_more(greedy, begin).unwrap();
    }
    assert_eq!(papers.one_more(greedy, begin), Err(TooMany));
    assert_eq!(papers.one_more(other, begin), Ok(()));
    let later = begin + Duration::from_secs(60 * 60);
    assert_eq!(papers.one_more(greedy, later), Ok(()));
}
