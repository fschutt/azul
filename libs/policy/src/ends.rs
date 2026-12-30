//! Where each rule ends. A stricter rule counts at once, so without an end one person could lock out everybody. *Example:* an
//! admin whose laptop was taken over for a minute says "a credential lives for one second". That is stricter, so it would count
//! at once, and nobody could work or take it back.
//!
//! The last column of `policy_fields!` (lib.rs) names the end of each rule:
//!
//! | end | what it says | rules |
//! |---|---|---|
//! | [`Between`] | a smallest and a largest value | `credential_ttl` 15 minutes to 12 hours, `escrow_open_wait` 24 hours to 14 days, `sso_max_age` 1 hour to 90 days or no limit, `max_devices_per_member` 2 to 50, `admin_quorum` 1 to 8 |
//! | [`AtLeast`] | a smallest value | `max_expiry` of links and of requests 1 day or no limit, `request_policy.max_files` 1, `request_policy.max_bytes` 1 MB |
//! | [`Open`] | every value is fine | the others. They close a door for something new, and nobody loses a device or a grant that he has |
//!
//! Two rules have an end that is no number in a table:
//! - `min_client` is at most the version of the device that signs the rule ([`min_client_fits`]). Else "999" would shut out every
//!   program that there is.
//! - what counts of `admin_quorum` is at most the number of admins who could sign. The team log lowers it for each order, because
//!   who that is depends on the order.
//!
//! Whoever reads a policy from outside asks [`Policy::outside`] or [`PolicyPatch::outside`] and refuses it when the list is not
//! empty. The bytes of a team log entry do that where they are read.
//!
//! Implements planning/architecture.md section 5.10 ("Every rule has an end in both directions").

use core::fmt;

use azlin_regbase::ClientVersion;
use azlin_seams::{ByteCount, Span};

use crate::fields::{AdminQuorum, Field, Policy};
use crate::patch::PolicyPatch;
use crate::tighten::Show;

/// What a rule accepts.
///
/// Implements planning/architecture.md section 5.10 ("Every rule has an end in both directions").
///
/// Caller: `Policy::outside`, `PolicyPatch::outside`.
pub trait Ends<T> {
    /// Whether the value is one that the rule may have.
    fn allows(&self, value: &T) -> bool;
}

/// Every value is fine.
///
/// Implements planning/architecture.md section 5.10 ("Every rule has an end in both directions").
///
/// Caller: `policy_fields!`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Open;

/// From the smallest value to the largest one, both included. A rule that may have no limit can always be without one.
///
/// Implements planning/architecture.md section 5.10 ("Every rule has an end in both directions").
///
/// Caller: the ends below.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Between<T> {
    /// The smallest value.
    pub smallest: T,
    /// The largest value.
    pub largest: T,
}

/// The smallest value or anything above it. A rule that may have no limit can always be without one.
///
/// Implements planning/architecture.md section 5.10 ("Every rule has an end in both directions").
///
/// Caller: the ends below.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AtLeast<T>(pub T);

impl<T> Ends<T> for Open {
    fn allows(&self, _: &T) -> bool {
        true
    }
}

impl<T: Ord> Ends<T> for Between<T> {
    fn allows(&self, value: &T) -> bool {
        (&self.smallest..=&self.largest).contains(&value)
    }
}

impl<T: Ord> Ends<Option<T>> for Between<T> {
    fn allows(&self, value: &Option<T>) -> bool {
        match value {
            None => true,
            Some(value) => <Between<T> as Ends<T>>::allows(self, value),
        }
    }
}

impl<T: Ord> Ends<T> for AtLeast<T> {
    fn allows(&self, value: &T) -> bool {
        *value >= self.0
    }
}

impl<T: Ord> Ends<Option<T>> for AtLeast<T> {
    fn allows(&self, value: &Option<T>) -> bool {
        match value {
            None => true,
            Some(value) => <AtLeast<T> as Ends<T>>::allows(self, value),
        }
    }
}

/// The text of an end in a refusal: `900 s to 43200 s`, `1 or more`.
trait EndText {
    fn text(&self) -> String;
}

impl EndText for Open {
    fn text(&self) -> String {
        String::from("any value")
    }
}

impl<T: Show> EndText for Between<T> {
    fn text(&self) -> String {
        format!("{} to {}", self.smallest.show(), self.largest.show())
    }
}

impl<T: Show> EndText for AtLeast<T> {
    fn text(&self) -> String {
        format!("{} or more", self.0.show())
    }
}

/// `credential_ttl`. With one second nobody could work. With a month somebody who was thrown out would go on for a month.
///
/// Implements planning/architecture.md section 5.10 ("Every rule has an end in both directions").
///
/// Caller: `policy_fields!`.
pub const CREDENTIAL_TTL: Between<Span> = Between {
    smallest: Span::minutes(15),
    largest: Span::hours(12),
};

/// `escrow_open_wait`. Without a wait the keys of a colleague would be open before he hears of it, and with ten years never.
///
/// Implements planning/architecture.md section 5.10 ("Every rule has an end in both directions").
///
/// Caller: `policy_fields!`.
pub const ESCROW_OPEN_WAIT: Between<Span> = Between {
    smallest: Span::hours(24),
    largest: Span::days(14),
};

/// `sso_max_age`. Below an hour nobody would stay signed in.
///
/// Implements planning/architecture.md section 5.10 ("Every rule has an end in both directions").
///
/// Caller: `policy_fields!`.
pub const SSO_MAX_AGE: Between<Span> = Between {
    smallest: Span::hours(1),
    largest: Span::days(90),
};

/// `max_devices_per_member`. With one device nobody could change to a new computer, because the old one has to let it in. The
/// rule is asked when a device comes in. It takes no device out.
///
/// Implements planning/architecture.md section 5.10 ("Every rule has an end in both directions").
///
/// Caller: `policy_fields!`.
pub const MAX_DEVICES: Between<u8> = Between {
    smallest: 2,
    largest: 50,
};

/// `admin_quorum`. The type cannot hold another number; the row is here because the table of the plan has it.
///
/// Implements planning/architecture.md section 5.10 ("Every rule has an end in both directions").
///
/// Caller: `policy_fields!`.
pub const ADMIN_QUORUM: Between<AdminQuorum> = Between {
    smallest: AdminQuorum::ONE,
    largest: AdminQuorum::MOST,
};

/// `link_policy.max_expiry` and `request_policy.max_expiry`.
///
/// Implements planning/architecture.md section 5.10 ("Every rule has an end in both directions").
///
/// Caller: `policy_fields!`.
pub const MAX_EXPIRY: AtLeast<Span> = AtLeast(Span::days(1));

/// `request_policy.max_files`. Whoever wants no requests says so with `request_policy.allowed`.
///
/// Implements planning/architecture.md section 5.10 ("Every rule has an end in both directions").
///
/// Caller: `policy_fields!`.
pub const MAX_FILES: AtLeast<u32> = AtLeast(1);

/// `request_policy.max_bytes`.
///
/// Implements planning/architecture.md section 5.10 ("Every rule has an end in both directions").
///
/// Caller: `policy_fields!`.
pub const MAX_BYTES: AtLeast<ByteCount> = AtLeast(ByteCount::mib(1));

/// A value that its rule may not have.
///
/// Implements planning/architecture.md section 5.10 ("Every rule has an end in both directions").
///
/// Caller: the bytes of a team log entry (azlin-teamlog), the first entry of an account.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{field}: {value} is outside of {ends}")]
pub struct OutsideEnds {
    /// The rule.
    pub field: Field,
    /// The value that was asked for, as text (`1 s`).
    pub value: String,
    /// What the rule accepts, as text (`900 s to 43200 s`).
    pub ends: String,
}

impl Policy {
    /// Each rule of this policy whose value is outside of its ends, in the order of [`Field::ALL`]. A policy that was signed
    /// somewhere else (the first entry of an account carries a whole one) is refused when this is not empty.
    pub fn outside(&self) -> Vec<OutsideEnds> {
        let mut outside = Vec::new();
        macro_rules! ends {
            ($(($variant:ident, $name:literal, $($path:ident).+, $rule:ident, $ends:ident)),+ $(,)?) => {
                $(
                    if !Ends::allows(&$ends, &self.$($path).+) {
                        outside.push(OutsideEnds {
                            field: Field::$variant,
                            value: self.$($path).+.show(),
                            ends: $ends.text(),
                        });
                    }
                )+
            };
        }
        policy_fields!(ends);
        outside
    }
}

impl PolicyPatch {
    /// Each value that this change sets and that is outside of the ends of its rule, in the order of [`Field::ALL`]. A
    /// `policy_set` is refused when this is not empty, for the account and for a group.
    pub fn outside(&self) -> Vec<OutsideEnds> {
        let mut outside = Vec::new();
        macro_rules! ends {
            ($(($variant:ident, $name:literal, $($path:ident).+, $rule:ident, $ends:ident)),+ $(,)?) => {
                $(
                    if let Some(value) = &self.$($path).+ {
                        if !Ends::allows(&$ends, value) {
                            outside.push(OutsideEnds {
                                field: Field::$variant,
                                value: value.show(),
                                ends: $ends.text(),
                            });
                        }
                    }
                )+
            };
        }
        policy_fields!(ends);
        outside
    }
}

/// `min_client` asks for a newer program than the one that signs the rule.
///
/// Implements planning/architecture.md section 5.10 ("Every rule has an end in both directions").
///
/// Caller: `min_client_fits`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("the rule asks for version {asked}, and the device that signs it has {signer}")]
pub struct MinClientAbove {
    /// The version that the rule asks for.
    pub asked: ClientVersion,
    /// The version of the program on the device that signs the rule.
    pub signer: ClientVersion,
}

/// The end of `min_client`: at most the version of the device that signs the rule. *Example:* an admin with 2.1.0 may ask for
/// 2.1.0. If he could ask for 999.0.0, every program would be too old, his own too, and nobody could take the rule back.
///
/// The server that takes the entry asks this, because it knows the version of the device. Who only reads the team log does not
/// know it.
///
/// Implements planning/architecture.md section 5.10 ("Every rule has an end in both directions").
///
/// Caller: the registry, where it takes a `policy_set`.
pub fn min_client_fits(asked: ClientVersion, signer: ClientVersion) -> Result<(), MinClientAbove> {
    if asked <= signer {
        Ok(())
    } else {
        Err(MinClientAbove { asked, signer })
    }
}
