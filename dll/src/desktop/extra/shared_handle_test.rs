//! A copy of a handle works on after the first one is dropped, and the engine ends once.

use super::{another, owned, release};
use crate::desktop::extra::audio::echo::EchoCanceller;

#[test]
fn the_engine_ends_with_the_last_handle() {
    let first = owned(String::from("engine"));
    // SAFETY: `first` is a handle of a `String` that was not released.
    let second = unsafe { another::<String>(first) };
    // SAFETY: each of the two handles is released once.
    unsafe {
        assert_eq!(
            release::<String>(first),
            None,
            "the second handle still has it"
        );
        assert_eq!(release::<String>(second).as_deref(), Some("engine"));
        assert!(another::<String>(core::ptr::null_mut()).is_null());
        assert_eq!(release::<String>(core::ptr::null_mut()), None);
    }
}

#[test]
fn a_copied_handle_outlives_the_first() {
    let first = EchoCanceller::create(48_000, 100);
    let copy = first.clone();
    drop(first);
    // before: a read of freed memory
    assert!(copy.is_open());
    assert_eq!(copy.erle_db(), 0.0);
    let mut closed = copy.clone();
    closed.close();
    assert!(!closed.is_open());
    assert!(!closed.clone().is_open());
    assert!(
        copy.is_open(),
        "one handle is closed, not the engine of the other"
    );
}
