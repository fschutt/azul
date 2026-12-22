//! Two versions of one record as one, against the version both were made from (the base): what the
//! merges of tasks, events and contacts are built from. Field by field: a field only one side changed
//! takes that side's value, one both changed differently is a conflict, and the caller says who wins.
//!
//! `a` is the side that wins a conflict. Everything here is pure and depends on nothing but its
//! arguments: two devices that merge the same versions come to the same record.

/// Merges one field. The value, and the one that lost when both sides changed it differently. Without
/// a base (nobody knows which side is older) a filled field wins over an empty one (`empty`).
pub fn field<T: Clone + PartialEq>(base: Option<&T>, a: &T, b: &T, empty: &T) -> (T, Option<T>) {
    if a == b {
        return (a.clone(), None);
    }
    match base {
        Some(base) if a == base => (b.clone(), None),
        Some(base) if b == base => (a.clone(), None),
        None if a == empty => (b.clone(), None),
        None if b == empty => (a.clone(), None),
        _ => (a.clone(), Some(b.clone())),
    }
}

/// Merges two lists of things with a key each (tags, steps, files, phone numbers): what either side
/// added is in, what one side removed is out unless the other side changed it. `join` makes one of a
/// thing both sides have: `(base, a, b)`. The order is the one that was changed, else `a`'s.
pub fn list<T, K, F, J>(base: Option<&[T]>, a: &[T], b: &[T], key: F, mut join: J) -> Vec<T>
where
    T: Clone + PartialEq,
    K: PartialEq,
    F: Fn(&T) -> K,
    J: FnMut(Option<&T>, &T, &T) -> T,
{
    if a == b || base == Some(b) {
        return a.to_vec();
    }
    if base == Some(a) {
        return b.to_vec();
    }
    let old = base.unwrap_or_default();
    let find = |list: &[T], k: &K| list.iter().find(|x| key(x) == *k).cloned();
    // Whether `list` has the base's things in the base's order.
    let in_old_order = |list: &[T]| {
        let kept: Vec<K> = list.iter().map(&key).filter(|k| old.iter().any(|x| key(x) == *k)).collect();
        let was: Vec<K> = old.iter().map(&key).filter(|k| list.iter().any(|x| key(x) == *k)).collect();
        kept == was
    };
    let (first, second) = if base.is_some() && in_old_order(a) && !in_old_order(b) {
        (b, a)
    } else {
        (a, b)
    };
    let mut keys: Vec<K> = Vec::new();
    for k in first.iter().map(&key) {
        if !keys.contains(&k) {
            keys.push(k);
        }
    }
    // What `first` does not have: a new thing goes to the end, one it removed (and `second` changed)
    // back to its place, after the thing it stands behind there.
    let mut behind: Option<K> = None;
    for x in second {
        let k = key(x);
        if !keys.contains(&k) {
            if old.iter().any(|x| key(x) == k) {
                let at = behind.as_ref().and_then(|b| keys.iter().position(|k| k == b)).map_or(0, |i| i + 1);
                keys.insert(at, k);
            } else {
                keys.push(k);
            }
        }
        behind = Some(key(x));
    }
    let mut out = Vec::new();
    for k in &keys {
        let was = find(old, k);
        match (find(a, k), find(b, k)) {
            (Some(x), Some(y)) => out.push(join(was.as_ref(), &x, &y)),
            // On one side only: added there, or removed on the other - then a change of it stays.
            (Some(x), None) | (None, Some(x)) if was.as_ref() != Some(&x) => out.push(x),
            _ => {}
        }
    }
    // A side that has two things of one key (a file another program wrote) keeps the second one too.
    for side in [first, second] {
        for (n, x) in side.iter().enumerate() {
            if side[..n].iter().any(|y| key(y) == key(x)) && !out.contains(x) {
                out.push(x.clone());
            }
        }
    }
    out
}

/// [`list`] of things that are their own key (attendees, days, groups).
pub fn set<T: Clone + PartialEq>(base: Option<&[T]>, a: &[T], b: &[T]) -> Vec<T> {
    list(base, a, b, Clone::clone, |_, x, _| x.clone())
}

#[cfg(test)]
#[path = "merge_test.rs"]
mod merge_test;
