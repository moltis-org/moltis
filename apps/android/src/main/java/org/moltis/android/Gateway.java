package org.moltis.android;

import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

import java.io.BufferedReader;
import java.io.IOException;
import java.io.InputStream;
import java.io.ByteArrayInputStream;
import java.io.InputStreamReader;
import java.io.OutputStream;
import java.net.HttpURLConnection;
import java.net.URI;
import java.net.URLEncoder;
import java.util.UUID;
import java.nio.charset.StandardCharsets;
import java.util.Locale;

final class Gateway {
    static URI origin(String input) {
        URI uri = URI.create(input.trim());
        if (!"https".equalsIgnoreCase(uri.getScheme()) || uri.getHost() == null
                || uri.getRawUserInfo() != null || uri.getRawQuery() != null
                || uri.getRawFragment() != null || uri.getPort() == 0 || uri.getPort() > 65535
                || !("".equals(uri.getRawPath()) || "/".equals(uri.getRawPath()))) {
            throw new IllegalArgumentException("Enter an HTTPS server address, such as https://moltis.example.com");
        }
        String host = uri.getHost().toLowerCase(Locale.ROOT);
        return URI.create("https://" + host + (uri.getPort() < 0 || uri.getPort() == 443 ? "" : ":" + uri.getPort()));
    }

    static final class Unauthorized extends IOException {
        Unauthorized() { super("Access expired. Enter a new API key for this server."); }
    }

    static Object call(URI server, String key, String method, JSONObject params) throws IOException, JSONException {
        byte[] body = new JSONObject().put("method", method).put("params", params)
                .toString().getBytes(StandardCharsets.UTF_8);
        JSONObject frame = post(server.resolve("/api/rpc"), key, "application/json", null,
                new ByteArrayInputStream(body), body.length, body.length);
        if (!frame.getBoolean("ok")) {
            JSONObject error = frame.optJSONObject("error");
            throw new IOException(error == null ? "Request failed" : error.optString("message", "Request failed"));
        }
        return frame.get("payload");
    }

    static JSONObject upload(URI server, String token, String session, String name, String mime, InputStream input)
            throws IOException, JSONException {
        String component = URLEncoder.encode(session, "UTF-8").replace("+", "%20");
        // A document provider's display name is untrusted. The grant checks it
        // again when chat.send references the uploaded file.
        name = name.replace('/', '_').replace('\\', '_').replaceAll("\\p{Cc}", "_").trim();
        if (name.isEmpty()) name = "Attachment";
        String filename = UUID.randomUUID() + "-" + name.replaceAll("[^a-zA-Z0-9._-]", "_");
        if (filename.length() > 180) filename = filename.substring(0, 180);
        URI endpoint = server.resolve("/api/sessions/" + component + "/upload");
        JSONObject file = post(endpoint, token, mime, filename, input, -1, 25 * 1024 * 1024);
        if (!file.getBoolean("ok")) throw new IOException("File upload failed");
        return new JSONObject().put("display_name", name).put("stored_filename", file.getString("filename"))
                .put("mime_type", file.getString("contentType")).put("size_bytes", file.getLong("size"));
    }

    private static JSONObject post(URI endpoint, String token, String mime, String filename, InputStream body,
                                   int length, int limit) throws IOException, JSONException {
        HttpURLConnection connection = (HttpURLConnection) endpoint.toURL().openConnection();
        try {
            connection.setInstanceFollowRedirects(false);
            connection.setConnectTimeout(10000);
            connection.setReadTimeout(30000);
            connection.setRequestMethod("POST");
            connection.setDoOutput(true);
            connection.setRequestProperty("Content-Type", mime);
            connection.setRequestProperty("Authorization", "Bearer " + token);
            if (filename != null) connection.setRequestProperty("X-Filename", filename);
            if (length >= 0) connection.setFixedLengthStreamingMode(length);
            else connection.setChunkedStreamingMode(8192);
            try (OutputStream stream = connection.getOutputStream()) {
                byte[] buffer = new byte[8192];
                int count, total = 0;
                while ((count = body.read(buffer)) != -1) {
                    total += count;
                    if (total > limit) throw new IOException("File exceeds upload limit");
                    stream.write(buffer, 0, count);
                }
            }
            int status = connection.getResponseCode();
            if (status == 401) throw new Unauthorized();
            if (status != 200) throw new IOException("Server returned HTTP " + status);
            try (BufferedReader reader = new BufferedReader(new InputStreamReader(connection.getInputStream(), StandardCharsets.UTF_8))) {
                StringBuilder result = new StringBuilder();
                char[] chunk = new char[8192];
                int count;
                while ((count = reader.read(chunk)) != -1) {
                    if (result.length() + count > 16 * 1024 * 1024) throw new IOException("Response is too large to display");
                    result.append(chunk, 0, count);
                }
                return new JSONObject(result.toString());
            }
        } finally {
            connection.disconnect();
        }
    }

    static String transcript(JSONArray messages) throws JSONException {
        StringBuilder result = new StringBuilder();
        for (int i = 0; i < messages.length(); i++) {
            JSONObject message = messages.getJSONObject(i);
            String role = message.optString("role");
            if (!role.equals("assistant") && !role.equals("user")) continue;
            Object content = message.opt("content");
            StringBuilder body = new StringBuilder();
            if (content instanceof String) body.append(content);
            if (content instanceof JSONArray parts) {
                for (int j = 0; j < parts.length(); j++) {
                    JSONObject part = parts.optJSONObject(j);
                    if (part == null) continue;
                    switch (part.optString("type")) {
                        case "text": body.append(part.optString("text")); break;
                        case "image_url": body.append("[Image]"); break;
                    }
                }
            }
            JSONArray documents = message.optJSONArray("documents");
            if (documents != null) {
                for (int j = 0; j < documents.length(); j++) {
                    JSONObject document = documents.optJSONObject(j);
                    if (document == null) continue;
                    if (body.length() > 0) body.append("\n");
                    body.append(document.optString("display_name", "Attachment"));
                }
            }
            if (body.length() > 0) {
                if (result.length() > 0) result.append("\n\n");
                result.append(role.equals("user") ? "You" : "Moltis").append("\n").append(body);
            }
        }
        return result.toString();
    }
}
