// Notifications with a delivery time (Notification::deliver_at) on Android: the Java half of the
// scheduling in dll/src/desktop/notifications/android.rs.
//
// Android has no "show this at nine": an app gives AlarmManager a time and a broadcast, and shows
// the notification itself when the broadcast comes. The broadcast starts the process when it is
// not running, WITHOUT the native library, so everything the notification says is kept here, in
// SharedPreferences, one entry per notification id.
//
//   * One alarm per id: scheduling an id again replaces it, `cancel` takes it away. The app does
//     both on its own thread while a broadcast may be on its way on the UI thread: one lock, and
//     the broadcast names the time it was set for, so an old one never rings a newer entry.
//   * Alarms do not survive a reboot or an update of the app; `Receiver` sets the kept ones again.
//     One whose time passed while the phone was off is shown then, once, unless it is more than
//     a day old.
//   * Exact where the system allows it (API 31+: the app holds SCHEDULE_EXACT_ALARM or
//     USE_EXACT_ALARM), else inexact: the system may show it some minutes late.
//
// AndroidManifest.xml declares `AzulAlarms$Receiver` and RECEIVE_BOOT_COMPLETED. An APK without
// the receiver schedules nothing (`support` says so) and the process holds the times instead.

package com.azul.notify;

import android.app.Activity;
import android.app.AlarmManager;
import android.app.PendingIntent;
import android.content.BroadcastReceiver;
import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.net.Uri;
import android.os.Build;

import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

import java.util.ArrayList;
import java.util.List;

public final class AzulAlarms {

    private AzulAlarms() {}

    private static final String BROADCAST_ALARM = "com.azul.notify.ALARM";
    private static final String EXTRA_AT = "azul.alarm.at";
    private static final String PREFS = "azul.alarms";
    /** Android refuses an app's 501st alarm with an exception. */
    private static final int MAX_ALARMS = 400;
    /** A notification that is later than this is not shown any more. */
    private static final long LATEST_MS = 24L * 60L * 60L * 1000L;

    private static AlarmManager alarms(Context context) {
        return (AlarmManager) context.getSystemService(Context.ALARM_SERVICE);
    }

    private static SharedPreferences prefs(Context context) {
        return context.getSharedPreferences(PREFS, Context.MODE_PRIVATE);
    }

    private static boolean exactAllowed(AlarmManager am) {
        return Build.VERSION.SDK_INT < 31 || am.canScheduleExactAlarms();
    }

    /** 0 = this APK cannot schedule, 1 = some minutes late at worst, 2 = to the minute. */
    public static int support(Activity activity) {
        try {
            // Throws when the manifest does not declare the receiver.
            activity.getPackageManager().getReceiverInfo(
                    new ComponentName(activity, Receiver.class), 0);
            AlarmManager am = alarms(activity);
            if (am == null) {
                return 0;
            }
            return exactAllowed(am) ? 2 : 1;
        } catch (Throwable t) {
            return 0;
        }
    }

    /** The broadcast of the alarm `tag`: the data URI keeps two alarms' intents apart. */
    private static PendingIntent broadcast(Context context, String tag, long atMs,
                                           int extraFlags) {
        Intent intent = new Intent(context, Receiver.class);
        intent.setAction(BROADCAST_ALARM);
        intent.setData(Uri.fromParts("azul-alarm", tag, null));
        intent.putExtra(EXTRA_AT, atMs);
        return PendingIntent.getBroadcast(context, 0, intent,
                PendingIntent.FLAG_IMMUTABLE | extraFlags);
    }

    private static void arm(Context context, String tag, long atMs) {
        AlarmManager am = alarms(context);
        PendingIntent pi = broadcast(context, tag, atMs, PendingIntent.FLAG_UPDATE_CURRENT);
        if (exactAllowed(am)) {
            am.setExactAndAllowWhileIdle(AlarmManager.RTC_WAKEUP, atMs, pi);
        } else {
            am.setAndAllowWhileIdle(AlarmManager.RTC_WAKEUP, atMs, pi);
        }
    }

    /**
     * Show the notification at `atMs` (ms since 1970); the other parameters are
     * AzulNotifications.post's.
     *
     * @return "" when the system keeps it, otherwise why not.
     */
    public static synchronized String schedule(Activity activity, long atMs, String channelName,
                                               String tag, int requestCode, String title,
                                               String body, String[] actionIds,
                                               String[] actionLabels, String payload,
                                               boolean silent, int pendingIntentFlags) {
        try {
            SharedPreferences prefs = prefs(activity);
            if (!prefs.contains(tag) && prefs.getAll().size() >= MAX_ALARMS) {
                return "too many scheduled notifications are waiting";
            }
            JSONObject kept = new JSONObject();
            kept.put("at", atMs);
            kept.put("activity", activity.getClass().getName());
            kept.put("channel", channelName);
            kept.put("code", requestCode);
            kept.put("title", title);
            kept.put("body", body);
            kept.put("ids", strings(actionIds));
            kept.put("labels", strings(actionLabels));
            kept.put("payload", payload);
            kept.put("silent", silent);
            kept.put("flags", pendingIntentFlags);
            // Kept first: an alarm that fires finds its entry.
            prefs.edit().putString(tag, kept.toString()).commit();
            arm(activity, tag, atMs);
            return "";
        } catch (Throwable t) {
            cancel(activity, tag);
            return "AlarmManager: " + t;
        }
    }

    /** Take the alarm `tag` away. */
    public static synchronized void cancel(Context context, String tag) {
        try {
            prefs(context).edit().remove(tag).apply();
            PendingIntent pi = broadcast(context, tag, 0, PendingIntent.FLAG_NO_CREATE);
            if (pi != null) {
                alarms(context).cancel(pi);
                pi.cancel();
            }
        } catch (Throwable t) {
            // An alarm that is already gone is what a cancel wants.
        }
    }

    private static JSONArray strings(String[] items) {
        JSONArray out = new JSONArray();
        if (items != null) {
            for (String item : items) {
                out.put(item);
            }
        }
        return out;
    }

    private static String[] strings(JSONArray items) throws JSONException {
        String[] out = new String[items == null ? 0 : items.length()];
        for (int i = 0; i < out.length; i++) {
            out[i] = items.getString(i);
        }
        return out;
    }

    /**
     * The alarm `tag`, set for `atMs`, is due: show it and forget it, so nothing is shown twice. An
     * entry for another time is a newer one, with an alarm of its own.
     */
    private static synchronized void ring(Context context, String tag, long atMs) {
        SharedPreferences prefs = prefs(context);
        String raw = prefs.getString(tag, null);
        if (raw == null) {
            return;
        }
        try {
            JSONObject kept = new JSONObject(raw);
            if (kept.getLong("at") != atMs) {
                return;
            }
            if (atMs > System.currentTimeMillis()) {
                // The alarm before this one came due while `arm` had given its broadcast the new
                // time already: that time is still to come.
                arm(context, tag, atMs);
                return;
            }
            prefs.edit().remove(tag).commit();
            String payload = kept.getString("payload");
            String why = AzulNotifications.show(context, kept.getString("activity"),
                    kept.getString("channel"), tag, kept.getInt("code"), kept.getString("title"),
                    kept.getString("body"), strings(kept.optJSONArray("ids")),
                    strings(kept.optJSONArray("labels")), payload, kept.getBoolean("silent"),
                    kept.getInt("flags"));
            if (!why.isEmpty()) {
                AzulNotifications.failed(context, tag, payload);
            }
        } catch (JSONException e) {
            // A corrupt entry is dropped rather than repaired.
            prefs.edit().remove(tag).commit();
        }
    }

    /** After a reboot, an update or a changed right to exact alarms: set every kept alarm again. */
    private static synchronized void armAll(Context context) {
        long now = System.currentTimeMillis();
        List<String> tags = new ArrayList<>(prefs(context).getAll().keySet());
        for (String tag : tags) {
            try {
                long at = new JSONObject(prefs(context).getString(tag, "")).getLong("at");
                if (at > now) {
                    arm(context, tag, at);
                } else if (now - at <= LATEST_MS) {
                    ring(context, tag, at);
                } else {
                    prefs(context).edit().remove(tag).apply();
                }
            } catch (Throwable t) {
                prefs(context).edit().remove(tag).apply();
            }
        }
    }

    /** The alarms' broadcast, and the system's own after a reboot or an update (manifest). */
    public static final class Receiver extends BroadcastReceiver {
        @Override
        public void onReceive(Context context, Intent intent) {
            if (intent == null || intent.getAction() == null) {
                return;
            }
            try {
                switch (intent.getAction()) {
                    case BROADCAST_ALARM:
                        if (intent.getData() != null) {
                            ring(context, intent.getData().getSchemeSpecificPart(),
                                    intent.getLongExtra(EXTRA_AT, 0));
                        }
                        break;
                    case Intent.ACTION_BOOT_COMPLETED:
                    case Intent.ACTION_MY_PACKAGE_REPLACED:
                    case "android.app.action.SCHEDULE_EXACT_ALARM_PERMISSION_STATE_CHANGED":
                        armAll(context);
                        break;
                    default:
                        break;
                }
            } catch (Throwable t) {
                // Never let a receiver crash the process.
            }
        }
    }
}
