//! The part of the generated C functions that is the same for every type.
//!
//! `Az{Type}_toDbgString` and `Az{Type}_hash` exist for about 3300 and 1500 types. Each one used to
//! carry its own copy of the string formatting or of the hasher, 170 to 410 bytes per type. Now the
//! generated function only hands over the value and the type's own `Debug::fmt` or `Hash::hash`.
//! The rest is here, once.
//!
//! The output of both is the same bytes as before: the same `{:#?}` text, the same SipHash 1-3
//! stream with the same keys.

use alloc::string::String;
use core::fmt::{self, Debug, Formatter};
use core::hash::{Hash, Hasher};

/// `Debug::fmt` of one type, with the value passed as a plain pointer.
pub type DebugFmt = fn(*const (), &mut Formatter<'_>) -> fmt::Result;

/// The `Debug::fmt` of `T` as a [`DebugFmt`].
///
/// No function is made for the type and no vtable: the result is the address of the `fmt` that the
/// type has anyway.
#[inline(always)]
pub fn debug_fmt_of<T: Debug>() -> DebugFmt {
    let fmt: fn(&T, &mut Formatter<'_>) -> fmt::Result = <T as Debug>::fmt;
    // SAFETY: `&T` and `*const ()` are both a thin pointer to a sized type, so the two function
    // types have the same ABI. `debug_string` calls it with a pointer to a live `T`.
    unsafe { core::mem::transmute::<fn(&T, &mut Formatter<'_>) -> fmt::Result, DebugFmt>(fmt) }
}

struct Erased {
    value: *const (),
    fmt: DebugFmt,
}

impl Debug for Erased {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        (self.fmt)(self.value, f)
    }
}

/// The pretty (`{:#?}`) rendering of the value at `value`, as the API's string.
#[inline(never)]
pub fn debug_string(value: *const (), fmt: DebugFmt) -> azul_css::corety::AzString {
    let text: String = alloc::format!("{:#?}", Erased { value, fmt });
    azul_css::corety::AzString::from(text.as_str())
}

/// The SipHash 1-3 state that `Hash::hash` of every type feeds. Its `write` is not inlined: with
/// it inlined, each type's `hash` held its own copy of the SipHash rounds.
pub struct SipState(std::collections::hash_map::DefaultHasher);

impl Hasher for SipState {
    #[inline(never)]
    fn write(&mut self, bytes: &[u8]) {
        self.0.write(bytes);
    }

    fn finish(&self) -> u64 {
        self.0.finish()
    }
}

/// `Hash::hash` of one type, with the value passed as a plain pointer.
pub type HashFn = fn(*const (), &mut SipState);

/// The `Hash::hash` of `T` as a [`HashFn`].
#[inline(always)]
pub fn hash_fn_of<T: Hash>() -> HashFn {
    let hash: fn(&T, &mut SipState) = <T as Hash>::hash::<SipState>;
    // SAFETY: as for `debug_fmt_of`: `&T` and `*const ()` have the same ABI.
    unsafe { core::mem::transmute::<fn(&T, &mut SipState), HashFn>(hash) }
}

/// The SipHash 1-3 value (no key) of the value at `value`.
///
/// `write_u32` and the other integer writes are the trait's defaults, which end in `write`, so the
/// bytes that reach SipHash are the bytes of `DefaultHasher` before.
#[inline(never)]
pub fn hash_value(value: *const (), hash: HashFn) -> u64 {
    let mut state = SipState(std::collections::hash_map::DefaultHasher::new());
    hash(value, &mut state);
    state.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, Hash, PartialEq)]
    enum Sample {
        A,
        B(u32, alloc::string::String),
        C { x: i64, y: [u8; 3], z: Option<&'static str> },
    }

    fn old_debug<T: Debug>(value: &T) -> alloc::string::String {
        alloc::format!("{:#?}", value)
    }

    fn old_hash<T: Hash>(value: &T) -> u64 {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        value.hash(&mut hasher);
        hasher.finish()
    }

    fn samples() -> alloc::vec::Vec<Sample> {
        alloc::vec![
            Sample::A,
            Sample::B(7, "seven".into()),
            Sample::B(u32::MAX, "".into()),
            Sample::C { x: -5, y: [1, 2, 3], z: Some("zed") },
            Sample::C { x: i64::MIN, y: [0, 0, 0], z: None },
        ]
    }

    #[test]
    fn the_debug_text_is_the_derived_text() {
        for sample in samples() {
            let new = debug_string(&sample as *const Sample as *const (), debug_fmt_of::<Sample>());
            assert_eq!(new.as_str(), old_debug(&sample));
        }
    }

    #[test]
    fn the_hash_is_the_derived_hash() {
        for sample in samples() {
            let new = hash_value(&sample as *const Sample as *const (), hash_fn_of::<Sample>());
            assert_eq!(new, old_hash(&sample));
        }
        let text = alloc::string::String::from("a longer string, to cross the eight byte blocks of SipHash");
        let new = hash_value(&text as *const _ as *const (), hash_fn_of::<alloc::string::String>());
        assert_eq!(new, old_hash(&text));
    }
}
