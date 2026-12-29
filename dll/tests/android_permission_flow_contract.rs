//! Source-level contract tests for the Android permission flow (where JVM/device execution is
//! unavailable; pure logic lives in `extra/permission/android_table_test.rs`).
//!
//! Verifies that:
//! - `handle_event` probes current OS status (`probe_status`) before requesting;
//! - concurrent requests queue one dialog at a time and system-cancelled dialogs are not recorded as denials;
//! - geolocation subscriptions queued while a permission dialog is open start once granted.
//!
//!     CARGO_MANIFEST_DIR=$PWD/dll rustc --edition 2021 --test dll/tests/android_permission_flow_contract.rs -o /tmp/t && /tmp/t

use std::{fs, path::Path};

fn read(rel: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(rel);
    fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// Java source without its comments.
fn java_code(rel: &str) -> String {
    read(rel)
        .lines()
        .map(|l| l.split("//").next().unwrap_or(""))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Rust source without its comments and without whitespace (rustfmt breaks the calls over lines).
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

fn count(haystack: &str, needle: &str) -> usize {
    haystack.matches(needle).count()
}

/// Queues permission requests so only one `Activity.requestPermissions` dialog is active at a time
/// (concurrent OS calls cancel pending dialogs with empty result arrays).
#[test]
fn permission_requests_wait_for_the_dialog_of_the_one_before() {
    let java = java_code("scripts/android/AzulPermissions.java");
    assert_eq!(
        count(&java, ".requestPermissions("),
        1,
        "exactly one call site of Activity.requestPermissions: the queue's"
    );
    let request = body(&java, "public static void request(");
    assert!(!request.contains(".requestPermissions("), "request() queues, it does not show a dialog itself");
    assert!(request.contains("waiting.add("), "the request waits in the queue");
    assert!(request.contains("startNext(activity)"), "and the queue is run");
    assert!(request.contains("runOnUiThread"), "the queue is touched on the UI thread only: no lock");

    let next = body(&java, "private static void startNext(");
    let guard = next.find("inFlight == null").expect("a dialog starts only while none is on the screen");
    let show = next.find(".requestPermissions(").expect("startNext shows the dialog");
    let mark = next.find("inFlight = next").expect("the request in flight is remembered");
    assert!(guard < show && show < mark, "check, then show, then remember: in that order");

    let proxy = body(&java, "public static boolean onRequestPermissionsResultProxy(");
    let cleared = proxy.find("inFlight = null").expect("the answer frees the screen");
    let started = proxy.find("startNext(activity)").expect("and the next request starts");
    assert!(cleared < started, "the next dialog starts after the answer to the one before it");
    assert!(
        proxy.contains("done.requestCode != requestCode"),
        "an answer that is not the request in flight is not ours (and is not forwarded as one)"
    );
}

/// System-dropped requests (empty result arrays) invoke `nativeOnPermissionCancelled` and re-probe
/// OS state without recording a user denial.
#[test]
fn a_request_the_system_dropped_is_not_a_denial() {
    let java = java_code("scripts/android/AzulPermissions.java");
    let proxy = body(&java, "public static boolean onRequestPermissionsResultProxy(");
    let dropped_at = proxy.find("if (dropped) {").expect("the empty-array case has its own branch");
    let else_at = proxy[dropped_at..].find("} else {").expect("and the answered case the other") + dropped_at;
    let dropped_branch = &proxy[dropped_at..else_at];
    let answered_branch = &proxy[else_at..];
    assert!(dropped_branch.contains("nativeOnPermissionCancelled(requestCode)"));
    assert!(!dropped_branch.contains("nativeOnPermissionResult("), "a dropped request has no result");
    assert!(!dropped_branch.contains("remember("), "and is not remembered as a refusal");
    assert!(answered_branch.contains("remember(activity, permissions, grantResults)"));
    assert!(answered_branch.contains("nativeOnPermissionResult(requestCode, all, any)"));
    let next = body(&java, "private static void startNext(");
    assert!(
        next.contains("nativeOnPermissionCancelled(next.requestCode)") && !next.contains("nativeOnPermissionResult("),
        "a request the framework refuses to start is dropped too, not denied"
    );

    let rust = rust_code("dll/src/desktop/extra/permission/android.rs");
    let cancelled = body(
        &rust,
        "pubunsafeextern\"system\"fnJava_com_azul_permission_AzulPermissions_nativeOnPermissionCancelled(",
    );
    assert!(cancelled.contains("park(capability,probe_status(capability))"), "back to what the system says");
    assert!(!cancelled.contains("Denied"), "never a denial");
    assert!(cancelled.contains("pending.remove("), "the waiting worker is released");
}

/// `handle_event` probes OS permission state first and seeds known grants/denials into the manager
/// without overwriting known state with `NotDetermined`.
#[test]
fn a_subscribe_tells_the_manager_what_the_system_says() {
    let rust = rust_code("dll/src/desktop/extra/permission/android.rs");
    let handle = body(&rust, "pubfnhandle_event(event:&PermissionDiffEvent){");
    let seed = handle.find("letprobed=probe_status(capability)").expect("the system is asked first");
    let park = handle.find("park(capability,probed)").expect("and the manager is told");
    let ask = handle.find("request_with(capability,false)").expect("then a dialog may follow");
    assert!(seed < park && park < ask);
    assert!(
        handle.contains("probed!=PermissionState::NotDetermined"),
        "an unknown never replaces a known state"
    );
}

/// Marks the capability `Requested` before calling `request_permissions`, joins in-flight dialogs,
/// and reverts to `probe_status` if the JNI launch fails.
#[test]
fn a_dialog_is_marked_requested_first_and_never_made_twice() {
    let rust = rust_code("dll/src/desktop/extra/permission/android.rs");
    let with = body(&rust, "fnrequest_with(capability:Capability,reask:bool)->bool{");
    let joined = with.find("ifrequest_pending(capability){returntrue;}").expect("a dialog on its way is joined");
    let probe = with.find("probe_permissions(capability,perms)").expect("the state decides whether to ask");
    let requested = with.find("park(capability,PermissionState::Requested)").expect("the manager reads Requested");
    let made = with.find("request_permissions(perms,request_code)").expect("the dialog is requested");
    assert!(joined < probe && probe < requested && requested < made);
    let failed = &with[made..];
    assert!(
        failed.contains("park(capability,probe_status(capability))"),
        "a request that could not be started does not leave the manager at Requested"
    );
}

/// Worker permission checks via `ensure` return settled state immediately or prompt once and block
/// until `request_pending` clears (bounded by `patience`).
#[test]
fn a_worker_asks_once_and_waits_for_the_answer() {
    let rust = rust_code("dll/src/desktop/extra/permission/android.rs");
    let ensure = body(
        &rust,
        "pubfnensure(capability:Capability,patience:std::time::Duration)->PermissionState{",
    );
    let gate = ensure.find("gate(state)!=Gate::Ask").expect("only an undecided state asks");
    let ask = ensure.find("request_with(capability,false)").expect("the one ask, never a re-ask");
    let wait = ensure.find("whilerequest_pending(capability)").expect("it waits for the answer");
    let probe = ensure.rfind("probe_status(capability)").expect("and reports what the system says then");
    assert!(gate < ask && ask < wait && wait < probe);
    assert!(
        ensure[gate..ask].contains("park(capability,state);returnstate;"),
        "a state that was settled before the worker came is told to the manager too"
    );
    assert!(
        ensure.contains("started.elapsed()<patience"),
        "a dialog nobody answers does not hold the worker for ever"
    );
}

/// Geolocation subscriptions requested while the permission dialog is open are remembered in
/// `waitingHandle` and started on grant (or cleared on release/denial).
#[test]
fn a_location_subscription_made_before_the_answer_starts_at_the_grant() {
    let java = java_code("scripts/android/AzulGeolocation.java");
    let subscribe = body(&java, "public static synchronized void subscribe(");
    let none = subscribe.find("if (!fine && !coarse) {").expect("the no-permission case");
    let remembered = subscribe[none..].find("waitingHandle = handle;").expect("the wish is kept") + none;
    let ret = subscribe[none..].find("return;").expect("and the call returns") + none;
    assert!(remembered < ret, "stored before it returns");
    assert!(subscribe.contains("waitingHandle = 0;"), "a started subscription is no longer waiting");

    let answered = body(&java, "public static synchronized void onPermissionAnswered(");
    assert!(answered.contains("subscribe(activity, handle, waitingHighAccuracy, waitingMinIntervalMs)"));
    assert!(answered.contains("!asksForLocation(requested)"), "an answer about the camera starts nothing");
    assert!(answered.contains("nativeOnLocationError(handle, ERROR_PERMISSION_DENIED)"), "a refusal is told to the engine");
    assert!(answered.contains("else if (!dropped)"), "a dropped request is not a refusal");

    let release = body(&java, "public static synchronized void release(");
    assert!(release.contains("waitingHandle = 0"), "a released subscription does not start later");

    let permissions = java_code("scripts/android/AzulPermissions.java");
    let proxy = body(&permissions, "public static boolean onRequestPermissionsResultProxy(");
    assert!(
        proxy.contains("AzulGeolocation.onPermissionAnswered(activity, done.permissions, dropped)"),
        "the answer reaches the waiting subscription"
    );

    let rust = rust_code("dll/src/desktop/extra/geolocation/android.rs");
    let error = body(
        &rust,
        "pubunsafeextern\"system\"fnJava_com_azul_geolocation_AzulGeolocation_nativeOnLocationError(",
    );
    assert!(error.contains("services.geolocation.push_error("), "the engine's channel gets the error");
    assert!(
        error.contains("handleasu64")
            && error.contains("SUBSCRIPTION_HANDLE.load(Ordering::Relaxed)"),
        "an error of a subscription that was released is dropped, like a late fix"
    );
}

/// Camera, microphone, and speech recognition prompt once on first use and fail closed (`NotAllowed`
/// / `Denied`) on refusal instead of returning handle `0` (test patterns or test tones).
#[test]
fn camera_microphone_and_speech_ask_once_and_never_stand_in_for_a_refusal() {
    let camera = rust_code("dll/src/desktop/extra/camera/android.rs");
    let open = body(
        &camera,
        "pubfnopen(request:&CaptureRequest)->Result<u64,DeviceClosed>{",
    );
    let ask = open.find("permission::android::ensure(Capability::Camera").expect("the tile asks for the camera");
    let device = open.find("open_device(request)").expect("and only then opens it");
    assert!(ask < device, "ask first, open after");
    let refused = open.find("returnErr(DeviceClosed::NotAllowed);").expect("a refusal is an answer of its own");
    assert!(ask < refused && refused < device, "a refused camera is not opened");
    let opened = body(&camera, "fnopen_device(request:&CaptureRequest)->Result<u64,DeviceClosed>{");
    for (function, source) in [("open", open), ("open_device", opened)] {
        assert!(!source.contains("Ok(0)"), "{function}: a camera that is not opened is never the handle 0 (the test pattern)");
    }
    assert!(count(opened, "returnErr(DeviceClosed::") >= 3, "a camera that is missing or does not open says why");
    let read = body(&camera, "pubfnread(handle:u64,out:&mutVec<u8>)->azul_layout::widgets::capture_common::CaptureRead{");
    assert!(read.contains("ifhandle==0{returnCaptureRead::Ended;}"), "no camera delivers nothing");
    let close = body(&camera, "pubfnclose(handle:u64){");
    assert!(close.contains("ifhandle==0{return;}"), "and frees nothing");
    for free in [
        "ACaptureRequest_free(cam.request)",
        "ACameraOutputTarget_free(cam.target)",
        "ACaptureSessionOutputContainer_free(cam.container)",
        "ACaptureSessionOutput_free(cam.output)",
    ] {
        assert!(close.contains(free), "the camera objects were leaked per open: {free}");
    }

    let mic = rust_code("dll/src/desktop/extra/audio/aaudio.rs");
    let open = body(&mic, "pubfnmic_open(rate:u32,channels:u16,_device:&str)->Result<u64,DeviceClosed>{");
    let ask = open.find("permission::android::ensure(Capability::Microphone").expect("the tile asks for the microphone");
    let stream = open.find("open_stream(rate,channels,AAUDIO_DIRECTION_INPUT)").expect("and only then opens the stream");
    assert!(ask < stream);
    assert!(open.contains("returnErr(DeviceClosed::NotAllowed);"), "a refusal is an answer of its own");
    assert!(open.contains(".map_err(DeviceClosed::Refused)?"), "and so is a stream that does not open");
    let read = body(&mic, "pubfnmic_read(handle:u64,out:&mutVec<f32>)->AudioRead{");
    assert!(read.contains("Patience::new()") && read.contains("Action::Retry=>{}") && read.contains("Action::Reopen=>"));
    let close = body(&mic, "pubfnmic_close(handle:u64){");
    assert!(close.contains("ifhandle!=0{") && close.contains("!m.stream.is_null()"));

    let speech = rust_code("dll/src/desktop/extra/speech/android.rs");
    let listen = body(&speech, "pubfnlisten(language:&str,timeout_ms:u32)->SpeechHeard{");
    let ask = listen.find("permission::android::ensure(Capability::Microphone").expect("listening asks for the microphone");
    let handle = listen.find("NEXT_HANDLE.fetch_add").expect("before it starts a listening");
    assert!(ask < handle);
    assert!(listen.contains("HeardStatus::Denied"), "a refusal is an answer: Denied");
}

/// Geolocation updates pause in `onPause` and resume in `onResume` unless the subscription was released.
#[test]
fn location_updates_stop_with_the_activity_and_come_back_with_it() {
    let activity = java_code("scripts/android/AzulActivity.java");
    let pause = body(&activity, "protected void onPause()");
    assert!(pause.contains("AzulGeolocation.pause();"), "the updates stop when the activity pauses");
    let resume = body(&activity, "protected void onResume()");
    assert!(resume.contains("AzulGeolocation.resume(this);"), "and start again when it is back");

    let java = java_code("scripts/android/AzulGeolocation.java");
    let paused = body(&java, "public static synchronized void pause()");
    assert!(paused.contains("manager.removeUpdates(listener)") && !paused.contains("liveHandle = 0"), "the subscription stays");
    let resumed = body(&java, "public static synchronized void resume(Activity activity)");
    assert!(resumed.contains("subscribe(activity, liveHandle, liveHighAccuracy, liveMinIntervalMs)"), "with the options it had");
    let release = body(&java, "public static synchronized void release(long handle)");
    assert!(release.contains("liveHandle = 0;"), "a released subscription does not come back");
}
