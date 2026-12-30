//! What a server does with a question for a new credential before the leader of the group has it, and with what the leader
//! says. Who gets one is tested with the leader (`registry_issue_test.rs`).

use azlin_creds::{AppPerms, RefreshFrom};
use azlin_proto::contract4::native::Status;
use azlin_regbase::{sign_key_proof, ClientVersion, ProofPurpose};
use azlin_wire::refuse::{Forbidden, Refusal, WhyForbidden, WhyWait};

use super::super::between::{After, Behind, ExporterValue};
use super::super::test_bed::*;
use super::*;

/// The question of somebody with a key, for the connection with this exporter.
fn question(bed: &Bed, exporter: ExporterValue) -> Vec<u8> {
    let app = bed.authority.app(ALICE, &[(HERS, AppPerms::READ)]);
    let proof = sign_key_proof(
        ProofPurpose::AppRefresh,
        &app.account,
        app.member.as_bytes(),
        &Exporter::from_bytes(exporter),
        &app.key,
        &mut azlin_keys::OsEntropy,
    );
    let request = RefreshRequest {
        account: app.account,
        from: RefreshFrom::App {
            member: app.member,
            proof: proof.unwrap(),
        },
        client: ClientVersion::new(1, 0, 0),
    };
    request.encode().unwrap()
}

/// A laptop asks while the group has no leader, waits five seconds, and goes to another server. RED when the first server
/// still brings its question to the leader. That one would come after the question of the other server, and each such
/// question is an entry in the log of the group.
#[tokio::test]
async fn a_question_whose_connection_is_gone_does_not_go_to_the_group() {
    let bed = Bed::new();
    bed.desk.around().refreshed = Refreshed::Granted(b"the answer".to_vec());
    bed.desk.around().fault = Some(Fault::Silent(REFRESH));
    let (guest, exporter) = bed.stranger();
    let shown = question(&bed, exporter);

    let mut body = Given::of(&shown, None);
    let (mut got, gone) = Got::of_one_who_leaves();
    let leaves = async {
        bed.desk.met_silence().await;
        gone.send(()).unwrap();
    };
    let ask = SessionRefresh {}.into();
    let answered = bed.verbs.answer(&guest, ask, &mut body, &mut got);
    let (after, ()) = tokio::join!(answered, leaves);
    assert_eq!(after, After::Same);
    assert!(!got.began(), "{got:?}");

    bed.desk.speak();
    tokio::task::yield_now().await;
    assert!(bed.desk.around().asked.is_empty());

    // the same question of somebody who waits
    bed.desk.around().fault = Some(Fault::Silent(REFRESH));
    let speaks = async {
        bed.desk.met_silence().await;
        bed.desk.speak();
    };
    let (got, ()) = tokio::join!(bed.ask(&guest, SessionRefresh {}, &shown), speaks);
    assert_eq!(got.body, b"the answer");
    assert_eq!(bed.desk.around().asked.len(), 1);
}

/// The leader does not see the connection. RED when the server passes on another exporter than the one of the connection,
/// for example one that stands in the question: then a proof that was made for one server holds on every other.
#[tokio::test]
async fn the_leader_hears_on_which_connection_the_question_came() {
    let bed = Bed::new();
    bed.desk.around().refreshed = Refreshed::Granted(b"the answer".to_vec());
    let (guest, exporter) = bed.stranger();
    let (_, of_another) = bed.stranger();
    let shown = question(&bed, of_another);

    let got = bed.ask(&guest, SessionRefresh {}, &shown).await;
    assert_eq!((got.status(), got.whole), (Status::Ok, true));
    assert_eq!(got.body, b"the answer");
    let asked = bed.desk.around().asked.clone();
    let [asked] = asked.as_slice() else {
        panic!("{asked:?}");
    };
    assert_eq!(asked.shown, shown);
    assert_eq!(asked.exporter, exporter);
}

/// "No" says why, in the bytes of the leader. "Not now" is no "no": the device asks again and stays signed in.
#[tokio::test]
async fn a_no_of_the_leader_is_told_and_not_now_is_no_no() {
    let bed = Bed::new();
    let (guest, exporter) = bed.stranger();
    let shown = question(&bed, exporter);

    bed.desk.around().refreshed = Refreshed::Refused(b"the reason".to_vec());
    let got = bed.ask(&guest, SessionRefresh {}, &shown).await;
    let why = WhyForbidden::Refresh;
    assert_eq!(got.refused(), Refusal::from(Forbidden { why }));
    assert_eq!(got.body, b"the reason");

    bed.desk.around().refreshed = Refreshed::NotNow;
    let got = bed.ask(&guest, SessionRefresh {}, &shown).await;
    assert_eq!(got.waits(), WhyWait::Node);
}

/// RED when bytes that are no question cost the leader a round.
#[tokio::test]
async fn what_does_not_read_is_refused_by_the_first_server() {
    let bed = Bed::new();
    let (guest, exporter) = bed.stranger();
    let mut shown = question(&bed, exporter);
    shown.truncate(shown.len() - 1);
    for body in [b"".as_slice(), &shown] {
        let got = bed.ask(&guest, SessionRefresh {}, body).await;
        assert_eq!(got.status(), Status::BadRequest, "{got:?}");
    }
    assert!(bed.desk.around().asked.is_empty());
}
