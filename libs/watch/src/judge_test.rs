use super::*;
use crate::item::Kind;

const NOW: u64 = 1_000_000;

fn item() -> Item {
    Item::new(Kind::Service, "/a")
}

fn with(digest: &str) -> Items {
    let mut out = Items::default();
    out.put(item(), Mark::Line { digest: digest.to_string() });
    out
}

fn judge(told: &mut Told, is: &Items, wanted: &Items, now: u64) -> Vec<News> {
    told.judge(is, wanted, now, &mut |_, _| Cause::NotSaid)
}

#[test]
fn a_change_is_told_once_and_its_end_too() {
    let mut told = Told::default();
    let news = judge(&mut told, &with("b"), &with("a"), NOW);
    assert!(matches!(news[..], [News { what: What::Changed { .. }, times: 1 }]), "{news:?}");
    assert_eq!(judge(&mut told, &with("b"), &with("a"), NOW + 500), vec![]);
    let later = NOW + QUIET_MS;
    assert!(matches!(judge(&mut told, &with("a"), &with("a"), later)[..], [News { what: What::Back { .. }, .. }]));
    assert_eq!(judge(&mut told, &with("a"), &with("a"), later + QUIET_MS), vec![]);
}

#[test]
fn a_change_that_goes_to_and_fro_is_told_once_a_minute_with_its_count() {
    let mut told = Told::default();
    assert_eq!(judge(&mut told, &with("b"), &with("a"), NOW).len(), 1);
    for step in 1..=10 {
        let is = if step % 2 == 0 { "b" } else { "a" };
        assert_eq!(judge(&mut told, &with(is), &with("a"), NOW + step * 500), vec![], "{step}");
    }
    assert_eq!(judge(&mut told, &with("c"), &with("a"), NOW + 6_000), vec![]);
    assert!(told.waits());
    let news = judge(&mut told, &with("c"), &with("a"), NOW + QUIET_MS);
    assert!(matches!(news[..], [News { what: What::Changed { .. }, times }] if times > 5), "{news:?}");
    assert!(!told.waits());
}

#[test]
fn what_weighs_more_never_waits() {
    let mut told = Told::default();
    let mut light = |_: &Item, _: Option<&Mark>| Cause::Package { name: "x".into() };
    assert_eq!(told.judge(&with("b"), &with("a"), NOW, &mut light).len(), 1);
    assert_eq!(judge(&mut told, &with("c"), &with("a"), NOW + 500).len(), 1);
}

#[test]
fn where_it_comes_from_is_asked_once_for_a_change_that_waits() {
    let (mut told, mut asked) = (Told::default(), 0);
    for step in 0..20 {
        let is = if step == 0 { "b" } else { "c" };
        told.judge(&with(is), &with("a"), NOW + step * 500, &mut |_, _| {
            asked += 1;
            Cause::NotSaid
        });
    }
    assert_eq!(asked, 2);
}

#[test]
fn what_was_told_is_known_after_a_new_start() {
    let mut told = Told::default();
    judge(&mut told, &with("b"), &with("a"), NOW);
    let mut read: Told = serde_json::from_str(&serde_json::to_string(&told).unwrap()).unwrap();
    assert_eq!(judge(&mut read, &with("b"), &with("a"), NOW + 1), vec![]);
}

#[test]
fn a_settled_item_rings_again_at_the_next_change() {
    let mut told = Told::default();
    judge(&mut told, &with("b"), &with("a"), NOW);
    told.settle(&item());
    assert_eq!(judge(&mut told, &with("b"), &with("b"), NOW + 1), vec![]);
    assert_eq!(judge(&mut told, &with("c"), &with("b"), NOW + 2).len(), 1);
}

#[test]
fn a_program_started_again_and_again_is_counted() {
    let mut quiet = Quiet::default();
    assert!(quiet.tell("x".into(), What::Ends, NOW).is_some());
    for step in 1..=5 {
        assert_eq!(quiet.tell("x".into(), What::Ends, NOW + step), None);
    }
    assert_eq!(quiet.over(NOW + 10), vec![]);
    assert_eq!(quiet.over(NOW + QUIET_MS), vec![News { what: What::Ends, times: 5 }]);
    assert_eq!(quiet.over(NOW + 2 * QUIET_MS), vec![]);
}
