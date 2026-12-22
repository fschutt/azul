use azul_crypto::rng::OsRng;
use azul_storage::testing::TempDir;

use super::*;

/// 2026-12-22 13:05 UTC
const NOW: u64 = 1_797_944_700;
const DAY: u64 = 86_400;

/// The last hour of the day of [`NOW`], in which the servers agree on the next one.
const EVENING: u64 = NOW - NOW % DAY + 23 * 3_600;

fn seed(now: u64) -> Seed {
    Seed::fresh(now, day_number(now), &mut OsRng).unwrap()
}

#[test]
fn a_day_has_nothing_of_the_one_before_and_a_site_nothing_of_another() {
    let keys = Keys::default();
    let first = keys.today(NOW, true, &mut OsRng).unwrap();
    let second = keys.today(NOW + DAY, true, &mut OsRng).unwrap();
    assert_eq!((first.day + 1, second.made), (second.day, NOW + DAY), "made anew and not from the one before");
    let of = |seed: &Seed, host: &str| seed.site_key(host).unwrap();
    let (a, again) = (of(&first, "a.example"), of(&first, "a.example"));
    assert_eq!((a.key.as_slice(), a.mark), (again.key.as_slice(), again.mark));
    for other in [of(&first, "b.example"), of(&second, "a.example")] {
        assert_ne!(a.key.as_slice(), other.key.as_slice());
        assert_ne!(a.mark, other.mark);
    }
    assert!(keys.told(NOW, false).is_none() && keys.told(NOW + 2 * DAY, false).is_none(), "only the one of today is told");
}

#[test]
fn a_seed_comes_back_from_its_text_and_prints_no_secret() {
    let one = seed(NOW);
    let text = one.to_text();
    assert_eq!(Seed::parse(&text), Some(one.clone()));
    let secret = text.lines().last().unwrap().strip_prefix("state ").unwrap();
    assert_eq!(secret.len(), 64);
    assert!(!format!("{one:?} {:?}", one.site_key("a.example")).contains(&secret[..16]));
    for text in ["", "azproxy-count-key 2\n", &text[..text.len() - 9], &format!("{}more 1\n", &*text)] {
        assert_eq!(Seed::parse(text), None, "{text}");
    }
}

#[test]
fn a_restart_goes_on_with_the_key_of_today_and_the_file_has_no_older_one() {
    let dir = TempDir::new("count-key");
    let file = dir.path().join("count.key");
    let keys = Keys::at(Some(file.clone()));
    let one = keys.today(NOW, true, &mut OsRng).unwrap();
    assert_eq!(keys.today(NOW + 60, true, &mut OsRng), Some(one.clone()));
    assert_eq!(Keys::at(Some(file.clone())).today(NOW, true, &mut OsRng), Some(one.clone()));
    let old = std::fs::read_to_string(&file).unwrap();
    let next = keys.today(NOW + DAY, true, &mut OsRng).unwrap();
    assert_eq!(next.day, one.day + 1);
    assert_ne!(next.line, one.line);
    let text = std::fs::read_to_string(&file).unwrap();
    let state = |text: &str| text.lines().last().unwrap().to_string();
    assert_ne!(state(&text), state(&old));
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1, "no copy lies beside it");
    // No new one can be written and none can be made: the old one goes all the same.
    assert_eq!(keys.today(NOW + 2 * DAY, false, &mut OsRng), None);
    assert!(!file.exists());
}

#[test]
fn the_key_is_on_no_disk() {
    let dir = TempDir::new("count-key-disk");
    let keys = Keys::open(Some(dir.path()));
    assert!(keys.today(NOW, true, &mut OsRng).is_some());
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0, "a folder that is not under /run is a disk");
    assert_eq!(Keys::open(Some(std::path::Path::new("/run/azproxy"))).file, Some(PathBuf::from("/run/azproxy/count.key")));
    assert_eq!(Keys::open(Some(std::path::Path::new("/runner/azproxy"))).file, None);
    assert_eq!(Keys::open(None).file, None);
}

#[test]
fn a_clock_that_was_wrong_gives_a_new_line_and_not_an_old_key() {
    let keys = Keys::default();
    let far = keys.today(NOW + 3 * DAY, true, &mut OsRng).unwrap();
    let back = keys.today(NOW, true, &mut OsRng).unwrap();
    assert_ne!(back.line, far.line);
    assert_eq!(back.day, day_number(NOW));
}

#[test]
fn the_servers_of_a_network_agree_in_the_evening_on_the_next_day() {
    let (a, b, c) = (Keys::default(), Keys::default(), Keys::default());
    let all = [&a, &b, &c];
    let (first, second) = (a.today(NOW, true, &mut OsRng).unwrap(), b.today(NOW, true, &mut OsRng).unwrap());
    // C has none and waits for the others; the two others stay with theirs, or the visitors of this morning were counted twice.
    assert_eq!((c.today(NOW, false, &mut OsRng), c.told(NOW, false)), (None, None));
    c.take(b.told(NOW, false).unwrap(), NOW);
    b.take(a.told(NOW, false).unwrap(), NOW);
    assert_eq!(all.map(|keys| keys.today(NOW + 5, true, &mut OsRng).unwrap().line), [first.line, second.line, second.line]);
    assert!(all.iter().all(|keys| keys.told(NOW, true).is_none()), "nobody has the one of tomorrow in the middle of the day");
    for (after, keys) in (0u64..).zip(all) {
        keys.today(EVENING + after, true, &mut OsRng).unwrap();
    }
    assert_eq!(all.map(|keys| keys.told(EVENING, true).unwrap().made), [EVENING, EVENING + 1, EVENING + 2]);
    // Each asks each, in any order.
    for (asks, answers) in [(&c, &b), (&a, &c), (&b, &a), (&c, &a), (&a, &b), (&b, &c)] {
        asks.take(answers.told(EVENING, true).unwrap(), EVENING + 60);
    }
    assert_eq!(a.today(EVENING + 60, true, &mut OsRng).unwrap().line, first.line, "today stays as it is");
    let midnight = NOW - NOW % DAY + DAY;
    let next = all.map(|keys| keys.today(midnight, true, &mut OsRng).unwrap());
    assert!(next.iter().all(|seed| *seed == next[0] && seed.made == EVENING));
    // Another one for the day that runs changes nothing, one of a day that is over is not taken.
    a.take(seed(midnight), midnight);
    a.take(first, midnight);
    assert_eq!(a.told(midnight, false).unwrap(), next[0]);
    assert!(a.told(NOW, false).is_none() && a.told(midnight, true).is_none());
}
