//! Tiny sample module for AzReview screenshots.

/// Computes the rounded average of slice values.
pub fn rounded_mean(values: &[i32]) -> Option<i32> {
    if values.is_empty() {
        return None;
    }
    let sum: i64 = values.iter().map(|&v| i64::from(v)).sum();
    let count = values.len() as i64;
    let half = if sum >= 0 { count / 2 } else { -(count / 2) };
    Some(((sum + half) / count) as i32)
}

#[cfg(test)]
mod tests {
    use super::rounded_mean;

    #[test]
    fn computes_rounded_mean_of_sample_values() {
        assert_eq!(rounded_mean(&[]), None);
        assert_eq!(rounded_mean(&[2, 5, 7]), Some(5));
    }
}
