use super::*;
use crate::{item::Kind, share::Left};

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
    told.judge(is, wanted, now, &|_, _| false, &mut |_, _| Cause::NotSaid)
}

fn port(number: usize) -> Item {
    Item::new(Kind::Port, format!("tcp 0.0.0.0:{number}"))
}

/// So many open ports of the account 1001 from `first` on.
fn ports(first: usize, count: usize) -> Items {
    Items((first..first + count).map(|number| (port(number), Mark::Open { by: 1_001 })).collect())
}

fn sum(count: u64) -> What {
    What::NotAll { left: LeftOut { list: List::Changes { weight: Weight::Critical }, whose: Whose::Account { number: 1_001 }, count } }
}

#[test]
fn an_account_with_too_many_changes_gets_one_sum_and_root_is_told_alone() {
    let (mut told, nothing) = (Told::default(), Items::default());
    let most = ONE_BY_ONE.of(Whose::of(1_001));
    let mut open = ports(10_000, most + 1);
    let news = judge(&mut told, &open, &nothing, NOW);
    assert_eq!((news.len(), &news[most].what), (most + 1, &sum(1)));
    // 5 more ports are counted until the quiet time is over, and a port of root is told at once
    open.0.extend(ports(20_000, 5).0);
    open.put(port(4_444), Mark::Open { by: 0 });
    let news = judge(&mut told, &open, &nothing, NOW + 500);
    assert!(matches!(&news[..], [News { what: What::Added { item, .. }, .. }] if *item == port(4_444)), "{news:?}");
    assert!(told.waits());
    assert_eq!(judge(&mut told, &open, &nothing, NOW + QUIET_MS), vec![News { what: sum(5), times: 1 }]);
    assert_eq!(judge(&mut told, &open, &nothing, NOW + 3 * QUIET_MS), vec![]);
    assert!(!told.waits());
}

/// A job of the account opens 200 ports on purpose, and then somebody else with the same account opens one.
#[test]
fn the_ports_of_a_job_are_one_line_and_a_port_that_nobody_explains_is_told_at_once_by_name() {
    let (mut told, nothing) = (Told::default(), Items::default());
    let look = |told: &mut Told, open: &Items, now: u64| {
        told.judge(open, &nothing, now, &|_, _| false, &mut |item, _| if *item == port(4_444) { Cause::NotSaid } else { Cause::Job { name: "12".into() } })
    };
    let of_job = |times: u32| News { what: What::PortsOfJob { name: "12".into() }, times };
    let mut open = ports(10_000, 1);
    assert_eq!(look(&mut told, &open, NOW), vec![of_job(1)]);
    open.0.extend(ports(10_000, 200).0);
    assert_eq!(look(&mut told, &open, NOW + 500), vec![]);
    open.put(port(4_444), Mark::Open { by: 1_001 });
    let news = look(&mut told, &open, NOW + 1_000);
    assert!(matches!(&news[..], [News { what: What::Added { item, cause: Cause::NotSaid, .. }, .. }] if *item == port(4_444)), "{news:?}");
    assert_eq!(look(&mut told, &open, NOW + QUIET_MS), vec![of_job(199)]);
    // what was told of a job is known after a new start, and its end is not told
    let mut read: Told = serde_json::from_str(&serde_json::to_string(&told).unwrap()).unwrap();
    assert_eq!(look(&mut read, &open, NOW + 3 * QUIET_MS), vec![]);
    let mut only = Items::default();
    only.put(port(4_444), Mark::Open { by: 1_001 });
    assert_eq!(look(&mut read, &only, NOW + 4 * QUIET_MS), vec![]);
    assert!(!read.waits());
}

#[test]
fn a_job_names_its_ports_and_too_many_jobs_are_one_line() {
    let (mut told, nothing) = (Told::default(), Items::default());
    let named = |told: &mut Told, open: &Items, now: u64| {
        // each port is one of a job with the number of the port as its name, and those up to 200 are of job 12
        let name = |item: &Item| item.name.rsplit(':').next().unwrap().to_string();
        let of = |item: &Item| Cause::Job { name: if name(item).len() < 4 { "12".to_string() } else { name(item) } };
        told.judge(open, &nothing, now, &|_, _| false, &mut |item, _| of(item))
    };
    let here = |number: usize| (Item::new(Kind::Port, format!("tcp 127.0.0.1:{number}")), Mark::Open { by: 1_001 });
    let mut open = Items((100..150).map(here).collect());
    open.0.extend(ports(180, 2).0);
    assert_eq!(named(&mut told, &open, NOW), [News { what: What::PortsOfJob { name: "12".into() }, times: 52 }]);
    let names: Vec<&str> = told.ports_of_job("12").iter().map(|item| item.name.as_str()).collect();
    assert_eq!((names.len(), &names[..3]), (PORTS_OF_JOB, &["tcp 0.0.0.0:180", "tcp 0.0.0.0:181", "tcp 127.0.0.1:100"][..]));
    // a new name for each of 100 ports
    open.0.extend(ports(1_000, 100).0);
    let news = named(&mut told, &open, NOW + 500);
    assert_eq!(news.len(), NAMES, "19 of them, and one for the others: {news:?}");
    assert_eq!(news[0], News { what: What::PortsOfJob { name: String::new() }, times: 100 - (NAMES as u32 - 1) });
    assert_eq!(told.ports_of_job("").len(), PORTS_OF_JOB);
}

#[test]
fn ports_of_a_job_that_wait_for_the_next_line_are_told_after_a_new_start() {
    let (mut told, nothing) = (Told::default(), Items::default());
    let look = |told: &mut Told, open: &Items, now: u64| told.judge(open, &nothing, now, &|_, _| false, &mut |_, _| Cause::Job { name: "12".into() });
    look(&mut told, &ports(10_000, 1), NOW);
    assert_eq!(look(&mut told, &ports(10_000, 4), NOW + 500), []);
    let mut read: Told = serde_json::from_str(&serde_json::to_string(&told).unwrap()).unwrap();
    // the first one too: whether it was told is known for the job as a whole
    assert_eq!(look(&mut read, &ports(10_000, 4), NOW + 1_000), [News { what: What::PortsOfJob { name: "12".into() }, times: 4 }]);
}

/// The same with ports that only this server reaches: nobody explains them, and they are notes.
#[test]
fn notes_of_an_account_take_no_place_from_what_weighs_more_and_no_sum_waits_behind_theirs() {
    let (mut told, nothing) = (Told::default(), Items::default());
    let of = Whose::of(1_001);
    let most = ONE_BY_ONE.of(of);
    let here = |count: usize| Items((0..count).map(|number| (Item::new(Kind::Port, format!("tcp 127.0.0.1:{}", 1_024 + number)), Mark::Open { by: 1_001 })).collect());
    let mut open = here(most + 3);
    let news = judge(&mut told, &open, &nothing, NOW);
    assert_eq!((news.len(), &news[most]), (most + 1, &not_all(List::Changes { weight: Weight::Note }, of, 3)));
    // one that everybody reaches has a place
    open.0.extend(ports(4_444, 1).0);
    assert!(matches!(&judge(&mut told, &open, &nothing, NOW + 500)[..], [News { what: What::Added { item, .. }, .. }] if *item == port(4_444)));
    // and when those have no place left either, their sum comes at once
    open.0.extend(ports(10_000, most).0);
    let news = judge(&mut told, &open, &nothing, NOW + 1_000);
    assert_eq!((news.len(), &news[most - 1]), (most, &News { what: sum(1), times: 1 }));
}

#[test]
fn an_account_that_opens_other_ports_with_each_look_gets_one_sum_in_a_minute() {
    let (mut told, nothing) = (Told::default(), Items::default());
    // this is 50 seconds
    let news: usize = (0..100).map(|look| judge(&mut told, &ports(10_000 + look * 200, 200), &nothing, NOW + 500 * look as u64).len()).sum();
    // the first look: 64 alone and a sum. Within the minute the 64 closed ones wait, and so does the next sum
    assert_eq!(news, 65);
    assert!(told.entries.len() <= 64 + 200, "{}", told.entries.len());
}

#[test]
fn what_found_no_place_is_not_gone_and_not_as_signed_again() {
    let left = Left::from([(Whose::Account { number: 1_001 }, 1)]);
    let of_account = |item: &Item, mark: &Mark| crate::share::is_left_out(&left, item.whose(mark));
    let (mut told, nothing) = (Told::default(), Items::default());
    let mut look = |is: &Items, wanted: &Items, may_be_there: &dyn Fn(&Item, &Mark) -> bool, now| told.judge(is, wanted, now, may_be_there, &mut |_, _| Cause::NotSaid);
    // one port that is wanted, and one that is not and was told
    let wanted = ports(9_998, 1);
    assert_eq!(look(&ports(9_998, 2), &wanted, &of_account, NOW).len(), 1);
    assert_eq!(look(&nothing, &wanted, &of_account, NOW + QUIET_MS), vec![]);
    // the list is whole again: now both are gone
    let news = look(&nothing, &wanted, &|_, _| false, NOW + 2 * QUIET_MS);
    assert!(matches!(&news[..], [News { what: What::Removed { .. }, .. }, News { what: What::Back { .. }, .. }]), "{news:?}");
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
    assert_eq!(told.judge(&with("b"), &with("a"), NOW, &|_, _| false, &mut light).len(), 1);
    assert_eq!(judge(&mut told, &with("c"), &with("a"), NOW + 500).len(), 1);
}

#[test]
fn where_it_comes_from_is_asked_once_for_a_change_that_waits() {
    let (mut told, mut asked) = (Told::default(), 0);
    for step in 0..20 {
        let is = if step == 0 { "b" } else { "c" };
        told.judge(&with(is), &with("a"), NOW + step * 500, &|_, _| false, &mut |_, _| {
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
    assert!(quiet.tell(Group::Touched, "x".into(), What::Ends, NOW).is_some());
    for step in 1..=5 {
        assert_eq!(quiet.tell(Group::Touched, "x".into(), What::Ends, NOW + step), None);
    }
    assert_eq!(quiet.over(NOW + 10), vec![]);
    assert_eq!(quiet.over(NOW + QUIET_MS), vec![News { what: What::Ends, times: 5 }]);
    assert_eq!(quiet.over(NOW + 2 * QUIET_MS), vec![]);
}

#[test]
fn a_program_with_another_name_each_time_is_told_by_name_a_few_times_and_then_as_one_sum() {
    let of = Group::Child { service: "azrun".into() };
    let child = |number: usize| What::Child { service: "azrun".into(), program: format!("n{number}"), process: 7 };
    let sum = |count: u64| vec![not_all(List::Names { of: of.clone(), weight: Weight::Critical }, Whose::NotKnown, count)];
    let mut quiet = Quiet::default();
    let told = (0..NAMES + 3).filter(|number| quiet.tell(of.clone(), format!("n{number}"), child(*number), NOW).is_some()).count();
    assert_eq!(told, NAMES);
    // the first name again is no new one
    assert_eq!(quiet.tell(of.clone(), "n0".into(), child(0), NOW + 1), None);
    assert_eq!(quiet.over(NOW + 1), sum(3));
    // another service, and the sign-ins, have places of their own
    assert!(quiet.tell(Group::Child { service: "azci".into() }, "sh".into(), child(0), NOW + 2).is_some());
    assert!(quiet.tell(Group::SignIn { has_shell: false }, "web".into(), What::SignIn { user: "web".into(), has_shell: false, from: crate::alert::Origin::NotKnown }, NOW + 2).is_some());
    for number in 100..200 {
        assert_eq!(quiet.tell(of.clone(), format!("n{number}"), child(number), NOW + 3), None);
    }
    assert_eq!(quiet.over(NOW + 4), vec![]);
    let news = quiet.over(NOW + 1 + QUIET_MS);
    assert_eq!((news.len(), &news[1..]), (2, &sum(100)[..]), "the first name was there twice");
    assert!(quiet.tell(of.clone(), "late".into(), child(1), NOW + 2 + QUIET_MS).is_some(), "the minute of the first names is over");
}
