//! `azctl map sign-up`: what the operator writes is what the signed map says, and what the plan shows him before he signs.

use azlin_proto::placement::fixture;
use azlin_proto::placement::map::Rule;
use clap::Parser;

use super::super::changes::changes;
use super::*;

#[derive(clap::Parser)]
struct Line {
    #[command(flatten)]
    args: SignUpArgs,
}

/// What `azctl map sign-up` followed by `words` makes of a new cluster that has a site for paying.
fn after(words: &str) -> Result<SignUp, String> {
    let line = std::iter::once("sign-up").chain(words.split_whitespace());
    let line = Line::try_parse_from(line).map_err(|e| e.to_string())?;
    let mut map = fixture::first("eu1", Rule::ONE_SERVER, 0);
    map.pay_at = fixture::pay_at();
    let sign_up = line.args.read().map_err(|e| e.to_string())?;
    set_sign_up(&mut map, sign_up).map_err(|e| e.to_string())?;
    Ok(map.sign_up)
}

#[test]
fn the_operator_says_how_somebody_gets_an_account() {
    assert_eq!(after("paid"), Ok(SignUp::Paid));
    assert_eq!(after("invited"), Ok(SignUp::Invited));
    let free = |kind, bytes, seats| Ok(SignUp::Free(FreeAccount { kind, bytes, seats }));
    let personal = AccountKind::Personal;
    assert_eq!(after("free --size 5GB"), free(personal, 5_000_000_000, 1));
    assert_eq!(
        after("free --size 1TB --seats 10 --kind team"),
        free(AccountKind::Team, 1_000_000_000_000, 10)
    );
}

/// RED when a slip of the operator reaches the draft: a free account without a size, with nothing in it, with nobody, of a kind that there
/// is not, or a size that he wrote beside `paid`.
#[test]
fn a_slip_changes_nothing() {
    for words in [
        "",
        "free",
        "free --size 0",
        "free --size 5GB --seats 0",
        "free --size 5GB --kind company",
        "paid --size 5GB",
        "invited --seats 3",
    ] {
        assert!(after(words).is_err(), "{words:?}");
    }
}

/// Two sizes that read alike when they are rounded are two lines for the operator.
#[test]
fn the_plan_shows_every_byte_of_a_free_account() {
    let mut old = fixture::first("eu1", Rule::ONE_SERVER, 0);
    let mut new = old.clone();
    let free = |bytes| {
        SignUp::Free(FreeAccount {
            kind: AccountKind::Personal,
            bytes,
            seats: 1,
        })
    };
    old.sign_up = free(5_000_000_000);
    new.sign_up = free(5_010_000_000);
    let lines: Vec<String> = changes(Some(&old), &new)
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].contains("5010000000 bytes"), "{lines:?}");
}
