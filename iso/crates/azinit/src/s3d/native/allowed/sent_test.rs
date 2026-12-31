//! A tenant has sent the picture of a meter, and it stands behind a link. What the leader says to a piece says the test.

use std::sync::Arc;

use azlin_creds::{GrantClaims, Holder, Scope, Scopes};
use azlin_proto::contract4::native::Status;
use azlin_regbase::{DropId, MemberId, PolicyEpoch};
use azlin_registry::check::link_ref;
use azlin_registry::dispatch::requests::RequestsReply;
use azlin_registry::said::Said;
use azlin_registry::share_rows::{LinkNow, ShareFact};
use azlin_wire::refuse::{Forbidden, Refusal, WhyForbidden};
use azlin_wire::values::{CredentialBytes, ReadBytes, Setting, Switch};
use azlin_wire::verbs::{Audience, HelloBody, HowMuch, ObjectGet, Proof};

use super::*;
use crate::s3d::meta::registry::visitors::tests::link as example;
use crate::s3d::native::guests::tests::PHOTOS;
use crate::s3d::native::requests::tests::{sealed, Office, METERS};
use crate::s3d::native::session::Guest;
use crate::s3d::native::test_bed::{Desk, Fault, Got};

/// The member in the credential of a link.
const NOBODY: MemberId = MemberId::from_bytes([0; 16]);

fn picture() -> ObjectName {
    ObjectName::Drop {
        request: METERS,
        drop: DropId::from_bytes([1; 16]),
    }
}

/// The picture, whoever has the credential of the link, and the desk of the leader.
struct Shown {
    office: Office,
    visitor: Guest,
    bytes: Vec<u8>,
}

impl Shown {
    async fn new(once: Switch) -> Shown {
        let (office, bytes) = (Office::new().await, sealed(5_000));
        office.leader_says(RequestsReply::Taken);
        office.stranger_sends(1, &bytes).await;
        let row = example(1, Audience::Anyone, Setting::Unset);
        let mut what = row.what.clone().into_header();
        (what.space, what.manifest) = (PHOTOS, picture());
        what.options.one_time = once;
        let link = link_ref(&what.link);
        office.share(ShareFact::Link(LinkNow {
            what: Said::new(what).expect("a short header"),
            ..row
        }));
        {
            let mut around = office.bed.desk.around();
            let yes = around.strangers.clone().expect("everybody may ask");
            around.rights.insert(NOBODY, yes);
        }
        let claims = GrantClaims {
            member: NOBODY,
            policy_epoch: PolicyEpoch::new(1),
            scopes: Some(Scopes::new(vec![Scope::LinkRead { link }]).expect("one scope")),
            holder: Holder::WhoeverHasIt,
            place: office.company.place(),
            ..office
                .bed
                .authority
                .device(office.company.account())
                .claims()
        };
        let shows = HelloBody {
            credential: CredentialBytes::new(office.bed.authority.sign(claims))
                .expect("a credential"),
            proof: Proof::None,
        };
        let (visitor, _) = office.bed.stranger();
        let (got, _) = office.bed.hello(&visitor, &shows).await;
        assert_eq!(got.status(), Status::Ok, "{got:?}");
        Shown {
            office,
            visitor,
            bytes,
        }
    }

    fn desk(&self) -> &Arc<Desk> {
        &self.office.bed.desk
    }

    fn leader_says(&self, said: Visited) {
        self.desk().around().visited = said;
    }

    async fn asks(&self) -> Got {
        let ask = ObjectGet {
            space: PHOTOS,
            object: picture().into(),
            from: ReadBytes::new(0).expect("a small number"),
            much: HowMuch::ToTheEnd,
        };
        self.office.bed.ask(&self.visitor, ask, b"").await
    }

    fn known(&self) -> Known {
        self.visitor
            .session()
            .expect("he has shown it")
            .known
            .clone()
    }

    /// What a server says to the leader when the bytes from `from` up to `to` go out.
    fn says(&self, (from, to): (u64, u64), whole: u64) -> AskedVisit {
        let piece = Piece {
            object: picture(),
            from: ByteCount::new(from),
            to: ByteCount::new(to),
            whole: ByteCount::new(whole),
        };
        AskedVisit::sent(&piece, &self.known())
    }

    /// Waits until the leader has heard so much, and gives it.
    async fn heard(&self, count: usize) -> Vec<AskedVisit> {
        let come = async {
            while self.desk().around().visits.len() < count {
                sleep(Duration::from_millis(5)).await;
            }
        };
        timeout(Duration::from_secs(60), come)
            .await
            .expect("the leader hears of it");
        self.desk().around().visits.clone()
    }

    /// A file of `whole` bytes on its way.
    fn way(&self, when: Told, whole: u64) -> Way<Arc<Desk>> {
        Way {
            free: Free::new(Arc::clone(self.desk())),
            known: Box::new(self.known()),
            limit: Duration::from_secs(5),
            object: picture(),
            whole,
            when,
            told: 0,
            at: 0,
            to: whole,
        }
    }
}

/// A file that the disks give in three pieces of this length.
async fn three_pieces(length: usize) -> mpsc::Receiver<Read> {
    let (disks, pieces) = mpsc::channel(3);
    let piece = Bytes::from(vec![0; length]);
    for _ in 0..3 {
        let piece = Ok(piece.clone());
        disks.send(piece).await.expect("there is room");
    }
    pieces
}

/// The lengths of the pieces that came, and whether the file came to its end.
async fn came(mut rest: mpsc::Receiver<Read>) -> (Vec<usize>, bool) {
    let mut lengths = Vec::new();
    while let Some(piece) = rest.recv().await {
        match piece {
            Ok(piece) => lengths.push(piece.len()),
            Err(_) => return (lengths, false),
        }
    }
    (lengths, true)
}

async fn goes(way: Way<Arc<Desk>>, mut pieces: mpsc::Receiver<Read>) -> (Vec<usize>, bool) {
    let (out, rest) = mpsc::channel(1);
    let first = pieces.recv().await;
    tokio::spawn(way.pass(first, pieces, out));
    came(rest).await
}

/// RED when somebody whose link has no download left gets the file, or the first half of it instead of a word.
#[tokio::test]
async fn a_small_file_waits_for_the_word_of_the_leader() {
    let shown = Shown::new(Switch::On).await;
    shown.leader_says(Visited::NoMore);
    let no: Refusal = Forbidden {
        why: WhyForbidden::Role,
    }
    .into();
    assert_eq!(shown.asks().await.refused(), no);

    shown.leader_says(Visited::GoesOn);
    let got = shown.asks().await;
    assert!(got.whole && got.body == shown.bytes);
    let whole = shown.bytes.len() as u64;
    let told = shown.says((0, whole), whole);
    assert!(shown.heard(2).await == [told.clone(), told]);
}

/// RED when a picture on a page does not come because the servers choose a new leader.
#[tokio::test]
async fn a_link_without_a_limit_needs_no_leader() {
    let shown = Shown::new(Switch::Off).await;
    let got = shown.asks().await;
    assert!(got.whole && got.body == shown.bytes);
    assert_eq!(shown.heard(1).await.len(), 1);

    let way = shown.way(Told::After, 30);
    shown.desk().around().fault = Some(Fault::NoLeader);
    assert_eq!(goes(way, three_pieces(10).await).await, (vec![10; 3], true));
}

/// RED when the last piece of a file goes out before the download is written down.
#[tokio::test]
async fn the_end_of_a_file_stays_here_when_nobody_counts_it() {
    let shown = Shown::new(Switch::On).await;
    for said in [Visited::NoMore, Visited::NotNow] {
        shown.leader_says(said);
        let way = shown.way(Told::Before, 30);
        let went = goes(way, three_pieces(10).await).await;
        assert_eq!(went, (vec![10; 2], false));
    }
    let told = shown.says((0, 30), 30);
    assert!(shown.heard(2).await == [told.clone(), told]);
}

/// Somebody reads all but the end of a file and hangs up, again and again. RED when that costs the link nothing.
#[tokio::test]
async fn what_went_out_counts_also_when_he_leaves() {
    let shown = Shown::new(Switch::On).await;
    shown.leader_says(Visited::GoesOn);
    let (out, mut rest) = mpsc::channel(1);
    let mut pieces = three_pieces(10).await;
    let first = pieces.recv().await;
    let going = tokio::spawn(shown.way(Told::Before, 40).pass(first, pieces, out));
    assert!(matches!(rest.recv().await, Some(Ok(_))));
    drop(rest);
    going.await.expect("it came to its end");
    let heard = shown.heard(1).await;
    // the second piece may have been on its way already
    let one_of = [shown.says((0, 10), 40), shown.says((0, 20), 40)];
    assert!(heard.len() == 1 && one_of.contains(&heard[0]));
}

/// The maker ends the link while somebody reads a large file. RED when he gets the rest of it.
#[tokio::test]
async fn a_large_file_stops_when_its_link_is_ended() {
    let shown = Shown::new(Switch::Off).await;
    shown.leader_says(Visited::NoMore);
    let piece = usize::try_from(TOLD_AFTER).expect("a small number") / 2 + 1;
    let whole = 3 * piece as u64;
    let way = shown.way(Told::After, whole);
    let went = goes(way, three_pieces(piece).await).await;
    assert_eq!(went, (vec![piece; 2], false));
    let told = shown.says((0, 2 * piece as u64), whole);
    assert!(shown.heard(1).await == [told]);
}

/// RED when the counts of a quiet link stay in the memory of the leader until somebody else comes.
#[tokio::test]
async fn a_server_comes_back_for_what_waits() {
    let shown = Shown::new(Switch::Off).await;
    shown.leader_says(Visited::Later { seconds: 0 });
    let way = shown.way(Told::After, 30);
    assert_eq!(goes(way, three_pieces(10).await).await, (vec![10; 3], true));
    let heard = shown.heard(2).await;
    let known = shown.known();
    assert!(
        heard
            == [
                shown.says((0, 30), 30),
                AskedVisit::write_what_waits(&known)
            ]
    );
}
