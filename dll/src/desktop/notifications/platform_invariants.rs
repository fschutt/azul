//! Source-level invariants for cross-OS notification code that host tests cannot execute directly.
//!
//! Cross-platform decision logic is tested in `azul_layout::managers::notification::wire`; these
//! tests pin structural contracts across `#[cfg(target_os = ...)]` Rust code and Android Java glue.

use crate::desktop::loop_wakeup_invariants::top_level_fn_body;

const PERMISSION_ANDROID_RS: &str = include_str!("../extra/permission/android.rs");
const AZUL_PERMISSIONS_JAVA: &str =
    include_str!("../../../../scripts/android/AzulPermissions.java");
const RUN_RS: &str = include_str!("../shell2/run.rs");
const IOS_RS: &str = include_str!("../shell2/ios/mod.rs");
const NOTIFY_LINUX_RS: &str = include_str!("linux.rs");
const APP_RS: &str = include_str!("../app.rs");

/// COM hands the click that started the process to the toast activator only
/// once its class object is registered - so the Windows `run()` registers it
/// (`install_launch_hooks`) before it builds its first window, not at the
/// first post.
#[test]
fn the_windows_loop_registers_the_toast_activator_before_its_first_window() {
    let start = RUN_RS
        .find("#[cfg(target_os = \"windows\")]\npub fn run(")
        .expect("the Windows run()");
    let body = top_level_fn_body(&RUN_RS[start..], "pub fn run(");
    let hook = body
        .find("notifications::install_launch_hooks()")
        .expect("the Windows run() installs the notification launch hooks");
    let window = body.find("Win32Window::new(").expect("the first window");
    assert!(
        hook < window,
        "the toast activator must be registered before the first window"
    );
}

/// iOS names no launch notification for a local notification: the launch
/// response is the first one before the app first becomes active, so the
/// delegate's `applicationDidBecomeActive:` must end that window.
#[test]
fn ios_ends_the_launch_window_when_the_app_becomes_active() {
    let body = top_level_fn_body(IOS_RS, "extern \"C\" fn app_did_become_active(");
    assert!(
        body.contains("notifications::app_became_active()"),
        "{body}"
    );
}

/// `Notify` is sent without waiting for the server's reply.
#[test]
fn every_linux_notify_is_sent_without_waiting() {
    let start = NOTIFY_LINUX_RS
        .find("fn send_notify(")
        .expect("the Notify sender");
    let end = NOTIFY_LINUX_RS[start..]
        .find("fn post_to_portal(")
        .map_or(NOTIFY_LINUX_RS.len(), |e| start + e);
    let body = &NOTIFY_LINUX_RS[start..end];
    assert!(body.contains("send_async("), "{body}");
    assert!(
        !body.contains("send_with_reply_and_block") && !body.contains("= call("),
        "Notify blocks the loop for the reply again:\n{body}"
    );
}

/// `Activity.requestPermissions` must run on the Android UI thread via the Java helper rather than
/// directly from `android_main`'s thread.
#[test]
fn the_android_permission_dialog_is_requested_on_the_ui_thread() {
    // Batch all permissions for a capability into one `request_permissions` call.
    let rust = top_level_fn_body(PERMISSION_ANDROID_RS, "fn request_permissions(");
    assert!(
        !rust.contains("\"requestPermissions\""),
        "Activity.requestPermissions is called from android_main's thread:\n{rust}"
    );
    assert!(
        rust.contains("com/azul/permission/AzulPermissions") && rust.contains("\"request\""),
        "the request goes through AzulPermissions.request:\n{rust}"
    );
    assert!(
        rust.contains("find_app_class"),
        "an APK class resolves from a native thread only through the activity's class loader:\n{rust}"
    );

    let start = AZUL_PERMISSIONS_JAVA
        .find("public static void request(")
        .expect("AzulPermissions.request(Activity, String[], int) exists");
    let java = &AZUL_PERMISSIONS_JAVA[start..];
    let java = &java[..java.find("\n    }\n").unwrap_or(java.len())];
    assert!(
        java.contains("runOnUiThread"),
        "the helper runs the request on the UI thread:\n{java}"
    );
    // The dialog itself is shown by `startNext`, which the request runs on that thread: the requests wait for each
    // other (the system cancels one that is made while another dialog is up).
    assert!(java.contains("startNext("), "{java}");
    let next = AZUL_PERMISSIONS_JAVA
        .find("private static void startNext(")
        .expect("AzulPermissions.startNext shows the dialog of the next request");
    let next = &AZUL_PERMISSIONS_JAVA[next..];
    let next = &next[..next.find("\n    }\n").unwrap_or(next.len())];
    assert!(next.contains("requestPermissions("), "{next}");
}

/// `App::create` must register `AppConfig::app_id` before any run path (windowed, tray, crash
/// reporter, iOS `UIApplicationMain`, toast activator, or launch hooks) reads it.
#[test]
fn the_app_declares_its_app_id_when_it_is_created() {
    let start = APP_RS
        .find("    pub fn create(initial_data: RefAny, mut app_config: AppConfig)")
        .expect("App::create");
    let body = &APP_RS[start..];
    let body = &body[..body.find("\n    }\n").unwrap_or(body.len())];
    assert!(
        body.contains("app_identity::declare(app_config.app_id.as_str())"),
        "App::create does not declare AppConfig::app_id:\n{body}"
    );
}

const NOTIFY_ANDROID_RS: &str = include_str!("android.rs");
const AZUL_ALARMS_JAVA: &str = include_str!("../../../../scripts/android/AzulAlarms.java");
const AZUL_NOTIFICATIONS_JAVA: &str =
    include_str!("../../../../scripts/android/AzulNotifications.java");

/// The JNI signature of a Java method with the parameters of `java` (the types this glue uses).
fn jni_signature(java: &str, method: &str) -> String {
    let start = java
        .find(&format!("String {method}("))
        .unwrap_or_else(|| panic!("{method} exists"));
    let list = &java[start + java[start..].find('(').unwrap() + 1..];
    let list = &list[..list.find(')').unwrap()];
    let types: String = list
        .split(',')
        .map(|p| match p.split_whitespace().next().unwrap() {
            "Activity" => "Landroid/app/Activity;",
            "String" => "Ljava/lang/String;",
            "String[]" => "[Ljava/lang/String;",
            "int" => "I",
            "long" => "J",
            "boolean" => "Z",
            other => panic!("{other}"),
        })
        .collect();
    format!("({types})Ljava/lang/String;")
}

/// A signature that does not match the Java method is an exception on the phone, not a compile
/// error here.
#[test]
fn the_android_posts_name_the_java_methods_as_they_are() {
    // The literals are broken over lines with a backslash.
    let rust: String = NOTIFY_ANDROID_RS
        .split("\\\n")
        .map(|part| part.trim_start())
        .collect();
    for (java, method) in [
        (AZUL_NOTIFICATIONS_JAVA, "post"),
        (AZUL_ALARMS_JAVA, "schedule"),
    ] {
        let signature = jni_signature(java, method);
        assert!(rust.contains(&signature), "{method}: {signature}");
    }
}

/// `AzulActivity` is open to every app on the phone. An intent with the id of an alarm and the
/// action "dismiss" from another app must not reach the app's handler: only an intent with the
/// key of this installation does, and only our own notifications carry it.
#[test]
fn an_android_tap_without_our_key_reaches_no_handler() {
    let body = |start: &str| {
        let at = AZUL_NOTIFICATIONS_JAVA.find(start).expect(start);
        let rest = &AZUL_NOTIFICATIONS_JAVA[at..];
        &rest[..rest.find("\n    }\n").expect("the end of the method")]
    };
    let on_intent = body("public static boolean onIntent(");
    let given = on_intent.find("getStringExtra(EXTRA_KEY)").expect("the key is read");
    let compared = on_intent.find("!MessageDigest.isEqual(").expect("the key is compared");
    let dropped = compared + on_intent[compared..].find("return false;").expect("a wrong key ends it");
    let delivered = on_intent.find("deliver(").expect("a tap is delivered");
    assert!(given < compared && compared < dropped && dropped < delivered, "{on_intent}");
    assert_eq!(on_intent.matches("deliver(").count(), 1, "one way to the handler");
    assert!(on_intent.contains("given == null ||"), "no key is a wrong key");

    let key = body("private static synchronized String key(");
    assert!(key.contains("new SecureRandom()") && key.contains("MODE_PRIVATE"), "{key}");
    assert!(body("private static PendingIntent activityIntent(").contains("putExtra(EXTRA_KEY, key(context))"));
    assert_eq!(
        AZUL_NOTIFICATIONS_JAVA.matches("putExtra(EXTRA_KEY").count(),
        1,
        "the key goes into the intent of a notification and nowhere else"
    );
    assert!(!AZUL_NOTIFICATIONS_JAVA.contains("public static final String EXTRA_KEY"));
}

/// An alarm is forgotten before it is shown (it must not ring twice), never one that was set again
/// while its broadcast was on the way (the newer time would stay silent), and a withdrawn
/// notification takes its alarm along (a moved event must not ring at the old time).
#[test]
fn an_android_alarm_rings_once_and_goes_with_its_notification() {
    let ring = &AZUL_ALARMS_JAVA[AZUL_ALARMS_JAVA.find("void ring(").expect("ring")..];
    let same = ring.find("getLong(\"at\") != atMs").expect("the time is compared");
    let ahead = ring.find("atMs > System.currentTimeMillis()").expect("a time to come waits");
    let forget = ring.find(".remove(tag)").expect("the entry goes");
    let show = ring.find("AzulNotifications.show(").expect("it is shown");
    assert!(same < ahead && ahead < forget && forget < show);
    // One lock: the app schedules on its own thread, broadcasts arrive on the UI thread.
    for method in ["String schedule(", "void cancel(", "void ring(", "void armAll("] {
        let at = AZUL_ALARMS_JAVA.find(method).expect(method);
        let line = AZUL_ALARMS_JAVA[..at].rfind('\n').map_or(0, |n| n + 1);
        assert!(AZUL_ALARMS_JAVA[line..at].contains("synchronized"), "{method}");
    }
    let cancel = &AZUL_NOTIFICATIONS_JAVA[AZUL_NOTIFICATIONS_JAVA
        .find("public static void cancel(")
        .expect("cancel")..];
    let cancel = &cancel[..cancel.find("\n    }\n").unwrap()];
    assert!(cancel.contains("AzulAlarms.cancel("), "{cancel}");
}
