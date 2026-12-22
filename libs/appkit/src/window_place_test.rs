//! Where the main window opens, and what the file of its place holds.

use super::*;

const DEFAULT: (f32, f32) = (1100.0, 720.0);

fn normal(width: f32, height: f32, x: i32, y: i32) -> WindowPlace {
    WindowPlace {
        version: VERSION,
        width,
        height,
        x: Some(x),
        y: Some(y),
        maximized: false,
    }
}

#[test]
fn an_app_opens_at_its_own_size_on_its_first_start_and_not_maximized() {
    let first = startup(None, false, DEFAULT);
    assert!(!first.maximized);
    assert_eq!(first.size, DEFAULT);
    assert_eq!(first.position, None, "the engine finds the middle of the screen");
}

#[test]
fn a_file_of_the_time_when_every_app_opened_maximized_is_not_read() {
    assert_eq!(WindowPlace::parse(r#"{"width": 1440, "height": 838, "x": 0, "y": 25, "maximized": true}"#), None);
}

#[test]
fn a_scripted_run_opens_at_its_size_and_never_maximized() {
    let saved = Some(WindowPlace {
        maximized: true,
        ..normal(900.0, 600.0, 40, 50)
    });
    let run = startup(saved, true, (1280.0, 800.0));
    assert_eq!(
        run,
        Startup {
            size: (1280.0, 800.0),
            position: None,
            maximized: false
        }
    );
}

#[test]
fn an_app_opens_where_and_as_big_as_the_user_left_it() {
    let run = startup(Some(normal(900.0, 600.0, 40, 50)), false, DEFAULT);
    assert_eq!(
        run,
        Startup {
            size: (900.0, 600.0),
            position: Some((40, 50)),
            maximized: false
        }
    );
    let maximized = startup(
        Some(WindowPlace {
            maximized: true,
            ..normal(900.0, 600.0, 40, 50)
        }),
        false,
        DEFAULT,
    );
    assert!(maximized.maximized);
    assert_eq!(maximized.size, (900.0, 600.0), "and un-maximizes to the size it had");
}

#[test]
fn a_normal_window_is_kept_as_it_is_seen() {
    let seen = Seen::Normal {
        size: (800.0, 500.0),
        position: Some((10, 20)),
    };
    assert_eq!(observe(None, seen, DEFAULT), Some(normal(800.0, 500.0, 10, 20)));
    let moved = observe(Some(normal(800.0, 500.0, 10, 20)), Seen::Normal {
        size: (800.0, 500.0),
        position: Some((30, 40)),
    }, DEFAULT);
    assert_eq!(moved, Some(normal(800.0, 500.0, 30, 40)));
}

#[test]
fn a_maximized_window_keeps_the_size_it_returns_to() {
    let kept = observe(Some(normal(800.0, 500.0, 10, 20)), Seen::Maximized, DEFAULT);
    assert_eq!(
        kept,
        Some(WindowPlace {
            maximized: true,
            ..normal(800.0, 500.0, 10, 20)
        })
    );
    let first = observe(None, Seen::Maximized, DEFAULT).expect("a window the user maximized at once is kept");
    assert!(first.maximized);
    assert_eq!((first.width, first.height), DEFAULT);
    assert_eq!((first.x, first.y), (None, None));
}

#[test]
fn a_minimized_window_changes_nothing() {
    let before = Some(normal(800.0, 500.0, 10, 20));
    assert_eq!(observe(before, Seen::Other, DEFAULT), before);
    assert_eq!(observe(None, Seen::Other, DEFAULT), None);
}

#[test]
fn a_place_round_trips_and_a_broken_file_is_no_place() {
    let place = WindowPlace {
        maximized: true,
        ..normal(800.0, 500.0, -1200, 20)
    };
    assert_eq!(WindowPlace::parse(&place.to_json()), Some(place));
    assert_eq!(
        WindowPlace::parse(r#"{"version": 1, "width": 640, "height": 480}"#),
        Some(WindowPlace {
            version: VERSION,
            width: 640.0,
            height: 480.0,
            x: None,
            y: None,
            maximized: false
        })
    );
    assert_eq!(WindowPlace::parse("not json"), None);
    assert_eq!(WindowPlace::parse(r#"{"version": 1, "width": 0, "height": 480}"#), None);
}

#[test]
fn x_ar5a_6_a_saved_place_is_read_back_and_nothing_partial_is_left_beside_it() {
    let dir = azul_storage::testing::TempDir::new("window-place-save");
    let path = place_path(dir.path(), "drive");
    let place = normal(800.0, 500.0, 10, 20);
    save(&path, &place).unwrap();
    assert_eq!(load(&path), Some(place));
    let later = WindowPlace {
        maximized: true,
        ..place
    };
    save(&path, &later).unwrap();
    assert_eq!(load(&path), Some(later));
    let names: Vec<String> = std::fs::read_dir(path.parent().unwrap())
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        names,
        vec![String::from("drive.json")],
        "no .partial or temporary file"
    );
}

#[test]
fn the_place_lives_in_the_data_roots_own_folder() {
    assert_eq!(
        place_path(Path::new("/data"), "drive"),
        Path::new("/data/.azlin/windows/drive.json")
    );
}
