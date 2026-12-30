use azproxy::outcome::{Answer, Cause, Left, Net, Reason, Sent};

use super::{given, missed_of};

/// A key is called stopped only where a server said so: every other end of a server is one that is named.
#[test]
fn a_server_counts_as_told_only_when_it_said_so() {
    let reason = || Reason::new(Cause::Net(Net::LinkLost), "why");
    let rows = [
        ("done", Answer::Done(())),
        ("partly", Answer::Partly { did: (), left: vec![Left::Open(reason())] }),
        ("refused", Answer::Refused(reason())),
        ("failed", Answer::Failed(reason())),
        ("away", Answer::NoAnswer { sent: Sent::No, reason: reason() }),
        ("silent", Answer::NoAnswer { sent: Sent::Maybe, reason: reason() }),
        ("unknown", Answer::NotKnown(reason())),
        ("left-out", Answer::NotAsked(reason())),
    ];
    let rows: Vec<(String, Answer<()>)> = rows.into_iter().map(|(name, answer)| (name.to_string(), answer)).collect();
    assert_eq!(missed_of(&rows), ["partly", "refused", "failed", "away", "silent", "unknown", "left-out"]);
}

/// A server that was taken over names its deploy key like a switch of azproxy.
#[test]
fn a_name_from_a_server_is_never_a_switch_of_the_command() {
    for fine in ["k7f3a9", "GitHub", "12", "a-b"] {
        assert_eq!(given(fine), Ok(fine));
    }
    for hostile in ["--yes", "-y", "--site=other.example.org", "", "a\n--yes"] {
        assert_eq!(given(hostile).unwrap_err().key, "azworkspace-site-failed", "{hostile:?}");
    }
}
