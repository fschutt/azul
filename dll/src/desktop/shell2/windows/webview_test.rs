//! Unit tests for Windows `WebView2` placement conversions and unavailable-runtime diagnostics.

use core::{cell::RefCell, ffi::c_void, ptr};

use azul_core::{
    geom::{LogicalPosition, LogicalRect, LogicalSize},
    webview::WebViewStorage,
};
use azul_layout::managers::webview::{WebViewId, WebViewPlacement, WebViewPlatform};

use super::{
    dlopen::{HRESULT, HWND, RECT},
    webview::{
        create_controller, is_quiet_failure, layout_in_container, physical, platform,
        unavailable_reason, user_data_folder, wide, Busy, Guid, Navigation, WantedView, WebView2,
        IID_ENVIRONMENT_10, WEBVIEW2_LOADER,
    },
};
use crate::desktop::shell2::common::DlError;

fn edges(r: RECT) -> (i32, i32, i32, i32) {
    (r.left, r.top, r.right, r.bottom)
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> LogicalRect {
    LogicalRect::new(LogicalPosition::new(x, y), LogicalSize::new(w, h))
}

#[test]
fn a_windows_window_hosts_its_web_views_in_webview2() {
    assert!(matches!(platform(), WebViewPlatform::Backend));
}

#[test]
fn a_page_does_not_go_on_while_the_app_answers_for_another() {
    assert_eq!(Busy::AppAnswers.navigation(), Navigation::Cancelled);
    assert_eq!(Busy::No.navigation(), Navigation::AskTheApp);
    assert_eq!(
        Busy::OwnCall.navigation(),
        Navigation::Goes,
        "the app ordered it"
    );
}

#[test]
fn a_missing_loader_says_in_which_folder_the_app_ships_it() {
    let reason = unavailable_reason(&WebView2::LoaderMissing(DlError::LibraryNotFound {
        name: WEBVIEW2_LOADER.to_string(),
        tried: vec![WEBVIEW2_LOADER.to_string()],
        suggestion: "LoadLibraryExW failed".to_string(),
    }))
    .expect("missing");
    assert!(reason.contains(WEBVIEW2_LOADER), "{reason}");
    assert!(reason.contains("in the folder webview2 next to the program"), "{reason}");
    assert!(!reason.contains("LoadLibraryExW"), "{reason}");
}

#[test]
fn a_loader_without_the_runtime_says_the_runtime_is_missing() {
    let reason = unavailable_reason(&WebView2::NoRuntime).expect("missing");
    assert!(reason.contains("WebView2 Runtime"), "{reason}");
    assert!(reason.contains("not installed"), "{reason}");
}

#[test]
fn an_installed_runtime_is_nothing_missing() {
    assert_eq!(unavailable_reason(&WebView2::Runtime("129.0.2792.65".to_string())), None);
}

#[test]
fn a_logical_rect_becomes_whole_device_pixels_edge_by_edge() {
    assert_eq!(edges(physical(rect(10.0, 20.0, 100.0, 50.0), 1.5)), (15, 30, 165, 105));
    // Edges round on their own, so two boxes that touch still touch.
    assert_eq!(edges(physical(rect(0.3, 0.0, 0.4, 1.0), 1.0)), (0, 0, 1, 1));
}

#[test]
fn the_clip_window_is_the_visible_part_and_the_page_keeps_its_box_inside_it() {
    // A 300x150 box scrolled 100px up under a clip at (0, 0) 300x100.
    let placement = WebViewPlacement {
        rect: rect(0.0, -50.0, 300.0, 150.0),
        clip: rect(0.0, 0.0, 300.0, 100.0),
        visible: true,
    };
    let (container, page) = layout_in_container(&placement, 2.0);
    assert_eq!(edges(container), (0, 0, 600, 200), "the clip, in the window");
    assert_eq!(edges(page), (0, -100, 600, 200), "the whole box, in the clip window");
}

#[test]
fn a_navigation_somebody_cancelled_is_no_failure() {
    assert!(is_quiet_failure(14), "COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED");
    assert!(!is_quiet_failure(13), "a host name that does not resolve is one");
    assert!(!is_quiet_failure(0), "an unknown error is one");
}

#[test]
fn a_wide_string_ends_in_a_nul() {
    assert_eq!(wide("ab"), vec![u16::from(b'a'), u16::from(b'b'), 0]);
    assert_eq!(wide(""), vec![0]);
}

#[test]
fn the_web_views_of_an_app_have_a_folder_of_the_app() {
    assert_eq!(
        user_data_folder(r"C:\Users\u\AppData\Local", "AzDrive"),
        r"C:\Users\u\AppData\Local\AzDrive\WebView2"
    );
}

/// What a stand-in for `WebView2`'s environment was asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Asked {
    PlainController,
    Options,
    InPrivate(i32),
    ControllerWithOptions,
}

thread_local! {
    static ASKED: RefCell<Vec<Asked>> = const { RefCell::new(Vec::new()) };
}

fn note(asked: Asked) -> HRESULT {
    ASKED.with(|all| all.borrow_mut().push(asked));
    0
}

unsafe extern "system" fn has_options(
    this: *mut c_void,
    iid: *const Guid,
    out: *mut *mut c_void,
) -> HRESULT {
    unsafe {
        assert!(*iid == IID_ENVIRONMENT_10);
        // One object stands for both interfaces and for the options.
        *out = this;
    }
    0
}

unsafe extern "system" fn has_no_options(
    _this: *mut c_void,
    _iid: *const Guid,
    _out: *mut *mut c_void,
) -> HRESULT {
    -1
}

unsafe extern "system" fn count(_this: *mut c_void) -> u32 {
    1
}

unsafe extern "system" fn plain(_this: *mut c_void, _on: HWND, _then: *mut c_void) -> HRESULT {
    note(Asked::PlainController)
}

unsafe extern "system" fn options(this: *mut c_void, out: *mut *mut c_void) -> HRESULT {
    unsafe { *out = this };
    note(Asked::Options)
}

unsafe extern "system" fn in_private(_this: *mut c_void, on: i32) -> HRESULT {
    note(Asked::InPrivate(on))
}

unsafe extern "system" fn with_options(
    _this: *mut c_void,
    _on: HWND,
    _options: *mut c_void,
    _then: *mut c_void,
) -> HRESULT {
    note(Asked::ControllerWithOptions)
}

type Query = unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> HRESULT;

/// Asks an environment that answers `query` for a view of `storage`, and what it was asked then.
fn ask_for(storage: WebViewStorage, query: Query) -> (Result<(), String>, Vec<Asked>) {
    let mut table = [0_usize; 23];
    table[0] = query as *const () as usize;
    table[1] = count as *const () as usize;
    table[2] = count as *const () as usize;
    table[3] = plain as *const () as usize;
    table[6] = in_private as *const () as usize;
    table[20] = options as *const () as usize;
    table[21] = with_options as *const () as usize;
    let object = table.as_ptr();
    let view = WantedView {
        storage,
        window: ptr::null_mut(),
        id: WebViewId(1),
        container: ptr::null_mut(),
    };
    ASKED.with(|all| all.borrow_mut().clear());
    let env = ptr::from_ref(&object).cast_mut().cast::<c_void>();
    let made = unsafe { create_controller(env, view) };
    (made, ASKED.with(RefCell::take))
}

/// The cookies of an ephemeral view stayed in a folder under `%TEMP%` after the app had ended.
#[test]
fn an_ephemeral_view_is_private_and_a_persistent_one_is_not() {
    let (made, asked) = ask_for(WebViewStorage::Ephemeral, has_options);
    assert_eq!(made, Ok(()));
    assert_eq!(
        asked,
        [
            Asked::Options,
            Asked::InPrivate(1),
            Asked::ControllerWithOptions
        ]
    );
    let (made, asked) = ask_for(WebViewStorage::Persistent, has_options);
    assert_eq!(made, Ok(()));
    assert_eq!(asked, [Asked::PlainController]);
}

#[test]
fn a_runtime_without_private_views_shows_no_ephemeral_one() {
    let (made, asked) = ask_for(WebViewStorage::Ephemeral, has_no_options);
    let reason = made.expect_err("no view, rather than one that keeps the cookies");
    assert!(reason.contains("too old"), "{reason}");
    assert!(asked.is_empty(), "{asked:?}");
}
