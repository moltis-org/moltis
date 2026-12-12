package org.moltis.android;

import android.content.ContentResolver;
import android.database.Cursor;
import android.net.Uri;
import android.provider.OpenableColumns;
import android.util.Base64;

import org.json.JSONArray;
import org.json.JSONObject;

import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.net.URI;

final class Attachment {
    static String name(ContentResolver resolver, Uri uri) {
        try (Cursor cursor = resolver.query(uri, new String[]{OpenableColumns.DISPLAY_NAME}, null, null, null)) {
            if (cursor != null && cursor.moveToFirst() && !cursor.isNull(0)) return cursor.getString(0);
        }
        return "Attachment";
    }

    static void prepare(JSONObject params, ContentResolver resolver, Uri uri, String text, URI server,
                        String token, String session) throws Exception {
        String mime = resolver.getType(uri);
        if (mime == null || !mime.matches("[a-zA-Z0-9.+-]+/[a-zA-Z0-9.+-]+")) mime = "application/octet-stream";
        if (!mime.matches("image/(png|jpeg|webp|gif)")) {
            try (InputStream file = resolver.openInputStream(uri)) {
                if (file == null) throw new IOException("Cannot open this file");
                JSONObject metadata = Gateway.upload(server, token, session, name(resolver, uri), mime, file);
                params.put("_document_files", new JSONArray().put(metadata));
            }
            return;
        }
        try (InputStream source = resolver.openInputStream(uri)) {
            if (source == null) throw new IOException("Cannot open this image");
            ByteArrayOutputStream bytes = new ByteArrayOutputStream();
            byte[] buffer = new byte[8192];
            int count;
            while ((count = source.read(buffer)) != -1) {
                if (bytes.size() + count > 1024 * 1024) throw new IOException("Choose an image of 1 MiB or less");
                bytes.write(buffer, 0, count);
            }
            JSONArray parts = new JSONArray();
            if (!text.isEmpty()) parts.put(new JSONObject().put("type", "text").put("text", text));
            String data = "data:" + mime + ";base64," + Base64.encodeToString(bytes.toByteArray(), Base64.NO_WRAP);
            parts.put(new JSONObject().put("type", "image_url").put("image_url", new JSONObject().put("url", data)));
            params.put("content", parts);
        }
    }
}
