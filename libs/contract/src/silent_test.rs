use super::*;

const HOUR: i64 = 3600;

fn seconds(time: u64) -> Duration {
    Duration::from_secs(time)
}

/// A program that asks the servers 1 to 3 every 45 seconds.
struct Program {
    watch: Watch<u8>,
    at: Duration,
}

impl Program {
    fn new() -> Program {
        Program {
            watch: Watch::new(Pace::APP),
            at: Duration::ZERO,
        }
    }

    fn round(&mut self, network: Network, heard: [Heard; 3]) -> Vec<News<u8>> {
        self.at += Pace::APP.every;
        let servers = (1..).zip(heard).collect();
        self.watch.take(Round {
            at: self.at,
            network,
            servers,
        })
    }

    /// The same round again and again. Says all the news of them.
    fn rounds(&mut self, count: usize, network: Network, heard: [Heard; 3]) -> Vec<News<u8>> {
        (0..count)
            .flat_map(|_| self.round(network, heard))
            .collect()
    }
}

use Heard::{Answer, NotAsked, Nothing, OtherKey};

/// A laptop leaves the Wi-Fi for an hour. Whether the system says so, whether the questions do not even leave, or whether
/// the network only swallows them: no server is called silent, and none is after the first round with the network back.
#[test]
fn a_computer_without_a_network_does_not_call_the_server_silent() {
    let cases = [
        (Network::Gone, Nothing, Verdict::NoNetwork),
        (Network::Gone, NotAsked, Verdict::NoNetwork),
        (Network::NotKnown, NotAsked, Verdict::NoNetwork),
        (Network::There, Nothing, Verdict::NobodyAnswers),
        (Network::NotKnown, Nothing, Verdict::NobodyAnswers),
        // The login page of a hotel answers at every address.
        (Network::There, OtherKey, Verdict::NobodyAnswers),
    ];
    for (network, heard, verdict) in cases {
        let mut program = Program::new();
        program.round(Network::There, [Answer; 3]);
        let news = program.rounds(80, network, [heard; 3]);
        assert_eq!(program.watch.verdict(), verdict, "{network:?} {heard:?}");
        let named = news.iter().any(|news| matches!(news, News::Silent(..)));
        assert!(!named, "{network:?} {heard:?}: {news:?}");

        // The first round afterwards: one packet to server 3 gets lost.
        let news = program.round(Network::There, [Answer, Answer, Nothing]);
        assert_eq!(program.watch.verdict(), Verdict::NotYet);
        let named = news.iter().any(|news| matches!(news, News::Silent(..)));
        assert!(!named, "{network:?} {heard:?}: {news:?}");
    }
}

#[test]
fn one_silent_server_of_three_is_named() {
    let mut program = Program::new();
    assert_eq!(program.watch.verdict(), Verdict::NotYet);
    assert_eq!(program.round(Network::There, [Answer; 3]), []);
    assert_eq!(program.watch.verdict(), Verdict::AllAnswer);

    // 0, 45 and 90 seconds without an answer: not over the limit.
    let quiet = [Answer, Nothing, Answer];
    assert_eq!(program.rounds(3, Network::There, quiet), []);
    assert_eq!(program.watch.verdict(), Verdict::NotYet);
    // 135 seconds. It is said once, and it stays so.
    let news = program.rounds(20, Network::There, quiet);
    assert_eq!(news, [News::Silent(2, Miss::NoAnswer)]);
    let silent = Verdict::Silent(vec![(2, Miss::NoAnswer)]);
    assert_eq!(program.watch.verdict(), silent);

    let news = program.round(Network::There, [Answer; 3]);
    assert_eq!(news, [News::Back(2)]);
    assert_eq!(program.watch.verdict(), Verdict::AllAnswer);
}

/// Somebody else has the address now and answers there. He does not have the key, so the server counts as gone.
#[test]
fn an_answer_without_the_key_of_the_node_is_not_alive() {
    let mut program = Program::new();
    let news = program.rounds(4, Network::There, [Answer, Answer, OtherKey]);
    assert_eq!(news, [News::Silent(3, Miss::OtherKey)]);
    let silent = Verdict::Silent(vec![(3, Miss::OtherKey)]);
    assert_eq!(program.watch.verdict(), silent);
}

/// The laptop sleeps for eight hours between two rounds. One lost packet before and one after are not eight hours of
/// silence.
#[test]
fn the_sleep_of_the_computer_counts_for_no_server() {
    let mut program = Program::new();
    let quiet = [Answer, Answer, Nothing];
    assert_eq!(program.round(Network::There, quiet), []);
    program.at += seconds(8 * 3600);
    assert_eq!(program.round(Network::There, quiet), []);
    assert_eq!(program.watch.verdict(), Verdict::NotYet);

    let mut program = Program::new();
    assert_eq!(program.round(Network::There, [Nothing; 3]), []);
    program.at += seconds(8 * 3600);
    assert_eq!(program.round(Network::There, [Nothing; 3]), []);
    assert_eq!(program.watch.verdict(), Verdict::NotYet);
}

/// A server is silent and has been named. Then the train goes through a tunnel, twice. The person does not hear of the
/// server again, and does not hear that it is back.
#[test]
fn a_gap_in_the_network_repeats_no_news() {
    let mut program = Program::new();
    let quiet = [Answer, Answer, Nothing];
    let news = program.rounds(4, Network::There, quiet);
    assert_eq!(news, [News::Silent(3, Miss::NoAnswer)]);
    for network in [Network::Gone, Network::There] {
        assert_eq!(program.rounds(2, network, [Nothing; 3]), []);
        assert_eq!(program.rounds(2, Network::There, quiet), []);
        let silent = Verdict::Silent(vec![(3, Miss::NoAnswer)]);
        assert_eq!(program.watch.verdict(), silent);
    }
}

#[test]
fn it_is_said_once_that_nobody_answers_and_once_that_somebody_does() {
    let mut program = Program::new();
    program.round(Network::There, [Answer; 3]);
    let news = program.rounds(10, Network::There, [Nothing; 3]);
    assert_eq!(news, [News::NobodyAnswers]);
    // The network goes and comes back, and still nobody answers.
    assert_eq!(program.rounds(3, Network::Gone, [NotAsked; 3]), []);
    assert_eq!(program.watch.verdict(), Verdict::NoNetwork);
    assert_eq!(program.rounds(3, Network::There, [Nothing; 3]), []);
    assert_eq!(program.watch.verdict(), Verdict::NobodyAnswers);
    let news = program.rounds(3, Network::There, [Nothing, Answer, Nothing]);
    assert_eq!(news, [News::SomebodyAnswers]);
}

/// The operator took a server out of the storage. It is not in the map any more, so nobody asks it, and it is neither silent
/// nor back.
#[test]
fn a_server_that_left_the_storage_is_forgotten() {
    let mut program = Program::new();
    program.rounds(4, Network::There, [Answer, Answer, Nothing]);
    program.at += Pace::APP.every;
    let news = program.watch.take(Round {
        at: program.at,
        network: Network::There,
        servers: BTreeMap::from([(1, Answer), (2, Answer)]),
    });
    assert_eq!(news, []);
    assert_eq!(program.watch.verdict(), Verdict::AllAnswer);
}

/// `azdrive storage check`: a round lasts ten seconds when a server does not answer, and the next begins at once.
#[test]
fn by_hand_a_server_is_named_after_three_rounds() {
    for (length, rounds) in [(10, 3), (5, 4)] {
        let mut watch = Watch::new(Pace::BY_HAND);
        for round in 1..=rounds {
            assert_eq!(watch.verdict(), Verdict::NotYet, "before round {round}");
            watch.take(Round {
                at: seconds(length * round),
                network: Network::NotKnown,
                servers: BTreeMap::from([(1, Answer), (2, Nothing)]),
            });
        }
        let silent = Verdict::Silent(vec![(2, Miss::NoAnswer)]);
        assert_eq!(watch.verdict(), silent, "rounds of {length} s");
    }
}

#[test]
fn a_sign_of_life_counts_up_to_the_limit_on_both_sides() {
    let voice_at = |age| voice(LastSign::from_age(age), SILENT_AFTER);
    for age in [0, 120, -1, -120] {
        assert_eq!(voice_at(Some(age)), Voice::Heard, "{age}");
    }
    for age in [121, HOUR, -121, -HOUR, i64::MAX, i64::MIN] {
        assert_eq!(voice_at(Some(age)), Voice::Silent, "{age}");
    }
    assert_eq!(voice_at(None), Voice::Silent);
}

/// The program is at the end of its patience with the first round that is over the limit, and not with an earlier one.
#[test]
fn each_pace_needs_more_than_two_rounds() {
    for pace in [Pace::APP, Pace::BY_HAND] {
        assert!(pace.every * 2 < pace.limit, "{pace:?}");
        assert!(pace.every < pace.pause, "{pace:?}");
    }
}
