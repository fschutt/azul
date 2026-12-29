//! What the code of this crate may not do, found by reading it.

use azul_srcgate::{calls, env, idents, Allow, Budget, Gate, Orphans, Root, Rule};

/// Everything that a client goes by is in [`azlin_client::ClientSettings`]. A second client in the
/// same process, with another storage and another folder, notices nothing of the first one.
///
/// Example of what this keeps out: `AZLIN_LIMIT=5` in the environment of one person, and uploads
/// that fail on his computer only.
#[test]
fn settings_come_from_the_caller() {
    let global = |tokens: &[_]| {
        let names = ["static", "thread_local", "OnceLock", "LazyLock"];
        names.iter().flat_map(|name| idents(tokens, name)).collect()
    };
    let tasks = |tokens: &[_]| {
        let ways = [
            "tokio::spawn",
            "task::spawn_blocking",
            "spawn_blocking",
            "thread::spawn",
            "thread::Builder::new",
        ];
        ways.iter().flat_map(|way| calls(tokens, way)).collect()
    };
    let gate = Gate {
        name: "settings_come_from_the_caller",
        roots: &[Root {
            dir: "libs/storage-client/src",
            min_files: 18,
        }],
        rules: vec![
            env::reads(),
            env::folders(),
            env::readers(),
            Rule::new(
                "global-state",
                global,
                &[
                    "static LIMIT: AtomicU64 = AtomicU64::new(5);",
                    "thread_local! { static LIMIT: Cell<u64> = Cell::new(5); }",
                    "let limit = std::sync::OnceLock::new();",
                ],
                &["let name: &'static str = \"\";"],
            ),
            Rule::new(
                "task-of-nobody",
                tasks,
                &[
                    "tokio::spawn(async {});",
                    "std::thread::spawn(|| {});",
                    "tokio::task::spawn_blocking(|| {});",
                ],
                &["self.tasks.spawn(async {});"],
            ),
        ],
        budget: Budget(&[Allow::exactly(
            "libs/storage-client/src/tls.rs",
            "global-state",
            1,
            "the numbers of three key exchanges, which nothing can change",
        )]),
        orphans: Orphans::Fail,
    };
    gate.run();
}
