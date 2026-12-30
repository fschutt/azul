use azlin_regbase::RefusalWord;

use super::*;

/// Each word of a server leads to something that the program does. Only two of them may send a person away
/// from the device; a device that waits for its approval only has to wait.
#[test]
fn each_word_of_the_server_says_what_to_do() {
    let until = LeaderTime::from_secs(1_800_000_000);
    let least = ClientVersion::new(2, 0, 0);
    for &word in RefusalWord::ALL {
        let said = Refused::of(word, Some(until), Some(least));
        let expected = match word {
            RefusalWord::Unauthorized => Refused::SignInAgain(Ended::NotKnown),
            RefusalWord::TokenReuse => Refused::SignInAgain(Ended::TokenUsedTwice),
            RefusalWord::CredentialsRevoked => Refused::SignInAgain(Ended::TakenOut),
            RefusalWord::DevicePending => Refused::NotYet {
                until: Said::This(until),
            },
            RefusalWord::AccountLocked => Refused::Closed(Closed::Locked),
            RefusalWord::AccountBanned => Refused::Closed(Closed::Banned),
            RefusalWord::ClientTooOld => Refused::Update {
                at_least: Said::This(least),
            },
            RefusalWord::SsoRequired | RefusalWord::SsoStale => Refused::SignInAtTheCompany,
            RefusalWord::AppExpired | RefusalWord::AppNotActive => Refused::AppEnded,
        };
        assert_eq!(said, expected, "{word:?}");
    }
}

#[test]
fn what_the_server_leaves_out_is_not_made_up() {
    assert_eq!(
        Refused::of(RefusalWord::DevicePending, None, None),
        Refused::NotYet {
            until: Said::Nothing
        }
    );
    assert_eq!(
        Refused::of(RefusalWord::ClientTooOld, None, None),
        Refused::Update {
            at_least: Said::Nothing
        }
    );
}
