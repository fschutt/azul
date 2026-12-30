//! Source-text invariants for `shell2/ios` (which requires UIKit to run),
//! guarding against Objective-C runtime aborts, dropped input, and lifecycle
//! regressions. Each check documents the failure mode it prevents.

const IOS_MOD_RS: &str = include_str!("ios/mod.rs");
const IOS_A11Y_RS: &str = include_str!("ios/accessibility.rs");
const IOS_TEXT_INPUT_RS: &str = include_str!("ios/text_input.rs");
const IOS_CLIPBOARD_RS: &str = include_str!("ios/clipboard.rs");
const IOS_WEBVIEW_RS: &str = include_str!("ios/webview.rs");
const IOS_SYSTEM_FONT_RS: &str = include_str!("ios/system_font.rs");
const IOS_OPEN_URL_RS: &str = include_str!("ios/open_url.rs");
const IOS_SYSTEM_UI_RS: &str = include_str!("ios/system_ui.rs");
const NOTIFICATIONS_APPLE_RS: &str = include_str!("../notifications/apple.rs");
const IOS_SYSTEM_CONFIGURATION_RS: &str = include_str!("ios/system_configuration.rs");
const IOS_SYSTEM_CONFIGURATION_TABLE_RS: &str = include_str!("common/ios_system_configuration.rs");
const AUTH_APPLE_RS: &str = include_str!("../extra/auth_session/apple.rs");
const PERMISSION_IOS_RS: &str = include_str!("../extra/permission/ios.rs");
const GAMEPAD_APPLE_RS: &str = include_str!("../extra/gamepad/apple.rs");
const GEOLOCATION_IOS_RS: &str = include_str!("../extra/geolocation/ios.rs");
const MIC_APPLE_RS: &str = include_str!("../extra/audio/avfoundation_mic.rs");
const SENSORS_APPLE_SYNC_RS: &str = include_str!("../extra/sensors/apple.rs");
const SENSORS_MOD_RS: &str = include_str!("../extra/sensors/mod.rs");
const CAPABILITY_PUMP_RS: &str = include_str!("common/capability_pump.rs");
const FILE_PICKER_RS: &str = include_str!("../extra/file_picker/ios.rs");
const CAMERA_RS: &str = include_str!("../extra/camera/avfoundation.rs");
const AVF_AUTH_RS: &str = include_str!("../extra/camera/avf_auth.rs");
const SENSORS_APPLE_RS: &str = include_str!("../extra/sensors/apple.rs");
const SPEECH_APPLE_RS: &str = include_str!("../extra/speech/apple.rs");
const AUDIO_SINK_RS: &str = include_str!("../extra/audio/avfoundation_sink.rs");
const RUN_RS: &str = include_str!("run.rs");

/// The body of the first fn declared by `decl`, from its opening brace to the matching closing one.
fn body<'a>(source: &'a str, decl: &str) -> &'a str {
    let start = source
        .find(decl)
        .unwrap_or_else(|| panic!("`{decl}` not found - was it renamed?"));
    let open = start + source[start..].find('{').expect("a fn body");
    let mut depth = 0_usize;
    for (i, c) in source[open..].char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return &source[open..=open + i];
                }
            }
            _ => {}
        }
    }
    &source[open..]
}

fn at(haystack: &str, needle: &str, what: &str) {
    assert!(
        haystack.contains(needle),
        "{what}: `{needle}` is missing"
    );
}

/// The body of `make_layout_window`: the helper `IOSWindow::new` makes its layout window with, and so does a view
/// pushed over it (a second window of the app). What the window does before its first frame - the engine's gesture
/// numbers from UIKit's table, the system UI font in the registry - is done there, once for every window of the shell.
fn layout_window_maker() -> &'static str {
    let new = body(IOS_MOD_RS, "pub fn new(");
    at(new, "make_layout_window(", "IOSWindow::new");
    body(IOS_MOD_RS, "fn make_layout_window(")
}

/// The code of `source` without its comments (line comments, doc comments): what a ban on a call
/// has to look at, or a comment that explains the ban would trip it.
fn code_of(source: &str) -> String {
    source
        .lines()
        .map(|line| line.split("//").next().unwrap_or(""))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Objective-C runtime lookups (`Protocol::get`, `ClassDecl::new`) must degrade or log
/// instead of panicking/unwrapping, since unwinding through iOS frames aborts the app
/// (e.g., `UIApplicationDelegate` is absent by name on the iOS 26.2 simulator).
#[test]
fn the_ios_shell_does_not_unwrap_what_the_objective_c_runtime_hands_it() {
    for (file, source) in [
        ("ios/mod.rs", IOS_MOD_RS),
        ("ios/accessibility.rs", IOS_A11Y_RS),
        ("ios/text_input.rs", IOS_TEXT_INPUT_RS),
        ("ios/clipboard.rs", IOS_CLIPBOARD_RS),
        ("ios/webview.rs", IOS_WEBVIEW_RS),
        ("ios/system_font.rs", IOS_SYSTEM_FONT_RS),
        ("ios/system_ui.rs", IOS_SYSTEM_UI_RS),
        ("ios/open_url.rs", IOS_OPEN_URL_RS),
        ("extra/file_picker/ios.rs", FILE_PICKER_RS),
    ] {
        for (n, line) in code_of(source).lines().enumerate() {
            // The one documented exception: the trait's `prepare_callback_invocation` has no way
            // to answer "no layout window", and a window that dispatches a callback has one.
            if line.contains("Layout window must exist for callback invocation") {
                continue;
            }
            assert!(
                !line.contains(".unwrap()") && !line.contains(".expect("),
                "{file}:{}: `{}` - a panic aborts a phone app; handle the None/Err instead",
                n + 1,
                line.trim()
            );
        }
    }
}

/// UIKit gesture recognizers must disable `cancelsTouchesInView` (to keep scroll swipes
/// from cancelling touches mid-scroll) and `delaysTouchesEnded` (to avoid 300 ms tap delays).
#[test]
fn every_gesture_recognizer_of_the_ios_shell_only_observes_the_touches() {
    let install = body(IOS_MOD_RS, "unsafe fn install_gesture_recognizers(");
    at(install, "setCancelsTouchesInView: false", "install_gesture_recognizers");
    at(install, "setDelaysTouchesEnded: false", "install_gesture_recognizers");
    at(install, "setDelaysTouchesBegan: false", "install_gesture_recognizers");
    // Every recognizer goes through the one helper that does it.
    assert_eq!(
        install.matches("observe_only(r)").count(),
        2,
        "the basic recognizers (via attach_basic) and the four swipes (via attach_swipe)"
    );
    assert_eq!(
        install.matches("msg_send![view, addGestureRecognizer: r]").count(),
        2,
        "no recognizer is added anywhere but in the two helpers"
    );
}

/// Layout passes must preserve the keyboard inset from `UIKeyboardWillChangeFrameNotification`
/// and trigger relayout when safe-area insets change without changing bounds (e.g., orientation flips).
#[test]
fn a_layout_pass_of_the_ios_view_keeps_the_keyboard_inset_and_asks_for_a_layout_when_the_insets_move() {
    let pass = body(IOS_MOD_RS, "extern \"C\" fn layout_subviews(");
    at(pass, "safe_area_after_layout", "layout_subviews");
    assert!(
        !pass.contains("keyboard:"),
        "layout_subviews must not write the keyboard field: it belongs to the keyboard notification"
    );
    at(pass, "inset_changed", "layout_subviews");
    at(pass, "request_regeneration", "layout_subviews");
}

/// `becomeFirstResponder` / `resignFirstResponder` call back into the view synchronously and
/// `UITextInput` reads the window via the global pointer, so `display_tick` must dequeue and
/// invoke UIKit after releasing its borrow of the layout window.
#[test]
fn the_display_tick_calls_uikit_for_the_keyboard_outside_its_borrow_of_the_layout_window() {
    let tick = body(IOS_MOD_RS, "extern \"C\" fn display_tick(");
    let take = tick
        .find("take_soft_keyboard_request")
        .expect("display_tick takes the soft keyboard request");
    let call = tick
        .find("set_soft_keyboard_visible(visible)")
        .expect("display_tick raises or dismisses the keyboard");
    assert!(take < call);
    assert!(
        tick[..call].contains(".and_then(|lw| lw.text_edit_manager.take_soft_keyboard_request())"),
        "the request is taken by a closure that returns it, so the borrow ends before the call"
    );
    assert!(
        !tick[take..call].contains("if let Some(lw)"),
        "set_soft_keyboard_visible must not run inside an `if let Some(lw) = ...as_mut()`"
    );
}

/// `IosLaunch::debug_channel` carries the `AZ_E2E` receiver from `run()` to the delegate
/// so the display tick polls and runs queued debug/E2E commands instead of dropping them.
#[test]
fn the_debug_channel_of_an_ios_run_reaches_the_window_instead_of_being_dropped() {
    let run = body(RUN_RS, "#[cfg(target_os = \"ios\")]\npub fn run(");
    at(run, "debug_channel: _debug_request_rx.zip(_component_map)", "iOS run()");
    let launch = body(IOS_MOD_RS, "extern \"C\" fn did_finish_launching(");
    at(launch, "debug_channel,", "did_finish_launching destructures the launch value");
    at(launch, "register_debug_timer(&mut window", "did_finish_launching");
    // The timer is registered before the window is published to UIKit's callbacks.
    let register = launch.find("register_debug_timer").expect("registered");
    let publish = launch.find("AZUL_IOS_WINDOW = ").expect("published");
    assert!(register < publish);
}

/// Panics and launch failures write to the system log (visible in `log stream` / Console.app)
/// because iOS app `stderr` is discarded.
#[test]
fn a_panic_and_a_failed_launch_of_the_ios_app_are_written_to_the_system_log() {
    const LOGGING_RS: &str = include_str!("../logging.rs");
    at(
        LOGGING_RS,
        "crate::desktop::shell2::ios::system_log(&error_str)",
        "the panic hook",
    );
    let launch = body(IOS_MOD_RS, "pub unsafe fn launch_app(");
    at(launch, "system_log(", "launch_app");
    let finish = body(IOS_MOD_RS, "extern \"C\" fn did_finish_launching(");
    at(finish, "system_log(&message)", "did_finish_launching");
}

/// Event passes act only at the classified escalation level instead of rebuilding the DOM on
/// every scroll touch, IME commit, or repaint-only timer tick.
#[test]
fn the_ios_shell_acts_on_a_result_at_the_weight_the_pass_classified_it() {
    // One tail for every input site.
    let settle = body(IOS_MOD_RS, "fn settle(window: &mut IOSWindow");
    at(settle, "apply_event_result(result)", "settle");
    assert!(!settle.contains("RefreshDom"), "settle must not rebuild the DOM by itself");

    let apply = body(IOS_MOD_RS, "pub(crate) fn apply_event_result(");
    at(apply, "frame_step(result)", "apply_event_result");
    at(apply, "incremental_relayout_dispatching(", "apply_event_result");
    at(apply, "request_relayout_only()", "apply_event_result");

    // The touch path goes through it and writes no DOM rebuild of its own.
    let touch = body(IOS_MOD_RS, "fn handle_touch(");
    at(touch, "settle(window, r)", "handle_touch");
    assert!(
        !touch.contains("RelayoutReason::RefreshDom"),
        "handle_touch must not rebuild the DOM per touch event"
    );

    // A timer tick requesting redraw triggers a repaint.
    let tick = body(IOS_MOD_RS, "extern \"C\" fn display_tick(");
    at(tick, "window.needs_rerender = true", "display_tick");
    assert!(
        !tick.contains("RelayoutReason::RefreshDom"),
        "display_tick must not force a DOM rebuild on every timer tick"
    );
    at(
        tick,
        "regeneration_pending() || window.needs_rerender",
        "display_tick presents a pending repaint as well as a pending regeneration",
    );

    // A relayout that was already performed is not thrown away by a regeneration.
    let layer = body(IOS_MOD_RS, "fn present_pending_frame(");
    let only = layer.find("take_relayout_only()").expect("the frame function reads relayout-only");
    let regenerate = layer.find("regeneration_pending()").expect("and the regeneration");
    assert!(only < regenerate, "relayout-only is tested before the regeneration request");
}

/// Native gestures must be injected, snapshotted, and dispatched in an immediate pass
/// (matching macOS) rather than waiting for a deferred DOM rebuild.
#[test]
fn a_recognized_ios_gesture_is_dispatched_by_a_pass_of_its_own() {
    let inject = body(IOS_MOD_RS, "fn inject(window: &mut IOSWindow");
    in_order(
        inject,
        "inject_native_gesture(gesture)",
        "snapshot_window_state_baseline(",
        "inject",
    );
    in_order(inject, "snapshot_window_state_baseline(", "process_window_events(0)", "inject");
    in_order(inject, "process_window_events(0)", "settle(window, result)", "inject");
}

/// Pen pressure and tilt are written before the touch dispatch pass so callbacks read the
/// current sample instead of the prior one.
#[test]
fn the_pen_state_of_an_ios_touch_is_written_before_the_pass_that_reads_it() {
    let touch = body(IOS_MOD_RS, "fn handle_touch(");
    in_order(
        touch,
        "update_pen_state_full(",
        "first_finger::deliver(",
        "handle_touch",
    );
}

fn in_order(haystack: &str, first: &str, then: &str, what: &str) {
    let a = haystack
        .find(first)
        .unwrap_or_else(|| panic!("{what}: `{first}` is missing"));
    let b = haystack
        .find(then)
        .unwrap_or_else(|| panic!("{what}: `{then}` is missing"));
    assert!(a < b, "{what}: `{first}` must come before `{then}`");
}

/// Appearance must be read from the view's own `traitCollection`, since
/// `UITraitCollection.current` is undefined inside `display_tick`.
#[test]
fn the_ios_shell_reads_the_appearance_from_the_view_not_from_the_current_trait_collection() {
    assert!(
        !code_of(IOS_MOD_RS).contains("currentTraitCollection"),
        "UITraitCollection.currentTraitCollection is undefined outside UIKit's own callbacks"
    );
    let probe = body(IOS_MOD_RS, "unsafe fn probe_user_interface_style(");
    at(probe, "msg_send![view, traitCollection]", "probe_user_interface_style");
}

/// `CallbackInfo` on iOS must carry the real window handle so web-auth and document-picker
/// anchors do not fall back to deprecated `[UIApplication keyWindow]`.
#[test]
fn a_callback_of_an_ios_window_carries_the_real_window_handle() {
    let prepare = body(IOS_MOD_RS, "fn prepare_callback_invocation(");
    at(prepare, "self.get_raw_window_handle()", "prepare_callback_invocation");
    assert!(
        !prepare.contains("null_mut()"),
        "prepare_callback_invocation must not hand out null handles"
    );
}

/// Edit menu validation must check `UIPasteboard.hasStrings` instead of reading `string`
/// (which triggers iOS 14+ paste banners and iOS 16+ permission prompts).
#[test]
fn the_ios_edit_menu_asks_the_pasteboard_whether_it_has_strings_without_reading_them() {
    let has_text = body(IOS_CLIPBOARD_RS, "pub fn has_text()");
    at(has_text, "hasStrings", "has_text");
    assert!(
        !has_text.contains("get_clipboard_content") && !has_text.contains("string]"),
        "has_text must not read the pasteboard's contents"
    );
}

/// A copied password stays on the phone and goes away by itself: without the first the shared clipboard takes it to the
/// person's Mac, where a history keeps it, and without the second it lies there until the next copy.
#[test]
fn a_password_copied_on_ios_stays_on_the_phone_and_ends() {
    let options = body(IOS_CLIPBOARD_RS, "unsafe fn options_of_a_secret()");
    at(
        options,
        "forKey: UIPasteboardOptionLocalOnly",
        "options_of_a_secret",
    );
    at(
        options,
        "forKey: UIPasteboardOptionExpirationDate",
        "options_of_a_secret",
    );
    let write = body(IOS_CLIPBOARD_RS, "pub fn write_copy(");
    let (_, secret) = write
        .split_once("Secrecy::Secret =>")
        .expect("write_copy has a way for a secret");
    at(
        secret,
        "setItems: items options: options",
        "the way of a secret in write_copy",
    );
}

/// `setItems:` returns nothing. "Done" would be a guess, and both ways to find out are wrong at this place: `changeCount` goes up
/// only at the end of the event loop, so every copy would look refused, and reading the items asks the person about a paste.
#[test]
fn a_copy_on_ios_does_not_claim_more_than_ios_says() {
    let write = code_of(body(IOS_CLIPBOARD_RS, "pub fn write_copy("));
    at(&write, "Published::NotYet(", "write_copy");
    for wrong in [
        "Published::Done",
        "changeCount",
        "read_payload",
        "[pb, items]",
    ] {
        assert!(!write.contains(wrong), "write_copy must not use {wrong}");
    }
    // The receipt is taken before the copy, or the number would never be another one.
    let receipt = write.find("change_count(").expect("write_copy takes a receipt");
    let handed_over = write.find("setItems:").expect("write_copy hands the items over");
    assert!(receipt < handed_over, "the receipt is from before the copy");
    // A later pass compares, and it reads no content either.
    let later = code_of(body(IOS_CLIPBOARD_RS, "pub fn copy_outcome("));
    for wrong in ["read_payload", "items", "string"] {
        assert!(!later.contains(wrong), "copy_outcome must not use {wrong}");
    }
}

/// File picker must look up `UTType` by identifier rather than calling `performSelector:`
/// on global C constants (which raises an aborting unrecognized-selector exception).
#[test]
fn the_ios_file_picker_asks_uttype_only_for_selectors_that_exist() {
    let code = code_of(FILE_PICKER_RS);
    assert!(!code.contains("performSelector"), "no performSelector: on UTType");
    assert!(
        !code.contains("Sel::register("),
        "no selector is built at run time (a NUL in the name is a panic)"
    );
    assert!(
        !code.contains("class!(UTType)"),
        "class! panics when UniformTypeIdentifiers is not loaded: Class::get"
    );
    for missing in ["UTType), data]", "UTType), folder]"] {
        assert!(!code.contains(missing), "+[UTType ...] has no such class method: {missing}");
    }
    at(&code, "typeWithIdentifier:", "the picker");
    at(&code, "uti_query_for_descriptor(descriptor)", "the picker");
    // A folder opened in place is security-scoped; the caller only receives a path.
    at(&code, "startAccessingSecurityScopedResource", "the picker's delegate");
}

/// `AzulView` must call `[super layoutSubviews]` directly on `UIView` (avoiding KVO recursion
/// from `[self superclass]`), handle `pressesCancelled:`, and attach its display link to
/// common run-loop modes so tracking scrolls/menus does not stall rendering.
#[test]
fn the_ios_view_follows_uikits_documented_override_and_run_loop_rules() {
    let layout = body(IOS_MOD_RS, "extern \"C\" fn layout_subviews(");
    at(layout, "super(this_mut, class!(UIView)), layoutSubviews", "layout_subviews");

    let forward = body(IOS_MOD_RS, "unsafe fn forward_presses_to_super(");
    assert!(
        !code_of(forward).contains("superclass]"),
        "the superclass is the UIView constant, not [self superclass]"
    );
    assert_eq!(forward.matches("super(this_mut, class!(UIView))").count(), 3);
    at(IOS_MOD_RS, "sel!(pressesCancelled:withEvent:)", "the view class");
    at(IOS_MOD_RS, "fn release_pressed_keys(", "the shell");
    let resign = body(IOS_MOD_RS, "extern \"C\" fn app_will_resign_active(");
    at(resign, "release_pressed_keys(window)", "applicationWillResignActive:");

    let link = body(IOS_MOD_RS, "unsafe fn install_display_link(");
    at(link, "NSRunLoopCommonModes", "install_display_link");
    assert!(
        !link.contains("kCFRunLoopDefaultMode"),
        "a display link in the default mode alone stops during tracking"
    );

    // The iOS 17.5 spelling of the pencil tap is handled next to the deprecated one.
    at(IOS_MOD_RS, "sel!(pencilInteraction:didReceiveTap:)", "the view class");
    at(IOS_MOD_RS, "sel!(pencilInteractionDidTap:)", "the view class");
}

/// `UITextInteraction` is attached only while an editable node has focus so its gesture
/// recognizers do not intercept taps on non-editable buttons.
#[test]
fn the_ios_text_interaction_belongs_to_the_view_only_while_text_is_being_edited() {
    let create = body(IOS_MOD_RS, "pub fn new(\n        mut options: WindowCreateOptions,");
    assert!(
        !create.contains("addInteraction: interaction];\n                    text_interaction"),
        "the text interaction is created in new(), not added"
    );
    let keyboard = body(IOS_MOD_RS, "pub fn set_soft_keyboard_visible(visible: bool)");
    in_order(keyboard, "addInteraction: interaction", "becomeFirstResponder", "set_soft_keyboard_visible");
    in_order(keyboard, "resignFirstResponder", "removeInteraction: interaction", "set_soft_keyboard_visible");
}

/// A keyboard another app raised (iPad multitasking tells every visible app) is not this app's.
#[test]
fn the_ios_keyboard_notification_ignores_another_apps_keyboard() {
    let frame = body(IOS_MOD_RS, "extern \"C\" fn ui_keyboard_frame_changed(");
    at(frame, "UIKeyboardIsLocalUserInfoKey", "ui_keyboard_frame_changed");
    at(frame, "keyboard_event_is_ours(is_local)", "ui_keyboard_frame_changed");
}

/// Backspace and Enter of the soft keyboard are KEYS: a paragraph is joined or split, a form is sent, a field hears them
/// (`android_core::ime_edit`). UIKit says them as text, also for a hardware keyboard that has said them as presses already: a
/// press in a text counts nothing, or each deletes and breaks twice.
#[test]
fn backspace_and_enter_of_the_soft_keyboard_are_keys_and_count_once() {
    at(body(IOS_TEXT_INPUT_RS, "extern \"C\" fn delete_backward("), "ImeEdit::Backspace", "delete_backward");
    at(body(IOS_TEXT_INPUT_RS, "extern \"C\" fn insert_text("), "ImeEdit::Commit(typed)", "insert_text");
    at(body(IOS_TEXT_INPUT_RS, "fn type_text("), "is_editing(window)", "type_text");
    let presses = code_of(body(IOS_MOD_RS, "fn handle_presses("));
    at(&presses, "text_input::is_editing(window)", "handle_presses");
    at(&presses, "VirtualKeyCode::Return | azul_core::window::VirtualKeyCode::Back", "handle_presses");
}

/// UIKit's positions are UTF-16 units and the engine's are bytes: every position the text-input
/// methods take or hand out crosses the bridge, and none is sliced or stepped as if both were
/// the same unit.
#[test]
fn the_ios_text_input_converts_between_utf16_units_and_bytes_at_every_seam() {
    let code = code_of(IOS_TEXT_INPUT_RS);
    for needle in [
        "utf16_offset_to_byte(",
        "byte_offset_to_utf16(",
        "utf16_range_to_bytes(",
        "position_from_offset(",
        "one_character_around(",
    ] {
        at(&code, needle, "text_input.rs");
    }
    assert!(
        !code.contains("clamp_to_char_boundary"),
        "a UTF-16 offset becomes a byte offset on a boundary by construction"
    );
    // The marked text's selection is UTF-16 relative to the marked string.
    let marked = body(IOS_TEXT_INPUT_RS, "extern \"C\" fn set_marked_text(");
    at(marked, "utf16_range_to_bytes(&text", "set_marked_text");
    // The range replacement counts characters, not bytes.
    let replace = body(IOS_TEXT_INPUT_RS, "extern \"C\" fn replace_range_with_text(");
    at(replace, "chars().count()", "replace_range_with_text");
    assert!(!code_of(replace).contains("0..(end - start)"));
}

/// CPU renderer pixels are sRGB and must be presented in an sRGB Core Graphics color space
/// rather than a device color space (Display P3), which oversaturates colors.
#[test]
fn the_ios_frame_is_presented_in_the_srgb_colour_space() {
    // the picture reaches the layer in `blit_last_frame` (the end of `present_pending_frame`, and the GPU path's warm-up picture): one space for both
    at(body(IOS_MOD_RS, "fn present_pending_frame("), "blit_last_frame(window, layer);", "present_pending_frame");
    let layer = body(IOS_MOD_RS, "fn blit_last_frame(");
    at(layer, "CGColorSpaceCreateWithName(kCGColorSpaceSRGB)", "blit_last_frame");
}

/// Newer device-type symbols (`AVCaptureDeviceTypeExternal`, `AVCaptureDeviceTypeContinuityCamera`,
/// `AVCaptureDeviceTypeExternalUnknown`) must be resolved via `dlsym` rather than strong
/// `extern static` imports that cause dyld launch failures below iOS 17 (`ios_symbol_gate.py`).
#[test]
fn the_camera_does_not_import_device_types_newer_than_the_deployment_target() {
    let code = code_of(CAMERA_RS);
    for newer in [
        "AVCaptureDeviceTypeExternal",
        "AVCaptureDeviceTypeExternalUnknown",
        "AVCaptureDeviceTypeContinuityCamera",
    ] {
        assert!(
            !code.contains(&format!("addr_of!({newer})")) && !code.contains(&format!("{newer},")),
            "{newer} must not be an extern static: dlsym it"
        );
    }
    at(&code, "dlsym(RTLD_DEFAULT", "the camera's device types");
}

/// Camera, microphone, and motion backends check `info_plist` for required usage descriptions
/// before requesting access and report missing keys as unavailable rather than crashing.
#[test]
fn the_protected_requests_of_the_ios_build_check_their_purpose_string_first() {
    let auth = code_of(AVF_AUTH_RS);
    assert_eq!(
        auth.matches("request_would_stop_the_process(key)").count(),
        2,
        "the blocking and the non-blocking request both ask first"
    );
    at(&auth, "missing_key_message(", "avf_auth");
    let request = auth.find("requestAccessForMediaType_completionHandler(media").expect("a request");
    let check = auth.find("request_would_stop_the_process(key)").expect("a check");
    assert!(check < request, "the check comes before the first request");

    // The barometer and the step counter are started one by one, each only after the Motion purpose-string check
    // (`motion_key_blocks`), and only for an app that reads them.
    let check = body(SENSORS_APPLE_RS, "fn motion_key_blocks(");
    at(check, "request_would_stop_the_process(keys::MOTION)", "motion_key_blocks");
    let barometer = body(SENSORS_APPLE_RS, "fn start_barometer(");
    in_order(
        barometer,
        "motion_key_blocks(",
        "CMAltimeter::isRelativeAltitudeAvailable()",
        "start_barometer",
    );
    let steps = body(SENSORS_APPLE_RS, "fn start_steps(");
    in_order(
        steps,
        "motion_key_blocks(",
        "startPedometerUpdatesFromDate_withHandler",
        "start_steps",
    );
}

/// Audio input and output configure an appropriate `AVAudioSession` before initializing
/// their audio engines so recording and playback are not blocked by defaults or Ring/Silent.
#[test]
fn the_audio_users_of_the_ios_build_set_an_audio_session_before_their_engine() {
    let mic = body(SPEECH_APPLE_RS, "unsafe fn start() -> Result<Self, (Outcome, String)>");
    in_order(
        mic,
        "SessionUse::Record",
        "msg_send![engine, inputNode]",
        "AppleMicrophone::start",
    );
    let sink = body(AUDIO_SINK_RS, "pub(super) fn open(rate: u32, channels: u16, device: Option<u32>)");
    in_order(
        sink,
        "SessionUse::Playback",
        "Self::start(rate, channels, ",
        "AvfSink::open",
    );
    let start = body(AUDIO_SINK_RS, "    fn start(rate: u32, channels: u16, device: Option<u32>)");
    at(start, "AVAudioEngine::new()", "AvfSink::start");
}

/// The keyboard hangs on `UIKeyInput` and `UITextInput`: when neither the name nor the classes
/// that adopt them yield a protocol object, they are registered by name (conformance is by name),
/// not skipped.
#[test]
fn the_keyboard_protocols_are_registered_by_name_when_the_runtime_has_none() {
    let class = body(IOS_MOD_RS, "fn get_or_create_view_class()");
    assert_eq!(
        class.matches("register_protocol_by_name(").count(),
        2,
        "UIKeyInput and UITextInput"
    );
    at(IOS_MOD_RS, "fn register_protocol_by_name(", "the shell");
    at(IOS_MOD_RS, "ProtocolDecl::new(name)", "register_protocol_by_name");
}

/// The notification name, the user-info keys and the run-loop mode are exported constants: they
/// are linked, not rebuilt from a C string holding their conventional value.
#[test]
fn the_ios_shell_links_the_exported_constants_it_names() {
    let code = code_of(IOS_MOD_RS);
    for literal in [
        "b\"UIKeyboardWillChangeFrameNotification",
        "b\"UIKeyboardFrameEndUserInfoKey",
        "b\"UIKeyboardIsLocalUserInfoKey",
        "b\"kCFRunLoopDefaultMode",
    ] {
        assert!(!code.contains(literal), "{literal}: link the constant");
    }
    for linked in [
        "static UIKeyboardWillChangeFrameNotification",
        "static UIKeyboardFrameEndUserInfoKey",
        "static UIKeyboardIsLocalUserInfoKey",
        "static NSRunLoopCommonModes",
    ] {
        at(&code, linked, "the extern blocks of the iOS shell");
    }
}

/// Which finger is the mouse is the rule of every platform (`first_finger::FirstFinger::step`, tested there): the touch
/// handler tells it the fingers and moves no mouse itself.
#[test]
fn the_touch_handler_leaves_the_mouse_to_the_first_finger_of_every_platform() {
    let touch = body(IOS_MOD_RS, "fn handle_touch(");
    let code = code_of(touch);
    in_order(
        touch,
        "snapshot_window_state_baseline(",
        "first_finger::tell_the_mouse(",
        "handle_touch",
    );
    in_order(
        touch,
        "ts.num_touches = ts.touch_points.len()",
        "first_finger::tell_the_mouse(",
        "handle_touch",
    );
    in_order(
        touch,
        "first_finger::tell_the_mouse(",
        "first_finger::deliver(",
        "handle_touch",
    );
    for own in ["left_down =", "cursor_position =", "push_hit_test("] {
        assert!(
            !code.contains(own),
            "handle_touch: `{own}` is the business of `first_finger`"
        );
    }
}

/// App delegate implements `applicationDidReceiveMemoryWarning:` and releases frame-pool
/// allocations to prevent OS memory termination.
#[test]
fn the_ios_delegate_answers_a_memory_warning_by_releasing_what_it_can() {
    at(IOS_MOD_RS, "sel!(applicationDidReceiveMemoryWarning:)", "the app delegate class");
    let warning = body(IOS_MOD_RS, "extern \"C\" fn app_did_receive_memory_warning(");
    at(warning, "FrameBufferPool::new()", "app_did_receive_memory_warning");
}

/// The touch handler gives `first_finger` UIKit's threshold and the phase, so that a trembling finger does not scroll or lose
/// its tap and `touchesCancelled:` is no lift; the pan waits for the threshold too.
#[test]
fn the_touch_handler_applies_the_touch_slop_and_never_clicks_a_cancelled_gesture() {
    let touch = body(IOS_MOD_RS, "fn handle_touch(");
    let code = code_of(touch);
    for needed in [
        "0 => TouchPhase::Began",
        "1 => TouchPhase::Moved",
        "2 => TouchPhase::Ended",
        "_ => TouchPhase::Cancelled",
        "phase: touch_phase",
        "slop: UIKIT_GESTURES.pan_threshold_points",
        "SlopMove::Hold",
        "SlopMove::Start",
    ] {
        assert!(code.contains(needed), "handle_touch: `{needed}` is missing");
    }
}

/// Render requests target the `CALayer` (`request_display`) rather than `UIView::setNeedsDisplay`
/// (which is ignored without `drawRect:`), and `display_tick` drives `present_pending_frame`
/// directly instead of waiting on Core Animation callbacks.
#[test]
fn a_frame_is_requested_from_the_layer_and_the_display_tick_produces_it_itself() {
    for (file, source) in [("ios/mod.rs", IOS_MOD_RS), ("ios/webview.rs", IOS_WEBVIEW_RS)] {
        let code = code_of(source);
        let mut rest = code.as_str();
        let mut sends = 0;
        while let Some(at) = rest.find("setNeedsDisplay") {
            sends += 1;
            rest = &rest[at + "setNeedsDisplay".len()..];
        }
        assert_eq!(
            sends, 1,
            "{file}: a redraw request is sent to the layer (one place: `request_display`, the web views' report), never to the view itself"
        );
    }
    at(
        &code_of(IOS_WEBVIEW_RS),
        "msg_send![self.wake_view, layer]",
        "the web views' report asks the render view's layer",
    );
    let request = body(IOS_MOD_RS, "unsafe fn request_display(");
    at(request, "msg_send![view, layer]", "request_display: the layer of the view");
    at(request, "setNeedsDisplay", "request_display");
    let layer_delegate = body(IOS_MOD_RS, "extern \"C\" fn display_layer(");
    at(layer_delegate, "present_pending_frame(", "displayLayer: delegates to the one frame function");
    let tick = body(IOS_MOD_RS, "extern \"C\" fn display_tick(");
    let tick_code = code_of(tick);
    assert!(
        tick_code.contains("present_pending_frame("),
        "the display tick produces the owed frame itself: the first layout does not wait for Core Animation to ask"
    );
}

/// CoreText's `AvailableFonts` omits San Francisco on iOS, so the window registers the
/// system UI font file before its first layout when absent from the registry.
#[test]
fn the_ios_window_registers_the_system_ui_font_the_scan_does_not_list() {
    let made = layout_window_maker();
    at(made, "system_font::ensure_system_ui_font(registry)", "make_layout_window");
    let font = code_of(IOS_SYSTEM_FONT_RS);
    for needed in [
        "CTFontCreateUIFontForLanguage(",
        "kCTFontURLAttribute",
        "registry.query(&wanted).is_some()",
        "FcParseFontPatterns(",
        "registry.insert_font(",
        "SYSTEM_FONT_FAMILY",
    ] {
        assert!(font.contains(needed), "ios/system_font.rs: `{needed}` is missing");
    }
    let known = font.find("registry.query(&wanted).is_some()").expect("asks the registry first");
    let read = font.find("std::fs::read(").expect("reads the file");
    assert!(known < read, "the file is read only when the registry does not know the family");
}

/// `GameController.framework` is not linked into iOS apps, so `GCController` must be looked
/// up via a helper that `dlopen`s the framework first and returns `None` if absent.
#[test]
fn the_gamepad_backend_loads_game_controller_before_it_looks_up_its_class() {
    let code = code_of(GAMEPAD_APPLE_RS);
    assert!(!code.contains("class!(GCController)"), "a panic in a phone app is an abort");
    assert_eq!(
        code.matches("Class::get(\"GCController\")").count(),
        1,
        "one lookup, in `game_controller_class`"
    );
    let helper = body(GAMEPAD_APPLE_RS, "fn game_controller_class(");
    in_order(helper, "game_controller()?", "Class::get(\"GCController\")", "game_controller_class");
}

/// CoreLocation delegate forwards errors (`didFailWithError:`), uses `CLLocation.timestamp`,
/// drops negative-accuracy fixes, and logs missing `Info.plist` purpose strings.
#[test]
fn the_ios_location_delegate_reports_failures_and_the_fixs_own_time() {
    let code = code_of(GEOLOCATION_IOS_RS);
    for needed in [
        "sel!(locationManager:didFailWithError:)",
        "push_error(",
        "msg_send![loc, timestamp]",
        "timeIntervalSince1970",
        "if h_acc < 0.0",
        "missing_key_message(",
        "keys::LOCATION_WHEN_IN_USE",
    ] {
        assert!(code.contains(needed), "extra/geolocation/ios.rs: `{needed}` is missing");
    }
}

/// Reads the sample buffer format via `read_asbd` on every buffer (iOS `AVCaptureAudioDataOutput`
/// defaults to 16-bit signed PCM rather than macOS HAL's `f32`).
#[test]
fn the_microphone_reads_the_format_of_its_samples_on_ios_too() {
    let code = code_of(MIC_APPLE_RS);
    let ios_reader = code
        .split("fn read_asbd(")
        .nth(2)
        .expect("a second read_asbd: the one that is not macOS's");
    assert!(
        ios_reader.contains("CMAudioFormatDescriptionGetStreamBasicDescription("),
        "the non-macOS read_asbd must ask CoreMedia, not answer None"
    );
    assert!(
        !ios_reader.trim_start().starts_with("_sample_buffer: &CMSampleBuffer) -> Option<Asbd> {\n    None"),
        "the stub that answered None is gone"
    );
}

/// CoreMotion sensors remain idle at launch, start only on active leases/subscriptions,
/// disable proximity monitoring when unused, and stop on background transition.
#[test]
fn the_ios_sensors_start_on_demand_and_stop_when_nobody_reads_them() {
    let pump = code_of(CAPABILITY_PUMP_RS);
    assert!(pump.contains("sensors::sync(&lw.app_services.sensors, listeners)"), "the pump syncs what is wanted");
    assert!(
        !pump.contains("sensors::ensure_started("),
        "the pump no longer starts everything for a listener"
    );
    let apple = code_of(SENSORS_APPLE_SYNC_RS);
    for needed in [
        "pub fn sync(",
        "fn start_barometer(",
        "fn start_steps(",
        "fn stop_proximity(",
        "fn stop_motion(",
        "stopAccelerometerUpdates()",
        "setProximityMonitoringEnabled: false",
        "wanted.barometer",
        "wanted.steps",
        "wanted.proximity",
    ] {
        assert!(apple.contains(needed), "extra/sensors/apple.rs: `{needed}` is missing");
    }
    assert!(!apple.contains("pub fn start("), "there is no start-everything call on Apple");
    let sync = body(SENSORS_MOD_RS, "pub fn sync(");
    assert!(sync.contains("wanted_any(&[SensorKind::Barometer])"), "the barometer is wanted by a read of the barometer only");
    let background = body(IOS_MOD_RS, "extern \"C\" fn app_did_enter_background(");
    at(background, "sensors::pause(", "app_did_enter_background");
}

/// `Url::open` delegates to `azul_ios_open_url`, dispatching onto the main queue for
/// `UIApplication` and checking constructed URL/string objects for nil.
#[test]
fn url_open_on_ios_asks_uikit_on_the_main_thread() {
    let code = code_of(IOS_OPEN_URL_RS);
    for needed in [
        "pub fn azul_ios_open_url(",
        "#[no_mangle]",
        "isMainThread",
        "dispatch_async_f(",
        "openURL: nsurl options: options completionHandler:",
        "URLWithString:",
        "if nsurl.is_null()",
        "CString::new(",
        "resolve_open_alias(url)",
    ] {
        assert!(code.contains(needed), "ios/open_url.rs: `{needed}` is missing");
    }
    // the alias is resolved before anything reads the URL (the main thread asks, or the queue is handed it)
    let hook = body(&code, "pub fn azul_ios_open_url(");
    in_order(hook, "resolve_open_alias(url)", "on_main_thread()", "azul_ios_open_url");
    at(IOS_MOD_RS, "mod open_url;", "the iOS shell declares the opener");
}

/// Defines all 23 iOS-unavailable `SystemConfiguration` symbols referenced by `iroh`
/// (`ios/system_configuration.rs`, table in `common/ios_system_configuration.rs`) as
/// non-panicking unconfigured stubs so `ios_symbol_gate.py` passes.
#[test]
fn every_systemconfiguration_symbol_the_gate_listed_is_defined_by_the_ios_shell() {
    let table = code_of(IOS_SYSTEM_CONFIGURATION_TABLE_RS);
    let shim = code_of(IOS_SYSTEM_CONFIGURATION_RS);
    // the rows of the table: `symbol("<name>", ShimKind::<kind>, <user>),`
    let names: Vec<&str> = table
        .lines()
        .filter_map(|line| line.trim().strip_prefix("symbol(\"")?.split('"').next())
        .collect();
    assert_eq!(names.len(), 23, "the table lists the 23 symbols of the gate: {names:?}");
    for name in &names {
        if name.starts_with("kSC") {
            // a constant: one of the names handed to `constants!`
            at(&shim, &format!("    {name},"), "ios/system_configuration.rs: the constants! list");
        } else {
            at(&shim, &format!("pub extern \"C\" fn {name}("), "ios/system_configuration.rs");
        }
    }
    // 15 functions + the macro that defines the 8 constants, each exported under its C name
    assert_eq!(shim.matches("#[no_mangle]").count(), 16, "every definition is exported under its C name");
    // the constructor that fills the constants before main, and the immortal object they hold
    at(&shim, "#[link_section = \"__DATA,__mod_init_func\"]", "the constants are set by the loader's initialiser list");
    at(&shim, "let null_object = kCFNull;", "the constants hold CFNull (immortal: released once per store built)");
    // a phone app aborts on a panic, and these functions are called from the dependencies' threads
    for banned in [".unwrap()", ".expect(", "panic!", "unreachable!", "todo!"] {
        assert!(!shim.contains(banned), "ios/system_configuration.rs must not contain `{banned}`");
    }
    // not for Mac Catalyst (the real functions exist there), and declared by the shell
    in_order(IOS_MOD_RS, "#[cfg(not(target_abi = \"macabi\"))]", "mod system_configuration;", "ios/mod.rs");
}

/// Registers `ASWebAuthenticationPresentationContextProviding` dynamically if absent from the
/// Objective-C runtime and returns unavailable if presentation fails to attach.
#[test]
fn the_web_sign_in_makes_its_protocol_when_the_runtime_has_none() {
    let code = code_of(AUTH_APPLE_RS);
    for needed in [
        "AnyProtocol::get(name).or_else(",
        "ProtocolBuilder::new(name)",
        "builder.register()",
        "if !AnchorProvider::attach_protocol()",
        "class_addProtocol(",
    ] {
        assert!(code.contains(needed), "extra/auth_session/apple.rs: `{needed}` is missing");
    }
}

/// iOS permission backend prompts one capability per `Subscribe` (with `Always` distinct
/// from `WhenInUse` for background location) and probes cached status without spawning managers.
#[test]
fn the_ios_permission_backend_requests_one_capability_at_a_time_and_reads_quietly() {
    let code = code_of(PERMISSION_IOS_RS);
    for needed in [
        "pub fn request(capability: Capability)",
        "Capability::Camera =>",
        "Capability::Microphone =>",
        "Capability::Geolocation =>",
        "Capability::GeolocationBackground =>",
        "Capability::Notifications =>",
        "request_av_access_nonblocking(true",
        "request_av_access_nonblocking(false",
        "msg_send![cls, authorizationStatus]",
    ] {
        assert!(code.contains(needed), "extra/permission/ios.rs: `{needed}` is missing");
    }
    let status = body(PERMISSION_IOS_RS, "fn cl_status(");
    assert!(!status.contains("msg_send![cls, new]"), "no manager is made per probe: the status is a class method");
    assert!(
        status.contains("PermissionState::NotDetermined") && !status.contains("PermissionState::Denied\n                } else"),
        "a when-in-use grant is not a refusal of the background capability"
    );
    // `Subscribe` requests only the specified capability (except Location, handled by geolocation); `Release` is a no-op.
    let event = body(PERMISSION_IOS_RS, "pub fn handle_event(");
    at(event, "PermissionDiffEvent::Subscribe { capability, .. }", "handle_event");
    at(event, "Capability::Geolocation | Capability::GeolocationBackground => {}", "handle_event");
    at(event, "other => request(*other)", "handle_event");
    assert!(!event.contains("Release"), "a release asks nothing (and gives nothing back)");
    // the request path is the only one that asks: the probes never do
    let probe = body(PERMISSION_IOS_RS, "pub fn probe_status(");
    for asking in ["requestAccess", "requestWhenInUse", "requestAlways", "request_av_access", "request_permission"] {
        assert!(!probe.contains(asking), "probe_status must never ask ({asking})");
    }
}

/// The engine's gesture detection takes UIKit's numbers (one table, `ios_logic::UIKIT_GESTURES`) at window creation, and the
/// touch handler's slop is the table's pan threshold, not a number of its own.
#[test]
fn the_ios_window_feeds_the_engines_gesture_config_from_uikits_numbers() {
    let made = layout_window_maker();
    for needed in [
        "set_gesture_config(",
        "UIKIT_GESTURES.pan_threshold_points",
        "UIKIT_GESTURES.long_press_ms",
        "UIKIT_GESTURES.long_press_movement_points",
        "UIKIT_GESTURES.double_tap_ms",
    ] {
        assert!(made.contains(needed), "make_layout_window: `{needed}` is missing");
    }
    let touch = body(IOS_MOD_RS, "fn handle_touch(");
    at(touch, "UIKIT_GESTURES.pan_threshold_points", "handle_touch");
    assert!(!code_of(touch).contains("10.0"), "the slop is the table's, not a literal");
}

/// Every OS permission prompt logs `"OS prompt"` before triggering so `ios_sim_selftest.py`
/// can verify that fresh launches do not trigger unexpected permission dialogs.
#[test]
fn every_place_the_ios_shell_asks_the_system_for_a_permission_says_so_in_the_log_first() {
    for (file, source, asks) in [
        (
            "extra/geolocation/ios.rs",
            GEOLOCATION_IOS_RS,
            &["requestWhenInUseAuthorization", "requestAlwaysAuthorization"][..],
        ),
        ("notifications/apple.rs", NOTIFICATIONS_APPLE_RS, &["requestAuthorizationWithOptions"][..]),
        ("extra/speech/apple.rs", SPEECH_APPLE_RS, &["requestAuthorization:"][..]),
    ] {
        let code = code_of(source);
        for ask in asks {
            let mut found = 0;
            for (at_byte, _) in code.match_indices("msg_send![") {
                let call: String = code[at_byte..].chars().take(160).collect();
                if !call.contains(ask) {
                    continue;
                }
                found += 1;
                let before: String = code[..at_byte].chars().rev().take(900).collect::<Vec<_>>().into_iter().rev().collect();
                assert!(
                    before.contains("OS prompt"),
                    "{file}: the call that asks with `{ask}` is not preceded by a log line that says so (\"OS prompt\")"
                );
            }
            assert!(found > 0, "{file}: no call with `{ask}` found - was it renamed? (this pin has to follow it)");
        }
    }
}

/// Passes UIKit gesture thresholds (`set_gesture_config`), edge gesture zones
/// (`set_system_gesture_insets`), and touch cancellations (`first_finger::tell_the_mouse`) to the engine.
#[test]
fn the_engine_hears_uikits_gesture_numbers_the_system_gesture_zones_and_the_cancel_of_a_touch() {
    let made = layout_window_maker();
    at(made, "set_gesture_config(", "make_layout_window");
    at(made, "touch_slop: UIKIT_GESTURES.pan_threshold_points", "make_layout_window");
    at(made, "long_press_timeout_ms: UIKIT_GESTURES.long_press_ms", "make_layout_window");
    assert!(
        !code_of(made).contains("gesture_drag_manager.config ="),
        "make_layout_window: the numbers go through set_gesture_config (it makes them usable), not into the manager's field"
    );
    let layout = body(IOS_MOD_RS, "extern \"C\" fn layout_subviews(");
    at(layout, "gesture_zones(&display)", "layout_subviews");
    at(layout, "set_system_gesture_insets(", "layout_subviews");
    in_order(layout, "set_system_gesture_insets(", "report_display_features(features)", "layout_subviews");
    let touch = body(IOS_MOD_RS, "fn handle_touch(");
    at(touch, "TouchPhase::Cancelled", "handle_touch");
    in_order(
        touch,
        "TouchPhase::Cancelled",
        "first_finger::tell_the_mouse(",
        "handle_touch",
    );
}

/// Routes status bar, home indicator, deferred edges, and display features through
/// `AzulViewController` and `sync_window_state`, guarding newer UIKit selectors against
/// unrecognized-selector exceptions.
#[test]
fn the_ios_window_hands_the_system_chrome_and_the_display_features_to_uikit_and_the_engine() {
    let new = body(IOS_MOD_RS, "pub fn new(");
    for needed in [
        "system_ui::declare_view_controller()",
        "system_ui::ui_of_options(&full_window_state.flags.system_bars)",
        "system_ui::apply(vc, system_ui_at_start)",
    ] {
        at(new, needed, "IOSWindow::new");
    }
    in_order(new, "system_ui::declare_view_controller()", "msg_send![vc_class, alloc]", "IOSWindow::new");
    // the display tick is the only per-frame slot of this shell: it pushes the window state, so a change made by ANY callback
    // (not only one that went through an input event) reaches UIKit
    let tick = body(IOS_MOD_RS, "extern \"C\" fn display_tick(");
    in_order(tick, "process_timers_and_threads()", "sync_window_state()", "display_tick");
    let sync = body(IOS_MOD_RS, "fn sync_window_state(");
    at(sync, "flags.system_bars", "sync_window_state");
    at(sync, "system_ui::apply(", "sync_window_state");
    at(sync, "applied_system_ui", "sync_window_state");
    let layout = body(IOS_MOD_RS, "extern \"C\" fn layout_subviews(");
    at(layout, "system_ui::display_features(", "layout_subviews");
    at(layout, "report_display_features(features)", "layout_subviews");
    at(layout, "inset_changed || features_changed", "layout_subviews");
    let ui = code_of(IOS_SYSTEM_UI_RS);
    for selector in [
        "setNeedsUpdateOfHomeIndicatorAutoHidden",
        "setNeedsUpdateOfScreenEdgesDeferringSystemGestures",
        "windowScene",
        "statusBarManager",
        "interfaceOrientation",
    ] {
        let asked = format!("sel!({selector})");
        let line = ui
            .lines()
            .find(|line| line.contains(&asked))
            .unwrap_or_else(|| panic!("`{selector}` is not asked about"));
        assert!(line.contains("responds("), "`{selector}` must be asked about with responds() first: `{}`", line.trim());
    }
    for method in [
        "prefersStatusBarHidden",
        "preferredStatusBarStyle",
        "prefersHomeIndicatorAutoHidden",
        "preferredScreenEdgesDeferringSystemGestures",
    ] {
        at(&ui, &format!("sel!({method})"), "AzulViewController overrides what UIKit asks");
    }
    // the cutout's shape and the corner radius are never read from a private API
    for private in ["_displayCornerRadius", "_statusBarHeight", "_cornerRadius"] {
        assert!(!ui.contains(private), "no private API: `{private}`");
    }
    // (that every cutout is reported approximate is a unit test of `common/ios_display_features.rs`)
}

/// App delegate delivers `Paused`, `Resumed`, `LowMemory`, and `WillTerminate` lifecycle
/// events uniformly via a shared helper before background suspension or teardown.
#[test]
fn the_ios_delegate_tells_the_app_of_its_life() {
    let helper = body(IOS_MOD_RS, "fn raise_lifecycle(");
    at(helper, "crate::desktop::lifecycle::raise(window, event)", "raise_lifecycle");
    at(helper, "apply_event_result(result)", "raise_lifecycle");
    for (handler, event) in [
        ("extern \"C\" fn app_did_enter_background(", "LifecycleEvent::Paused"),
        ("extern \"C\" fn app_will_enter_foreground(", "LifecycleEvent::Resumed"),
        ("extern \"C\" fn app_did_receive_memory_warning(", "LifecycleEvent::LowMemory"),
        ("extern \"C\" fn app_will_terminate(", "LifecycleEvent::WillTerminate"),
    ] {
        let delegate = body(IOS_MOD_RS, handler);
        at(delegate, "raise_lifecycle(window,", handler);
        at(delegate, event, handler);
    }
    // what the shell owns is done first (the sensors stopped, the memory given back), the app's handler after; the
    // termination tells the app before the window comes down
    let background = body(IOS_MOD_RS, "extern \"C\" fn app_did_enter_background(");
    in_order(background, "sensors::pause(", "LifecycleEvent::Paused", "app_did_enter_background");
    let memory = body(IOS_MOD_RS, "extern \"C\" fn app_did_receive_memory_warning(");
    in_order(memory, "gpu_memory_warning()", "LifecycleEvent::LowMemory", "app_did_receive_memory_warning");
    let terminate = body(IOS_MOD_RS, "extern \"C\" fn app_will_terminate(");
    in_order(terminate, "LifecycleEvent::WillTerminate", "gpu_event(gpu_lifecycle::Event::Shutdown)", "app_will_terminate");
    in_order(terminate, "LifecycleEvent::WillTerminate", "Box::from_raw(AZUL_IOS_WINDOW)", "app_will_terminate");
}

/// The app becoming active repaints the frame it has and asks for no new DOM (E76). Every cold start becomes active once,
/// a moment after its first picture, and the handler used to raise `request_regeneration(RefreshDom)`: the app's whole
/// `layout()` and the whole solve a second time, 58 to 93 ms after `first_present` on the QA's iOS Simulator timelines
/// (`late: layout_begin #2 reason=RefreshDom`), for the same picture. What the app's layout reads has its own triggers:
/// the language is adopted in the handler, the mode by the display tick's appearance probe, a permission by its event.
///
/// Mutation: the request back in the handler.
#[test]
fn the_app_becoming_active_repaints_and_asks_for_no_new_dom() {
    let handler = code_of(body(IOS_MOD_RS, "extern \"C\" fn app_did_become_active"));
    assert!(
        !handler.contains("request_regeneration"),
        "applicationDidBecomeActive asks for a new DOM: every cold start lays the page out a second time"
    );
    assert!(
        handler.contains("request_redraw"),
        "applicationDidBecomeActive repaints the frame the window holds (the layer's contents may be stale)"
    );
}
