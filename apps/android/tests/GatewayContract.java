package org.moltis.android;

import java.net.URI;
import java.io.BufferedReader;
import java.io.ByteArrayInputStream;
import java.io.IOException;
import java.io.InputStreamReader;
import java.util.Base64;
import javax.crypto.AEADBadTagException;
import javax.crypto.KeyGenerator;
import javax.crypto.SecretKey;
import org.json.JSONArray;
import org.json.JSONObject;

/** Runs the Android transport against the disposable Moltis process started by gateway_contract.py. */
public final class GatewayContract {
    private static void checkScreenOwners() {
        ScreenOwner picker = new ScreenOwner("alpha", "main");
        ScreenOwner permission = new ScreenOwner("alpha", null);
        if (!picker.matches("alpha", "main") || picker.matches("beta", "main")
                || picker.matches("alpha", "other") || picker.matches("alpha", null)
                || !permission.matches("alpha", null) || permission.matches("beta", null)
                || permission.matches("alpha", "main") || permission.matches(null, null))
            throw new AssertionError("Draft, file or permission result crossed its owning screen");
    }

    private static void checkCredentials(String token) throws Exception {
        SecretKey key = KeyGenerator.getInstance("AES").generateKey();
        String stored = ServerStore.encrypt(key, "server-a", token);
        if (stored.contains(token) || !token.equals(ServerStore.decrypt(key, "server-a", stored))
                || stored.equals(ServerStore.encrypt(key, "server-a", token)))
            throw new AssertionError("Credential round-trip or nonce reuse");
        try {
            ServerStore.decrypt(key, "server-b", stored);
            throw new AssertionError("Credential crossed server identities");
        } catch (AEADBadTagException expected) {}
        int offset = stored.indexOf('.') + 1;
        String modified = stored.substring(0, offset) + (stored.charAt(offset) == 'A' ? 'B' : 'A')
                + stored.substring(offset + 1);
        try {
            ServerStore.decrypt(key, "server-a", modified);
            throw new AssertionError("Tampered credential decrypted");
        } catch (AEADBadTagException expected) {}
        System.out.println("Credential encryption rejected tampering and cross-server use.");
    }

    private static void checkAttachments(URI server, String token) throws Exception {
        byte[] document = "Android document".getBytes(java.nio.charset.StandardCharsets.UTF_8);
        JSONObject message = new JSONObject().put("text", "Review");
        Attachment.prepare(message, new ByteArrayInputStream(document), "notes.txt", "text/plain", server, token, "main");
        JSONObject uploaded = message.getJSONArray("_document_files").getJSONObject(0);
        if (uploaded.getLong("size_bytes") != document.length || !uploaded.getString("stored_filename").endsWith("notes.txt")
                || !"notes.txt".equals(uploaded.getString("display_name")) || message.has("content"))
            throw new AssertionError("Wrong uploaded document metadata");
        for (String separator : new String[]{"/", "\\", "\r", "\n"}) {
            JSONObject named = Gateway.upload(server, token, "main", "résumé" + separator + "春.txt",
                    "text/plain", new ByteArrayInputStream(new byte[]{1}));
            if (!"résumé_春.txt".equals(named.getString("display_name"))
                    || !(named.get("size_bytes") instanceof Number) || named.getLong("size_bytes") != 1
                    || !named.getString("stored_filename").matches("[a-zA-Z0-9._-]+"))
                throw new AssertionError("Unsafe or lossy document name");
        }
        String gif = "R0lGODlhAQABAIAAAAAAAP///ywAAAAAAQABAAACAUwAOw==";
        JSONObject image = new JSONObject().put("text", "Caption");
        Attachment.prepare(image, new ByteArrayInputStream(Base64.getDecoder().decode(gif)),
                "pixel.gif", "image/gif", server, token, "main");
        JSONArray parts = image.getJSONArray("content");
        if (!"Caption".equals(parts.getJSONObject(0).getString("text")) || image.has("_document_files")
                || !("data:image/gif;base64," + gif).equals(parts.getJSONObject(1).getJSONObject("image_url").getString("url")))
            throw new AssertionError("Wrong inline image or caption");
        for (String subtype : new String[]{"png", "jpeg", "webp", "gif", "heic", "heif", "svg+xml"}) {
            String mime = "image/" + subtype;
            JSONObject params = new JSONObject();
            Attachment.prepare(params, new ByteArrayInputStream(new byte[]{1}), "file", mime, server, token, "main");
            if ("svg+xml".equals(subtype)) {
                if (params.has("content") || !params.has("_document_files"))
                    throw new AssertionError("Unsupported inline type must use document upload");
            } else if (!("data:" + mime + ";base64,AQ==").equals(params.getJSONArray("content")
                    .getJSONObject(0).getJSONObject("image_url").getString("url"))) {
                throw new AssertionError("Unexpected image encoding");
            }
        }
        try {
            Attachment.prepare(new JSONObject(), new ByteArrayInputStream(new byte[1024 * 1024 + 1]),
                    "large.png", "image/png", server, token, "main");
            throw new AssertionError("Oversized image accepted");
        } catch (IOException expected) {
            if (!expected.getMessage().contains("1 MiB")) throw expected;
        }
        System.out.println("Prepared document upload and inline image with caption, rejected oversized image.");
    }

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
        checkScreenOwners();
        checkCredentials(token);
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
        JSONObject group = (JSONObject) Gateway.call(server, token, "projects.upsert", new JSONObject().put("label", "Reading"));
        if (!group.isNull("directory") || group.getBoolean("code_index_enabled")) throw new AssertionError("Unexpected folder");
        String id = group.getString("id");
        JSONObject changes = new JSONObject().put("key", "main").put("pinned", true).put("projectId", id);
        Gateway.call(server, token, "sessions.organize", changes);
        JSONObject first = ((JSONArray) Gateway.call(server, token, "sessions.list", new JSONObject())).getJSONObject(0);
        if (!first.getBoolean("pinned") || !id.equals(first.getString("projectId"))) throw new AssertionError("Lost organization");
        try {
            Gateway.call(server, token, "sessions.organize", new JSONObject().put("key", "main")
                    .put("pinned", false).put("sandboxEnabled", false));
            throw new AssertionError("Organization method allowed unrelated fields");
        } catch (java.io.IOException expected) {}
        Gateway.call(server, token, "projects.delete", new JSONObject().put("id", id));
        first = ((JSONArray) Gateway.call(server, token, "sessions.list", new JSONObject())).getJSONObject(0);
        if (!first.isNull("projectId") || !first.getBoolean("pinned")) throw new AssertionError("Project deletion changed the pin");
        Gateway.call(server, token, "sessions.organize", new JSONObject().put("key", "main").put("pinned", false));
        JSONArray history = (JSONArray) Gateway.call(server, token, "chat.history", a);
        if (!Gateway.transcript(history).contains("You\nAndroid contract fixture"))
            throw new AssertionError("Expected the seeded Moltis transcript");
        JSONArray other = (JSONArray) Gateway.call(server, token, "chat.history", new JSONObject().put("sessionKey", "other"));
        if (!Gateway.transcript(other).isEmpty()) throw new AssertionError("Cross-session history");
        checkAttachments(server, token);
        JSONObject stopped = (JSONObject) Gateway.call(server, token, "chat.abort", a);
        if (stopped.getBoolean("aborted")) throw new AssertionError("Unexpected active turn");
        try {
            Gateway.call(server, "invalid", "sessions.list", new JSONObject());
            throw new AssertionError("Invalid credential accepted");
        } catch (Gateway.Unauthorized expected) {}
        System.out.println("Passed origin validation, authenticated list, isolated transcripts, document upload, idle stop and unauthorized access.");
    }
}
