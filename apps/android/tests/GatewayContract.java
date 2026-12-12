package org.moltis.android;

import java.net.URI;
import java.io.BufferedReader;
import java.io.InputStreamReader;
import org.json.JSONArray;
import org.json.JSONObject;

/** Runs the Android transport against the disposable Moltis process started by gateway_contract.py. */
public final class GatewayContract {
    private static void checkAlertRoutes() {
        String key = "session:shared/with # and 日本語";
        AlertRoute first = new AlertRoute(java.util.UUID.randomUUID().toString(), key);
        AlertRoute other = new AlertRoute(java.util.UUID.randomUUID().toString(), key);
        AlertRoute newer = new AlertRoute(first.serverId, "main");
        if (!AlertRoute.targets(first.saved(), first.serverId, key)
                || AlertRoute.targets(first.saved(), other.serverId, key)
                || AlertRoute.targets(first.saved(), first.serverId, "main")
                || AlertRoute.targets(null, first.serverId, key))
            throw new AssertionError("Approval cancellation crossed the active route");
        if (!key.equals(AlertRoute.resolve(first.saved(), first.serverId, first.ticket).session)
                || AlertRoute.resolve(first.saved(), other.serverId, first.ticket) != null
                || AlertRoute.resolve(first.saved(), first.serverId, other.ticket) != null
                || AlertRoute.resolve(newer.saved(), first.serverId, first.ticket) != null
                || AlertRoute.resolve(null, first.serverId, first.ticket) != null
                || AlertRoute.resolve(first.saved(), first.serverId, null) != null)
            throw new AssertionError("Notification selected the wrong server or a stale route");
        System.out.println("Notification routes preserved session keys and rejected mismatched, replaced and cleared tickets.");
    }

    public static void main(String[] args) throws Exception {
        URI server = URI.create(args[0]);
        String token = new BufferedReader(new InputStreamReader(System.in)).readLine();
        if (args.length == 2 && args[1].equals("revoked")) {
            try {
                Gateway.call(server, token, "sessions.list", new JSONObject());
                throw new AssertionError("Revoked key retained access");
            } catch (Gateway.Unauthorized expected) {
                System.out.println("Gateway rejected the previously working key after revocation.");
                return;
            }
        }
        checkAlertRoutes();
        for (String invalid : new String[]{"http://example.com", "https://user@example.com", "https://example.com/a",
                "https://example.com/?key=secret", "https://example.com/#fragment", "https://example.com:99999"}) {
            try {
                Gateway.origin(invalid);
                throw new AssertionError("Accepted invalid server");
            } catch (IllegalArgumentException expected) {}
        }
        if (!Gateway.origin("HTTPS://EXAMPLE.COM:443/").toString().equals("https://example.com"))
            throw new AssertionError("Origin normalization");
        JSONObject a = new JSONObject().put("sessionKey", "main");
        Gateway.call(server, token, "sessions.switch", new JSONObject().put("key", "main"));
        JSONArray entries = (JSONArray) Gateway.call(server, token, "sessions.list", new JSONObject());
        boolean found = false;
        for (int i = 0; i < entries.length(); i++) found |= "main".equals(entries.getJSONObject(i).getString("key"));
        if (!found) throw new AssertionError("Missing main session");
        JSONArray history = (JSONArray) Gateway.call(server, token, "chat.history", a);
        if (!Gateway.transcript(history).contains("You\nAndroid contract fixture"))
            throw new AssertionError("Expected the seeded Moltis transcript");
        JSONArray other = (JSONArray) Gateway.call(server, token, "chat.history", new JSONObject().put("sessionKey", "other"));
        if (!Gateway.transcript(other).isEmpty()) throw new AssertionError("Cross-session history");
        byte[] document = "Android document".getBytes(java.nio.charset.StandardCharsets.UTF_8);
        JSONObject uploaded = Gateway.upload(server, token, "main", "notes.txt", "text/plain", new java.io.ByteArrayInputStream(document));
        if (uploaded.getLong("size_bytes") != document.length || !uploaded.getString("stored_filename").endsWith("notes.txt"))
            throw new AssertionError("Wrong uploaded document metadata");
        JSONObject stopped = (JSONObject) Gateway.call(server, token, "chat.abort", a);
        if (stopped.getBoolean("aborted")) throw new AssertionError("Unexpected active turn");
        try {
            Gateway.call(server, "invalid", "sessions.list", new JSONObject());
            throw new AssertionError("Invalid credential accepted");
        } catch (Gateway.Unauthorized expected) {}
        System.out.println("Passed origin validation, authenticated list, isolated transcripts, document upload, idle stop and unauthorized access.");
    }
}
