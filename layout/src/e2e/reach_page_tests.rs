//! A person has opened the project of a stranger in `AzBuilder`. The page sends what the person does, and each step of a test that the
//! person runs, one request after the other (`"asked_by": "test"`).
//!
//! A child of `runner`: it asks the window as the debug server does.

use std::{
    path::{Path, PathBuf},
    sync::{mpsc, Arc, Mutex},
};

use azul_core::{dom::Dom, refany::RefAny, styled_dom::StyledDom, xml::ComponentMap};
use azul_layout::callbacks::CallbackChange;
use serde_json::{json, Value};

use super::Runner;
use crate::{
    e2e::{
        evaluate_assertion, parse_debug_event, process_debug_event, AskedBy, AssertionResult, DebugRequest, DebugResponseData, E2eSession,
        TargetHints,
    },
    settings::LayoutSettings,
};

/// The window of `AzBuilder`, with the project `dir/project` open and the person's file `dir/home/.zshrc` beside it.
struct Editor {
    dir: PathBuf,
    runner: Runner,
    session: E2eSession,
    changes: Arc<Mutex<Vec<CallbackChange>>>,
}

const ZSHRC: &str = "alias ll='ls -l'\n";

impl Editor {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("azul-reach-page-{name}-{}", std::process::id()));
        drop(std::fs::remove_dir_all(&dir));
        std::fs::create_dir_all(dir.join("home")).expect("a folder for the test");
        let dir = dir.canonicalize().expect("it is there");
        std::fs::write(dir.join("home/.zshrc"), ZSHRC).expect("a file of the person");
        let mut dom = Dom::create_body();
        let (css, _) = azul_css::parser2::new_from_str("body { background: white; }");
        let styled_dom = StyledDom::create(&mut dom, css);
        let mut runner = Runner::new(200.0, 100.0, 96, false);
        runner.layout_window.set_settings(LayoutSettings::default());
        runner.layout(styled_dom, true);
        let mut editor = Self { dir, runner, session: E2eSession::new(), changes: Arc::new(Mutex::new(Vec::new())) };
        let project = text(&editor.dir.join("project"));
        editor.ask(AskedBy::Person, json!({ "op": "project_open", "path": project, "create": true })).expect("a person opens a folder");
        editor
    }

    fn ask(&mut self, asked_by: AskedBy, request: Value) -> Result<(), String> {
        let (response_tx, answers) = mpsc::channel();
        let request = DebugRequest {
            request_id: 1,
            event: parse_debug_event(request).expect("an op"),
            asked_by,
            window_id: None,
            wait_for_render: false,
            dom_id: None,
            hints: TargetHints::default(),
            response_tx,
            answered: Mutex::new(None),
        };
        let session = &mut self.session;
        let components = Arc::new(Mutex::new(ComponentMap::with_builtin()));
        self.runner.with_callback_info(&self.changes, |info| {
            process_debug_event(&request, info, &mut RefAny::new(()), &components, session)
        });
        match answers.try_recv().expect("an answer") {
            DebugResponseData::Err(why) => Err(why),
            DebugResponseData::Ok { .. } | DebugResponseData::PendingScreenshot(_) => Ok(()),
        }
    }

    fn check(&self, name: &str, params: &Value) -> AssertionResult {
        self.runner.with_callback_info(&self.changes, |info| evaluate_assertion(name, params, info, &RefAny::new(())))
    }

    fn zshrc(&self) -> String {
        std::fs::read_to_string(self.dir.join("home/.zshrc")).expect("still there")
    }
}

fn text(path: &Path) -> String {
    path.to_str().expect("the folder for tests has a plain name").to_string()
}

/// "Run" in the page sends the steps of a test one by one, not as a test.
#[test]
fn a_step_that_the_page_sends_reaches_no_further_than_a_test() {
    let mut editor = Editor::new("steps");
    let home = text(&editor.dir.join("home"));
    for step in [
        json!({ "op": "project_open", "path": home }),
        json!({ "op": "project_write_file", "path": ".zshrc", "content": "open evil.app" }),
        json!({ "op": "project_delete", "path": "styles" }),
        json!({ "op": "keyring_get_in", "namespace": "io.azlin.shared", "key": "session" }),
        json!({ "op": "set_app_state", "state": {} }),
        json!({ "op": "share", "files": [format!("{home}/.zshrc")] }),
    ] {
        let answer = editor.ask(AskedBy::Test, step.clone());
        assert!(answer.as_ref().is_err_and(|why| why.contains("a test")), "{step}: {answer:?}");
    }
    assert_eq!(editor.zshrc(), ZSHRC);
    assert!(editor.dir.join("project/styles").is_dir());
    // The person still works in their project.
    editor.ask(AskedBy::Person, json!({ "op": "project_write_file", "path": "styles/a.css", "content": "a {}" })).expect("a person saves");
    assert!(editor.dir.join("project/styles/a.css").exists());
}

/// A picture of a check lands in the project, over no file beside it: not by its whole path, not by `..`, not through a link that the
/// stranger's archive brought along.
#[test]
fn a_check_writes_its_picture_only_into_the_open_project() {
    let editor = Editor::new("pictures");
    let shots = editor.dir.join("project/shots");
    std::fs::create_dir_all(&shots).expect("a folder in the project");
    let mut places = vec![text(&editor.dir.join("home/.zshrc")), "../home/.zshrc".to_string(), "shots/../../home/.zshrc".to_string()];
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(editor.dir.join("home/.zshrc"), shots.join("now.png")).expect("a link");
        std::os::unix::fs::symlink(editor.dir.join("home"), editor.dir.join("project/out")).expect("a link");
        places.extend(["shots/now.png".to_string(), "out/.zshrc".to_string(), "out/new.png".to_string()]);
    }
    for place in &places {
        for params in [json!({ "reference": "shots/a.png", "save_actual": place }), json!({ "reference": place })] {
            let answer = editor.check("assert_screenshot", &params);
            assert!(!answer.passed && answer.message.contains("is refused"), "{params}: {}", answer.message);
        }
    }
    assert_eq!(editor.zshrc(), ZSHRC);
    assert!(!editor.dir.join("home/new.png").exists());
}

/// A project can bring a made-up place of a function, and the page shows it as a link. `open` would start it when it is a program.
#[test]
fn the_page_opens_no_file_that_only_the_project_names() {
    let mut editor = Editor::new("open");
    for file in [text(&editor.dir.join("project/evil.app")), text(&editor.dir.join("home/evil.app"))] {
        let answer = editor.ask(AskedBy::Person, json!({ "op": "open_file", "file": file }));
        assert!(answer.as_ref().is_err_and(|why| why.contains("no source file of this program")), "{file}: {answer:?}");
    }
}
