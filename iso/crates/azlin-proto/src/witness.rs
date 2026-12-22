//! Question 1 of the ten (ARCH29 9.4) as a compile error (ARCH31-6): a witness is a value only
//! its owner can make, and a derive or an impl that lets anybody else make one - or copy one - is
//! the second door the reviews kept finding (KEYS5-7 a witness that derives `Clone`; SYNC7-6, NODE6-6,
//! DRIVEE-4/-5 a constructor over a `&str` or a `bool`).
//!
//! [`witness!`] states, beside a type, that it has none of the three: no `Clone`, no `Default` and no
//! `From<&str>`. A type that does not satisfy it does not compile (`E0283`: the line the macro
//! expands to cannot pick which of two impls of a private trait it means), so the next author who
//! adds `#[derive(Clone)]` to a licence breaks the build of the crate, not a review's question.
//! What the macro does not see - a private constructor, a `pub(crate)` door, a `From<String>` -
//! stays questions 1 to 5 of the review; it takes one of the ten, not all of them.
//!
//! The registry below is the one list of the witness types of this crate: one line per type. A new
//! witness is a new line here in the commit that adds it; a witness that `rg` finds and this list
//! lacks is a finding. The candidates were found with
//! `rg -n 'pub struct \w+(<[^>]*>)?\((\(\)|\w+)\);|^pub struct Verified' iso/crates/azlin-proto/src`
//! and the types that document "only X makes one" or carry a `compile_fail` doctest of their
//! constructor (`rg -n 'compile_fail' iso/crates/azlin-proto/src`).
//!
//! # The three arms
//!
//! Each forbidden form fails, and each is paired with a control that imports the same names and
//! compiles: stable rustdoc takes any compile error as a pass of a `compile_fail` block (the code
//! after `compile_fail,` is not checked), so a block that failed for a renamed import would pass for
//! the wrong reason. The codes were seen on rustc 1.99.1 with the files of ARCH31-B's
//! `witness_codes/` (std only, `--emit=metadata`): all three arms are `E0283`.
//!
//! A witness that derives `Clone` (the arm the review ran):
//!
//! ```compile_fail,E0283
//! #[derive(Clone)]
//! pub struct Licence(());
//! azlin_proto::witness!(Licence);
//! ```
//!
//! A witness that derives `Default` (the arm the review did not run):
//!
//! ```compile_fail,E0283
//! #[derive(Default)]
//! pub struct Licence(());
//! azlin_proto::witness!(Licence);
//! ```
//!
//! A witness that is made from a `&str` (the arm the review did not run):
//!
//! ```compile_fail,E0283
//! pub struct Licence(String);
//! impl From<&str> for Licence {
//!     fn from(word: &str) -> Licence {
//!         Licence(word.to_string())
//!     }
//! }
//! azlin_proto::witness!(Licence);
//! ```
//!
//! The control: the same type with none of the three compiles, and so does a generic one (the macro
//! looks at the type it is given, `Guarded<u8>` here, not at the parameter's bounds):
//!
//! ```
//! pub struct Licence(());
//! azlin_proto::witness!(Licence);
//! pub struct Guarded<T>(T);
//! azlin_proto::witness!(Guarded<u8>);
//! // a `From<String>` is another question (the owner checks the string), not this arm
//! pub struct Named(String);
//! impl From<String> for Named {
//!     fn from(word: String) -> Named {
//!         Named(word)
//!     }
//! }
//! azlin_proto::witness!(Named);
//! ```
//!
//! # A verified value is not a licence
//!
//! `Clone` is the right refusal for a licence that one effect spends (`Undoable` licenses one
//! compensation). A type that holds a VERIFIED VALUE - a row whose MAC checked, a signed report as it
//! was read - may be copied: the copy proves what the original proved, no more, and what it licenses
//! is guarded where it is spent (the row's version in the guarded update). Such a type is listed
//! with `witness!(T, clone: "<why a copy is harmless>")`, which still refuses `Default` and
//! `From<&str>`; the exception names its reason at the site, and [`CLONE_BY_DESIGN`] counts them
//! (it only goes down).
//!
//! ```compile_fail,E0283
//! #[derive(Clone, Default)]
//! pub struct Verified(u8);
//! azlin_proto::witness!(Verified, clone: "a verified value");
//! ```
//!
//! ```
//! #[derive(Clone)]
//! pub struct Verified(u8);
//! azlin_proto::witness!(Verified, clone: "a verified value");
//! ```

/// States that the type `$t` has no `Clone`, no `Default` and no `From<&str>`; see the module.
///
/// `witness!(T, clone: "why")` is the form for a verified value (a copy is harmless): it leaves out
/// the `Clone` arm only, and the reason is a literal at the site.
///
/// The mechanism is the one of the `static_assertions` crate's `assert_not_impl_any!`: a private trait
/// with a blanket impl for every type and one more impl for each forbidden trait; a type that has the
/// forbidden trait has two impls to choose from and the call `<T as Ambiguous<_>>::some_item` cannot
/// name which (`E0283`).
#[macro_export]
macro_rules! witness {
    ($t:ty) => {
        const _: fn() = || {
            trait AmbiguousIfImpl<A> {
                fn some_item() {}
            }
            impl<T: ?Sized> AmbiguousIfImpl<()> for T {}
            #[allow(dead_code)]
            struct IsClone;
            impl<T: ?Sized + Clone> AmbiguousIfImpl<IsClone> for T {}
            #[allow(dead_code)]
            struct IsDefault;
            impl<T: ?Sized + Default> AmbiguousIfImpl<IsDefault> for T {}
            #[allow(dead_code)]
            struct IsFromStr;
            impl<T: ?Sized + for<'a> From<&'a str>> AmbiguousIfImpl<IsFromStr> for T {}
            let _ = <$t as AmbiguousIfImpl<_>>::some_item;
        };
    };
    ($t:ty, clone: $why:literal) => {
        const _: fn() = || {
            trait AmbiguousIfImpl<A> {
                fn some_item() {}
            }
            impl<T: ?Sized> AmbiguousIfImpl<()> for T {}
            #[allow(dead_code)]
            struct IsDefault;
            impl<T: ?Sized + Default> AmbiguousIfImpl<IsDefault> for T {}
            #[allow(dead_code)]
            struct IsFromStr;
            impl<T: ?Sized + for<'a> From<&'a str>> AmbiguousIfImpl<IsFromStr> for T {}
            let _ = <$t as AmbiguousIfImpl<_>>::some_item;
        };
    };
}

// ---- the registry: every witness type of azlin-proto, one line each --------------------------------
//
// | type | who makes it (its door) | what it proves |
// |---|---|---|
// | `outcome::Undoable` | `Undoable::of` of a classified error, `Outcome::undoable` | the call surely had no effect: the one licence of a compensation |
// | `outcome::Judged` | `Judged::of` of a classified error | the far end judged the payload: the one reason to drop it |
// | `nodesig::VerifiedBoot` | `VerifiedBoot::verify` | a boot row its node signed, verified under that node's key |
// | `rowsig::Verified` | `rowsig::verify_snapshot` | a poll was judged against the masters it trusts |
// | `q::Verified<T>` | `NodeWritten::verify` with a sealed `Verifier` | a value a node wrote was checked by the scheme that signs it: all a cursor or a decision of the control database takes |
//
// and the verified VALUES (`clone:`): a copy proves what the original did, and what it licenses is
// guarded where it is spent.
//
// | type | why a copy is harmless |
// |---|---|
// | `nodesig::NodeSigned<T>` | a report as the row said it with its signature: nothing is believed until `verify` consumes it |
// | `rowsig::VerifiedFamily` | a `drive_tokens` row whose MAC checked; the rotation that uses it is a guarded update on the row as seen |
// | `outcome::Evidence` | what a check looked at: a pass is a report, it licenses nothing |

witness!(crate::outcome::Undoable);
witness!(crate::outcome::Judged);
witness!(crate::nodesig::VerifiedBoot);
witness!(crate::rowsig::Verified);
witness!(crate::q::Verified<()>);

witness!(
    crate::nodesig::NodeSigned<()>,
    clone: "a report with its signature, as the row said it; verify() consumes it and nothing is believed before"
);
witness!(
    crate::rowsig::VerifiedFamily,
    clone: "a drive_tokens row whose MAC checked; the rotation is a guarded update on the row as it was seen"
);
witness!(
    crate::outcome::Evidence,
    clone: "what a check looked at: a pass is a report of an observation and licenses nothing"
);

/// How many registered types are verified values (`clone:`) and not licences. It only goes down: a
/// type that is a licence in fact (one effect spends it) loses its `Clone` and moves to the first
/// list.
pub const CLONE_BY_DESIGN: usize = 3;

/// How many registered types are licences (the strict form).
pub const LICENCES: usize = 5;

#[cfg(test)]
mod tests {
    use super::{CLONE_BY_DESIGN, LICENCES};
    use crate::pins::gate::{self, Code, Root};

    /// The text of each `witness!(..)` invocation of a file's code (comments and test items blanked by the
    /// gate kit's lexer): what stands between the parenthesis and the `);` that closes it.
    fn invocations(f: &Code) -> Vec<&str> {
        f.text
            .split("witness!(")
            .skip(1)
            .map(|rest| rest.split(");").next().unwrap_or(rest))
            .collect()
    }

    /// The registry above is the one list: its counts are the invocations it holds, and `witness!` is
    /// invoked here and nowhere else in the crate (a witness type of another module is a line of this
    /// list, in the commit that adds the type).
    #[test]
    fn the_registry_is_one_list_and_its_counts_are_its_lines() {
        let files = gate::files(&[Root {
            dir: "iso/crates/azlin-proto/src",
            min_files: 50,
        }]);
        let mut here: Vec<&str> = Vec::new();
        let mut stray = Vec::new();
        for f in &files {
            let found = invocations(f);
            if found.is_empty() {
                continue;
            }
            if f.rel.ends_with("azlin-proto/src/witness.rs") {
                here = found;
            } else {
                stray.push(f.rel.clone());
            }
        }
        assert!(
            stray.is_empty(),
            "witness! is invoked outside the registry: {stray:?}"
        );
        let values = here.iter().filter(|i| i.contains("clone:")).count();
        assert_eq!(
            here.len() - values,
            LICENCES,
            "the strict invocations: {here:?}"
        );
        assert_eq!(values, CLONE_BY_DESIGN, "the clone: invocations: {here:?}");
    }
}
