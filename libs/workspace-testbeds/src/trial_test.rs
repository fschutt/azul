use super::*;

fn read(words: &[&str]) -> Result<Place, String> {
    let words: Vec<String> = words.iter().map(|word| word.to_string()).collect();
    Place::read(&words, "vmtest", &mut |_, flag, value| match flag {
        "--own" => value().map(|_| Flag::Known),
        _ => Ok(Flag::Other),
    })
}

#[test]
fn every_program_reads_the_same_options() {
    let place = read(&["root@192.0.2.1", "--port", "2222", "--own", "--port", "--domain", "example.org", "--accept-host-key"]).unwrap();
    assert_eq!((place.user.as_str(), place.host.as_str(), place.port, place.new_host_key), ("root", "192.0.2.1", 2222, NewHostKey::Take));
    assert_eq!((place.address().as_str(), place.work.to_str()), ("test@example.org", Some("azworkspace-vmtest-work")));
    assert!(place.program.ends_with("azlin-root"));
    for bad in [&[][..], &["host"], &["@host"], &["root@"], &["root@h", "--port"], &["root@h", "--port", "x"], &["root@h", "--other"], &["root@h", "--own"]] {
        assert!(read(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn a_new_host_key_is_not_taken_unasked() {
    assert_eq!(read(&["root@h"]).unwrap().new_host_key, NewHostKey::Ask);
}

#[test]
fn one_failure_fails_the_trial() {
    let mut verdict = Verdict::default();
    verdict.say(true, "a");
    assert_eq!((verdict.must("b", Ok(1)), verdict.failed), (Some(1), 0));
    assert_eq!((verdict.must::<u8>("c", Err("no".to_string())), verdict.failed), (None, 1));
    verdict.say(true, "d");
    assert_eq!(verdict.failed, 1);
}
