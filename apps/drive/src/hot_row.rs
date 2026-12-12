//! The hot row of a list the arrows walk (the git switcher's branches): one step up or down that holds at the ends.

/// The hot row after an arrow (`delta` -1 or 1) among `count` rows: it holds at the ends.
#[must_use]
pub fn step(hot: usize, delta: isize, count: usize) -> usize {
    if count == 0 {
        return 0;
    }
    let last = count as isize - 1;
    (hot.min(count) as isize + delta).clamp(0, last) as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hot_row_moves_with_the_arrows_and_holds_at_the_ends() {
        assert_eq!(step(0, 1, 3), 1);
        assert_eq!(step(2, 1, 3), 2);
        assert_eq!(step(0, -1, 3), 0);
        assert_eq!(step(5, -1, 3), 2, "a hot row past the end comes back");
        assert_eq!(step(0, 1, 0), 0);
    }
}
