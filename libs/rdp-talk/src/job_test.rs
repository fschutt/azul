use super::*;

#[test]
fn a_job_is_one_line_and_a_password_that_windows_takes() {
    let new = |text: &str| Some(Password::new(text));
    assert!(Job::new("Get-Date", None, 60).is_ok());
    assert!(Job::new("Get-Date", new(&"\u{e4}".repeat(127)), 60).is_ok());
    for line in ["", "  ", "a\nb", "a\rb", "a\0", &"a".repeat(4097)] {
        assert_eq!(Job::new(line, None, 60), Err(NoJob::Line), "{line:?}");
    }
    for password in ["", "a\nb", &"a".repeat(128)] {
        assert_eq!(Job::new("Get-Date", new(password), 60), Err(NoJob::Password), "{password:?}");
    }
}

#[test]
fn a_job_from_a_line_has_the_same_rules() {
    let job = Job::new("Get-Date", Some(Password::new("new one")), 60).unwrap();
    let line = serde_json::to_string(&job).unwrap();
    assert_eq!(line, r#"{"line":"Get-Date","new_password":"new one","seconds":60}"#);
    assert_eq!(serde_json::from_str::<Job>(&line).unwrap(), job);
    assert!(serde_json::from_str::<Job>(r#"{"line":"a\nb","new_password":null,"seconds":60}"#).is_err());
}

#[test]
fn no_password_is_ever_printed() {
    let account = Account { user: "anna".to_string(), domain: None, password: Password::new("correct horse") };
    let job = Job::new("Get-Date", Some(Password::new("battery staple")), 60).unwrap();
    let text = format!("{account:?} {job:?}");
    assert!(!text.contains("horse") && !text.contains("staple"), "{text}");
}
