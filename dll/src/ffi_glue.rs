//! The part of the generated C functions that is the same for every type.
//!
//! `Az{Type}_toDbgString` and `Az{Type}_hash` exist for about 3300 and 1500 types. Each one used to
//! carry its own copy of the string formatting or of the hasher, 170 to 410 bytes per type. Now the
//! generated function only hands over the value with its `Debug` or `Hash` code. The rest is here,
//! once.
//!
//! The output of both is the same bytes as before: the same `{:#?}` text, the same SipHash 1-3
//! stream with the same keys.

use alloc::string::String;
use core::fmt::Debug;
use core::hash::{Hash, Hasher};

/// The pretty (`{:#?}`) rendering of a value, as the API's string.
///
/// The value arrives as a trait object, so the generated caller needs only the value's vtable: no
/// per-type function. A function made for each type would carry a second copy of the type's `fmt`.
#[inline(never)]
pub fn debug_string(value: &dyn Debug) -> azul_css::corety::AzString {
    let text: String = alloc::format!("{:#?}", value);
    azul_css::corety::AzString::from(text.as_str())
}

/// `Hash::hash` of one type, with the value passed as a plain pointer.
pub type HashFn = fn(*const (), &mut dyn Hasher);

/// The `Hash::hash` of `T` as a [`HashFn`].
#[inline(always)]
pub fn hash_fn_of<T: Hash>() -> HashFn {
    fn call<T: Hash>(value: *const (), hasher: &mut dyn Hasher) {
        // SAFETY: the generated caller passes a pointer to a live `T`.
        <T as Hash>::hash(unsafe { &*(value as *const T) }, &mut Forward(hasher));
    }
    call::<T>
}

/// Hands every write on to the hasher behind it. `write_u32` and the other integer writes are the
/// trait's defaults, which end in `write`: the bytes the inner hasher sees are the same as before.
struct Forward<'a>(&'a mut dyn Hasher);

impl Hasher for Forward<'_> {
    fn write(&mut self, bytes: &[u8]) {
        self.0.write(bytes);
    }

    fn finish(&self) -> u64 {
        self.0.finish()
    }
}

/// The SipHash 1-3 value (no key) of the value at `value`.
#[inline(never)]
pub fn hash_value(value: *const (), hash: HashFn) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    hash(value, &mut hasher);
    hasher.finish()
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
            let new = debug_string(&sample);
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
