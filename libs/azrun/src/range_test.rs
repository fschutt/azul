use super::*;

const PASSWD: &str = "root:x:0:0:root:/root:/bin/bash\nazrun:x:998:997::/var/lib/azrun:/usr/sbin/nologin\nada:x:1000:1000::/home/ada:/bin/bash\n";

fn files(passwd: &str, subuid: &str) -> Files {
    Files { passwd: passwd.to_string(), group: "azrun:x:997:azproxy\n".to_string(), subuid: subuid.to_string(), subgid: String::new() }
}

#[test]
fn each_runner_has_numbers_of_its_own_that_nobody_else_has() {
    let found = Numbers::find("azrun", &files(PASSWD, "ada:100000:65536\n")).unwrap();
    assert_eq!((found.user, found.group, found.first, found.count), (998, 997, BASE + 998 * COUNT, COUNT));
    assert!(found.has(found.first) && found.has(found.first + COUNT - 1) && !found.has(found.first - 1) && !found.has(found.first + COUNT) && !found.has(998));
    // The runner of a second instance has another user, so its range begins where no other one is.
    let next = Numbers::of(999, 999).unwrap();
    assert_eq!(next.first, found.first + COUNT);
    // The last one ends before the numbers that systemd uses, and fits into a signed number.
    let last = Numbers::of(MOST_SERVICE - 1, 1).unwrap();
    assert!(u64::from(last.first) + u64::from(last.count) < 2_147_352_576);
    assert!([found.first, last.first + last.count - 1, OF_SITES.0].into_iter().all(is_of_a_site) && ![0, 998, 100_000, OF_SITES.0 - 1, OF_SITES.1 + 1, u32::MAX].into_iter().any(is_of_a_site));
    assert_eq!(last.first + last.count - 1, OF_SITES.1);
    assert_eq!(found.map(998), format!("998 998 1\n{0} {0} {COUNT}\n", found.first));
}

#[test]
fn a_range_with_a_number_of_somebody_else_is_refused_by_name() {
    let first = BASE + 998 * COUNT;
    let refused = |files: &Files| match Numbers::find("azrun", files) {
        Err(NoRange::Wrong(why)) => why,
        other => panic!("{other:?}"),
    };
    let user = format!("{PASSWD}eve:x:{}:5::/:/bin/sh\n", first + 7);
    assert!(refused(&files(&user, "")).contains("/etc/passwd gives some of them to \"eve\""));
    for (start, count) in [(first + 5, 1), (first - 10, 11), (0, 4_294_967_295u32), (first + COUNT - 1, 9)] {
        assert!(refused(&files(PASSWD, &format!("ada:100000:65536\neve:{start}:{count}\n"))).contains("/etc/subuid gives some of them to \"eve\""), "{start} {count}");
    }
    // Beside it is free.
    for (start, count) in [(first - 10, 10), (first + COUNT, 10)] {
        assert!(Numbers::find("azrun", &files(PASSWD, &format!("eve:{start}:{count}\n"))).is_ok(), "{start} {count}");
    }
    let mut group = files(PASSWD, "");
    group.group.push_str(&format!("crew:x:{first}:\n"));
    assert!(refused(&group).contains("/etc/group gives some of them to \"crew\""));
}

#[test]
fn a_user_that_is_missing_or_too_strong_gets_no_range() {
    for (passwd, says) in [("", "has no user"), ("azrun:x:0:0::/:/bin/sh\n", "not started for root"), ("azrun:x:998:0::/:/bin/sh\n", "not started for root"), ("azrun:x:3000:3000::/:/bin/sh\n", "needs one below"), ("azrun:x:many:1::/:\n", "has no user")] {
        assert!(Numbers::find("azrun", &files(passwd, "")).unwrap_err().to_string().contains(says), "{passwd}");
    }
}

#[test]
fn only_the_words_of_the_unit_ask_for_a_range() {
    let words = |text: &str| text.split(' ').map(str::to_string).collect::<Vec<String>>();
    let serve = words("serve --home /x");
    assert_eq!(begin(&serve).unwrap(), (Began::AsOne, serve.as_slice()));
    assert_eq!(asked(&words("as-service azrun serve --home /x")), Some(("azrun", serve.as_slice())));
    let unit = crate::unit::unit_text(&crate::unit::Names::new(Some("shop")).unwrap(), crate::words::Users::Each, "/a", "/e", 60, None).unwrap();
    assert!(unit.contains(&format!("ExecStart=!/a {WORD} azrun-shop serve --home ")), "{unit}");
    assert!(begin(&words("as-service azrun state")).unwrap_err().contains("comes serve or give-back"));
    assert!(begin(&words("as-service azrun")).is_err());
}

/// A start that asks for a range and does not get one ends.
#[test]
fn a_start_without_the_right_for_a_range_ends() {
    let words = ["as-service", "a-user-that-nobody-has", "serve"].map(str::to_string);
    assert!(begin(&words).unwrap_err().contains("a-user-that-nobody-has") || !cfg!(target_os = "linux"));
}
