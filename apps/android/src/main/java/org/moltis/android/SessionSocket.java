package org.moltis.android;

import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

import java.io.IOException;
import java.net.URI;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.Map;
import java.util.Set;

import okhttp3.Call;
import okhttp3.Callback;
import okhttp3.MediaType;
import okhttp3.OkHttpClient;
import okhttp3.Request;
import okhttp3.RequestBody;
import okhttp3.Response;
import okhttp3.WebSocket;
import okhttp3.WebSocketListener;

/** One authenticated socket bound to one saved server and one session.
 * All public operations and listener callbacks run on the owning event loop. */
final class SessionSocket {
    private static final int DEFAULT_MAX_PAYLOAD = 512 * 1024;
    private static final int MAX_SWITCH_EVENTS = 128;
    private static final int MAX_SWITCH_CHARS = 512 * 1024;
    interface Loop {
        void execute(Runnable action);
        void later(Runnable action, long delayMillis);
    }
    interface Listener {
        void ready();
        void history(String text, boolean truncated, int dropped);
        void chat(JSONObject event);
        void approvals(Map<String, String> commands);
        void error(String message);
        void disconnected(String message, boolean unauthorized, boolean retry);
    }
    interface Reply { void receive(Object payload, String error) throws JSONException; }

    private final String key;
    private final Loop loop;
    private final Listener listener;
    private final Map<String, Reply> pending = new LinkedHashMap<>();
    private final Map<String, String> approvals = new LinkedHashMap<>();
    private final Set<String> resolving = new HashSet<>();
    // A switch snapshot can already be stale when it reaches the socket.
    // Bound the backlog per dial. On overflow recover from persisted history.
    private final ArrayList<JSONObject> switchingChat = new ArrayList<>();
    private int switchingChars;
    private boolean switchOverflow;
    private int sequence, approvalRevision, historyRevision;
    private int maxPayload = DEFAULT_MAX_PAYLOAD;
    private boolean authenticated, approvalScope, ready, closed;
    private WebSocket ws;
    private Call credentialCheck;
    private int retryDelayMillis = 1000;
    private Runnable reconnect;

    SessionSocket(String key, Loop loop, Listener listener) {
        this.key = key;
        this.loop = loop;
        this.listener = listener;
    }

    void connect(OkHttpClient client, URI origin, String token) {
        reconnect = () -> dial(client, origin, token);
        reconnect.run();
    }

    private void dial(OkHttpClient client, URI origin, String token) {
        if (closed) return;
        Request request = new Request.Builder().url(origin.resolve("/ws/chat").toString())
                .header("Authorization", "Bearer " + token).build();
        ws = client.newWebSocket(request, new WebSocketListener() {
            @Override public void onOpen(WebSocket socket, Response response) {
                loop.execute(() -> { if (ws == socket) handshake(client, origin, token); });
            }
            @Override public void onMessage(WebSocket socket, String text) {
                loop.execute(() -> { if (ws == socket) receive(text); });
            }
            @Override public void onFailure(WebSocket socket, Throwable error, Response response) {
                boolean unauthorized = response != null && response.code() == 401;
                loop.execute(() -> {
                    if (ws == socket) end(unauthorized ? "API key rejected" : "Connection lost", unauthorized, !unauthorized);
                });
            }
            @Override public void onClosing(WebSocket socket, int code, String reason) {
                loop.execute(() -> {
                    if (ws != socket) return;
                    boolean revoked = isRevocation(authenticated, code);
                    end(revoked ? "Device access revoked" : "Gateway closed the connection", revoked, !revoked);
                });
            }
        });
    }

    static boolean isRevocation(boolean authenticated, int closeCode) {
        return authenticated && closeCode == 4003;
    }

    // An older gateway can leave an upgraded socket open after revoking its bearer.
    // Check over a separately authenticated HTTP request and bind the result to this dial.
    private void scheduleCredentialCheck(OkHttpClient client, Request request, WebSocket owner) {
        loop.later(() -> {
            if (ws != owner || !ready) return;
            credentialCheck = client.newCall(request);
            credentialCheck.enqueue(new Callback() {
                @Override public void onFailure(Call call, IOException error) {
                    loop.execute(() -> {
                        if (ws == owner) end("Credential check unavailable", false, true);
                    });
                }

                @Override public void onResponse(Call call, Response response) {
                    int status = response.code();
                    response.close();
                    loop.execute(() -> {
                        if (ws != owner) return;
                        if (status == 401) end("API key rejected", true, false);
                        else if (status == 200) scheduleCredentialCheck(client, request, owner);
                        else end("Credential check returned HTTP " + status, false, status >= 500);
                    });
                }
            });
        }, 15000);
    }

    private void handshake(OkHttpClient http, URI origin, String token) {
        if (closed) return;
        JSONObject client = fields("id", "android", "version", "1", "platform", "android", "mode", "operator");
        rpc("connect", fields("client", client, "role", "operator", "minProtocol", 4, "maxProtocol", 4,
                "auth", fields("api_key", token)), (payload, error) -> {
            if (error != null) { end(error, false, false); return; }
            authenticated = true;
            JSONObject hello = object(payload);
            JSONObject policy = hello.optJSONObject("policy");
            maxPayload = policy == null ? DEFAULT_MAX_PAYLOAD : policy.optInt("maxPayload", DEFAULT_MAX_PAYLOAD);
            JSONObject auth = hello.optJSONObject("auth");
            JSONArray scopes = auth == null ? null : auth.optJSONArray("scopes");
            for (int i = 0; scopes != null && i < scopes.length(); i++) {
                String scope = scopes.getString(i);
                approvalScope |= scope.equals("operator.approvals") || scope.equals("operator.admin");
            }
            rpc("sessions.switch", fields("key", key), (snapshot, failure) -> {
                if (failure != null) { end(failure, false, false); return; }
                JSONObject selected = object(snapshot);
                if (!key.equals(selected.getJSONObject("entry").getString("key"))) {
                    end("Gateway returned a different session", false, false);
                    return;
                }
                int dropped = Math.max(0, selected.optInt("historyDroppedCount"));
                listener.history(Gateway.transcript(selected.getJSONArray("history")),
                        dropped > 0 || selected.optBoolean("historyTruncated"), dropped);
                retryDelayMillis = 1000;
                ready = true;
                Request check = new Request.Builder().url(origin.resolve("/api/rpc").toString())
                        .header("Authorization", "Bearer " + token)
                        .post(RequestBody.create(fields("method", "health", "params", new JSONObject()).toString(),
                                MediaType.get("application/json"))).build();
                scheduleCredentialCheck(http, check, ws);
                listener.ready();
                // Some restricted gateways omit both truncation fields. Their
                // selected-session chat.history is still authoritative.
                boolean reload = switchOverflow
                        || (!selected.has("historyTruncated") && !selected.has("historyDroppedCount"));
                for (JSONObject event : switchingChat) {
                    if (showChat(event)) reload = true;
                }
                clearSwitch();
                if (reload) refreshHistory();
                refreshApprovals();
            });
        });
    }

    private void receive(String text) {
        if (closed) return;
        try {
            JSONObject frame = new JSONObject(text);
            if ("res".equals(frame.optString("type"))) {
                Reply reply = pending.remove(frame.getString("id"));
                if (reply == null) return;
                JSONObject error = frame.optJSONObject("error");
                if (!authenticated && error != null && "UNAUTHORIZED".equals(error.optString("code"))) {
                    end("API key rejected", true, false);
                    return;
                }
                String failure = frame.optBoolean("ok") ? null
                        : error == null ? "Request rejected" : error.optString("message", "Request rejected");
                reply.receive(frame.opt("payload"), failure);
                return;
            }
            if (!authenticated || !"event".equals(frame.optString("type"))) return;
            JSONObject event = frame.optJSONObject("payload");
            if (event == null) return;
            switch (frame.optString("event")) {
                case "chat":
                    if (!key.equals(event.optString("sessionKey"))) return;
                    if (!ready) queueChat(event, text.length());
                    else if (showChat(event)) refreshHistory();
                    break;
                case "exec.approval.requested": case "exec.approval.resolved":
                    if (event.isNull("sessionKey") || key.equals(event.optString("sessionKey"))) refreshApprovals();
                    break;
            }
        } catch (JSONException | ClassCastException e) {
            end("Unexpected gateway frame", false, false);
        }
    }

    private void queueChat(JSONObject event, int chars) {
        if (switchOverflow) return;
        if (switchingChat.size() >= MAX_SWITCH_EVENTS || chars > MAX_SWITCH_CHARS - switchingChars) {
            switchingChat.clear();
            switchOverflow = true;
            return;
        }
        switchingChars += chars;
        switchingChat.add(event);
    }

    private void clearSwitch() {
        switchingChat.clear();
        switchingChars = 0;
        switchOverflow = false;
    }

    private boolean showChat(JSONObject event) {
        listener.chat(event);
        return switch (event.optString("state")) {
            case "final", "aborted", "error", "user_message", "session_cleared" -> true;
            default -> false;
        };
    }

    void refreshHistory() {
        if (!ready) return;
        int revision = ++historyRevision;
        rpc("chat.history", fields("sessionKey", key), (value, error) -> {
            if (revision != historyRevision) return;
            if (error != null) listener.error(error);
            else if (value instanceof JSONArray rows) listener.history(Gateway.transcript(rows), false, 0);
            else listener.error("Unexpected history response");
        });
    }

    private void refreshApprovals() {
        if (!ready || !approvalScope) return;
        int revision = ++approvalRevision;
        rpc("exec.approval.request", fields("sessionKey", key), (value, error) -> {
            if (revision != approvalRevision) return;
            approvals.clear();
            if (error == null) {
                JSONArray rows = object(value).getJSONArray("requests");
                for (int i = 0; i < rows.length(); i++) {
                    JSONObject row = rows.getJSONObject(i);
                    if (key.equals(row.optString("session_key"))) approvals.put(row.getString("id"), row.getString("command"));
                }
            } else listener.error(error);
            publishApprovals();
            if (!approvals.isEmpty()) {
                loop.later(() -> {
                    if (ready && revision == approvalRevision) refreshApprovals();
                }, 5000);
            }
        });
    }

    private void publishApprovals() {
        Map<String, String> available = new LinkedHashMap<>(approvals);
        for (String id : resolving) available.remove(id);
        listener.approvals(available);
    }

    void resolve(String id, boolean allow) {
        if (!ready || !approvalScope || !approvals.containsKey(id) || !resolving.add(id)) return;
        publishApprovals();
        rpc("exec.approval.resolve", fields("requestId", id, "decision", allow ? "approved" : "denied"), (value, error) -> {
            if (!ready) return;
            resolving.remove(id);
            if (error != null) listener.error(error);
            refreshApprovals();
        });
    }

    void send(JSONObject message, Reply reply) {
        if (ready) {
            try { message.put("sessionKey", key); } catch (JSONException e) { throw new IllegalArgumentException(e); }
            rpc("chat.send", message, reply);
        } else deliver(reply, null, "Connection lost before send");
    }

    void stop(Reply reply) {
        if (ready) rpc("chat.abort", fields("sessionKey", key), reply);
        else deliver(reply, null, "Disconnected");
    }

    static boolean accepted(Object payload) {
        if (!(payload instanceof JSONObject result) || result.optBoolean("rejected")
                || !result.optBoolean("ok", true)) return false;
        return result.optBoolean("queued") || (result.opt("runId") instanceof String run && !run.isEmpty());
    }

    static String requestFrame(String id, String method, JSONObject params, int limit) {
        String frame = fields("type", "req", "id", id, "method", method, "params", params).toString();
        // Base64, JSON escaping, the session key and the envelope all count.
        return frame.getBytes(StandardCharsets.UTF_8).length <= limit ? frame : null;
    }

    private void rpc(String method, JSONObject params, Reply reply) {
        String id = Integer.toString(++sequence);
        String frame = requestFrame(id, method, params, maxPayload);
        if (frame == null) {
            deliver(reply, null, "Message too large. Shorten the text or choose a smaller image.");
            return;
        }
        pending.put(id, reply);
        if (!ws.send(frame)) {
            end("Connection lost", false, true);
            return;
        }
        loop.later(() -> {
            if (pending.containsKey(id)) end("Gateway request timed out", false, true);
        }, 30000);
    }

    private void deliver(Reply reply, Object value, String error) {
        try { reply.receive(value, error); }
        catch (JSONException e) { listener.error("Unexpected gateway response"); }
    }

    private void end(String message, boolean unauthorized, boolean retry) {
        if (closed || ws == null) return;
        var waiting = new ArrayList<>(pending.values());
        resetSocket();
        for (Reply reply : waiting) deliver(reply, null, message);
        listener.disconnected(message, unauthorized, retry);
        if (!closed && retry) {
            loop.later(() -> { if (!closed && ws == null) reconnect.run(); }, retryDelayMillis);
            retryDelayMillis = Math.min(30000, retryDelayMillis * 2);
        }
    }

    void close() {
        closed = true;
        reconnect = null;
        resetSocket();
    }

    private void resetSocket() {
        ready = false;
        // end() still delivers failures to pending callers. Invalidate the old
        // snapshots before those callbacks can publish an empty approval list.
        historyRevision++;
        approvalRevision++;
        pending.clear();
        clearSwitch();
        approvals.clear();
        authenticated = false;
        approvalScope = false;
        resolving.clear();
        if (credentialCheck != null) credentialCheck.cancel();
        credentialCheck = null;
        if (ws != null) ws.cancel();
        ws = null;
    }

    private static JSONObject object(Object value) throws JSONException {
        if (value instanceof JSONObject obj) return obj;
        throw new JSONException("Expected an object");
    }

    static JSONObject fields(Object... pairs) {
        JSONObject object = new JSONObject();
        try {
            for (int i = 0; i < pairs.length; i += 2) object.put((String) pairs[i], pairs[i + 1]);
        } catch (JSONException e) { throw new IllegalArgumentException(e); }
        return object;
    }
}
