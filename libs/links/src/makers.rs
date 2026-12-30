//! Who may make a link, and for whom at most.
//!
//! Two rules of an account say it together: `link_policy.makers`, who may make one at all, and
//! `external_sharing`, whether anything of the account goes to people outside it. Example: a company
//! shares only inside the company. A trainee who may read the price list makes a link "for anybody"
//! to it. The first rule stops him (he only reads), and if he could write, the second one would.
//!
//! No rule stops somebody who downloads a file and mails it. These two are there because a link
//! stays open, and nobody sees it.

use azlin_policy::{AudienceClass, ExternalSharing, LinkMakers, LinkPolicy};

/// What somebody may do in the space of the link, or what a rule asks him to have.
///
/// Implements planning/architecture.md section 5.12 (links).
///
/// Caller: `rules_for`, the order `link_create` of the registry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Standing {
    /// He reads.
    Reads,
    /// He reads and writes.
    Edits,
    /// He manages the space.
    Manages,
}

/// Who wants to make a link.
///
/// Caller: `rules_for`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Maker {
    /// Somebody of the account that has the space.
    AtHome(Standing),
    /// Somebody of another account, whatever he may do in the space.
    Guest,
}

/// Why somebody makes no link.
///
/// Caller: `rules_for`; the refusal of `link_create`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, thiserror::Error)]
pub enum NotAMaker {
    /// He would pass on files of people who let him in, and they would not see to whom.
    #[error("a guest of a space makes no links to it")]
    Guest,
    /// The account lets fewer people make links.
    #[error("only {} make links here", match .0 {
        Standing::Reads => "people who read",
        Standing::Edits => "people who write",
        Standing::Manages => "managers",
    })]
    Needs(Standing),
}

/// The least that somebody has to have to make a link.
///
/// Implements planning/architecture.md section 5.10 (`link_policy`: `makers`).
///
/// Caller: `rules_for`; the apps, for the sentence beside a button that is off.
#[must_use]
pub const fn least(makers: LinkMakers) -> Standing {
    match makers {
        LinkMakers::Readers => Standing::Reads,
        LinkMakers::Editors => Standing::Edits,
        LinkMakers::Managers => Standing::Manages,
    }
}

/// The rules for a link that this person makes, or why he makes none.
///
/// The rules that come out are `link_policy` with `external_sharing` in it, so whoever asks them does
/// not have to know both: [`crate::apply_policy`], [`crate::update_all`] and [`crate::rotate_to`]
/// take them.
///
/// Implements planning/architecture.md sections 5.10 and 5.12.
///
/// Caller: the order `link_create` of the registry; the apps, which show no button that would be
/// refused.
pub fn rules_for(
    maker: Maker,
    links: &LinkPolicy,
    external: ExternalSharing,
) -> Result<LinkPolicy, NotAMaker> {
    let needed = least(links.makers);
    match maker {
        Maker::Guest if !azlin_seams::mutant!("links_guest_makes_one") => Err(NotAMaker::Guest),
        Maker::AtHome(standing)
            if standing < needed && !azlin_seams::mutant!("links_anybody_makes_one") =>
        {
            Err(NotAMaker::Needs(needed))
        }
        Maker::Guest | Maker::AtHome(_) => Ok(inside(links, external)),
    }
}

/// `link_policy` as it is when nothing goes outside: no link for everybody, for everybody with an
/// account anywhere, or for whoever asks. A link for people by name stays, and the registry looks
/// whether each of them is in the account.
///
/// Implements planning/architecture.md section 5.10 (`external_sharing`).
///
/// Caller: `rules_for`; the order `link_update` of the registry.
#[must_use]
pub fn inside(links: &LinkPolicy, external: ExternalSharing) -> LinkPolicy {
    let audiences = match external {
        ExternalSharing::SameWorkspaceOnly
            if !azlin_seams::mutant!("links_ignore_external_sharing") =>
        {
            links
                .audiences
                .without(AudienceClass::Anyone)
                .without(AudienceClass::SignedIn)
                .without(AudienceClass::Approval)
        }
        ExternalSharing::SameWorkspaceOnly | ExternalSharing::Allowed => links.audiences,
    };
    LinkPolicy {
        audiences,
        ..links.clone()
    }
}
