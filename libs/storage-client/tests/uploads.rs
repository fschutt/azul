//! A pack on its way: what gets lost, what a crash leaves, and how often it is committed.

mod common;

use std::{sync::Arc, time::Duration};

use azlin_client::{
    Client, ClientSettings, Committed, Found, Limits, Lost, NotDone, Resumed, Step, Uploads,
};
use azlin_content::{pack::SealedPack, PackId};
use azlin_contract::native::{Status, Verb};
use azlin_seams::SpaceId;
use azlin_wire::{
    ids::{Again, ObjectName, RepositoryName},
    refuse::{Forbidden, MapStale, Missing, NotFound, RetryAfter, WhyForbidden, WhyWait},
    values::Wait,
};
use azul_testroom::Room;
use common::{
    damage,
    device::settings,
    seal::sealed,
    storage::{some_map, Fate, Storage},
    LIMITS, OTHER_SPACE, SPACE,
};

async fn client(storage: &Storage, folder: &Room) -> Client {
    client_with(storage, folder, None).await
}

async fn client_with(
    storage: &Storage,
    folder: &Room,
    uploads: Option<Arc<dyn Uploads>>,
) -> Client {
    let settings = ClientSettings {
        uploads,
        ..settings(storage, folder)
    };
    let client = Client::start(settings).await.unwrap();
    client.sign_in(Arc::new(storage.person().clone()));
    client
}

/// The answer of a commit gets lost, or the one of the upload before it, or the question itself, or
/// the node cannot say whether it was done. Each time the pack is there once, and it was committed
/// once.
#[tokio::test(flavor = "multi_thread")]
async fn a_lost_answer_is_not_a_second_commit() {
    let node_waits = RetryAfter {
        wait: Wait::new(5).unwrap(),
        why: WhyWait::Node,
    };
    let cases = [
        vec![(Verb::PackCommit, Fate::AnswerLost)],
        vec![(Verb::PackCommit, Fate::QuestionLost)],
        vec![(Verb::PackCommit, Fate::AnswerLost); 4],
        vec![(Verb::PackPut, Fate::AnswerLost)],
        vec![(Verb::PackPut, Fate::QuestionLost)],
        vec![
            (Verb::PackPut, Fate::AnswerLost),
            (Verb::PackCommit, Fate::AnswerLost),
        ],
        vec![(Verb::PackCommit, Fate::Refused(node_waits.into()))],
    ];
    for fates in cases {
        let what = format!("{fates:?}");
        let storage = Storage::start(1);
        for (verb, fate) in fates {
            storage.state().fate(verb, fate);
        }
        let folder = Room::new("client");
        let client = client(&storage, &folder).await;
        let pack = sealed(SPACE, b"a file");
        let (id, bytes) = (pack.id(), pack.bytes().to_vec());
        let stored = client.store(SPACE, pack.clone()).await.unwrap();
        assert_eq!(stored.pack, id);
        assert_eq!(storage.state().commits, [ObjectName::Pack { id }], "{what}");
        // The same call again sends no byte of the pack any more.
        let puts = storage.state().count(Verb::PackPut);
        let there = Committed {
            again: Again::Already,
            ..stored
        };
        assert_eq!(client.store(SPACE, pack).await.unwrap(), there, "{what}");
        assert_eq!(storage.state().count(Verb::PackPut), puts, "{what}");
        assert_eq!(
            client.pack(SPACE, id).await.unwrap(),
            Found::Here(bytes),
            "{what}"
        );
        client.stop().await;
    }
}

/// The pack is committed, the answer gets lost, and the client cannot look for the pack either: no answer
/// comes, or too few servers are there. The look has done nothing, and the commit may have.
#[tokio::test(flavor = "multi_thread")]
async fn after_a_lost_commit_nobody_says_that_nothing_was_done() {
    for of_look in [Fate::QuestionLost, too_few()] {
        let storage = Storage::start(1);
        for _ in 0..LIMITS.attempts {
            let mut state = storage.state();
            state.fate(Verb::PackCommit, Fate::AnswerLost);
            state.fate(Verb::ObjectGet, of_look.clone());
        }
        let folder = Room::new("client");
        let client = client(&storage, &folder).await;
        let pack = sealed(SPACE, b"a file");
        let stored = client.store(SPACE, pack.clone()).await;
        assert_eq!(stored, Err(NotDone::Unknown(Lost::Cut)), "{of_look:?}");

        // Now the storage can be reached again.
        client.store(SPACE, pack).await.unwrap();
        assert_eq!(storage.state().commits.len(), 1);
        client.stop().await;
    }
}

/// Fewer servers are there than have to agree.
fn too_few() -> Fate {
    let wait = Wait::new(5).unwrap();
    let why = WhyWait::TooFew;
    Fate::Refused(RetryAfter { wait, why }.into())
}

/// This device may not read in the space.
fn no_reader() -> Forbidden {
    let why = WhyForbidden::Role;
    Forbidden { why }
}

/// The commit counts, its answer gets lost, and the server is done with the upload when the commit comes a second time: it says that
/// there is none. The look for the pack fails too.
#[tokio::test(flavor = "multi_thread")]
async fn an_upload_that_is_gone_may_have_been_committed() {
    for of_look in [
        Fate::QuestionLost,
        too_few(),
        Fate::Refused(no_reader().into()),
    ] {
        let storage = Storage::start(1);
        let what = Missing::Upload;
        {
            let mut state = storage.state();
            state.fate(Verb::PackCommit, Fate::AnswerLost);
            state.fate(Verb::PackCommit, Fate::Refused(NotFound { what }.into()));
            for _ in 0..LIMITS.attempts {
                state.fate(Verb::ObjectGet, of_look.clone());
            }
        }
        let folder = Room::new("client");
        let client = client(&storage, &folder).await;
        let pack = sealed(SPACE, b"a file");
        let stored = client.store(SPACE, pack.clone()).await;
        assert_eq!(stored, Err(NotDone::Unknown(Lost::Earlier)), "{of_look:?}");

        storage.state().no_more_fates();
        client.store(SPACE, pack).await.unwrap();
        assert_eq!(storage.state().commits.len(), 1, "{of_look:?}");
        client.stop().await;
    }
}

/// No answer comes to the commit, and the look is refused. The refusal is about the look.
#[tokio::test(flavor = "multi_thread")]
async fn a_refused_look_says_nothing_of_the_commit() {
    let storage = Storage::start(1);
    {
        let mut state = storage.state();
        for _ in 0..LIMITS.attempts {
            state.fate(Verb::PackCommit, Fate::AnswerLost);
        }
        state.fate(Verb::ObjectGet, Fate::Refused(no_reader().into()));
    }
    let folder = Room::new("client");
    let client = client(&storage, &folder).await;
    let stored = client.store(SPACE, sealed(SPACE, b"a file")).await;
    assert_eq!(stored, Err(NotDone::Unknown(Lost::Cut)));
    assert_eq!(storage.state().commits.len(), 1);
    client.stop().await;
}

/// The program dies in the moment in which this step stands on the disk, and before anything else
/// is done.
struct DiesAt(Step);

impl Uploads for DiesAt {
    fn step(&self, _: SpaceId, _: PackId, step: Step) {
        assert!(
            step != self.0,
            "the program ends here, as this test wants it"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn after_a_crash_at_any_step_the_upload_goes_on_where_it_was() {
    for (step, bytes_are_needed) in [
        (Step::Begun, true),
        (Step::Sent, false),
        (Step::Committed, false),
    ] {
        let storage = Storage::start(1);
        let folder = Room::new("client");
        let pack = sealed(SPACE, b"a file");
        let id = pack.id();
        let dying = client_with(&storage, &folder, Some(Arc::new(DiesAt(step)))).await;
        assert_eq!(
            dying.store(SPACE, pack.clone()).await.unwrap_err(),
            NotDone::Stopped
        );
        dying.stop().await;

        let next = client(&storage, &folder).await;
        assert_eq!(next.resume(OTHER_SPACE).await.unwrap(), []);
        let resumed = next.resume(SPACE).await.unwrap();
        if bytes_are_needed {
            assert_eq!(resumed, [Resumed::Missing(id)], "{step:?}");
            next.store(SPACE, pack).await.unwrap();
        } else {
            let there = matches!(resumed.as_slice(), [Resumed::Committed(Committed { pack, .. })] if *pack == id);
            assert!(there, "{step:?}: {resumed:?}");
        }
        assert_eq!(
            storage.state().commits,
            [ObjectName::Pack { id }],
            "{step:?}"
        );
        // The caller has a head that names it. After that nothing is left to go on with.
        next.settle(SPACE, &[id]).await.unwrap();
        assert_eq!(next.resume(SPACE).await.unwrap(), []);
        next.stop().await;
    }
}

/// The program ends when the bytes are on a node, and says which node that is.
async fn ends_after_the_put(storage: &Storage, folder: &Room, pack: &SealedPack) -> usize {
    let dying = client_with(storage, folder, Some(Arc::new(DiesAt(Step::Sent)))).await;
    assert_eq!(
        dying.store(SPACE, pack.clone()).await.unwrap_err(),
        NotDone::Stopped
    );
    dying.stop().await;
    let state = storage.state();
    let mut asked = state.asked.iter();
    asked.find(|(_, verb)| *verb == Verb::PackPut).unwrap().0
}

/// The next start of the program. It does not wait long for a node that is gone.
async fn after_the_restart(storage: &Storage, folder: &Room) -> Client {
    let settings = ClientSettings {
        limits: Limits {
            connect: Duration::from_secs(2),
            ..LIMITS
        },
        ..settings(storage, folder)
    };
    let client = Client::start(settings).await.unwrap();
    client.sign_in(Arc::new(storage.person().clone()));
    client
}

/// Whether the commit was sent before the program ended does not stand in the note. After the start
/// neither the commit nor the look for the pack brings an answer.
#[tokio::test(flavor = "multi_thread")]
async fn after_a_restart_an_upload_may_have_been_committed_before() {
    for the_node_is_gone in [true, false] {
        let storage = Storage::start(2);
        let folder = Room::new("client");
        let pack = sealed(SPACE, b"a file");
        let node = ends_after_the_put(&storage, &folder, &pack).await;
        storage.state().leader = 1 - node;
        if the_node_is_gone {
            storage.kill(node);
        }
        for _ in 0..LIMITS.attempts {
            let mut state = storage.state();
            state.fate(Verb::PackCommit, too_few());
            state.fate(Verb::ObjectGet, too_few());
        }

        let next = after_the_restart(&storage, &folder).await;
        let what = if the_node_is_gone { "gone" } else { "there" };
        let earlier = NotDone::Unknown(Lost::Earlier);
        let stored = next.store(SPACE, pack.clone()).await;
        assert_eq!(stored, Err(earlier), "the node is {what}");

        storage.state().no_more_fates();
        next.store(SPACE, pack).await.unwrap();
        assert_eq!(storage.state().commits.len(), 1, "the node is {what}");
        next.stop().await;
    }
}

/// After the start the node wants the commit under a newer map, and no answer comes to the question for
/// that map. That question only reads, but the pack may have been committed before the program ended.
#[tokio::test(flavor = "multi_thread")]
async fn a_map_that_does_not_come_says_nothing_of_an_older_commit() {
    let storage = Storage::start(1);
    let folder = Room::new("client");
    let pack = sealed(SPACE, b"a file");
    ends_after_the_put(&storage, &folder, &pack).await;
    let map = some_map(2);
    {
        let mut state = storage.state();
        state.fate(Verb::PackCommit, Fate::Refused(MapStale { map }.into()));
        for _ in 0..LIMITS.attempts {
            state.fate(Verb::MapGet, Fate::QuestionLost);
            state.fate(Verb::ObjectGet, too_few());
        }
    }

    let next = after_the_restart(&storage, &folder).await;
    let stored = next.store(SPACE, pack.clone()).await;
    assert_eq!(stored, Err(NotDone::Unknown(Lost::Earlier)));

    storage.state().no_more_fates();
    next.store(SPACE, pack).await.unwrap();
    assert_eq!(storage.state().commits.len(), 1);
    next.stop().await;
}

/// The node with the bytes does not answer, or it was taken out of the storage, and the others refuse
/// this device. That stays so at each call until a person does something, so he hears the reason.
#[tokio::test(flavor = "multi_thread")]
async fn after_a_restart_a_person_hears_why_he_is_refused() {
    for was_taken_out in [false, true] {
        let storage = Storage::start(2);
        let folder = Room::new("client");
        let pack = sealed(SPACE, b"a file");
        let node = ends_after_the_put(&storage, &folder, &pack).await;
        storage.state().leader = 1 - node;
        let next = after_the_restart(&storage, &folder).await;
        if was_taken_out {
            storage.state().taken_out.insert(node);
            storage.publish_map(2);
            // The first node that it asks names the newer map.
            next.ping().await.unwrap();
        } else {
            storage.kill(node);
        }
        let refused = Fate::Refused(no_reader().into());
        storage.state().fate(Verb::ObjectGet, refused);

        let stored = next.store(SPACE, pack).await;
        let what = if was_taken_out { "taken out" } else { "silent" };
        let Err(NotDone::Refused(why)) = stored else {
            panic!("the node is {what}: {stored:?}");
        };
        assert_eq!(why.to_show(), &no_reader().into(), "the node is {what}");
        next.stop().await;
    }
}

/// The first commit of a pack finds too few servers. Nothing was done, and the caller hears that. The
/// node keeps the bytes, so the next call only commits them.
#[tokio::test(flavor = "multi_thread")]
async fn a_first_commit_with_too_few_servers_has_done_nothing() {
    let storage = Storage::start(1);
    for _ in 0..LIMITS.attempts {
        storage.state().fate(Verb::PackCommit, too_few());
    }
    let folder = Room::new("client");
    let client = client(&storage, &folder).await;
    let pack = sealed(SPACE, b"a file");
    let stored = client.store(SPACE, pack.clone()).await;
    assert!(matches!(stored, Err(NotDone::Later { .. })), "{stored:?}");
    client.store(SPACE, pack).await.unwrap();
    assert_eq!(storage.state().count(Verb::PackPut), 1);
    assert_eq!(storage.state().commits.len(), 1);
    client.stop().await;
}

/// Between a crash and the next start the node threw the upload away. The bytes go out again.
#[tokio::test(flavor = "multi_thread")]
async fn an_upload_that_the_node_forgot_is_sent_again() {
    let storage = Storage::start(1);
    let folder = Room::new("client");
    let pack = sealed(SPACE, b"a file");
    let id = pack.id();
    let dying = client_with(&storage, &folder, Some(Arc::new(DiesAt(Step::Sent)))).await;
    assert_eq!(
        dying.store(SPACE, pack.clone()).await.unwrap_err(),
        NotDone::Stopped
    );
    dying.stop().await;
    storage.state().forget_uploads();

    let next = client(&storage, &folder).await;
    assert_eq!(next.resume(SPACE).await.unwrap(), [Resumed::Missing(id)]);
    next.store(SPACE, pack).await.unwrap();
    assert_eq!(storage.state().commits, [ObjectName::Pack { id }]);
    next.stop().await;
}

/// The disk has damaged the note of an upload. It says nothing any more, and the storage is asked. It has the pack, and a look brings no
/// receipts for it.
#[tokio::test(flavor = "multi_thread")]
async fn a_damaged_note_costs_a_question_and_no_second_commit() {
    let storage = Storage::start(1);
    let folder = Room::new("client");
    let client = client(&storage, &folder).await;
    let pack = sealed(SPACE, b"a file");
    let id = pack.id();
    let stored = client.store(SPACE, pack.clone()).await.unwrap();
    damage(folder.path(), "upload-");
    assert_eq!(client.resume(SPACE).await.unwrap(), [Resumed::Missing(id)]);
    let found = client.store(SPACE, pack).await.unwrap();
    assert_eq!((found.object, found.again), (stored.object, Again::Already));
    assert!(stored.stored.is_ok() && found.stored.is_err());
    let state = storage.state();
    assert_eq!((state.count(Verb::PackPut), state.commits.len()), (1, 1));
    drop(state);
    client.stop().await;
}

fn pack_named(pack: &SealedPack) -> ObjectName {
    ObjectName::Pack { id: pack.id() }
}

/// Four parts of a program store the same pack at the same moment.
#[tokio::test(flavor = "multi_thread")]
async fn the_same_pack_at_the_same_time_goes_out_once() {
    let storage = Storage::start(1);
    let folder = Room::new("client");
    let client = client(&storage, &folder).await;
    let pack = sealed(SPACE, b"a file");
    let store = || client.store(SPACE, pack.clone());
    let (a, b, c, d) = tokio::join!(store(), store(), store(), store());
    let all = [a, b, c, d].map(Result::unwrap);
    let new = all.iter().filter(|one| one.again == Again::Now);
    assert_eq!(new.count(), 1);
    let is_there = |one: &Committed| one.object.name == pack_named(&pack) && one.stored.is_ok();
    assert!(all.iter().all(is_there), "{all:?}");
    assert_eq!(storage.state().count(Verb::PackPut), 1);
    client.stop().await;
}

/// An entry of the log lies under a name. Other bytes under the same name are refused and do not
/// take its place.
#[tokio::test(flavor = "multi_thread")]
async fn a_name_that_is_taken_keeps_its_bytes() {
    let storage = Storage::start(1);
    let folder = Room::new("client");
    let client = client(&storage, &folder).await;
    let name = RepositoryName::parse("log/1").unwrap();
    let first = sealed(SPACE, b"the first one");
    let bytes = first.bytes().to_vec();
    client
        .store_object(SPACE, name.clone(), first)
        .await
        .unwrap();
    let second = client
        .store_object(SPACE, name.clone(), sealed(SPACE, b"another one"))
        .await;
    match second.unwrap_err() {
        NotDone::Refused(why) => assert_eq!(why.to_show().status(), Status::Conflict),
        other => panic!("{other:?}"),
    }
    let object = ObjectName::Repository { name };
    match client.part(SPACE, object, 0, 1 << 20).await.unwrap() {
        Found::Here(part) => assert_eq!(part.bytes, bytes),
        Found::NotThere => panic!("it is gone"),
    }
    client.stop().await;
}

/// Device A has committed a pack a moment ago. Device B asks a node that has not come as far. "Not
/// there" would mean a lost file to the program, so the node names the one that leads.
#[tokio::test(flavor = "multi_thread")]
async fn a_pack_that_a_late_node_does_not_know_is_there() {
    let storage = Storage::start(3);
    let folder = Room::new("client");
    let pack = sealed(SPACE, b"a file");
    let (id, bytes) = (pack.id(), pack.bytes().to_vec());
    let client = client(&storage, &folder).await;
    client.store(SPACE, pack).await.unwrap();
    let asked = last_asked(&storage);
    {
        let mut state = storage.state();
        state.leader = (asked + 1) % 3;
        state.late.insert(asked);
    }
    assert_eq!(client.pack(SPACE, id).await.unwrap(), Found::Here(bytes));
    assert_eq!(last_asked(&storage), storage.state().leader);
    let unknown = sealed(SPACE, b"another file").id();
    assert_eq!(client.pack(SPACE, unknown).await.unwrap(), Found::NotThere);
    client.stop().await;
}

fn last_asked(storage: &Storage) -> usize {
    storage.state().asked.last().expect("a question").0
}

/// One of two servers hides a pack and says that it is not there. Its word alone does not count while
/// there is another one to ask. That one has the pack.
#[tokio::test(flavor = "multi_thread")]
async fn one_server_alone_does_not_hide_a_pack() {
    let not_there = || {
        let what = Missing::Object;
        Fate::Refused(NotFound { what }.into())
    };
    for (nodes, is_hidden) in [(2, false), (1, true)] {
        let storage = Storage::start(nodes);
        let folder = Room::new("client");
        let client = client(&storage, &folder).await;
        let pack = sealed(SPACE, b"a file");
        let (id, bytes) = (pack.id(), pack.bytes().to_vec());
        client.store(SPACE, pack).await.unwrap();
        storage.state().fate(Verb::ObjectGet, not_there());
        let expected = if is_hidden {
            // There is nobody else.
            Found::NotThere
        } else {
            Found::Here(bytes)
        };
        assert_eq!(client.pack(SPACE, id).await.unwrap(), expected);

        // What is on no server is not there, and each of them was asked once.
        let name = ObjectName::Pack { id };
        storage.state().objects.remove(&(SPACE, name)).unwrap();
        let before = storage.state().count(Verb::ObjectGet);
        assert_eq!(client.pack(SPACE, id).await.unwrap(), Found::NotThere);
        assert_eq!(storage.state().count(Verb::ObjectGet) - before, nodes);
    }
}

/// Somebody gives an upload up. The node throws away what it has, and nothing is left here that a
/// later start would go on with.
#[tokio::test(flavor = "multi_thread")]
async fn an_upload_that_was_given_up_is_nowhere() {
    let storage = Storage::start(1);
    let folder = Room::new("client");
    let pack = sealed(SPACE, b"a file");
    let id = pack.id();
    let dying = client_with(&storage, &folder, Some(Arc::new(DiesAt(Step::Sent)))).await;
    assert_eq!(
        dying.store(SPACE, pack).await.unwrap_err(),
        NotDone::Stopped
    );
    dying.stop().await;

    let next = client(&storage, &folder).await;
    next.cancel(SPACE, id).await.unwrap();
    assert_eq!(next.resume(SPACE).await.unwrap(), []);
    assert_eq!(storage.state().open_uploads(), 0);
    assert_eq!(storage.state().commits, []);
    next.stop().await;
}

/// The server that has the bytes of an upload is taken out of the storage. Nobody can ask it any more,
/// so whoever gives the upload up is done with it.
#[tokio::test(flavor = "multi_thread")]
async fn an_upload_on_a_server_that_was_taken_out_can_be_given_up() {
    let storage = Storage::start(2);
    let folder = Room::new("client");
    let pack = sealed(SPACE, b"a file");
    let id = pack.id();
    let dying = client_with(&storage, &folder, Some(Arc::new(DiesAt(Step::Sent)))).await;
    assert_eq!(
        dying.store(SPACE, pack).await.unwrap_err(),
        NotDone::Stopped
    );
    dying.stop().await;
    let of_the_upload = {
        let state = storage.state();
        let mut asked = state.asked.iter();
        asked.find(|(_, verb)| *verb == Verb::PackPut).unwrap().0
    };
    storage.state().taken_out.insert(of_the_upload);
    storage.publish_map(2);

    let next = client(&storage, &folder).await;
    // The first node that it asks names the newer map.
    next.ping().await.unwrap();
    next.cancel(SPACE, id).await.unwrap();
    assert_eq!(next.resume(SPACE).await.unwrap(), []);
    next.stop().await;
}
