use super::*;

const NOW: u64 = 1_000_000;

fn servers(list: &[(&str, Option<u64>)]) -> BTreeMap<String, Option<u64>> {
    list.iter().map(|(name, last)| ((*name).to_string(), *last)).collect()
}

/// Looks once a second until `to`, with the signs of life of that moment.
fn until(silence: &mut Silence, from: u64, to: u64, signs: impl Fn(u64) -> BTreeMap<String, Option<u64>>) -> Vec<(u64, What)> {
    (from..=to).step_by(1_000).flat_map(|now| silence.look(&signs(now), now).into_iter().map(|what| (now - NOW, what)).collect::<Vec<_>>()).collect()
}

#[test]
fn one_that_stops_is_told_once_after_the_time_and_so_is_its_return() {
    let mut silence = Silence::new(NOW);
    let news = until(&mut silence, NOW, NOW + 60_000, |now| servers(&[("a", Some(NOW)), ("b", Some(now))]));
    assert_eq!(news, vec![(SILENT_MS, What::Silent { server: "a".into(), since_ms: NOW })]);
    let news = until(&mut silence, NOW + 61_000, NOW + 65_000, |now| servers(&[("a", Some(now)), ("b", Some(now))]));
    assert_eq!(news, vec![(61_000, What::HeardAgain { server: "a".into() })]);
}

#[test]
fn all_of_several_at_once_is_one_word_about_this_server() {
    let mut silence = Silence::new(NOW);
    let news = until(&mut silence, NOW, NOW + 60_000, |_| servers(&[("a", Some(NOW)), ("b", Some(NOW))]));
    assert_eq!(news, vec![(SILENT_MS, What::HearsNobody { since_ms: NOW })]);
    // only one of them comes back
    let news = until(&mut silence, NOW + 61_000, NOW + 100_000, |now| servers(&[("a", Some(NOW)), ("b", Some(now))]));
    assert!(matches!(news[..], [(_, What::Silent { .. })]), "{news:?}");
}

#[test]
fn the_only_other_server_is_told_as_silent() {
    let mut silence = Silence::new(NOW);
    let news = until(&mut silence, NOW, NOW + 30_000, |_| servers(&[("a", Some(NOW))]));
    assert!(matches!(news[..], [(_, What::Silent { .. })]), "{news:?}");
}

#[test]
fn one_that_never_had_a_watch_is_no_alarm() {
    let mut silence = Silence::new(NOW);
    assert_eq!(until(&mut silence, NOW, NOW + 60_000, |_| servers(&[("a", None)])), vec![]);
}

#[test]
fn a_computer_that_slept_gives_the_others_time() {
    let mut silence = Silence::new(NOW);
    let signs = servers(&[("a", Some(NOW)), ("b", Some(NOW))]);
    assert_eq!(silence.look(&signs, NOW), vec![]);
    assert_eq!(silence.look(&signs, NOW + 3_600_000), vec![]);
}
