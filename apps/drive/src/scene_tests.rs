//! The scene of AzDrive (`scene`): the state a scene makes, the scene a state writes back, what a scene refuses with its
//! reason, the picture a scene makes up, and the six states the website's pictures are made from.

use azul_appkit::app_state::{check_state_type, decode_value, StateError, MAX_STATE_BYTES};
use azul_storage::{
    config::{DriveEntry, DriveLocation},
    testing::TempDir,
};
use serde_json::{json, Value};

use crate::{
    jobs::PreviewContent,
    model::{SidebarMode, ViewLayout},
    scene::{
        DriveScene, SceneCommandBar, SceneDialog, SceneDialogs, SceneEntry, SceneForm, SceneHit, SceneLine, ScenePlace,
        ScenePreview, ScenePreviewContent, SceneRun, SceneSearch, SceneTab, SceneVolume, SceneWindow, MAX_PREVIEW_SIDE,
        MAX_SCENE_ROWS, SCENE_SERIAL,
    },
    ui_command_bar::RunState,
    DriveState, Popup, DATA_ID, HOME_ID,
};

/// The sandbox folder of a scene a test makes, inside the test's own temporary folder.
fn sandbox(tmp: &TempDir) -> Option<String> {
    Some(tmp.0.join("sandbox").to_string_lossy().into_owned())
}

fn row(name: &str, folder: bool, size: Option<u64>, modified: Option<u64>) -> SceneEntry {
    SceneEntry { name: name.to_string(), folder, size, modified }
}

fn folder_place(prefix: &str) -> ScenePlace {
    ScenePlace::Folder { drive: HOME_ID.to_string(), prefix: prefix.to_string() }
}

fn photos_drive() -> DriveEntry {
    DriveEntry {
        id: "photos".to_string(),
        name: "Family photos".to_string(),
        location: DriveLocation::S3 {
            endpoint: "https://s3.example.com".to_string(),
            region: "eu-central-1".to_string(),
            bucket: "family-photos".to_string(),
            path_style: false,
            auth: Default::default(),
        },
    }
}

/// A scene that uses every part: the folder `Garden/` in the second of two tabs, a search (as the popover), the output of a
/// program, a text preview and the form of an S3 drive.
fn rich(tmp: &TempDir) -> DriveScene {
    DriveScene {
        sandbox: sandbox(tmp),
        form: SceneForm::Desktop,
        dialogs: SceneDialogs::Inline,
        window: Some(SceneWindow { width: 1280.0, height: 800.0 }),
        drives: vec![photos_drive()],
        volumes: vec![SceneVolume { drive: HOME_ID.to_string(), total: 500_000, free: 200_000 }],
        favorites: vec!["Documents".to_string(), "Pictures".to_string()],
        place: folder_place("Garden/"),
        entries: vec![
            row("plan", true, None, Some(1_796_753_100)),
            row("seed-order.txt", false, Some(83), Some(1_796_210_400)),
            row("zeta.txt", false, Some(10), None),
        ],
        selection: vec!["seed-order.txt".to_string()],
        view: crate::scene::SceneView { layout: ViewLayout::Tiles, ..Default::default() },
        tabs: vec![
            SceneTab { place: folder_place(""), search: String::new() },
            SceneTab { place: folder_place("Garden/"), search: "garden".to_string() },
        ],
        tab: 1,
        search: Some(SceneSearch {
            query: "garden".to_string(),
            popover: true,
            contents: true,
            hits: vec![
                SceneHit { key: "Garden/".to_string(), size: None, modified: Some(1_796_753_100), line: None },
                SceneHit {
                    key: "Garden/seed-order.txt".to_string(),
                    size: Some(83),
                    modified: Some(1_796_210_400),
                    line: Some(SceneLine { line: 1, text: "Seed order for the garden".to_string(), start: 19, end: 25 }),
                },
            ],
        }),
        command_bar: Some(SceneCommandBar {
            text: String::new(),
            run: Some(SceneRun {
                line: "cat seed-order.txt".to_string(),
                output: "Seed order for the garden\n\n- Peas, 2 packets".to_string(),
                exit: Some(0),
            }),
        }),
        preview: Some(ScenePreview {
            key: "Garden/seed-order.txt".to_string(),
            content: ScenePreviewContent::Text { text: "Seed order".to_string(), cut: true },
        }),
        dialog: Some(SceneDialog::AddDrive {
            service: "s3".to_string(),
            name: "Backup".to_string(),
            values: [("endpoint", "https://s3.example.org"), ("secret_access_key", "example-secret-key")]
                .into_iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
        }),
        toasts: vec!["Copied 3 files".to_string()],
        offer: None,
    }
}

fn made(scene: DriveScene) -> DriveState {
    match scene.into_state() {
        Ok(state) => state,
        Err(why) => panic!("the scene makes no state: {why}"),
    }
}

/// Why a scene makes no state.
fn refused(scene: DriveScene) -> String {
    match scene.into_state() {
        Ok(_) => panic!("the scene made a state, a refusal was expected"),
        Err(why) => why,
    }
}

fn names(state: &DriveState) -> Vec<&str> {
    state.entries.iter().map(|e| e.name.as_str()).collect()
}

#[test]
fn a_scene_makes_the_state_it_describes() {
    let tmp = TempDir::new("azdrive-scene-makes");
    let state = made(rich(&tmp));

    let ids: Vec<&str> = state.slots.iter().map(|slot| slot.entry.id.as_str()).collect();
    assert_eq!(ids, [HOME_ID, DATA_ID, "photos"], "Home, the data drive, then the scene's drives");
    assert!(
        matches!(&state.place, crate::browse::Place::Folder { drive, prefix } if drive == HOME_ID && prefix == "Garden/"),
        "the place"
    );
    assert_eq!(names(&state), ["plan", "seed-order.txt", "zeta.txt"], "folders first, then by name");
    let keys: Vec<&str> = state.entries.iter().map(|e| e.key.as_str()).collect();
    assert_eq!(keys, ["Garden/plan/", "Garden/seed-order.txt", "Garden/zeta.txt"], "the keys hold the folder's prefix");
    assert!(state.entries.iter().all(|e| e.known), "the sizes and dates are the scene's, nothing is asked for");
    assert_eq!(state.selection.keys(), ["Garden/seed-order.txt".to_string()]);
    assert!(!state.loading && state.listing_done, "the folder is listed");
    assert_eq!(state.list_serial, SCENE_SERIAL, "an answer of the start's listing is for an older one");
    assert_eq!(state.settings.layout, ViewLayout::Tiles);
    assert_eq!(state.disk.get(HOME_ID), Some(&(500_000, 200_000)));
    let favorites: Vec<&str> = state.standard_folders.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(favorites, ["Documents", "Pictures"]);
    assert_eq!((state.tabs.len(), state.tabs.current()), (2, 1));
    assert_eq!(state.search, "garden", "the box of the tab showing");
    assert_eq!((state.window_width, state.window_height), (1280.0, 800.0));
    assert!(state.inline_dialogs);
    assert!(!state.phone);
    assert_eq!(state.toasts.list.len(), 1);

    let find = state.find.as_ref().expect("the search");
    assert_eq!((find.query.as_str(), find.contents, find.rows.len()), ("garden", true, 2));
    assert!(find.end.is_some(), "the search has ended: nothing runs");
    assert!(state.search_popover && !state.search_open);
    assert!(find.lines.contains_key("Garden/seed-order.txt"));
    assert_eq!(state.command_bar.bar.text(), "garden", "the bar holds the search's words");

    let run = state.command_bar.run.as_ref().expect("the program's output");
    assert_eq!(run.line, "cat seed-order.txt");
    assert_eq!(run.state, RunState::Ended(Some(0)));
    assert!(state.command_bar.output_open);

    let preview = state.preview.as_ref().expect("the preview");
    assert_eq!(preview.key, "Garden/seed-order.txt");
    assert!(matches!(&preview.content, Some(PreviewContent::Text { text, cut: true }) if text == "Seed order"));

    match state.popup.as_ref() {
        Some(Popup::AddDrive(dialog)) => {
            assert_eq!(dialog.service, Some("s3"));
            assert_eq!(dialog.name, "Backup");
            assert_eq!(dialog.value("endpoint"), "https://s3.example.org");
            assert_eq!(dialog.value("secret_access_key"), "example-secret-key", "a made-up secret shows in the form");
        }
        _ => panic!("the Add drive form was expected"),
    }

    for folder in ["home", "data", "downloads", "cache"] {
        assert!(tmp.0.join("sandbox").join(folder).is_dir(), "the sandbox holds {folder}");
    }
}

#[test]
fn the_scene_of_a_state_holds_what_the_state_shows() {
    let tmp = TempDir::new("azdrive-scene-writes");
    let state = made(rich(&tmp));
    let written = DriveScene::of(&state);

    assert_eq!(written.sandbox, None, "the folder of a run is not part of what a scene shows");
    assert_eq!(written.form, SceneForm::Desktop);
    assert_eq!(written.dialogs, SceneDialogs::Inline);
    assert_eq!(written.window, Some(SceneWindow { width: 1280.0, height: 800.0 }));
    assert_eq!(written.drives, vec![photos_drive()], "Home and the data drive are always there");
    assert_eq!(written.favorites, ["Documents", "Pictures"]);
    assert_eq!(written.place, folder_place("Garden/"));
    assert_eq!(written.entries, rich(&tmp).entries);
    assert_eq!(written.selection, ["seed-order.txt"]);
    assert_eq!(written.view.layout, ViewLayout::Tiles);
    assert_eq!(written.tabs, rich(&tmp).tabs);
    assert_eq!(written.tab, 1);
    assert_eq!(written.search, rich(&tmp).search);
    assert_eq!(written.toasts, Vec::<String>::new(), "a toast leaves by itself: it is not state");
    let bar = written.command_bar.expect("the output");
    assert_eq!(bar.text, "", "the search's words are the search's");
    assert_eq!(bar.run.expect("the run").output, "Seed order for the garden\n\n- Peas, 2 packets");
    assert!(matches!(written.preview.as_ref().map(|p| &p.content), Some(ScenePreviewContent::Text { .. })));
    match written.dialog {
        Some(SceneDialog::AddDrive { service, name, values }) => {
            assert_eq!((service.as_str(), name.as_str()), ("s3", "Backup"));
            assert_eq!(values.get("endpoint").map(String::as_str), Some("https://s3.example.org"));
            assert!(!values.contains_key("secret_access_key"), "a secret typed in a form is not written");
        }
        Some(SceneDialog::Links { .. } | SceneDialog::Versions { .. } | SceneDialog::NewWebsite { .. }) | None => panic!("the form"),
    }
}

#[test]
fn no_secret_leaves_in_the_written_state() {
    let tmp = TempDir::new("azdrive-scene-secret");
    let state = made(rich(&tmp));
    let text = azul_appkit::app_state::encode(&state).expect("the state is written");
    assert!(!text.contains("example-secret-key"), "the secret of the form is in the written state");
    assert!(text.len() < MAX_STATE_BYTES);
}

#[test]
fn a_state_made_from_a_scene_is_stable_and_refuses_what_it_should() {
    let tmp = TempDir::new("azdrive-scene-check");
    let state = made(rich(&tmp));
    if let Err(why) = check_state_type(&state) {
        panic!("{why}");
    }
}

#[test]
fn a_scene_of_another_version_or_app_fails_with_its_reason() {
    let tmp = TempDir::new("azdrive-scene-versions");
    let state = made(rich(&tmp));
    let written = azul_appkit::app_state::encode_value(&state).expect("written");

    let mut newer = written.clone();
    newer["version"] = json!(99);
    match decode_value::<DriveState>(newer) {
        Err(StateError::TooNew { found: 99, .. }) => {}
        Err(other) => panic!("another error: {other}"),
        Ok(_) => panic!("a newer scene was read"),
    }

    let mut other_app = written.clone();
    other_app["kind"] = json!("azmail");
    match decode_value::<DriveState>(other_app) {
        Err(StateError::WrongKind { .. }) => {}
        Err(other) => panic!("another error: {other}"),
        Ok(_) => panic!("the scene of another app was read"),
    }

    let mut unknown = written;
    unknown["state"]["sidebar_color"] = json!("red");
    match decode_value::<DriveState>(unknown) {
        Err(StateError::Scene(why)) => assert!(why.contains("sidebar_color"), "the field is named: {why}"),
        Err(other) => panic!("another error: {other}"),
        Ok(_) => panic!("an unknown field was read"),
    }
}

#[test]
fn a_scene_that_cannot_be_a_state_says_why() {
    let tmp = TempDir::new("azdrive-scene-refusals");
    let base = || DriveScene { sandbox: sandbox(&tmp), ..DriveScene::default() };

    let mut own_drive = base();
    own_drive.drives = vec![DriveEntry { id: HOME_ID.to_string(), ..photos_drive() }];
    assert!(refused(own_drive).contains("the window's own"));

    let mut twice = base();
    twice.drives = vec![photos_drive(), photos_drive()];
    assert!(refused(twice).contains("listed twice"));

    let mut unknown_drive = base();
    unknown_drive.place = ScenePlace::Folder { drive: "nowhere".to_string(), prefix: String::new() };
    assert!(refused(unknown_drive).contains("\"nowhere\""));

    let mut volume = base();
    volume.volumes = vec![SceneVolume { drive: "nowhere".to_string(), total: 1, free: 1 }];
    assert!(refused(volume).contains("volume"));

    let mut rows_outside_a_folder = base();
    rows_outside_a_folder.entries = vec![row("a.txt", false, Some(1), None)];
    assert!(refused(rows_outside_a_folder).contains("the place is not one"));

    let mut slash = base();
    slash.place = folder_place("");
    slash.entries = vec![row("a/b", false, None, None)];
    assert!(refused(slash).contains("slash"));

    let mut same_row = base();
    same_row.place = folder_place("");
    same_row.entries = vec![row("a.txt", false, None, None), row("a.txt", false, None, None)];
    assert!(refused(same_row).contains("listed twice"));

    let mut selected_nothing = base();
    selected_nothing.place = folder_place("");
    selected_nothing.selection = vec!["gone.txt".to_string()];
    assert!(refused(selected_nothing).contains("not a row"));

    let mut tab_past_the_end = base();
    tab_past_the_end.tabs = vec![SceneTab { place: ScenePlace::ThisPc, search: String::new() }];
    tab_past_the_end.tab = 4;
    assert!(refused(tab_past_the_end).contains("the scene has 1 tabs"));

    let mut tab_elsewhere = base();
    tab_elsewhere.tabs = vec![SceneTab { place: ScenePlace::QuickAccess, search: String::new() }];
    assert!(refused(tab_elsewhere).contains("the scene's place"));

    let mut unknown_service = base();
    unknown_service.dialog = Some(SceneDialog::AddDrive {
        service: "no-such-source".to_string(),
        name: String::new(),
        values: Default::default(),
    });
    assert!(refused(unknown_service).contains("no-such-source"));

    let mut unknown_field = base();
    unknown_field.dialog = Some(SceneDialog::AddDrive {
        service: "s3".to_string(),
        name: String::new(),
        values: [("no_such_field".to_string(), "x".to_string())].into_iter().collect(),
    });
    assert!(refused(unknown_field).contains("no_such_field"));
}

#[test]
fn a_scene_over_the_caps_is_refused_not_built() {
    let mut rows = DriveScene { place: folder_place(""), ..DriveScene::default() };
    rows.entries = (0..=MAX_SCENE_ROWS).map(|i| row(&format!("f{i}"), false, None, None)).collect();
    assert!(refused(rows).contains("over the cap"));

    let tmp = TempDir::new("azdrive-scene-picture");
    for (width, height) in [(0, 10), (10, 0), (MAX_PREVIEW_SIDE + 1, 10)] {
        let scene = DriveScene {
            sandbox: sandbox(&tmp),
            preview: Some(ScenePreview {
                key: "a.png".to_string(),
                content: ScenePreviewContent::Image { width, height, from: "#000000".into(), to: "#ffffff".into() },
            }),
            ..DriveScene::default()
        };
        assert!(refused(scene).contains("a side is 1 to"), "{width}x{height}");
    }
    let colour = DriveScene {
        sandbox: sandbox(&tmp),
        preview: Some(ScenePreview {
            key: "a.png".to_string(),
            content: ScenePreviewContent::Image { width: 4, height: 4, from: "red".into(), to: "#ffffff".into() },
        }),
        ..DriveScene::default()
    };
    assert!(refused(colour).contains("#rrggbb"));
}

#[test]
fn a_made_up_picture_is_a_picture_of_the_size_asked() {
    let content = ScenePreviewContent::Image { width: 64, height: 32, from: "#4f81bd".into(), to: "#9bbb59".into() }
        .make()
        .expect("the picture decodes");
    match content {
        PreviewContent::Image { width, height, .. } => assert_eq!((width, height), (64, 32)),
        _ => panic!("a picture was expected"),
    }
}

/// The six states the website's pictures of AzDrive are made from (`scripts/site_screens.toml`).
const SITE_STATES: [(&str, &str); 6] = [
    ("connect", include_str!("../../../scripts/site_screens/states/drive-connect.json")),
    ("layouts", include_str!("../../../scripts/site_screens/states/drive-layouts.json")),
    ("search", include_str!("../../../scripts/site_screens/states/drive-search.json")),
    ("tabs", include_str!("../../../scripts/site_screens/states/drive-tabs.json")),
    ("hero-home", include_str!("../../../scripts/site_screens/states/drive-hero-home.json")),
    ("hero-drives", include_str!("../../../scripts/site_screens/states/drive-hero-drives.json")),
];

/// A state of the site, in a sandbox of the test.
fn site_state(name: &str, tmp: &TempDir) -> DriveState {
    let text = SITE_STATES.iter().find(|(n, _)| *n == name).map(|(_, text)| *text).expect("a state of the site");
    assert!(text.len() < MAX_STATE_BYTES);
    let mut value: Value = serde_json::from_str(text).expect("the file is JSON");
    assert_eq!(value["kind"], "azdrive", "{name}");
    value["state"]["sandbox"] = json!(tmp.0.join(name).to_string_lossy());
    match decode_value::<DriveState>(value) {
        Ok(state) => state,
        Err(why) => panic!("{name}: {why}"),
    }
}

#[test]
fn the_six_states_of_the_site_are_states_of_azdrive() {
    for (name, _) in SITE_STATES {
        let tmp = TempDir::new("azdrive-site-states");
        let state = site_state(name, &tmp);
        if let Err(why) = check_state_type(&state) {
            panic!("{name}: {why}");
        }
        let ids: Vec<&str> = state.slots.iter().map(|slot| slot.entry.id.as_str()).collect();
        assert_eq!(ids, [HOME_ID, DATA_ID], "{name}: the sample has no drive of its own");
        assert!(state.popup.is_none() == (name != "connect"), "{name}: only Connect has a dialog");
    }
}

#[test]
fn what_each_site_state_shows() {
    let tmp = TempDir::new("azdrive-site-shows");

    let connect = site_state("connect", &tmp);
    assert!(connect.inline_dialogs && !connect.phone);
    match connect.popup.as_ref() {
        Some(Popup::AddDrive(d)) => {
            assert_eq!((d.service, d.name.as_str()), (Some("s3"), "Family photos"));
            assert_eq!(d.value("bucket"), "family-photos");
        }
        _ => panic!("the S3 form"),
    }

    let layouts = site_state("layouts", &tmp);
    assert_eq!(layouts.settings.layout, ViewLayout::Details);
    assert_eq!(layouts.settings.sidebar, SidebarMode::Expanded);
    assert_eq!(layouts.selection.keys(), ["lake-house.png".to_string()]);
    assert!(matches!(layouts.preview.as_ref().and_then(|p| p.content.as_ref()), Some(PreviewContent::Image { .. })));
    assert!(layouts.preview_shown(), "the picture is made with the pane beside the files");
    assert_eq!(layouts.entries.len(), 11);

    let search = site_state("search", &tmp);
    assert!(search.search_popover);
    assert!(!search.preview_shown(), "the results have the window to themselves");
    assert_eq!(search.command_bar.bar.text(), "garden");
    assert_eq!(search.find.as_ref().map(|f| f.rows.len()), Some(8));

    let tabs = site_state("tabs", &tmp);
    assert_eq!((tabs.tabs.len(), tabs.tabs.current()), (2, 1));
    assert_eq!(names(&tabs), ["garden-plan.png", "seed-order.txt"]);
    let run = tabs.command_bar.run.as_ref().expect("the program's output");
    assert_eq!(run.state, RunState::Ended(Some(0)));

    for name in ["hero-home", "hero-drives"] {
        let hero = site_state(name, &tmp);
        assert!(hero.phone, "{name}: the phone's layout");
        assert_eq!((hero.window_width, hero.window_height), (412.0, 915.0), "{name}");
        assert_eq!(hero.entries.len(), 11, "{name}");
    }
    assert_eq!(site_state("hero-drives", &tmp).settings.sidebar, SidebarMode::Expanded);
    assert_eq!(site_state("hero-home", &tmp).settings.sidebar, SidebarMode::Rail);
}

/// Every field of the state is named here, with what a scene does with it. A field added to `DriveState` does not compile until
/// someone says which list it belongs on: the scene (written by `to_scene`, read by `from_scene`), the parts made again from
/// fixtures, or the start value (a job, a timer, a transfer, a cache, a draft: nothing a picture of a state shows).
#[test]
fn every_field_of_the_state_is_on_one_of_the_three_lists() {
    let tmp = TempDir::new("azdrive-scene-fields");
    let state = made(DriveScene { sandbox: sandbox(&tmp), ..DriveScene::default() });
    let DriveState {
        // In the scene.
        slots: _,
        place: _,
        entries: _,
        loading: _,
        listing_done: _,
        list_serial: _,
        selection: _,
        settings: _,
        search: _,
        find: _,
        find_serial: _,
        tabs: _,
        search_open: _,
        search_popover: _,
        form: _,
        phone: _,
        standard_folders: _,
        preview: _,
        disk: _,
        toasts: _,
        popup: _,
        opened: _,
        popups_opened: _,
        inline_dialogs: _,
        window_width: _,
        window_height: _,
        command_bar: _,
        // Made again from fixtures (the folders of the run, the kit, the keyring's gate, the token server's address).
        settings_base: _,
        bridge: _,
        drives_file: _,
        settings_drive: _,
        shared: _,
        downloads: _,
        cache_dir: _,
        kit: _,
        token: _,
        keyrings: _,
        period_tokens: _,
        sign_in_settings: _,
        // The start value: not part of a scene.
        copying: _,
        history: _,
        recent: _,
        listing_failed: _,
        list_cancel: _,
        refreshing: _,
        stats_asked: _,
        counts: _,
        counts_asked: _,
        view_scroll: _,
        scroll_work_at: _,
        view_width: _,
        selected_drive: _,
        selected_pin: _,
        type_ahead: _,
        inflight: _,
        trash_looked: _,
        settings_saving: _,
        settings_dirty: _,
        refines: _,
        indexes: _,
        select_when_listed: _,
        scroll_when_listed: _,
        tab_overview: _,
        tab_overview_highlight: _,
        search_cleared_now: _,
        quick_look: _,
        editing_path: _,
        location_text: _,
        controls: _,
        sheet: _,
        can_share: _,
        follow: _,
        website: _,
        offers: _,
        pane: _,
        text_scale: _,
        renaming: _,
        column_drag: _,
        dragging: _,
        tree: _,
        groups_closed: _,
        grid_view: _,
        backstage: _,
        ribbon_tab: _,
        settings_found: _,
        clipboard: _,
        closing: _,
        lock_when_encrypted: _,
        queue: _,
        transfers: _,
        actions: _,
        undo: _,
        metadata: _,
        root_counts: _,
        usage: _,
        message: _,
        picker: _,
        keyring_waiting: _,
        keyring_queue: _,
        sync: _,
        running: _,
        trash_serial: _,
        thumbnails: _,
        thumbnails_pending: _,
        audio: _,
        rotated: _,
        key_records: _,
        lifecycle: _,
        unlocks: _,
        presence: _,
        claims: _,
        in_flight: _,
        outside: _,
        redemptions: _,
        problems: _,
        pending_lockdowns: _,
        devices: _,
        renewals: _,
        tier_news: _,
        sync_view: _,
        cash_waits: _,
        cash_looks: _,
        bans: _,
        access: _,
        git: _,
        forge: _,
        archives: _,
        rescues: _,
        rescue_stops: _,
        importer: _,
    } = &state;
}
