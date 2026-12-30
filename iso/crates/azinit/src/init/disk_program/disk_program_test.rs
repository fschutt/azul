use super::*;

/// A word that two questions have would start a self-test where somebody only wanted to read.
#[test]
fn each_question_has_one_word_and_no_other_word_is_a_question() {
    for question in Question::ALL {
        assert_eq!(Question::parse(question.word()), Some(question));
    }
    for word in [
        "",
        "start",
        "test",
        "health",
        "TEST-LONG-ATA",
        "health-ata ",
    ] {
        assert_eq!(Question::parse(word), None, "{word:?}");
    }
}

/// The right to send commands to the disk itself can also overwrite its firmware. To read a label it is not needed.
#[test]
fn only_a_question_to_the_firmware_keeps_a_right_of_root() {
    for question in Question::ALL {
        let keeps = question.needs();
        match question {
            Question::Start(_) => assert!(keeps.is_empty(), "{question:?}: {keeps:?}"),
            Question::Health(_) | Question::SelfTest(..) => {
                assert_eq!(keeps, CapabilitySet::SYS_RAWIO, "{question:?}");
            }
        }
    }
}
