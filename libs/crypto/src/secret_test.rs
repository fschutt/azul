//! Secrets: redacted, comparable in constant time, explicit copies only.

use super::*;

#[test]
fn debug_shows_nothing() {
    let secret = Secret::<32>::new([7; 32]);
    let shown = format!("{secret:?}");
    assert_eq!(shown, "Secret<32>(..)");
    assert!(!shown.contains('7'));
}

#[test]
fn from_slice_wants_the_exact_length() {
    assert!(Secret::<4>::from_slice(&[1, 2, 3, 4]).is_some());
    assert!(Secret::<4>::from_slice(&[1, 2, 3]).is_none());
    assert!(Secret::<4>::from_slice(&[1, 2, 3, 4, 5]).is_none());
}

#[test]
fn equality_and_duplicate() {
    let a = Secret::<4>::new([1, 2, 3, 4]);
    let b = a.duplicate();
    assert_eq!(a, b);
    assert_ne!(a, Secret::<4>::new([1, 2, 3, 5]));
    assert_eq!(a.expose(), &[1, 2, 3, 4]);
}
