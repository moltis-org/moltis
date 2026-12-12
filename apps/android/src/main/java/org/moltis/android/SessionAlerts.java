package org.moltis.android;

import android.Manifest;
import android.app.Activity;
import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.pm.PackageManager;
import android.os.Build;

/** One replaceable, content-free alert per saved server. */
final class SessionAlerts {
    private static final String CHANNEL = "sessions";
    private static final String SERVER = "org.moltis.android.SERVER";
    private final Activity activity;
    private final NotificationManager manager;
    private final SharedPreferences preferences;

    SessionAlerts(Activity activity) {
        this.activity = activity;
        preferences = activity.getSharedPreferences("alerts", Activity.MODE_PRIVATE);
        manager = activity.getSystemService(NotificationManager.class);
        manager.createNotificationChannel(new NotificationChannel(CHANNEL, "Session updates",
                NotificationManager.IMPORTANCE_DEFAULT));
    }

    boolean enabled(String id) {
        return preferences.getBoolean("enabled." + id, false) && manager.areNotificationsEnabled();
    }

    boolean requestEnable(String id) {
        if (Build.VERSION.SDK_INT >= 33 && activity.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS)
                != PackageManager.PERMISSION_GRANTED) {
            activity.requestPermissions(new String[]{Manifest.permission.POST_NOTIFICATIONS}, 2);
            return true;
        }
        enableGranted(id);
        return false;
    }

    void enableGranted(String id) {
        preferences.edit().putBoolean("enabled." + id, true).apply();
    }

    void forget(String id) {
        preferences.edit().remove("enabled." + id).apply();
        clear(id);
    }

    private void clear(String id) {
        preferences.edit().remove("route." + id).remove("event." + id).apply();
        manager.cancel(id, 1);
    }

    void clearApproval(String id, String session) {
        if (preferences.getString("event." + id, "").startsWith("approval/")
                && AlertRoute.targets(preferences.getString("route." + id, null), id, session)) {
            clear(id);
        }
    }

    void post(String id, String session, String eventId, boolean approval) {
        if (!enabled(id) || eventId.isEmpty()) return;
        String event = (approval ? "approval/" : "final/") + eventId;
        if (event.equals(preferences.getString("event." + id, null))) return;
        AlertRoute route = new AlertRoute(id, session);
        preferences.edit().putString("route." + id, route.saved()).putString("event." + id, event).apply();
        Intent open = new Intent(activity, SessionsActivity.class)
                .addFlags(Intent.FLAG_ACTIVITY_CLEAR_TOP | Intent.FLAG_ACTIVITY_SINGLE_TOP)
                .setIdentifier(route.ticket).putExtra(SERVER, id);
        PendingIntent tap = PendingIntent.getActivity(activity, 0, open,
                PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_ONE_SHOT);
        Notification alert = new Notification.Builder(activity, CHANNEL)
                .setSmallIcon(android.R.drawable.ic_dialog_info).setContentTitle("Moltis")
                .setContentText(approval ? "A command needs your approval" : "A reply is ready")
                .setVisibility(Notification.VISIBILITY_PRIVATE).setAutoCancel(true).setContentIntent(tap).build();
        manager.notify(id, 1, alert);
    }

    AlertRoute consume(Intent intent, SharedPreferences servers) {
        String id = intent.getStringExtra(SERVER);
        if (id == null || !servers.contains(id)) return null;
        AlertRoute route = AlertRoute.resolve(preferences.getString("route." + id, null), id, intent.getIdentifier());
        if (route != null) preferences.edit().remove("route." + id).apply();
        return route;
    }
}
