use super::*;

#[test]
fn an_answer_comes_without_white_space_and_a_no_is_none() {
    let questions = Questions::new();
    assert_eq!(questions.ask("sh", &["-c", "echo; echo \" 'dark' \""]).as_deref(), Some("'dark'"));
    assert_eq!(questions.ask("sh", &["-c", "echo no; exit 1"]), None);
    assert_eq!(questions.ask("no-such-program-of-a-desktop", &[]), None);
}

#[test]
fn programs_that_hang_cost_one_second_together() {
    let (questions, began) = (Questions::new(), Instant::now());
    for _ in 0..20 {
        assert_eq!(questions.ask("sh", &["-c", "sleep 60"]), None);
    }
    assert!(began.elapsed() < Duration::from_secs(10), "{:?}", began.elapsed());
}
