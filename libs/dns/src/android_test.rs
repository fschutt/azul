//! What the two calls give, read without a phone. The calls themselves need one.

use super::*;

fn txt(buffer: &[u8], length: i32) -> Result<Vec<String>, NoAnswer> {
    read(buffer, length, Kind::Txt).map(Answer::txt)
}

/// `v=DKIM1` at `a.b`, as a server writes it.
const ANSWER: &[u8] = &[
    0, 1, 0x81, 0x80, 0, 1, 0, 1, 0, 0, 0, 0, 1, b'a', 1, b'b', 0, 0, 16, 0, 1, 0xc0, 0x0c, 0, 16, 0, 1, 0, 0, 0, 60, 0, 8, 7, b'v', b'=', b'D', b'K', b'I', b'M', b'1',
];

#[test]
fn an_answer_is_as_long_as_the_call_says() {
    let mut buffer = ANSWER.to_vec();
    buffer.resize(4096, 0);
    let length = i32::try_from(ANSWER.len()).unwrap();
    assert_eq!(txt(&buffer, length), Ok(vec![String::from("v=DKIM1")]));
    // An error of the system, nothing, a cut answer, and a length that cannot be.
    for wrong in [-64, 0, length - 1, 5000] {
        assert_eq!(txt(&buffer, wrong), Err(NoAnswer), "{wrong}");
    }
}

#[test]
fn a_name_that_is_not_there_is_an_answer() {
    let mut buffer = ANSWER[..21].to_vec();
    (buffer[3], buffer[7]) = (0x83, 0);
    assert_eq!(txt(&buffer, 21), Ok(Vec::new()));
}
