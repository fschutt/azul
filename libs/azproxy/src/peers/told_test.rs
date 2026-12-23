use super::*;

#[test]
fn a_long_word_goes_in_pieces_that_a_server_takes_and_no_line_is_lost() {
    let lines: Vec<String> = (0..9).map(|at| format!("a.de t {}", format!("{at}").repeat(30_000))).collect();
    let word = Word { origin: Arc::from("me"), boot: 1, first: 5, lines: lines.clone() };
    let pieces = pieces(&word);
    assert!(pieces.len() > 1 && pieces.iter().all(|piece| piece.len() <= MOST_QUESTION), "{:?}", pieces.iter().map(String::len).collect::<Vec<_>>());
    let read: Vec<Word> = pieces.iter().map(|piece| Word::parse(piece).expect("a word")).collect();
    assert_eq!(read.iter().flat_map(|word| word.lines.clone()).collect::<Vec<_>>(), lines);
    assert!(read.windows(2).all(|two| two[0].last().map(|last| last + 1) == Some(two[1].first)) && read[0].first == 5);
    let short = Word { origin: Arc::from("me"), boot: 1, first: 1, lines: vec!["a.de s".to_string()] };
    assert_eq!(super::pieces(&short), [short.text()]);
}
