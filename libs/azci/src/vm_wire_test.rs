use super::*;

#[test]
fn a_line_and_the_parts_after_it_come_back() {
    let mut stream = Vec::new();
    put_line(&mut stream, &Said::Rests { killed: 3 }).unwrap();
    let parts = [Part::Out(b"out".to_vec()), Part::Errors(Vec::new()), Part::End(Answer::Passed)];
    parts.iter().for_each(|one| put_part(&mut stream, one).unwrap());
    let mut from = stream.as_slice();
    assert_eq!(line::<Said>(&mut from).unwrap(), Said::Rests { killed: 3 });
    parts.iter().for_each(|one| assert_eq!(&part(&mut from).unwrap(), one));
    assert!(part(&mut from).is_err(), "the end of a stream is no end of a step");
}

#[test]
fn what_nobody_knows_is_not_passed() {
    assert_eq!(line::<Said>(&mut b"{\"said\":\"splendid\"}\n".as_slice()).unwrap(), Said::NotKnown);
    assert!(line::<Said>(&mut b"{\"said\":\"done\"}".as_slice()).is_err(), "a line that is cut");
    let said = |kind: u8, text: &[u8]| { let mut out = vec![kind]; out.extend((text.len() as u32).to_le_bytes()); out.extend(text); out };
    assert_eq!(part(&mut said(3, b"hello").as_slice()).unwrap(), Part::End(Answer::NotKnown));
    assert!(part(&mut said(9, b"").as_slice()).is_err());
    let mut long = vec![1u8];
    long.extend(u32::MAX.to_le_bytes());
    assert!(part(&mut long.as_slice()).is_err());
}
