//! Source-contract tests pinning Android shell capability probes and platform glue.
//! Each test maps to an AN-n entry in `briefs/mobile_capabilities_ledger_2026-11-28.md`.
//!
//!     CARGO_MANIFEST_DIR=$PWD/dll rustc --edition 2021 --test dll/tests/android_capability_glue_contract.rs -o /tmp/t && /tmp/t

use std::{fs, path::Path};

fn read(rel: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(rel);
    fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// Java source without its line comments.
fn java_code(rel: &str) -> String {
    read(rel)
        .lines()
        .map(|l| l.split("//").next().unwrap_or(""))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Rust source without its line comments and without whitespace (rustfmt breaks the calls over lines).
fn rust_code(rel: &str) -> String {
    read(rel)
        .lines()
        .map(|l| l.split("//").next().unwrap_or(""))
        .collect::<String>()
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect()
}

/// The body of a method or function of `src` starting at `signature` (up to its matching brace).
fn body<'a>(src: &'a str, signature: &str) -> &'a str {
    let start = src
        .find(signature)
        .unwrap_or_else(|| panic!("no `{signature}` in the source"));
    let open = start + src[start..].find('{').unwrap();
    let mut depth = 0;
    for (i, c) in src[open..].char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return &src[open..open + i + 1];
                }
            }
            _ => {}
        }
    }
    panic!("unbalanced braces after `{signature}`");
}

/// `PlatformCapability::{sensors, gamepad, geolocation}` report supported on Android matching the
/// shipped Java helpers (`AzulSensors`, `AzulGamepad`, `AzulGeolocation`; AN-2).
///
/// Mutation: Android arm of `sensors()` or of `gamepad_of(os)` returning `cap(false, ..)`.
#[test]
fn the_capability_probes_do_not_deny_the_helpers_that_ship() {
    for helper in ["AzulSensors", "AzulGamepad", "AzulGeolocation"] {
        let path = format!("scripts/android/{helper}.java");
        assert!(!read(&path).is_empty(), "{helper}.java ships with the APK");
    }
    let rust = rust_code("dll/src/desktop/extra/capability.rs");
    for (function, backend) in [
        ("pubfnsensors()->PlatformCapability{", "\"SensorManager(JNI)\""),
        ("pubfngeolocation()->PlatformCapability{", "\"LocationManager(JNI)\""),
    ] {
        let probe = body(&rust, function);
        let at = probe
            .find(&format!("cap(true,{backend}"))
            .unwrap_or_else(|| panic!("the Android arm of {function} answers available with {backend}"));
        let android = probe[..at].rfind("cfg!(target_os=\"android\")").expect("it is the Android arm");
        assert!(android < at);
        assert!(!probe[android..at].contains("cap(false"), "no refusal between the Android test and its answer");
    }
    // this one is asked by the name of the system
    assert!(body(&rust, "pubfngamepad()->PlatformCapability{").contains("gamepad_of(std::env::consts::OS)"));
    let pads = body(&rust, "fngamepad_of(os:&str)->PlatformCapability{");
    assert!(pads.contains("\"android\"=>cap(true,\"InputDevice(JNI)\""), "the Android arm answers available with InputDevice (JNI)");
}

/// `AzulMediaSession.start` passes `Handler(Looper.getMainLooper())` to `setCallback` (since
/// the engine thread lacks a Looper) and releases partially initialized sessions on failure (AN-1).
///
/// Mutation: omitting `new Handler(Looper.getMainLooper())` in `setCallback`.
#[test]
fn the_media_session_callback_runs_on_the_main_looper() {
    let java = java_code("scripts/android/AzulMediaSession.java");
    let start = body(&java, "public static void start(Activity activity)");
    let set = start.find("session.setCallback(").expect("the session gets its callback");
    let handler = start.find("}, new Handler(Looper.getMainLooper()));").expect("with the main looper's handler");
    let active = start.find("session.setActive(true)").expect("then it is activated");
    assert!(set < handler && handler < active);
    let catch_at = start.find("catch (Throwable t)").expect("a failure is caught");
    assert!(
        start[catch_at..].contains("session.release()"),
        "a half-made session is released, not left claimed and inert"
    );
}

/// Native input handling leaves gamepad stick/trigger `MotionEvent`s unhandled so `AzulGamepad.onMotion`
/// processes sticks and `AXIS_LTRIGGER`/`RTRIGGER` or `AXIS_BRAKE`/`GAS` rather than turning them into touches (AN-8).
///
/// Mutation: removing the `is_a_pad_stick` early return from the native loop.
#[test]
fn a_pad_stick_is_not_collected_as_a_finger() {
    let shell = rust_code("dll/src/desktop/shell2/android/mod.rs");
    let guard = shell
        .find("ifcrate::desktop::shell2::android_core::touch::is_a_pad_stick(u32::from(m.source())){returnInputStatus::Unhandled;}")
        .expect("the native loop leaves a pad's axes to the pad's path");
    let collected = shell[guard..]
        .find("letmuttouch_points:Vec<azul_core::window::TouchPoint>")
        .expect("the touch points are collected after it");
    assert!(collected > 0);
    let before_guard = &shell[..guard];
    assert!(
        before_guard.contains("Source::RotaryEncoder"),
        "the guard sits with the other source early returns, before the pointer is read"
    );

    let java = java_code("scripts/android/AzulGamepad.java");
    let motion = body(&java, "public static boolean onMotion(");
    assert!(motion.contains("MotionEvent.AXIS_BRAKE") && motion.contains("MotionEvent.AXIS_GAS"));
    assert!(motion.contains("Math.max(event.getAxisValue(MotionEvent.AXIS_LTRIGGER)"));
    assert!(motion.contains("Math.max(event.getAxisValue(MotionEvent.AXIS_RTRIGGER)"));
}

/// Android haptics verify `Vibrator.areAllPrimitivesSupported` before composing primitives, returning
/// `false` on unsupported hardware so callers fall back to `performHapticFeedback` (AN-9).
///
/// Mutation: removing the `areAllPrimitivesSupported` check.
#[test]
fn a_haptic_primitive_the_hardware_cannot_play_falls_back() {
    let shell = rust_code("dll/src/desktop/shell2/android/mod.rs");
    let vibrator = body(
        &shell,
        "fnplay_via_vibrator(env:&mutjni::JNIEnv,activity:&jni::objects::JObject,request:&azul_core::haptics::HapticRequest,)->bool{",
    );
    let has = vibrator.find("\"hasVibrator\"").expect("a device without an actuator is asked first");
    let supported = vibrator.find("\"areAllPrimitivesSupported\"").expect("then whether the actuator plays the primitive");
    let compose = vibrator.find("\"startComposition\"").expect("before a composition is made");
    assert!(has < supported && supported < compose);
    let after = &vibrator[supported..compose];
    assert!(after.contains("Ok(false)=>returnOk(false)"), "unsupported: not played, the caller falls back");
    assert!(after.contains("Err(_)=>"), "a missing method does not end in an exception");
}

/// On `InitWindow`, CPU windows immediately present the retained frame (when `retained_frame_fits` matches
/// the new surface size, and the app has not asked for another page meanwhile) before requesting layout, preventing ~130 ms black frames on task resume.
///
/// Mutation: removing the early `render_frame` call in `InitWindow`.
#[test]
fn the_retained_frame_goes_on_a_new_surface_before_the_layout() {
    let shell = rust_code("dll/src/desktop/shell2/android/mod.rs");
    let arm = shell.find("MainEvent::InitWindow{..}=>{").expect("the surface-created arm") + "MainEvent::InitWindow{..}".len();
    let init = body(&shell[arm..], "=>");
    let gpu = init.find("window.gpu_surface_created();").expect("the GPU path takes the surface first");
    let gate = init
        .find("window.draws_on_cpu()&&!window.common.regeneration_pending()&&crate::desktop::shell2::android_core::present::retained_frame_fits(retained,surface_px)")
        .expect("the retained frame is posted only to a CPU window and only at the surface's size");
    let post = init[gate..].find("render_frame(window)").expect("it is posted") + gate;
    let layout = init.find("window.common.request_regeneration(reason)").expect("the layout is requested");
    assert!(gpu < gate && gate < post && post < layout, "the frame is posted before the layout is requested");
}

/// `Url::open` and `CallbackInfo::open_app_settings` route Android URLs through `opener_command` ->
/// `azul_android_open_url` (`desktop::extra::url_opener`) -> `AzulUrl.open` (supporting `azul-settings:app`
/// and `android-settings:app-details`; AN-15), while skipping launches in headless/test runs.
///
/// Mutation: removing the `"android"` arm from `opener_command`.
#[test]
fn a_url_opens_on_android_and_the_app_can_open_its_settings() {
    let core = rust_code("core/src/url.rs");
    assert!(
        core.contains("\"android\"if!is_path=>Some((ANDROID_OPEN_PROGRAM,alloc::vec![target])),"),
        "core: a link on Android goes to the shell's hook, a path has no opener"
    );
    assert!(core.contains("constANDROID_OPEN_PROGRAM:&str=\"android:open-url\";"));
    assert!(
        core.contains("#[cfg(all(feature=\"std\",target_os=\"android\"))]extern\"Rust\"{fnazul_android_open_url(url:&str)->bool;}"),
        "core declares the hook the shell defines"
    );
    let spawn = body(&core, "fnspawn_opener(target:&str,is_path:bool)->bool{");
    let hook = spawn.find("program==ANDROID_OPEN_PROGRAM").expect("spawn_opener names the Android program");
    let call = spawn.find("azul_android_open_url(url)").expect("and calls the shell's hook");
    let process = spawn.find("std::process::Command::new(program)").expect("a process for the others");
    assert!(hook < call && call < process, "the hook is asked before a process is spawned");

    let api = read("api.json");
    let doc = api
        .find("\"Opens this URL in the system's default browser")
        .expect("api.json: Url.open");
    let body_at = doc + api[doc..].find("\"fn_body\"").expect("its body");
    let line = &api[body_at..body_at + api[body_at..].find('\n').unwrap()];
    assert!(line.contains("\"object.open()\""), "Url.open is core's opener, which has the Android hook: {line}");

    let rust = rust_code("dll/src/desktop/extra/url_opener.rs");
    assert!(
        rust.contains("#[cfg(target_os=\"android\")]#[no_mangle]pubfnazul_android_open_url(url:&str)->bool{open(url)}"),
        "the shell defines the hook core declares"
    );
    let started = body(&rust, "pubfnopen(href:&str)->bool{");
    let hooks = started.find("azul_core::run_mode::test_hooks().open_nothing").expect("a scripted run starts nothing");
    let call = started.find("\"com/azul/url/AzulUrl\"").expect("the Java opener");
    assert!(hooks < call);
    assert!(started.contains("env.exception_clear()"), "a pending exception aborts the process at the next JNI call");

    let java = java_code("scripts/android/AzulUrl.java");
    let open = body(&java, "public static boolean open(Activity activity, String url)");
    assert!(open.contains("intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)"), "another app is another task");
    assert!(open.contains("catch (ActivityNotFoundException e)") && open.contains("return false;"), "no handler: false");
    assert!(
        open.contains("new Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS,")
            && open.contains("Uri.fromParts(\"package\", activity.getPackageName(), null)"),
        "the app's own settings page"
    );
    assert!(java.contains("public static final String APP_SETTINGS = \"azul-settings:app\";"));
    assert!(
        java.contains("public static final String APP_DETAILS = \"android-settings:app-details\";")
            && open.contains("APP_SETTINGS.equals(url) || APP_DETAILS.equals(url)"),
        "the permission manager's name for the page opens it as well"
    );
    // Once the permission manager names the settings page of each platform (`settings_url`), the name it gives Android is one the
    // Java opener answers to.
    let manager = rust_code("layout/src/managers/permission.rs");
    if manager.contains("fnsettings_url(") {
        assert!(
            manager.contains("SettingsPlatform::Android=>Some(\"android-settings:app-details\"),"),
            "the permission manager's name for the settings page of Android"
        );
    }
}

/// `PowerState::query` on Android derives `on_mains` from `BatteryState::charging` (`BatteryManager`),
/// returning `None` when no battery is reported (AN-12).
///
/// Mutation: removing the Android platform arm.
#[test]
fn a_phone_on_its_charger_is_on_mains() {
    let power = rust_code("dll/src/desktop/extra/sensors/power.rs");
    let arm = power
        .find("#[cfg(target_os=\"android\")]modplatform{")
        .expect("an Android arm of the power reading");
    let android = body(&power[arm..], "modplatform{");
    assert!(android.contains("crate::desktop::extra::sensors::battery::BatteryState::query()"));
    assert!(android.contains("(battery.present.then_some(battery.charging),None)"));
    let fallback = power
        .find("#[cfg(not(any(target_os=\"macos\",target_os=\"windows\",target_os=\"linux\",target_os=\"android\")))]modplatform{")
        .expect("the stub no longer claims Android");
    assert!(fallback > arm);
}

/// `NetworkState::connected` on Android requires both `NET_CAPABILITY_INTERNET` and `NET_CAPABILITY_VALIDATED`
/// so captive portals and offline Wi-Fi networks do not report connected (AN-21).
///
/// Mutation: removing the `NET_CAPABILITY_VALIDATED` check.
#[test]
fn connected_means_the_system_validated_the_network() {
    let rust = rust_code("dll/src/desktop/extra/sensors/network/android.rs");
    assert!(rust.contains("constNET_CAPABILITY_VALIDATED:i32=16;"), "ConnectivityManager's NET_CAPABILITY_VALIDATED is 16");
    assert!(
        rust.contains(
            "letconnected=caps_say(env,&caps,\"hasCapability\",NET_CAPABILITY_INTERNET)&&caps_say(env,&caps,\"hasCapability\",NET_CAPABILITY_VALIDATED);"
        ),
        "connected = INTERNET and VALIDATED"
    );
}

/// Android media button and seek callbacks invoke `wake_event_loop()` after queuing so backgrounded
/// apps with no surface still process media events promptly (AN-22).
///
/// Mutation: removing `wake_event_loop()` calls.
#[test]
fn a_media_button_wakes_a_parked_loop() {
    let rust = rust_code("dll/src/desktop/extra/media_keys/android.rs");
    let button = body(
        &rust,
        "pubunsafeextern\"system\"fnJava_com_azul_media_AzulMediaSession_nativeOnMediaButton(",
    );
    let queued = button.find("queues.push_media_key(key);").expect("the button is parked");
    assert!(button[queued..].contains("crate::desktop::shell2::android::wake_event_loop();"), "and the loop is woken");
    let seek = body(
        &rust,
        "pubunsafeextern\"system\"fnJava_com_azul_media_AzulMediaSession_nativeOnMediaSeek(",
    );
    let queued = seek.find("queues.push_media_control(").expect("the seek is parked");
    assert!(seek[queued..].contains("crate::desktop::shell2::android::wake_event_loop();"));
}
