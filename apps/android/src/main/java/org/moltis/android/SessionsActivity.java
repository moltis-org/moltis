package org.moltis.android;

import android.app.Activity;
import android.app.AlertDialog;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.pm.PackageManager;
import android.net.Uri;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.text.InputType;
import android.view.View;
import android.widget.*;

import org.json.JSONArray;
import org.json.JSONObject;

import java.net.URI;
import java.util.Map;
import java.util.concurrent.TimeUnit;
import okhttp3.OkHttpClient;
import java.util.TreeMap;
import java.util.UUID;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

public final class SessionsActivity extends Activity {
    private final ExecutorService network = Executors.newSingleThreadExecutor();
    private final Handler main = new Handler(Looper.getMainLooper());
    private SharedPreferences servers, navigation;
    private ServerStore secrets;
    private SessionAlerts alerts;
    private InvitationPreview invitation;
    private CheckBox notifications;
    private String serverId, session;
    private int generation;
    private LinearLayout page;
    private TextView status, history;
    private EditText composer;
    private Button send, attach;
    private Uri selectedFile;
    private boolean visible, connected, sending;
    private ScreenOwner pendingResult;
    private String liveRun;
    private Button stop, earlier;
    private TextView live;
    private LinearLayout approvals;
    private SessionSocket socket;
    private final OkHttpClient http = new OkHttpClient.Builder().followRedirects(false)
            .followSslRedirects(false).retryOnConnectionFailure(false).pingInterval(15, TimeUnit.SECONDS).build();
    private final SessionSocket.Loop loop = new SessionSocket.Loop() {
        public void execute(Runnable action) { main.post(action); }
        public void later(Runnable action, long delay) { main.postDelayed(action, delay); }
    };

    @Override public void onCreate(Bundle state) {
        super.onCreate(state);
        servers = getSharedPreferences("servers", MODE_PRIVATE);
        navigation = getSharedPreferences("navigation", MODE_PRIVATE);
        secrets = new ServerStore(getSharedPreferences("credentials", MODE_PRIVATE));
        alerts = new SessionAlerts(this);
        AlertRoute route = alerts.consume(getIntent(), servers);
        if (route != null) {
            openAlert(route);
            return;
        }
        serverId = navigation.getString("server", null);
        if (serverId != null && servers.contains(serverId)) {
            session = navigation.getString("session." + serverId, null);
            ScreenOwner owner = new ScreenOwner(serverId, session);
            boolean sameScreen = state != null && owner.matches(state.getString("draftServer"), state.getString("draftSession"));
            if (session != null) {
                conversation();
                if (sameScreen) {
                    composer.setText(state.getString("draftText", ""));
                    selectedFile = state.getParcelable("draftFile");
                    if (selectedFile != null) attach.setText("Remove attachment");
                }
            } else list();
            if (sameScreen && state.getBoolean("pendingResult")) pendingResult = owner;
        } else picker("");
    }

    @Override protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        AlertRoute route = alerts.consume(intent, servers);
        if (route == null || (route.serverId.equals(serverId) && route.session.equals(session))) return;
        if (session != null && (composer.length() > 0 || selectedFile != null)) {
            new AlertDialog.Builder(this).setMessage("Discard this draft and open the other conversation?")
                    .setNegativeButton("Keep editing", null)
                    .setPositiveButton("Discard draft", (dialog, which) -> openAlert(route)).show();
        } else openAlert(route);
    }

    private void openAlert(AlertRoute route) {
        serverId = route.serverId;
        navigation.edit().putString("server", serverId).apply();
        openSession(route.session);
    }

    private void screen(String title) {
        closeInvitation();
        disconnect();
        generation++;
        main.removeCallbacksAndMessages(null);
        // A notification can change screens while Android owns a picker or permission dialog.
        pendingResult = null;
        selectedFile = null;
        page = new LinearLayout(this);
        page.setOrientation(LinearLayout.VERTICAL);
        int gap = Math.round(16 * getResources().getDisplayMetrics().density);
        page.setOnApplyWindowInsetsListener((view, insets) -> {
            view.setPadding(gap + insets.getSystemWindowInsetLeft(), gap + insets.getSystemWindowInsetTop(),
                    gap + insets.getSystemWindowInsetRight(), gap + insets.getSystemWindowInsetBottom());
            return insets;
        });
        setContentView(page);
        TextView heading = label(page, title);
        heading.setTextSize(24);
        status = label(page, "");
        status.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
    }

    private TextView label(LinearLayout parent, String text) {
        TextView view = new TextView(this);
        view.setText(text);
        parent.addView(view);
        return view;
    }

    private Button button(LinearLayout parent, String title, Runnable action) {
        Button button = new Button(this);
        button.setText(title);
        parent.addView(button);
        button.setOnClickListener(view -> action.run());
        return button;
    }

    private LinearLayout scrolling() {
        ScrollView scroll = new ScrollView(this);
        page.addView(scroll, new LinearLayout.LayoutParams(-1, 0, 1));
        LinearLayout items = new LinearLayout(this);
        items.setOrientation(LinearLayout.VERTICAL);
        scroll.addView(items);
        return items;
    }

    private EditText input(String hint, int type) {
        EditText field = new EditText(this);
        field.setHint(hint);
        field.setInputType(type);
        page.addView(field);
        return field;
    }

    private void picker(String message) {
        serverId = null;
        session = null;
        navigation.edit().remove("server").apply();
        screen("Servers");
        status.setText(message);
        button(page, "Preview pairing invitation", () -> invitation = new InvitationPreview(this));
        LinearLayout saved = scrolling();
        TreeMap<String, String> byAddress = new TreeMap<>();
        servers.getAll().forEach((id, address) -> byAddress.put((String) address, id));
        byAddress.forEach((address, id) -> button(saved, address, () -> select(id)));
        EditText address = input("https://moltis.example.com", InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_URI);
        EditText key = input("Server API key", InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_PASSWORD);
        key.setSaveEnabled(false);
        button(page, "Save and connect", () -> {
            try {
                String origin = Gateway.origin(address.getText().toString()).toString();
                String token = key.getText().toString().trim();
                if (token.isEmpty()) throw new IllegalArgumentException("Enter the server API key");
                String id = byAddress.getOrDefault(origin, UUID.randomUUID().toString());
                secrets.save(id, token);
                if (servers.contains(id)) alerts.forget(id);
                servers.edit().putString(id, origin).apply();
                key.setText("");
                select(id);
            } catch (Exception error) { status.setText(error.getMessage()); }
        });
    }

    private void select(String id) {
        serverId = id;
        navigation.edit().putString("server", id).apply();
        list();
    }

    private String address() { return servers.getString(serverId, ""); }

    private interface Request { Object run(URI server, String token) throws Exception; }
    private interface Result { void show(Object value) throws Exception; }

    private void request(Request request, Result result, Runnable failed) {
        int owner = generation;
        String ownerId = serverId;
        URI server = Gateway.origin(address());
        network.execute(() -> {
            try {
                Object value = request.run(server, secrets.load(ownerId, server.toString()));
                main.post(() -> {
                    if (owner != generation) return;
                    try { result.show(value); } catch (Exception error) { status.setText("Unexpected gateway response"); }
                });
            } catch (Exception error) {
                main.post(() -> {
                    if (owner != generation) return;
                    if (error instanceof Gateway.Unauthorized) {
                        secrets.forget(ownerId, server.toString());
                        alerts.forget(ownerId);
                        picker(server + " • " + error.getMessage());
                    } else {
                        status.setText(error.getMessage());
                        failed.run();
                    }
                });
            }
        });
    }

    private void list() {
        session = null;
        navigation.edit().remove("session." + serverId).apply();
        screen("Sessions");
        label(page, address());
        button(page, "Switch server", () -> picker(""));
        button(page, "New conversation", () -> openSession(UUID.randomUUID().toString()));
        button(page, "Refresh sessions", this::list);
        notifications = new CheckBox(this);
        notifications.setText("Notify about replies and approvals while connected");
        notifications.setChecked(alerts.enabled(serverId));
        notifications.setOnClickListener(view -> {
            if (!notifications.isChecked()) alerts.forget(serverId);
            else if (alerts.requestEnable(serverId)) pendingResult = new ScreenOwner(serverId, null);
        });
        page.addView(notifications);
        LinearLayout items = scrolling();
        status.setText("Loading sessions…");
        request((server, token) -> Gateway.call(server, token, "sessions.list", new JSONObject()), value -> {
            JSONArray entries = (JSONArray) value;
            status.setText(entries.length() == 0 ? "No sessions" : "");
            boolean hasProjects = false;
            Map<String, String> projects = new TreeMap<>();
            for (int i = 0; i < entries.length(); i++) {
                if (!entries.getJSONObject(i).isNull("projectId")) hasProjects = true;
            }
            renderChats(items, entries, projects);
            if (hasProjects) request((server, token) -> Gateway.call(server, token, "projects.list", new JSONObject()), data -> {
                JSONArray rows = (JSONArray) data;
                for (int i = 0; i < rows.length(); i++) {
                    JSONObject project = rows.getJSONObject(i);
                    projects.put(project.getString("id"), project.getString("label"));
                }
                renderChats(items, entries, projects);
            }, () -> {});
        }, () -> {});
    }

    private void renderChats(LinearLayout items, JSONArray entries, Map<String, String> projects) throws Exception {
        items.removeAllViews();
        String section = "";
        for (int i = 0; i < entries.length(); i++) {
            JSONObject item = entries.getJSONObject(i);
            if (item.optBoolean("archived")) continue;
            String key = item.getString("key");
            boolean pin = item.optBoolean("pinned");
            String group = pin ? "Pinned" : "Recent";
            if (!group.equals(section)) label(items, group);
            section = group;
            String name = item.isNull("label") ? key : item.getString("label");
            String project = projects.get(item.optString("projectId", ""));
            LinearLayout row = new LinearLayout(this);
            items.addView(row);
            Button chat = button(row, project == null ? name : name + " · " + project, () -> openSession(key));
            chat.setLayoutParams(new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1));
            // Limited relay views omit projectId and do not grant organization actions.
            if (item.has("projectId") && item.has("pinned")) {
                Button more = button(row, "⋯", () -> new AlertDialog.Builder(this).setTitle(name)
                        .setItems(new String[]{pin ? "Unpin chat" : "Pin chat", "Move to project"}, (dialog, choice) -> {
                            if (choice == 0) organize(key, "pinned", !pin);
                            else chooseProject(key);
                        }).show());
                more.setContentDescription("Organize " + name);
            }
        }
        for (int i = 0; i < entries.length(); i++) {
            JSONObject item = entries.getJSONObject(i);
            if (!item.optBoolean("archived")) continue;
            if (!"Archived".equals(section)) label(items, "Archived");
            section = "Archived";
            String key = item.getString("key");
            button(items, item.isNull("label") ? key : item.getString("label"), () -> openSession(key));
        }
    }

    private void organize(String key, String field, Object value) {
        request((server, token) -> Gateway.call(server, token, "sessions.organize",
                new JSONObject().put("key", key).put(field, value)), result -> list(), () -> {});
    }

    private void chooseProject(String key) {
        request((server, token) -> Gateway.call(server, token, "projects.list", new JSONObject()), data -> {
            JSONArray projects = (JSONArray) data;
            String[] labels = new String[projects.length() + 2];
            labels[0] = "New project…";
            labels[1] = "No project";
            for (int i = 0; i < projects.length(); i++) labels[i + 2] = projects.getJSONObject(i).getString("label");
            new AlertDialog.Builder(this).setTitle("Move to project").setItems(labels, (dialog, index) -> {
                if (index == 0) newProject(key);
                else organize(key, "projectId", index == 1 ? "" : projects.optJSONObject(index - 2).optString("id"));
            }).show();
        }, () -> {});
    }

    private void newProject(String key) {
        EditText field = new EditText(this);
        field.setHint("Project name");
        field.setSingleLine();
        new AlertDialog.Builder(this).setTitle("New project").setView(field)
                .setNegativeButton("Cancel", null).setPositiveButton("Create and move", (dialog, which) -> {
                    String name = field.getText().toString().trim();
                    if (name.isEmpty()) { status.setText("Enter a project name"); return; }
                    request((server, token) -> Gateway.call(server, token, "projects.upsert", new JSONObject().put("label", name)),
                            result -> organize(key, "projectId", ((JSONObject) result).getString("id")), () -> {});
                }).show();
    }

    private void openSession(String key) {
        session = key;
        navigation.edit().putString("session." + serverId, key).apply();
        conversation();
    }

    private void conversation() {
        screen(session);
        label(page, address());
        button(page, "All sessions", this::list);
        LinearLayout messages = scrolling();
        earlier = button(messages, "", () -> {
            if (connected && socket != null) {
                earlier.setEnabled(false);
                socket.refreshHistory();
            }
        });
        earlier.setVisibility(View.GONE);
        history = label(messages, "");
        live = label(messages, "");
        approvals = new LinearLayout(this);
        approvals.setOrientation(LinearLayout.VERTICAL);
        messages.addView(approvals);
        history.setTextIsSelectable(true);
        composer = input("Message", InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_MULTI_LINE);
        attach = button(page, "Attach file", () -> {
            if (selectedFile != null) { selectedFile = null; attach.setText("Attach file"); return; }
            Intent intent = new Intent(Intent.ACTION_OPEN_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE).setType("*/*");
            pendingResult = new ScreenOwner(serverId, session);
            startActivityForResult(intent, 1);
        });
        LinearLayout actions = new LinearLayout(this);
        page.addView(actions);
        send = button(actions, "Send", this::send);
        stop = button(actions, "Stop", () -> {
            if (socket != null) socket.stop((value, error) -> status.setText(error != null ? error
                    : ((JSONObject) value).optBoolean("aborted") ? "Stopped" : "No active turn"));
        });
        controls();
        if (visible) connect();
    }

    private void controls() {
        send.setEnabled(connected && !sending);
        stop.setEnabled(connected);
        earlier.setEnabled(connected);
        composer.setEnabled(!sending);
        attach.setEnabled(!sending);
    }

    private void send() {
        String selected = session;
        String text = composer.getText().toString().trim();
        Uri attachment = selectedFile;
        if (!connected || sending || (text.isEmpty() && attachment == null)) return;
        SessionSocket target = socket;
        sending = true;
        controls();
        request((server, token) -> {
            JSONObject params = SessionSocket.fields("text", text);
            if (attachment != null) Attachment.prepare(params, getContentResolver(), attachment, server, token, selected);
            return params;
        }, params -> {
            if (socket != target) return;
            target.send((JSONObject) params, (value, error) -> {
                sending = false;
                controls();
                if (error != null) { status.setText(error); return; }
                if (!SessionSocket.accepted(value)) { status.setText("Message rejected"); return; }
                composer.setText("");
                selectedFile = null;
                attach.setText("Attach file");
            });
        }, () -> { if (socket == target) { sending = false; controls(); } });
    }

    private void disconnect() {
        if (socket != null) socket.close();
        socket = null;
        connected = sending = false;
        liveRun = null;
        if (approvals != null) approvals.removeAllViews();
    }

    private void connect() {
        if (!visible || session == null || socket != null) return;
        status.setText("Connecting…");
        String origin = address();
        try {
            socket = new SessionSocket(session, loop, new SessionSocket.Listener() {
                public void ready() {
                    connected = true;
                    controls();
                    status.setText("");
                }
                public void history(String text, boolean truncated, int dropped) {
                    history.setText(text);
                    earlier.setVisibility(truncated ? View.VISIBLE : View.GONE);
                    if (truncated) {
                        earlier.setText(dropped == 0 ? "Load earlier messages"
                                : "Load " + dropped + (dropped == 1 ? " earlier message" : " earlier messages"));
                    }
                }
                public void approvals(Map<String, String> commands) {
                    approvals.removeAllViews();
                    if (commands.isEmpty()) alerts.clearApproval(serverId, session);
                    else alerts.post(serverId, session, commands.keySet().iterator().next(), true);
                    SessionSocket owner = socket;
                    commands.forEach((id, command) -> {
                        label(approvals, command);
                        LinearLayout choices = new LinearLayout(SessionsActivity.this);
                        approvals.addView(choices);
                        button(choices, "Allow once", () -> owner.resolve(id, true));
                        button(choices, "Deny", () -> owner.resolve(id, false));
                    });
                }
                public void chat(JSONObject event) { showChat(event); }
                public void error(String message) {
                    earlier.setEnabled(connected);
                    status.setText(message);
                }
                public void disconnected(String message, boolean unauthorized, boolean retry) {
                    generation++;
                    connected = sending = false;
                    liveRun = null;
                    approvals.removeAllViews();
                    controls();
                    live.setText("");
                    if (unauthorized) {
                        secrets.forget(serverId, origin);
                        alerts.forget(serverId);
                        picker(origin + " • Enter a new API key");
                    } else if (retry) {
                        status.setText(message + " • reconnecting");
                    } else status.setText(message);
                }
            });
            socket.connect(http, Gateway.origin(origin), secrets.load(serverId, origin));
        } catch (Exception error) {
            disconnect();
            controls();
            status.setText(error.getMessage());
        }
    }

    private void showChat(JSONObject event) {
        String run = event.optString("runId");
        // Direct tool turns can finish with an empty final event after a denial.
        if ("final".equals(event.optString("state")) && !event.optString("text", "").trim().isEmpty()) {
            alerts.post(serverId, session, run, false);
        }
        switch (event.optString("state")) {
            case "thinking":
                liveRun = run;
                live.setText("");
                break;
            case "delta":
                if (liveRun != null && !liveRun.equals(run)) break;
                liveRun = run;
                live.append(event.optString("text"));
                break;
            case "error":
                JSONObject error = event.optJSONObject("error");
                status.setText(error == null ? "Chat failed" : error.optString("message", "Chat failed"));
                // A failed run is terminal too.
            case "aborted": case "final":
                if (liveRun == null || liveRun.equals(run)) { liveRun = null; live.setText(""); }
                break;
        }
    }

    @Override public void onRequestPermissionsResult(int code, String[] permissions, int[] results) {
        super.onRequestPermissionsResult(code, permissions, results);
        if (code == 2 && pendingResult != null && pendingResult.matches(serverId, null)) {
            pendingResult = null;
            if (results.length == 1 && results[0] == PackageManager.PERMISSION_GRANTED) {
                alerts.enableGranted(serverId);
            } else alerts.forget(serverId);
            notifications.setChecked(alerts.enabled(serverId));
            if (!notifications.isChecked()) status.setText("Notifications are disabled in Android settings");
        }
    }

    @Override protected void onSaveInstanceState(Bundle state) {
        super.onSaveInstanceState(state);
        if (serverId == null) return;
        state.putString("draftServer", serverId);
        state.putBoolean("pendingResult", pendingResult != null && pendingResult.matches(serverId, session));
        if (session == null || composer == null) return;
        state.putString("draftSession", session);
        state.putString("draftText", composer.getText().toString());
        state.putParcelable("draftFile", selectedFile);
    }

    @Override protected void onStart() {
        super.onStart();
        visible = true;
        if (session != null) connect();
    }
    private void closeInvitation() {
        if (invitation != null) invitation.dismiss();
        invitation = null;
    }

    @Override protected void onStop() {
        closeInvitation();
        visible = false;
        if (session != null) {
            generation++;
            main.removeCallbacksAndMessages(null);
            disconnect();
            controls();
            live.setText("");
        }
        super.onStop();
    }
    @Override protected void onDestroy() {
        generation++;
        disconnect();
        main.removeCallbacksAndMessages(null);
        network.shutdownNow();
        http.dispatcher().executorService().shutdown();
        http.connectionPool().evictAll();
        super.onDestroy();
    }
    @Override public void onBackPressed() {
        if (session != null) list();
        else if (serverId != null) picker("");
        else super.onBackPressed();
    }
    @Override protected void onActivityResult(int code, int result, Intent data) {
        super.onActivityResult(code, result, data);
        if (code != 1 || session == null || pendingResult == null || !pendingResult.matches(serverId, session)) return;
        pendingResult = null;
        if (result == RESULT_OK && data != null && data.getData() != null) {
            if (!"content".equals(data.getData().getScheme())) {
                status.setText("Choose a file from the Android file picker");
                return;
            }
            selectedFile = data.getData();
            attach.setText("Remove attachment");
        }
    }
}
