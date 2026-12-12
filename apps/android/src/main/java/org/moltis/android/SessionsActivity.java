package org.moltis.android;

import android.app.Activity;
import android.content.Intent;
import android.content.SharedPreferences;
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
import java.util.TreeMap;
import java.util.UUID;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

public final class SessionsActivity extends Activity {
    private final ExecutorService network = Executors.newSingleThreadExecutor();
    private final Handler main = new Handler(Looper.getMainLooper());
    private SharedPreferences servers, navigation;
    private ServerStore secrets;
    private String serverId, session;
    private int generation;
    private LinearLayout page;
    private TextView status, history;
    private EditText composer;
    private Button send, attach;
    private Uri selectedFile;
    private boolean visible;

    @Override public void onCreate(Bundle state) {
        super.onCreate(state);
        servers = getSharedPreferences("servers", MODE_PRIVATE);
        navigation = getSharedPreferences("navigation", MODE_PRIVATE);
        secrets = new ServerStore(getSharedPreferences("credentials", MODE_PRIVATE));
        serverId = navigation.getString("server", null);
        if (serverId != null && servers.contains(serverId)) {
            session = navigation.getString("session." + serverId, null);
            if (session != null) conversation(); else list();
        } else picker("");
    }

    private void screen(String title) {
        generation++;
        main.removeCallbacksAndMessages(null);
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
                secrets.save(origin, token);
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
        URI server = Gateway.origin(address());
        network.execute(() -> {
            try {
                Object value = request.run(server, secrets.load(server.toString()));
                main.post(() -> {
                    if (owner != generation) return;
                    try { result.show(value); } catch (Exception error) { status.setText("Unexpected gateway response"); }
                });
            } catch (Exception error) {
                main.post(() -> {
                    if (owner != generation) return;
                    if (error instanceof Gateway.Unauthorized) {
                        getSharedPreferences("credentials", MODE_PRIVATE).edit().remove(server.toString()).apply();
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
        LinearLayout items = scrolling();
        status.setText("Loading sessions…");
        request((server, token) -> Gateway.call(server, token, "sessions.list", new JSONObject()), value -> {
            JSONArray entries = (JSONArray) value;
            status.setText(entries.length() == 0 ? "No sessions" : "");
            for (int i = 0; i < entries.length(); i++) {
                JSONObject item = entries.getJSONObject(i);
                String key = item.getString("key");
                String name = item.isNull("label") ? key : item.getString("label");
                button(items, name, () -> openSession(key));
            }
        }, () -> {});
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
        history = label(scrolling(), "");
        history.setTextIsSelectable(true);
        composer = input("Message", InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_MULTI_LINE);
        attach = button(page, "Attach file", () -> {
            if (selectedFile != null) { selectedFile = null; attach.setText("Attach file"); return; }
            Intent intent = new Intent(Intent.ACTION_OPEN_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE).setType("*/*");
            startActivityForResult(intent, 1);
        });
        LinearLayout actions = new LinearLayout(this);
        page.addView(actions);
        send = button(actions, "Send", this::send);
        button(actions, "Stop", () -> {
            String selected = session;
            request((server, token) -> Gateway.call(server, token, "chat.abort", new JSONObject().put("sessionKey", selected)),
                    value -> status.setText(((JSONObject) value).optBoolean("aborted") ? "Stopped" : "No active turn"), () -> {});
        });
        status.setText("Loading conversation…");
        if (visible) main.post(readHistory);
    }

    private void send() {
        String selected = session;
        String text = composer.getText().toString().trim();
        Uri attachment = selectedFile;
        if (text.isEmpty() && attachment == null) return;
        send.setEnabled(false);
        composer.setEnabled(false);
        attach.setEnabled(false);
        Runnable enable = () -> { send.setEnabled(true); composer.setEnabled(true); attach.setEnabled(true); };
        request((server, token) -> {
            JSONObject params = new JSONObject().put("sessionKey", selected).put("text", text);
            if (attachment != null) Attachment.prepare(params, getContentResolver(), attachment, text, server, token, selected);
            return Gateway.call(server, token, "chat.send", params);
        }, value -> {
            enable.run();
            if (((JSONObject) value).optBoolean("rejected")) { status.setText("Message rejected"); return; }
            composer.setText("");
            selectedFile = null;
            attach.setText("Attach file");
            status.setText("Sent");
        }, enable);
    }

    private final Runnable readHistory = new Runnable() {
        @Override public void run() {
            if (!visible || session == null) return;
            String selected = session;
            request((server, token) -> Gateway.transcript((JSONArray) Gateway.call(server, token, "chat.history",
                    new JSONObject().put("sessionKey", selected))), value -> {
                String transcript = (String) value;
                if (!transcript.contentEquals(history.getText())) history.setText(transcript);
                if (status.getText().equals("Loading conversation…") || status.getText().toString().startsWith("Reconnecting: ")) status.setText("");
                schedule(4000);
            }, () -> {
                status.setText("Reconnecting: " + status.getText());
                schedule(8000);
            });
        }
        private void schedule(long delay) {
            main.removeCallbacks(this);
            if (visible) main.postDelayed(this, delay);
        }
    };

    @Override protected void onStart() {
        super.onStart();
        visible = true;
        if (session != null) main.post(readHistory);
    }
    @Override protected void onStop() {
        visible = false;
        main.removeCallbacks(readHistory);
        super.onStop();
    }
    @Override protected void onDestroy() {
        generation++;
        main.removeCallbacksAndMessages(null);
        network.shutdownNow();
        super.onDestroy();
    }
    @Override public void onBackPressed() {
        if (session != null) list();
        else if (serverId != null) picker("");
        else super.onBackPressed();
    }
    @Override protected void onActivityResult(int code, int result, Intent data) {
        super.onActivityResult(code, result, data);
        if (code == 1 && result == RESULT_OK && data != null && data.getData() != null && session != null) {
            if (!"content".equals(data.getData().getScheme())) {
                status.setText("Choose a file from the Android file picker");
                return;
            }
            selectedFile = data.getData();
            attach.setText("Remove attachment");
        }
    }
}
