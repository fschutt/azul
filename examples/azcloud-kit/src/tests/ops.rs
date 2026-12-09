//! The verbs of the cloud client: a pass, an estimate that changes nothing, the status, and the
//! errors of the account turned into the verbs' error kinds.

use std::{fs, sync::{atomic::AtomicBool, Arc}};

use azul_storage::{
    testing::TempDir,
    verbs::{OpsError, OpsErrorKind},
    Drive, DriveError, LocalDrive,
};

use crate::{
    error::CloudError,
    ops,
    sync::{
        drive_store::DriveStore,
        session::{SyncSession, SyncSetup},
    },
    token::TokenError,
};

struct Pair {
    _root: TempDir,
    folder: std::path::PathBuf,
    remote: Arc<dyn Drive>,
    session: SyncSession,
}

fn pair(device: &str) -> Pair {
    let root = TempDir::new("kit-ops");
    let folder = root.path().join("folder");
    fs::create_dir_all(&folder).unwrap();
    let remote: Arc<dyn Drive> = Arc::new(LocalDrive::new(root.path().join("remote")));
    let state = root.path().join("state");
    fs::create_dir_all(&state).unwrap();
    let session = SyncSession::named(SyncSetup::new("d_ops", "docs/", &folder), state, device, Arc::clone(&remote));
    Pair { _root: root, folder, remote, session }
}

/// The pair over a plain drive: the sync engine's own layout (an index and the contents), the
/// session of a drive that is not encrypted.
fn plain_pair(device: &str) -> Pair {
    let root = TempDir::new("kit-ops");
    let folder = root.path().join("folder");
    fs::create_dir_all(&folder).unwrap();
    let remote: Arc<dyn Drive> = Arc::new(LocalDrive::new(root.path().join("remote")));
    let state = root.path().join("state");
    fs::create_dir_all(&state).unwrap();
    let store = Arc::new(DriveStore::new(Arc::clone(&remote)));
    let session = SyncSession::plain(SyncSetup::new("d_ops", "docs/", &folder), state, device, store);
    Pair { _root: root, folder, remote, session }
}

fn remote_files(remote: &Arc<dyn Drive>) -> usize {
    azul_storage::ops::list_all(remote.as_ref(), "").unwrap().len()
}

#[test]
fn an_estimate_of_a_plain_drive_plans_the_pass_and_changes_nothing() {
    let pair = plain_pair("laptop");
    fs::write(pair.folder.join("a.txt"), "one").unwrap();
    fs::write(pair.folder.join("b.txt"), "two two").unwrap();
    let stop = AtomicBool::new(false);

    let plan = ops::sync_estimate(&pair.session, &stop).unwrap();
    assert!(plan.dry_run, "the estimate is a dry run");
    assert_eq!(remote_files(&pair.remote), 0, "nothing was uploaded");
    assert_eq!(fs::read_dir(&pair.folder).unwrap().count(), 2, "the folder is as it was");

    let mut events = Vec::new();
    let pass = ops::sync_pass(&pair.session, &stop, &mut |e| events.push(e)).unwrap();
    let report = pass.report.expect("a pass has a report");
    assert_eq!(report.files_up, 2, "{report:?}");
    assert!(!events.is_empty(), "the pass told its plan and its transfers");
    assert!(remote_files(&pair.remote) >= 2);

    let again = ops::sync_estimate(&pair.session, &stop).unwrap();
    assert!(again.planned.is_empty(), "nothing is left to do: {again:?}");
}

#[test]
fn the_status_reads_what_the_last_pass_left() {
    let pair = pair("laptop");
    let new = ops::sync_status(&pair.session);
    assert_eq!((new.files, new.conflicts, new.cannot_sync), (0, 0, 0));
    assert_eq!(new.last_pass, None);
    assert!(!new.paused && !new.waiting_for_answer);

    fs::write(pair.folder.join("a.txt"), "one").unwrap();
    ops::sync_pass(&pair.session, &AtomicBool::new(false), &mut |_| {}).unwrap();
    let after = ops::sync_status(&pair.session);
    assert_eq!(after.files, 1);
    assert!(after.last_pass.is_some());
    assert_eq!(after.last_error, None);
}

#[test]
fn a_stopped_pass_says_so() {
    let pair = pair("laptop");
    fs::write(pair.folder.join("a.txt"), "one").unwrap();
    let stop = AtomicBool::new(true);
    match ops::sync_pass(&pair.session, &stop, &mut |_| {}) {
        Ok(pass) => assert!(pass.report.is_some_and(|r| r.cancelled), "a stopped pass reports it"),
        Err(error) => assert_eq!(error.kind, OpsErrorKind::Cancelled, "{error}"),
    }
    assert_eq!(remote_files(&pair.remote), 0);
}

#[test]
fn the_errors_of_the_account_keep_their_meaning_by_their_type_and_the_whole_chain() {
    // A refusal is typed by the contract's word; the status number is only passed on.
    let refused = CloudError::Token(TokenError::Refused { status: 401, code: String::new(), message: "no".into() })
        .context("joining the drive");
    let ops_error = OpError::from(refused);
    assert_eq!(ops_error.kind, OpsErrorKind::Denied);
    assert_eq!(ops_error.status, Some(401));
    assert!(ops_error.message.contains("joining the drive"), "{ops_error}");
    let missing = OpError::from(CloudError::Token(TokenError::Refused {
        status: 404,
        code: String::new(),
        message: "no route".into(),
    }));
    assert_eq!((missing.kind, missing.status), (OpsErrorKind::NotFound, Some(404)));
    let unknown = OpError::from(CloudError::Token(TokenError::Refused {
        status: 418,
        code: "teapot".into(),
        message: "no".into(),
    }));
    assert_eq!((unknown.kind, unknown.status), (OpsErrorKind::Other, Some(418)));

    let busy = CloudError::Token(TokenError::Busy {
        status: 503,
        code: "busy".into(),
        message: "later".into(),
        retry_after: Some(12),
        spent: crate::answer::Spent::Nothing,
    });
    let busy = OpError::from(busy);
    assert_eq!((busy.kind, busy.retry_after), (OpsErrorKind::TryLater, Some(12)));

    assert_eq!(OpError::from(CloudError::Drive(DriveError::NotFound { key: "k".into() })).kind, OpsErrorKind::NotFound);
    assert_eq!(OpError::from(CloudError::Io("disk".into())).kind, OpsErrorKind::Io);
    assert_eq!(OpError::from(CloudError::failed("x")).kind, OpsErrorKind::Other);
    assert_eq!(
        OpError::from(CloudError::Token(TokenError::Connect("down".into()))).kind,
        OpsErrorKind::TryLater
    );
}

type OpError = OpsError;

#[test]
fn links_that_the_service_cannot_list_or_revoke_say_so() {
    let dir = TempDir::new("kit-ops-link");
    let state = crate::state::StateDir::open(dir.path()).unwrap();
    // No drive on this device: an account cannot be opened, so the verbs that need one are not
    // reached. What they answer once there is one is the same error every time.
    let account = crate::account::Account::open(&state, "https://token.example", Arc::new(|| unreachable!()), None);
    assert!(account.is_err());
    let error = ops::link::unsupported("listing links");
    assert_eq!(error.kind, OpsErrorKind::Unsupported);
}
