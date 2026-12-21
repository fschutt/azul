//! What is the same in two lists, and what is not (Myers 1986).

/// The most steps of a comparison; its memory grows with the square (4 MiB here). Two lists that differ
/// more share only their beginning and their end.
const STEPS: usize = 1_000;

/// The pairs of places that match, both ascending.
pub(crate) fn matches<T, U>(a: &[T], b: &[U], same: impl Fn(&T, &U) -> bool) -> Vec<(usize, usize)> {
    let pair = |i: usize, j: usize| matches!((a.get(i), b.get(j)), (Some(x), Some(y)) if same(x, y));
    let short = a.len().min(b.len());
    let head = (0..short).take_while(|i| pair(*i, *i)).count();
    let tail = (0..short - head).take_while(|i| pair(a.len() - 1 - i, b.len() - 1 - i)).count();
    let mut out: Vec<(usize, usize)> = (0..head).map(|i| (i, i)).collect();
    let (n, m) = (a.len() - head - tail, b.len() - head - tail);
    if n > 0 && m > 0 {
        out.extend(middle(n, m, |i, j| pair(head + i, head + j)).into_iter().map(|(i, j)| (head + i, head + j)));
    }
    out.extend((0..tail).rev().map(|i| (a.len() - 1 - i, b.len() - 1 - i)));
    out
}

fn middle(n: usize, m: usize, pair: impl Fn(usize, usize) -> bool) -> Vec<(usize, usize)> {
    let (ni, mi) = (n as isize, m as isize);
    let max = (n + m).min(STEPS) as isize;
    let get = |v: &[isize], k: isize| v.get((k + max + 1) as usize).copied().unwrap_or(-1);
    let mut v = vec![0isize; 2 * max as usize + 3];
    let mut trace: Vec<Vec<isize>> = Vec::new();
    let mut end = None;
    'steps: for d in 0..=max {
        trace.push(v.clone());
        let mut k = -d;
        while k <= d {
            let down = k == -d || (k != d && get(&v, k - 1) < get(&v, k + 1));
            let mut x = if down { get(&v, k + 1) } else { get(&v, k - 1) + 1 };
            while x < ni && x - k < mi && x >= 0 && x - k >= 0 && pair(x as usize, (x - k) as usize) {
                x += 1;
            }
            if let Some(slot) = v.get_mut((k + max + 1) as usize) {
                *slot = x;
            }
            if x >= ni && x - k >= mi {
                end = Some(d);
                break 'steps;
            }
            k += 2;
        }
    }
    let Some(end) = end else { return Vec::new() };
    let (mut x, mut y, mut out) = (ni, mi, Vec::new());
    for d in (0..=end).rev() {
        let Some(v) = trace.get(d as usize) else { break };
        let k = x - y;
        let down = k == -d || (k != d && get(v, k - 1) < get(v, k + 1));
        let from_k = if down { k + 1 } else { k - 1 };
        let from_x = if d == 0 { 0 } else { get(v, from_k) };
        let from_y = if d == 0 { 0 } else { from_x - from_k };
        while x > from_x && y > from_y {
            (x, y) = (x - 1, y - 1);
            out.push((x as usize, y as usize));
        }
        (x, y) = (from_x, from_y);
    }
    out.reverse();
    out
}

/// The stretches between the pairs: `(from, to)` in the one, `(from, to)` in the other.
pub(crate) fn gaps(pairs: &[(usize, usize)], n: usize, m: usize) -> Vec<((usize, usize), (usize, usize))> {
    let (mut i, mut j, mut out) = (0, 0, Vec::new());
    for (x, y) in pairs.iter().copied().chain([(n, m)]) {
        if x > i || y > j {
            out.push(((i, x), (j, y)));
        }
        (i, j) = (x + 1, y + 1);
    }
    out
}

#[cfg(test)]
#[path = "diff_test.rs"]
mod diff_test;
