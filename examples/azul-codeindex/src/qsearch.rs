//! Fuzzy matching and the text search behind workspace symbols and usages.

/// The score of `name` for `query`: 0 when it does not match. See `Symbol::score`.
pub fn fuzzy_score(name: &[u8], query: &[u8]) -> u32 {
    if query.is_empty() || name.is_empty() || query.len() > name.len() {
        return 0;
    }
    let eq = |a: u8, b: u8| a.to_ascii_lowercase() == b.to_ascii_lowercase();
    if name.len() == query.len() && name.iter().zip(query).all(|(a, b)| eq(*a, *b)) {
        return if name == query { 405 } else { 400 };
    }
    if name.iter().zip(query).all(|(a, b)| eq(*a, *b)) {
        let extra = (name.len() - query.len()).min(50) as u32;
        let case = if name.starts_with(query) { 5 } else { 0 };
        return 350 - extra + case;
    }
    // initials: the first letter, letters after `_`, and capitals
    let mut ini: Vec<u8> = Vec::new();
    for (i, b) in name.iter().enumerate() {
        if i == 0 || name[i - 1] == b'_' || (b.is_ascii_uppercase() && !name[i - 1].is_ascii_uppercase()) {
            ini.push(*b);
        }
    }
    if ini.len() >= query.len() && ini.iter().zip(query).all(|(a, b)| eq(*a, *b)) {
        return 250 - (ini.len() - query.len()).min(40) as u32;
    }
    // a substring
    if name.len() >= query.len() {
        for i in 0..=name.len() - query.len() {
            if name[i..i + query.len()].iter().zip(query).all(|(a, b)| eq(*a, *b)) {
                return 200 - (i as u32).min(40);
            }
        }
    }
    // a subsequence, with a small bonus when the matches are close
    let mut qi = 0usize;
    let mut first = usize::MAX;
    let mut last = 0usize;
    for (i, b) in name.iter().enumerate() {
        if qi < query.len() && eq(*b, query[qi]) {
            if first == usize::MAX {
                first = i;
            }
            last = i;
            qi += 1;
        }
    }
    if qi == query.len() {
        let spread = (last - first + 1 - query.len()).min(40) as u32;
        return 140 - spread;
    }
    0
}

/// True when `hay` contains `needle` (bytes). `needle` is not empty.
pub fn contains(hay: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() {
        return true;
    }
    if needle.len() > hay.len() {
        return false;
    }
    let first = needle[0];
    let last = hay.len() - needle.len();
    let mut i = 0;
    while i <= last {
        match hay[i..=last].iter().position(|b| *b == first) {
            None => return false,
            Some(p) => {
                i += p;
                if &hay[i..i + needle.len()] == needle {
                    return true;
                }
                i += 1;
            }
        }
    }
    false
}

#[cfg(test)]
#[path = "qsearch_test.rs"]
mod tests;
