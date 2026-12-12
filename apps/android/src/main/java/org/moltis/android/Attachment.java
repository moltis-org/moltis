package org.moltis.android;

import android.content.ContentResolver;
import android.database.Cursor;
import android.net.Uri;
import android.provider.OpenableColumns;

import org.json.JSONArray;
import org.json.JSONObject;

import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.net.URI;
import java.util.Base64;

final class Attachment {
    private static String name(ContentResolver resolver, Uri uri) {
        try (Cursor cursor = resolver.query(uri, new String[]{OpenableColumns.DISPLAY_NAME}, null, null, null)) {
            if (cursor != null && cursor.moveToFirst() && !cursor.isNull(0)) return cursor.getString(0);
        }
        return "Attachment";
    }

    private static boolean inline(String mime) {
        return mime != null && mime.matches("image/(png|jpeg|webp|gif|heic|heif)");
    }

    static void prepare(JSONObject params, ContentResolver resolver, Uri uri, URI server,
                        String token, String session) throws Exception {
        String mime = resolver.getType(uri);
        try (InputStream source = resolver.openInputStream(uri)) {
            if (source == null) throw new IOException("Cannot open this file");
            prepare(params, source, inline(mime) ? null : name(resolver, uri), mime, server, token, session);
        }
    }

    static void prepare(JSONObject params, InputStream source, String name, String mime, URI server,
                        String token, String session) throws Exception {
        if (mime == null || !mime.matches("[a-zA-Z0-9.+-]+/[a-zA-Z0-9.+-]+")) mime = "application/octet-stream";
        if (!inline(mime)) {
            JSONObject metadata = Gateway.upload(server, token, session, name, mime, source);
            params.put("_document_files", new JSONArray().put(metadata));
            return;
        }
        ByteArrayOutputStream bytes = new ByteArrayOutputStream();
        byte[] buffer = new byte[8192];
        int count;
        while ((count = source.read(buffer)) != -1) {
            if (bytes.size() + count > 1024 * 1024) throw new IOException("Choose an image of 1 MiB or less");
            bytes.write(buffer, 0, count);
        }
        String text = params.optString("text");
        JSONArray parts = new JSONArray();
        if (!text.isEmpty()) parts.put(new JSONObject().put("type", "text").put("text", text));
        String data = "data:" + mime + ";base64," + Base64.getEncoder().encodeToString(bytes.toByteArray());
        parts.put(new JSONObject().put("type", "image_url").put("image_url", new JSONObject().put("url", data)));
        params.put("content", parts);
    }
}
