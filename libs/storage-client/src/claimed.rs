//! What a server has told, and nobody has proved.

use azlin_contract::native::Status;
use azlin_wire::refuse::Refusal;

/// The word of a server.
///
/// It can be shown to a person, and it can decide what is asked next. Nothing is deleted, overwritten,
/// trusted or called safe because of it. For these there are the checked types:
/// [`Checked`](azlin_space_log::Checked) and [`Theirs`](crate::Theirs) for an entry,
/// [`Stored`](crate::Stored) for a pack, [`Unneeded`](crate::Unneeded) for what may go.
///
/// Example: a list of objects leaves out a pack. A program that tidies up would take the pack for gone
/// and forget the file in it. The server is only behind, or it lies.
///
/// So there are two ways to look inside, and each has the name of its purpose. A search for the two
/// names finds every place that goes by the word of a server.
///
/// ```compile_fail,E0308
/// // The word of a server is not the thing itself.
/// fn as_it_is(told: azlin_client::Claimed<azlin_client::Page>) -> azlin_client::Page {
///     told
/// }
/// ```
///
/// ```compile_fail,E0277
/// // And there is no way to make it one.
/// fn made_true(told: azlin_client::Claimed<azlin_client::Page>) -> azlin_client::Page {
///     told.into()
/// }
/// ```
///
/// ```
/// // The control of the two above.
/// fn shown(told: &azlin_client::Claimed<azlin_client::Page>) -> usize {
///     told.to_show().objects.len()
/// }
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Claimed<T>(T);

impl<T> Claimed<T> {
    pub(crate) const fn new(told: T) -> Claimed<T> {
        Claimed(told)
    }

    /// To show it to a person, or to write it into a log.
    #[must_use]
    pub const fn to_show(&self) -> &T {
        &self.0
    }

    /// To decide what is asked next, and whom.
    #[must_use]
    pub const fn to_ask_next(&self) -> &T {
        &self.0
    }
}

impl Claimed<Refusal> {
    /// The status of the refusal, which decides like the refusal itself: whether it is asked again, and
    /// what a person reads.
    #[must_use]
    pub fn status(&self) -> Status {
        self.0.status()
    }
}
