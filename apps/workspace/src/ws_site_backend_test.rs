use azproxy::outcome::{Answer, Cause, Left, Net, Reason, Sent};

use super::missed_of;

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
