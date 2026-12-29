//! What a key says of itself before it becomes a path below a [`crate::Root`].
//!
//! The rules for the names of a synced folder live with the storage library, and this crate does not know them. It asks the key: a type that
//! implements [`MayMake`] was checked for a name that is made here, and one that implements [`KnownHere`] names a thing that is on this disk
//! already. Text is neither of them.
//!
//! ```compile_fail,E0277
//! fn forget(tree: &azlin_beneath::Root, from_the_drive: String) {
//!     let _ = tree.parent_of_new(&from_the_drive);
//! }
//! ```
//!
//! ```
//! fn make(tree: &azlin_beneath::Root, checked: &impl azlin_beneath::keys::MayMake) {
//!     let _ = tree.parent_of_new(checked);
//! }
//! ```
//!
//! Only the types of `azlin-storage` implement them (`names::Admitted`, `names::OnDisk`). `names_gate` finds any other.

/// A key that passed the rules for a name that is made here.
pub trait MayMake {
    /// The key, `a/b/c.txt`.
    fn key(&self) -> &str;

    /// Whether the purpose that it was checked for is one that makes folders.
    fn makes_folders(&self) -> bool;
}

/// The key of a thing that is on this disk already, from a listing of the folder or from a record of this device.
pub trait KnownHere {
    /// The key, `a/b/c.txt`.
    fn key(&self) -> &str;
}
