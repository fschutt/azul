use azlin_proto::admin_doc::RestoreReport;
use azlin_proto::raft::{QuotaCheck, RaftRequest, RaftResponse, StoredBytes};
use azlin_registry::restore::coming::ComesBack;
use azlin_registry::sync_rows::Gone;
use azlin_wire::ids::Named;

use super::super::tests::{client, dav_server, payload, snapshot_of, Mem, Shared};
use super::super::{
    object_path, restore_with, round, sidecar_path, snapshot_path, BeganWith, CopyState, DavClient,
    RestoreOptions,
};
use super::*;
use crate::s3d::meta::db::moves::{give_up, hide};
use crate::s3d::restore::bed::{
    at, lies_there, object, pack, part, place, rows_are_back, says, ALICE, BOB,
};

const MONDAY: i64 = 1_800_000_000;

/// A file of an account.
struct Its {
    account: AccountId,
    file: Named,
    bytes: Vec<u8>,
}

fn a_pack(account: AccountId, seed: &str) -> Its {
    let bytes = payload(seed, 2_000);
    let file = pack(&bytes);
    Its {
        account,
        file,
        bytes,
    }
}

fn a_part(account: AccountId, name: &str) -> Its {
    let bytes = payload(name, 300);
    let file = part(name, &bytes);
    Its {
        account,
        file,
        bytes,
    }
}

/// The storage before the fire, its copy, and the folder of the test.
struct Before {
    storage: Mem,
    copy: DavClient,
    provider: Shared,
    folder: tempfile::TempDir,
}

/// These files are in the storage and in its copy.
async fn copied(files: &[&Its]) -> Before {
    let (url, provider) = dav_server().await;
    let copy = client(&url).with_limits_div(1_000);
    let storage = Mem::new();
    for its in files {
        takes(&storage, its);
    }
    let mut state = CopyState::default();
    round(&storage, &copy, &mut state, 200).await.unwrap();
    Before {
        storage,
        copy,
        provider,
        folder: tempfile::tempdir().unwrap(),
    }
}

/// The storage takes a file.
fn takes(storage: &Mem, its: &Its) {
    let place = place(its.account, &its.file);
    let said = storage.apply(RaftRequest::Put {
        bucket: place.bucket().as_str().into(),
        key: place.key().into(),
        meta: object(&its.file, its.bytes.len()),
        if_match: None,
        if_none_match_any: true,
        quota: QuotaCheck::Enforce(StoredBytes(u64::MAX)),
    });
    let RaftResponse::Written { version, .. } = said else {
        panic!("{said:?}");
    };
    let mut bytes = storage.bytes.lock().unwrap();
    bytes.insert(version, its.bytes.clone());
}

impl Before {
    /// The newest snapshot, which the restore reads. The answer is its number.
    async fn snapshot(&self) -> u64 {
        snapshot_of(
            &self.storage,
            &self.copy,
            self.folder.path(),
            "snap.db",
            300,
        )
        .await
    }

    /// The rows of the new storage came from the snapshot with this number.
    async fn restore_of(&self, new: &Mem, index: u64) -> Result<RestoreReport, String> {
        let began_with = BeganWith {
            directory: String::new(),
            index,
        };
        let options = RestoreOptions {
            began_with: Some(&began_with),
            ..RestoreOptions::default()
        };
        let folder = self.folder.path();
        restore_with(new, &self.copy, None, options, folder, &|_| {}).await
    }

    async fn restore(&self, new: &Mem, accept_lost_files: bool) -> Result<RestoreReport, String> {
        let options = RestoreOptions {
            accept_lost_files,
            ..RestoreOptions::default()
        };
        let folder = self.folder.path();
        restore_with(new, &self.copy, None, options, folder, &|_| {}).await
    }
}

/// A new storage whose rows are back. `said`: the files about which they say more than that they are there.
fn rows_of(people: &[AccountId], said: &[(&Its, Gone)]) -> Mem {
    let new = Mem::new();
    for account in people {
        let its = said.iter().filter(|(its, _)| its.account == *account);
        let its: Vec<(&Named, Gone)> = its.map(|(its, gone)| (&its.file, *gone)).collect();
        rows_are_back(&new.db.lock().unwrap(), *account, &its);
    }
    new
}

fn says_of(storage: &Mem, account: AccountId) -> ComesBack {
    says(&storage.db.lock().unwrap(), account)
}

/// Since when a file is hidden, `Some(None)` when everybody sees it, `None` when it is not there.
fn seen(storage: &Mem, its: &Its) -> Option<Option<i64>> {
    let there = lies_there(&storage.db.lock().unwrap(), its.account, &its.file);
    there.map(|there| there.deleted_at)
}

/// Four pictures of Alice when the building burns down: one is in her folder, she deleted one on Monday, one she erased on Tuesday, and one on
/// Thursday, after the last copy. RED when the deleted one is lost, or when one of the other two is there again.
#[tokio::test]
async fn a_deleted_file_can_be_brought_back_after_a_restore_and_an_erased_one_does_not_come_back() {
    let [there, deleted, erased, erased_later] =
        ["there", "deleted", "erased", "later"].map(|seed| a_pack(ALICE, seed));
    let index = a_part(ALICE, "config");
    let before = copied(&[&there, &deleted, &erased, &erased_later, &index]).await;
    {
        let db = before.storage.db.lock().unwrap();
        for its in [&deleted, &erased] {
            let place = place(ALICE, &its.file);
            hide(&db.conn, place.bucket().as_str(), place.key(), MONDAY).unwrap();
        }
        let place = place(ALICE, &erased.file);
        give_up(&db.conn, place.bucket().as_str(), place.key()).unwrap();
    }
    before.snapshot().await;

    let since = at(u64::try_from(MONDAY).unwrap());
    let until = at(u64::try_from(MONDAY).unwrap() + 30 * 86_400);
    let gone = Gone::Erased { at: since };
    let said = [
        (&deleted, Gone::Hidden { since, until }),
        (&erased, gone),
        (&erased_later, gone),
    ];
    let new = rows_of(&[ALICE], &said);
    assert_eq!(says_of(&new, ALICE), ComesBack::StillComing);
    let report = before.restore(&new, false).await.unwrap();
    assert_eq!((report.done, report.kept), (3, 1), "{report:?}");
    assert_eq!(seen(&new, &there), Some(None));
    assert_eq!(seen(&new, &index), Some(None));
    assert_eq!(seen(&new, &deleted), Some(Some(MONDAY)));
    assert_eq!(seen(&new, &erased), None);
    assert_eq!(seen(&new, &erased_later), None);
    assert_eq!(says_of(&new, ALICE), ComesBack::Whole);
}

/// A program with a fault deleted one picture on Monday and erased another one, and the operator goes back to the snapshot of Sunday. RED when the
/// newest snapshot says what was deleted: Alice would see both names, and nobody could open the pictures.
#[tokio::test]
async fn what_was_deleted_after_the_snapshot_of_the_rows_is_there_again() {
    let [deleted, erased, later] = ["deleted", "erased", "later"].map(|seed| a_pack(ALICE, seed));
    let before = copied(&[&deleted, &erased]).await;
    let sunday = before.snapshot().await;
    {
        let db = before.storage.db.lock().unwrap();
        for its in [&deleted, &erased] {
            let place = place(ALICE, &its.file);
            hide(&db.conn, place.bucket().as_str(), place.key(), MONDAY).unwrap();
        }
        let place = place(ALICE, &erased.file);
        give_up(&db.conn, place.bucket().as_str(), place.key()).unwrap();
    }
    takes(&before.storage, &later);
    let monday = before.snapshot().await;
    assert!(sunday < monday);

    let of_sunday = rows_of(&[ALICE], &[]);
    let report = before.restore_of(&of_sunday, sunday).await.unwrap();
    assert_eq!(seen(&of_sunday, &deleted), Some(None));
    assert_eq!(seen(&of_sunday, &erased), Some(None));
    let line = report.passes().unwrap();
    assert!(line.contains("1970-01-01T00:05:00Z"), "{line}");

    let since = at(u64::try_from(MONDAY).unwrap());
    let until = at(u64::try_from(MONDAY).unwrap() + 30 * 86_400);
    let said = [
        (&deleted, Gone::Hidden { since, until }),
        (&erased, Gone::Erased { at: since }),
    ];
    let of_monday = rows_of(&[ALICE], &said);
    before.restore_of(&of_monday, monday).await.unwrap();
    assert_eq!(seen(&of_monday, &deleted), Some(Some(MONDAY)));
    assert_eq!(seen(&of_monday, &erased), None);

    // Half of that snapshot went since. No other one fits the rows of Sunday.
    let half = format!("/copy/{}", sidecar_path(&snapshot_path(sunday)));
    let lost = before.provider.lock().unwrap().files.remove(&half);
    assert!(lost.is_some());
    let new = rows_of(&[ALICE], &[]);
    let why = before.restore_of(&new, sunday).await.unwrap_err();
    assert!(
        why.contains("the storage began with this snapshot"),
        "{why}"
    );
    assert_eq!(seen(&new, &deleted), None);
}

/// Bob has a hundred times more than Alice. RED when he waits for all her contents before he sees his own folders.
#[tokio::test]
async fn everybody_sees_the_folders_before_the_first_content_comes() {
    let files = [ALICE, BOB].map(|account| {
        let name = format!("{account} content");
        [
            a_pack(account, &name),
            a_part(account, "config"),
            a_part(account, "keys"),
        ]
    });
    let files: Vec<&Its> = files.iter().flatten().collect();
    let before = copied(&files).await;
    before.snapshot().await;
    let new = rows_of(&[ALICE, BOB], &[]);
    let report = before.restore(&new, false).await.unwrap();
    assert_eq!((report.done, report.total), (6, 6), "{report:?}");
    let wrote = new.wrote.lock().unwrap();
    let (lists, contents) = wrote.split_at(4);
    assert!(
        lists.iter().all(|key| key.contains("/.azlin/meta/")),
        "{wrote:?}"
    );
    assert!(contents.iter().all(|key| key.contains("/p/")), "{wrote:?}");
}

/// The provider does not give one picture of Alice out. RED when a server says that it is gone, although the next restore can bring it, or when
/// Bob has to wait for it as well.
#[tokio::test]
async fn a_file_that_did_not_come_keeps_only_its_own_people_waiting() {
    let hers = a_pack(ALICE, "hers");
    let his = a_pack(BOB, "his");
    let before = copied(&[&hers, &his]).await;
    before.snapshot().await;
    let lost = {
        let provider = before.provider.lock().unwrap();
        let place = place(ALICE, &hers.file);
        let path = object_path(place.bucket().as_str(), place.key(), 1);
        let path = format!("/copy/{path}");
        assert!(provider.files.contains_key(&path), "{path}");
        path
    };
    let answers = |answer: Option<(u16, u32)>| {
        let mut provider = before.provider.lock().unwrap();
        provider.fail_get.remove(&lost);
        provider
            .fail_get
            .extend(answer.map(|answer| (lost.clone(), answer)));
    };
    answers(Some((503, u32::MAX)));
    let new = rows_of(&[ALICE, BOB], &[]);
    let report = before.restore(&new, false).await.unwrap();
    assert_eq!(report.done, 1, "{report:?}");
    assert!(report.passes().is_err());
    assert_eq!(says_of(&new, ALICE), ComesBack::StillComing);
    assert_eq!(says_of(&new, BOB), ComesBack::Whole);

    // The operator gives the picture up. From now on a server can say that it is gone.
    let given_up = rows_of(&[ALICE, BOB], &[]);
    before.restore(&given_up, true).await.unwrap();
    assert_eq!(says_of(&given_up, ALICE), ComesBack::Whole);
    assert_eq!(seen(&given_up, &hers), None);

    // Or he runs the restore once more when the provider answers again.
    answers(None);
    let report = before.restore(&new, false).await.unwrap();
    assert_eq!((report.done, report.kept), (1, 1), "{report:?}");
    assert_eq!(says_of(&new, ALICE), ComesBack::Whole);
    assert_eq!(seen(&new, &hers), Some(None));
}

/// Another server took the lead over. The entries of this one do not count as those of a restore any more. RED when the restore calls itself done.
#[tokio::test]
async fn a_server_that_does_not_lead_any_more_ends_the_restore() {
    let (hers, index) = (a_pack(ALICE, "hers"), a_part(ALICE, "config"));
    let before = copied(&[&hers, &index]).await;
    before.snapshot().await;
    let new = rows_of(&[ALICE], &[]);
    *new.leads_for.lock().unwrap() = 1;
    let why = before.restore(&new, false).await.unwrap_err();
    assert_eq!(why, NOT_THE_LEADER);
    assert_eq!(new.wrote.lock().unwrap().len(), 1);
    assert_eq!(says_of(&new, ALICE), ComesBack::StillComing);

    *new.leads_for.lock().unwrap() = usize::MAX;
    let report = before.restore(&new, false).await.unwrap();
    assert_eq!((report.done, report.kept), (1, 1), "{report:?}");
    assert_eq!(says_of(&new, ALICE), ComesBack::Whole);
}

/// A server of an older release still belongs to the group. Its entry does not ask whether the file was erased, so no file of a space goes out.
#[tokio::test]
async fn no_file_of_a_space_goes_out_with_an_entry_that_asks_nothing() {
    let hers = a_pack(ALICE, "hers");
    let before = copied(&[&hers]).await;
    before.snapshot().await;
    let new = rows_of(&[ALICE], &[]);
    *new.before_protocol_6.lock().unwrap() = true;
    let report = before.restore(&new, false).await.unwrap();
    assert_eq!(report.done, 0, "{report:?}");
    assert_eq!(seen(&new, &hers), None);
    assert_eq!(says_of(&new, ALICE), ComesBack::StillComing);
}
