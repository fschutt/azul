//! One typing error between two names, and which kind it is: a kind a person overlooks, or another word.

/// How two names differ by one step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Slip {
    /// Two letters beside each other changed places.
    Swapped,
    /// A letter twice, or a double letter once.
    Doubled,
    /// A letter is missing.
    Missing,
    /// Another letter that looks nearly the same: an i for an l.
    Alike,
    /// Another letter that lies beside the right one on the keyboard.
    Near,
    /// A letter that is neither.
    Far,
    /// The first letter: hank and tank are two words, nobody confuses them.
    First,
    /// The first letter, and it looks the same: lnstagram with a small l for a capital I.
    FirstAlike,
    /// Only a `-` more or less.
    Dash,
}

static ROWS_QWERTZ: [&str; 4] = ["1234567890", "qwertzuiop", "asdfghjkl", "yxcvbnm"];
static ROWS_QWERTY: [&str; 4] = ["1234567890", "qwertyuiop", "asdfghjkl", "zxcvbnm"];
fn beside(rows: &[&str; 4], a: char, b: char) -> bool {
    let place = |c: char| {
        rows.iter().enumerate().find_map(|(row, keys)| {
            keys.chars()
                .position(|k| k == c)
                .map(|column| (row, column))
        })
    };
    match (place(a), place(b)) {
        // the row below is moved by half a key: a key touches the same column and the one before it
        (Some((r1, c1)), Some((r2, c2))) => match r1.abs_diff(r2) {
            0 => c1.abs_diff(c2) == 1,
            1 => {
                let (above, below) = if r1 < r2 { (c1, c2) } else { (c2, c1) };
                above == below || above == below + 1
            }
            _ => false,
        },
        _ => false,
    }
}

fn is_alike(a: char, b: char) -> bool {
    matches!(
        (a, b),
        ('i', 'l' | 'j') | ('l' | 'j', 'i') | ('g', 'q') | ('q', 'g') | ('u', 'v') | ('v', 'u')
    )
}

fn is_near(a: char, b: char) -> bool {
    beside(&ROWS_QWERTZ, a, b) || beside(&ROWS_QWERTY, a, b)
}

/// The one step from `known` to `typed`, `None` when they are equal or more than one step apart.
pub(crate) fn slip(typed: &str, known: &str) -> Option<Slip> {
    let (t, k): (Vec<char>, Vec<char>) = (typed.chars().collect(), known.chars().collect());
    if t.len().abs_diff(k.len()) > 1 || t == k {
        return None;
    }
    let front = t.iter().zip(&k).take_while(|(a, b)| a == b).count();
    let back = |t: &[char], k: &[char]| {
        t.iter()
            .rev()
            .zip(k.iter().rev())
            .take_while(|(a, b)| a == b)
            .count()
    };
    if t.len() == k.len() {
        let same_after = |skip: usize| t[front + skip..] == k[front + skip..];
        let swapped = front + 1 < t.len() && t[front] == k[front + 1] && t[front + 1] == k[front];
        if swapped && same_after(2) {
            // elster and lester are two words
            return Some(if front == 0 {
                Slip::First
            } else {
                Slip::Swapped
            });
        }
        return same_after(1).then(|| match (front, is_near(t[front], k[front])) {
            (0, _) if matches!((t[0], k[0]), ('l', 'i') | ('i', 'l')) => Slip::FirstAlike,
            (0, _) => Slip::First,
            _ if is_alike(t[front], k[front]) => Slip::Alike,
            (_, true) => Slip::Near,
            (_, false) => Slip::Far,
        });
    }
    let (long, short) = if t.len() > k.len() {
        (&t, &k)
    } else {
        (&k, &t)
    };
    if front + back(&long[front..], &short[front..]) < short.len() {
        return None;
    }
    let extra = long[front];
    if extra == '-' {
        return Some(Slip::Dash);
    }
    if (front > 0 && long[front - 1] == extra) || long.get(front + 1) == Some(&extra) {
        return Some(Slip::Doubled);
    }
    if front == 0 {
        return Some(Slip::First);
    }
    if t.len() < k.len() {
        return Some(Slip::Missing);
    }
    // one more letter: a finger that touched the key beside the right one
    let touched = is_near(long[front - 1], extra)
        || long
            .get(front + 1)
            .is_some_and(|next| is_near(*next, extra));
    Some(if touched { Slip::Near } else { Slip::Far })
}

#[cfg(test)]
#[path = "typing_test.rs"]
mod typing_test;
