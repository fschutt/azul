// Thin NativeActivity subclass that exists for one reason: instantiate
// NativeGestureBridge during onCreate so iOS UIKit-equivalent gesture
// dispatch flows from Android GestureDetector into the Rust
// GestureAndDragManager. NativeActivity itself can't construct Java
// objects from its native_main loop without a JNI call chain that
// dwarfs this 30-line subclass.
//
// AndroidManifest.xml references this class instead of
// android.app.NativeActivity. The native side (Rust android_main) still
// drives the event loop via android-activity's NativeActivity glue.
//
// Compiled outside Gradle:
//   javac -source 11 -target 11 \
//       -classpath $ANDROID_HOME/platforms/android-34/android.jar \
//       -d classes/ scripts/android/AzulActivity.java \
//                   scripts/android/NativeGestureBridge.java
//   $ANDROID_HOME/build-tools/34.0.0/d8 classes/com/azul/app/*.class \
//       classes/com/azul/gesture/*.class --output dex/
//
// build-android.sh handles the compile + dex + APK packaging.

package com.azul.app;

import android.app.NativeActivity;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.content.res.Configuration;
import android.os.Bundle;
import android.os.PowerManager;
import android.os.SystemClock;
import android.view.KeyEvent;
import android.view.MotionEvent;
import android.view.View;
import android.view.ViewTreeObserver;

import com.azul.a11y.AzulAccessibilityBridge;
import com.azul.auth.AzulAuthSession;
import com.azul.gesture.NativeGestureBridge;
import com.azul.picker.AzulFilePicker;
import com.azul.text.NativeTextBridge;
import com.azul.gamepad.AzulGamepad;
import com.azul.permission.AzulPermissions;
import com.azul.media.AzulMediaSession;
import com.azul.notify.AzulNotifications;
import com.azul.open.AzulOpenIntent;
import com.azul.geolocation.AzulGeolocation;
import com.azul.sensors.AzulSensors;

public class AzulActivity extends NativeActivity {

    private NativeGestureBridge gestureBridge;
    private AzulAccessibilityBridge accessibilityBridge;

    /**
     * The app's private folders, as the environment the Rust side reads them from.
     *
     * An app process has no HOME and no XDG_* variables, so `dirs::home_dir()` is None (dirs-sys' fallback
     * through getpwuid is compiled out on Android) and so are `FilePath::get_data_dir()`,
     * `get_cache_dir()` and `get_config_dir()`; `std::env::temp_dir()` is `/data/local/tmp`, which an app
     * cannot write. An app that keeps a pairing, a cache or a database through them kept nothing. Set
     * BEFORE the library loads: the app's load-time constructor (azul_android_init) runs inside
     * System.loadLibrary and may already ask. {@code Os.setenv} (API 21) on the main thread before any
     * native thread exists is the safe way to change the environment of a process; what the caller
     * already set is kept.
     */
    private void prepareAppDirs() {
        try {
            java.io.File files = getFilesDir();   // /data/user/0/<package>/files, created if missing
            java.io.File cache = getCacheDir();   // /data/user/0/<package>/cache
            setenvIfUnset("HOME", files.getAbsolutePath());
            setenvIfUnset("XDG_DATA_HOME", files.getAbsolutePath());
            setenvIfUnset("XDG_CONFIG_HOME", new java.io.File(files, "config").getAbsolutePath());
            setenvIfUnset("XDG_CACHE_HOME", cache.getAbsolutePath());
            setenvIfUnset("TMPDIR", cache.getAbsolutePath());
        } catch (Throwable t) {
            android.util.Log.w("azul", "the app's folders are not in the environment: " + t);
        }
    }

    private static void setenvIfUnset(String key, String value) throws android.system.ErrnoException {
        String current = android.system.Os.getenv(key);
        if (current == null || current.isEmpty()) {
            android.system.Os.setenv(key, value, true);
        }
    }

    /**
     * The phone's first language, as the environment variable the Rust side reads it from.
     *
     * The app's load-time constructor runs `start()` inside System.loadLibrary: the words it says before a window exists (the title of a
     * first document) are in the language of this variable, `AZ_SYSTEM_LANGUAGE` (dll/src/env.rs). The Rust side has no JNI call and no
     * activity at that point. The tag is the framework's own answer, the first of {@code Configuration.getLocales()}: it holds the person's
     * per-app language (Android 13) too. The window tells the language again from the activity's configuration, and a change while the
     * app runs reaches it there; this is only the first value. Set BEFORE the library loads, like the app's folders.
     */
    private void prepareLanguage() {
        try {
            android.os.LocaleList locales = getResources().getConfiguration().getLocales();
            if (locales != null && !locales.isEmpty()) {
                android.system.Os.setenv("AZ_SYSTEM_LANGUAGE", locales.get(0).toLanguageTag(), true);
            }
        } catch (Throwable t) {
            android.util.Log.w("azul", "the phone's language is not in the environment: " + t);
        }
    }

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        prepareAppDirs();
        prepareLanguage();
        // NativeActivity dlopens the cdylib NATIVELY during super.onCreate —
        // which does NOT register it with this ClassLoader for Java
        // native-method resolution. Without an explicit System.loadLibrary,
        // every `native` method in this class (and the bridge classes) throws
        // UnsatisfiedLinkError at its first call even though the symbols are
        // exported (caught live by the post-release emulator check: crash in
        // onWindowFocusChanged -> nativeGetWindowPointer). The lib name is
        // per-app, so read it from the same manifest metadata NativeActivity
        // itself uses; loading a lib twice in one ClassLoader is a no-op.
        try {
            android.content.pm.ActivityInfo ai = getPackageManager().getActivityInfo(
                getComponentName(), android.content.pm.PackageManager.GET_META_DATA);
            String lib = ai.metaData != null
                ? ai.metaData.getString("android.app.lib_name")
                : null;
            if (lib != null) {
                System.loadLibrary(lib);
                AzulNotifications.markNativeReady();
            }
        } catch (Exception e) {
            // Fall through: if the lib is truly unloadable, NativeActivity's
            // own load in super.onCreate produces the canonical error.
        }
        super.onCreate(savedInstanceState);
        // The window's first draw waits for the engine's first picture: the system's starting window stays until then.
        holdFirstDraw();
        // And then it goes in one frame, not by the system's exit animation (Android 12 and later).
        if (android.os.Build.VERSION.SDK_INT >= android.os.Build.VERSION_CODES.S) {
            Splash31.cut(this);
        }
        // The insets of the window's FIRST dispatch (before its surface exists) are kept for the engine's first layout.
        NativeTextBridge.installEarlyInsetsListener(this);
        // A tap on a notification of an app that was not running started
        // this activity: its intent carries the notification. Forwarded now
        // (Rust queues it until android_main's loop routes it to the
        // app-level handler). Only on a FRESH creation - a recreated activity
        // holds the same intent, and the tap must not be reported twice.
        if (savedInstanceState == null) {
            AzulNotifications.onIntent(this, getIntent(), true);
            // the intent that started the app may ask it to open something (a file shared to it, "Open with")
            AzulOpenIntent.forward(this, getIntent(), true);
        }
        // Dismissals a receiver kept while the app was not running.
        AzulNotifications.drainPersisted(this);
        registerBackCallback();
        // android_main is starting on its own thread — but the
        // ANDROID_WINDOW_PTR may not be set yet. We attach lazily in
        // onWindowFocusChanged so the AndroidWindow* is guaranteed to
        // be populated by then.
    }

    @Override
    public void onWindowFocusChanged(boolean hasFocus) {
        super.onWindowFocusChanged(hasFocus);
        if (hasFocus) {
            attachBridges(0);
        }
    }

    /** How often, and how far apart, the bridges ask whether android_main has published its window. */
    private static final int ATTACH_RETRIES = 200;
    private static final long ATTACH_RETRY_MS = 50L;

    /**
     * Attach the gesture, accessibility, text and gamepad bridges once the native side has
     * published the object the Java side hands back to it on every call.
     *
     * android_main runs on its own thread and publishes that object only after it has built its
     * window, while the first focus event of a launch arrives as soon as the activity is resumed.
     * Waiting for "the next focus event" left an app that lost the race without a soft keyboard,
     * insets, gestures and TalkBack until the user happened to pull the notification shade: so it
     * asks again every 50 ms, for ten seconds.
     */
    private void attachBridges(final int attempt) {
        if (gestureBridge != null || isFinishing() || isDestroyed()) {
            return;
        }
        long nativePtr = nativeGetWindowPointer();
        if (nativePtr == 0L) {
            if (attempt < ATTACH_RETRIES) {
                getWindow().getDecorView().postDelayed(new Runnable() {
                    @Override
                    public void run() {
                        attachBridges(attempt + 1);
                    }
                }, ATTACH_RETRY_MS);
            }
            return;
        }
        View decor = getWindow().getDecorView();
        gestureBridge = new NativeGestureBridge(nativePtr);
        gestureBridge.attach(this, decor);

        // AccessibilityNodeProvider bridge. Without it TalkBack sees one
        // opaque View and every button, link and text node azul draws is
        // unreachable — the state Android shipped in. Attached to the same
        // decor view and on the same lazily-resolved nativePtr, because the
        // provider needs the AndroidWindow to describe nodes at all.
        accessibilityBridge = new AzulAccessibilityBridge(nativePtr);
        accessibilityBridge.attach(decor);

        // Push the CURRENT ui mode as well as future changes. Android built its
        // window from SystemStyle::default() and never read the device setting,
        // so an app launched on a dark-mode device rendered light and stayed
        // light. onConfigurationChanged alone would only fix the second half.
        pushUiMode(nativePtr);

        // Window insets: status bar, navigation bar, display cutout and the
        // IME. Android had NO inset handling at all, so the system bars drew
        // ON TOP of the app's content — the app's own titlebar rendered under
        // the clock. Since API 35 edge-to-edge is not opt-in, so this is not a
        // nicety.
        NativeTextBridge.installInsetsListener(this, nativePtr);

        // The view the IME attaches to. `onCreateInputConnection` is a VIEW
        // method, so an Activity cannot supply one — NativeActivity's content
        // view answers null and every soft-keyboard keystroke was dropped.
        NativeTextBridge.installInputView(this, nativePtr);

        // Controller hotplug. The native input queue already delivers gamepad
        // buttons and axes; what it cannot deliver is "a pad appeared", which
        // only InputManager.InputDeviceListener reports.
        AzulGamepad.attach(this);
        // NOT AzulMediaSession.start(this) here: a media session is for an app that asked to be a media
        // player (AppConfig::expose_system_media_controls; media_keys::ensure_started calls start from
        // Rust then). Claiming it for every azul app made a widget demo appear on the lock screen as a
        // player and take the hardware media buttons from the user's music app (emulator log:
        // "MediaSessionStack: addSession ... com.azul.AzWidgets/azul").
    }

    /**
     * A notification tap while the app runs. The activity is
     * launchMode="singleTop", so the tap lands HERE instead of starting a
     * second NativeActivity (which would start a second android_main).
     */
    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        setIntent(intent);
        // A sign-in's redirect (AzulAuthSession$RedirectActivity forwards it here): the waiting
        // AuthSession takes it; anything else may be a notification tap.
        if (AzulAuthSession.onIntent(intent)) {
            return;
        }
        AzulNotifications.onIntent(this, intent, false);
        // another app asks the running app to open something (a file shared to it, "Open with", a link of a declared scheme)
        AzulOpenIntent.forward(this, intent, false);
    }

    // ---- the window's first draw, held until the engine has a picture ----------------------------------------------------

    /**
     * How long the window's first draw may be held when the engine never says it posted a picture: the window must never stay away
     * for good (a GPU path that could not start, a failure in the first layout).
     */
    private static final long FIRST_DRAW_HOLD_MS = 4000;
    /**
     * How long after the engine's first picture the window's first draw is still held when that picture was laid out WITHOUT the window's final
     * insets ({@link #insetsMissing}): the picture that has them replaces it in the window's buffer queue before the first draw, so the page
     * never moves under the person (the first dispatch of the insets came after the surface, or the app's request of the system bars is not in
     * them yet: ledger WPS-3). Bounded, because insets that never become final must not hold the window for good either.
     */
    private static final long INSETS_WAIT_MS = 800;
    /**
     * The limit of the hold once the engine said that its thread runs ({@link #engineStarted}): it is at work on the first picture, and a first
     * layout on a slow phone may take longer than {@link #FIRST_DRAW_HOLD_MS}. The platform keeps the starting window for that long (the lab's
     * control held it 12 s and more on Android 14: no limit of its own was met), so the person sees the app's icon until the picture, not an empty
     * window from the fourth second on. Still bounded: an engine that is alive and never posts must not hold the window for good either.
     */
    private static final long ENGINE_HOLD_MS = 15000;
    /**
     * UI thread only: the engine has posted this activity's first picture, or the hold gave up: the window may draw. A field of the activity, not
     * of the process: the process ends with its activity ({@link #onDestroy}), so no activity inherits what an earlier one saw.
     */
    private boolean firstFrameShown;
    /**
     * UI thread only: the engine said that its first picture was laid out without the window's final insets and has not said since that a picture
     * has them ({@link #insetsFinal}).
     */
    private boolean insetsMissing;
    /** UI thread only: the engine said that its thread runs and will post a picture ({@link #engineStarted}): the longer limit applies. */
    private boolean engineStarted;
    /** UI thread only: the engine said that its first picture will not come ({@link #firstPictureFailed}): the window must not wait for it. */
    private boolean pictureFailed;
    /** UI thread only: when the hold first saw the engine's picture (0 before), the start of the wait for the insets. */
    private long firstPictureSeenAt;

    /**
     * THE STARTING WINDOW STAYS UNTIL THE ENGINE HAS A PICTURE.
     *
     * A NativeActivity's window is a surface the engine draws on itself ({@code Window.takeSurface}): the view system never draws
     * it, so there is nothing in the window until the engine posts its first frame, and the system takes the starting window (the
     * app icon on the window colour; before Android 12 the theme's window background) away as soon as the window has "drawn", which
     * for such a window is at once. A cold start showed the empty window, black, for as long as the first layout took (QA's flicker
     * audit: 0.4 s for the smallest app, 1.1 s for the widget gallery; ledger E46). The hold that stood here used
     * {@code SplashScreen.setOnExitAnimationListener}: the system hands the app a COPY of the starting window to remove when it
     * wants, but the copy is a view in a window the view system never draws, so nothing was held on the screen and the black was
     * as long as without it.
     *
     * The window's first draw is held instead, as the AndroidX splash screen library holds it for any app: a pre-draw listener that
     * cancels the draw (the view root asks again at the next frame) until the engine says it posted its first picture
     * ({@link #firstFramePresented}). The system keeps the starting window for as long as the window has not drawn (the lab's control saw
     * no limit of its own in 12 s on Android 14: {@link #ENGINE_HOLD_MS}) and takes it away when it has: the engine's picture is in the window's buffer queue by then.
     */
    private void holdFirstDraw() {
        final View decor = getWindow().getDecorView();
        final long started = SystemClock.uptimeMillis();
        decor.getViewTreeObserver().addOnPreDrawListener(new ViewTreeObserver.OnPreDrawListener() {
            @Override
            public boolean onPreDraw() {
                final boolean engineSaidSo = firstFrameShown;
                // The engine's word sets the limit: FIRST_DRAW_HOLD_MS for an engine that has said nothing, ENGINE_HOLD_MS for one that said it
                // runs, none for one that said its first picture will not come.
                final long deadline = pictureFailed ? 0 : started + (engineStarted ? ENGINE_HOLD_MS : FIRST_DRAW_HOLD_MS);
                if (!engineSaidSo && SystemClock.uptimeMillis() < deadline) {
                    return false;
                }
                // A picture laid out without the final insets: the window waits, bounded, for the one that has them.
                if (engineSaidSo && firstPictureSeenAt == 0) {
                    firstPictureSeenAt = SystemClock.uptimeMillis();
                }
                final boolean waitingForInsets = engineSaidSo && insetsMissing
                        && SystemClock.uptimeMillis() < firstPictureSeenAt + INSETS_WAIT_MS;
                if (waitingForInsets) {
                    return false;
                }
                firstFrameShown = true;
                // On the record: a start whose first draw went ahead at the limit is an engine that never said its first picture was posted.
                android.util.Log.i("azul", "AzulActivity: the window's first draw goes ahead "
                        + (engineSaidSo ? "after the engine's first picture" : "at the hold's limit, the engine never said so")
                        + (engineSaidSo ? "" : pictureFailed ? " (it said its first picture failed)" : engineStarted ? " (it had said that it runs)" : "")
                        + ", " + (SystemClock.uptimeMillis() - started) + " ms after onCreate"
                        + (engineSaidSo && firstPictureSeenAt != 0
                                ? ", " + (SystemClock.uptimeMillis() - firstPictureSeenAt) + " ms after the hold saw the picture"
                                        + (insetsMissing ? ", its insets were not final at the end of the wait" : "")
                                : ""));
                ViewTreeObserver observer = decor.getViewTreeObserver();
                if (observer.isAlive()) {
                    observer.removeOnPreDrawListener(this);
                }
                return true;
            }
        });
    }

    /**
     * THE STARTING WINDOW GOES IN ONE FRAME.
     *
     * When the window has drawn, the system takes the starting window away with an exit animation of its own: the icon dims and the window fades
     * out over the page. In the night mode the starting window is black and the page nearly so, and the fade passes through a window with no icon
     * and no page (the lab's control, 10 starts per row on Android 14 and 15: 3 and 2.5 frames median, 4 and 6 worst; none in the light mode).
     * With an exit listener the system hands the app a copy of the window to remove when it wants: removed at once, the page replaces the starting
     * window in one frame (0 frames of it in 20 of 20 night starts and 20 of 20 light ones, and no launcher showing through, no light picture, no
     * page that moved). The listener holds nothing: the first draw is held by {@link #holdFirstDraw}, which is what the E60 hold got wrong (a copy
     * of the window in a view tree nobody draws does not hold the one on the screen).
     */
    private static final class Splash31 {
        static void cut(android.app.Activity activity) {
            try {
                activity.getSplashScreen().setOnExitAnimationListener(view -> view.remove());
            } catch (RuntimeException e) {
                // The system's own exit then.
            }
        }
    }

    /**
     * The engine posted its first picture (CPU or GPU), from any thread: the window may draw, and with it the system takes the starting
     * window away. The held draw asks again every frame, so the next one goes through.
     */
    public static void firstFramePresented(final android.app.Activity activity) {
        if (!(activity instanceof AzulActivity)) {
            return;
        }
        final AzulActivity azul = (AzulActivity) activity;
        azul.runOnUiThread(() -> azul.firstFrameShown = true);
    }

    /**
     * The engine's thread runs and will post a first picture (told at the start of android_main): the hold lasts up to {@link #ENGINE_HOLD_MS}
     * instead of {@link #FIRST_DRAW_HOLD_MS}.
     */
    public static void engineStarted(final android.app.Activity activity) {
        if (!(activity instanceof AzulActivity)) {
            return;
        }
        final AzulActivity azul = (AzulActivity) activity;
        azul.runOnUiThread(() -> azul.engineStarted = true);
    }

    /** The engine's first picture will not come (its window could not be made, its first layout failed): the window must not wait for it. */
    public static void firstPictureFailed(final android.app.Activity activity) {
        if (!(activity instanceof AzulActivity)) {
            return;
        }
        final AzulActivity azul = (AzulActivity) activity;
        azul.runOnUiThread(() -> azul.pictureFailed = true);
    }

    /**
     * The engine's first picture was laid out without the window's final insets (told BEFORE {@link #firstFramePresented}, and the UI thread runs
     * them in the order they were posted): the window's first draw waits at most {@link #INSETS_WAIT_MS} for {@link #insetsFinal}.
     */
    public static void insetsMissing(final android.app.Activity activity) {
        if (!(activity instanceof AzulActivity)) {
            return;
        }
        final AzulActivity azul = (AzulActivity) activity;
        azul.runOnUiThread(() -> azul.insetsMissing = true);
    }

    /** A picture laid out with the window's final insets is posted: the first draw may go ahead now. */
    public static void insetsFinal(final android.app.Activity activity) {
        if (!(activity instanceof AzulActivity)) {
            return;
        }
        final AzulActivity azul = (AzulActivity) activity;
        azul.runOnUiThread(() -> azul.insetsMissing = false);
    }

    /**
     * Runtime-permission results.
     *
     * Rust calls Activity.requestPermissions directly, but the ANSWER is a Java
     * callback that native code cannot receive — so it lands here.
     */
    @Override
    public void onRequestPermissionsResult(int requestCode, String[] permissions,
                                           int[] grantResults) {
        boolean handled = AzulPermissions.onRequestPermissionsResultProxy(
                this, requestCode, permissions, grantResults);
        if (!handled) {
            super.onRequestPermissionsResult(requestCode, permissions, grantResults);
        }
    }

    // Gamepad buttons and sticks. NativeActivity would consume these itself;
    // forwarding first lets the hotplug-aware path see them, and returning
    // false keeps the normal native queue working for everything else.
    @Override
    public boolean dispatchKeyEvent(KeyEvent event) {
        if (event != null && AzulGamepad.onKey(event, event.getAction() == KeyEvent.ACTION_DOWN)) {
            return true;
        }
        // A hardware keyboard's letters (and the keys `adb shell input text` injects) reached here after
        // the IME and the native input queue passed them by: the character is Android's to read off the
        // event, the decision whether it types is the shell's (android_core::keys).
        if (event != null && event.getAction() == KeyEvent.ACTION_DOWN) {
            long nativePtr = nativeGetWindowPointer();
            if (nativePtr != 0L) {
                NativeTextBridge.keyText(nativePtr, event);
            }
        }
        return super.dispatchKeyEvent(event);
    }

    @Override
    public boolean dispatchGenericMotionEvent(MotionEvent event) {
        if (AzulGamepad.onMotion(event)) {
            return true;
        }
        return super.dispatchGenericMotionEvent(event);
    }

    @Override
    protected void onPause() {
        // Sensors and location keep draining the battery behind a backgrounded
        // app unless something stops them; nothing did. Paused, not stopped: the
        // app asked for the readings once and expects them again after onResume.
        AzulSensors.pause(this);
        // Location updates too: a listener nobody can see the result of is battery for nothing.
        AzulGeolocation.pause();
        // A sign-in's Custom Tab covers the app: noted, so a return without the
        // redirect reads as a cancel (onResume).
        AzulAuthSession.onPause();
        super.onPause();
    }

    /**
     * Hears the screen go off while the app is stopped, null while it is not. Behind the system's file picker the person counts as
     * at the app, and Android tells a stopped activity nothing of a phone that is put away then.
     */
    private BroadcastReceiver screenOff;

    private void hearScreenOff() {
        if (screenOff != null) {
            return;
        }
        BroadcastReceiver receiver = new BroadcastReceiver() {
            @Override
            public void onReceive(Context context, Intent intent) {
                nativeOnScreenOff();
            }
        };
        // Only the system may send this one.
        registerReceiver(receiver, new IntentFilter(Intent.ACTION_SCREEN_OFF));
        screenOff = receiver;
        // Off already: the button was pressed while the picker opened.
        PowerManager power = (PowerManager) getSystemService(Context.POWER_SERVICE);
        if (power != null && !power.isInteractive()) {
            nativeOnScreenOff();
        }
    }

    private void stopHearingScreenOff() {
        if (screenOff != null) {
            unregisterReceiver(screenOff);
            screenOff = null;
        }
    }

    /** Implemented in Rust (dll/src/desktop/shell2/android/bridge.rs). */
    private static native void nativeOnScreenOff();

    @Override
    protected void onStart() {
        super.onStart();
        stopHearingScreenOff();
        AzulBackground.end(this);
    }

    @Override
    protected void onStop() {
        // The engine may hear of it only after this has returned: a dark screen told before that is kept (SuspendWatch).
        super.onStop();
        hearScreenOff();
        AzulBackground.leave(this);
    }

    @Override
    protected void onResume() {
        super.onResume();
        // Back from a sign-in's Custom Tab without its redirect (that arrives in
        // onNewIntent, before onResume): the user closed the tab.
        AzulAuthSession.onResume();
        // The readings the app asked for before the pause.
        AzulSensors.resume(this);
        AzulGeolocation.resume(this);
    }

    @Override
    protected void onDestroy() {
        stopHearingScreenOff();
        AzulGamepad.detach(this);
        AzulSensors.stop(this);
        AzulMediaSession.stop(this);
        AzulBackground.destroyed(this);
        // Returns when the native side has finished: android_main has left its loop and dropped the
        // app (NativeActivity waits for it).
        super.onDestroy();
        // THE PROCESS ENDS WITH ITS ACTIVITY. libazul is not re-entrant: its load-time constructor
        // hands the app's window options to android_main ONCE per process, and every JNI cookie, the
        // input view and the bridges are per-process statics. A second activity in this process
        // (BACK, then the launcher icon: the system keeps a finished app's process cached and starts
        // the next launch in it) found no options, android_main returned at once and the user saw a
        // black window that never drew. A cold start is what a launch from the launcher means for a
        // native app (Unity, Godot and SDL activities do the same).
        android.os.Process.killProcess(android.os.Process.myPid());
    }

    @Override
    public void onConfigurationChanged(Configuration newConfig) {
        super.onConfigurationChanged(newConfig);
        // AndroidManifest declares uiMode in android:configChanges, so the
        // activity is NOT recreated on a dark-mode toggle and this is the only
        // notification we get. On the record: a change the system hands to the activity
        // is one it did not make again (the lab and the QA read this line).
        android.util.Log.i("azul", "AzulActivity: the configuration changed in place: " + newConfig);
        long nativePtr = nativeGetWindowPointer();
        if (nativePtr != 0L) {
            pushUiMode(nativePtr);
        }
    }

    /**
     * Rust -> Java: the icon colour of the system bars. A NativeActivity's window is the app's own
     * surface and it reaches under the status and navigation bars; the bars draw their clock, battery
     * and buttons on top in WHITE unless the window says its bars have a LIGHT background. The shell
     * measures what it drew behind each bar and calls this when it changes.
     *
     * @param statusLight     the background behind the status bar is light: dark icons
     * @param navigationLight the background behind the navigation bar is light: dark buttons
     */
    public static void setSystemBarsAppearance(final android.app.Activity activity, final boolean statusLight,
                                               final boolean navigationLight) {
        if (activity == null) {
            return;
        }
        activity.runOnUiThread(new Runnable() {
            @Override
            public void run() {
                View decor = activity.getWindow().getDecorView();
                if (android.os.Build.VERSION.SDK_INT >= 30) {
                    android.view.WindowInsetsController controller = decor.getWindowInsetsController();
                    if (controller != null) {
                        int light = android.view.WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS;
                        int lightNav = android.view.WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS;
                        controller.setSystemBarsAppearance(statusLight ? light : 0, light);
                        controller.setSystemBarsAppearance(navigationLight ? lightNav : 0, lightNav);
                    }
                } else {
                    int flags = decor.getSystemUiVisibility();
                    // SYSTEM_UI_FLAG_LIGHT_STATUS_BAR is API 23, ..._LIGHT_NAVIGATION_BAR API 26
                    if (android.os.Build.VERSION.SDK_INT >= 23) {
                        flags = statusLight
                                ? (flags | View.SYSTEM_UI_FLAG_LIGHT_STATUS_BAR)
                                : (flags & ~View.SYSTEM_UI_FLAG_LIGHT_STATUS_BAR);
                    }
                    if (android.os.Build.VERSION.SDK_INT >= 26) {
                        flags = navigationLight
                                ? (flags | View.SYSTEM_UI_FLAG_LIGHT_NAVIGATION_BAR)
                                : (flags & ~View.SYSTEM_UI_FLAG_LIGHT_NAVIGATION_BAR);
                    }
                    decor.setSystemUiVisibility(flags);
                }
            }
        });
    }

    /**
     * What the app asks of the system bars and the cutout area (`WindowFlags::system_bars`): applied on the UI thread, at
     * the window's creation and on every change.
     *
     * @param status         0 shown, 1 hidden and a swipe from the edge shows it for a moment (BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE),
     *                       2 hidden and a swipe shows it until it is hidden again (BEHAVIOR_DEFAULT after hide())
     * @param navigation     the same for the navigation bar
     * @param icons          0 the shell picks from what the window draws behind the bar (setSystemBarsAppearance), 1 light icons, 2 dark icons
     * @param drawIntoCutout the window draws into the area of the display cutouts: LAYOUT_IN_DISPLAY_CUTOUT_MODE_ALWAYS (API 30; SHORT_EDGES
     *                       on API 28-29) and edge to edge; false leaves the system's default for the window
     */
    public static void applySystemBars(final android.app.Activity activity, final int status, final int navigation,
                                       final int icons, final boolean drawIntoCutout) {
        if (activity == null) {
            return;
        }
        activity.runOnUiThread(new Runnable() {
            @Override
            public void run() {
                try {
                    android.view.Window window = activity.getWindow();
                    // On the record, with the time: when the app's request of the system bars reaches the window, against the window's insets dispatches.
                    android.util.Log.i("azul", "AzulActivity: system bars asked for status=" + status + " navigation=" + navigation + " icons=" + icons
                            + " cutout=" + drawIntoCutout + ", the window's decor is " + (window.getDecorView().isAttachedToWindow() ? "attached" : "not attached yet"));
                    if (drawIntoCutout && android.os.Build.VERSION.SDK_INT >= 28) {
                        android.view.WindowManager.LayoutParams lp = window.getAttributes();
                        lp.layoutInDisplayCutoutMode = android.os.Build.VERSION.SDK_INT >= 30
                                ? android.view.WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_ALWAYS
                                : android.view.WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES;
                        window.setAttributes(lp);
                        if (android.os.Build.VERSION.SDK_INT >= 30) {
                            window.setDecorFitsSystemWindows(false);
                        }
                    }
                    if (android.os.Build.VERSION.SDK_INT >= 30) {
                        android.view.WindowInsetsController controller = window.getInsetsController();
                        if (controller == null) {
                            android.util.Log.w("AzulBars", "no insets controller yet: the request of the system bars is not applied");
                            return;
                        }
                        applyBar(controller, android.view.WindowInsets.Type.statusBars(), status);
                        applyBar(controller, android.view.WindowInsets.Type.navigationBars(), navigation);
                        // one behaviour for the bars: a bar the app hid is shown for a moment by a swipe, unless it asked for a sticky one
                        boolean transient_ = status == 1 || navigation == 1;
                        boolean sticky = status == 2 || navigation == 2;
                        if (transient_ || sticky) {
                            controller.setSystemBarsBehavior(transient_
                                    ? android.view.WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
                                    : android.view.WindowInsetsController.BEHAVIOR_DEFAULT);
                        }
                        if (icons != 0) {
                            int lightStatus = android.view.WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS;
                            int lightNav = android.view.WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS;
                            // dark icons (2) are the ones for a LIGHT background
                            controller.setSystemBarsAppearance(icons == 2 ? lightStatus : 0, lightStatus);
                            controller.setSystemBarsAppearance(icons == 2 ? lightNav : 0, lightNav);
                        }
                    } else {
                        View decor = window.getDecorView();
                        int flags = decor.getSystemUiVisibility();
                        flags = status == 0 ? (flags & ~View.SYSTEM_UI_FLAG_FULLSCREEN) : (flags | View.SYSTEM_UI_FLAG_FULLSCREEN);
                        flags = navigation == 0
                                ? (flags & ~View.SYSTEM_UI_FLAG_HIDE_NAVIGATION)
                                : (flags | View.SYSTEM_UI_FLAG_HIDE_NAVIGATION);
                        // immersive: a swipe shows the bars; sticky: they hide again by themselves
                        flags &= ~(View.SYSTEM_UI_FLAG_IMMERSIVE | View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY);
                        if (status == 1 || navigation == 1) {
                            flags |= View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY;
                        } else if (status == 2 || navigation == 2) {
                            flags |= View.SYSTEM_UI_FLAG_IMMERSIVE;
                        }
                        if (drawIntoCutout) {
                            flags |= View.SYSTEM_UI_FLAG_LAYOUT_STABLE | View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN;
                        }
                        decor.setSystemUiVisibility(flags);
                    }
                } catch (RuntimeException e) {
                    android.util.Log.w("AzulBars", "system bars not applied: " + e);
                }
            }
        });
    }

    private static void applyBar(android.view.WindowInsetsController controller, int type, int mode) {
        if (mode == 0) {
            controller.show(type);
        } else {
            controller.hide(type);
        }
    }

    /** Map UI_MODE_NIGHT_MASK onto the codes the Rust side expects. */
    private void pushUiMode(long nativePtr) {
        int night = getResources().getConfiguration().uiMode
                & Configuration.UI_MODE_NIGHT_MASK;
        // 0 = undefined (let the Rust side keep whatever it has), 1 = light,
        // 2 = dark. These are azul's own numbers, not Android's, so the
        // constants stay on this side of JNI.
        int mapped = (night == Configuration.UI_MODE_NIGHT_YES) ? 2
                   : (night == Configuration.UI_MODE_NIGHT_NO) ? 1
                   : 0;
        nativeOnUiModeChanged(nativePtr, mapped);
    }

    @Override
    protected void onActivityResult(int requestCode, int resultCode, Intent data) {
        // Route file-picker (and any other dispatched-by-azul) results
        // through AzulFilePicker first. If it claims the request code,
        // we suppress the NativeActivity fall-through (it would be a
        // no-op anyway since NativeActivity doesn't process activity
        // results).
        boolean handled =
                AzulFilePicker.onActivityResultProxy(this, requestCode, resultCode, data);
        if (!handled) {
            super.onActivityResult(requestCode, resultCode, data);
        }
    }

    /** Implemented in Rust (dll/src/desktop/shell2/android/mod.rs). */
    private static native long nativeGetWindowPointer();

    /**
     * The system asks the app to give memory back (TRIM_MEMORY_RUNNING_LOW 10, RUNNING_CRITICAL 15,
     * UI_HIDDEN 20, the background levels 40, 60, 80). NativeActivity forwards only onLowMemory to native
     * code, so the level goes to the shell here.
     */
    @Override
    public void onTrimMemory(int level) {
        super.onTrimMemory(level);
        long nativePtr = nativeGetWindowPointer();
        if (nativePtr != 0L) {
            nativeOnTrimMemory(nativePtr, level);
        }
    }

    /** Implemented in Rust (dll/src/desktop/shell2/android/bridge.rs). */
    private static native void nativeOnTrimMemory(long nativePtr, int level);

    /** Implemented in Rust (dll/src/desktop/shell2/android/bridge.rs). */
    private static native void nativeOnUiModeChanged(long nativePtr, int nightMode);

    /**
     * The system's Back key (and, before API 33, the Back gesture). NativeActivity forwards no Back press to native
     * code and its own answer is to leave: the press goes to the shell instead, which offers it to the app first
     * (its callbacks as an Escape, a popup, a pushed view) and leaves, over JNI and from Rust, when nothing took it.
     */
    @Override
    public void onBackPressed() {
        long nativePtr = nativeGetWindowPointer();
        if (nativePtr != 0L) {
            nativeOnBack(nativePtr);
        } else {
            super.onBackPressed();
        }
    }

    /**
     * API 33+ delivers the Back gesture to a registered callback, never to {@link #onBackPressed} (the manifest's
     * {@code enableOnBackInvokedCallback}): the same press, the same hook.
     */
    private void registerBackCallback() {
        if (android.os.Build.VERSION.SDK_INT >= 33) {
            getOnBackInvokedDispatcher().registerOnBackInvokedCallback(
                    android.window.OnBackInvokedDispatcher.PRIORITY_DEFAULT,
                    new android.window.OnBackInvokedCallback() {
                        @Override
                        public void onBackInvoked() {
                            onBackPressed();
                        }
                    });
        }
    }

    /** Implemented in Rust (dll/src/desktop/shell2/android/bridge.rs). */
    private static native void nativeOnBack(long nativePtr);
}
