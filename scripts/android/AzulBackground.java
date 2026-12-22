// An app that goes on while it is not on the screen (CallbackInfo::start_service): the Java half of
// dll/src/desktop/shell2/android/service.rs.
//
// WHAT WAKES IT, AND HOW OFTEN: AlarmManager, once in the minutes the app asked for (15 at least). The alarm is an
// inexact one that also rings while the phone lies still (Doze); Android then stretches the pauses by itself. The
// broadcast holds the processor awake while the app looks (its loop says when it is done, and no check is longer than
// CHECK_MS), so nothing runs between two checks. No Google service has a part in it.
//
// KIND_KEEPALIVE in addition runs a foreground service for as long as the app is off the screen: Android neither freezes
// nor ends the process then, connections stay open, and the packet that brings a message wakes the phone. Android asks
// a visible notification for it; ours is quiet, and its button ends the service until the app is opened again.
// The type is `specialUse`: none of the named ones is a connection to a person's own mail or chat server (`dataSync` may
// run six hours a day, `remoteMessaging` is for messages between a person's own devices).
//
// It lasts as long as the process. Swiping the app away ends both (AzulActivity.onDestroy ends the process), and a phone
// that was restarted has not opened the app yet. Where the system ended the process to make room for others, the next
// alarm starts one without the app: all it can do is to say so, once, in the words the app left (`ended`).
//
// AndroidManifest.xml declares the service and the receiver; the permissions come with the kind `background` of an app.toml
// (scripts/app_meta.py). An APK without them says so in `support`.

package com.azul.app;

import android.app.Activity;
import android.app.AlarmManager;
import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.pm.PackageManager;
import android.content.pm.ServiceInfo;
import android.graphics.drawable.Icon;
import android.os.Build;
import android.os.Handler;
import android.os.IBinder;
import android.os.Looper;
import android.os.PowerManager;
import android.os.SystemClock;
import android.util.Log;

public final class AzulBackground {

    private AzulBackground() {}

    /** The kinds, as `ServiceKind` counts them; -1 for none. */
    private static final int KIND_NONE = -1;
    private static final int KIND_KEEPALIVE = 1;

    /** What `support` answers. */
    private static final int SUPPORT_NONE = 0;
    private static final int SUPPORT_PERIODIC = 1;
    private static final int SUPPORT_FULL = 2;

    private static final String CHECK = "com.azul.app.CHECK";
    private static final String STOP = "com.azul.app.STOP";
    private static final String CHANNEL = "azul.background";
    /** The notification of the service; the app's own ones have a tag. */
    private static final int NOTIFICATION = 0x415a;
    /** The longest the processor is held awake for one check: a little more than the loop gives itself. */
    private static final long CHECK_MS = 45_000L;

    private static final Handler MAIN = new Handler(Looper.getMainLooper());
    /** Ends a check whose loop hangs. One for all: `postDelayed` counts no time while the phone sleeps, so an old one could
     * ring in the middle of a later check. */
    private static final Runnable TOO_LONG = AzulBackground::checkDone;

    // All of it belongs to the UI thread.
    private static int kind = KIND_NONE;
    private static long pauseMs;
    private static String title = "";
    private static String text = "";
    private static String stop = "";
    private static boolean offScreen;
    /** The person pressed the button of the notification: nothing until the app is opened again. */
    private static volatile boolean stopped;

    // Under the class's lock: the app's loop ends a check from its own thread.
    private static BroadcastReceiver.PendingResult checking;
    private static PowerManager.WakeLock awake;

    private static boolean granted(Context context, String permission) {
        return context.checkSelfPermission("android.permission." + permission) == PackageManager.PERMISSION_GRANTED;
    }

    /** What this APK may do: see the SUPPORT_ numbers. */
    public static int support(Activity activity) {
        if (!granted(activity, "WAKE_LOCK")) {
            return SUPPORT_NONE;
        }
        boolean service = Build.VERSION.SDK_INT < 28 || granted(activity, "FOREGROUND_SERVICE");
        boolean type = Build.VERSION.SDK_INT < 34 || granted(activity, "FOREGROUND_SERVICE_SPECIAL_USE");
        return service && type ? SUPPORT_FULL : SUPPORT_PERIODIC;
    }

    /** What the app wants from now on; `wanted` is the kind, or -1 for nothing. From the app's thread. */
    public static void configure(final Activity activity, final int wanted, final int minutes, final String newTitle,
                                 final String newText, final String newStop, final String ended) {
        activity.runOnUiThread(() -> {
            words(activity).edit().putString("ended", wanted == KIND_NONE ? "" : ended).apply();
            kind = wanted;
            pauseMs = minutes * 60_000L;
            title = newTitle;
            text = newText;
            stop = newStop;
            if (offScreen && !stopped) {
                // The app changed its mind in the background: a service cannot be STARTED from here.
                if (kind == KIND_NONE) {
                    quit(activity);
                } else {
                    arm(activity);
                }
            }
        });
    }

    /** The app left the screen (AzulActivity.onStop). */
    static void leave(Activity activity) {
        offScreen = true;
        if (kind == KIND_NONE) {
            return;
        }
        arm(activity);
        if (kind == KIND_KEEPALIVE) {
            try {
                // Android allows it for some seconds after an activity was on the screen.
                Intent intent = new Intent(activity, Connection.class);
                if (Build.VERSION.SDK_INT >= 26) {
                    activity.startForegroundService(intent);
                } else {
                    activity.startService(intent);
                }
            } catch (Throwable t) {
                // The alarm still wakes the app.
                Log.w("azul", "AzulBackground: no foreground service: " + t);
            }
        }
    }

    /** The app is on the screen (AzulActivity.onStart), or its activity ends (onDestroy). */
    static void end(Activity activity) {
        offScreen = false;
        stopped = false;
        quit(activity);
        checkDone();
    }

    /** The activity is gone, and the process goes with it. The person closed the app, or the system took the activity: then the alarm stays,
     * to say so. */
    static void destroyed(Activity activity) {
        if (activity.isFinishing()) {
            end(activity);
        } else if (Connection.shown) {
            activity.stopService(new Intent(activity, Connection.class));
        }
    }

    /** What the next process has to know. */
    private static SharedPreferences words(Context context) {
        return context.getSharedPreferences("azul.background", Context.MODE_PRIVATE);
    }

    /** No alarm and no service any more. */
    private static void quit(Context context) {
        try {
            alarms(context).cancel(check(context));
            // Android ends an app whose service is stopped before it has shown its notification: that one stops itself.
            if (Connection.shown) {
                context.stopService(new Intent(context, Connection.class));
            }
        } catch (Throwable t) {
            Log.w("azul", "AzulBackground: " + t);
        }
    }

    private static AlarmManager alarms(Context context) {
        return (AlarmManager) context.getSystemService(Context.ALARM_SERVICE);
    }

    private static PendingIntent broadcast(Context context, String action) {
        Intent intent = new Intent(context, Receiver.class).setAction(action);
        return PendingIntent.getBroadcast(context, 0, intent,
                PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
    }

    private static PendingIntent check(Context context) {
        return broadcast(context, CHECK);
    }

    /** The next check, one pause from now. */
    private static void arm(Context context) {
        try {
            alarms(context).setAndAllowWhileIdle(AlarmManager.ELAPSED_REALTIME_WAKEUP,
                    SystemClock.elapsedRealtime() + pauseMs, check(context));
        } catch (Throwable t) {
            Log.w("azul", "AzulBackground: no alarm: " + t);
        }
    }

    /** The phone's processor runs until {@link #checkDone}, or for CHECK_MS. From any thread. */
    public static synchronized void stayAwake(Context context) {
        if (stopped) {
            return; // the person ended it: the system may freeze the app
        }
        if (awake == null) {
            PowerManager power = (PowerManager) context.getApplicationContext().getSystemService(Context.POWER_SERVICE);
            awake = power.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "azul:check");
            awake.setReferenceCounted(false);
        }
        awake.acquire(CHECK_MS);
    }

    /** The app has looked; the phone may sleep. From any thread. */
    public static synchronized void checkDone() {
        MAIN.removeCallbacks(TOO_LONG);
        if (awake != null && awake.isHeld()) {
            awake.release();
        }
        if (checking != null) {
            checking.finish();
            checking = null;
        }
    }

    /** The broadcast lasts as long as the check. False: one is on. */
    private static synchronized boolean begin(BroadcastReceiver receiver, Context context) {
        if (checking != null) {
            return false;
        }
        checking = receiver.goAsync();
        stayAwake(context);
        return true;
    }

    /** Tells the app's loop to look for news. False when there is no loop. */
    private static native boolean nativeCheck();

    /** The alarm, and the button. */
    public static final class Receiver extends BroadcastReceiver {
        @Override
        public void onReceive(Context context, Intent intent) {
            if (kind == KIND_NONE) {
                sayItEnded(context);
                return;
            }
            if (!offScreen || stopped) {
                return;
            }
            if (STOP.equals(intent.getAction())) {
                stopped = true;
                quit(context);
                return;
            }
            arm(context);
            if (!begin(this, context)) {
                return;
            }
            if (!nativeCheck()) {
                checkDone();
                return;
            }
            // The loop says when it is done; should it hang, the broadcast ends before Android ends the app for it.
            MAIN.postDelayed(TOO_LONG, CHECK_MS);
        }

        /** An alarm that outlived its process started this one, without the app: it is told once. */
        private static void sayItEnded(Context context) {
            String ended = words(context).getString("ended", "");
            if (ended.isEmpty()) {
                return;
            }
            words(context).edit().remove("ended").apply();
            NotificationManager manager = (NotificationManager) context.getSystemService(Context.NOTIFICATION_SERVICE);
            manager.notify(NOTIFICATION, quiet(context, "", ended).setAutoCancel(true).build());
        }
    }

    /** A notification without a sound that opens the app; without a title the app's name is it. */
    private static Notification.Builder quiet(Context context, String title, String text) {
        String app = String.valueOf(context.getApplicationInfo().loadLabel(context.getPackageManager()));
        Notification.Builder builder;
        if (Build.VERSION.SDK_INT >= 26) {
            // The person reads this name in the system's settings of the app. (Android refuses an empty one.)
            NotificationChannel channel = new NotificationChannel(CHANNEL, app, NotificationManager.IMPORTANCE_LOW);
            channel.setShowBadge(false);
            ((NotificationManager) context.getSystemService(Context.NOTIFICATION_SERVICE)).createNotificationChannel(channel);
            builder = new Notification.Builder(context, CHANNEL);
        } else {
            builder = new Notification.Builder(context).setPriority(Notification.PRIORITY_LOW);
        }
        int icon = context.getApplicationInfo().icon;
        Intent open = new Intent(context, AzulActivity.class)
                .setFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_SINGLE_TOP);
        return builder.setSmallIcon(icon != 0 ? icon : android.R.drawable.ic_dialog_info)
                .setContentTitle(title.isEmpty() ? app : title)
                .setContentText(text)
                .setShowWhen(false)
                .setContentIntent(PendingIntent.getActivity(context, 0, open, PendingIntent.FLAG_IMMUTABLE));
    }

    /** The foreground service: it holds the process and does nothing itself. */
    public static final class Connection extends Service {
        /** Its notification is up: from here on it may be stopped from outside. The UI thread's. */
        static boolean shown;

        @Override
        public int onStartCommand(Intent intent, int flags, int startId) {
            try {
                Notification notification = quiet(this, title, text)
                        .setOngoing(true)
                        .addAction(new Notification.Action.Builder((Icon) null, stop, broadcast(this, STOP)).build())
                        .build();
                if (Build.VERSION.SDK_INT >= 34) {
                    startForeground(NOTIFICATION, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE);
                } else {
                    startForeground(NOTIFICATION, notification);
                }
                shown = true;
            } catch (Throwable t) {
                Log.w("azul", "AzulBackground: the service has no notification: " + t);
                stopSelf();
            }
            if (!offScreen || stopped || kind != KIND_KEEPALIVE) {
                // The person was back before the service was.
                stopSelf();
            }
            // Started again by the system it would be a process without the app.
            return START_NOT_STICKY;
        }

        @Override
        public void onDestroy() {
            shown = false;
            super.onDestroy();
        }

        @Override
        public IBinder onBind(Intent intent) {
            return null;
        }
    }
}
