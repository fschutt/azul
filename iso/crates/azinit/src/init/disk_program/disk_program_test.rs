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
            Question::Start => assert!(keeps.is_empty(), "{question:?}: {keeps:?}"),
            Question::Health(_) | Question::SelfTest(..) => {
                assert_eq!(keeps, CapabilitySet::SYS_RAWIO, "{question:?}");
            }
        }
    }
}

/// With a limit below what the program has already, every request for memory fails, and no disk of the server could be read.
#[test]
fn the_limit_of_memory_lies_above_what_the_program_has() {
    let status = "Name:\tazinit\nVmPeak:\t    5400 kB\nVmSize:\t    5312 kB\nVmLck:\t       0 kB\n";
    assert_eq!(addresses(status), Some(5312 * 1024));
    for wrong in [
        "",
        "VmPeak:\t    5400 kB\n",
        "VmSize:\t    5312 MB\n",
        "VmSize:\t many kB\n",
        "VmSize:\t 18446744073709551615 kB\n",
    ] {
        assert_eq!(addresses(wrong), None, "{wrong:?}");
    }
}
