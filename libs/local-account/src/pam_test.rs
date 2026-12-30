use super::*;

/// What PAM gets for messages of these kinds: the number, and the text of each answer.
fn ask(talk: &mut Talk<'_>, styles: &[c_int]) -> (c_int, Vec<Option<String>>) {
    let messages: Vec<Message> = styles.iter().map(|style| Message { style: *style, text: c"?".as_ptr() }).collect();
    let pointers: Vec<*const Message> = messages.iter().map(ptr::from_ref).collect();
    let mut answers: *mut Response = ptr::null_mut();
    let count = c_int::try_from(styles.len()).expect("a few");
    let code = converse(count, pointers.as_ptr(), &mut answers, ptr::from_mut(talk).cast());
    if answers.is_null() {
        return (code, Vec::new());
    }
    let mut said = Vec::new();
    for at in 0..styles.len() {
        // SAFETY: `converse` made `count` answers.
        unsafe {
            let text = (*answers.add(at)).text;
            said.push((!text.is_null()).then(|| CStr::from_ptr(text).to_str().expect("text").to_owned()));
            libc::free(text.cast());
        }
    }
    // SAFETY: made by `converse` with `calloc`.
    unsafe { libc::free(answers.cast()) };
    (code, said)
}

fn talk(more: More<'_>) -> Talk<'_> {
    Talk { password: b"secret\0", heard: Heard::Nothing, more, asked: 0 }
}

/// Nobody answers a question that is not the one for the password.
fn nobody(_question: &str) -> Option<Zeroizing<String>> {
    None
}

#[test]
fn the_password_goes_to_the_first_hidden_question_only() {
    let mut nobody = nobody;
    let mut talk = talk(&mut nobody);
    assert_eq!(ask(&mut talk, &[TEXT_INFO, PROMPT_ECHO_OFF, ERROR_MSG]), (SUCCESS, vec![None, Some("secret".to_owned()), None]));
    assert_eq!(talk.heard, Heard::Password);
    assert_eq!(ask(&mut talk, &[TEXT_INFO]), (SUCCESS, vec![None]), "a sentence after it is no question");
    assert_eq!(talk.heard, Heard::Password);
    assert_eq!(ask(&mut talk, &[PROMPT_ECHO_OFF]), (CONV_ERR, vec![]), "a second secret is not the password again");
    assert_eq!(talk.heard, Heard::More);
}

/// The computer wants the code of a phone after the password.
#[test]
fn the_person_answers_what_the_computer_asks_besides_the_password() {
    let mut heard = Vec::new();
    let mut person = |question: &str| {
        heard.push(question.to_owned());
        Some(Zeroizing::new(format!("answer {}", heard.len())))
    };
    let mut talk = talk(&mut person);
    assert_eq!(ask(&mut talk, &[PROMPT_ECHO_OFF]), (SUCCESS, vec![Some("secret".to_owned())]));
    assert_eq!(ask(&mut talk, &[PROMPT_ECHO_OFF, TEXT_INFO, PROMPT_ECHO_ON]), (SUCCESS, vec![Some("answer 1".to_owned()), None, Some("answer 2".to_owned())]));
    assert_eq!((talk.heard, meaning(SUCCESS, talk.heard), meaning(AUTH_ERR, talk.heard)), (Heard::Password, Checked::Right, Checked::Wrong));
    assert_eq!(heard, ["?", "?"]);
}

/// The rules ask for a code and for no password: the yes says nothing about the password that was typed.
#[test]
fn a_code_alone_is_no_password() {
    let mut person = |_: &str| Some(Zeroizing::new("123456".to_owned()));
    let mut talk = talk(&mut person);
    assert_eq!(ask(&mut talk, &[PROMPT_ECHO_ON]), (SUCCESS, vec![Some("123456".to_owned())]));
    assert_eq!(meaning(SUCCESS, talk.heard), Checked::NotChecked(Cause::NotAskedForIt));
}

#[test]
fn an_answer_that_pam_cannot_take_and_a_question_without_an_end_stop_the_check() {
    for answer in ["a\0b".to_owned(), "x".repeat(MOST_BYTES + 1)] {
        let mut person = |_: &str| Some(Zeroizing::new(answer.clone()));
        let mut talk = talk(&mut person);
        assert_eq!(ask(&mut talk, &[PROMPT_ECHO_OFF, PROMPT_ECHO_OFF]), (CONV_ERR, vec![]));
        assert_eq!(talk.heard, Heard::More);
    }
    let mut asked = 0;
    let mut person = |_: &str| {
        asked += 1;
        Some(Zeroizing::new("again".to_owned()))
    };
    let mut talk = talk(&mut person);
    assert_eq!(ask(&mut talk, &[PROMPT_ECHO_OFF]).0, SUCCESS);
    for _ in 0..MOST_MORE {
        assert_eq!(ask(&mut talk, &[PROMPT_ECHO_ON]).0, SUCCESS);
    }
    assert_eq!(ask(&mut talk, &[PROMPT_ECHO_ON]), (CONV_ERR, vec![]));
    assert_eq!(ask(&mut talk, &[PROMPT_ECHO_ON]), (CONV_ERR, vec![]), "the check is over");
    assert_eq!((talk.heard, asked), (Heard::More, MOST_MORE));
}

#[test]
fn a_question_that_nobody_answers_ends_the_check() {
    for styles in [&[PROMPT_ECHO_ON][..], &[PROMPT_ECHO_OFF, PROMPT_ECHO_ON], &[PROMPT_ECHO_OFF, PROMPT_ECHO_OFF], &[5], &[0]] {
        let mut nobody = nobody;
        let mut talk = talk(&mut nobody);
        assert_eq!(ask(&mut talk, styles), (CONV_ERR, vec![]), "{styles:?}");
        assert_eq!(talk.heard, Heard::More, "{styles:?}");
    }
}

#[test]
fn a_call_without_messages_or_with_too_many_is_refused() {
    let mut nobody = nobody;
    let mut talk = talk(&mut nobody);
    let mut answers: *mut Response = ptr::null_mut();
    for count in [0, -1, MOST_MESSAGES + 1, c_int::MIN] {
        assert_eq!(converse(count, ptr::null(), &mut answers, ptr::from_mut(&mut talk).cast()), CONV_ERR, "{count}");
    }
    let none: [*const Message; 1] = [ptr::null()];
    assert_eq!(converse(1, none.as_ptr(), &mut answers, ptr::from_mut(&mut talk).cast()), CONV_ERR);
    assert_eq!(converse(1, none.as_ptr(), &mut answers, ptr::null_mut()), CONV_ERR);
    assert!(answers.is_null());
}

#[test]
fn a_yes_counts_only_after_the_question_for_the_password() {
    assert_eq!(meaning(SUCCESS, Heard::Password), Checked::Right);
    assert_eq!(meaning(SUCCESS, Heard::Nothing), Checked::NotChecked(Cause::NotAskedForIt), "rules that let everybody in");
    assert_eq!(meaning(SUCCESS, Heard::More), Checked::NotChecked(Cause::AskedForMore));
    assert_eq!(meaning(AUTH_ERR, Heard::Password), Checked::Wrong);
    assert_eq!(meaning(MAXTRIES, Heard::Password), Checked::LockedOut);
    for other in (1..=31).filter(|code| ![AUTH_ERR, PERM_DENIED, MAXTRIES].contains(code)) {
        assert_eq!(meaning(other, Heard::Password), Checked::NotChecked(Cause::Failed(other)));
    }
}

#[test]
fn what_cannot_be_a_password_is_not_asked_about() {
    for typed in [String::new(), "a\0b".to_owned(), "x".repeat(MOST_BYTES + 1)] {
        assert_eq!(check(&Zeroizing::new(typed), &mut nobody), Checked::Wrong);
    }
}

/// PAM of this computer, by hand: it notes a wrong password, and a third one can lock the account. `AZ_LOCAL_PASSWORD`: the right one, where
/// the rules in /etc/pam.d are the ones of a test.
#[test]
#[cfg_attr(not(feature = "real-pam-tests"), ignore = "asks PAM of this computer")]
fn pam_of_this_computer_answers() {
    let service = service().expect("rules");
    println!("rules: {service:?}, account: {:?}, may look up: {}", who(), may_look_up());
    assert_eq!(check(&Zeroizing::new("this is not the password of anybody".to_owned()), &mut nobody), Checked::Wrong);
    if let Ok(right) = std::env::var("AZ_LOCAL_PASSWORD") {
        assert_eq!(check(&Zeroizing::new(right), &mut nobody), Checked::Right);
    }
}
