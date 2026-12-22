use azul_crypto::rng::OsRng;
use azul_storage::testing::TempDir;

use super::*;

/// 2026-12-22 13:05 UTC
const NOW: u64 = 1_797_944_700;
const DAY: u64 = 86_400;

fn seed(now: u64) -> Seed {
    Seed::fresh(now, &mut OsRng).unwrap()
}

#[test]
fn every_server_goes_on_to_the_same_key_and_nobody_goes_back() {
    let first = seed(NOW);
    let today = day_number(NOW);
    let by_steps = (1..=5).fold(first.clone(), |seed, step| seed.on(today + step).unwrap());
    let at_once = first.clone().on(today + 5).unwrap();
    assert_eq!(by_steps, at_once);
    let (a, b) = (by_steps.site_key("a.example").unwrap(), at_once.site_key("a.example").unwrap());
    assert_eq!((a.key.as_slice(), a.mark), (b.key.as_slice(), b.mark));
    assert_eq!(at_once.clone().on(today + 4), None, "yesterday is gone");
    assert_eq!(first.clone().on(today + MOST_STEPS + 1), None);
    // No day and no site shares a key or a mark with another one.
    let other_site = at_once.site_key("b.example").unwrap();
    let before = first.site_key("a.example").unwrap();
    for other in [&other_site, &before] {
        assert_ne!(a.key.as_slice(), other.key.as_slice());
        assert_ne!(a.mark, other.mark);
    }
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
    assert_eq!((next.line, next.day), (one.line, one.day + 1));
    let text = std::fs::read_to_string(&file).unwrap();
    let state = |text: &str| text.lines().last().unwrap().to_string();
    assert_ne!(state(&text), state(&old));
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1, "no copy lies beside it");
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
fn the_servers_of_a_network_agree_on_the_earlier_seed_from_the_next_day_on() {
    let (a, b, c) = (Keys::default(), Keys::default(), Keys::default());
    let older = a.today(NOW - 100, true, &mut OsRng).unwrap();
    let mine = b.today(NOW, true, &mut OsRng).unwrap();
    // C has none and waits for the others.
    assert_eq!(c.today(NOW, false, &mut OsRng), None);
    assert_eq!(c.told(NOW), None);
    b.take(a.told(NOW).unwrap(), NOW);
    a.take(b.told(NOW).unwrap(), NOW);
    c.take(b.told(NOW).unwrap(), NOW);
    assert_eq!(b.today(NOW + 5, true, &mut OsRng).unwrap().line, mine.line, "the visitors of this morning are not counted twice");
    assert_eq!(b.told(NOW).unwrap().line, older.line, "but the others hear of the one that stays");
    assert_eq!(c.today(NOW, false, &mut OsRng).unwrap().line, older.line);
    let tomorrow: Vec<Seed> = [&a, &b, &c].map(|keys| keys.today(NOW + DAY, true, &mut OsRng).unwrap()).to_vec();
    assert!(tomorrow.iter().all(|seed| *seed == tomorrow[0] && seed.line == older.line));
    // A later one changes nothing, however often it comes.
    a.take(seed(NOW + DAY), NOW + DAY);
    assert_eq!(a.told(NOW + DAY).unwrap(), tomorrow[0]);
    assert_eq!(a.told(NOW), None, "a server whose clock is behind gets nothing of a day that is not here yet");
}
