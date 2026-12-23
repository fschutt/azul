use super::*;

const T0: i64 = 1_790_000_000 - 1_790_000_000 % 86_400;
const H: i64 = 3_600;

fn at(t: i64) -> Stamp {
    Stamp::new(t)
}

/// A leader that looks every hour at one bucket, `bytes` saying what it holds in the hour; the rows it writes.
fn watch(hours: std::ops::Range<i64>, bytes: impl Fn(i64) -> u64) -> Fill {
    let mut seen = Seen::default();
    let (mut looks, mut rows) = (Vec::new(), Vec::new());
    for h in hours {
        let buckets = BTreeMap::from([("b".to_string(), bytes(h)), ("other".to_string(), 7)]);
        let l = look(&buckets, &seen, at(T0 + h * H + 120));
        if l.complete {
            looks.push(l.at);
        }
        rows.extend(
            l.rows
                .iter()
                .filter(|(b, _)| b == "b")
                .map(|(_, n)| (l.at, *n)),
        );
        seen = l.seen;
    }
    Fill::new(looks, rows)
}

#[test]
fn a_look_writes_everything_once_a_day_and_then_what_changed() {
    let one = BTreeMap::from([("a".to_string(), 5), ("b".to_string(), 0)]);
    let first = look(&one, &Seen::default(), at(T0 + 30));
    assert!(first.complete);
    assert_eq!(
        (first.at, first.rows.clone()),
        (at(T0), vec![("a".to_string(), 5)])
    );
    // an hour later the first has grown, which is no change, and the second has begun
    let two = BTreeMap::from([("a".to_string(), 9), ("b".to_string(), 3)]);
    let second = look(&two, &first.seen, at(T0 + H + 30));
    assert_eq!(
        (second.complete, second.rows.clone()),
        (false, vec![("b".to_string(), 3)])
    );
    // a bucket that is gone holds nothing
    let third = look(&BTreeMap::new(), &second.seen, at(T0 + 2 * H));
    assert_eq!(third.rows, vec![("a".to_string(), 0), ("b".to_string(), 0)]);
    // the next day names all of them again
    assert!(look(&two, &second.seen, at(T0 + 24 * H)).complete);
}

#[test]
fn the_hours_are_those_with_something_in_the_drive() {
    // uploaded in hour 5, deleted in hour 50
    let fill = watch(0..100, |h| if (5..50).contains(&h) { 1_000 } else { 0 });
    // the hour in which it was found empty counts
    assert_eq!(
        fill.hours(at(T0), at(T0 + 100 * H)),
        Hours {
            held: 46,
            unknown: 0
        }
    );
    assert_eq!(fill.first(), Some(at(T0 + 5 * H)));
    assert_eq!(fill.end(), Some(at(T0 + 50 * H)));
    assert_eq!(
        fill.days(),
        [0, 24, 48].map(|h| (at(T0 + h * H), ByteSize::new(1_000)))
    );
    // a begun hour counts as one
    assert_eq!(fill.hours(at(T0 + 10 * H + 1), at(T0 + 10 * H + 2)).held, 1);
    // nothing before it, nothing at all backwards
    assert_eq!(fill.hours(at(T0), at(T0 + 5 * H)), Hours::default());
    assert_eq!(fill.hours(at(T0 + 9 * H), at(T0 + 3 * H)), Hours::default());
}

#[test]
fn an_hour_that_nobody_looked_at_counts_as_used() {
    // no look at all: a database from before the rows
    let none = Fill::default();
    assert_eq!(
        none.hours(at(T0), at(T0 + 30 * H)),
        Hours {
            held: 0,
            unknown: 30
        }
    );
    assert_eq!(none.hours(at(T0), at(T0 + 30 * H)).used(), Secs::hours(30));
    // the leaders begin to look on the second day, at hour 30, and find nothing
    let late = watch(30..48, |_| 0);
    assert_eq!(
        late.hours(at(T0), at(T0 + 48 * H)),
        Hours {
            held: 0,
            unknown: 30
        }
    );
}

#[test]
fn a_new_leader_tells_what_the_old_one_could_not() {
    // the old leader saw it holding something and was gone at hour 10; the bucket was emptied; the new one looks at hour 12
    let looks = [at(T0), at(T0 + 12 * H)];
    let fill = Fill::new(looks, [(at(T0), 500)]);
    assert_eq!(
        fill.hours(at(T0), at(T0 + 24 * H)),
        Hours {
            held: 13,
            unknown: 0
        }
    );
    assert_eq!(fill.end(), Some(at(T0 + 12 * H)));
}
